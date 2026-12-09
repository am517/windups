//! Text look-alike matching for text and subtitle files: a minhash sketch of the words
//! (textsim.rs), content-defined chunks (chunks.rs) and, for subtitles, one hash per cue
//! (subtitle.rs). A match opens a proposal (`possible_same`, `near_dup` or `clip_of`, with the
//! subtitle offset when cues align); the report names the byte ranges that changed against the
//! matched file. Nothing is merged.
//!
//! Stored rows: `text_sim`/`minhash` (one per file, a binary blob), `chunk`/`fastcdc` (one per chunk, with
//! `start_byte`/`end_byte`) and `subtitle`/`cue64` (one per cue, with `start_ms`/`end_ms`).
use crate::chunks::{self, Chunk, ChunkCfg, ChunkDiff};
use crate::index;
use crate::kinds::HashKind;
use crate::media::{Media, media_of};
use crate::propose::{self, Proposal};
use crate::store::{HashRecord, Store};
use crate::subtitle::{self, CueHash, SubtitleAlignment, SubtitleCfg};
use crate::textsim::{self, TextCfg, TextMatch};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// The text-related settings, grouped for this pass.
#[derive(Deserialize, Debug, Clone, Default)]
pub struct TextCfgs {
    pub text: TextCfg,
    pub chunk: ChunkCfg,
    pub subtitle: SubtitleCfg,
    /// The look-alike index settings.
    pub index: crate::index::IndexCfg,
}

/// What one file yields for matching.
#[derive(Debug, Clone, Default)]
pub struct TextPrint {
    pub sketch: Option<textsim::TextSketch>,
    pub chunks: Vec<Chunk>,
    pub cues: Vec<CueHash>,
}

/// One stored file that looks like the file just recorded.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLookalike {
    pub file_id: i64,
    pub path: String,
    pub text: Option<TextMatch>,
    pub cues: Option<SubtitleAlignment>,
    /// Byte ranges changed against the stored file (when both have chunks).
    pub changes: Option<ChunkDiff>,
}

impl TextLookalike {
    /// The relation proposed: the subtitle alignment wins (it knows the offset), else the text.
    pub fn relation(&self) -> &'static str {
        self.cues
            .as_ref()
            .map(|c| c.relation)
            .or(self.text.as_ref().map(|t| t.relation))
            .unwrap_or(propose::NEAR_DUP)
    }
}

fn sketch_params(cfg: &TextCfg) -> String {
    format!("k={};n={};le32", cfg.shingle_words, cfg.minhash_size)
}

const CUE_PARAMS: &str = "words";

/// Computes the text print of a file. Subtitle files are sketched on their cue text only.
pub fn text_print(path: &Path, cfg: &TextCfgs) -> Result<TextPrint, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if size > cfg.text.max_bytes {
        return Err(format!(
            "{} is larger than [text] max_bytes ({} bytes)",
            path.display(),
            cfg.text.max_bytes
        ));
    }
    let mut p = TextPrint::default();
    let words_of = if cfg.subtitle.enabled && subtitle::is_subtitle(path) {
        let cues = subtitle::read_cues(path)?;
        p.cues = subtitle::cue_hashes(&cues, &cfg.subtitle);
        cues.iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        String::from_utf8_lossy(&bytes).into_owned()
    };
    if cfg.text.enabled {
        p.sketch = Some(textsim::sketch(&words_of, &cfg.text));
    }
    if cfg.chunk.enabled {
        p.chunks = chunks::chunk_file(path, &cfg.chunk)?;
    }
    Ok(p)
}

