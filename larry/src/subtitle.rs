//! Subtitle-text hashes: each cue's normalised text gets a stable 64-bit hash, stored with the
//! cue's start time (kind `subtitle`, algo `cue64`, one row per cue). Two subtitle files are
//! aligned by their shared cue texts: the most common time difference between matching cues is
//! the offset; when that leaves many cues unmatched, a straight-line fit (time rate plus offset)
//! catches frame-rate conversions (25 vs 23.976 fps). The result is the same subtitles (perhaps
//! re-timed or re-formatted), a part of them (clip), or a partial overlap (close). Re-segmented
//! cues (two cues merged into one) do not match by cue; the text sketch (textsim.rs) covers them.
//!
//! Reads SubRip (`.srt`), WebVTT (`.vtt`) and SubStation (`.ass`, `.ssa`). Markup (`<i>`,
//! `{\an8}`, `\N`) is dropped before hashing, so the same words in another format still match.
use crate::propose::{CLIP_OF, NEAR_DUP, POSSIBLE_SAME};
use crate::textsim::{stable_hash, words};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;

/// Settings for subtitle-text hashes (`[subtitle]`).
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct SubtitleCfg {
    /// Hash subtitle files at all.
    pub enabled: bool,
    /// Cues with fewer words than this are not hashed (too common: "yes", "okay").
    pub min_words: usize,
    /// When fewer than this share of a file's cues have `min_words` words (a file of short lines),
    /// every cue is hashed instead, so the file can still be aligned and given an offset.
    pub short_cue_share: f64,
    /// Time difference (ms) within which matching cues count as agreeing with the offset.
    pub offset_tolerance_ms: i64,
    /// Share of cues matched for "same" or "clip".
    pub coverage_match: f64,
    /// Lower share for "close".
    pub coverage_close: f64,
    /// Cue-count ratio (smaller / larger) at or above which a full match is "same", else "clip".
    pub same_ratio: f64,
    /// Largest time-rate change tried by the straight-line fit (0.1 = 10%; 0 = offset only).
    pub max_rate_change: f64,
}

impl Default for SubtitleCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            min_words: 3,
            short_cue_share: 0.5,
            offset_tolerance_ms: 1000,
            coverage_match: 0.8,
            coverage_close: 0.3,
            same_ratio: 0.9,
            max_rate_change: 0.1,
        }
    }
}

/// One cue: start time and text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

/// Is this file a subtitle file (by extension)?
pub fn is_subtitle(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| matches!(e.as_str(), "srt" | "vtt" | "ass" | "ssa"))
}

/// `hh:mm:ss,mmm`, `hh:mm:ss.mmm`, `mm:ss.mmm` or ASS `h:mm:ss.cc` to milliseconds.
fn parse_time(s: &str) -> Option<i64> {
    let s = s.trim().replace(',', ".");
    let (hms, frac) = s.split_once('.').unwrap_or((s.as_str(), "0"));
    let parts: Vec<i64> = hms
        .split(':')
        .map(|p| p.trim().parse().ok())
        .collect::<Option<_>>()?;
    let secs = match parts.as_slice() {
        [h, m, s] => h * 3600 + m * 60 + s,
        [m, s] => m * 60 + s,
        _ => return None,
    };
    let frac: String = frac.chars().take_while(char::is_ascii_digit).collect();
    let ms = match frac.len() {
        0 => 0,
        1 => frac.parse::<i64>().ok()? * 100,
        2 => frac.parse::<i64>().ok()? * 10,
        _ => frac[..3].parse::<i64>().ok()?,
    };
    Some(secs * 1000 + ms)
}

/// Drops `<...>` and `{...}` markup and ASS line breaks.
fn strip_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0i32;
    for c in s.replace("\\N", " ").replace("\\n", " ").chars() {
        match c {
            '<' | '{' => depth += 1,
            '>' | '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// Parses SRT or VTT text (blocks with a `-->` timing line).
fn parse_srt_vtt(text: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((a, b)) = line.split_once("-->") else {
            continue;
        };
        let b = b.split_whitespace().next().unwrap_or("");
        let (Some(start_ms), Some(end_ms)) = (parse_time(a), parse_time(b)) else {
            continue;
        };
        let mut body = Vec::new();
        while let Some(l) = lines.peek() {
            if l.trim().is_empty() {
                break;
            }
            body.push(strip_markup(l));
            lines.next();
        }
        cues.push(Cue {
            start_ms,
            end_ms,
            text: body.join(" "),
        });
    }
    cues
}

/// Parses ASS/SSA `Dialogue:` lines (fields: Layer, Start, End, Style, Name, MarginL, MarginR,
/// MarginV, Effect, Text).
fn parse_ass(text: &str) -> Vec<Cue> {
    text.lines()
        .filter_map(|l| l.strip_prefix("Dialogue:"))
        .filter_map(|rest| {
            let f: Vec<&str> = rest.splitn(10, ',').collect();
            if f.len() < 10 {
                return None;
            }
            Some(Cue {
                start_ms: parse_time(f[1])?,
                end_ms: parse_time(f[2])?,
                text: strip_markup(f[9]),
            })
        })
        .collect()
}

/// Reads the cues of a subtitle file.
pub fn read_cues(path: &Path) -> Result<Vec<Cue>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let cues = if ext == "ass" || ext == "ssa" {
        parse_ass(&text)
    } else {
        parse_srt_vtt(&text)
    };
    if cues.is_empty() {
        return Err(format!("{}: no subtitle cues found", path.display()));
    }
    Ok(cues)
}

