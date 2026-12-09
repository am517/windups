//! Sync handshake: each windup says what it supports before records are sent.
//!
//! The sender and the receiver are loosely coupled. The sender can count on a required core
//! of information, but it does not assume how the receiver is set up. On connect the sender
//! asks `{"v":1,"op":"hello"}`. A receiver that knows the request answers with its protocol
//! version, its schema version, the fields it supports, and the reason codes it knows.
//! An older receiver answers with an error (unsupported op, or a bad request because the
//! hello has no `records`). That is not a failure: the sender treats the peer as older and
//! sends only the required core.
//!
//! Required core (always sent):
//! - top-level `file`, `entry`, `from`
//! - entry `kind`, `title`, `year`, `lifecycle`, `resolution`
//!
//! Optional fields are sent only when the peer lists them (or lists `entry.*` / `handoff.*`).
//! Anything else is dropped, and the sender notes which fields it dropped.
//!
//! The receiver never refuses a record because a field or a reason code is unknown.
//! Unknown reason codes are stored as `other`, with the sender's text in `raw_reason`.
//! A record is refused only when required core data is missing or invalid (bad JSON, no file).
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Protocol version of the sync wire (same as [`super::wire::VERSION`]).
pub const PROTOCOL: u32 = super::wire::VERSION;

/// Top-level handoff keys that are always sent.
pub const CORE_HANDOFF: &[&str] = &["v", "file", "entry", "from"];

/// Entry keys that are always sent.
pub const CORE_ENTRY: &[&str] = &["kind", "title", "year", "lifecycle", "resolution"];

/// What a receiver says it supports.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// Wire protocol version.
    pub protocol: u32,
    /// Catalog schema version (`PRAGMA user_version`).
    pub schema: i64,
    /// Supported field names: `handoff.<key>` and `entry.<key>`, or `entry.*` / `handoff.*`.
    pub fields: Vec<String>,
    /// Reason codes this catalog knows. Informational: an unknown code is still stored.
    pub reasons: Vec<String>,
    /// Optional hint from the receiver: its catalog was rebuilt or holds no Larry hashes, so
    /// `larry sync --all` is needed. Absent when there is nothing to say; older peers ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_rebuilt: Option<bool>,
    /// Optional id of the receiver's catalog, fixed when it was created. A different id than the
    /// one last synced to also means a rebuilt catalog. Older peers ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_id: Option<String>,
}

/// Optional top-level keys a current receiver supports.
const OPTIONAL_HANDOFF: &[&str] = &["candidates", "conflicts", "caller"];

/// Optional entry keys a current receiver supports. `entry.*` covers any other entry key,
/// which is kept in the media row's raw JSON.
const OPTIONAL_ENTRY: &[&str] = &[
    "unresolved_reason",
    "unresolved_detail",
    "research_reason",
    "research_detail",
    "match_score",
    "user_pick",
    "evidence",
    "show",
    "season",
    "episode",
    "imdb_id",
    "tmdb_id",
    "thetvdb_id",
    "wikidata_id",
];

/// Capabilities of this build of the catalog receiver.
pub fn local(schema: i64, reasons: Vec<String>) -> Capabilities {
    let mut fields: Vec<String> = CORE_HANDOFF
        .iter()
        .map(|k| format!("handoff.{k}"))
        .chain(CORE_ENTRY.iter().map(|k| format!("entry.{k}")))
        .chain(OPTIONAL_HANDOFF.iter().map(|k| format!("handoff.{k}")))
        .chain(OPTIONAL_ENTRY.iter().map(|k| format!("entry.{k}")))
        .collect();
    fields.push("entry.*".into());
    fields.push("handoff.*".into());
    fields.sort();
    fields.dedup();
    Capabilities {
        protocol: PROTOCOL,
        schema,
        fields,
        reasons,
        ..Default::default()
    }
}

fn supports(peer: Option<&Capabilities>, name: &str, wildcard: &str) -> bool {
    let Some(peer) = peer else {
        return false;
    };
    peer.fields.iter().any(|f| f == name || f == wildcard)
}

fn is_core_handoff(key: &str) -> bool {
    CORE_HANDOFF.contains(&key)
}

