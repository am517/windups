//! Saving what Jack fetched: into media.db, or (no database) a JSON file beside the media.
mod parents;
use parents::{parent_title, show_row};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use windups::handoff::Fields as Meta;

/// When Jack writes a versioned handoff JSON beside the media (`<file><fallback_suffix>`).
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum HandoffJson {
    /// Write a JSON sidecar when the database is disabled or cannot be opened.
    #[default]
    Auto,
    /// Always write a JSON sidecar as well as storing in the database.
    Always,
    /// Never write a JSON sidecar.
    Off,
}

/// Where media records are stored, and how a failed open is handled.
#[derive(Deserialize, Debug, Default, Clone)]
#[serde(default)]
pub struct StoreCfg {
    /// When false, records are not written to a database.
    pub enabled: bool,
    /// Path of media.db; empty = the shared default.
    pub database: String,
    /// Suffix of the fallback handoff JSON (`<file><suffix>`).
    pub fallback_suffix: String,
    /// Seconds to wait when the database is busy.
    pub busy_timeout_secs: u64,
    /// Jack only: `auto` writes `<file>.jack.json` when the DB is disabled or unavailable;
    /// `always` also writes it when handing over in-process; `off` never writes it.
    pub handoff_json: HandoffJson,
}

/// rating_<source> meta keys stored in ratings.
const RATINGS: [&str; 5] = ["imdb", "rotten_tomatoes", "metacritic", "tmdb", "tvmaze"];

/// "6.3/10" -> (6.3, 10), "36%" -> (36, 100), "8.4" -> (8.4, 10).
fn rating(v: &str) -> Option<(f64, f64)> {
    let v = v.trim();
    let (val, scale) = match (v.strip_suffix('%'), v.split_once('/')) {
        (Some(p), _) => (p, "100"),
        (_, Some((a, b))) => (a, b),
        _ => (v, "10"),
    };
    Some((val.trim().parse().ok()?, scale.trim().parse().ok()?))
}

/// Meta key -> groups.kind.
const GROUPS: [(&str, &str); 2] = [("franchise", "franchise"), ("series_group", "collection")];
/// Meta key -> art kind.
const ART: [(&str, &str); 4] = [
    ("poster_url", "poster"),
    ("backdrop_url", "backdrop"),
    ("still_url", "still"),
    ("season_poster_url", "season"),
];
/// Meta key -> (source, scope) in external_ids.
const IDS: [(&str, &str, &str); 14] = [
    ("youtube_video_id", "youtube", "video"),
    ("x_video_id", "x", "post"),
    ("wikidata_id", "wikidata", ""),
    ("tvmaze_id", "tvmaze", "show"),
    ("tvmaze_episode_id", "tvmaze", "episode"),
    ("itunes_id", "itunes", ""),
    ("youtube_trailer_id", "youtube", "trailer"),
    ("imdb_id", "imdb", ""),
    ("tmdb_id", "tmdb", ""),
    ("tmdb_series_id", "tmdb", "tv"),
    ("tmdb_episode_id", "tmdb", "episode"),
    ("thetvdb_id", "thetvdb", ""),
    ("thetvdb_series_id", "thetvdb", "series"),
    ("thetvdb_episode_id", "thetvdb", "episode"),
];

const SHOW_IDS: [&str; 4] = ["imdb_id", "tmdb_series_id", "thetvdb_series_id", "tmdb_id"];

/// Series-level ids that belong on a show, not on an episode or season.
const SERIES_IDS: [&str; 3] = ["tmdb_series_id", "thetvdb_series_id", "tvmaze_id"];

/// SQLite's "FOREIGN KEY constraint failed" does not name the table or constraint.
/// The report is prefixed with the insert/update step that failed.
struct StepError(String);

impl std::fmt::Display for StepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::fmt::Debug for StepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StepError {}

fn named(step: &str, e: rusqlite::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(StepError(format!("{step}: {e}"))))
}

fn at<T>(step: &'static str, r: rusqlite::Result<T>) -> rusqlite::Result<T> {
    r.map_err(|e| named(step, e))
}