/// One hashed cue: start time and the hash of its normalised words.
pub type CueHash = (i64, u64);

/// Hashes cues with at least `min_words` words. A file where fewer than `short_cue_share` of the
/// cues are that long (single words and short lines) has every cue hashed.
pub fn cue_hashes(cues: &[Cue], cfg: &SubtitleCfg) -> Vec<CueHash> {
    let long = cues
        .iter()
        .filter(|c| words(&c.text).len() >= cfg.min_words)
        .count();
    let min_words = if (long as f64) < cfg.short_cue_share * cues.len() as f64 {
        1
    } else {
        cfg.min_words
    };
    cues.iter()
        .filter_map(|c| {
            let w = words(&c.text);
            (w.len() >= min_words).then(|| (c.start_ms, stable_hash(w.join(" ").as_bytes())))
        })
        .collect()
}

/// How two subtitle files align.
#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleAlignment {
    pub relation: &'static str,
    /// candidate_time - query_time * rate (ms), at query time 0.
    pub offset_ms: i64,
    /// Candidate time per query time (1.0 unless a frame-rate change was found).
    pub rate: f64,
    pub query_coverage: f64,
    pub candidate_coverage: f64,
}

/// Aligns query cue hashes with candidate cue hashes.
pub fn align(q: &[CueHash], c: &[CueHash], cfg: &SubtitleCfg) -> Option<SubtitleAlignment> {
    if q.is_empty() || c.is_empty() {
        return None;
    }
    let mut by_hash: HashMap<u64, Vec<i64>> = HashMap::new();
    for (t, h) in c {
        by_hash.entry(*h).or_default().push(*t);
    }
    // Offsets of every text match, bucketed by the tolerance; the fullest bucket wins.
    let tol = cfg.offset_tolerance_ms.max(1);
    let mut votes: HashMap<i64, Vec<i64>> = HashMap::new();
    for (tq, h) in q {
        for tc in by_hash.get(h).into_iter().flatten() {
            let d = tc - tq;
            votes.entry(d.div_euclid(tol)).or_default().push(d);
        }
    }
    let (bucket, _) = votes.iter().max_by_key(|(b, v)| {
        (
            v.len() + votes.get(&(**b + 1)).map_or(0, Vec::len),
            -b.abs(),
        )
    })?;
    let mut ds: Vec<i64> = votes[bucket]
        .iter()
        .chain(votes.get(&(bucket + 1)).into_iter().flatten())
        .copied()
        .collect();
    ds.sort_unstable();
    let offset = ds[ds.len() / 2];
    let mut q_by_hash: HashMap<u64, Vec<i64>> = HashMap::new();
    for (t, h) in q {
        q_by_hash.entry(*h).or_default().push(*t);
    }
    let cover = |rate: f64, off: f64| {
        let agrees = |tq: i64, tc: i64| (tc as f64 - (tq as f64 * rate + off)).abs() <= tol as f64;
        let qh = q
            .iter()
            .filter(|(tq, h)| {
                by_hash
                    .get(h)
                    .is_some_and(|ts| ts.iter().any(|tc| agrees(*tq, *tc)))
            })
            .count();
        let ch = c
            .iter()
            .filter(|(tc, h)| {
                q_by_hash
                    .get(h)
                    .is_some_and(|ts| ts.iter().any(|tq| agrees(*tq, *tc)))
            })
            .count();
        (qh as f64 / q.len() as f64, ch as f64 / c.len() as f64)
    };
    let mut best = (1.0, offset as f64, cover(1.0, offset as f64));
    if best.2.0.max(best.2.1) < cfg.coverage_match
        && cfg.max_rate_change > 0.0
        && let Some((rate, off)) = fit_line(q, &by_hash, &q_by_hash)
        && (rate - 1.0).abs() <= cfg.max_rate_change
    {
        let cov = cover(rate, off);
        if cov.0 + cov.1 > best.2.0 + best.2.1 {
            best = (rate, off, cov);
        }
    }
    let (rate, off, (query_coverage, candidate_coverage)) = best;
    if query_coverage < cfg.coverage_close && candidate_coverage < cfg.coverage_close {
        return None;
    }
    let ratio = q.len().min(c.len()) as f64 / q.len().max(c.len()) as f64;
    let relation =
        if query_coverage >= cfg.coverage_match && candidate_coverage >= cfg.coverage_match {
            if ratio >= cfg.same_ratio {
                POSSIBLE_SAME
            } else {
                CLIP_OF
            }
        } else if query_coverage >= cfg.coverage_match || candidate_coverage >= cfg.coverage_match {
            CLIP_OF
        } else {
            NEAR_DUP
        };
    Some(SubtitleAlignment {
        relation,
        offset_ms: off.round() as i64,
        rate,
        query_coverage,
        candidate_coverage,
    })
}

