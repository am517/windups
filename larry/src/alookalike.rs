//! Audio look-alike matching: fingerprint a file's audio (audio.rs), store it, and align it with
//! the other stored audio fingerprints (audiomatch.rs). A match opens a proposal: `possible_same`,
//! `clip_of` (with `offset_ms`) or `near_dup` ("close"). Nothing is merged.
//!
//! Audio files and videos (their audio track) are fingerprinted. The fingerprint is one `hashes`
//! row of kind `audio`, algo `chromaprint`.
use crate::audio::{self, AudioCfg};
use crate::audiomatch::{self, AudioAlignment};
use crate::kinds::HashKind;
use crate::media::{Media, media_of};
use crate::propose::{self, Proposal};
use crate::store::{HashRecord, Store};
use std::path::Path;

/// Settings string stored with audio fingerprints.
pub const PARAMS: &str = "chromaprint=test2";

/// Another stored file whose audio aligns with the one just recorded.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioMatch {
    pub file_id: i64,
    pub path: String,
    pub alignment: AudioAlignment,
}

/// Stored audio fingerprints, except `skip`.
fn stored(
    store: &mut Store,
    skip: i64,
    ids: Option<&[i64]>,
) -> Result<Vec<(i64, String, Vec<u32>)>, String> {
    let mut st = store
        .conn()
        .prepare(&format!(
            "SELECT h.file_id, f.path, h.value FROM hashes h JOIN files f ON f.id = h.file_id
             WHERE h.kind = 'audio' AND h.algo = 'chromaprint' AND h.params = ?1 AND h.file_id <> ?2{}
             ORDER BY h.file_id",
            crate::index::file_filter(ids)
        ))
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map(rusqlite::params![PARAMS, skip], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        let (id, path, value) = row.map_err(|e| e.to_string())?;
        if let Some(items) = audio::from_hex(&value) {
            out.push((id, path, items));
        }
    }
    Ok(out)
}

/// What recording one file's audio produced: file id, fingerprint items, matches.
pub type AudioOutcome = (i64, usize, Vec<AudioMatch>);

/// Fingerprints the audio of `path`, records it and proposes stored files whose audio aligns.
pub fn record_audio(
    store: &mut Store,
    path: &Path,
    exact: Option<&str>,
    cfg: &AudioCfg,
) -> Result<AudioOutcome, audio::AudioSkip> {
    let fp = audio::fingerprint(path, cfg)?;
    let mut recs = Vec::new();
    if let Some(h) = exact {
        recs.push(HashRecord::whole(HashKind::of_blake3(h), "blake3", h));
    }
    let mut r = HashRecord::whole(HashKind::Audio, "chromaprint", &audio::to_hex(&fp.items));
    r.params = PARAMS.into();
    recs.push(r);
    let rec = store
        .record_file(path, media_of(path).as_str(), exact, &recs)
        .map_err(audio::AudioSkip::Undecodable)?;
    let space = (
        format!("audio/chromaprint/{PARAMS}"),
        crate::index::audio_keys(&fp.items, cfg.index.audio_sample),
        cfg.index.audio_min_votes,
    );
    let ids = crate::index::shortlist(store.conn(), &cfg.index, rec.file_id, &[space])
        .map_err(audio::AudioSkip::Undecodable)?;
    let mut matches = Vec::new();
    let others = match ids.as_deref() {
        Some([]) => Vec::new(),
        ids => stored(store, rec.file_id, ids).map_err(audio::AudioSkip::Undecodable)?,
    };
    for (id, p, other) in others {
        let Some(al) = audiomatch::align_audio(&fp.items, &other, cfg) else {
            continue;
        };
        // Stored offset_ms is "where b starts inside a" (schema v2), a_file < b_file.
        let offset = if rec.file_id < id {
            -al.offset_ms
        } else {
            al.offset_ms
        };
        let evidence = format!(
            "audio segment score {:.2} (lower is better); covered: recorded {:.0}%, stored {:.0}%",
            al.score,
            al.query_coverage * 100.0,
            al.candidate_coverage * 100.0
        );
        propose::propose(
            store.conn(),
            &Proposal {
                a_file: rec.file_id,
                b_file: id,
                relation: al.relation.into(),
                score: (1.0 - al.score / 32.0).clamp(0.0, 1.0),
                offset_ms: Some(offset),
                length_ms: None,
                evidence,
            },
        )
        .map_err(audio::AudioSkip::Undecodable)?;
        matches.push(AudioMatch {
            file_id: id,
            path: p,
            alignment: al,
        });
    }
    Ok((rec.file_id, fp.items.len(), matches))
}

