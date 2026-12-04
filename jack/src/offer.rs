//! When Jack cannot decide and Sammy is not available.
//! A person at a terminal is asked. Anyone else gets the reason and exit code 1.
use std::fmt::Write as _;
use std::io::{IsTerminal, Write};

/// How the pick prompt describes the list.
#[derive(Debug, Clone, PartialEq)]
pub enum Standing {
    /// One clearly best merged entry that several sources agree on, and it matches the filename.
    /// `Enter` keeps it.
    Best { n: usize, sources: usize },
    /// Sources point at different works.
    Disagree,
    /// Neither: just ask.
    Open,
}

/// The pick prompt for one page.
/// `more`: entries remain after this page, so "more" shows the next `next` of them.
pub fn prompt_text(standing: &Standing, more: Option<usize>) -> String {
    let more = more
        .map(|n| format!(", or type more to see the next {n}"))
        .unwrap_or_default();
    match standing {
        Standing::Best { n, sources } => format!(
            "Best match: #{n} ({sources} sources agree). Pick a number, Enter to keep #{n}{more}:"
        ),
        Standing::Disagree => format!(
            "Sources disagree; pick a number (numbers separated by spaces, commas, or both; Enter for none{more}):"
        ),
        Standing::Open => {
            format!(
                "Pick a number (numbers separated by spaces, commas, or both; Enter for none{more}):"
            )
        }
    }
}

/// Shows one page of the list on the terminal (not repeated in the report) and reads the answer.
/// The page is printed once per page; the report only records what was picked.
/// `default_pick` is the number Enter keeps (`Standing::Best`); the report then writes
/// `picked: N (default)` instead of a blank pick.
pub fn choose_page(
    page_lines: &[String],
    prompt: &str,
    read: &mut dyn FnMut() -> String,
    out: &mut String,
    default_pick: Option<usize>,
) -> String {
    for line in page_lines {
        eprintln!("{line}");
    }
    eprintln!("{prompt}");
    let _ = std::io::stderr().flush();
    let picks = read();
    let reported = match (picks.trim(), default_pick) {
        ("", Some(n)) => format!("{n} (default)"),
        (t, _) => t.to_string(),
    };
    let _ = writeln!(out, "    picked: {reported}");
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
    fn the_prompt_names_a_best_match_or_a_real_conflict() {
        let best = prompt_text(&Standing::Best { n: 1, sources: 3 }, Some(10));
        assert!(
            best.starts_with("Best match: #1 (3 sources agree). Pick a number, Enter to keep #1"),
            "{best}"
        );
        assert!(best.contains("or type more to see the next 10"), "{best}");
        let disagree = prompt_text(&Standing::Disagree, Some(10));
        assert!(disagree.starts_with("Sources disagree"), "{disagree}");
        assert!(!prompt_text(&Standing::Open, None).contains("Sources disagree"));
    }

    #[test]
    fn the_report_records_the_picks_and_not_the_list_or_a_yes_no_question() {
        let mut shown = String::new();
        let lines = list().lines();
        let picks = choose_page(
            &lines,
            "Pick a number:",
            &mut || "1 2".into(),
            &mut shown,
            None,
        );
        assert_eq!(picks, "1 2");
        assert!(!shown.contains("The Office"), "{shown}");
        assert!(
            !shown.contains("Would you like to see candidates"),
            "{shown}"
        );
        assert!(shown.contains("picked: 1 2"), "{shown}");
    }

    #[test]
    fn after_jack_chooses_the_list_is_shown_only_on_yes() {
        assert!(!show_chosen_labeled(
            &["tmdb:".into()],
            &mut || "n".into(),
            "Sources agree; showing for review."
        ));
        assert!(show_chosen_labeled(
            &["tmdb:".into()],
            &mut || "y".into(),
            "Sources agree; showing for review."
        ));
        assert!(!show_chosen_labeled(
            &[],
            &mut || "y".into(),
            "Sources agree; showing for review."
        ));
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
        assert!(out.contains("Mountain (2017) already confirmed."), "{out}");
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

    #[test]
    fn enter_on_the_best_match_is_recorded_as_the_default_pick() {
        let mut shown = String::new();
        let picks = choose_page(
            &["1. Mountain (2017) - score 0.95".into()],
            "Best match: #1 (3 sources agree). Pick a number, Enter to keep #1:",
            &mut || "".into(),
            &mut shown,
            Some(1),
        );
        assert!(picks.trim().is_empty(), "{picks:?}");
        assert!(shown.contains("picked: 1 (default)"), "{shown}");
        assert!(
            !shown.contains("picked: \n") && !shown.contains("picked: \r"),
            "{shown}"
        );
    }
}
