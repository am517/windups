//! Telling a rebuilt catalog apart. Daniel's media.db gets a `catalog_id` when it is created
//! (schema v18). Larry remembers the id he last synced to; if Daniel's catalog was deleted and
//! made again, the id differs. Daniel also counts as "without Larry's hashes" when `larry_files`
//! is empty. Either way Larry needs `larry sync --all` once, because his own record of what he
//! sent still says everything was sent. Daniel only reports it; he never asks Larry himself.
//! The report is read-only, so `daniel status` keeps opening media.db read-only.
use rusqlite::{Connection, OptionalExtension};

/// The line shown when a resend is needed.
/// Shown when Daniel holds no Larry hashes. Daniel cannot tell a new catalog from a rebuilt
/// one (a rebuilt one is a new file), so he says this; Larry, who remembers earlier catalog
/// ids, says "catalog rebuilt" when he saw a different id before.
pub const NO_HASHES_LINE: &str = "no Larry hashes yet: run larry sync --all";

fn state(c: &Connection, key: &str) -> Option<String> {
    c.query_row(
        "SELECT value FROM windup_state WHERE windup = 'daniel' AND key = ?1",
        [key],
        |r| r.get(0),
    )
    .optional()
    .ok()
    .flatten()
}

fn table_exists(c: &Connection, name: &str) -> bool {
    c.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// This catalog's id, or None for a catalog from before schema v18 (or without the table).
pub fn catalog_id(c: &Connection) -> Option<String> {
    if !table_exists(c, "windup_state") {
        return None;
    }
    state(c, "catalog_id")
}

/// True when Daniel holds no Larry hashes (none received yet, or the catalog was rebuilt).
pub fn no_larry_hashes(c: &Connection) -> bool {
    if !table_exists(c, "larry_files") {
        return true;
    }
    c.query_row("SELECT count(*) FROM larry_files", [], |r| {
        r.get::<_, i64>(0)
    })
    .map(|n| n == 0)
    .unwrap_or(true)
}

/// `(catalog_id, holds no Larry hashes)` for the hello reply and for `daniel status`.
pub fn report(c: &Connection) -> (Option<String>, bool) {
    (catalog_id(c), no_larry_hashes(c))
}
