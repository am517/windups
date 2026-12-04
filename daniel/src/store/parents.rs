//! Parent rows for a show, season or series, written before the child media row.
use super::*;
use rusqlite::{Transaction, params};

/// The show as its own media row, found again by any of its ids; the ids point at it.
pub(super) fn show_row(tx: &Transaction, meta: &Meta, show: &str) -> rusqlite::Result<i64> {
    let ids: Vec<_> = IDS
        .iter()
        .filter(|(k, _, _)| SHOW_IDS.contains(k))
        .filter_map(|(k, src, scope)| meta.get(*k).map(|v| (*src, *scope, v)))
        .collect();
    let mut found = None;
    for (src, scope, v) in &ids {
        found = tx.query_row("SELECT media_id FROM external_ids WHERE source = ?1 AND scope = ?2 AND value = ?3 AND media_id IS NOT NULL", params![src, scope, v], |r| r.get::<_, i64>(0)).optional()?;
        if found.is_some() {
            break;
        }
    }
    let sid = match found {
        Some(s) => s,
        None => {
            tx.execute("INSERT INTO media(kind, title, status, source, fetched_at) VALUES ('show', ?1, 'chosen', 'crossover', CURRENT_TIMESTAMP)", [show])?;
            tx.last_insert_rowid()
        }
    };
    for (src, scope, v) in ids {
        tx.execute("INSERT INTO external_ids(media_id, source, scope, value) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(source, scope, value) DO UPDATE SET media_id = excluded.media_id", params![sid, src, scope, v])?;
    }
    Ok(sid)
}

/// The parent title this entry belongs under (a show, or a season of a show), created if it
/// is not in the catalog yet. Movies have none. Must run before the child row is inserted so
/// `media.parent_id` does not fail the foreign key.
pub(super) fn parent_title(tx: &Transaction, meta: &Meta) -> rusqlite::Result<Option<i64>> {
    let kind = meta.get("kind").map(String::as_str).unwrap_or("");
    if !matches!(kind, "episode" | "season" | "online_video") {
        return Ok(None);
    }
    let Some(show) = meta.get("show") else {
        return Ok(None);
    };
    let sid = at("media (show)", show_row(tx, meta, show))?;
    if kind == "episode"
        && let Some(season) = meta.get("season").and_then(|s| s.parse::<i64>().ok())
    {
        return Ok(Some(at(
            "media (season)",
            season_row(tx, sid, season, show),
        )?));
    }
    Ok(Some(sid))
}

/// The season as its own media row under the show, found again by show + season number.
pub(super) fn season_row(
    tx: &Transaction,
    show_id: i64,
    season: i64,
    show: &str,
) -> rusqlite::Result<i64> {
    let found: Option<i64> = tx
        .query_row(
            "SELECT id FROM media WHERE parent_id = ?1 AND kind = 'season' AND season = ?2 AND status = 'chosen'",
            params![show_id, season],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = found {
        return Ok(id);
    }
    let title = format!("{show} season {season}");
    tx.execute(
        "INSERT INTO media(kind, title, status, source, parent_id, season, fetched_at) VALUES ('season', ?1, 'chosen', 'crossover', ?2, ?3, CURRENT_TIMESTAMP)",
        params![title, show_id, season],
    )?;
    Ok(tx.last_insert_rowid())
}
