//! Entries for the windups that act on files (Lauren tags, Suzan moves): each file in media.db
//! with what Daniel knows about its work, read in one place so neither guesses. The few writes
//! they need (a moved path, a tagged stamp) are here too, so Daniel stays the one writer.
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};

/// Lifecycle stages that count as a resolved identity (an entry Lauren may write from).
pub const RESOLVED: [&str; 3] = ["unverified", "incomplete", "complete"];

/// One file and its work, as Daniel has it. Empty strings and None mean "not known".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    /// files.id
    pub file_id: i64,
    /// Where the file is, as recorded.
    pub path: PathBuf,
    /// The settled media row, when the file has one.
    pub media_id: Option<i64>,
    /// movie, episode, show, unknown, ...
    pub kind: String,
    /// Title of the work (for an episode, the episode's own title when known).
    pub title: String,
    /// Release year.
    pub year: Option<i64>,
    /// Release or air date (ISO 8601), when known.
    pub date: String,
    /// Original production date, when a source stated it (see [`crate::dates`]).
    pub original_date: String,
    /// The channel it came from, when it is online media.
    pub channel: String,
    /// The site of that channel (youtube, ...).
    pub site: String,
    /// The show's title, for an episode.
    pub show: String,
    /// Season number, for an episode.
    pub season: Option<i64>,
    /// Episode number, for an episode.
    pub episode: Option<i64>,
    /// Lifecycle stage (unverified, complete, not_identified, ...).
    pub lifecycle: String,
    /// The chosen (or first) description.
    pub description: String,
    /// Genre names.
    pub genres: Vec<String>,
    /// (source, value) external ids of the work, such as ("imdb", "tt0133093").
    pub ids: Vec<(String, String)>,
    /// The poster: a local file when one was saved, else its URL.
    pub poster: String,
}

impl Entry {
    /// True when Daniel holds a resolved identity for this file. Unresolved, needs-judgment
    /// and not-identified entries are never written into a file (lauren_spec `2, hard gate).
    pub fn resolved(&self) -> bool {
        self.media_id.is_some() && RESOLVED.contains(&self.lifecycle.as_str())
    }
}

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

/// True when `path` is one of `roots` or inside one (component-wise, so /a/b does not match /a/bc).
pub fn within(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|r| path.starts_with(r))
}

/// The forms a user-given path may be recorded under: as given (made absolute) and canonical.
pub fn root_forms(given: &[PathBuf]) -> Vec<PathBuf> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut out = Vec::with_capacity(given.len() * 2);
    for g in given {
        let abs = if g.is_absolute() {
            g.clone()
        } else {
            cwd.join(g)
        };
        if let Ok(c) = std::fs::canonicalize(&abs)
            && c != abs
        {
            out.push(c);
        }
        out.push(abs);
    }
    out
}

/// Every file recorded under `roots` (see [`root_forms`]), with its work's details, by path.
pub fn under(c: &Connection, roots: &[PathBuf]) -> Result<Vec<Entry>, String> {
    select(c, "", [], |p| within(p, roots))
}

/// One recorded file by its `files` row id, with its work's details.
pub fn by_id(c: &Connection, file_id: i64) -> Result<Option<Entry>, String> {
    Ok(select(c, "WHERE f.id = ?1", [file_id], |_| true)?
        .into_iter()
        .next())
}