fn records(p: &TextPrint, cfg: &TextCfgs) -> Vec<HashRecord> {
    let mut recs = Vec::new();
    if let Some(s) = &p.sketch {
        let mut r = HashRecord::whole(HashKind::TextSim, "minhash", "");
        r.blob = Some(textsim::to_blob(s));
        r.params = sketch_params(&cfg.text);
        recs.push(r);
    }
    let cp = chunks::params(&cfg.chunk);
    for c in &p.chunks {
        let mut r = HashRecord::whole(HashKind::Chunk, "fastcdc", &c.hash);
        r.params = cp.clone();
        r.start_byte = Some(c.start as i64);
        r.end_byte = Some((c.start + c.len) as i64);
        recs.push(r);
    }
    for (t, h) in &p.cues {
        let mut r = HashRecord::whole(HashKind::Subtitle, "cue64", &format!("{h:016x}"));
        r.params = CUE_PARAMS.into();
        r.start_ms = Some(*t);
        recs.push(r);
    }
    recs
}

/// Stored text prints of every other file (one query per row kind).
fn stored(
    store: &mut Store,
    skip: i64,
    cfg: &TextCfgs,
    ids: Option<&[i64]>,
) -> Result<Vec<(i64, String, TextPrint)>, String> {
    use std::collections::BTreeMap;
    let mut by: BTreeMap<i64, (String, TextPrint)> = BTreeMap::new();
    let mut st = store
        .conn()
        .prepare(&format!(
            "SELECT h.file_id, f.path, h.kind, h.value, h.start_ms, h.start_byte, h.end_byte
             FROM hashes h JOIN files f ON f.id = h.file_id
             WHERE h.file_id <> ?1 AND ((h.kind = 'text_sim' AND h.algo = 'minhash' AND h.params = ?2)
                OR (h.kind = 'chunk' AND h.algo = 'fastcdc' AND h.params = ?3)
                OR (h.kind = 'subtitle' AND h.algo = 'cue64' AND h.params = ?4)){}
             ORDER BY h.file_id, h.start_byte, h.start_ms",
            crate::index::file_filter(ids)
        ))
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map(
            rusqlite::params![
                skip,
                sketch_params(&cfg.text),
                chunks::params(&cfg.chunk),
                CUE_PARAMS
            ],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    crate::store::value_of(r, 3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            },
        )
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (id, path, kind, (value, blob), ms, sb, eb) = row.map_err(|e| e.to_string())?;
        let e = by.entry(id).or_insert_with(|| (path, TextPrint::default()));
        match kind.as_str() {
            "text_sim" => e.1.sketch = blob.as_deref().and_then(textsim::from_blob),
            "chunk" => e.1.chunks.push(Chunk {
                start: sb.max(0) as u64,
                len: (eb - sb).max(0) as u64,
                hash: value,
            }),
            _ => {
                if let Ok(h) = u64::from_str_radix(&value, 16) {
                    e.1.cues.push((ms, h));
                }
            }
        }
    }
    Ok(by.into_iter().map(|(id, (p, t))| (id, p, t)).collect())
}

/// Compares two text prints; None when they do not look alike.
pub fn compare(
    a: &TextPrint,
    b: &TextPrint,
    cfg: &TextCfgs,
) -> Option<(Option<TextMatch>, Option<SubtitleAlignment>)> {
    let text = match (&a.sketch, &b.sketch) {
        (Some(x), Some(y)) => textsim::compare(x, y, &cfg.text),
        _ => None,
    };
    let cues = subtitle::align(&a.cues, &b.cues, &cfg.subtitle);
    (text.is_some() || cues.is_some()).then_some((text, cues))
}

/// What recording one file's text produced: file id, rows stored, look-alikes.
pub type TextOutcome = (i64, usize, Vec<TextLookalike>);

