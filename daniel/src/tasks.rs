//! The operational tasks database, apart from the catalogs: Suzan's planned actions and Julie's
//! list (daniel_spec §12, suzan_spec). Daniel records a pending action; the assignee acts and
//! logs; Daniel settles it or marks it failed. `--dry-run` is stored on the task.
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};

const SCHEMA: &str = include_str!("../schema/tasks_001.sql");
/// One open Suzan task per entry (a partial unique index).
const ONE_OPEN_SUZAN: &str = include_str!("../schema/tasks_002.sql");

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

/// Where the tasks file lives: the configured path, or `tasks.db` in Daniel's folder.
pub fn locate(path: &str, dir: &Path) -> PathBuf {
    if path.trim().is_empty() {
        dir.join("tasks.db")
    } else {
        windups::paths::expand(path)
    }
}

/// Opens (and migrates) the operational tasks database.
pub fn open(path: &Path) -> Result<Connection, String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let c = Connection::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    c.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")
        .map_err(|e| e.to_string())?;
    c.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
    c.execute_batch(ONE_OPEN_SUZAN).map_err(|e| e.to_string())?;
    Ok(c)
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// A task Daniel records as pending for another windup.
pub struct NewTask<'a> {
    /// What kind of work this is (`subtitles`, …).
    pub kind: &'a str,
    /// Who should do it.
    pub assigned_to: &'a str,
    /// The action they should take.
    pub action: &'a str,
    /// The catalog the work is about, when there is one.
    pub catalog: Option<&'a str>,
    /// The record the work is about, when there is one.
    pub record_id: Option<i64>,
    /// When true, the assignee should not write anything.
    pub dry_run: bool,
    /// Who queued the task.
    pub source: &'a str,
}

/// Daniel records a planned action as pending.
pub fn queue(c: &Connection, t: &NewTask) -> Result<i64, String> {
    if t.kind.trim().is_empty() || t.assigned_to.trim().is_empty() || t.action.trim().is_empty() {
        return Err("task_incomplete: kind, assigned_to and action are required".into());
    }
    c.execute(
        "INSERT INTO tasks(kind, assigned_to, action, catalog, record_id, dry_run, source, status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending')",
        params![
            t.kind.trim(),
            t.assigned_to.trim(),
            t.action.trim(),
            t.catalog,
            t.record_id,
            t.dry_run as i64,
            t.source
        ],
    )
    .map_err(|e| match open_suzan(c, t) {
        Some(id) => format!("already_open: Suzan task {id} is still open for this entry"),
        None => err(e),
    })?;
    Ok(c.last_insert_rowid())
}

/// The open Suzan task for the same entry, if one blocks a new one.
fn open_suzan(c: &Connection, t: &NewTask) -> Option<i64> {
    if t.kind.trim() != "suzan" {
        return None;
    }
    c.query_row(
        "SELECT id FROM tasks WHERE kind = 'suzan' AND status IN ('pending', 'logged')
         AND catalog IS ?1 AND record_id IS ?2",
        params![t.catalog, t.record_id],
        |r| r.get(0),
    )
    .ok()
}

/// The assignee acts and writes a log. The task must still be pending.
pub fn log_action(c: &Connection, id: i64, log: &str) -> Result<(), String> {
    let n = c
        .execute(
            "UPDATE tasks SET status = 'logged', log = ?1, updated_at = CURRENT_TIMESTAMP
             WHERE id = ?2 AND status = 'pending'",
            params![log, id],
        )
        .map_err(err)?;
    if n == 0 {
        return Err(format!("not_pending: task {id} is not pending"));
    }
    Ok(())
}

/// Daniel settles a logged (or, for a dry run that never needed acting, pending) task.
pub fn settle(c: &Connection, id: i64) -> Result<(), String> {
    finish(c, id, "settled")
}

