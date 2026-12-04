//! Embeddings for meaning search. The model is swappable (anything implementing `Embedder`);
//! vectors are stored as f32 BLOBs with their model id and version, and a search never mixes
//! models or versions. Search uses a packed, load-once matrix ([`packed`]) with a portable dot
//! product ([`dot`]). sqlite-vec can index the same blobs later without a schema change.
pub mod dot;
pub mod packed;

pub use packed::{Hit, IndexCache, PackedIndex, VectorKey, scan_cosine};

use rusqlite::{Connection, params};
use serde::Deserialize;
use std::sync::{Arc, Mutex, OnceLock};

/// How vectors are packed and searched. Tweakable; the catalog blobs are not changed.
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct SearchCfg {
    /// Hits to return when a caller does not pass `k`.
    pub top_k: usize,
    /// Unit-normalize each row when the index is built, so a search is a plain
    /// dot product.
    pub normalize: bool,
    /// Keep one packed matrix per model and version, and reuse it.
    pub cache: bool,
    /// Exact f32 scan when `"off"` (the default). `"binary"` and `"int8"` are
    /// reserved for a later prefilter plus f32 rescore; they are not built yet
    /// and a search will refuse them.
    pub prefilter: String,
}

impl Default for SearchCfg {
    fn default() -> Self {
        Self {
            top_k: 10,
            normalize: true,
            cache: true,
            prefilter: "off".into(),
        }
    }
}

impl SearchCfg {
    /// Refuse a reserved prefilter that is not implemented yet.
    pub fn check(&self) -> Result<(), String> {
        match self.prefilter.trim() {
            "off" | "" => Ok(()),
            other => Err(format!(
                "search.prefilter {other} is not implemented; use off (int8 and binary prefilters are a later step)"
            )),
        }
    }
}

/// A small local model (e.g. fastembed-rs, later). Not bundled: no heavy deps in the shared crate.
pub trait Embedder {
    fn model(&self) -> Model<'_>;
    fn embed(&self, text: &str) -> Result<Vec<f32>, String>;
}

/// Which model made a vector: its id and its version. Both are stored with every vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model<'a> {
    pub id: &'a str,
    pub version: &'a str,
}

pub fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

// chunks_exact, not as_chunks (Rust 1.88+), so older distro toolchains still build
#[allow(unknown_lints, clippy::chunks_exact_to_as_chunks)]
pub fn from_blob(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

pub fn store(
    c: &Connection,
    owner: &str,
    owner_id: &str,
    model: Model,
    v: &[f32],
    content_hash: Option<&str>,
) -> rusqlite::Result<()> {
    // one vector per owner and model id: a new version replaces the old one
    c.execute(
        "INSERT INTO embeddings(owner, owner_id, model, model_version, dim, vector, content_hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(owner, owner_id, model) DO UPDATE SET model_version = excluded.model_version, dim = excluded.dim, vector = excluded.vector, content_hash = excluded.content_hash, created_at = CURRENT_TIMESTAMP",
        params![owner, owner_id, model.id, model.version, v.len() as i64, to_blob(v), content_hash],
    )?;
    Ok(())
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let (mut d, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        d += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        d / (na.sqrt() * nb.sqrt())
    }
}

/// Top `k` (owner, owner_id, score) for `query`, among vectors of the same model, version and size.
///
/// The rows for that model, version and dimension are packed once and reused on
/// later searches until the database changes.
pub fn search(
    c: &Connection,
    model: Model,
    query: &[f32],
    k: usize,
) -> rusqlite::Result<Vec<(String, String, f32)>> {
    let hits = search_loaded(
        c,
        "embeddings",
        IdLayout::OwnerPair,
        model,
        query,
        k,
        &SearchCfg::default(),
    )
    .map_err(packed_err)?;
    Ok(hits
        .into_iter()
        .map(|h| (h.key.owner, h.key.owner_id, h.score))
        .collect())
}

/// Top `k` (chunk id, score) from a catalog text-layer vector table
/// (`media_vectors`, `records_vectors`, `photos_vectors`), one model and version.
pub fn search_chunk_vectors(
    c: &Connection,
    table: &str,
    model: Model,
    query: &[f32],
    k: usize,
) -> Result<Vec<(i64, f32)>, String> {
    if !safe_table(table) {
        return Err(format!("refusing vector table name {table}"));
    }
    let hits = search_loaded(
        c,
        table,
        IdLayout::ChunkId,
        model,
        query,
        k,
        &SearchCfg::default(),
    )?;
    hits.into_iter()
        .map(|h| {
            h.key
                .owner_id
                .parse::<i64>()
                .map(|id| (id, h.score))
                .map_err(|e| format!("chunk id {}: {e}", h.key.owner_id))
        })
        .collect()
}

fn packed_err(e: String) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(e)
}

