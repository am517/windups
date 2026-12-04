//! Scoring merged candidate entries against the file.
//!
//! The score is a weighted blend of five signals, each 0..1:
//! title similarity, year match, media-type match, agreeing sources, and ids.
//! Weights come from `[candidates.score]` and are normalized to sum to 1, so the score stays
//! in 0..1. A title-only, yearless, single-source item cannot tie a merged multi-source match
//! whose year agrees with the file.
use crate::id_merge::{FAMILIES, family_values};
use crate::meta::Meta;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// Weights for the candidate score (`[candidates.score]`).
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(default)]
pub struct ScoreWeights {
    /// Similarity of the entry's title to the filename title.
    pub title: f64,
    /// The entry's year matches the anchor year (filename/folder year, else consensus).
    pub year: f64,
    /// The entry's media type (movie/TV) matches the file's, when the file's is known.
    pub media_type: f64,
    /// How many distinct sources are merged into the entry (saturates at 3).
    pub sources: f64,
    /// How many distinct ids the entry carries (saturates at 4).
    pub ids: f64,
}

impl Default for ScoreWeights {
    fn default() -> Self {
        ScoreWeights {
            title: 0.50,
            year: 0.20,
            media_type: 0.10,
            sources: 0.12,
            ids: 0.08,
        }
    }
}

impl ScoreWeights {
    fn sum(&self) -> f64 {
        let s = self.title.max(0.0)
            + self.year.max(0.0)
            + self.media_type.max(0.0)
            + self.sources.max(0.0)
            + self.ids.max(0.0);
        if s > 0.0 { s } else { 1.0 }
    }
}

/// What the entries are scored against.
#[derive(Debug, Clone, Default)]
pub struct Anchor {
    pub title: String,
    /// Filename or folder year, else the consensus year of the sources.
    pub year: Option<String>,
    /// "movie" or "tv" when known.
    pub kind: Option<String>,
}

/// A 4-digit year (1900-2099) found in a name, e.g. a folder "Mountain (2017)".
fn year_in(name: &str) -> Option<String> {
    let bytes: Vec<char> = name.chars().collect();
    for i in 0..bytes.len().saturating_sub(3) {
        let w: String = bytes[i..i + 4].iter().collect();
        let before_ok = i == 0 || !bytes[i - 1].is_ascii_digit();
        let after_ok = i + 4 == bytes.len() || !bytes[i + 4].is_ascii_digit();
        if before_ok
            && after_ok
            && (w.starts_with("19") || w.starts_with("20"))
            && w.chars().all(|c| c.is_ascii_digit())
        {
            return Some(w);
        }
    }
    None
}

/// The filename's year, else a year in the parent folder's name.
pub fn file_year(path: &Path, query_year: Option<&str>) -> Option<String> {
    if let Some(y) = query_year.filter(|y| y.len() == 4) {
        return Some(y.to_string());
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    year_in(&stem).or_else(|| {
        path.parent()
            .and_then(|d| d.file_name())
            .and_then(|d| year_in(&d.to_string_lossy()))
    })
}

fn year_of(m: &Meta) -> Option<String> {
    m.get("year")
        .filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()))
        .cloned()
}

/// The year most sources give for the file's title (ties: the earliest), when the file gives
/// none. Only rows whose title matches the filename at least `min_title` vote
/// (`[candidates] year_vote_min`, default 0.90).
pub fn consensus_year(title: &str, found: &[(String, Meta)], min_title: f64) -> Option<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (src, m) in found {
        if src == "embedded" {
            continue;
        }
        let t = m
            .get("show")
            .or(m.get("title"))
            .map(String::as_str)
            .unwrap_or("");
        if crate::similarity::score(title, t) < min_title {
            continue;
        }
        if let Some(y) = year_of(m) {
            *counts.entry(y).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|(y, _)| y)
}

/// "movie" / "tv" for a candidate, from its `kind`.
fn kind_of(m: &Meta) -> Option<&'static str> {
    match m.get("kind").map(String::as_str) {
        Some("movie") => Some("movie"),
        Some("show" | "tv" | "series" | "episode") => Some("tv"),
        _ => None,
    }
}

/// Distinct base sources among the members.
pub fn source_count(found: &[(String, Meta)], members: &[usize]) -> usize {
    let mut v: Vec<&str> = members
        .iter()
        .filter_map(|&i| found.get(i).map(|(s, _)| crate::pick::base(s)))
        .filter(|s| *s != "embedded")
        .collect();
    v.sort();
    v.dedup();
    v.len()
}

/// Distinct ids across all id families.
fn id_count(ms: &[&Meta]) -> usize {
    let mut n = 0;
    for (_, keys) in FAMILIES {
        let mut vals: Vec<String> = Vec::new();
        for m in ms {
            for v in family_values(m, keys) {
                if !vals.contains(&v) {
                    vals.push(v);
                }
            }
        }
        n += vals.len();
    }
    n
}

/// The blended score for one merged entry.
pub fn score(
    anchor: &Anchor,
    title_sim: f64,
    found: &[(String, Meta)],
    members: &[usize],
    w: &ScoreWeights,
) -> f64 {
    let ms: Vec<&Meta> = members
        .iter()
        .filter_map(|&i| found.get(i).map(|(_, m)| m))
        .collect();
    let year = match &anchor.year {
        Some(a) if ms.iter().any(|m| year_of(m).as_ref() == Some(a)) => 1.0,
        _ => 0.0,
    };
    let media = match &anchor.kind {
        Some(k) if ms.iter().any(|m| kind_of(m) == Some(k.as_str())) => 1.0,
        // Unknown file type: neutral, the same for every entry.
        None => 0.5,
        _ => 0.0,
    };
    let sources = (source_count(found, members).min(3) as f64) / 3.0;
    let ids = (id_count(&ms).min(4) as f64) / 4.0;
    let total = w.title.max(0.0) * title_sim
        + w.year.max(0.0) * year
        + w.media_type.max(0.0) * media
        + w.sources.max(0.0) * sources
        + w.ids.max(0.0) * ids;
    (total / w.sum()).clamp(0.0, 1.0)
}