/// Channel as an entity (its name kept as a source name), matched show as its own parent media row.
fn online_extras(tx: &Transaction, id: i64, meta: &Meta) -> rusqlite::Result<()> {
    if let Some(name) = meta.get("channel") {
        let site = meta.get("site").map_or("youtube", |s| s.as_str());
        let by_id = |cid: &String| {
            tx.query_row("SELECT entity_id FROM external_ids WHERE source = ?1 AND scope = 'channel' AND value = ?2 AND entity_id IS NOT NULL", params![site, cid], |r| r.get::<_, i64>(0)).optional()
        };
        let found = match meta.get("channel_id") {
            Some(c) => by_id(c)?,
            None => tx.query_row("SELECT id FROM entities WHERE kind = 'organization' AND name = ?1 AND source = ?2", params![name, site], |r| r.get(0)).optional()?,
        };
        let eid = match found {
            Some(e) => e,
            None => {
                tx.execute("INSERT INTO entities(kind, name, source, fetched_at) VALUES ('organization', ?1, ?2, CURRENT_TIMESTAMP)", params![name, site])?;
                let e = tx.last_insert_rowid();
                if let Some(c) = meta.get("channel_id") {
                    tx.execute("INSERT OR IGNORE INTO external_ids(entity_id, source, scope, value) VALUES (?1, ?2, 'channel', ?3)", params![e, site, c])?;
                }
                e
            }
        };
        tx.execute("INSERT OR IGNORE INTO media_entities(media_id, entity_id, role, source) VALUES (?1, ?2, 'channel', ?3)", params![id, eid, site])?;
        windups::names::add_source_name(tx, "entities", eid, site, name)?;
    }
    if let Some(show) = meta.get("show") {
        let sid = show_row(tx, meta, show)?;
        tx.execute(
            "UPDATE media SET parent_id = ?2 WHERE id = ?1",
            params![id, sid],
        )?;
        let src = meta.get("show_source").map_or("crossover", |s| s.as_str());
        windups::names::add_source_name(tx, "media", sid, src, show)?;
        if let Some(ch) = meta.get("channel") {
            // the channel's name for this show, untouched (display name stays the user's choice)
            windups::names::add_source_name(
                tx,
                "media",
                sid,
                meta.get("site").map_or("youtube", |s| s.as_str()),
                ch,
            )?;
        }
    }
    Ok(())
}

/// Path of media.db: `cfg.database`, or the shared default when that is empty.
pub fn db_path(cfg: &StoreCfg) -> Result<PathBuf, String> {
    if cfg.database.is_empty() {
        Ok(windups::Settings::load()?.database_path())
    } else {
        Ok(PathBuf::from(&cfg.database))
    }
}

/// Writes the entry into media.db. If the database cannot be opened, returns an error;
/// Jack then writes the versioned handoff JSON beside the media when configured to.
pub fn save(
    path: &Path,
    meta: &Meta,
    found: &[(String, Meta)],
    conflicts: &[windups::handoff::Conflict],
    cfg: &StoreCfg,
    fper: &dyn larry::fingerprint::Fingerprinter,
    fcfg: &larry::fingerprint::FingerprintCfg,
) -> Result<String, String> {
    let db = db_path(cfg).and_then(|p| windups::db::open(&p).map(|c| (p, c)));
    match db {
        Ok((p, mut c)) => {
            c.busy_timeout(std::time::Duration::from_secs(cfg.busy_timeout_secs))
                .map_err(|e| e.to_string())?;
            let id = record_in(&mut c, path, meta, found, conflicts, Some((fper, fcfg)))
                .map_err(|e| e.to_string())?;
            Ok(format!("database: media #{id} in {}", p.display()))
        }
        Err(e) => Err(format!("no database ({e})")),
    }
}

/// Writes the chosen (merged) row plus every provider answer as a candidate row. Returns the chosen id.
pub fn record(
    c: &mut Connection,
    path: &Path,
    meta: &Meta,
    found: &[(String, Meta)],
) -> rusqlite::Result<i64> {
    record_with(c, path, meta, found, &[])
}

/// `record`, plus the disagreements the handing windup found between sources about this work.
pub fn record_with(
    c: &mut Connection,
    path: &Path,
    meta: &Meta,
    found: &[(String, Meta)],
    conflicts: &[windups::handoff::Conflict],
) -> rusqlite::Result<i64> {
    record_in(c, path, meta, found, conflicts, None)
}