/// Daniel marks a task failed.
pub fn fail(c: &Connection, id: i64, why: &str) -> Result<(), String> {
    let n = c
        .execute(
            "UPDATE tasks SET status = 'failed', log = CASE WHEN ?1 = '' THEN log ELSE IFNULL(log, '') || ?1 END,
                    updated_at = CURRENT_TIMESTAMP, settled_at = CURRENT_TIMESTAMP
             WHERE id = ?2 AND status IN ('pending', 'logged')",
            params![why, id],
        )
        .map_err(err)?;
    if n == 0 {
        return Err(format!("not_open: task {id} cannot be failed"));
    }
    Ok(())
}

fn finish(c: &Connection, id: i64, status: &str) -> Result<(), String> {
    let n = c
        .execute(
            "UPDATE tasks SET status = ?1, updated_at = CURRENT_TIMESTAMP, settled_at = CURRENT_TIMESTAMP
             WHERE id = ?2 AND status IN ('pending', 'logged')",
            params![status, id],
        )
        .map_err(err)?;
    if n == 0 {
        return Err(format!("not_open: task {id} cannot be {status}"));
    }
    Ok(())
}

/// Queues a regeneration of a low-confidence stand-in (vectors or a placeholder summary).
pub fn queue_regeneration(
    c: &Connection,
    catalog: &str,
    record_id: i64,
    action: &str,
) -> Result<i64, String> {
    queue(
        c,
        &NewTask {
            kind: "regeneration",
            assigned_to: "tom",
            action,
            catalog: Some(catalog),
            record_id: Some(record_id),
            dry_run: false,
            source: "low-confidence",
        },
    )
}

/// The stored status of a task (`pending`, `done`, …).
pub fn status(c: &Connection, id: i64) -> Result<String, String> {
    c.query_row("SELECT status FROM tasks WHERE id = ?1", [id], |r| r.get(0))
        .optional()
        .map_err(err)?
        .ok_or_else(|| format!("task_not_found: {id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_suzan_flow_records_dry_run_and_settles_or_fails() {
        let d = tempfile::tempdir().unwrap();
        let c = open(&d.path().join("tasks.db")).unwrap();
        let id = queue(
            &c,
            &NewTask {
                kind: "suzan",
                assigned_to: "suzan",
                action: "move the file into the films folder",
                catalog: Some("media"),
                record_id: Some(1),
                dry_run: true,
                source: "daniel",
            },
        )
        .unwrap();
        let dry: i64 = c
            .query_row("SELECT dry_run FROM tasks WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(dry, 1);
        assert_eq!(status(&c, id).unwrap(), "pending");
        log_action(&c, id, "would move it").unwrap();
        assert_eq!(status(&c, id).unwrap(), "logged");
        settle(&c, id).unwrap();
        assert_eq!(status(&c, id).unwrap(), "settled");
        assert!(
            log_action(&c, id, "again")
                .unwrap_err()
                .starts_with("not_pending")
        );

        let failed = queue(
            &c,
            &NewTask {
                kind: "suzan",
                assigned_to: "suzan",
                action: "rename",
                catalog: None,
                record_id: None,
                dry_run: false,
                source: "daniel",
            },
        )
        .unwrap();
        fail(&c, failed, "the path was missing").unwrap();
        let one = NewTask {
            kind: "suzan",
            assigned_to: "suzan",
            action: "move",
            catalog: Some("media"),
            record_id: Some(7),
            dry_run: false,
            source: "suzan",
        };
        let first = queue(&c, &one).unwrap();
        let again = queue(&c, &one).unwrap_err();
        assert!(again.starts_with("already_open"), "{again}");
        settle(&c, first).unwrap();
        queue(&c, &one).expect("a settled task no longer blocks");
        assert_eq!(status(&c, failed).unwrap(), "failed");
        let regen = queue_regeneration(&c, "media", 9, "re-embed chunk 9").unwrap();
        assert_eq!(status(&c, regen).unwrap(), "pending");
    }
}
