//! Sally's sorting rules, kept in her own database (sally.db) in priority order: the first rule
//! whose conditions all match wins. A file no rule matches goes to the fallback; a template that
//! needs a year the record lacks sends the file to Unsorted. She ships with no rules and no
//! fallback: the first run in a terminal asks for one, and without a terminal she refuses.
use crate::layout::{self, NoYear};
use daniel::entries::Entry;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};

const MIGRATIONS: &[&str] = &[include_str!("../schema/sally_001.sql")];

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

/// Opens (and migrates) Sally's rules database.
pub fn open(path: &Path) -> Result<Connection, String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut c = Connection::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    windups::base::schema::migrate(&mut c, "Sally's rules database", MIGRATIONS)?;
    Ok(c)
}

/// One rule. Empty conditions match anything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rule {
    /// Priority: lower runs first.
    pub position: i64,
    /// A label for people.
    pub name: String,
    /// The record's kind (`unidentified` = not identified yet).
    pub kind: Option<String>,
    /// Comma-separated extensions.
    pub ext: Option<String>,
    /// `*` and `?` on the file name.
    pub name_glob: Option<String>,
    /// Where matching files go (a template; see config/sally.toml).
    pub destination: String,
}

fn glob(p: &[u8], s: &[u8]) -> bool {
    match (p.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => glob(&p[1..], s) || (!s.is_empty() && glob(p, &s[1..])),
        (Some(b'?'), Some(_)) => glob(&p[1..], &s[1..]),
        (Some(a), Some(b)) if a == b => glob(&p[1..], &s[1..]),
        _ => false,
    }
}

impl Rule {
    /// Whether every condition matches the entry (case-insensitively).
    pub fn matches(&self, e: &Entry) -> bool {
        let lower = |p: Option<&std::ffi::OsStr>| {
            p.map(|x| x.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        };
        let set = |o: &Option<String>| {
            o.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_lowercase)
        };
        if let Some(k) = set(&self.kind) {
            let mine = if e.resolved() {
                e.kind.to_lowercase()
            } else {
                "unidentified".into()
            };
            if k != mine {
                return false;
            }
        }
        if let Some(x) = set(&self.ext) {
            let ext = lower(e.path.extension());
            if !x
                .split(',')
                .any(|w| w.trim().trim_start_matches('.') == ext)
            {
                return false;
            }
        }
        if let Some(g) = set(&self.name_glob)
            && !glob(g.as_bytes(), lower(e.path.file_name()).as_bytes())
        {
            return false;
        }
        true
    }
}

/// The rules in priority order.
pub fn load(c: &Connection) -> Result<Vec<Rule>, String> {
    let mut st = c
        .prepare(
            "SELECT position, name, kind, ext, name_glob, destination FROM rules ORDER BY position",
        )
        .map_err(err)?;
    let rows = st
        .query_map([], |r| {
            Ok(Rule {
                position: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                ext: r.get(3)?,
                name_glob: r.get(4)?,
                destination: r.get(5)?,
            })
        })
        .map_err(err)?;
    rows.collect::<Result<_, _>>().map_err(err)
}

/// Adds a rule after the others (its `position` is ignored). Returns its position.
pub fn add(c: &Connection, r: &Rule) -> Result<i64, String> {
    layout::check(&r.destination)?;
    c.execute(
        "INSERT INTO rules(position, name, kind, ext, name_glob, destination)
         VALUES ((SELECT IFNULL(MAX(position), 0) + 1 FROM rules), ?1, ?2, ?3, ?4, ?5)",
        params![r.name, r.kind, r.ext, r.name_glob, r.destination],
    )
    .map_err(err)?;
    c.query_row("SELECT MAX(position) FROM rules", [], |r| r.get(0))
        .map_err(err)
}

/// The first rule that matches, if any.
pub fn first_match<'a>(rules: &'a [Rule], e: &Entry) -> Option<&'a Rule> {
    rules.iter().find(|r| r.matches(e))
}

/// Where files go that no rule matches, and where they go when a year is needed but unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fallback {
    /// The fallback template.
    pub template: String,
    /// The Unsorted folder (a template too, usually plain).
    pub unsorted: String,
}

/// The stored fallback, if one was set.
pub fn fallback(c: &Connection) -> Result<Option<Fallback>, String> {
    let get = |k: &str| -> Result<Option<String>, String> {
        c.query_row("SELECT value FROM settings WHERE key = ?1", [k], |r| {
            r.get(0)
        })
        .optional()
        .map_err(err)
    };
    Ok(match (get("fallback")?, get("unsorted")?) {
        (Some(template), Some(unsorted)) => Some(Fallback { template, unsorted }),
        _ => None,
    })
}

