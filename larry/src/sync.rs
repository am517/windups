//! Hash sync between Larry peers, with the loose-coupling handshake of docs/sync_handshake.md.
//!
//! - **Hello:** the receiver lists the hash kinds it takes as fields `hash.<kind>` (or `hash.*`)
//!   in the shared [`Capabilities`]. No peer list is configured: every peer is asked.
//! - **Core, always sent:** the file identity (`file.path`, `size`, `mtime`, `kind`) and its
//!   exact hashes (`exact`, `exact_partial`).
//! - **Optional:** every other hash kind, sent only when the peer lists it; the rest are dropped
//!   and named in the report. An older peer that does not know hello gets the core only.
//! - **Receiving:** received look-alike hashes get index keys at once, so they are found by the
//!   look-alike passes like local ones. A record is refused only when it is not JSON or has no `file.path`. A hash
//!   kind this build does not know is stored with its raw name; unknown fields are kept as JSON
//!   in `sync_extras`. Sending the same record twice stores nothing new.
//!
//! One record is one file: `{"v":1,"file":{...},"hashes":[{...}]}`. Binary values (text
//! sketches) travel as `blob_hex`.
use crate::kinds::HashKind;
use crate::store::{FileInfo, HashRecord, Store};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use windups::base::handshake::{Capabilities, PROTOCOL};
use windups::base::sync::{SendError, SyncTarget};

/// Hash kinds every peer gets.
pub const CORE_KINDS: &[HashKind] = &[HashKind::Exact, HashKind::ExactPartial];

const FILE_KEYS: &[&str] = &["path", "size", "mtime", "kind"];
const HASH_KEYS: &[&str] = &[
    "kind",
    "algo",
    "params",
    "value",
    "blob_hex",
    "start_ms",
    "end_ms",
    "start_byte",
    "end_byte",
];

/// What this build of Larry takes: its file fields, every hash kind it knows, and `hash.*`
/// (unknown kinds are stored too).
pub fn local_capabilities(schema: i64) -> Capabilities {
    let mut fields: Vec<String> = FILE_KEYS.iter().map(|k| format!("file.{k}")).collect();
    fields.extend(HashKind::ALL.iter().map(|k| format!("hash.{}", k.as_str())));
    fields.push("hash.*".into());
    Capabilities {
        protocol: PROTOCOL,
        schema,
        fields,
        reasons: Vec::new(),
        ..Default::default()
    }
}

/// A capabilities list that names only some kinds (for tests and for peers that want less).
pub fn capabilities_for(schema: i64, kinds: &[&str]) -> Capabilities {
    let mut fields: Vec<String> = FILE_KEYS.iter().map(|k| format!("file.{k}")).collect();
    fields.extend(kinds.iter().map(|k| format!("hash.{k}")));
    Capabilities {
        protocol: PROTOCOL,
        schema,
        fields,
        reasons: Vec::new(),
        ..Default::default()
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok())
        .collect()
}

/// One stored file as a sync record (all its hashes; [`trim`] fits it to a peer).
pub fn record_json(store: &Store, file_id: i64) -> Result<String, String> {
    let f = store.file_info(file_id)?;
    let hashes: Vec<Value> = store
        .hashes_of(file_id)?
        .iter()
        .map(|h| {
            let mut m = Map::new();
            let kind = h.raw_kind.clone().unwrap_or_else(|| h.kind.as_str().into());
            m.insert("kind".into(), kind.into());
            m.insert("algo".into(), h.algo.clone().into());
            if !h.params.is_empty() {
                m.insert("params".into(), h.params.clone().into());
            }
            match &h.blob {
                Some(b) => m.insert("blob_hex".into(), hex(b).into()),
                None => m.insert("value".into(), h.value.clone().into()),
            };
            for (k, v) in [
                ("start_ms", h.start_ms),
                ("end_ms", h.end_ms),
                ("start_byte", h.start_byte),
                ("end_byte", h.end_byte),
            ] {
                if let Some(v) = v {
                    m.insert(k.into(), v.into());
                }
            }
            Value::Object(m)
        })
        .collect();
    Ok(json!({
        "v": PROTOCOL,
        "type": RECORD_TYPE,
        "file": {"path": f.path, "size": f.size, "mtime": f.mtime, "kind": f.kind},
        "hashes": hashes,
    })
    .to_string())
}

fn peer_takes(peer: Option<&Capabilities>, kind: &str) -> bool {
    if CORE_KINDS.iter().any(|k| k.as_str() == kind) {
        return true;
    }
    peer.is_some_and(|p| {
        p.fields
            .iter()
            .any(|f| f == "hash.*" || f.strip_prefix("hash.") == Some(kind))
    })
}

