//! Sequence alignment of timed frame-hash sequences: is A the same as B, is A a clip of B (and
//! where does it start), or is A close to B?
//!
//! Method (two steps):
//! 1. Offset: for every whole-step offset `k` where at least `min_overlap` of the shorter video
//!    overlaps, take the mean bits differing per overlapping frame pair (averaged over the
//!    algorithms both have). The offset with the lowest mean is the alignment; ties go to the
//!    offset nearest zero. Using the mean, not a count of agreeing frames, keeps the right offset
//!    when one algorithm barely changes over a repetitive video.
//! 2. Coverage: at that offset, a frame pair matches when at least one shared algorithm is within
//!    its frame threshold (`[video.frame_distance]`). The longest matched run (allowing up to
//!    `max_gap_frames` misses in a row) gives each side's coverage.
//!
//! Relations (proposals only, never merges):
//! - `possible_same`: both sequences are well covered and the durations are similar;
//! - `clip_of`: the shorter sequence is well covered inside the longer one; `offset_ms` is where
//!   `offset_ms` = candidate_time - query_time;
//! - `near_dup` ("close"): partly covered (a recut or different edit).
use crate::propose::{CLIP_OF, NEAR_DUP, POSSIBLE_SAME};
use crate::video::{FrameHashes, VideoCfg};
use std::collections::HashMap;

/// One timed hash sequence for one algorithm: `(time_ms, hex hash)`.
pub type Sequence = Vec<(i64, String)>;

/// The timed sequences of one video, by algorithm.
pub type Sequences = HashMap<String, Sequence>;

/// The result of aligning a query sequence with a candidate sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct Alignment {
    /// One of `possible_same`, `clip_of`, `near_dup`.
    pub relation: &'static str,
    /// candidate_time - query_time at the best alignment (ms).
    pub offset_ms: i64,
    /// Share of the query's frames matched at that offset.
    pub query_coverage: f64,
    /// Share of the candidate's frames matched at that offset.
    pub candidate_coverage: f64,
    /// Matched query frames.
    pub matched: usize,
}

/// Groups sampled frames by algorithm into sequences.
pub fn sequences(frames: &[FrameHashes]) -> Sequences {
    let mut m = Sequences::new();
    for f in frames {
        for h in &f.hashes {
            m.entry(h.algo.as_str().to_string())
                .or_default()
                .push((f.time_ms, h.value.clone()));
        }
    }
    m
}

/// The same, from each frame's mirrored hashes (mirror.rs).
pub fn mirrored_sequences(frames: &[FrameHashes]) -> Sequences {
    let mut m = Sequences::new();
    for f in frames {
        for h in &f.mirrored {
            m.entry(h.algo.as_str().to_string())
                .or_default()
                .push((f.time_ms, h.value.clone()));
        }
    }
    m
}

/// Bits differing between the frames at `qi` and `ci`, per shared algorithm.
fn frame_distances(q: &Sequences, c: &Sequences, qi: usize, ci: usize) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    for (algo, qs) in q {
        let Some(cs) = c.get(algo) else { continue };
        let (Some((_, qh)), Some((_, ch))) = (qs.get(qi), cs.get(ci)) else {
            continue;
        };
        if let Some(d) = crate::image::distance(qh, ch) {
            out.push((algo.clone(), d));
        }
    }
    out
}

/// Mean bits differing over the shared algorithms (for choosing the offset).
fn mean_distance(q: &Sequences, c: &Sequences, qi: usize, ci: usize) -> Option<f32> {
    let ds = frame_distances(q, c, qi, ci);
    (!ds.is_empty()).then(|| ds.iter().map(|(_, d)| *d as f32).sum::<f32>() / ds.len() as f32)
}

/// Do two frames agree? At least one shared algorithm is within its own frame threshold
/// (`[video.frame_distance]`). One algorithm agreeing is enough because a whole run of frames
/// must agree at one offset; the benchmark found this catches letterboxed copies that requiring
/// both algorithms misses, with no false match between different videos.
fn frames_agree(q: &Sequences, c: &Sequences, qi: usize, ci: usize, cfg: &VideoCfg) -> bool {
    frame_distances(q, c, qi, ci)
        .iter()
        .any(|(algo, d)| *d <= cfg.frame_distance.for_algo(algo, cfg.frame_max_distance))
}

fn len_of(m: &Sequences) -> usize {
    m.values().map(Vec::len).max().unwrap_or(0)
}

fn time_of(m: &Sequences, i: usize) -> i64 {
    m.values()
        .find_map(|s| s.get(i).map(|(t, _)| *t))
        .unwrap_or(0)
}

/// Longest run of matched frames, allowing up to `gap` unmatched frames in a row inside it.
/// Only matched frames are counted.
fn longest_run(m: &[bool], gap: usize) -> usize {
    let mut best = 0;
    for i in 0..m.len() {
        let (mut hits, mut misses) = (0usize, 0usize);
        for &x in &m[i..] {
            if x {
                hits += 1;
                misses = 0;
            } else {
                misses += 1;
                if misses > gap {
                    break;
                }
            }
        }
        best = best.max(hits);
    }
    best
}

