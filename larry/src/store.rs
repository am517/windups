//! Larry's own store, `larry.db`: every hash he computes, several per file.
//!
//! Larry writes here first and keeps his records after any sync (coding guidelines, "own records
//! first"). A file may carry several hashes for different purposes: an exact or partial BLAKE3
//! hash, perceptual hashes, audio and subtitle fingerprints, text-similarity sketches, and chunk
//! hashes. Each is one row in `hashes`, labelled by kind, algorithm and settings.
//!
//! A renamed or moved file is recognised when its content hash matches a stored one and the old
//! path is gone: the row keeps its id and the new path is recorded in `file_paths`.
use crate::kinds::HashKind;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

/// Ordered migrations; index + 1 is the schema version (`PRAGMA user_version`).
const MIGRATIONS: &[&str] = &[
    include_str!("../schema/001_hashes.sql"),
    include_str!("../schema/002_proposals.sql"),
    include_str!("../schema/003_hash_bands.sql"),
    include_str!("../schema/004_band_spaces.sql"),
    include_str!("../schema/005_sync_extras.sql"),
    include_str!("../schema/006_synced.sql"),
    include_str!("../schema/007_peer_catalog.sql"),
];

/// Settings for Larry's store (`[store]` in larry.toml).
#[derive(serde::Deserialize, Debug, Clone)]
#[serde(default)]
pub struct StoreCfg {
    /// Path of larry.db; empty = `larry.db` in Larry's folder (the standard windup layout).
    pub database: String,
    pub busy_timeout_secs: u64,
}

impl Default for StoreCfg {
    fn default() -> Self {
        Self {
            database: String::new(),
            busy_timeout_secs: 5,
        }
    }
}

impl StoreCfg {
    /// The configured database path, or Larry's standard `larry.db`.
    pub fn path(&self) -> std::path::PathBuf {
        if self.database.is_empty() {
            windups::base::layout::resolve(
                "larry",
                &windups::base::layout::Probe::real("larry", None),
            )
            .db
        } else {
            windups::paths::expand(&self.database)
        }
    }
}

/// One hash to record for a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashRecord {
    pub kind: HashKind,
    /// The kind's name as received from a peer when this build does not know it
    /// (`kind` is then [`HashKind::Unknown`]); stored as given, never refused.
    pub raw_kind: Option<String>,
    pub algo: String,
    /// Settings that produced the value (hash size, sample rate, ...); compared only when equal.
    pub params: String,
    pub value: String,
    /// Binary value, stored in the `value` column instead of `value` text when set (compact
    /// sketches such as minhash). `value` is then empty.
    pub blob: Option<Vec<u8>>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub start_byte: Option<i64>,
    pub end_byte: Option<i64>,
}

impl HashRecord {
    /// A whole-file hash (no position).
    pub fn whole(kind: HashKind, algo: &str, value: &str) -> Self {
        Self {
            kind,
            raw_kind: None,
            algo: algo.into(),
            params: String::new(),
            value: value.into(),
            blob: None,
            start_ms: None,
            end_ms: None,
            start_byte: None,
            end_byte: None,
        }
    }
}

/// A file's identity as stored in `files`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileInfo {
    pub path: String,
    pub size: Option<i64>,
    /// Seconds since the epoch.
    pub mtime: Option<i64>,
    /// image | video | audio | text | other
    pub kind: String,
}

/// What recording a file did, for the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub file_id: i64,
    /// Hashes newly stored (already-stored identical hashes are not counted).
    pub new_hashes: usize,
    /// The old path, when this file was recognised as moved or renamed.
    pub moved_from: Option<String>,
}

/// Larry's database.
pub struct Store {
    c: Connection,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl Store {
    /// Opens (or creates) larry.db and runs its forward migrations.
    pub fn open(path: &Path, busy_timeout_secs: u64) -> Result<Self, String> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let mut c = Connection::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        c.busy_timeout(std::time::Duration::from_secs(busy_timeout_secs))
            .map_err(|e| e.to_string())?;
        c.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")
            .map_err(|e| e.to_string())?;
        windups::base::schema::migrate(&mut c, "larry.db", MIGRATIONS)?;
        Ok(Self { c })
    }

    /// The schema version of this store.
    pub fn version(&self) -> Result<i64, String> {
        windups::base::schema::version(&self.c)
    }

    /// The connection, for Larry's own index and proposal modules.
    pub fn conn(&mut self) -> &mut Connection {
        &mut self.c
    }

