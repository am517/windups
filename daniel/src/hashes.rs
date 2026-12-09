//! Daniel's store for the hashes Larry sends (`larry sync`), in media.db's `larry_files` and
//! `larry_hashes` tables. Hash kinds are kept under the sender's own name, so a kind this build
//! has never heard of is stored as it came; fields it does not know are kept as JSON in
//! `larry_files.extras`. A record is refused only for bad JSON or a missing path. The same path
//! sent again replaces that file's hashes (an upsert), so a retry or a resend never duplicates.
use larry::sync::{self, Received};
use rusqlite::{Connection, params};

/// Whether a wire record is a Larry hash record (its `type`), as opposed to a handoff.
pub fn is_hash_record(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("type")?.as_str().map(|t| t == sync::RECORD_TYPE))
        .unwrap_or(false)
}

/// Stores one Larry hash record. Returns a one-line result for the sender's log.
pub fn accept(db: &mut Connection, json: &str) -> Result<String, String> {
    let got = sync::parse(json)?;
    let tx = db.transaction().map_err(|e| format!("database: {e}"))?;
    let n = store(&tx, &got).map_err(|e| format!("database: {e}"))?;
    crate::facts::apply_motion(&tx, &got.info.path)?;
    tx.commit().map_err(|e| format!("database: {e}"))?;
    Ok(format!("hashes: {} ({n})", got.info.path))
}

fn store(c: &Connection, got: &Received) -> rusqlite::Result<usize> {
    let extras =
        (!got.extras.is_empty()).then(|| serde_json::Value::Object(got.extras.clone()).to_string());
    c.execute(
        "INSERT INTO larry_files(path, size, mtime, kind, content_hash, extras, first_seen, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, strftime('%s','now'), strftime('%s','now'))
         ON CONFLICT(path) DO UPDATE SET size = excluded.size, mtime = excluded.mtime,
           kind = excluded.kind, content_hash = excluded.content_hash, extras = excluded.extras,
           updated_at = excluded.updated_at",
        params![got.info.path, got.info.size, got.info.mtime, got.info.kind, got.content, extras],
    )?;
    let id: i64 = c.query_row(
        "SELECT id FROM larry_files WHERE path = ?1",
        [&got.info.path],
        |r| r.get(0),
    )?;
    c.execute("DELETE FROM larry_hashes WHERE file_id = ?1", [id])?;
    let mut ins = c.prepare_cached(
        "INSERT INTO larry_hashes(file_id, kind, algo, value, params, blob, start_ms, end_ms, start_byte, end_byte)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    for h in &got.hashes {
        let kind = h.raw_kind.as_deref().unwrap_or(h.kind.as_str());
        ins.execute(params![
            id,
            kind,
            h.algo,
            h.value,
            h.params,
            h.blob,
            h.start_ms,
            h.end_ms,
            h.start_byte,
            h.end_byte
        ])?;
    }
    Ok(got.hashes.len())
}

/// The fields Daniel takes on top of handoffs: Larry's file fields, every hash kind Larry
/// knows, and `hash.*` for the rest.
pub fn capability_fields() -> Vec<String> {
    sync::local_capabilities(0).fields
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> (tempfile::TempDir, Connection) {
        let d = tempfile::tempdir().unwrap();
        let c = windups::db::open(&d.path().join("m.db")).unwrap();
        (d, c)
    }

    fn rec(extra: &str) -> String {
        format!(
            r#"{{"v":1,"type":"larry.hashes","file":{{"path":"/p/a.jpg","size":10,"mtime":5,"kind":"image"}},
            "hashes":[{{"kind":"exact","algo":"blake3","value":"b3:aa"}},
            {{"kind":"perceptual","algo":"dhash","value":"00ff","blob_hex":"0a0b"}}{extra}]}}"#
        )
    }

    #[test]
    fn stores_a_record_and_a_repeat_adds_nothing() {
        let (_d, mut c) = db();
        assert!(is_hash_record(&rec("")));
        assert!(accept(&mut c, &rec("")).unwrap().contains("(2)"));
        accept(&mut c, &rec("")).unwrap();
        let (f, h): (i64, i64) = c
            .query_row(
                "SELECT (SELECT count(*) FROM larry_files), (SELECT count(*) FROM larry_hashes)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((f, h), (1, 2));
        let blob: Vec<u8> = c
            .query_row(
                "SELECT blob FROM larry_hashes WHERE kind = 'perceptual'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(blob, vec![10, 11]);
        let ch: String = c
            .query_row("SELECT content_hash FROM larry_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ch, "b3:aa");
    }

    #[test]
    fn a_changed_record_replaces_the_hashes() {
        let (_d, mut c) = db();
        accept(&mut c, &rec("")).unwrap();
        accept(
            &mut c,
            &rec(r#",{"kind":"audio","algo":"chromaprint","value":"zz"}"#),
        )
        .unwrap();
        let n: i64 = c
            .query_row("SELECT count(*) FROM larry_hashes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 3);
        accept(&mut c, &rec("")).unwrap();
        let n: i64 = c
            .query_row("SELECT count(*) FROM larry_hashes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn unknown_kinds_and_fields_are_kept_raw() {
        let (_d, mut c) = db();
        let r = rec(r#",{"kind":"holographic","algo":"x9","value":"q","strength":7}"#)
            .replace(r#""kind":"image"}"#, r#""kind":"image","color":"red"}"#);
        accept(&mut c, &r).unwrap();
        let v: String = c
            .query_row(
                "SELECT value FROM larry_hashes WHERE kind = 'holographic'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v, "q");
        let extras: String = c
            .query_row("SELECT extras FROM larry_files", [], |r| r.get(0))
            .unwrap();
        assert!(
            extras.contains("file.color") && extras.contains("strength"),
            "{extras}"
        );
    }

    #[test]
    fn only_bad_json_or_no_path_is_refused() {
        let (_d, mut c) = db();
        assert!(accept(&mut c, "{nope").unwrap_err().contains("not JSON"));
        assert!(
            accept(
                &mut c,
                r#"{"type":"larry.hashes","file":{"size":1},"hashes":[]}"#
            )
            .unwrap_err()
            .contains("no file.path")
        );
        // Missing optional parts are fine.
        accept(&mut c, r#"{"type":"larry.hashes","file":{"path":"/x"}}"#).unwrap();
        let k: String = c
            .query_row("SELECT kind FROM larry_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(k, "other");
    }
}
