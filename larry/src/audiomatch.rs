//! Aligning two audio fingerprints: same, clip (with offset) or close.
//!
//! `rusty_chromaprint::match_fingerprints` returns the similar segments of two fingerprints, each
//! with a score (0 = identical, 32 = unrelated; lower is better). Segments with a score above
//! `[audio] max_segment_score` are ignored. The matched time on each side, divided by that side's
//! length, is its coverage. Relations are proposals only, never merges.
use crate::audio::{AudioCfg, item_seconds};
use crate::propose::{CLIP_OF, NEAR_DUP, POSSIBLE_SAME};
use rusty_chromaprint::{Configuration, match_fingerprints};

/// The result of aligning a query fingerprint with a candidate fingerprint.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioAlignment {
    /// One of `possible_same`, `clip_of`, `near_dup`.
    pub relation: &'static str,
    /// candidate_time - query_time (ms), from the longest matched segment.
    pub offset_ms: i64,
    /// Share of the query covered by matched segments.
    pub query_coverage: f64,
    /// Share of the candidate covered by matched segments.
    pub candidate_coverage: f64,
    /// Score of the longest matched segment (lower is better).
    pub score: f64,
}

/// Aligns query `q` with candidate `c`. `None` when no segment is good enough or neither side
/// reaches `coverage_close`.
pub fn align_audio(q: &[u32], c: &[u32], cfg: &AudioCfg) -> Option<AudioAlignment> {
    if q.is_empty() || c.is_empty() {
        return None;
    }
    let config = Configuration::default();
    let segments = match_fingerprints(q, c, &config).ok()?;
    let good: Vec<_> = segments
        .iter()
        .filter(|s| s.score <= cfg.max_segment_score)
        .collect();
    if good.is_empty() {
        return None;
    }
    let item = item_seconds();
    let matched_items: usize = good.iter().map(|s| s.items_count).sum();
    let query_coverage = (matched_items as f64 / q.len() as f64).min(1.0);
    let candidate_coverage = (matched_items as f64 / c.len() as f64).min(1.0);
    if query_coverage < cfg.coverage_close && candidate_coverage < cfg.coverage_close {
        return None;
    }
    let longest = good
        .iter()
        .max_by_key(|s| s.items_count)
        .expect("non-empty");
    let offset_ms =
        ((longest.offset2 as f64 - longest.offset1 as f64) * item * 1000.0).round() as i64;
    let dur_ratio = q.len().min(c.len()) as f64 / q.len().max(c.len()) as f64;
    let relation =
        if query_coverage >= cfg.coverage_match && candidate_coverage >= cfg.coverage_match {
            if dur_ratio >= cfg.same_duration_ratio {
                POSSIBLE_SAME
            } else {
                CLIP_OF
            }
        } else if query_coverage >= cfg.coverage_match || candidate_coverage >= cfg.coverage_match {
            CLIP_OF
        } else {
            NEAR_DUP
        };
    Some(AudioAlignment {
        relation,
        offset_ms,
        query_coverage,
        candidate_coverage,
        score: longest.score,
    })
}
