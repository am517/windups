//! When Jack cannot decide and Sammy is not available.
//! A person at a terminal is asked. Anyone else gets the reason and exit code 1.
use std::fmt::Write as _;
use std::io::{IsTerminal, Write};

/// Asks "see candidates (y/n)?" first (decided Nov 27). Prints it immediately: the report is
/// shown only at the end of the run.
pub fn wants_list(
    list: &crate::pick::List,
    read: &mut dyn FnMut() -> String,
    out: &mut String,
) -> bool {
    let question = "Would you like to see candidates (y/n)?";
    eprintln!("{question}");
    let _ = std::io::stderr().flush();
    let _ = writeln!(out, "    {question}");
    let answer = read();
    if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        return false;
    }
    if list.is_empty() {
        eprintln!("I don't have any candidates to show.");
        let _ = writeln!(out, "    I don't have any candidates to show.");
        return false;
    }
    true
}

/// Shows the list once, on the terminal (not repeated in the report), and reads the picks.
/// `more`: "more" searches again with more results.
pub fn choose(
    list: &crate::pick::List,
    more: bool,
    read: &mut dyn FnMut() -> String,
    out: &mut String,
) -> String {
    for line in list.lines() {
        eprintln!("{line}");
    }
    eprintln!(
        "Sources disagree; pick a number (numbers separated by spaces, commas, or both; Enter for none{}):",
        if more {
            "; \"more\" for more results"
        } else {
            ""
        }
    );
    let _ = std::io::stderr().flush();
    let picks = read();
    let _ = writeln!(out, "    picked: {}", picks.trim());
    picks
}

/// After a match is identified: if a pick prompt was already shown, print one
/// confirmation line naming the chosen entry and do not ask again. The review
/// ("see the candidates I chose from?") is only offered when no pick prompt ran.
pub fn review_or_confirm(
    pick_prompt_shown: bool,
    title: &str,
    year: &str,
    lines: &[String],
    read: Option<&mut dyn FnMut() -> String>,
    label: &str,
    out: &mut String,
) -> bool {
    if pick_prompt_shown {
        let line = format!("{title} ({year}) already confirmed.");
        eprintln!("{line}");
        let _ = writeln!(out, "    {line}");
        return false;
    }
    let Some(read) = read else {
        return false;
    };
    show_chosen_labeled(lines, read, label)
}

/// After Jack chose a match himself: "see the candidates (y/n)?", then a view-only list
/// labelled "Sources agree; showing for review." Chosen rows are marked `*`. Nothing is picked
/// here. `--dry-run` uses the same prompts and only skips writing.
pub fn show_chosen_labeled(
    lines: &[String],
    read: &mut dyn FnMut() -> String,
    label: &str,
) -> bool {
    if lines.is_empty() {
        return false;
    }
    eprintln!("Would you like to see the candidates I chose from (y/n)?");
    let _ = std::io::stderr().flush();
    if !matches!(read().trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        return false;
    }
    for line in lines {
        eprintln!("{line}");
    }
    eprintln!("{label}");
    true
}

pub fn person_is_here() -> bool {
    std::io::stdin().is_terminal()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::Meta;

    fn list() -> crate::pick::List {
        let f: Vec<(String, Meta)> = vec![
            (
                "tmdb:search".into(),
                [("title", "The Office"), ("year", "2005")]
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .into(),
            ),
            (
                "thetvdb:search".into(),
                [("title", "The Office"), ("year", "2001")]
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .into(),
            ),
        ];
        crate::pick::list("The Office", &f)
    }

    #[test]
    fn a_person_sees_the_list_only_after_yes() {
        let mut shown = String::new();
        assert!(!wants_list(&list(), &mut || "n".into(), &mut shown));
        assert!(shown.contains("Would you like to see candidates (y/n)?"));
        let mut shown = String::new();
        assert!(wants_list(&list(), &mut || "y".into(), &mut shown));
        let mut shown = String::new();
        let picks = choose(&list(), true, &mut || "1 2".into(), &mut shown);
        assert_eq!(picks, "1 2");
        // the list went to the terminal once; the report only records the picks
        assert!(!shown.contains("The Office"), "{shown}");
        assert!(shown.contains("picked: 1 2"), "{shown}");
    }

    #[test]
    fn after_jack_chooses_the_list_is_shown_only_on_yes() {
        assert!(!show_chosen_labeled(&["tmdb:".into()], &mut || "n".into(), "Sources agree; showing for review."));
        assert!(show_chosen_labeled(&["tmdb:".into()], &mut || "y".into(), "Sources agree; showing for review."));
        assert!(!show_chosen_labeled(&[], &mut || "y".into(), "Sources agree; showing for review."));
    }

    #[test]
    fn a_pick_prompt_skips_the_later_review_and_confirms_the_chosen_entry() {
        let mut out = String::new();
        let mut asked = 0;
        let mut read = || {
            asked += 1;
            "y".into()
        };
        assert!(!review_or_confirm(
            true,
            "Mountain",
            "2017",
            &["1. Mountain (2017) - score 1.00".into()],
            Some(&mut read),
            "Sources agree; showing for review.",
            &mut out,
        ));
        assert_eq!(asked, 0, "must not ask again after a pick prompt");
        assert!(
            out.contains("Mountain (2017) already confirmed."),
            "{out}"
        );
        assert!(!out.contains("see the candidates"), "{out}");

        let mut out = String::new();
        let mut asked = 0;
        let mut read = || {
            asked += 1;
            "n".into()
        };
        assert!(!review_or_confirm(
            false,
            "Mountain",
            "2017",
            &["1. Mountain (2017) - score 1.00".into()],
            Some(&mut read),
            "Sources agree; showing for review.",
            &mut out,
        ));
        assert_eq!(asked, 1, "review is offered only when no pick prompt ran");
        assert!(!out.contains("already confirmed"), "{out}");
    }
}
