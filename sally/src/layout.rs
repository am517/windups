//! Filling a destination template from Daniel's record, with names made safe for any disk. A
//! template is a folder (the file keeps its name) unless its last part uses `{filename}`,
//! `{stem}` or `{ext}`, in which case it is the whole path.
use daniel::dates::sort_year;
use daniel::entries::Entry;
use std::path::{Path, PathBuf};

/// Longest name of one folder or file, in bytes (most disks allow 255).
const MAX_NAME: usize = 200;

/// A template needed a year (`{year}`, `{decade}`, `{century}`) the record doesn't have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoYear;

/// One placeholder's value ("" when unknown; None when it needs a year that is unknown).
fn value(e: &Entry, name: &str) -> Option<String> {
    let name_of = |p: Option<&std::ffi::OsStr>| {
        p.map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let stem = name_of(e.path.file_stem());
    let num = |n: Option<i64>, pad: bool| match n {
        Some(n) if pad => format!("{n:02}"),
        Some(n) => n.to_string(),
        None => String::new(),
    };
    let year = sort_year(&e.original_date, e.year, &e.date);
    Some(match name {
        "year" => year?.to_string(),
        "decade" => format!("{}s", year? / 10 * 10),
        "century" => format!("{}s", year? / 100 * 100),
        "title" if e.title.trim().is_empty() => stem,
        "title" => e.title.clone(),
        "show" => e.show.clone(),
        "season" => num(e.season, false),
        "season:02" => num(e.season, true),
        "episode" => num(e.episode, false),
        "episode:02" => num(e.episode, true),
        "kind" if e.kind.is_empty() => "unknown".into(),
        "kind" => e.kind.clone(),
        "ext" => name_of(e.path.extension()),
        "filename" => name_of(e.path.file_name()),
        "stem" => stem,
        _ => format!("{{{name}}}"),
    })
}

/// The placeholders a template may use.
pub const PLACEHOLDERS: &[&str] = &[
    "century",
    "decade",
    "year",
    "title",
    "show",
    "season",
    "season:02",
    "episode",
    "episode:02",
    "kind",
    "ext",
    "filename",
    "stem",
];

/// Placeholders in `template` that Sally doesn't know.
pub fn unknown_placeholders(template: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i..].find('}') else { break };
        let name = &rest[i + 1..i + j];
        if !PLACEHOLDERS.contains(&name) {
            out.push(name.to_string());
        }
        rest = &rest[i + j + 1..];
    }
    out
}

/// Makes one name safe: no separators or characters disks refuse, no leading dot, no trailing
/// dot or space, not too long (the extension is kept).
pub fn safe(name: &str) -> String {
    let mut s = String::with_capacity(name.len());
    for ch in name.chars() {
        match ch {
            ':' => s.push_str(" -"),
            '/' | '\\' | '|' | '<' | '>' => s.push('-'),
            '"' => s.push('\''),
            '*' | '?' => {}
            c if c.is_control() => {}
            c => s.push(c),
        }
    }
    let mut s = tidy(&s);
    s = s
        .trim_start_matches('.')
        .trim_end_matches(['.', ' '])
        .to_string();
    if s.len() > MAX_NAME {
        let ext = Path::new(&s)
            .extension()
            .map(|x| x.to_string_lossy().into_owned());
        let keep = MAX_NAME - ext.as_ref().map_or(0, |x| x.len() + 1);
        let mut end = keep.min(s.len());
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        let head = s[..end].trim_end().to_string();
        s = match ext {
            Some(x) => format!("{head}.{x}"),
            None => head,
        };
    }
    s
}

/// Drops what a missing value leaves behind: empty brackets, doubled spaces, a dangling dash.
fn tidy(s: &str) -> String {
    let mut t = s.to_string();
    for (from, to) in [
        ("()", ""),
        ("[]", ""),
        ("( )", ""),
        (" - .", "."),
        (" .", "."),
        ("  ", " "),
    ] {
        while t.contains(from) {
            t = t.replace(from, to);
        }
    }
    let t = t.trim();
    t.trim_end_matches(" -")
        .trim_start_matches("- ")
        .trim()
        .to_string()
}

/// Whether a template names the whole path (its last part uses the file's name or extension).
pub fn names_the_file(template: &str) -> bool {
    let last = template.rsplit('/').next().unwrap_or("");
    ["{filename}", "{stem}", "{ext}"]
        .iter()
        .any(|p| last.contains(p))
}

/// Checks a template: it must start at `/` or `~`.
pub fn check(template: &str) -> Result<(), String> {
    let t = template.trim();
    if t.starts_with('/') || t == "~" || t.starts_with("~/") {
        Ok(())
    } else {
        Err(format!(
            "a destination must start with / or ~ (got \"{t}\")"
        ))
    }
}

/// Fills one part of a template.
fn fill(part: &str, e: &Entry) -> Result<String, NoYear> {
    let mut out = String::with_capacity(part.len() + 32);
    let mut rest = part;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        match rest[i..].find('}') {
            Some(j) => {
                let v = value(e, &rest[i + 1..i + j]).ok_or(NoYear)?;
                // A value must not add folders of its own.
                out.push_str(&v.replace(['/', '\\'], "-"));
                rest = &rest[i + j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    Ok(safe(&out))
}

/// Fills `template` for `e`: the file's new full path. Only the parts with placeholders are
/// made safe; the fixed parts are kept as written.
pub fn render(template: &str, e: &Entry) -> Result<PathBuf, NoYear> {
    let expanded = windups::paths::expand(template.trim())
        .to_string_lossy()
        .into_owned();
    let mut path = PathBuf::from(if expanded.starts_with('/') { "/" } else { "" });
    for part in expanded.split('/') {
        let part = if part.contains('{') {
            fill(part, e)?
        } else {
            part.to_string()
        };
        if !part.is_empty() && part != "." && part != ".." {
            path.push(part);
        }
    }
    if !names_the_file(template)
        && let Some(name) = e.path.file_name()
    {
        path.push(safe(&name.to_string_lossy()));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(title: &str, path: &str) -> Entry {
        Entry {
            media_id: Some(1),
            lifecycle: "unverified".into(),
            kind: "movie".into(),
            title: title.into(),
            path: path.into(),
            ..Entry::default()
        }
    }

    #[test]
    fn century_decade_and_year_use_the_original_date_first() {
        let mut e = entry("Night", "/in/n.mkv");
        e.year = Some(2004);
        e.original_date = "1968-10-01".into();
        assert_eq!(
            render("/lib/{century}/{decade}/{year}", &e).unwrap(),
            Path::new("/lib/1900s/1960s/1968/n.mkv")
        );
        assert_eq!(
            render("/lib/{title} ({year}).{ext}", &e).unwrap(),
            Path::new("/lib/Night (1968).mkv")
        );
        assert_eq!(render("/lib/{year}", &entry("x", "/in/a.mp4")), Err(NoYear));
        assert_eq!(
            render("/lib/{kind}/{title}", &entry("x", "/in/a.mp4")).unwrap(),
            Path::new("/lib/movie/x/a.mp4")
        );
    }

    #[test]
    fn a_value_cannot_climb_out_or_hide() {
        let e = entry("../../etc/x", "/in/a.mp4");
        let t = render("/lib/{title}", &e).unwrap();
        assert!(t.starts_with("/lib"), "{}", t.display());
        assert_eq!(t.components().count(), 4, "{}", t.display());
        assert_eq!(safe(".hidden."), "hidden");
        assert!(safe(&"é".repeat(300)).len() <= MAX_NAME);
        assert!(check("Movies/{title}").is_err());
        assert!(check("~/Movies").is_ok());
    }
}