/// Records the text print of `path` and proposes stored files that look alike.
pub fn record_text(
    store: &mut Store,
    path: &Path,
    exact: Option<&str>,
    cfg: &TextCfgs,
) -> Result<TextOutcome, String> {
    let print = text_print(path, cfg)?;
    let mut recs = records(&print, cfg);
    if let Some(h) = exact {
        recs.insert(0, HashRecord::whole(HashKind::of_blake3(h), "blake3", h));
    }
    let rec = store.record_file(path, media_of(path).as_str(), exact, &recs)?;
    let mut spaces = Vec::new();
    if let Some(s) = &print.sketch {
        spaces.push((
            cfg.index.text_space(&sketch_params(&cfg.text)),
            index::minhash_keys(&s.minhash, cfg.index.text_rows()),
            1,
        ));
    }
    if !print.cues.is_empty() {
        spaces.push((
            format!("subtitle/cue64/{CUE_PARAMS}"),
            index::sequence_keys(print.cues.iter().map(|(_, h)| *h)),
            cfg.index.subtitle_min_votes,
        ));
    }
    let ids = index::shortlist(store.conn(), &cfg.index, rec.file_id, &spaces)?;
    let others = match ids.as_deref() {
        Some([]) => Vec::new(),
        ids => stored(store, rec.file_id, cfg, ids)?,
    };
    let mut out = Vec::new();
    for (id, p, other) in others {
        let Some((text, cues)) = compare(&print, &other, cfg) else {
            continue;
        };
        let changes = (!print.chunks.is_empty() && !other.chunks.is_empty()).then(|| {
            let mut d = chunks::diff(&other.chunks, &print.chunks);
            chunks::refine(&mut d, Path::new(&p), path);
            d
        });
        let m = TextLookalike {
            file_id: id,
            path: p,
            text,
            cues,
            changes,
        };
        let offset = m.cues.as_ref().map(|c| {
            if rec.file_id < id {
                -c.offset_ms
            } else {
                c.offset_ms
            }
        });
        propose::propose(
            store.conn(),
            &Proposal {
                a_file: rec.file_id,
                b_file: id,
                relation: m.relation().into(),
                score: m
                    .text
                    .as_ref()
                    .map_or(1.0, |t| t.jaccard.max(t.containment)),
                offset_ms: offset,
                length_ms: None,
                evidence: evidence(&m),
            },
        )?;
        out.push(m);
    }
    Ok((rec.file_id, recs.len(), out))
}

/// One line of evidence: overlap, cue alignment and changed byte ranges.
pub fn evidence(m: &TextLookalike) -> String {
    let mut parts = Vec::new();
    if let Some(t) = &m.text {
        parts.push(format!(
            "word overlap {:.0}%, smaller text contained {:.0}%",
            t.jaccard * 100.0,
            t.containment * 100.0
        ));
    }
    if let Some(c) = &m.cues {
        let rate = if (c.rate - 1.0).abs() > 0.0005 {
            format!(", time rate {:.4}", c.rate)
        } else {
            String::new()
        };
        parts.push(format!(
            "subtitle cues aligned at {:+} ms{rate} (this {:.0}%, other {:.0}%)",
            c.offset_ms,
            c.query_coverage * 100.0,
            c.candidate_coverage * 100.0
        ));
    }
    if let Some(d) = &m.changes {
        parts.push(changes_line(d));
    }
    parts.join("; ")
}

/// "changed: bytes 100-300 added, 120-200 removed (old)" or "unchanged chunks".
pub fn changes_line(d: &ChunkDiff) -> String {
    let fmt = |v: &[(u64, u64)]| {
        let mut s: Vec<String> = v
            .iter()
            .take(5)
            .map(|(a, n)| format!("{a}-{}", a + n))
            .collect();
        if v.len() > 5 {
            s.push(format!("and {} more", v.len() - 5));
        }
        s.join(", ")
    };
    if d.added.is_empty() && d.removed.is_empty() {
        return "every chunk unchanged".into();
    }
    let mut s = format!("{} bytes unchanged", d.kept_bytes);
    if !d.added.is_empty() {
        s.push_str(&format!("; new bytes {}", fmt(&d.added)));
    }
    if !d.removed.is_empty() {
        s.push_str(&format!("; dropped old bytes {}", fmt(&d.removed)));
    }
    s
}

