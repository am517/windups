//! Daniel's side of the pipeline: he registers new files (by path and name only) and completes
//! tasks, and each update goes through [`crate::routing`] to decide who acts next.
use crate::entries;
use crate::routing::{self, Known, Update};
use crate::tasks;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};

/// What registering a file did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    /// The file's `files` row id.
    pub file_id: i64,
    /// False when Daniel already knew the path (nothing new was routed).
    pub new: bool,
    /// The tasks routed for it.
    pub tasks: Vec<i64>,
}

/// The absolute form of `path` (relative paths are taken from the current folder).
pub fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A file's size and modification time (Unix seconds, as text), if it can be read.
pub fn stat(path: &Path) -> Option<(i64, String)> {
    let m = std::fs::metadata(path).ok()?;
    let secs = m
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    Some((m.len() as i64, secs.to_string()))
}

/// Records a new file by its path and routes its first tasks. A path Daniel already knows is
/// left alone.
pub fn register(
    media: &Connection,
    tasks_db: &Connection,
    path: &Path,
    max_chain: usize,
) -> Result<Registered, String> {
    let path = absolute(path);
    let text = path.to_string_lossy().into_owned();
    let known: Option<i64> = media
        .query_row("SELECT id FROM files WHERE path = ?1", [&text], |r| {
            r.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(file_id) = known {
        return Ok(Registered {
            file_id,
            new: false,
            tasks: Vec::new(),
        });
    }
    let (size, mtime) = stat(&path).map_or((None, None), |(s, m)| (Some(s), Some(m)));
    media
        .execute(
            "INSERT INTO files(path, size, mtime) VALUES (?1, ?2, ?3)",
            params![text, size, mtime],
        )
        .map_err(|e| e.to_string())?;
    let file_id = media.last_insert_rowid();
    let tasks = routing::route(
        tasks_db,
        file_id,
        &Update::Registered,
        Known::default(),
        None,
        max_chain,
    )?;
    Ok(Registered {
        file_id,
        new: true,
        tasks,
    })
}

/// Settles (or, when `ok` is false, fails) a task with its log, then routes what follows from
/// the entry as it now stands. Returns the tasks routed next.
pub fn complete(
    media: &Connection,
    tasks_db: &Connection,
    id: i64,
    ok: bool,
    log: &str,
    max_chain: usize,
    dates: &crate::config::DatesCfg,
) -> Result<Vec<i64>, String> {
    let t = tasks::get(tasks_db, id)?;
    if ok {
        if !log.trim().is_empty() {
            tasks::log_action(tasks_db, id, log.trim())?;
        }
        tasks::settle(tasks_db, id)?;
    } else {
        tasks::fail(tasks_db, id, log.trim())?;
    }
    let (Some(routing::ENTRY), Some(file_id)) = (t.catalog.as_deref(), t.record_id) else {
        return Ok(Vec::new());
    };
    let entry = entries::by_id(media, file_id)?;
    let known = Known {
        resolved: entry.as_ref().is_some_and(|e| e.resolved()),
        date_check: entry.as_ref().is_some_and(|e| {
            crate::dates::verdict(dates, &e.site, &e.channel) == crate::dates::Verdict::Check
        }),
    };
    let update = Update::Finished {
        windup: &t.assigned_to,
        ok,
    };
    routing::route(tasks_db, file_id, &update, known, Some(id), max_chain)
}

/// After a windup rewrote a file in place (Lauren's tags), its size, mtime and content hash
/// change: Daniel refreshes them on the same row, so it is never taken for a new file. `hash` is
/// the new content hash when the writer knows it; otherwise the stale one is cleared for Larry to
/// hash again.
pub fn refresh(media: &Connection, file_id: i64, hash: Option<&str>) -> Result<(), String> {
    let path: String = media
        .query_row("SELECT path FROM files WHERE id = ?1", [file_id], |r| {
            r.get(0)
        })
        .map_err(|e| format!("file {file_id}: {e}"))?;
    let (size, mtime) = stat(Path::new(&path)).map_or((None, None), |(s, m)| (Some(s), Some(m)));
    media
        .execute(
            "UPDATE files SET size = ?1, mtime = ?2, hash = ?3 WHERE id = ?4",
            params![size, mtime, hash, file_id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registered_file_flows_from_sally_to_jack_to_lauren_and_sally() {
        let d = tempfile::tempdir().unwrap();
        let media = windups::db::open(&d.path().join("media.db")).unwrap();
        let tdb = tasks::open(&d.path().join("tasks.db")).unwrap();
        let f = d.path().join("clip.mp4");
        std::fs::write(&f, b"x").unwrap();
        let r = register(&media, &tdb, &f, 8).unwrap();
        assert!(r.new);
        assert!(!register(&media, &tdb, &f, 8).unwrap().new);
        let (sally, jack) = (r.tasks[0], r.tasks[1]);
        assert!(
            complete(&media, &tdb, sally, true, "moved", 8, &Default::default())
                .unwrap()
                .is_empty()
        );
        assert_eq!(tasks::ready(&tdb, 5).unwrap()[0].id, jack);
        // Jack identified it well
        media
            .execute("INSERT INTO media(kind, title, lifecycle, status) VALUES ('movie', 'A', 'complete', 'chosen')", [])
            .unwrap();
        media
            .execute(
                "UPDATE files SET media_id = ?1 WHERE id = ?2",
                params![media.last_insert_rowid(), r.file_id],
            )
            .unwrap();
        let next = complete(&media, &tdb, jack, true, "", 8, &Default::default()).unwrap();
        let ready: Vec<String> = tasks::ready(&tdb, 5)
            .unwrap()
            .into_iter()
            .map(|t| t.assigned_to)
            .collect();
        assert_eq!(ready, vec!["lauren"], "Sally waits for Lauren");
        assert_eq!(tasks::get(&tdb, next[1]).unwrap().kind, "sort");
        complete(
            &media,
            &tdb,
            next[0],
            false,
            "exiftool missing",
            8,
            &Default::default(),
        )
        .unwrap();
        assert_eq!(
            tasks::ready(&tdb, 5).unwrap()[0].id,
            next[1],
            "a failed blocker unblocks"
        );
    }
}