/// Stores the fallback (both must start at / or ~).
pub fn set_fallback(c: &Connection, f: &Fallback) -> Result<(), String> {
    layout::check(&f.template)?;
    layout::check(&f.unsorted)?;
    for (k, v) in [("fallback", &f.template), ("unsorted", &f.unsorted)] {
        c.execute("INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![k, v.trim()])
            .map_err(err)?;
    }
    Ok(())
}

/// The Unsorted folder that goes with a fallback template: `name` beside its fixed start (the
/// part before the first placeholder).
pub fn unsorted_beside(template: &str, name: &str) -> String {
    let fixed = template
        .split('{')
        .next()
        .unwrap_or("")
        .trim_end_matches('/');
    format!("{fixed}/{}", name.trim_matches('/'))
}

/// Where `e` goes and why (the rule's name, `fallback` or `unsorted`).
pub fn destination(rules: &[Rule], fb: &Fallback, e: &Entry) -> (PathBuf, String) {
    let (template, why) = match first_match(rules, e) {
        Some(r) => (
            r.destination.as_str(),
            format!(
                "rule {}{}",
                r.position,
                if r.name.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", r.name)
                }
            ),
        ),
        None => (fb.template.as_str(), "fallback".to_string()),
    };
    match layout::render(template, e) {
        Ok(p) => (p, why),
        Err(NoYear) => {
            let p = layout::render(&fb.unsorted, e)
                .unwrap_or_else(|_| windups::paths::expand(&fb.unsorted));
            (p, format!("unsorted (no year for the {why})"))
        }
    }
}

/// The message when no fallback is set and nobody can be asked.
pub fn refusal(suggest: &str, unsorted: &str) -> String {
    format!(
        "no fallback location is set for files that match no rule, and there is no terminal to ask in. Set one with:\n  sally fallback \"{suggest}\" --unsorted \"{unsorted}\"\n(or run sally once in a terminal and answer the question)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: &str, path: &str, year: Option<i64>) -> Entry {
        Entry {
            media_id: Some(1),
            lifecycle: "complete".into(),
            kind: kind.into(),
            year,
            path: path.into(),
            ..Entry::default()
        }
    }

    #[test]
    fn the_first_matching_rule_wins_and_the_rest_fall_back_or_go_unsorted() {
        let d = tempfile::tempdir().unwrap();
        let c = open(&d.path().join("sally.db")).unwrap();
        assert!(load(&c).unwrap().is_empty(), "ships with no rules");
        assert!(fallback(&c).unwrap().is_none());
        add(
            &c,
            &Rule {
                name: "clips".into(),
                ext: Some("webm, .MP4".into()),
                name_glob: Some("clip*".into()),
                destination: "/lib/Clips".into(),
                ..Rule::default()
            },
        )
        .unwrap();
        add(
            &c,
            &Rule {
                kind: Some("movie".into()),
                destination: "/lib/Movies/{title}".into(),
                ..Rule::default()
            },
        )
        .unwrap();
        assert!(
            add(
                &c,
                &Rule {
                    destination: "relative".into(),
                    ..Rule::default()
                }
            )
            .is_err()
        );
        let fb = Fallback {
            template: "/lib/{century}/{decade}/{year}".into(),
            unsorted: unsorted_beside("/lib/{century}/{decade}/{year}", "Unsorted"),
        };
        assert_eq!(fb.unsorted, "/lib/Unsorted");
        set_fallback(&c, &fb).unwrap();
        let fb = fallback(&c).unwrap().unwrap();
        let rules = load(&c).unwrap();
        let (p, why) = destination(&rules, &fb, &entry("movie", "/in/Clip one.MP4", None));
        assert_eq!(
            (p.as_path(), why.as_str()),
            (Path::new("/lib/Clips/Clip one.MP4"), "rule 1 (clips)")
        );
        let mut m = entry("movie", "/in/m.mkv", None);
        m.title = "Heat".into();
        assert_eq!(
            destination(&rules, &fb, &m).0,
            Path::new("/lib/Movies/Heat/m.mkv")
        );
        assert_eq!(
            destination(&rules, &fb, &entry("song", "/in/s.mp3", Some(1975))).0,
            Path::new("/lib/1900s/1970s/1975/s.mp3")
        );
        let (p, why) = destination(&rules, &fb, &entry("song", "/in/s.mp3", None));
        assert_eq!(p, Path::new("/lib/Unsorted/s.mp3"));
        assert!(why.starts_with("unsorted"), "{why}");
        let mut loose = entry("", "/in/x.avi", None);
        loose.lifecycle = "not_identified".into();
        assert!(
            Rule {
                kind: Some("Unidentified".into()),
                ..Rule::default()
            }
            .matches(&loose)
        );
    }
}
