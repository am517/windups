//! Text similarity sketches: find similar text, not only exact copies.
//!
//! Text is normalised (lowercase, letters and digits only, whitespace collapsed) and cut into
//! overlapping word shingles of `[text] shingle_words` words. Each shingle gets a stable 64-bit
//! hash (FNV-1a with a final mix; stable across builds, unlike the std hasher). A **minhash**
//! sketch (`[text] minhash_size` 32-bit minimums) estimates the Jaccard overlap of two shingle
//! sets, and with the shingle counts the containment, so a re-wrapped copy, an edited version and
//! an excerpt all show their overlap. A 64-bit simhash was benchmarked as well and dropped: it
//! found nothing minhash missed (docs/larry_benchmarks.md, card 5).
//!
//! Matches are proposals only, never merges.
use serde::Deserialize;

/// Settings for text similarity (`[text]`).
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct TextCfg {
    /// Compute text similarity sketches at all.
    pub enabled: bool,
    /// Words per shingle.
    pub shingle_words: usize,
    /// Minhash minimums per text (each 4 bytes).
    pub minhash_size: usize,
    /// Estimated Jaccard overlap at or above which two texts are proposed as `possible_same`.
    pub same_jaccard: f64,
    /// Estimated Jaccard overlap at or above which two texts are proposed as `near_dup`.
    pub minhash_jaccard: f64,
    /// Estimated containment (share of the smaller text found in the other) at or above which the
    /// smaller text is proposed as an excerpt (`clip_of`).
    pub minhash_containment: f64,
    /// Texts larger than this are not sketched (bytes).
    pub max_bytes: u64,
}

impl Default for TextCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            shingle_words: 3,
            minhash_size: 128,
            same_jaccard: 0.85,
            minhash_jaccard: 0.5,
            minhash_containment: 0.6,
            max_bytes: 16 * 1024 * 1024,
        }
    }
}

/// Lowercase words of letters and digits.
pub fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// 64-bit FNV-1a with a final splitmix step, stable across builds and platforms.
pub fn stable_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    mix(h)
}

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Hashes of the word shingles of `text` (one per shingle, in order; duplicates kept).
pub fn shingles(text: &str, k: usize) -> Vec<u64> {
    let w = words(text);
    let k = k.max(1);
    if w.is_empty() {
        return Vec::new();
    }
    if w.len() < k {
        return vec![stable_hash(w.join(" ").as_bytes())];
    }
    w.windows(k)
        .map(|s| stable_hash(s.join(" ").as_bytes()))
        .collect()
}

/// Minhash sketch of shingle hashes: `n` minimums, each of a differently seeded mix, cut to 32
/// bits. Empty input gives an empty sketch.
pub fn minhash(sh: &[u64], n: usize) -> Vec<u32> {
    if sh.is_empty() {
        return Vec::new();
    }
    (0..n as u64)
        .map(|i| {
            let seed = mix(i.wrapping_add(0x9e37_79b9_7f4a_7c15));
            sh.iter()
                .map(|h| (mix(h ^ seed) >> 32) as u32)
                .min()
                .unwrap_or(u32::MAX)
        })
        .collect()
}

/// Estimated Jaccard overlap of two minhash sketches of the same size.
pub fn jaccard(a: &[u32], b: &[u32]) -> Option<f64> {
    (a.len() == b.len() && !a.is_empty())
        .then(|| a.iter().zip(b).filter(|(x, y)| x == y).count() as f64 / a.len() as f64)
}

/// Estimated containment of the smaller set in the larger, from the Jaccard estimate and the
/// two shingle counts: |A∩B| = J(|A|+|B|)/(1+J), divided by the smaller count.
pub fn containment(j: f64, n_a: usize, n_b: usize) -> f64 {
    let small = n_a.min(n_b).max(1) as f64;
    let inter = j * (n_a + n_b) as f64 / (1.0 + j);
    (inter / small).min(1.0)
}

/// A text's sketch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSketch {
    /// Distinct shingles (for containment).
    pub shingles: usize,
    pub minhash: Vec<u32>,
}

/// Sketches `text` with the configured settings.
pub fn sketch(text: &str, cfg: &TextCfg) -> TextSketch {
    let mut sh = shingles(text, cfg.shingle_words);
    sh.sort_unstable();
    sh.dedup();
    TextSketch {
        shingles: sh.len(),
        minhash: minhash(&sh, cfg.minhash_size),
    }
}