fn safe_table(table: &str) -> bool {
    !table.is_empty()
        && table
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

#[derive(Clone, Copy)]
enum IdLayout {
    OwnerPair,
    ChunkId,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    path: String,
    table: String,
    model: String,
    version: String,
    dim: usize,
}

struct Cached {
    data_version: i64,
    changes: u64,
    index: Arc<PackedIndex>,
}

static DB_CACHE: OnceLock<Mutex<std::collections::HashMap<CacheKey, Cached>>> = OnceLock::new();

fn db_cache() -> &'static Mutex<std::collections::HashMap<CacheKey, Cached>> {
    DB_CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

fn stamp(c: &Connection) -> rusqlite::Result<(i64, u64)> {
    let data_version = c.query_row("PRAGMA data_version", [], |r| r.get(0))?;
    Ok((data_version, c.total_changes()))
}

fn load_rows(
    c: &Connection,
    table: &str,
    layout: IdLayout,
    model: Model,
    dim: usize,
) -> rusqlite::Result<Vec<(VectorKey, Vec<f32>)>> {
    let sql = match layout {
        IdLayout::OwnerPair => format!(
            "SELECT owner, owner_id, vector FROM {table} WHERE model = ?1 AND model_version = ?2 AND dim = ?3 ORDER BY id"
        ),
        IdLayout::ChunkId => format!(
            "SELECT chunk_id, vector FROM {table} WHERE model = ?1 AND model_version = ?2 AND dim = ?3 ORDER BY id"
        ),
    };
    let mut st = c.prepare(&sql)?;
    let rows = st.query_map(params![model.id, model.version, dim as i64], |r| {
        let key = match layout {
            IdLayout::OwnerPair => VectorKey::new(r.get::<_, String>(0)?, r.get::<_, String>(1)?),
            IdLayout::ChunkId => {
                let id: i64 = r.get(0)?;
                VectorKey::new("chunk", id.to_string())
            }
        };
        let blob: Vec<u8> = match layout {
            IdLayout::OwnerPair => r.get(2)?,
            IdLayout::ChunkId => r.get(1)?,
        };
        Ok((key, from_blob(&blob)))
    })?;
    rows.collect()
}

fn search_loaded(
    c: &Connection,
    table: &str,
    layout: IdLayout,
    model: Model,
    query: &[f32],
    k: usize,
    cfg: &SearchCfg,
) -> Result<Vec<Hit>, String> {
    cfg.check()?;
    let (data_version, changes) = stamp(c).map_err(|e| e.to_string())?;
    let key = CacheKey {
        path: c.path().unwrap_or("").to_string(),
        table: table.to_string(),
        model: model.id.to_string(),
        version: model.version.to_string(),
        dim: query.len(),
    };
    let index = if cfg.cache {
        let mut slots = db_cache()
            .lock()
            .map_err(|_| "search cache lock was poisoned".to_string())?;
        if let Some(hit) = slots.get(&key)
            && hit.data_version == data_version
            && hit.changes == changes
        {
            Arc::clone(&hit.index)
        } else {
            let rows =
                load_rows(c, table, layout, model, query.len()).map_err(|e| e.to_string())?;
            let built = Arc::new(PackedIndex::build(cfg, rows)?);
            slots.insert(
                key,
                Cached {
                    data_version,
                    changes,
                    index: Arc::clone(&built),
                },
            );
            built
        }
    } else {
        let rows = load_rows(c, table, layout, model, query.len()).map_err(|e| e.to_string())?;
        Arc::new(PackedIndex::build(cfg, rows)?)
    };
    if index.is_empty() || k == 0 {
        return Ok(Vec::new());
    }
    // A zero query scores 0 against every row. Keep load order, as a stable
    // sort of the older per-row cosine did.
    if dot::norm(query) == 0.0 {
        return Ok(index
            .keys()
            .iter()
            .take(k)
            .map(|key| Hit {
                key: key.clone(),
                score: 0.0,
            })
            .collect());
    }
    index.search(query, k)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn store_and_search_by_model() {
        let d = tempfile::tempdir().unwrap();
        let c = crate::db::open(&d.path().join("m.db")).unwrap();
        let m1 = Model {
            id: "m1",
            version: "1",
        };
        let m2 = Model {
            id: "m2",
            version: "1",
        };
        store(&c, "text", "1", m1, &[1.0, 0.0], None).unwrap();
        store(&c, "text", "2", m1, &[0.0, 1.0], None).unwrap();
        store(&c, "text", "2", m1, &[0.6, 0.8], Some("h")).unwrap();
        store(&c, "text", "3", m2, &[1.0, 0.0, 0.0], None).unwrap();
        let r = search(&c, m1, &[1.0, 0.1], 5).unwrap();
        assert_eq!(
            r.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(),
            ["1", "2"]
        );
        let stored: String = c
            .query_row(
                "SELECT model_version FROM embeddings WHERE owner_id = '1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, "1", "the version is stored with the vector");
        assert_eq!(from_blob(&to_blob(&[1.5, -2.0])), [1.5, -2.0]);
    }

    #[test]
    fn a_search_never_mixes_model_versions() {
        let d = tempfile::tempdir().unwrap();
        let c = crate::db::open(&d.path().join("m.db")).unwrap();
        let v1 = Model {
            id: "m",
            version: "1",
        };
        let v2 = Model {
            id: "m",
            version: "2",
        };
        store(&c, "text", "1", v1, &[1.0, 0.0], None).unwrap();
        assert_eq!(search(&c, v2, &[1.0, 0.0], 5).unwrap().len(), 0);
        store(&c, "text", "1", v2, &[1.0, 0.0], None).unwrap();
        assert_eq!(search(&c, v1, &[1.0, 0.0], 5).unwrap().len(), 0, "replaced");
        assert_eq!(search(&c, v2, &[1.0, 0.0], 5).unwrap().len(), 1);
    }

    #[test]
    fn a_later_store_is_visible_to_the_packed_cache() {
        let d = tempfile::tempdir().unwrap();
        let c = crate::db::open(&d.path().join("m.db")).unwrap();
        let m = Model {
            id: "m",
            version: "1",
        };
        store(&c, "text", "1", m, &[1.0, 0.0], None).unwrap();
        let first = search(&c, m, &[1.0, 0.0], 5).unwrap();
        assert_eq!(first.len(), 1);
        store(&c, "text", "2", m, &[0.0, 1.0], None).unwrap();
        let second = search(&c, m, &[0.0, 1.0], 5).unwrap();
        assert_eq!(
            second.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(),
            ["2", "1"]
        );
    }
}