/// One transaction: parent title rows first, then the child, then details, files and the work.
/// Fingerprint proposals (when a fingerprinter is given) stay in the same transaction.
/// Any failure rolls the transaction back.
fn record_in(
    c: &mut Connection,
    path: &Path,
    meta: &Meta,
    found: &[(String, Meta)],
    conflicts: &[windups::handoff::Conflict],
    fingerprint: Option<(
        &dyn larry::fingerprint::Fingerprinter,
        &larry::fingerprint::FingerprintCfg,
    )>,
) -> rusqlite::Result<i64> {
    let tx = c.transaction()?;
    let online = meta.get("kind").is_some_and(|k| k == "online_video");
    let parent = parent_title(&tx, meta)?;
    let existing = match at("external_ids", find_existing(&tx, meta, online))? {
        Some(i) => Some(i),
        // the same file again: its entry (even an undetermined one) is identified in place, same id
        None => at(
            "files",
            tx.query_row(
                "SELECT media_id FROM files WHERE path = ?1 AND media_id IS NOT NULL",
                [path.to_string_lossy()],
                |r| r.get(0),
            )
            .optional(),
        )?
        .or(at("files", moved(&tx, path, meta))?),
    };
    // a merged entry points at the one that stands now
    let existing = existing
        .map(|i| windups::lifecycle::resolve_id(&tx, i))
        .transpose()
        .map_err(|e| named("media", e))?;
    let id = at(
        "media",
        upsert_media(&tx, existing, meta, "merged", "chosen", None, parent),
    )?;
    at("texts", add_details(&tx, id, meta, "merged", true))?;
    at("dates", crate::dates::store(&tx, id, meta, "merged"))?;
    for g in meta
        .get("genre")
        .into_iter()
        .flat_map(|g| g.split(','))
        .map(str::trim)
        .filter(|g| !g.is_empty())
    {
        at(
            "genres",
            tx.execute("INSERT OR IGNORE INTO genres(name) VALUES (?1)", [g]),
        )?;
        at(
            "media_genres",
            tx.execute("INSERT OR IGNORE INTO media_genres(media_id, genre_id, source) SELECT ?1, id, 'merged' FROM genres WHERE name = ?2", params![id, g]),
        )?;
    }
    for src in RATINGS {
        if let Some((value, scale)) = meta.get(&format!("rating_{src}")).and_then(|v| rating(v)) {
            let votes = meta
                .get(&format!("rating_{src}_votes"))
                .and_then(|v| v.parse::<i64>().ok());
            at(
                "ratings",
                tx.execute(
                    "INSERT OR REPLACE INTO ratings(media_id, source, value, scale, votes, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, datetime('now'))",
                    params![id, src, value, scale, votes],
                ),
            )?;
        }
    }
    for (k, kind) in GROUPS {
        if let Some(n) = meta.get(k) {
            at(
                "groups",
                tx.execute(
                    "INSERT OR IGNORE INTO groups(name, kind, source) VALUES (?1, ?2, 'wikidata')",
                    params![n, kind],
                ),
            )?;
            at(
                "media_groups",
                tx.execute("INSERT OR IGNORE INTO media_groups(media_id, group_id, source) SELECT ?1, id, 'wikidata' FROM groups WHERE name = ?2 AND kind = ?3", params![id, n, kind]),
            )?;
        }
    }
    if online {
        at("media_entities", online_extras(&tx, id, meta))?;
    }
    // unresolved: kept with all candidates and a reason, so a later run (or Sammy) can decide
    let unresolved = meta.get("resolution").is_some_and(|r| r == "unresolved");
    if unresolved {
        let reason = meta
            .get("unresolved_reason")
            .map_or("needs_llm_windup", |s| s.as_str());
        at(
            "unresolved",
            windups::unresolved::mark(
                &tx,
                id,
                "jack",
                reason,
                meta.get("unresolved_detail").map_or("", |s| s.as_str()),
            ),
        )?;
    } else {
        at("unresolved", windups::unresolved::resolve(&tx, id, "jack"))?;
        // tagged, but something is left to look into (e.g. the file and a source disagree)
        if let Some(r) = meta.get("research_reason") {
            at(
                "unresolved",
                windups::unresolved::mark(
                    &tx,
                    id,
                    "jack",
                    r,
                    meta.get("research_detail").map_or("", |s| s.as_str()),
                ),
            )?;
        }
        // disagreements between sources about this same work: recorded, not settled
        for (field, vals) in conflicts {
            at(
                "conflicts",
                windups::conflicts::record(&tx, id, field, vals),
            )?;
        }
    }
    let child = online
        || meta
            .get("kind")
            .is_some_and(|k| k == "episode" || k == "season");
    for (k, src, scope) in IDS {
        // a child's show/series ids belong to the parent title, not to the episode or video
        if (online && SHOW_IDS.contains(&k)) || (child && SERIES_IDS.contains(&k)) {
            continue;
        }
        if let Some(v) = meta.get(k) {
            at(
                "external_ids",
                tx.execute("INSERT INTO external_ids(media_id, source, scope, value) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(source, scope, value) DO UPDATE SET media_id = excluded.media_id", params![id, src, scope, v]),
            )?;
        }
    }
    for (src, m) in found {
        let cid = at(
            "media (candidate)",
            upsert_media(&tx, None, m, src, "candidate", Some(id), None),
        )?;
        at("texts", add_details(&tx, cid, m, src, false))?;
    }
    // where the entry stands now; every move is kept in status_history
    if let Some(stage) = meta.get("lifecycle") {
        let why = meta
            .get("unresolved_reason")
            .or(meta.get("research_reason"))
            .or(meta.get("evidence"))
            .map_or("", |s| s.as_str());
        let known: bool = tx
            .query_row(
                "SELECT count(*) > 0 FROM lifecycle_states WHERE state = ?1",
                [stage],
                |r| r.get(0),
            )
            .map_err(|e| named("lifecycle_states", e))?;
        // An unknown stage is not a reason to refuse the record; the raw value stays in raw_json.
        if known {
            windups::lifecycle::set(&tx, id, stage, "jack", why).map_err(|e| {
                rusqlite::Error::ToSqlConversionFailure(Box::new(StepError(format!(
                    "lifecycle: {e}"
                ))))
            })?;
        }
        // when Jack last looked; Walter decides from this, the stage and the reason when to call again
        at(
            "media",
            tx.execute(
                "UPDATE media SET last_checked = strftime('%Y-%m-%d %H:%M:%f', 'now') WHERE id = ?1",
                [id],
            ),
        )?;
    }
    // escalation decisions, with provenance (who, which step, when)
    if let Some(list) = meta
        .get("decisions")
        .and_then(|d| serde_json::from_str::<Vec<serde_json::Value>>(d).ok())
    {
        for d in list {
            let g = |k: &str| d[k].as_str().unwrap_or("").to_string();
            at(
                "decisions",
                windups::decisions::record(
                    &tx,
                    id,
                    "jack",
                    &g("step"),
                    &g("source"),
                    &d["decision"].to_string(),
                    &g("note"),
                ),
            )?;
        }
    }
    let size = std::fs::metadata(path).ok().map(|m| m.len() as i64);
    at(
        "files",
        tx.execute("INSERT INTO files(path, media_id, hash, size, fingerprint) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(path) DO UPDATE SET media_id = excluded.media_id, hash = coalesce(excluded.hash, hash), size = coalesce(excluded.size, size), fingerprint = coalesce(excluded.fingerprint, fingerprint)", params![path.to_string_lossy(), id, meta.get("file_hash"), size, meta.get("file_fingerprint")]),
    )?;
    // the work this is a version of (identified entries only)
    if !matches!(
        meta.get("lifecycle").map(String::as_str),
        Some("undetermined") | Some("not_identified")
    ) && let Some(r) = ruth::reference(meta)
    {
        let ids = ruth::ids(meta);
        at(
            "works",
            windups::works::link(
                &tx,
                id,
                &windups::works::Work {
                    key: &ruth::key(&r.text),
                    reference: &r.text,
                    provisional: r.provisional,
                    ids: &ids,
                },
            ),
        )?;
    }
    if let (Some((fper, fcfg)), Some(fp)) = (fingerprint, meta.get("file_fingerprint")) {
        // hints only: open proposals, never merge; same transaction as the rest
        at(
            "proposals",
            larry::fingerprint::propose_similar(&tx, id, fp, fper, fcfg),
        )?;
    }
    at("commit", tx.commit())?;
    Ok(id)
}

