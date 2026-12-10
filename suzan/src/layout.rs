//! Where a file goes in the library: the pattern for its kind, filled from Daniel's record,
//! with names made safe for any disk.
use crate::config::Layout;
use daniel::entries::Entry;
use std::path::{Path, PathBuf};

/// Longest name of one folder or file, in bytes (most disks allow 255).
const MAX_NAME: usize = 200;

/// The pattern for an entry, or None when it stays where it is.
pub fn pattern<'a>(e: &Entry, l: &'a Layout) -> Option<&'a str> {
    let p = if !e.resolved() {
        &l.unidentified
    } else if e.kind == "movie" {
        &l.movie
    } else if e.kind == "episode" && !e.show.is_empty() && e.season.is_some() && e.episode.is_some()
    {
        &l.episode
    } else {
        &l.other
    };
    (!p.trim().is_empty()).then_some(p.as_str())
}

/// One placeholder's value ("" when unknown).
fn value(e: &Entry, name: &str) -> String {
    let file = e
        .path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = e
        .path
        .file_stem()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let num = |n: Option<i64>, pad: bool| match n {
        Some(n) if pad => format!("{n:02}"),
        Some(n) => n.to_string(),
        None => String::new(),
    };
    match name {
        "title" if e.title.trim().is_empty() => stem,
        "title" => e.title.clone(),
        "year" => num(e.year, false),
        "show" => e.show.clone(),
        "season" => num(e.season, false),
        "season:02" => num(e.season, true),
        "episode" => num(e.episode, false),
        "episode:02" => num(e.episode, true),
        "kind" if e.kind.is_empty() => "unknown".into(),
        "kind" => e.kind.clone(),
        "ext" => e
            .path
            .extension()
            .map(|x| x.to_string_lossy().into_owned())
            .unwrap_or_default(),
        "filename" => file,
        "stem" => stem,
        _ => format!("{{{name}}}"),
    }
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

/// Fills `pattern` for `e`: a relative path under the library root (empty parts dropped).
pub fn render(pattern: &str, e: &Entry) -> PathBuf {
    let mut out = String::with_capacity(pattern.len() + 32);
    let mut rest = pattern;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        match rest[i..].find('}') {
            Some(j) => {
                // A value must not add folders of its own.
                out.push_str(&value(e, &rest[i + 1..i + j]).replace(['/', '\\'], "-"));
                rest = &rest[i + j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out.split('/')
        .map(safe)
        .filter(|p| !p.is_empty() && p != "..")
        .collect()
}

/// Where `e` goes, or None when it stays where it is.
pub fn target(e: &Entry, l: &Layout, root: &Path) -> Option<PathBuf> {
    pattern(e, l).map(|p| root.join(render(p, e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        crate::config::Config::load(Some(Path::new("/nonexistent")))
            .unwrap()
            .layout
    }

    fn entry(kind: &str, title: &str, path: &str) -> Entry {
        Entry {
            media_id: Some(1),
            lifecycle: "unverified".into(),
            kind: kind.into(),
            title: title.into(),
            path: path.into(),
            ..Entry::default()
        }
    }

    #[test]
    fn movies_episodes_and_unidentified_files_land_in_their_folders() {
        let root = Path::new("/lib");
        let mut m = entry("movie", "Mission: Impossible", "/in/mi.mkv");
        m.year = Some(1996);
        assert_eq!(
            target(&m, &layout(), root).unwrap(),
            Path::new("/lib/Movies/Mission - Impossible (1996)/Mission - Impossible (1996).mkv")
        );
        let mut ep = entry("episode", "", "/in/x.mp4");
        ep.show = "Some Show".into();
        ep.season = Some(1);
        ep.episode = Some(2);
        assert_eq!(
            target(&ep, &layout(), root).unwrap(),
            Path::new("/lib/TV/Some Show/Season 01/Some Show - S01E02 - x.mp4"),
            "no title: the original name stands in"
        );
        let mut loose = entry("unknown", "loose", "/in/odd name?.webm");
        loose.lifecycle = "not_identified".into();
        assert_eq!(
            target(&loose, &layout(), root).unwrap(),
            Path::new("/lib/Unsorted/odd name.webm")
        );
        let no_year = entry("movie", "Heat", "/in/h.mp4");
        assert_eq!(
            target(&no_year, &layout(), root).unwrap(),
            Path::new("/lib/Movies/Heat/Heat.mp4"),
            "an unknown year leaves no empty brackets"
        );
        let mut keep = layout();
        keep.unidentified = String::new();
        assert!(target(&loose, &keep, root).is_none());
    }

    #[test]
    fn a_value_cannot_climb_out_or_hide() {
        let e = entry("movie", "../../etc/x", "/in/a.mp4");
        let t = target(&e, &layout(), Path::new("/lib")).unwrap();
        assert!(t.starts_with("/lib/Movies"), "{}", t.display());
        assert_eq!(safe(".hidden."), "hidden");
        assert!(safe(&"é".repeat(300)).len() <= MAX_NAME);
    }
}