/// Least-squares line `candidate_time = rate * query_time + offset` through the cues whose text
/// occurs exactly once in each file. None with fewer than 3 such cues.
fn fit_line(
    q: &[CueHash],
    by_hash: &HashMap<u64, Vec<i64>>,
    q_by_hash: &HashMap<u64, Vec<i64>>,
) -> Option<(f64, f64)> {
    let pts: Vec<(f64, f64)> = q
        .iter()
        .filter(|(_, h)| q_by_hash.get(h).is_some_and(|v| v.len() == 1))
        .filter_map(|(tq, h)| match by_hash.get(h).map(Vec::as_slice) {
            Some([tc]) => Some((*tq as f64, *tc as f64)),
            _ => None,
        })
        .collect();
    if pts.len() < 3 {
        return None;
    }
    let n = pts.len() as f64;
    let (mx, my) = pts
        .iter()
        .fold((0.0, 0.0), |(a, b), (x, y)| (a + x / n, b + y / n));
    let (sxy, sxx) = pts.iter().fold((0.0, 0.0), |(a, b), (x, y)| {
        (a + (x - mx) * (y - my), b + (x - mx) * (x - mx))
    });
    (sxx > 0.0).then(|| (sxy / sxx, my - sxy / sxx * mx))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRT: &str = "1\n00:00:01,000 --> 00:00:02,500\n<i>Where are you going</i>\ntonight?\n\n2\n00:00:03,000 --> 00:00:04,000\nTo the old mill by the river.\n\n3\n00:00:05,000 --> 00:00:06,000\nYes.\n\n4\n00:00:07,000 --> 00:00:09,000\nThen take the lantern with you.\n";

    #[test]
    fn srt_vtt_and_ass_give_the_same_cue_hashes() {
        let cfg = SubtitleCfg::default();
        let srt = cue_hashes(&parse_srt_vtt(SRT), &cfg);
        let vtt = "WEBVTT\n\n00:01.000 --> 00:02.500 line:90%\nWhere are you going tonight?\n\n00:03.000 --> 00:04.000\nTo the old mill by the river.\n\n00:07.000 --> 00:09.000\n<c.yellow>Then take</c> the lantern with you.\n";
        let ass = "[Events]\nDialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,{\\i1}Where are you going\\Ntonight?\nDialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,To the old mill, by the river.\nDialogue: 0,0:00:07.00,0:00:09.00,Default,,0,0,0,,Then take the lantern with you.\n";
        assert_eq!(srt.len(), 3, "short cues are skipped");
        assert_eq!(cue_hashes(&parse_srt_vtt(vtt), &cfg), srt);
        assert_eq!(cue_hashes(&parse_ass(ass), &cfg), srt);
    }

    fn seq(n: usize, from: usize, shift_ms: i64) -> Vec<CueHash> {
        (from..from + n)
            .map(|i| {
                (
                    (i as i64) * 3000 + shift_ms,
                    stable_hash(format!("line {i}").as_bytes()),
                )
            })
            .collect()
    }

    #[test]
    fn a_retimed_copy_is_same_and_a_part_is_a_clip_with_its_offset() {
        let cfg = SubtitleCfg::default();
        let full = seq(100, 0, 0);
        let shifted = seq(100, 0, 2500);
        let a = align(&shifted, &full, &cfg).unwrap();
        assert_eq!(a.relation, POSSIBLE_SAME);
        assert!((a.offset_ms + 2500).abs() <= 1, "{a:?}");
        let part: Vec<CueHash> = seq(30, 40, 0)
            .iter()
            .map(|(t, h)| (t - 120_000, *h))
            .collect();
        let a = align(&part, &full, &cfg).unwrap();
        assert_eq!(a.relation, CLIP_OF);
        assert_eq!(a.offset_ms, 120_000);
        let drift: Vec<CueHash> = full
            .iter()
            .map(|(t, h)| ((*t as f64 * 25.0 / 23.976) as i64, *h))
            .collect();
        let a = align(&drift, &full, &cfg).unwrap();
        assert_eq!(a.relation, POSSIBLE_SAME, "{a:?}");
        assert!((a.rate - 23.976 / 25.0).abs() < 0.001, "{a:?}");
        let other: Vec<CueHash> = (0..100)
            .map(|i| (i * 3000, stable_hash(format!("other {i}").as_bytes())))
            .collect();
        assert_eq!(align(&other, &full, &cfg), None);
    }
}