/// Text prints for each text or subtitle file in `results`, recorded and matched unless
/// `dry_run`. Returns plain report lines.
pub fn run(
    results: &[(PathBuf, Result<String, String>)],
    store: &mut Option<Store>,
    cfg: &TextCfgs,
    dry_run: bool,
) -> String {
    let mut out = String::new();
    let files: Vec<_> = results
        .iter()
        .filter(|(p, _)| media_of(p) == Media::Text)
        .collect();
    if files.is_empty() {
        return out;
    }
    if !cfg.text.enabled && !cfg.chunk.enabled && !cfg.subtitle.enabled {
        return "text look-alike: off ([text], [chunk] and [subtitle] disabled)\n".into();
    }
    for (path, exact) in files {
        let p = path.display();
        let exact = exact.as_ref().ok().map(String::as_str);
        let Some(s) = store.as_mut().filter(|_| !dry_run) else {
            match text_print(path, cfg) {
                Ok(t) => out.push_str(&format!(
                    "text look-alike  {p}: {} chunks, {} subtitle cues (dry run: nothing stored)\n",
                    t.chunks.len(),
                    t.cues.len()
                )),
                Err(e) => out.push_str(&format!("text look-alike skipped  {p}: {e}\n")),
            }
            continue;
        };
        match record_text(s, path, exact, cfg) {
            Ok((_, n, ms)) => {
                out.push_str(&format!("text look-alike  {p}: {n} hash rows\n"));
                if ms.is_empty() {
                    out.push_str("   no similar text stored\n");
                }
                for m in &ms {
                    out.push_str(&format!(
                        "   {}: {} ({}); a proposal only, nothing merged\n",
                        m.relation(),
                        m.path,
                        evidence(m)
                    ));
                }
            }
            Err(e) => out.push_str(&format!("text look-alike skipped  {p}: {e}\n")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::propose::{CLIP_OF, NEAR_DUP, POSSIBLE_SAME};

    fn words(seed: u64, n: usize) -> String {
        (0..n as u64)
            .map(|i| {
                format!(
                    "w{}",
                    textsim::stable_hash(&(seed * 100_000 + i).to_le_bytes()) % 5000
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn srt(lines: &[String], shift_ms: i64) -> String {
        lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let t = i as i64 * 3000 + 1000 + shift_ms;
                let ts = |ms: i64| {
                    format!(
                        "00:{:02}:{:02},{:03}",
                        ms / 60_000,
                        ms / 1000 % 60,
                        ms % 1000
                    )
                };
                format!("{}\n{} --> {}\n{l}\n\n", i + 1, ts(t), ts(t + 2000))
            })
            .collect()
    }

    #[test]
    fn two_subtitle_files_shifted_by_two_seconds_report_the_offset_even_with_short_cues() {
        let d = tempfile::tempdir().unwrap();
        let cfg = TextCfgs::default();
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        // Single-word cues, and normal ones.
        let short: Vec<String> = (0..12).map(|i| format!("Word{i}")).collect();
        let long: Vec<String> = (0..12).map(|i| words(i + 40, 6)).collect();
        for (name, lines) in [("short", short), ("long", long)] {
            let (a, b) = (
                d.path().join(format!("{name}1.srt")),
                d.path().join(format!("{name}2.srt")),
            );
            std::fs::write(&a, srt(&lines, 0)).unwrap();
            std::fs::write(&b, srt(&lines, 2000)).unwrap();
            record_text(&mut s, &a, None, &cfg).unwrap();
            let (_, _, m) = record_text(&mut s, &b, None, &cfg).unwrap();
            let c = m
                .iter()
                .find(|m| m.path.ends_with(&format!("{name}1.srt")))
                .and_then(|m| m.cues.as_ref())
                .unwrap_or_else(|| panic!("{name}: no cue alignment in {m:?}"));
            assert_eq!(c.offset_ms, -2000, "{name}");
            assert!(evidence(&m[0]).contains("subtitle cues aligned at -2000 ms"));
        }
    }

    #[test]
    fn a_text_with_one_line_appended_reports_the_old_bytes_unchanged_and_only_the_tail_new() {
        let d = tempfile::tempdir().unwrap();
        let cfg = TextCfgs::default();
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        let old = words(3, 70);
        let (a, b) = (d.path().join("t1.txt"), d.path().join("t2.txt"));
        std::fs::write(&a, &old).unwrap();
        std::fs::write(&b, format!("{old}\nan extra last line")).unwrap();
        record_text(&mut s, &a, None, &cfg).unwrap();
        let (_, _, m) = record_text(&mut s, &b, None, &cfg).unwrap();
        let e = evidence(&m[0]);
        let n = old.len();
        assert!(
            e.contains(&format!("{n} bytes unchanged; new bytes {n}-{}", n + 19)),
            "{e}"
        );
        assert!(!e.contains("dropped old bytes"), "{e}");
    }

    #[test]
    fn edited_text_is_near_dup_with_its_changed_bytes_and_other_text_is_not() {
        let d = tempfile::tempdir().unwrap();
        let base = words(1, 6000);
        let edited = format!(
            "{}\n{}\n{}",
            &base[..base.len() / 2],
            words(7, 1500),
            &base[base.len() / 2..]
        );
        let (a, b, c) = (
            d.path().join("a.txt"),
            d.path().join("b.txt"),
            d.path().join("c.md"),
        );
        std::fs::write(&a, &base).unwrap();
        std::fs::write(&b, &edited).unwrap();
        std::fs::write(&c, words(2, 6000)).unwrap();
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        let cfg = TextCfgs::default();
        record_text(&mut s, &a, None, &cfg).unwrap();
        let (_, _, m) = record_text(&mut s, &b, None, &cfg).unwrap();
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!(m[0].relation(), NEAR_DUP);
        let ch = m[0].changes.as_ref().unwrap();
        assert_eq!(ch.added.len(), 1, "one changed region: {ch:?}");
        let (start, len) = ch.added[0];
        let ins = base.len() as u64 / 2;
        assert!(start <= ins && start + len >= ins + 1500 * 4, "{ch:?}");
        assert!(evidence(&m[0]).contains("new bytes"));
        let (_, _, m) = record_text(&mut s, &c, None, &cfg).unwrap();
        assert!(m.is_empty(), "{m:?}");
        assert_eq!(propose::list(s.conn()).unwrap().len(), 1);
    }

    #[test]
    fn retimed_and_clipped_subtitles_are_proposed_with_offsets() {
        let d = tempfile::tempdir().unwrap();
        let lines: Vec<String> = (0..120).map(|i| words(100 + i, 6)).collect();
        let (a, b, c) = (
            d.path().join("a.srt"),
            d.path().join("b.srt"),
            d.path().join("c.srt"),
        );
        std::fs::write(&a, srt(&lines, 0)).unwrap();
        std::fs::write(&b, srt(&lines, 4000)).unwrap();
        std::fs::write(&c, srt(&lines[40..70], 0)).unwrap();
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        let cfg = TextCfgs::default();
        let (_, n, _) = record_text(&mut s, &a, None, &cfg).unwrap();
        assert!(n >= 121, "{n}");
        let (_, _, m) = record_text(&mut s, &b, None, &cfg).unwrap();
        assert_eq!(m[0].relation(), POSSIBLE_SAME);
        assert_eq!(m[0].cues.as_ref().unwrap().offset_ms, -4000);
        let (_, _, m) = record_text(&mut s, &c, None, &cfg).unwrap();
        assert_eq!(m.len(), 2, "{m:?}");
        assert!(m.iter().all(|m| m.relation() == CLIP_OF), "{m:?}");
        assert!(
            m.iter()
                .any(|m| m.cues.as_ref().unwrap().offset_ms == 120_000),
            "{m:?}"
        );
    }

    #[test]
    fn dry_run_stores_nothing() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a.txt");
        std::fs::write(&a, words(1, 500)).unwrap();
        let mut none = None;
        let out = run(
            &[(a, Ok("b3:00".into()))],
            &mut none,
            &TextCfgs::default(),
            true,
        );
        assert!(out.contains("dry run"), "{out}");
        assert!(!d.path().join("larry.db").exists());
    }
}
