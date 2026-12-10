//! `sally rules edit`, crontab style: the rules are exported as readable TOML, opened in your
//! editor, checked on save (every problem with its line number), and imported in one transaction
//! only when they are all valid. A bad edit never touches the stored rules.
use crate::layout;
use crate::rules::Rule;
use rusqlite::{Connection, params};
use serde::Deserialize;
use std::path::Path;
use std::process::Command;

/// The comment at the top of the exported file.
const HEADER: &str = "# Sally's rules, in priority order: the first [[rule]] that matches a file wins.\n\
# A rule's conditions are all optional (leave one out to match anything):\n\
#   kind = \"movie\" | \"episode\" | ... | \"unidentified\"\n\
#   ext = \"mp4, mkv\"        name_glob = \"clip*\"  (* and ?)\n\
# destination must start with / or ~ and may use {century} {decade} {year} {title} {show}\n\
# {season} {season:02} {episode} {episode:02} {kind} {ext} {filename} {stem}.\n\
# Delete everything to have no rules (every file then goes to the fallback).\n";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    rule: Vec<Raw>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    name: String,
    kind: Option<String>,
    ext: Option<String>,
    name_glob: Option<String>,
    destination: String,
}

fn quoted(s: &str) -> String {
    toml::Value::String(s.to_string()).to_string()
}

/// The rules as TOML, in priority order.
pub fn to_toml(rules: &[Rule]) -> String {
    let mut out = String::from(HEADER);
    for r in rules {
        out.push_str("\n[[rule]]\n");
        if !r.name.is_empty() {
            out.push_str(&format!("name = {}\n", quoted(&r.name)));
        }
        for (k, v) in [
            ("kind", &r.kind),
            ("ext", &r.ext),
            ("name_glob", &r.name_glob),
        ] {
            if let Some(v) = v.as_deref().filter(|v| !v.trim().is_empty()) {
                out.push_str(&format!("{k} = {}\n", quoted(v)));
            }
        }
        out.push_str(&format!("destination = {}\n", quoted(&r.destination)));
    }
    out
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].matches('\n').count() + 1
}

/// Parses and checks edited text: the rules, or every problem as "line N: ...".
pub fn parse(text: &str) -> Result<Vec<Rule>, Vec<String>> {
    let file: File = toml::from_str(text).map_err(|e| {
        let line = e.span().map_or(1, |s| line_of(text, s.start));
        vec![format!("line {line}: {}", e.message().trim())]
    })?;
    let headers: Vec<usize> = text
        .lines()
        .enumerate()
        .filter(|(_, l)| l.trim() == "[[rule]]")
        .map(|(i, _)| i + 1)
        .collect();
    let mut problems = Vec::new();
    let last = file.rule.len().saturating_sub(1);
    let mut rules = Vec::with_capacity(file.rule.len());
    for (i, raw) in file.rule.into_iter().enumerate() {
        let at = headers.get(i).copied().unwrap_or(1);
        let mut bad = |m: String| problems.push(format!("line {at}: rule {}: {m}", i + 1));
        if let Err(m) = layout::check(&raw.destination) {
            bad(m);
        }
        for p in layout::unknown_placeholders(&raw.destination) {
            bad(format!("unknown placeholder {{{p}}} in the destination"));
        }
        let set = |o: &Option<String>| o.as_deref().is_some_and(|s| !s.trim().is_empty());
        if i < last && !set(&raw.kind) && !set(&raw.ext) && !set(&raw.name_glob) {
            bad("it has no conditions, so it matches every file and the rules after it could never run".into());
        }
        rules.push(Rule {
            position: i as i64 + 1,
            name: raw.name,
            kind: raw.kind,
            ext: raw.ext,
            name_glob: raw.name_glob,
            destination: raw.destination,
        });
    }
    if problems.is_empty() {
        Ok(rules)
    } else {
        Err(problems)
    }
}

