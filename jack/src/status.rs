//! Per-record sync state for `jack status`: each record's file, when it was created, and when the
//! sync target acknowledged it ("not yet synced" until then). Read-only.
use rusqlite::Connection;
use std::fmt::Write as _;

/// One record's sync state.
#[derive(Debug, PartialEq)]
pub struct RecordState {
    pub file: String,
    pub created_at: i64,
    pub synced_at: Option<i64>,
}

/// Every record, oldest first.
pub fn records(c: &Connection) -> Result<Vec<RecordState>, String> {
    let mut st = c
        .prepare("SELECT file, created_at, synced_at FROM records ORDER BY seq")
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| {
            Ok(RecordState {
                file: r.get(0)?,
                created_at: r.get(1)?,
                synced_at: r.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Plain-text lines, indented under the `records:` summary:
/// ```text
///   file: /media/a.mkv
///     created: 2026-12-01 12:00:00 UTC
///     synced: not yet synced
/// ```
pub fn human(rows: &[RecordState]) -> String {
    let mut out = String::new();
    for r in rows {
        let synced = r.synced_at.map_or_else(
            || "not yet synced".to_string(),
            windups::base::events::fmt_utc,
        );
        let _ = writeln!(out, "  file: {}", r.file);
        let _ = writeln!(
            out,
            "    created: {}",
            windups::base::events::fmt_utc(r.created_at)
        );
        let _ = writeln!(out, "    synced: {synced}");
    }
    out
}

/// The same rows as JSON values.
pub fn json_rows(rows: &[RecordState]) -> Vec<serde_json::Value> {
    rows.iter()
        .map(|r| {
            serde_json::json!({
                "file": r.file,
                "created": windups::base::events::fmt_utc(r.created_at),
                "synced": r.synced_at.map_or_else(|| "not yet synced".to_string(), windups::base::events::fmt_utc),
            })
        })
        .collect()
}

/// `jack status` end to end, read-only. Prints the shared status header (schema, events, last
/// snapshot) and the records summary, then one block per record. `-j` prints the same as JSON.
pub fn run(config_arg: Option<&std::path::Path>, json: bool) -> Result<String, String> {
    let cfg = crate::config::load(config_arg)?;
    let path = std::path::PathBuf::from(&cfg.archive.database);
    let mut archive = match Archive::open_read_only("jack", &path)? {
        Some(a) => a,
        None => {
            return Ok(if json {
                serde_json::json!({"v": 1, "ok": true, "database": path.display().to_string(), "records": [], "note": "no jack.db yet"}).to_string() + "\n"
            } else {
                format!(
                    "no jack.db yet ({})\nrecords: 0 kept, 0 not yet synced\n",
                    path.display()
                )
            });
        }
    };
    let c = archive.conn();
    let v = windups::base::schema::version(c)?;
    let n: i64 = c
        .query_row("SELECT count(*) FROM events", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let snap = match windups::base::snapshot::latest(c)? {
        Some((at, p)) => format!("{} ({p})", windups::base::events::fmt_utc(at)),
        None => "never".into(),
    };
    let (all, left) = archive.counts()?;
    let target = crate::sync::status_target(&cfg.archive, &cfg.store, &cfg.relationships);
    let refusals = archive.refusals()?;
    let rows = records(archive.conn())?;
    if json {
        let refused: Vec<_> = refusals
            .iter()
            .map(|(f, r)| serde_json::json!({"file": f, "reason": r}))
            .collect();
        return Ok(serde_json::json!({
            "v": 1,
            "ok": true,
            "schema": v,
            "events": n,
            "last_snapshot": snap,
            "kept": all,
            "not_yet_synced": left,
            "sync_target": target,
            "refused": refused,
            "records": json_rows(&rows),
        })
        .to_string()
            + "\n");
    }
    let mut out = format!(
        "schema v{v}; {n} recent event(s); last snapshot: {snap}\nrecords: {all} kept, {left} not yet synced (sync target: {target})\n"
    );
    for (file, reason) in refusals {
        let file = if file.is_empty() {
            "unknown file".to_string()
        } else {
            file
        };
        out.push_str(&format!("  refused: {file} - {reason}\n"));
    }
    out.push_str(&human(&rows));
    Ok(out)
}

use crate::archive::Archive;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_record_shows_its_file_created_time_and_synced_or_not_yet() {
        let d = tempfile::tempdir().unwrap();
        let mut a = crate::archive::tests::open_temp(&d);
        a.write(&crate::archive::tests::handoff("Heat")).unwrap();
        a.write(&crate::archive::tests::handoff("Ronin")).unwrap();
        a.mark_synced(1, 1_700_000_000).unwrap();
        let rows = records(a.conn()).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].synced_at.is_some());
        assert!(rows[1].synced_at.is_none());
        let text = human(&rows);
        assert!(text.contains("  file: /media/Heat.mkv\n"), "{text}");
        assert!(
            text.contains("    synced: 2023-11-14 22:13:20 UTC"),
            "{text}"
        );
        assert!(text.contains("    synced: not yet synced"), "{text}");
        let j = json_rows(&rows);
        assert_eq!(j[1]["synced"], "not yet synced");
    }

    #[test]
    fn reading_status_does_not_create_a_missing_database() {
        let d = tempfile::tempdir().unwrap();
        let missing = d.path().join("none").join("jack.db");
        assert!(Archive::open_read_only("jack", &missing).unwrap().is_none());
        assert!(!missing.parent().unwrap().exists());
    }
}