fn select<P: rusqlite::Params>(
    c: &Connection,
    filter: &str,
    p: P,
    keep: impl Fn(&Path) -> bool,
) -> Result<Vec<Entry>, String> {
    let mut st = c
        .prepare(&format!(
            "SELECT f.id, f.path, m.id, m.kind, m.title, m.year, m.date, m.season, m.episode, m.lifecycle, m.parent_id,
                    m.original_date,
                    (SELECT e.name FROM media_entities me JOIN entities e ON e.id = me.entity_id
                      WHERE me.media_id = m.id AND me.role = 'channel' LIMIT 1),
                    (SELECT e.source FROM media_entities me JOIN entities e ON e.id = me.entity_id
                      WHERE me.media_id = m.id AND me.role = 'channel' LIMIT 1)
             FROM files f LEFT JOIN media m ON m.id = f.media_id AND m.status = 'chosen'
             {filter} ORDER BY f.path"
        ))
        .map_err(err)?;
    let mut rows = st.query(p).map_err(err)?;
    let mut out = Vec::new();
    while let Some(r) = rows.next().map_err(err)? {
        let path = PathBuf::from(r.get::<_, String>(1).map_err(err)?);
        if !keep(&path) {
            continue;
        }
        let text = |i: usize| -> Result<String, String> {
            Ok(r.get::<_, Option<String>>(i)
                .map_err(err)?
                .unwrap_or_default())
        };
        let mut e = Entry {
            file_id: r.get(0).map_err(err)?,
            media_id: r.get(2).map_err(err)?,
            kind: text(3)?,
            title: text(4)?,
            year: r.get(5).map_err(err)?,
            date: text(6)?,
            season: r.get(7).map_err(err)?,
            episode: r.get(8).map_err(err)?,
            lifecycle: text(9)?,
            original_date: text(11)?,
            channel: text(12)?,
            site: text(13)?,
            path,
            ..Entry::default()
        };
        let parent: Option<i64> = r.get(10).map_err(err)?;
        if let Some(id) = e.media_id {
            details(c, id, parent, &mut e)?;
        }
        out.push(e);
    }
    Ok(out)
}

