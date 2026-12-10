//! The operational tasks database, apart from the catalogs: Suzan's planned actions and Julie's
//! list (daniel_spec §12, suzan_spec). Daniel records a pending action; the assignee acts and
//! logs; Daniel settles it or marks it failed. `--dry-run` is stored on the task.
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};

/// The tasks database's migrations, in order (versioned by `PRAGMA user_version`). The first
/// two are idempotent, so a database made before versioning upgrades cleanly.
const MIGRATIONS: &[&str] = &[
    include_str!("../schema/tasks_001.sql"),
    include_str!("../schema/tasks_002.sql"),
    include_str!("../schema/tasks_003.sql"),
    include_str!("../schema/tasks_004.sql"),
];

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
    let mut c = Connection::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    c.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")
        .map_err(|e| e.to_string())?;
    c.busy_timeout(std::time::Duration::from_secs(10))
        .map_err(|e| e.to_string())?;
    windups::base::schema::migrate(&mut c, "the tasks database", MIGRATIONS)?;
    Ok(c)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
    /// The task that must finish (settled or failed) before this one may run.
    pub blocked_by: Option<i64>,
    /// The task whose completion led to this one.
    pub caused_by: Option<i64>,
    /// A windup that must be installed before this task may run (Walter skips it until then).
    pub needs_windup: Option<&'a str>,
}

/// Daniel records a planned action as pending.
pub fn queue(c: &Connection, t: &NewTask) -> Result<i64, String> {
    if t.kind.trim().is_empty() || t.assigned_to.trim().is_empty() || t.action.trim().is_empty() {
        return Err("task_incomplete: kind, assigned_to and action are required".into());
    }
    c.execute(
        "INSERT INTO tasks(kind, assigned_to, action, catalog, record_id, dry_run, source, status,
                           blocked_by, caused_by, needs_windup)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending', ?8, ?9, ?10)",
        params![
            t.kind.trim(),
            t.assigned_to.trim(),
            t.action.trim(),
            t.catalog,
            t.record_id,
            t.dry_run as i64,
            t.source,
            t.blocked_by,
            t.caused_by,
            t.needs_windup
        ],
    )
    .map_err(|e| match (t.catalog, t.record_id) {
        (Some(cat), Some(rid)) => match open_for(c, t.assigned_to.trim(), cat, rid) {
            Ok(Some(id)) => format!(
                "already_open: {} task {id} is still open for this entry",
                t.assigned_to.trim()
            ),
            _ => err(e),
        },
        _ => err(e),
    })?;
    Ok(c.last_insert_rowid())
}

/// The open (pending or logged) task for this windup and entry, if there is one.
pub fn open_for(
    c: &Connection,
    assigned_to: &str,
    catalog: &str,
    record_id: i64,
) -> Result<Option<i64>, String> {
    c.query_row(
        "SELECT id FROM tasks WHERE assigned_to = ?1 AND catalog = ?2 AND record_id = ?3
         AND status IN ('pending', 'logged')",
        params![assigned_to, catalog, record_id],
        |r| r.get(0),
    )
    .optional()
    .map_err(err)
}

/// A stored task, as Walter reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// Its id.
    pub id: i64,
    /// The kind of work.
    pub kind: String,
    /// Who should do it.
    pub assigned_to: String,
    /// What to do, in words.
    pub action: String,
    /// The catalog it is about.
    pub catalog: Option<String>,
    /// The record it is about.
    pub record_id: Option<i64>,
    /// When true, the assignee should not write anything.
    pub dry_run: bool,
    /// A windup that must be installed before this task may run.
    pub needs_windup: Option<String>,
}

const TASK_COLS: &str = "id, kind, assigned_to, action, catalog, record_id, dry_run, needs_windup";

fn task_row(r: &rusqlite::Row) -> rusqlite::Result<Task> {
    Ok(Task {
        id: r.get(0)?,
        kind: r.get(1)?,
        assigned_to: r.get(2)?,
        action: r.get(3)?,
        catalog: r.get(4)?,
        record_id: r.get(5)?,
        dry_run: r.get::<_, i64>(6)? != 0,
        needs_windup: r.get(7)?,
    })
}

/// One task by id.
pub fn get(c: &Connection, id: i64) -> Result<Task, String> {
    c.query_row(
        &format!("SELECT {TASK_COLS} FROM tasks WHERE id = ?1"),
        [id],
        task_row,
    )
    .optional()
    .map_err(err)?
    .ok_or_else(|| format!("task_not_found: {id}"))
}

/// Up to `limit` pending tasks nobody has started whose blocker (if any) is settled or failed,
/// oldest first.
pub fn ready(c: &Connection, limit: usize) -> Result<Vec<Task>, String> {
    let mut st = c
        .prepare(&format!(
            "SELECT {TASK_COLS} FROM tasks t
             WHERE t.status = 'pending' AND t.claimed_at IS NULL
               AND (t.blocked_by IS NULL OR (SELECT b.status FROM tasks b WHERE b.id = t.blocked_by)
                    IN ('settled', 'failed'))
             ORDER BY t.id LIMIT ?1"
        ))
        .map_err(err)?;
    let rows = st.query_map([limit as i64], task_row).map_err(err)?;
    rows.collect::<Result<_, _>>().map_err(err)
}

/// Marks a ready task started; false when someone else already took it.
pub fn claim(c: &Connection, id: i64) -> Result<bool, String> {
    let n = c
        .execute(
            "UPDATE tasks SET claimed_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP
             WHERE id = ?1 AND status = 'pending' AND claimed_at IS NULL",
            [id],
        )
        .map_err(err)?;
    Ok(n == 1)
}

/// How many tasks the `caused_by` chain ending at `id` holds (`id` included).
pub fn depth(c: &Connection, id: i64) -> Result<usize, String> {
    c.query_row(
        "WITH RECURSIVE chain(id, cause, n) AS (
             SELECT id, caused_by, 1 FROM tasks WHERE id = ?1
             UNION ALL
             SELECT t.id, t.caused_by, chain.n + 1 FROM tasks t JOIN chain ON t.id = chain.cause
             WHERE chain.n < 1000)
         SELECT IFNULL(MAX(n), 0) FROM chain",
        [id],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n as usize)
    .map_err(err)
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
            blocked_by: None,
            caused_by: None,
            needs_windup: None,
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
                blocked_by: None,
                caused_by: None,
                needs_windup: None,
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
                blocked_by: None,
                caused_by: None,
                needs_windup: None,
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
            blocked_by: None,
            caused_by: None,
            needs_windup: None,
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
