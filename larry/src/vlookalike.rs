//! Video look-alike matching: sample a video's frames (video.rs), store the timed frame-hash
//! sequence, and align it with the other stored video sequences (align.rs). A match opens a
//! proposal: `possible_same`, `clip_of` (with `offset_ms`) or `near_dup` ("close"). Nothing is
//! merged.
//!
//! Frame rows are `hashes` rows of kind `perceptual` with `start_ms` set and video settings in
//! `params` (`size=8x8;fps=1;frame=64x64`), so they are never compared with whole-image hashes.
//! Without ffmpeg, video look-alikes are skipped with a plain reason; exact hashes still work.
use crate::align::{self, Alignment, Sequences};
use crate::kinds::HashKind;
use crate::propose::{self, Proposal};
use crate::store::{HashRecord, Store};
use crate::video::{self, VideoCfg};
use std::path::Path;

/// Settings string stored with video frame hashes, so only sequences made the same way are
/// compared.
pub fn params(cfg: &VideoCfg) -> String {
    format!(
        "size=8x8;fps={};frame={s}x{s}",
        cfg.sample_fps,
        s = cfg.frame_size
    )
}

/// Another stored video that aligns with the one just recorded.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoMatch {
    pub file_id: i64,
    pub path: String,
    pub alignment: Alignment,
    pub score: f64,
}

