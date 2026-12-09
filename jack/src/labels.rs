//! Labels a source states for a work (facts only): each provider that says what the work is
//! (iTunes "podcast", TheTVDB "series", OMDb "movie"...) puts that word under [`KEY`] in its own
//! answer. Nothing here guesses a label from the file or from qualities, and no confidence is kept.
//! The words stay as each source says them; Daniel stores one label per source.
use crate::meta::Meta;
use windups::handoff::SourceLabel;

/// Meta key a provider uses for the type it states (comma-separated when it states several).
pub const KEY: &str = "source_label";

/// The id a source gave for the work, if any: `{source}_id`, or its series id.
fn source_id(source: &str, m: &Meta) -> Option<String> {
    let keys = match source {
        "thetvdb" => vec!["thetvdb_series_id".to_string(), "thetvdb_id".into()],
        other => vec![format!("{other}_id")],
    };
    keys.iter()
        .find_map(|k| m.get(k).filter(|v| !v.is_empty()).cloned())
}

/// Every label the sources in `found` state. Search lists and the file's own tags state nothing
/// about the work, and an unresolved entry has no work to label.
pub fn from_found(entry: &Meta, found: &[(String, Meta)]) -> Vec<SourceLabel> {
    if entry.get("resolution").is_some_and(|r| r == "unresolved") {
        return Vec::new();
    }
    let mut out: Vec<SourceLabel> = Vec::new();
    for (source, m) in found {
        if crate::candidates::is_search(source) || source == "embedded" {
            continue;
        }
        let Some(said) = m.get(KEY) else { continue };
        for label in said
            .split(',')
            .map(|l| l.trim().to_lowercase())
            .filter(|l| !l.is_empty())
        {
            if out.iter().any(|l| l.label == label && l.source == *source) {
                continue;
            }
            out.push(SourceLabel {
                label,
                source: source.clone(),
                source_id: source_id(source, m),
                ..Default::default()
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(kv: &[(&str, &str)]) -> Meta {
        kv.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn each_source_keeps_its_own_word_and_id_and_nothing_is_guessed() {
        let found = vec![
            (
                "itunes".to_string(),
                meta(&[(KEY, "podcast"), ("itunes_id", "1442")]),
            ),
            (
                "thetvdb".to_string(),
                meta(&[(KEY, "series"), ("thetvdb_series_id", "305")]),
            ),
            (
                "tvmaze".to_string(),
                meta(&[(KEY, "show,Talk Show"), ("tvmaze_id", "9")]),
            ),
            ("tmdb:search".to_string(), meta(&[(KEY, "movie")])),
            ("embedded".to_string(), meta(&[(KEY, "movie")])),
            ("wikidata".to_string(), meta(&[("title", "x")])),
        ];
        let got: Vec<_> = from_found(&Meta::new(), &found)
            .into_iter()
            .map(|l| (l.label, l.source, l.source_id))
            .collect();
        let s = |a: &str| a.to_string();
        assert_eq!(
            got,
            [
                (s("podcast"), s("itunes"), Some(s("1442"))),
                (s("series"), s("thetvdb"), Some(s("305"))),
                (s("show"), s("tvmaze"), Some(s("9"))),
                (s("talk show"), s("tvmaze"), Some(s("9"))),
            ]
        );
        let unresolved = meta(&[("resolution", "unresolved")]);
        assert!(from_found(&unresolved, &found).is_empty());
    }
}