fn is_core_entry(key: &str) -> bool {
    CORE_ENTRY.contains(&key)
}

/// Drops optional fields the peer did not advertise. `peer` is `None` for an older peer
/// that did not answer hello: only the required core is kept.
/// Returns the trimmed JSON and the dropped field names (`handoff.candidates`, `entry.foo`).
pub fn trim(
    handoff_json: &str,
    peer: Option<&Capabilities>,
) -> Result<(String, Vec<String>), String> {
    let mut v: Value =
        serde_json::from_str(handoff_json).map_err(|e| format!("invalid handoff JSON: {e}"))?;
    let Some(obj) = v.as_object_mut() else {
        return Err("invalid handoff JSON: expected an object".into());
    };
    let mut dropped = Vec::new();
    trim_object(obj, "handoff", peer, &mut dropped, is_core_handoff);
    if let Some(Value::Object(entry)) = obj.get_mut("entry") {
        trim_object(entry, "entry", peer, &mut dropped, is_core_entry);
    }
    dropped.sort();
    dropped.dedup();
    let out = serde_json::to_string(&v).map_err(|e| e.to_string())?;
    Ok((out, dropped))
}

fn trim_object(
    obj: &mut Map<String, Value>,
    prefix: &str,
    peer: Option<&Capabilities>,
    dropped: &mut Vec<String>,
    is_core: fn(&str) -> bool,
) {
    let keys: Vec<String> = obj.keys().cloned().collect();
    let wildcard = format!("{prefix}.*");
    for key in keys {
        if is_core(&key) {
            continue;
        }
        let name = format!("{prefix}.{key}");
        if supports(peer, &name, &wildcard) {
            continue;
        }
        obj.remove(&key);
        dropped.push(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> String {
        serde_json::json!({
            "v": 1,
            "file": "/media/a.mkv",
            "from": "jack",
            "caller": "walter",
            "candidates": [["tmdb", {"title": "A"}]],
            "conflicts": [],
            "entry": {
                "kind": "movie",
                "title": "A",
                "year": "2017",
                "lifecycle": "not_identified",
                "resolution": "unresolved",
                "unresolved_reason": "year_mismatch",
                "match_score": "0.5"
            }
        })
        .to_string()
    }

    #[test]
    fn an_older_peer_gets_only_the_required_core() {
        let (out, dropped) = trim(&sample(), None).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert!(v.get("file").is_some());
        assert!(v.get("from").is_some());
        assert!(v.get("candidates").is_none());
        assert!(v.get("caller").is_none());
        assert_eq!(v["entry"]["title"], "A");
        assert_eq!(v["entry"]["resolution"], "unresolved");
        assert!(v["entry"].get("unresolved_reason").is_none());
        assert!(
            dropped.iter().any(|d| d == "handoff.candidates"),
            "{dropped:?}"
        );
        assert!(
            dropped.iter().any(|d| d == "entry.unresolved_reason"),
            "{dropped:?}"
        );
    }

    #[test]
    fn a_matching_peer_keeps_supported_optional_fields() {
        let peer = local(16, vec!["year_mismatch".into()]);
        let (out, dropped) = trim(&sample(), Some(&peer)).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert!(v.get("candidates").is_some());
        assert_eq!(v["entry"]["unresolved_reason"], "year_mismatch");
        assert!(dropped.is_empty(), "{dropped:?}");
    }

    #[test]
    fn a_newer_sender_drops_an_optional_field_the_peer_did_not_list() {
        let peer = Capabilities {
            protocol: 1,
            schema: 15,
            fields: vec![
                "handoff.file".into(),
                "handoff.entry".into(),
                "handoff.from".into(),
                "entry.kind".into(),
                "entry.title".into(),
            ],
            reasons: vec![],
            ..Default::default()
        };
        let (out, dropped) = trim(&sample(), Some(&peer)).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert!(v.get("candidates").is_none());
        assert!(v["entry"].get("unresolved_reason").is_none());
        assert!(
            dropped.iter().any(|d| d == "entry.match_score"),
            "{dropped:?}"
        );
    }
}