/// Stored form: a blob of little-endian u32s, the distinct shingle count then the minimums
/// (4 + 4 * `minhash_size` bytes; 516 bytes at 128).
pub fn to_blob(s: &TextSketch) -> Vec<u8> {
    let n = u32::try_from(s.shingles).unwrap_or(u32::MAX);
    std::iter::once(n)
        .chain(s.minhash.iter().copied())
        .flat_map(u32::to_le_bytes)
        .collect()
}

/// Parses [`to_blob`] output.
pub fn from_blob(b: &[u8]) -> Option<TextSketch> {
    let (words, rest) = b.as_chunks::<4>();
    if !rest.is_empty() || words.is_empty() {
        return None;
    }
    let mut it = words.iter().map(|w| u32::from_le_bytes(*w));
    Some(TextSketch {
        shingles: it.next()? as usize,
        minhash: it.collect(),
    })
}

/// How two texts relate, if at all.
#[derive(Debug, Clone, PartialEq)]
pub struct TextMatch {
    /// `possible_same`, `near_dup` or `clip_of` (the smaller text is an excerpt of the other).
    pub relation: &'static str,
    /// Estimated Jaccard overlap.
    pub jaccard: f64,
    /// Estimated containment of the smaller text in the larger.
    pub containment: f64,
}

/// Compares two sketches: Jaccard at or above `same_jaccard` = `possible_same`, at or above
/// `minhash_jaccard` = `near_dup`; else containment at or above `minhash_containment` =
/// `clip_of`.
pub fn compare(a: &TextSketch, b: &TextSketch, cfg: &TextCfg) -> Option<TextMatch> {
    use crate::propose::{CLIP_OF, NEAR_DUP, POSSIBLE_SAME};
    if a.shingles == 0 || b.shingles == 0 {
        return None;
    }
    let j = jaccard(&a.minhash, &b.minhash)?;
    let c = containment(j, a.shingles, b.shingles);
    let relation = if j >= cfg.same_jaccard {
        POSSIBLE_SAME
    } else if j >= cfg.minhash_jaccard {
        NEAR_DUP
    } else if c >= cfg.minhash_containment {
        CLIP_OF
    } else {
        return None;
    };
    Some(TextMatch {
        relation,
        jaccard: j,
        containment: c,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::propose::{CLIP_OF, NEAR_DUP, POSSIBLE_SAME};

    /// `n` pseudo-random words from a 5000-word vocabulary.
    fn text(seed: u64, n: usize) -> String {
        (0..n as u64)
            .map(|i| {
                format!(
                    "w{}",
                    stable_hash(&(seed * 100_000 + i).to_le_bytes()) % 5000
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn rewrap_edit_excerpt_and_other_text() {
        let cfg = TextCfg::default();
        let a = text(1, 2000);
        let rewrapped = a.replace(' ', "\n").to_uppercase();
        let edited = format!(
            "{} {} {}",
            &a[..a.len() / 2],
            text(9, 800),
            &a[a.len() / 2..]
        );
        let excerpt = a[a.len() / 3..a.len() * 2 / 3].to_string();
        let s = |t: &str| sketch(t, &cfg);
        assert_eq!(
            compare(&s(&a), &s(&rewrapped), &cfg).unwrap().relation,
            POSSIBLE_SAME
        );
        assert_eq!(
            compare(&s(&a), &s(&edited), &cfg).unwrap().relation,
            NEAR_DUP
        );
        assert_eq!(
            compare(&s(&excerpt), &s(&a), &cfg).unwrap().relation,
            CLIP_OF
        );
        assert_eq!(compare(&s(&a), &s(&text(2, 2000)), &cfg), None);
        assert_eq!(compare(&s(""), &s(&a), &cfg), None);
    }

    #[test]
    fn blob_round_trip_and_stable_hash() {
        let sk = sketch("one two three four five", &TextCfg::default());
        assert_eq!(to_blob(&sk).len(), 4 + 4 * 128);
        assert_eq!(from_blob(&to_blob(&sk)), Some(sk));
        assert_eq!(from_blob(&[1, 2, 3]), None);
        assert_eq!(stable_hash(b"larry"), stable_hash(b"larry"));
        assert_ne!(stable_hash(b"larry"), stable_hash(b"Larry"));
    }
}