/// Audio fingerprints for each audio or video file in `results`, recorded and aligned unless
/// `dry_run`. Other files are left to the other look-alike passes. Returns plain report lines.
pub fn run(
    results: &[(std::path::PathBuf, Result<String, String>)],
    store: &mut Option<Store>,
    cfg: &AudioCfg,
    dry_run: bool,
) -> String {
    let mut out = String::new();
    let files: Vec<_> = results
        .iter()
        .filter(|(p, _)| matches!(media_of(p), Media::Audio | Media::Video))
        .collect();
    if files.is_empty() {
        return out;
    }
    if !cfg.enabled {
        return "audio look-alike: off ([audio] enabled = false)\n".into();
    }
    for (path, exact) in files {
        let p = path.display();
        let exact = exact.as_ref().ok().map(String::as_str);
        if dry_run || store.is_none() {
            match audio::fingerprint(path, cfg) {
                Ok(fp) => out.push_str(&format!(
                    "audio look-alike  {p}: {} fingerprint items, decoder {} (dry run: nothing stored)\n",
                    fp.items.len(),
                    fp.decoder
                )),
                Err(e) => out.push_str(&format!("audio look-alike skipped  {p}: {e}\n")),
            }
            continue;
        }
        let s = store.as_mut().expect("checked");
        match record_audio(s, path, exact, cfg) {
            Ok((_, n, matches)) => {
                out.push_str(&format!("audio look-alike  {p}: {n} fingerprint items\n"));
                if matches.is_empty() {
                    out.push_str("   no similar audio stored\n");
                }
                for m in &matches {
                    let a = &m.alignment;
                    out.push_str(&format!(
                        "   {}: {} (segment score {:.2}; offset {:+} ms = other_time - this_time; this {:.0}%, other {:.0}%); a proposal only, nothing merged\n",
                        a.relation,
                        m.path,
                        a.score,
                        a.offset_ms,
                        a.query_coverage * 100.0,
                        a.candidate_coverage * 100.0
                    ));
                }
            }
            Err(e) => out.push_str(&format!("audio look-alike skipped  {p}: {e}\n")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    /// A 40 s "song": a melody of notes from a scale with a beat, different for each seed.
    fn song(dir: &Path, name: &str, seed: u32) -> PathBuf {
        let p = dir.join(name);
        let f1 = 180 + 45 * seed;
        let f2 = 400 + 90 * seed;
        let expr = format!(
            "0.4*sin(2*PI*t*({f1}+60*sin(2*PI*t*{m})))*(0.6+0.4*sin(2*PI*t*0.9))+0.2*sin(2*PI*t*({f2}+30*cos(2*PI*t*0.53)))+0.3*sin(2*PI*t*70)*lt(mod(t\\,{b})\\,0.12)",
            m = 0.3 + 0.2 * seed as f64,
            b = 0.5 + 0.1 * seed as f64
        );
        let st = Command::new("ffmpeg")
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
            .arg(format!("aevalsrc='{expr}':s=44100:d=40"))
            .args(["-c:a", "pcm_s16le"])
            .arg(&p)
            .status()
            .unwrap();
        assert!(st.success());
        p
    }

    fn derive(base: &Path, name: &str, args: &[&str]) -> PathBuf {
        let p = base.parent().unwrap().join(name);
        let st = Command::new("ffmpeg")
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(base)
            .args(args)
            .arg(&p)
            .status()
            .unwrap();
        assert!(st.success());
        p
    }

    #[test]
    fn hex_round_trip() {
        let items = vec![0u32, 1, 0xDEAD_BEEF, u32::MAX];
        assert_eq!(audio::from_hex(&audio::to_hex(&items)), Some(items));
        assert_eq!(audio::from_hex("abc"), None);
    }

    #[test]
    fn a_reencode_a_middle_clip_and_another_song_get_the_right_proposals() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let a = song(d.path(), "a.wav", 0);
        let mp3 = derive(&a, "a_64.mp3", &["-c:a", "libmp3lame", "-b:a", "64k"]);
        let clip = derive(
            &a,
            "a_clip.mp3",
            &["-ss", "15", "-t", "15", "-c:a", "libmp3lame"],
        );
        let b = song(d.path(), "b.wav", 3);
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        let cfg = AudioCfg::default();
        record_audio(&mut s, &a, None, &cfg).unwrap();
        let (_, n, m) = record_audio(&mut s, &mp3, None, &cfg).unwrap();
        assert!(n > 250, "{n}");
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!(m[0].alignment.relation, propose::POSSIBLE_SAME);
        let (_, _, m) = record_audio(&mut s, &clip, None, &cfg).unwrap();
        assert!(!m.is_empty(), "clip not matched");
        assert!(
            m.iter().all(|m| m.alignment.relation == propose::CLIP_OF),
            "{m:?}"
        );
        assert!(
            m.iter()
                .any(|m| (m.alignment.offset_ms - 15_000).abs() <= 1000),
            "{m:?}"
        );
        let (_, _, m) = record_audio(&mut s, &b, None, &cfg).unwrap();
        assert!(m.is_empty(), "{m:?}");
    }

    #[test]
    fn unsupported_audio_is_a_graceful_skip() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("junk.mp3");
        std::fs::write(&p, b"not audio at all").unwrap();
        let cfg = AudioCfg {
            ffmpeg: "/nonexistent/larry-test-ffmpeg".into(),
            ..Default::default()
        };
        assert!(audio::fingerprint(&p, &cfg).is_err());
        let mut none = None;
        let out = run(&[(p, Ok("b3:00".into()))], &mut none, &cfg, true);
        assert!(out.contains("skipped"), "{out}");
        assert!(!d.path().join("larry.db").exists());
    }
}
