//! What Lauren would write into one file: exiftool tags built only from Daniel's record (never
//! a fresh guess, never a placeholder), in the tag family the file's format takes.
use crate::config::Config;
use daniel::entries::Entry;
use std::path::Path;

/// The tag family a file takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// MP4, MOV, M4A...: iTunes-style ItemList atoms; cover art allowed.
    QuickTime,
    /// Images: XMP Dublin Core.
    Xmp,
}

/// One exiftool assignment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    /// The exiftool tag name with its group (`ItemList:Title`).
    pub name: &'static str,
    /// The value, as Daniel holds it.
    pub value: String,
    /// Write the value as is (exiftool `#=`), skipping its date or number conversion.
    pub raw: bool,
    /// What this is, in plain words, for the report.
    pub what: &'static str,
}

impl Tag {
    /// The exiftool argument (`-Name=value` or `-Name#=value`).
    pub fn arg(&self) -> String {
        format!(
            "-{}{}={}",
            self.name,
            if self.raw { "#" } else { "" },
            self.value
        )
    }
}

/// The file's extension, lower case.
pub fn ext(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// Which family the file's extension is set up for, if any.
pub fn family(path: &Path, cfg: &Config) -> Option<Family> {
    let e = ext(path);
    let has = |list: &[String]| list.iter().any(|x| x.eq_ignore_ascii_case(&e));
    if has(&cfg.formats.quicktime) {
        Some(Family::QuickTime)
    } else if has(&cfg.formats.xmp) {
        Some(Family::Xmp)
    } else {
        None
    }
}

/// Cuts `s` to at most `max` bytes on a character boundary.
fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].trim_end().to_string()
}

/// The tags for `e` in family `fam`. Empty values are left out.
pub fn tags(e: &Entry, fam: Family, cfg: &Config) -> Vec<Tag> {
    let mut out = Vec::new();
    let mut put = |name, value: String, raw, what| {
        if !value.trim().is_empty() {
            out.push(Tag {
                name,
                value: value.trim().to_string(),
                raw,
                what,
            });
        }
    };
    let date = if e.date.is_empty() {
        e.year.map(|y| y.to_string()).unwrap_or_default()
    } else {
        e.date.clone()
    };
    let ids = e
        .ids
        .iter()
        .map(|(s, v)| format!("{s}:{v}"))
        .collect::<Vec<_>>()
        .join("; ");
    match fam {
        Family::QuickTime => {
            put("ItemList:Title", e.title.clone(), false, "title");
            put("ItemList:ContentCreateDate", date, true, "date");
            put("ItemList:Genre", e.genres.join(", "), false, "genre");
            put(
                "ItemList:Description",
                cut(&e.description, cfg.tags.description_max),
                false,
                "description",
            );
            put(
                "ItemList:LongDescription",
                e.description.clone(),
                false,
                "description",
            );
            let media_type = match e.kind.as_str() {
                "movie" => "Movie",
                "episode" => "TV Show",
                _ => "",
            };
            put("ItemList:MediaType", media_type.into(), false, "media type");
            if e.kind == "episode" {
                put("ItemList:TVShow", e.show.clone(), false, "show");
                let num = |n: Option<i64>| n.map(|n| n.to_string()).unwrap_or_default();
                put("ItemList:TVSeason", num(e.season), false, "season");
                put("ItemList:TVEpisode", num(e.episode), false, "episode");
            }
            put("ItemList:Comment", ids, false, "ids");
        }
        Family::Xmp => {
            put("XMP-dc:Title", e.title.clone(), false, "title");
            put("XMP-dc:Date", date, true, "date");
            put(
                "XMP-dc:Description",
                e.description.clone(),
                false,
                "description",
            );
            put("XMP-dc:Identifier", ids, false, "ids");
        }
    }
    out
}

/// The distinct things the tags cover, in order (for "I saved the title, date and genre").
pub fn covers(tags: &[Tag]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for t in tags {
        if !out.contains(&t.what) {
            out.push(t.what);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        Config::load(Some(Path::new("/nonexistent"))).unwrap()
    }

    #[test]
    fn an_episode_gets_show_season_and_episode_and_no_empty_tags() {
        let e = Entry {
            kind: "episode".into(),
            title: "Pilot".into(),
            show: "Some Show".into(),
            season: Some(1),
            episode: Some(2),
            year: Some(2005),
            ids: vec![("imdb".into(), "tt1".into())],
            ..Entry::default()
        };
        let t = tags(&e, Family::QuickTime, &cfg());
        let args: Vec<String> = t.iter().map(Tag::arg).collect();
        assert!(args.contains(&"-ItemList:TVShow=Some Show".to_string()));
        assert!(args.contains(&"-ItemList:ContentCreateDate#=2005".to_string()));
        assert!(args.contains(&"-ItemList:MediaType=TV Show".to_string()));
        assert!(
            !args.iter().any(|a| a.starts_with("-ItemList:Genre")),
            "no genre known"
        );
        assert_eq!(
            covers(&t),
            vec![
                "title",
                "date",
                "media type",
                "show",
                "season",
                "episode",
                "ids"
            ]
        );
    }

    #[test]
    fn families_follow_the_config_and_descriptions_are_cut_on_a_char_boundary() {
        let c = cfg();
        assert_eq!(family(Path::new("/a/B.MP4"), &c), Some(Family::QuickTime));
        assert_eq!(family(Path::new("/a/b.jpg"), &c), Some(Family::Xmp));
        assert_eq!(family(Path::new("/a/b.mkv"), &c), None);
        assert_eq!(cut("ééé", 3), "é");
    }
}