/// The show above an episode or season (up to two parents up).
fn show_of(c: &Connection, mut parent: Option<i64>) -> Result<Option<(i64, String)>, String> {
    for _ in 0..2 {
        let Some(p) = parent else { return Ok(None) };
        let row: Option<(String, Option<String>, Option<i64>)> = c
            .query_row(
                "SELECT kind, title, parent_id FROM media WHERE id = ?1",
                [p],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(err)?;
        let Some((kind, title, up)) = row else {
            return Ok(None);
        };
        if kind == "show" {
            return Ok(Some((p, title.unwrap_or_default())));
        }
        parent = up;
    }
    Ok(None)
}

fn details(c: &Connection, id: i64, parent: Option<i64>, e: &mut Entry) -> Result<(), String> {
    let show = show_of(c, parent)?;
    if let Some((_, t)) = &show {
        e.show = t.clone();
    }
    e.description = c
        .query_row(
            "SELECT text FROM texts WHERE media_id = ?1 AND field = 'description' ORDER BY chosen DESC, id LIMIT 1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?
        .unwrap_or_default();
    let mut st = c
        .prepare("SELECT g.name FROM media_genres mg JOIN genres g ON g.id = mg.genre_id WHERE mg.media_id = ?1 ORDER BY g.name")
        .map_err(err)?;
    e.genres = st
        .query_map([id], |r| r.get(0))
        .map_err(err)?
        .collect::<Result<_, _>>()
        .map_err(err)?;
    let mut st = c
        .prepare("SELECT source, value FROM external_ids WHERE media_id = ?1 AND scope IN ('', 'episode') ORDER BY source")
        .map_err(err)?;
    e.ids = st
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(err)?
        .collect::<Result<_, _>>()
        .map_err(err)?;
    // The work's own poster, else the show's.
    for m in std::iter::once(id).chain(show.map(|(s, _)| s)) {
        let p: Option<(Option<String>, Option<String>)> = c
            .query_row(
                "SELECT local_path, url FROM art WHERE media_id = ?1 AND kind = 'poster' ORDER BY chosen DESC, id LIMIT 1",
                [m],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(err)?;
        if let Some((local, url)) = p {
            e.poster = local.filter(|l| !l.is_empty()).or(url).unwrap_or_default();
            if !e.poster.is_empty() {
                break;
            }
        }
    }
    Ok(())
}

/// Where media.db is: `configured` when set, else the shared windups setting.
pub fn media_db(configured: &str) -> Result<PathBuf, String> {
    if configured.trim().is_empty() {
        Ok(windups::Settings::load()?.database_path())
    } else {
        Ok(windups::paths::expand(configured))
    }
}

/// True when a file row already has this path.
pub fn path_taken(c: &Connection, path: &Path) -> Result<bool, String> {
    c.query_row(
        "SELECT count(*) > 0 FROM files WHERE path = ?1",
        [path.to_string_lossy()],
        |r| r.get(0),
    )
    .map_err(err)
}

/// Records a file's new path after a move (Suzan reports it; Daniel writes it).
pub fn set_path(c: &Connection, file_id: i64, new: &Path) -> Result<(), String> {
    let n = c
        .execute(
            "UPDATE files SET path = ?1 WHERE id = ?2",
            params![new.to_string_lossy(), file_id],
        )
        .map_err(err)?;
    if n == 0 {
        return Err(format!(
            "file_not_found: file {file_id} is not in the catalog"
        ));
    }
    Ok(())
}

/// Stamps `files.tagged_at`: the file was just written from the database (Lauren).
pub fn mark_tagged(c: &Connection, file_id: i64) -> Result<(), String> {
    c.execute(
        "UPDATE files SET tagged_at = CURRENT_TIMESTAMP WHERE id = ?1",
        [file_id],
    )
    .map(|_| ())
    .map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_under_a_folder_carry_the_work_and_its_show() {
        let d = tempfile::tempdir().unwrap();
        let c = windups::db::open(&d.path().join("media.db")).unwrap();
        c.execute_batch(
            "INSERT INTO media(id, kind, title, lifecycle) VALUES (1, 'show', 'Some Show', 'unverified');
             INSERT INTO media(id, kind, title, season, episode, parent_id, lifecycle) VALUES (2, 'episode', 'Pilot', 1, 1, 1, 'complete');
             INSERT INTO media(id, kind, title, lifecycle) VALUES (3, 'unknown', 'loose', 'not_identified');
             INSERT INTO files(id, path, media_id) VALUES (1, '/in/a/ep.mp4', 2), (2, '/in/ab/x.mp4', 3), (3, '/in/a/loose.mkv', 3);
             INSERT INTO art(media_id, kind, source, url) VALUES (1, 'poster', 'tmdb', 'https://example.invalid/p.jpg');
             INSERT INTO genres(id, name) VALUES (1, 'Drama');
             INSERT INTO media_genres(media_id, genre_id) VALUES (2, 1);
             INSERT INTO external_ids(media_id, source, scope, value) VALUES (2, 'imdb', '', 'tt1');",
        )
        .unwrap();
        let es = under(&c, &[PathBuf::from("/in/a")]).unwrap();
        assert_eq!(es.len(), 2, "/in/ab is not inside /in/a");
        let ep = es.iter().find(|e| e.kind == "episode").unwrap();
        assert_eq!(
            (ep.show.as_str(), ep.season, ep.episode),
            ("Some Show", Some(1), Some(1))
        );
        assert_eq!(
            ep.poster, "https://example.invalid/p.jpg",
            "the show's poster"
        );
        assert_eq!(ep.genres, vec!["Drama".to_string()]);
        assert_eq!(ep.ids, vec![("imdb".to_string(), "tt1".to_string())]);
        assert!(ep.resolved());
        let loose = es.iter().find(|e| e.kind == "unknown").unwrap();
        assert!(!loose.resolved(), "not identified is never written");
        set_path(&c, 1, Path::new("/lib/ep.mp4")).unwrap();
        assert!(path_taken(&c, Path::new("/lib/ep.mp4")).unwrap());
        mark_tagged(&c, 1).unwrap();
    }
}