/// Reads every stored video sequence with these settings, except `skip`.
fn stored_sequences(
    store: &mut Store,
    params: &str,
    skip: Option<i64>,
    ids: Option<&[i64]>,
) -> Result<Vec<(i64, String, Sequences)>, String> {
    let mut st = store
        .conn()
        .prepare(&format!(
            "SELECT h.file_id, f.path, h.algo, h.value, h.start_ms FROM hashes h
             JOIN files f ON f.id = h.file_id
             WHERE h.kind = 'perceptual' AND h.params = ?1 AND h.start_ms >= 0{}
             ORDER BY h.file_id, h.start_ms",
            crate::index::file_filter(ids)
        ))
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([params], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out: Vec<(i64, String, Sequences)> = Vec::new();
    for row in rows {
        let (id, path, algo, value, t) = row.map_err(|e| e.to_string())?;
        if skip == Some(id) {
            continue;
        }
        if out.last().is_none_or(|(last, _, _)| *last != id) {
            out.push((id, path, Sequences::new()));
        }
        out.last_mut()
            .expect("pushed")
            .2
            .entry(algo)
            .or_default()
            .push((t, value));
    }
    Ok(out)
}

/// Index keys of a video: the pieces of every frame hash, band numbered per algorithm
/// (algorithm position * 16 + piece), each distinct piece once.
fn frame_keys(frames: &[video::FrameHashes], bands: u32) -> Vec<crate::index::Key> {
    let mut algos: Vec<&str> = Vec::new();
    let mut keys = Vec::new();
    for f in frames {
        for h in &f.hashes {
            let a = h.algo.as_str();
            let pos = algos.iter().position(|x| *x == a).unwrap_or_else(|| {
                algos.push(a);
                algos.len() - 1
            });
            if let Some(v) = crate::index::hex_u64(&h.value) {
                keys.extend(
                    crate::index::bit_keys(v, bands)
                        .into_iter()
                        .map(|(b, k)| (pos as i64 * 16 + b, k)),
                );
            }
        }
    }
    keys.sort_unstable();
    keys.dedup();
    keys
}

fn frame_records(frames: &[video::FrameHashes], cfg: &VideoCfg) -> Vec<HashRecord> {
    let p = params(cfg);
    let step = (1000.0
        / if cfg.sample_fps > 0.0 {
            cfg.sample_fps
        } else {
            1.0
        })
    .round() as i64;
    let mut out = Vec::new();
    for f in frames {
        for h in &f.hashes {
            let mut r = HashRecord::whole(HashKind::Perceptual, h.algo.as_str(), &h.value);
            r.params = p.clone();
            r.start_ms = Some(f.time_ms);
            r.end_ms = Some(f.time_ms + step);
            out.push(r);
        }
    }
    out
}

fn score(a: &Alignment) -> f64 {
    a.query_coverage.max(a.candidate_coverage).clamp(0.0, 1.0)
}

/// The stored `offset_ms` is "where b starts inside a" (schema v2). `q_in_c` is
/// candidate_time - query_time from aligning query with candidate. If the query is stored as
/// `a`, b = candidate starts at `query_time - candidate_time` = -q_in_c inside a.
fn stored_offset(query_id: i64, cand_id: i64, q_in_c: i64) -> i64 {
    if query_id < cand_id { -q_in_c } else { q_in_c }
}

/// What recording one video produced: file id, sampled frames, matches.
pub type VideoOutcome = (i64, usize, Vec<VideoMatch>);

/// Samples `path`, records its frame sequence and proposes stored videos that align with it.
pub fn record_video(
    store: &mut Store,
    path: &Path,
    exact: Option<&str>,
    cfg: &VideoCfg,
) -> Result<VideoOutcome, video::VideoSkip> {
    let frames = video::sample(path, cfg)?;
    let mut recs = Vec::new();
    if let Some(h) = exact {
        recs.push(HashRecord::whole(HashKind::of_blake3(h), "blake3", h));
    }
    recs.extend(frame_records(&frames, cfg));
    let rec = store
        .record_file(path, "video", exact, &recs)
        .map_err(video::VideoSkip::Failed)?;
    let q = align::sequences(&frames);
    let ids = crate::index::shortlist(
        store.conn(),
        &cfg.index,
        rec.file_id,
        &[(
            format!("video/{}", params(cfg)),
            frame_keys(&frames, cfg.index.video_bands),
            cfg.index.video_min_votes,
        )],
    )
    .map_err(video::VideoSkip::Failed)?;
    let others = match ids.as_deref() {
        Some([]) => Vec::new(),
        ids => stored_sequences(store, &params(cfg), Some(rec.file_id), ids)
            .map_err(video::VideoSkip::Failed)?,
    };
    let mut matches = Vec::new();
    for (id, p, c) in others {
        let Some(al) = align::align(&q, &c, cfg) else {
            continue;
        };
        let evidence = format!(
            "frames matched {} (recorded video {:.0}%, stored video {:.0}%); stored offset_ms = time in a where b starts",
            al.matched,
            al.query_coverage * 100.0,
            al.candidate_coverage * 100.0
        );
        propose::propose(
            store.conn(),
            &Proposal {
                a_file: rec.file_id,
                b_file: id,
                relation: al.relation.into(),
                score: score(&al),
                offset_ms: Some(stored_offset(rec.file_id, id, al.offset_ms)),
                length_ms: None,
                evidence,
            },
        )
        .map_err(video::VideoSkip::Failed)?;
        matches.push(VideoMatch {
            file_id: id,
            path: p,
            score: score(&al),
            alignment: al,
        });
    }
    Ok((rec.file_id, frames.len(), matches))
}

/// Video look-alike sequences for each video in `results`, recorded and aligned with the stored
/// ones unless `dry_run`. Non-video files are left to the image look-alike report. Without ffmpeg
/// every video is skipped with a plain reason. Returns plain lines for the report.
pub fn run(
    results: &[(std::path::PathBuf, Result<String, String>)],
    store: &mut Option<Store>,
    cfg: &VideoCfg,
    dry_run: bool,
) -> String {
    use crate::media::{Media, media_of};
    let mut out = String::new();
    let videos: Vec<_> = results
        .iter()
        .filter(|(p, _)| media_of(p) == Media::Video)
        .collect();
    if videos.is_empty() {
        return out;
    }
    if !cfg.enabled {
        return "video look-alike: off ([video] enabled = false)\n".into();
    }
    if video::find_ffmpeg(cfg).is_none() {
        return format!("video look-alike skipped: {}\n", video::VideoSkip::NoFfmpeg);
    }
    for (path, exact) in videos {
        let p = path.display();
        let exact = exact.as_ref().ok().map(String::as_str);
        if dry_run || store.is_none() {
            match video::sample(path, cfg) {
                Ok(frames) => out.push_str(&format!(
                    "video look-alike  {p}: {} frames sampled (dry run: nothing stored)\n",
                    frames.len()
                )),
                Err(e) => out.push_str(&format!("video look-alike skipped  {p}: {e}\n")),
            }
            continue;
        }
        let s = store.as_mut().expect("checked");
        match record_video(s, path, exact, cfg) {
            Ok((_, n, matches)) => {
                out.push_str(&format!("video look-alike  {p}: {n} frames sampled\n"));
                if matches.is_empty() {
                    out.push_str("   no similar video stored\n");
                }
                for m in &matches {
                    let a = &m.alignment;
                    out.push_str(&format!(
                        "   {}: {} (score {:.2}; offset {:+} ms = other_time - this_time; this {:.0}%, other {:.0}%); a proposal only, nothing merged\n",
                        a.relation,
                        m.path,
                        m.score,
                        a.offset_ms,
                        a.query_coverage * 100.0,
                        a.candidate_coverage * 100.0
                    ));
                }
            }
            Err(e) => out.push_str(&format!("video look-alike skipped  {p}: {e}\n")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::propose;
    use std::path::PathBuf;
    use std::process::Command;

    fn ffmpeg_available() -> bool {
        video::find_ffmpeg(&VideoCfg::default()).is_some()
    }

    /// A 24 s test video with content that changes over time (moving boxes and a timestamp).
    fn make_base(dir: &Path, name: &str) -> Option<PathBuf> {
        let p = dir.join(name);
        let ok = Command::new("ffmpeg")
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc2=size=320x180:rate=25")
            .args([
                "-t", "24", "-vf",
                "drawbox=x='mod(t*25\\,280)':y='60+40*sin(t*0.7)':w=30:h=30:color=red:t=fill,drawtext=text='%{pts\\:hms}':x=10:y=10:fontsize=20:fontcolor=white:box=1",
                "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
            ])
            .arg(&p)
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some(p)
    }

    fn make_base_other(dir: &Path) -> Option<PathBuf> {
        let p = dir.join("b.mp4");
        let ok = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
            ])
            .arg("mandelbrot=size=320x180:rate=25")
            .args([
                "-t",
                "24",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&p)
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some(p)
    }

    fn derive(base: &Path, name: &str, args: &[&str]) -> PathBuf {
        let p = base.parent().unwrap().join(name);
        let st = Command::new("ffmpeg")
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(base)
            .args(args)
            .args(["-c:v", "libx264", "-preset", "ultrafast"])
            .arg(&p)
            .status()
            .unwrap();
        assert!(st.success());
        p
    }

    #[test]
    fn missing_ffmpeg_is_a_graceful_skip() {
        let cfg = VideoCfg {
            ffmpeg: "/nonexistent/larry-test-ffmpeg".into(),
            ..Default::default()
        };
        let err = video::sample(Path::new("x.mp4"), &cfg).unwrap_err();
        assert_eq!(err, video::VideoSkip::NoFfmpeg);
        let mut store = None;
        let out = run(
            &[(PathBuf::from("x.mp4"), Ok("b3:00".into()))],
            &mut store,
            &cfg,
            false,
        );
        assert!(out.contains("ffmpeg not found"), "{out}");
    }

    #[test]
    fn a_reencode_a_middle_clip_and_another_video_get_the_right_proposals() {
        if !ffmpeg_available() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let Some(base) = make_base(d.path(), "a.mp4") else {
            return;
        };
        let reencoded = derive(&base, "a_low.mp4", &["-vf", "scale=214:120", "-crf", "32"]);
        let clip = derive(&base, "a_clip.mp4", &["-ss", "8", "-t", "8"]);
        let Some(other) = make_base_other(d.path()) else {
            return;
        };
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        let cfg = VideoCfg::default();
        record_video(&mut s, &base, None, &cfg).unwrap();
        let (_, n, m) = record_video(&mut s, &reencoded, None, &cfg).unwrap();
        assert!(n >= 20, "{n}");
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!(m[0].alignment.relation, propose::POSSIBLE_SAME);
        let (_, _, m) = record_video(&mut s, &clip, None, &cfg).unwrap();
        assert!(
            m.iter().all(|m| m.alignment.relation == propose::CLIP_OF),
            "{m:?}"
        );
        assert!(
            m.iter()
                .any(|m| (m.alignment.offset_ms - 8000).abs() <= 1000),
            "{m:?}"
        );
        let (_, _, m) = record_video(&mut s, &other, None, &cfg).unwrap();
        assert!(m.is_empty(), "{m:?}");
        // Stored offsets say where b starts inside a (a_file < b_file). The clip is the third
        // file recorded, so for (base, clip) a = base and the offset is +8 s; for (reencoded,
        // clip) a = reencoded.
        let mut st = s
            .conn()
            .prepare("SELECT a_file, b_file, offset_ms FROM proposals WHERE relation = 'clip_of' ORDER BY a_file")
            .unwrap();
        let rows: Vec<(i64, i64, i64)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2, "{rows:?}");
        for (a, b, off) in rows {
            assert!(a < b);
            assert!((off - 8000).abs() <= 1000, "{a} {b} {off}");
        }
    }

    #[test]
    fn dry_run_samples_but_stores_nothing() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("larry.db");
        let mut none = None;
        let out = run(
            &[(PathBuf::from("x.mp4"), Ok("b3:00".into()))],
            &mut none,
            &VideoCfg::default(),
            true,
        );
        assert!(out.contains("video look-alike"), "{out}");
        assert!(!db.exists());
    }

    #[test]
    fn stored_offset_says_where_b_starts_inside_a() {
        // Query (new file) is a clip starting 12 s into the candidate.
        assert_eq!(stored_offset(5, 2, 12_000), 12_000); // a = candidate 2, b = query 5
        assert_eq!(stored_offset(2, 5, 12_000), -12_000); // a = query 2, b = candidate 5
    }
}