    /// Records a file and its hashes in one transaction. `content_hash` is the file's exact or
    /// partial hash, used to recognise a moved file whose old path no longer exists.
    pub fn record_file(
        &mut self,
        path: &Path,
        kind: &str,
        content_hash: Option<&str>,
        hashes: &[HashRecord],
    ) -> Result<Recorded, String> {
        let meta = std::fs::metadata(path).ok();
        let size = meta.as_ref().map(|m| m.len() as i64);
        let mtime = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64);
        let info = FileInfo {
            path: path.to_string_lossy().into_owned(),
            size,
            mtime,
            kind: kind.into(),
        };
        self.record(&info, content_hash, hashes)
    }

    /// Records a file described by `info` (for example one received from a peer, whose path
    /// is not on this device) and its hashes in one transaction.
    pub fn record(
        &mut self,
        info: &FileInfo,
        content_hash: Option<&str>,
        hashes: &[HashRecord],
    ) -> Result<Recorded, String> {
        let p = info.path.clone();
        let (size, mtime, kind) = (info.size, info.mtime, info.kind.as_str());
        let t = now();
        let tx = self.c.transaction().map_err(|e| e.to_string())?;
        let mut moved_from = None;
        let existing: Option<i64> = tx
            .query_row("SELECT id FROM files WHERE path = ?1", [&p], |r| r.get(0))
            .optional()
            .map_err(|e| format!("files lookup: {e}"))?;
        let file_id = match existing {
            Some(id) => {
                tx.execute(
                    "UPDATE files SET size = ?2, mtime = ?3, kind = ?4, last_hashed = ?5 WHERE id = ?1",
                    params![id, size, mtime, kind, t],
                )
                .map_err(|e| format!("files update: {e}"))?;
                id
            }
            None => {
                let moved = match content_hash {
                    Some(h) => find_moved(&tx, h, &p)?,
                    None => None,
                };
                match moved {
                    Some((id, old)) => {
                        tx.execute(
                            "UPDATE files SET path = ?2, size = ?3, mtime = ?4, kind = ?5, last_hashed = ?6 WHERE id = ?1",
                            params![id, p, size, mtime, kind, t],
                        )
                        .map_err(|e| format!("files move: {e}"))?;
                        moved_from = Some(old);
                        id
                    }
                    None => {
                        tx.execute(
                            "INSERT INTO files(path, size, mtime, kind, first_seen, last_hashed) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
                            params![p, size, mtime, kind, t],
                        )
                        .map_err(|e| format!("files insert: {e}"))?;
                        tx.last_insert_rowid()
                    }
                }
            }
        };
        tx.execute(
            "INSERT OR IGNORE INTO file_paths(file_id, path, seen_at) VALUES (?1, ?2, ?3)",
            params![file_id, p, t],
        )
        .map_err(|e| format!("file_paths insert: {e}"))?;
        let mut new_hashes = 0;
        for h in hashes {
            let n = tx
                .execute(
                    "INSERT OR IGNORE INTO hashes(file_id, kind, algo, params, value, start_ms, end_ms, start_byte, end_byte, computed_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        file_id,
                        h.raw_kind.as_deref().unwrap_or(h.kind.as_str()),
                        h.algo,
                        h.params,
                        h.blob.as_ref().map_or_else(
                            || rusqlite::types::Value::Text(h.value.clone()),
                            |b| rusqlite::types::Value::Blob(b.clone())
                        ),
                        h.start_ms.unwrap_or(-1),
                        h.end_ms.unwrap_or(-1),
                        h.start_byte.unwrap_or(-1),
                        h.end_byte.unwrap_or(-1),
                        t
                    ],
                )
                .map_err(|e| format!("hashes insert: {e}"))?;
            new_hashes += n;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(Recorded {
            file_id,
            new_hashes,
            moved_from,
        })
    }

    /// A stored file's identity.
    pub fn file_info(&self, file_id: i64) -> Result<FileInfo, String> {
        self.c
            .query_row(
                "SELECT path, size, mtime, kind FROM files WHERE id = ?1",
                [file_id],
                |r| {
                    Ok(FileInfo {
                        path: r.get(0)?,
                        size: r.get(1)?,
                        mtime: r.get(2)?,
                        kind: r.get(3)?,
                    })
                },
            )
            .map_err(|e| format!("file {file_id}: {e}"))
    }

    /// Every hash stored for a file id.
    pub fn hashes_of(&self, file_id: i64) -> Result<Vec<HashRecord>, String> {
        let mut st = self
            .c
            .prepare(
                "SELECT kind, algo, params, value, start_ms, end_ms, start_byte, end_byte FROM hashes WHERE file_id = ?1 ORDER BY id",
            )
            .map_err(|e| e.to_string())?;
        let rows = st
            .query_map([file_id], |r| {
                let kind: String = r.get(0)?;
                let pos = |i: usize| -> rusqlite::Result<Option<i64>> {
                    let v: i64 = r.get(i)?;
                    Ok((v >= 0).then_some(v))
                };
                let (value, blob) = value_of(r, 3)?;
                Ok(HashRecord {
                    raw_kind: HashKind::parse(&kind).is_none().then(|| kind.clone()),
                    kind: HashKind::parse(&kind).unwrap_or(HashKind::Unknown),
                    algo: r.get(1)?,
                    params: r.get(2)?,
                    value,
                    blob,
                    start_ms: pos(4)?,
                    end_ms: pos(5)?,
                    start_byte: pos(6)?,
                    end_byte: pos(7)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }

    /// Counts for `larry status`-style reports: (files, hashes).
    pub fn counts(&self) -> Result<(i64, i64), String> {
        let f: i64 = self
            .c
            .query_row("SELECT count(*) FROM files", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let h: i64 = self
            .c
            .query_row("SELECT count(*) FROM hashes", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        Ok((f, h))
    }
}

/// A stored file with the same content hash whose path is gone: a moved or renamed file.
fn find_moved(
    tx: &rusqlite::Transaction,
    content_hash: &str,
    new_path: &str,
) -> Result<Option<(i64, String)>, String> {
    let mut st = tx
        .prepare(
            "SELECT f.id, f.path FROM files f JOIN hashes h ON h.file_id = f.id
             WHERE h.kind IN ('exact', 'exact_partial') AND h.value = ?1 AND f.path <> ?2 ORDER BY f.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map(params![content_hash, new_path], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let (id, old) = row.map_err(|e| e.to_string())?;
        if !Path::new(&old).exists() {
            return Ok(Some((id, old)));
        }
    }
    Ok(None)
}

/// Reads a `value` column that holds text or a blob: (text, blob).
pub fn value_of(r: &rusqlite::Row, i: usize) -> rusqlite::Result<(String, Option<Vec<u8>>)> {
    use rusqlite::types::ValueRef;
    Ok(match r.get_ref(i)? {
        ValueRef::Blob(b) => (String::new(), Some(b.to_vec())),
        ValueRef::Text(t) => (String::from_utf8_lossy(t).into_owned(), None),
        ValueRef::Integer(n) => (n.to_string(), None),
        ValueRef::Real(f) => (f.to_string(), None),
        ValueRef::Null => (String::new(), None),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(kind: HashKind, algo: &str, value: &str) -> HashRecord {
        HashRecord::whole(kind, algo, value)
    }

    #[test]
    fn one_file_holds_several_hash_kinds_without_duplicates() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a.bin");
        std::fs::write(&f, b"hello").unwrap();
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        assert_eq!(s.version().unwrap(), 7);
        let hs = [
            rec(HashKind::Exact, "blake3", "b3:aa"),
            rec(HashKind::Perceptual, "dhash", "00ff"),
            rec(HashKind::Perceptual, "phash", "0f0f"),
        ];
        let r = s.record_file(&f, "other", Some("b3:aa"), &hs).unwrap();
        assert_eq!(r.new_hashes, 3);
        let again = s.record_file(&f, "other", Some("b3:aa"), &hs).unwrap();
        assert_eq!(again.file_id, r.file_id);
        assert_eq!(again.new_hashes, 0, "identical hashes are not stored twice");
        assert_eq!(s.hashes_of(r.file_id).unwrap().len(), 3);
        assert_eq!(s.counts().unwrap(), (1, 3));
    }

    #[test]
    fn positioned_hashes_are_kept_apart_by_position() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("v.mkv");
        std::fs::write(&f, b"v").unwrap();
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        let mut a = rec(HashKind::Perceptual, "dhash", "1234");
        a.start_ms = Some(0);
        a.end_ms = Some(1000);
        let mut b = a.clone();
        b.start_ms = Some(1000);
        b.end_ms = Some(2000);
        let r = s
            .record_file(&f, "video", None, &[a.clone(), b, a])
            .unwrap();
        assert_eq!(r.new_hashes, 2);
        let got = s.hashes_of(r.file_id).unwrap();
        assert_eq!(got[0].start_ms, Some(0));
        assert_eq!(got[1].start_ms, Some(1000));
    }

    #[test]
    fn a_moved_file_keeps_its_row_but_a_copy_gets_its_own() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a.bin");
        std::fs::write(&a, b"same bytes").unwrap();
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        let h = [rec(HashKind::Exact, "blake3", "b3:cc")];
        let first = s.record_file(&a, "other", Some("b3:cc"), &h).unwrap();
        // a copy: the original is still there
        let b = d.path().join("copy.bin");
        std::fs::write(&b, b"same bytes").unwrap();
        let copy = s.record_file(&b, "other", Some("b3:cc"), &h).unwrap();
        assert_ne!(copy.file_id, first.file_id);
        assert!(copy.moved_from.is_none());
        // a move: the original path is gone
        let c = d.path().join("moved.bin");
        std::fs::rename(&a, &c).unwrap();
        let moved = s.record_file(&c, "other", Some("b3:cc"), &h).unwrap();
        assert_eq!(moved.file_id, first.file_id);
        assert_eq!(
            moved.moved_from.as_deref(),
            Some(a.to_string_lossy().as_ref())
        );
        assert_eq!(s.counts().unwrap().0, 2);
    }
}
