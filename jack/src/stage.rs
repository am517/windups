//! Which lifecycle stage an entry is at after this run. Identification is a process, not a goal:
//! stages and allowed moves live in the database (windups::lifecycle); this only names where Jack
//! leaves an entry.

pub const UNDETERMINED: &str = "undetermined";

/// `unresolved`: no answer could be settled on; `verified`: identified by an id (the only proof);
/// `open`: something is still to look into (a conflict, a needed flag, a missing required field).
pub fn of(unresolved: bool, verified: bool, open: bool) -> &'static str {
    match (unresolved, verified, open) {
        (true, _, _) => "not_identified",
        (false, false, _) => "unverified",
        (false, true, true) => "incomplete",
        (false, true, false) => "complete",
    }
}

/// Keys that describe the run, not the work: they stay when an entry is left unidentified.
const BOOKKEEPING: [&str; 13] = [
    "lifecycle",
    "resolution",
    "unresolved_reason",
    "unresolved_detail",
    "research_reason",
    "research_detail",
    "missing_fields",
    "match_score",
    "completeness",
    "suspect_file_tags",
    "decisions",
    "evidence",
    "user_pick",
];

/// What is stored for an entry no answer could be settled on (`not_identified`): the file's own
/// values only (kind unknown, the embedded title or the file name) plus the run's bookkeeping.
/// The leading guess (title, year, ids, art) is not kept as if it were the answer; every hit stays
/// as a candidate row, so nothing is lost and the stored row never says "Brokeback Mountain
/// (2005)" while the lifecycle says not identified.
pub fn unidentified(
    meta: &crate::meta::Meta,
    path: &std::path::Path,
    own_title: Option<&str>,
) -> crate::meta::Meta {
    let mut m: crate::meta::Meta = meta
        .iter()
        .filter(|(k, _)| BOOKKEEPING.contains(&k.as_str()) || k.starts_with("file_"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let stem = path
        .file_stem()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_default();
    m.insert("kind".into(), "unknown".into());
    m.insert("title".into(), own_title.map_or(stem, str::to_string));
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_an_id_reaches_complete() {
        assert_eq!(of(true, true, false), "not_identified");
        assert_eq!(
            of(false, false, false),
            "unverified",
            "name and year are hints, not proof"
        );
        assert_eq!(of(false, true, true), "incomplete");
        assert_eq!(of(false, true, false), "complete");
    }

    #[test]
    fn an_unidentified_entry_keeps_no_guess_as_its_title() {
        let meta: crate::meta::Meta = [
            ("title", "Brokeback Mountain"),
            ("year", "2005"),
            ("kind", "movie"),
            ("imdb_id", "tt0388795"),
            ("lifecycle", "not_identified"),
            ("resolution", "unresolved"),
            ("file_hash", "b3:1"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let m = unidentified(&meta, std::path::Path::new("/x/Mountain.mp4"), None);
        assert_eq!(m.get("title").map(String::as_str), Some("Mountain"));
        assert_eq!(m.get("kind").map(String::as_str), Some("unknown"));
        assert!(!m.contains_key("year") && !m.contains_key("imdb_id"));
        assert_eq!(
            m.get("lifecycle").map(String::as_str),
            Some("not_identified")
        );
        assert_eq!(m.get("file_hash").map(String::as_str), Some("b3:1"));
    }
}
