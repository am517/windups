//! How Lauren reports one file: "I saved X, but Y didn't work because N."

/// "a", "a and b", "a, b and c".
pub fn list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The sentence for one file: what was saved, and each thing that didn't work and why.
pub fn sentence(saved: &[&str], failed: &[(&str, String)]) -> String {
    let saved_part = if saved.is_empty() {
        String::new()
    } else {
        format!("the {}", list(saved))
    };
    let why = failed
        .iter()
        .map(|(what, why)| format!("the {what} didn't work because {why}"))
        .collect::<Vec<_>>()
        .join(", and ");
    match (saved.is_empty(), failed.is_empty()) {
        (_, true) if saved.is_empty() => "I saved nothing (nothing to write).".into(),
        (_, true) => format!("I saved {saved_part}."),
        (true, false) => format!("I saved nothing: {why}."),
        (false, false) => format!("I saved {saved_part}, but {why}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_partial_failure_sentence_names_what_was_saved_and_why_the_rest_failed() {
        assert_eq!(
            sentence(
                &["title", "date", "genre"],
                &[("cover art", "the download failed (HTTP 404)".into())]
            ),
            "I saved the title, date and genre, but the cover art didn't work because the download failed (HTTP 404)."
        );
        assert_eq!(sentence(&["title"], &[]), "I saved the title.");
        assert_eq!(
            sentence(&[], &[("tags", "exiftool said: bad file".into())]),
            "I saved nothing: the tags didn't work because exiftool said: bad file."
        );
    }
}