/// Aligns query `q` with candidate `c`. `None` when nothing reaches `coverage_close`.
pub fn align(
    q: &HashMap<String, Sequence>,
    c: &HashMap<String, Sequence>,
    cfg: &VideoCfg,
) -> Option<Alignment> {
    let (nq, nc) = (len_of(q), len_of(c));
    if nq == 0 || nc == 0 {
        return None;
    }
    // 1. choose the offset with the lowest mean frame distance, over offsets where at least
    //    `min_overlap` of the shorter video overlaps. Ties go to the offset nearest zero.
    let shorter = nq.min(nc);
    let need = ((shorter as f64 * cfg.min_overlap).ceil() as usize).clamp(1, shorter);
    let mut best: Option<(i64, f32)> = None;
    for k in -((nq - 1) as i64)..=(nc - 1) as i64 {
        let (mut sum, mut cnt) = (0f32, 0usize);
        for qi in 0..nq {
            let ci = qi as i64 + k;
            if ci < 0 || ci >= nc as i64 {
                continue;
            }
            if let Some(d) = mean_distance(q, c, qi, ci as usize) {
                sum += d;
                cnt += 1;
            }
        }
        if cnt < need {
            continue;
        }
        let m = sum / cnt as f32;
        let better = match best {
            None => true,
            Some((bk, bm)) => m < bm - 1e-6 || ((m - bm).abs() <= 1e-6 && k.abs() < bk.abs()),
        };
        if better {
            best = Some((k, m));
        }
    }
    let (k, _) = best?;
    let qi0 = if k < 0 { (-k) as usize } else { 0 };
    let ci0 = if k > 0 { k as usize } else { 0 };
    let offset = time_of(c, ci0) - time_of(q, qi0);
    // 2. matched frames at that offset
    let mut q_matched = vec![false; nq];
    let mut c_matched = vec![false; nc];
    for (qi, matched) in q_matched.iter_mut().enumerate() {
        let ci = qi as i64 + k;
        if ci < 0 || ci >= nc as i64 {
            continue;
        }
        let ci = ci as usize;
        if frames_agree(q, c, qi, ci, cfg) {
            *matched = true;
            c_matched[ci] = true;
        }
    }
    // 3. longest runs of matched frames allowing up to `max_gap_frames` misses in a row
    let gap = cfg.max_gap_frames as usize;
    let best_len = longest_run(&q_matched, gap);
    let candidate_matched = longest_run(&c_matched, gap);
    let candidate_coverage = candidate_matched as f64 / nc as f64;
    let matched = best_len;
    let query_coverage = matched as f64 / nq as f64;
    if query_coverage < cfg.coverage_close && candidate_coverage < cfg.coverage_close {
        return None;
    }
    // 4. relation
    let dur_ratio = nq.min(nc) as f64 / nq.max(nc) as f64;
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
    Some(Alignment {
        relation,
        offset_ms: offset,
        query_coverage,
        candidate_coverage,
        matched,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic pseudo-random 64-bit value (splitmix64).
    fn rnd(seed: u64) -> u64 {
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A sequence of `n` distinct frames for each algorithm, starting at frame `from` of `base`.
    fn seq(base: u64, from: usize, n: usize) -> Sequences {
        let mut s = Sequences::new();
        for (i, algo) in ["dhash", "phash"].iter().enumerate() {
            let v = (0..n)
                .map(|j| {
                    (
                        (j as i64) * 1000,
                        format!(
                            "{:016x}",
                            rnd(base * 7919 + i as u64 * 104_729 + (from + j) as u64)
                        ),
                    )
                })
                .collect();
            s.insert(algo.to_string(), v);
        }
        s
    }

    #[test]
    fn the_same_sequence_is_possible_same_at_offset_zero() {
        let cfg = VideoCfg::default();
        let a = seq(1, 0, 40);
        let al = align(&a, &a, &cfg).expect("aligned");
        assert_eq!(al.relation, POSSIBLE_SAME);
        assert_eq!(al.offset_ms, 0);
    }

    #[test]
    fn a_middle_clip_is_clip_of_with_its_offset() {
        let cfg = VideoCfg::default();
        let full = seq(2, 0, 40);
        let clip = seq(2, 12, 12);
        let al = align(&clip, &full, &cfg).expect("aligned");
        assert_eq!(al.relation, CLIP_OF);
        assert_eq!(al.offset_ms, 12_000);
        // Reversed roles: the full video's start is 12 s before the clip's start.
        let al = align(&full, &clip, &cfg).expect("aligned");
        assert_eq!(al.relation, CLIP_OF);
        assert_eq!(al.offset_ms, -12_000);
    }

    #[test]
    fn a_partial_overlap_is_close() {
        let cfg = VideoCfg::default();
        // 20 frames, sharing the last 10 with the first 10 of a 20-frame candidate.
        let mut q = seq(3, 100, 10);
        let shared = seq(3, 0, 10);
        for (algo, s) in &shared {
            let dst = q.get_mut(algo).unwrap();
            let n = dst.len() as i64;
            dst.extend(
                s.iter()
                    .enumerate()
                    .map(|(j, (_, h))| ((n + j as i64) * 1000, h.clone())),
            );
        }
        let c = seq(3, 0, 20);
        let al = align(&q, &c, &cfg).expect("aligned");
        assert_eq!(al.relation, NEAR_DUP, "{al:?}");
        assert_eq!(al.offset_ms, -10_000);
    }

    #[test]
    fn unrelated_sequences_give_no_alignment() {
        let cfg = VideoCfg::default();
        let a = seq(4, 0, 30);
        let b = seq(5, 0, 30);
        assert_eq!(align(&a, &b, &cfg), None);
    }

    #[test]
    fn a_repetitive_algorithm_does_not_hide_the_offset_from_the_other() {
        let cfg = VideoCfg::default();
        // dhash is constant over time (a repetitive picture); phash changes every frame.
        let mut full = seq(6, 0, 40);
        let mut clip = seq(6, 12, 12);
        for s in [&mut full, &mut clip] {
            for f in s.get_mut("dhash").unwrap() {
                f.1 = "e7e7e7e7e7e7e7e7".into();
            }
        }
        let al = align(&clip, &full, &cfg).expect("aligned");
        assert_eq!(al.offset_ms, 12_000);
        assert_eq!(al.relation, CLIP_OF);
    }
}