/// A re-run updates the same entry (found by any known id) instead of adding a duplicate.
/// The same content whose old path is gone (renamed or moved): its entry; the old file row is
/// dropped so the new path takes over. A copy whose original is still there is a separate file.
fn moved(tx: &Transaction, path: &Path, meta: &Meta) -> rusqlite::Result<Option<i64>> {
    let Some(h) = meta.get("file_hash") else {
        return Ok(None);
    };
    let olds: Vec<(String, i64)> = tx
        .prepare("SELECT path, media_id FROM files WHERE hash = ?1 AND media_id IS NOT NULL AND path <> ?2 ORDER BY id")?
        .query_map(params![h, path.to_string_lossy()], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (p, id) in olds {
        if !Path::new(&p).exists() {
            tx.execute("DELETE FROM files WHERE path = ?1", [&p])?;
            return Ok(Some(id));
        }
    }
    Ok(None)
}

fn find_existing(tx: &Transaction, meta: &Meta, online: bool) -> rusqlite::Result<Option<i64>> {
    // a child's show/series ids find its parent title, not the episode or video
    let child = online
        || meta
            .get("kind")
            .is_some_and(|k| k == "episode" || k == "season");
    for (k, src, scope) in IDS
        .iter()
        .filter(|(k, _, _)| !(online && SHOW_IDS.contains(k)) && !(child && SERIES_IDS.contains(k)))
    {
        if let Some(v) = meta.get(*k) {
            let r = tx.query_row("SELECT media_id FROM external_ids WHERE source = ?1 AND scope = ?2 AND value = ?3 AND media_id IS NOT NULL", params![src, scope, v], |r| r.get(0)).optional()?;
            if r.is_some() {
                return Ok(r);
            }
        }
    }
    Ok(None)
}

fn upsert_media(
    tx: &Transaction,
    existing: Option<i64>,
    m: &Meta,
    source: &str,
    status: &str,
    canonical: Option<i64>,
    parent: Option<i64>,
) -> rusqlite::Result<i64> {
    let g = |k: &str| m.get(k).cloned();
    let n = |k: &str| {
        m.get(k)
            .and_then(|v| v.get(..4.min(v.len()))?.parse::<i64>().ok())
    };
    let title = g("episode_title").or(g("title")).or(g("show"));
    let raw = serde_json::to_string(m).unwrap_or_default();
    let vals = params![
        g("kind").unwrap_or_else(|| "movie".into()),
        title,
        g("original_title"),
        n("year"),
        m.get("season").and_then(|v| v.parse::<i64>().ok()),
        m.get("episode").and_then(|v| v.parse::<i64>().ok()),
        g("rated"),
        status,
        canonical,
        source,
        raw,
        parent
    ];
    if let Some(id) = existing {
        at(
            "media",
            tx.execute("DELETE FROM media WHERE canonical_id = ?1", [id]),
        )?;
        for t in [
            "texts",
            "art",
            "media_genres",
            "media_groups",
            "ratings",
            "media_entities",
        ] {
            at(
                t,
                tx.execute(&format!("DELETE FROM {t} WHERE media_id = ?1"), [id]),
            )?;
        }
        at(
            "media",
            tx.execute("UPDATE media SET kind=?1, title=?2, original_title=?3, year=?4, season=?5, episode=?6, rated=?7, status=?8, canonical_id=?9, source=?10, raw_json=?11, parent_id=?12, fetched_at=CURRENT_TIMESTAMP, updated_at=CURRENT_TIMESTAMP WHERE id = ?13", rusqlite::params_from_iter(vals.iter().copied().chain([&id as &dyn rusqlite::ToSql]))),
        )?;
        return Ok(id);
    }
    at(
        "media",
        tx.execute("INSERT INTO media(kind, title, original_title, year, season, episode, rated, status, canonical_id, source, raw_json, parent_id, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, CURRENT_TIMESTAMP)", vals),
    )?;
    Ok(tx.last_insert_rowid())
}

/// Texts and art for one row; on the chosen row they're marked chosen.
fn add_details(
    tx: &Transaction,
    id: i64,
    m: &Meta,
    source: &str,
    chosen: bool,
) -> rusqlite::Result<()> {
    for (field, key) in [
        ("title", "title"),
        ("title", "episode_title"),
        ("description", "description"),
        ("tagline", "tagline"),
    ] {
        if let Some(t) = m.get(key) {
            at("texts", tx.execute("INSERT INTO texts(media_id, field, source, text, chosen, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, CURRENT_TIMESTAMP)", params![id, field, source, t, chosen]))?;
        }
    }
    for (key, kind) in ART {
        if let Some(u) = m.get(key) {
            at("art", tx.execute("INSERT INTO art(media_id, kind, source, url, chosen, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5, CURRENT_TIMESTAMP)", params![id, kind, source, u, chosen]))?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[cfg(test)]
mod tests;