/// Replaces every stored rule with `rules` in one transaction.
pub fn replace_all(c: &mut Connection, rules: &[Rule]) -> Result<(), String> {
    let tx = c.transaction().map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM rules", [])
        .map_err(|e| e.to_string())?;
    for (i, r) in rules.iter().enumerate() {
        tx.execute(
            "INSERT INTO rules(position, name, kind, ext, name_glob, destination) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![i as i64 + 1, r.name, r.kind, r.ext, r.name_glob, r.destination],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())
}

/// How an edit session ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// The text came back unchanged.
    Unchanged,
    /// This many rules were saved.
    Saved(usize),
    /// The edit was invalid and the user didn't re-edit; nothing was stored. Carries the problems
    /// and the edited text.
    Abandoned(Vec<String>, String),
}

/// The edit loop. `open` shows the text to the user and returns what they saved; `again` is shown
/// the problems and says whether to edit again. Only valid text is stored.
pub fn session(
    c: &mut Connection,
    current: &[Rule],
    open: &mut dyn FnMut(&str) -> Result<String, String>,
    again: &mut dyn FnMut(&[String]) -> bool,
) -> Result<Ended, String> {
    let original = to_toml(current);
    let mut text = original.clone();
    loop {
        let edited = open(&text)?;
        if edited == original {
            return Ok(Ended::Unchanged);
        }
        match parse(&edited) {
            Ok(rules) if rules == current => return Ok(Ended::Unchanged),
            Ok(rules) => {
                replace_all(c, &rules)?;
                return Ok(Ended::Saved(rules.len()));
            }
            Err(problems) => {
                text = edited;
                if !again(&problems) {
                    return Ok(Ended::Abandoned(problems, text));
                }
            }
        }
    }
}

/// The editor command: `$VISUAL`, `$EDITOR`, else `open -W -t` on macOS and `vi` elsewhere.
pub fn editor() -> String {
    for var in ["VISUAL", "EDITOR"] {
        if let Ok(e) = std::env::var(var)
            && !e.trim().is_empty()
        {
            return e;
        }
    }
    if cfg!(target_os = "macos") {
        "open -W -t".into()
    } else {
        "vi".into()
    }
}

/// Opens `file` in `editor` (which may carry arguments) and waits for it to close.
pub fn run_editor(editor: &str, file: &Path) -> Result<(), String> {
    let st = Command::new("sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("sally-editor")
        .arg(file)
        .status()
        .map_err(|e| format!("couldn't start the editor ({editor}): {e}"))?;
    if st.success() {
        Ok(())
    } else {
        Err(format!(
            "the editor ({editor}) exited with {st}; nothing was changed"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules;

    fn db() -> (tempfile::TempDir, Connection) {
        let d = tempfile::tempdir().unwrap();
        let c = rules::open(&d.path().join("sally.db")).unwrap();
        (d, c)
    }

    #[test]
    fn rules_round_trip_through_toml() {
        let (_d, c) = db();
        rules::add(
            &c,
            &Rule {
                name: "clips \"x\"".into(),
                ext: Some("mp4, mkv".into()),
                name_glob: Some("clip*".into()),
                destination: "/lib/Clips".into(),
                ..Rule::default()
            },
        )
        .unwrap();
        rules::add(
            &c,
            &Rule {
                destination: "/lib/{century}/{year}".into(),
                ..Rule::default()
            },
        )
        .unwrap();
        let list = rules::load(&c).unwrap();
        assert_eq!(parse(&to_toml(&list)).unwrap(), list);
        assert!(parse(&to_toml(&[])).unwrap().is_empty());
    }

    #[test]
    fn problems_come_with_line_numbers_and_nothing_is_stored_until_valid() {
        let (_d, mut c) = db();
        let bad = "# note\n[[rule]]\nname = \"a\"\nkind = \"movie\"\ndestination = \"relative/{nope}\"\n\n[[rule]]\nbogus = 1\ndestination = \"/x\"\n";
        let p = parse(bad).unwrap_err();
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].starts_with("line 8:") && p[0].contains("bogus"),
            "{p:?}"
        );
        let bad = bad.replace("bogus = 1\n", "");
        let p = parse(&bad).unwrap_err();
        assert!(
            p.iter()
                .any(|m| m.starts_with("line 2: rule 1:") && m.contains("must start with")),
            "{p:?}"
        );
        assert!(
            p.iter().any(|m| m.contains("unknown placeholder {nope}")),
            "{p:?}"
        );
        let catch =
            "[[rule]]\ndestination = \"/a\"\n\n[[rule]]\nkind = \"movie\"\ndestination = \"/b\"\n";
        assert!(parse(catch).unwrap_err()[0].starts_with("line 1: rule 1: it has no conditions"));
        assert!(parse("[[rule]\n").unwrap_err()[0].starts_with("line 1:"));

        // a session: the first save is invalid, the user edits again and fixes it
        let mut attempts = 0;
        let mut shown: Vec<String> = Vec::new();
        let ended = session(
            &mut c,
            &[],
            &mut |text| {
                attempts += 1;
                shown.push(text.to_string());
                Ok(if attempts == 1 {
                    bad.clone()
                } else {
                    "[[rule]]\nkind = \"movie\"\ndestination = \"/lib/Movies\"\n".into()
                })
            },
            &mut |problems| {
                assert!(!problems.is_empty());
                assert!(
                    rules::load(&rusqlite::Connection::open(_d.path().join("sally.db")).unwrap())
                        .unwrap()
                        .is_empty(),
                    "nothing stored yet"
                );
                true
            },
        )
        .unwrap();
        assert_eq!(ended, Ended::Saved(1));
        assert_eq!(shown[1], bad, "the second edit starts from the user's text");
        assert_eq!(rules::load(&c).unwrap()[0].destination, "/lib/Movies");

        // declining to re-edit leaves the stored rules alone; an unchanged file is a no-op
        let cur = rules::load(&c).unwrap();
        let ended = session(
            &mut c,
            &cur,
            &mut |_| Ok("[[rule]]\ndestination = \"nope\"\n".into()),
            &mut |_| false,
        )
        .unwrap();
        assert!(matches!(ended, Ended::Abandoned(..)));
        assert_eq!(rules::load(&c).unwrap().len(), 1);
        let cur = rules::load(&c).unwrap();
        assert_eq!(
            session(&mut c, &cur, &mut |t| Ok(t.to_string()), &mut |_| false).unwrap(),
            Ended::Unchanged
        );
    }
}