/// Keeps the hash kinds the peer takes (`None` = older peer: core only). Returns the trimmed
/// record and the kinds dropped.
pub fn trim(
    record: &str,
    peer: Option<&Capabilities>,
) -> Result<(String, BTreeSet<String>), String> {
    let mut v: Value = serde_json::from_str(record).map_err(|e| e.to_string())?;
    let mut dropped = BTreeSet::new();
    if let Some(hs) = v.get_mut("hashes").and_then(Value::as_array_mut) {
        hs.retain(|h| {
            let kind = h.get("kind").and_then(Value::as_str).unwrap_or("");
            let keep = peer_takes(peer, kind);
            if !keep {
                dropped.insert(kind.to_string());
            }
            keep
        });
    }
    Ok((v.to_string(), dropped))
}

/// The record `type` that marks a Larry hash record (a receiver such as Daniel that takes other
/// record kinds on the same wire tells them apart by it).
pub const RECORD_TYPE: &str = "larry.hashes";

/// A parsed hash record.
#[derive(Debug, Clone, PartialEq)]
pub struct Received {
    pub info: FileInfo,
    pub hashes: Vec<HashRecord>,
    /// Fields this build does not know, as received (`file.<key>`, `hashes.<n>` and top-level
    /// keys), to be kept as given.
    pub extras: Map<String, Value>,
    /// The first exact hash, used to recognise a moved file.
    pub content: Option<String>,
}

