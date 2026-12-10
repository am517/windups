//! Suzan's side of Daniel's operational tasks: one open task per entry while a move is under
//! way (the tasks database enforces it). Daniel records it pending; Suzan logs and settles it,
//! or marks it failed.
use daniel::entries::Entry;
use daniel::tasks::{self, NewTask};
use rusqlite::Connection;

/// The task key for an entry: its media row, or the file itself when it has none.
pub fn key(e: &Entry) -> (&'static str, i64) {
    match e.media_id {
        Some(m) => ("media", m),
        None => ("files", e.file_id),
    }
}

/// Opens a pending Suzan task for `e`. `Err` when one is already open (`already_open: ...`).
pub fn begin(c: &Connection, e: &Entry, action: &str) -> Result<i64, String> {
    let (catalog, id) = key(e);
    tasks::queue(
        c,
        &NewTask {
            blocked_by: None,
            caused_by: None,
            kind: "suzan",
            assigned_to: "suzan",
            action,
            catalog: Some(catalog),
            record_id: Some(id),
            dry_run: false,
            source: "suzan",
        },
    )
}

/// Logs what was done and settles the task.
pub fn done(c: &Connection, id: i64, log: &str) -> Result<(), String> {
    tasks::log_action(c, id, log)?;
    tasks::settle(c, id)
}

/// Marks the task failed with the reason.
pub fn failed(c: &Connection, id: i64, why: &str) {
    let _ = tasks::fail(c, id, why);
}
