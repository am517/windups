//! Language: file clues first (origin, metadata, title), then auto-detection (DECIDED).
//! Olivia also returns a confidence from 0 to 1 for the language she chose.

/// A language code or the word `auto`.
pub fn choose(indicators: &[&str], fallback: &str) -> String {
    determine(indicators, fallback).0
}

/// Language code and confidence (0 to 1). A file clue is 0.9; auto-detect (no clue yet) is 0.0
/// until a model run fills it in.
pub fn determine(indicators: &[&str], fallback: &str) -> (String, f64) {
    for raw in indicators {
        if let Some(code) = from_indicator(raw) {
            return (code, 0.9);
        }
    }
    let language = if fallback.is_empty() {
        "auto".into()
    } else {
        fallback.to_string()
    };
    (language, 0.0)
}

fn from_indicator(raw: &str) -> Option<String> {
    let t = raw.trim().to_lowercase();
    if t.is_empty() {
        return None;
    }
    // Bare codes first (en, ja, fra, …).
    if let Some(code) = bare_code(&t) {
        return Some(code);
    }
    // Words in a title or origin string.
    for (word, code) in WORDS {
        if t == *word
            || t.split(|c: char| !c.is_ascii_alphabetic())
                .any(|w| w == *word)
        {
            return Some((*code).into());
        }
    }
    None
}

fn bare_code(t: &str) -> Option<String> {
    match t {
        "en" | "eng" | "en-us" | "en-gb" => Some("en".into()),
        "ja" | "jpn" | "jp" => Some("ja".into()),
        "fr" | "fra" | "fre" => Some("fr".into()),
        "de" | "deu" | "ger" => Some("de".into()),
        "es" | "spa" => Some("es".into()),
        "zh" | "zho" | "chi" | "cmn" => Some("zh".into()),
        "auto" => Some("auto".into()),
        _ => None,
    }
}

const WORDS: &[(&str, &str)] = &[
    ("english", "en"),
    ("japanese", "ja"),
    ("francais", "fr"),
    ("français", "fr"),
    ("french", "fr"),
    ("german", "de"),
    ("deutsch", "de"),
    ("spanish", "es"),
    ("espanol", "es"),
    ("español", "es"),
    ("chinese", "zh"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indicators_win_over_auto_and_unknown_falls_back_to_auto() {
        assert_eq!(choose(&["Japanese lecture"], "auto"), "ja");
        assert_eq!(choose(&["en"], "auto"), "en");
        assert_eq!(choose(&["a personal video from 2024"], "auto"), "auto");
        assert_eq!(choose(&[], "auto"), "auto");
        assert_eq!(determine(&["ja"], "auto"), ("ja".into(), 0.9));
        assert_eq!(determine(&[], "auto"), ("auto".into(), 0.0));
    }
}