/// Reads a hash record. Refused (Err) only when it is not JSON or has no `file.path`; unknown
/// kinds and fields are kept.
pub fn parse(record: &str) -> Result<Received, String> {
    let v: Value = serde_json::from_str(record).map_err(|e| format!("not JSON: {e}"))?;
    let file = v.get("file").and_then(Value::as_object);
    let path = file
        .and_then(|f| f.get("path"))
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
        .ok_or("no file.path")?;
    let get_i = |k: &str| file.and_then(|f| f.get(k)).and_then(Value::as_i64);
    let info = FileInfo {
        path: path.into(),
        size: get_i("size"),
        mtime: get_i("mtime"),
        kind: file
            .and_then(|f| f.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or("other")
            .into(),
    };
    let mut extras = Map::new();
    for (k, val) in v.as_object().into_iter().flatten() {
        if !["v", "type", "file", "hashes"].contains(&k.as_str()) {
            extras.insert(k.clone(), val.clone());
        }
    }
    for (k, val) in file.into_iter().flatten() {
        if !FILE_KEYS.contains(&k.as_str()) {
            extras.insert(format!("file.{k}"), val.clone());
        }
    }
    let mut recs = Vec::new();
    let mut content = None;
    for (i, h) in v
        .get("hashes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let s = |k: &str| h.get(k).and_then(Value::as_str);
        let Some(raw) = s("kind").filter(|k| !k.is_empty()) else {
            extras.insert(format!("hashes.{i}"), h.clone());
            continue;
        };
        let kind = HashKind::parse(raw).unwrap_or(HashKind::Unknown);
        let mut r = HashRecord::whole(kind, s("algo").unwrap_or(""), s("value").unwrap_or(""));
        if kind == HashKind::Unknown {
            r.raw_kind = Some(raw.into());
        }
        r.params = s("params").unwrap_or("").into();
        r.blob = s("blob_hex").and_then(unhex);
        let n = |k: &str| h.get(k).and_then(Value::as_i64);
        (r.start_ms, r.end_ms, r.start_byte, r.end_byte) =
            (n("start_ms"), n("end_ms"), n("start_byte"), n("end_byte"));
        if matches!(kind, HashKind::Exact | HashKind::ExactPartial) && content.is_none() {
            content = Some(r.value.clone());
        }
        if let Some(o) = h.as_object() {
            let unknown: Map<String, Value> = o
                .iter()
                .filter(|(k, _)| !HASH_KEYS.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if !unknown.is_empty() {
                extras.insert(format!("hashes.{i}"), Value::Object(unknown));
            }
        }
        recs.push(r);
    }
    Ok(Received {
        info,
        hashes: recs,
        extras,
        content,
    })
}

/// Stores a received record in this Larry's store. Refused (Err) only when it is not JSON or has
/// no `file.path`. Returns the stored file id.
pub fn receive(
    store: &mut Store,
    record: &str,
    idx: &crate::index::IndexCfg,
) -> Result<i64, String> {
    let got = parse(record)?;
    let rec = store.record(&got.info, got.content.as_deref(), &got.hashes)?;
    if !got.extras.is_empty() {
        store
            .conn()
            .execute(
                "INSERT OR IGNORE INTO sync_extras(file_id, raw, received_at) VALUES (?1, ?2, strftime('%s','now'))",
                rusqlite::params![rec.file_id, Value::Object(got.extras).to_string()],
            )
            .map_err(|e| format!("sync_extras insert: {e}"))?;
    }
    if idx.enabled {
        crate::index::index_file(store, idx, rec.file_id)?;
    }
    Ok(rec.file_id)
}

/// Settings for sending hashes (`[sync]`).
#[derive(serde::Deserialize, Debug, Clone)]
#[serde(default)]
pub struct SyncCfg {
    /// Where hashes go: `daniel` (over his socket) or `none`.
    pub target: String,
    /// Daniel's socket; empty = `daniel.sock` in Daniel's own folder.
    pub daniel_socket: String,
    /// Seconds to wait for the receiver before calling it unreachable.
    pub socket_timeout_secs: u64,
    /// Most files in one request.
    pub batch_files: usize,
    /// Most bytes of records in one request (a request is one frame on the wire).
    pub batch_bytes: usize,
    /// A single record bigger than this is skipped and named (the receiver's frame limit).
    pub max_record_bytes: usize,
}

impl Default for SyncCfg {
    fn default() -> Self {
        Self {
            target: "daniel".into(),
            daniel_socket: String::new(),
            socket_timeout_secs: 10,
            batch_files: 100,
            batch_bytes: 1 << 20,
            max_record_bytes: 16 << 20,
        }
    }
}

/// What a hash sync did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HashSyncReport {
    pub sent: usize,
    /// Ids of the files the peer acknowledged.
    pub acked: Vec<i64>,
    pub refused: Vec<(String, String)>,
    /// Files whose record was over `max_record_bytes` (path, size).
    pub too_big: Vec<(String, usize)>,
    /// Set when the peer could not be reached; the remaining files stay for the next sync.
    pub unreachable: Option<String>,
    /// The peer did not answer hello: core only was sent.
    pub older_peer: bool,
    /// Hash kinds not sent because the peer did not list them.
    pub dropped_kinds: Vec<String>,
    /// Bytes of record JSON sent.
    pub bytes: usize,
    /// The catalog id the peer reported in its hello, if any.
    pub peer_catalog_id: Option<String>,
    /// The peer's hello said it holds no Larry hashes.
    pub peer_says_rebuilt: bool,
    /// The peer's catalog looks rebuilt (said so, or a different id than last time) and this
    /// run was not `--all`: `larry sync --all` is needed once. A hint only.
    pub rebuilt_hint: bool,
    /// The hint is a real rebuild (the peer's catalog id differs from the one Larry saw before),
    /// not just a peer with no Larry hashes yet.
    pub hint_rebuilt: bool,
    /// This run was `--all`, the peer reported a catalog id, and every file was acknowledged:
    /// the peer's catalog now holds all of Larry's hashed files again.
    pub resend_complete: bool,
}

/// Sends `file_ids` to `target`, `batch` files at a time, after asking what it takes.
pub fn sync_files(
    store: &Store,
    target: &mut dyn SyncTarget,
    file_ids: &[i64],
    batch: usize,
) -> Result<HashSyncReport, String> {
    let cfg = SyncCfg {
        batch_files: batch,
        ..Default::default()
    };
    sync_files_with(store, target, file_ids, &cfg)
}

/// Sends `file_ids` to `target` in requests of at most `batch_files` files and `batch_bytes`
/// bytes, after asking what it takes.
pub fn sync_files_with(
    store: &Store,
    target: &mut dyn SyncTarget,
    file_ids: &[i64],
    cfg: &SyncCfg,
) -> Result<HashSyncReport, String> {
    let mut r = HashSyncReport::default();
    let peer = match target.hello() {
        Ok(caps) => caps,
        Err(SendError::Unreachable(e)) => {
            r.unreachable = Some(e);
            return Ok(r);
        }
        Err(SendError::Rejected(_)) => None,
    };
    r.older_peer = peer.is_none();
    r.peer_catalog_id = peer.as_ref().and_then(|c| c.catalog_id.clone());
    r.peer_says_rebuilt = peer
        .as_ref()
        .and_then(|c| c.catalog_rebuilt)
        .unwrap_or(false);
    let mut dropped = BTreeSet::new();
    let mut ids = file_ids.iter().peekable();
    while ids.peek().is_some() {
        // (file id, path, trimmed record)
        let mut recs: Vec<(i64, String, String)> = Vec::new();
        let mut bytes = 0;
        while let Some(id) = ids.peek() {
            let (t, d) = trim(&record_json(store, **id)?, peer.as_ref())?;
            let path = store.file_info(**id)?.path;
            if t.len() > cfg.max_record_bytes {
                r.too_big.push((path, t.len()));
                ids.next();
                continue;
            }
            if !recs.is_empty()
                && (recs.len() >= cfg.batch_files.max(1) || bytes + t.len() > cfg.batch_bytes)
            {
                break;
            }
            dropped.extend(d);
            bytes += t.len();
            recs.push((**id, path, t));
            ids.next();
        }
        if recs.is_empty() {
            continue;
        }
        let refs: Vec<(&str, &str)> = recs
            .iter()
            .map(|(_, p, t)| (p.as_str(), t.as_str()))
            .collect();
        for ((id, path, t), res) in recs.iter().zip(target.send_batch(&refs)) {
            match res {
                Ok(()) => {
                    r.sent += 1;
                    r.acked.push(*id);
                    r.bytes += t.len();
                }
                Err(SendError::Rejected(why)) => r.refused.push((path.clone(), why)),
                Err(SendError::Unreachable(e)) => {
                    r.unreachable = Some(e);
                    r.dropped_kinds = dropped.into_iter().collect();
                    return Ok(r);
                }
            }
        }
    }
    r.dropped_kinds = dropped.into_iter().collect();
    Ok(r)
}

/// A Larry store answering as a sync peer in the same process (tests, benchmarks and a local
/// second store). `caps` None = an older peer that does not know hello.
pub struct StorePeer {
    pub store: Store,
    pub caps: Option<Capabilities>,
    /// Index settings used to give received hashes their index keys.
    pub index: crate::index::IndexCfg,
}

impl SyncTarget for StorePeer {
    fn hello(&mut self) -> Result<Option<Capabilities>, SendError> {
        match &self.caps {
            Some(c) => Ok(Some(c.clone())),
            None => Err(SendError::Rejected("unsupported request".into())),
        }
    }

    fn send(&mut self, _id: &str, record: &str) -> Result<(), SendError> {
        receive(&mut self.store, record, &self.index)
            .map(|_| ())
            .map_err(SendError::Rejected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(d: &std::path::Path, name: &str) -> Store {
        Store::open(&d.join(name), 5).unwrap()
    }

    /// A sender with one image file: exact, partial, two perceptual hashes and a text sketch.
    fn sender(d: &std::path::Path) -> (Store, i64) {
        let mut s = store(d, "a.db");
        let mut sketch = HashRecord::whole(HashKind::TextSim, "minhash", "");
        sketch.blob = Some(vec![1, 2, 3, 4]);
        let info = FileInfo {
            path: "/pictures/a.jpg".into(),
            size: Some(1234),
            mtime: Some(1_700_000_000),
            kind: "image".into(),
        };
        let recs = vec![
            HashRecord::whole(HashKind::Exact, "blake3", "b3:aa"),
            HashRecord::whole(HashKind::ExactPartial, "blake3", "b3p:bb"),
            HashRecord::whole(HashKind::Perceptual, "dhash", "00ff00ff00ff00ff"),
            HashRecord::whole(HashKind::Perceptual, "phash", "0f0f0f0f0f0f0f0f"),
            sketch,
        ];
        let id = s.record(&info, Some("b3:aa"), &recs).unwrap().file_id;
        (s, id)
    }

    fn kinds(s: &Store, id: i64) -> Vec<String> {
        let mut k: Vec<String> = s
            .hashes_of(id)
            .unwrap()
            .into_iter()
            .map(|h| h.raw_kind.unwrap_or_else(|| h.kind.as_str().into()))
            .collect();
        k.dedup();
        k
    }

    #[test]
    fn an_older_peer_gets_the_core_only() {
        let d = tempfile::tempdir().unwrap();
        let (a, id) = sender(d.path());
        let mut peer = StorePeer {
            store: store(d.path(), "b.db"),
            caps: None,
            index: Default::default(),
        };
        let r = sync_files(&a, &mut peer, &[id], 10).unwrap();
        assert!(r.older_peer);
        assert_eq!(r.sent, 1);
        assert_eq!(r.dropped_kinds, vec!["perceptual", "text_sim"]);
        let got = peer.store.file_info(1).unwrap();
        assert_eq!(
            (got.path.as_str(), got.size, got.kind.as_str()),
            ("/pictures/a.jpg", Some(1234), "image")
        );
        assert_eq!(kinds(&peer.store, 1), vec!["exact", "exact_partial"]);
    }

    #[test]
    fn a_peer_gets_only_the_kinds_it_lists_and_a_repeat_stores_nothing_new() {
        let d = tempfile::tempdir().unwrap();
        let (a, id) = sender(d.path());
        let mut peer = StorePeer {
            store: store(d.path(), "b.db"),
            caps: Some(capabilities_for(5, &["perceptual"])),
            index: Default::default(),
        };
        let r = sync_files(&a, &mut peer, &[id], 10).unwrap();
        assert!(!r.older_peer);
        assert_eq!(r.dropped_kinds, vec!["text_sim"]);
        assert_eq!(
            kinds(&peer.store, 1),
            vec!["exact", "exact_partial", "perceptual"]
        );
        sync_files(&a, &mut peer, &[id], 10).unwrap();
        assert_eq!(peer.store.counts().unwrap(), (1, 4));
    }

    #[test]
    fn a_newer_peer_gets_everything_and_blobs_survive() {
        let d = tempfile::tempdir().unwrap();
        let (a, id) = sender(d.path());
        let mut peer = StorePeer {
            store: store(d.path(), "b.db"),
            caps: Some(local_capabilities(99)),
            index: Default::default(),
        };
        let r = sync_files(&a, &mut peer, &[id], 10).unwrap();
        assert!(r.dropped_kinds.is_empty());
        assert_eq!(peer.store.hashes_of(1).unwrap(), a.hashes_of(id).unwrap());
    }

    #[test]
    fn unknown_kinds_and_fields_from_a_newer_sender_are_stored_not_refused() {
        let d = tempfile::tempdir().unwrap();
        let mut b = store(d.path(), "b.db");
        let rec = r#"{"v":1,"from":"phone","file":{"path":"/x.mkv","size":5,"device":"tablet"},
            "hashes":[{"kind":"exact","algo":"blake3","value":"b3:cc"},
                      {"kind":"future_kind","algo":"wavelet","value":"abcd","confidence":0.9}]}"#;
        let id = receive(&mut b, rec, &Default::default()).unwrap();
        assert_eq!(kinds(&b, id), vec!["exact", "future_kind"]);
        let hs = b.hashes_of(id).unwrap();
        assert_eq!(hs[1].kind, HashKind::Unknown);
        let raw: String = b
            .conn()
            .query_row(
                "SELECT raw FROM sync_extras WHERE file_id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            raw.contains("tablet") && raw.contains("phone") && raw.contains("confidence"),
            "{raw}"
        );
        // The stored unknown kind goes back out by its raw name to a peer that takes everything.
        let (t, dropped) =
            trim(&record_json(&b, id).unwrap(), Some(&local_capabilities(5))).unwrap();
        assert!(t.contains("future_kind") && dropped.is_empty());
        // Only missing core data is refused.
        assert!(receive(&mut b, "not json", &Default::default()).is_err());
        assert!(receive(&mut b, r#"{"v":1,"file":{"size":1}}"#, &Default::default()).is_err());
    }

    #[test]
    fn received_hashes_get_index_keys() {
        let d = tempfile::tempdir().unwrap();
        let (a, id) = sender(d.path());
        let mut peer = StorePeer {
            store: store(d.path(), "b.db"),
            caps: Some(local_capabilities(5)),
            index: Default::default(),
        };
        sync_files(&a, &mut peer, &[id], 10).unwrap();
        let q = crate::index::bit_keys(0x00ff_00ff_00ff_00ff, 8);
        let space = format!("perceptual/dhash/{}", "");
        let c = peer.store.conn();
        assert_eq!(
            crate::index::candidates(c, &space, &q, 0, 1).unwrap(),
            vec![(1, 8)]
        );
        assert!(crate::index::unindexed(c, 10).unwrap().is_empty());
    }

    #[test]
    fn an_unreachable_peer_stops_the_sync_without_sending() {
        struct Down;
        impl SyncTarget for Down {
            fn hello(&mut self) -> Result<Option<Capabilities>, SendError> {
                Err(SendError::Unreachable("timed out".into()))
            }
            fn send(&mut self, _: &str, _: &str) -> Result<(), SendError> {
                panic!("nothing is sent to an unreachable peer")
            }
        }
        let d = tempfile::tempdir().unwrap();
        let (a, id) = sender(d.path());
        let r = sync_files(&a, &mut Down, &[id], 10).unwrap();
        assert_eq!((r.sent, r.unreachable.as_deref()), (0, Some("timed out")));
    }
}
