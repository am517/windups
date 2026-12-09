//! Daniel's receive side: a batch of records from a windup's own archive (handoff JSON v1, each
//! under its stable id) and Larry's hash records (`"type":"larry.hashes"`, see hashes.rs), one result per record. A library call today; a socket can wrap the same
//! function later. Storing the same record again changes nothing, so senders may retry.
use crate::Store;
use windups::handoff::{Daniel, Handoff};

/// `Err` for the whole batch: the catalog can't be opened (the sender keeps everything unsynced).
pub fn receive_batch(
    store: &Store,
    recs: &[(&str, &str)],
) -> Result<Vec<Result<String, String>>, String> {
    let db = crate::store::db_path(store.store)?;
    let mut conn = windups::db::open(&db).map_err(|e| format!("no database ({e})"))?;
    Ok(recs
        .iter()
        .map(|(_, json)| {
            if crate::hashes::is_hash_record(json) {
                crate::hashes::accept(&mut conn, json)
            } else {
                Handoff::read_json(json.as_bytes()).and_then(|h| store.accept(&h))
            }
        })
        .collect())
}

/// What this catalog supports, for the sync handshake. Reasons are read from the catalog when
/// it can be opened; otherwise the compiled list plus `other`. Unknown sender reasons are still
/// stored (as `other`, with the raw text), so this list is informational.
pub fn capabilities(store: &Store) -> windups::base::handshake::Capabilities {
    let schema = windups::db::latest_version();
    let reasons = known_reasons(store);
    let mut caps = windups::base::handshake::local(schema, reasons);
    caps.fields.extend(crate::hashes::capability_fields());
    caps.fields.sort();
    caps.fields.dedup();
    // Optional, for Larry: the catalog id, and whether Daniel holds no Larry hashes.
    if let Ok(db) = crate::store::db_path(store.store)
        && let Ok(c) = windups::db::open(&db)
    {
        let (id, empty) = crate::catalog_id::report(&c);
        caps.catalog_id = id;
        caps.catalog_rebuilt = empty.then_some(true);
    }
    caps
}

fn known_reasons(store: &Store) -> Vec<String> {
    let Ok(db) = crate::store::db_path(store.store) else {
        return fallback_reasons();
    };
    let Ok(c) = windups::db::open(&db) else {
        return fallback_reasons();
    };
    let Ok(mut st) = c.prepare("SELECT reason FROM unresolved_reasons ORDER BY reason") else {
        return fallback_reasons();
    };
    st.query_map([], |r| r.get(0))
        .and_then(|rows| rows.collect::<Result<Vec<String>, _>>())
        .unwrap_or_else(|_| fallback_reasons())
}

fn fallback_reasons() -> Vec<String> {
    let mut v: Vec<String> = windups::unresolved::Reason::ALL
        .iter()
        .map(|r| r.as_str().to_string())
        .collect();
    v.push(windups::unresolved::OTHER.into());
    v.sort();
    v.dedup();
    v
}

/// One stderr line for a refused record: `refused <file>: <reason>`.
pub fn refusal_message(json: &str, reason: &str) -> String {
    let label = serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| {
            v.get("file")?
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "a record".into());
    format!("refused {label}: {reason}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StoreCfg;

    #[test]
    fn one_result_per_record_and_a_resend_adds_nothing() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("Heat.1995.mkv");
        std::fs::write(&f, "x").unwrap();
        let cfg = StoreCfg {
            enabled: true,
            database: d.path().join("m.db").to_string_lossy().into(),
            busy_timeout_secs: 1,
            ..Default::default()
        };
        let mut dan = Store::new(&cfg);
        dan.config.walter.enabled = false;
        let h = Handoff {
            file: f,
            entry: [("kind", "movie"), ("title", "Heat"), ("year", "1995")]
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            candidates: vec![],
            conflicts: vec![],
            from: "jack".into(),
            caller: None,
            qualities: None,
            labels: Vec::new(),
        };
        let mut good = Vec::new();
        h.write_json(&mut good).unwrap();
        let good = String::from_utf8(good).unwrap();
        let r = receive_batch(&dan, &[("jack-1", &good), ("jack-2", "{\"v\":9}")]).unwrap();
        assert!(
            r[0].as_ref().unwrap().starts_with("database: media #1"),
            "{r:?}"
        );
        assert!(
            r[1].as_ref()
                .unwrap_err()
                .starts_with("invalid handoff JSON"),
            "{r:?}"
        );
        receive_batch(&dan, &[("jack-1", &good)]).unwrap();
        let c = windups::db::open(&d.path().join("m.db")).unwrap();
        let n: i64 = c
            .query_row("SELECT count(*) FROM files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "the resend stored nothing new");
        let bad = StoreCfg {
            database: d.path().to_string_lossy().into(),
            ..cfg.clone()
        };
        let e = receive_batch(&Store::new(&bad), &[("jack-1", &good)]).unwrap_err();
        assert!(e.starts_with("no database"), "{e}");
    }

    fn json_of(h: &Handoff) -> String {
        let mut b = Vec::new();
        h.write_json(&mut b).unwrap();
        String::from_utf8(b).unwrap()
    }

    fn movie(
        dir: &std::path::Path,
        name: &str,
        entry: &[(&str, &str)],
    ) -> (std::path::PathBuf, String) {
        let f = dir.join(name);
        std::fs::write(&f, name).unwrap();
        let h = Handoff {
            file: f.clone(),
            entry: entry
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            candidates: vec![],
            conflicts: vec![],
            from: "jack".into(),
            caller: None,
            qualities: None,
            labels: Vec::new(),
        };
        (f, json_of(&h))
    }

    #[test]
    fn a_refusal_message_names_the_file_and_the_reason() {
        assert_eq!(
            refusal_message(r#"{"v":1,"file":"/media/A.mkv"}"#, "no thanks"),
            "refused /media/A.mkv: no thanks"
        );
        assert_eq!(
            refusal_message("not json", "invalid handoff JSON: x"),
            "refused a record: invalid handoff JSON: x"
        );
    }

    /// Typical Jack payloads (identified, user pick with earliest year, unresolved) should
    /// be accepted. A bad JSON body is refused with a reason — the likely shape of a leftover
    /// or truncated record among an otherwise good batch.
    #[test]
    fn jack_like_records_are_accepted_and_bad_json_is_refused_with_a_reason() {
        let d = tempfile::tempdir().unwrap();
        let cfg = StoreCfg {
            enabled: true,
            database: d.path().join("m.db").to_string_lossy().into(),
            busy_timeout_secs: 1,
            ..Default::default()
        };
        let mut dan = Store::new(&cfg);
        dan.config.walter.enabled = false;
        let (_, heat) = movie(
            d.path(),
            "Heat.1995.mkv",
            &[
                ("kind", "movie"),
                ("title", "Heat"),
                ("year", "1995"),
                ("lifecycle", "complete"),
                ("imdb_id", "tt0113277"),
            ],
        );
        let (_, mountain) = movie(
            d.path(),
            "Mountain.mp4",
            &[
                ("kind", "movie"),
                ("title", "Mountain"),
                ("year", "2017"),
                ("date", "2018-09-01"),
                ("lifecycle", "complete"),
                ("imdb_id", "tt6203570"),
                ("tmdb_id", "462145"),
                ("thetvdb_id", "27498"),
                ("user_pick", "true"),
                ("match_score", "1.0000"),
            ],
        );
        let (_, open) = movie(
            d.path(),
            "Unknown.mkv",
            &[
                ("kind", "movie"),
                ("title", "Unknown"),
                ("lifecycle", "not_identified"),
                ("resolution", "unresolved"),
                ("unresolved_reason", "no_match"),
            ],
        );
        let (_, unverified) = movie(
            d.path(),
            "Hint.mkv",
            &[
                ("kind", "movie"),
                ("title", "Hint"),
                ("year", "2001"),
                ("lifecycle", "unverified"),
            ],
        );
        let r = receive_batch(
            &dan,
            &[
                ("jack-1", &heat),
                ("jack-2", &mountain),
                ("jack-3", &open),
                ("jack-4", &unverified),
                ("jack-5", "{\"v\":1,not-json"),
            ],
        )
        .unwrap();
        assert!(r[0].is_ok(), "{:?}", r[0]);
        assert!(
            r[1].is_ok(),
            "user pick + earliest year + leftover date: {:?}",
            r[1]
        );
        assert!(r[2].is_ok(), "{:?}", r[2]);
        assert!(r[3].is_ok(), "{:?}", r[3]);
        assert!(
            r[4].as_ref()
                .unwrap_err()
                .starts_with("invalid handoff JSON"),
            "{:?}",
            r[4]
        );
        assert!(
            refusal_message("{\"v\":1,not-json", r[4].as_ref().unwrap_err())
                .starts_with("refused a record: invalid handoff JSON")
        );
        // a second send of the already-accepted Mountain (update path) must still succeed
        let again = receive_batch(&dan, &[("jack-2", &mountain)]).unwrap();
        assert!(
            again[0].is_ok(),
            "re-sync of an accepted record: {:?}",
            again[0]
        );
    }

    /// The parent show (and season) are not in the catalog yet; they must be upserted first
    /// so the episode's `parent_id` does not fail the foreign key.
    #[test]
    fn an_episode_is_accepted_when_its_show_is_not_in_the_catalog_yet() {
        let d = tempfile::tempdir().unwrap();
        let cfg = StoreCfg {
            enabled: true,
            database: d.path().join("m.db").to_string_lossy().into(),
            busy_timeout_secs: 1,
            ..Default::default()
        };
        let mut dan = Store::new(&cfg);
        dan.config.walter.enabled = false;
        let (_, json) = movie(
            d.path(),
            "Pilot.mkv",
            &[
                ("kind", "episode"),
                ("title", "Pilot"),
                ("show", "The Office"),
                ("year", "2005"),
                ("season", "1"),
                ("episode", "1"),
                ("tmdb_series_id", "2316"),
                ("tmdb_episode_id", "62085"),
                ("lifecycle", "complete"),
            ],
        );
        let r = receive_batch(&dan, &[("jack-ep", &json)]).unwrap();
        assert!(r[0].is_ok(), "episode whose show was missing: {:?}", r[0]);
        let c = windups::db::open(&d.path().join("m.db")).unwrap();
        let shows: i64 = c
            .query_row("SELECT count(*) FROM media WHERE kind = 'show'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(shows, 1);
        let linked: i64 = c
            .query_row(
                "SELECT count(*) FROM media e JOIN media p ON p.id = e.parent_id WHERE e.kind = 'episode' AND p.kind = 'season'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(linked, 1);
    }

    #[test]
    fn a_needs_judgment_record_is_accepted() {
        let d = tempfile::tempdir().unwrap();
        let cfg = StoreCfg {
            enabled: true,
            database: d.path().join("m.db").to_string_lossy().into(),
            busy_timeout_secs: 1,
            ..Default::default()
        };
        let mut dan = Store::new(&cfg);
        dan.config.walter.enabled = false;
        let (_, json) = movie(
            d.path(),
            "Maybe.mkv",
            &[
                ("kind", "movie"),
                ("title", "Maybe"),
                ("lifecycle", "not_identified"),
                ("resolution", "unresolved"),
                ("unresolved_reason", "needs_judgment"),
            ],
        );
        let r = receive_batch(&dan, &[("jack-j", &json)]).unwrap();
        assert!(r[0].is_ok(), "needs_judgment should be stored: {:?}", r[0]);
    }

    #[test]
    fn a_year_mismatch_record_is_accepted() {
        let d = tempfile::tempdir().unwrap();
        let cfg = StoreCfg {
            enabled: true,
            database: d.path().join("m.db").to_string_lossy().into(),
            busy_timeout_secs: 1,
            ..Default::default()
        };
        let mut dan = Store::new(&cfg);
        dan.config.walter.enabled = false;
        let (_, json) = movie(
            d.path(),
            "Maybe.mkv",
            &[
                ("kind", "movie"),
                ("title", "Maybe"),
                ("year", "1999"),
                ("lifecycle", "not_identified"),
                ("resolution", "unresolved"),
                ("unresolved_reason", "year_mismatch"),
                (
                    "unresolved_detail",
                    "you gave --year 2017 (tolerance 0); found tmdb: Maybe (1999)",
                ),
            ],
        );
        let r = receive_batch(&dan, &[("jack-ym", &json)]).unwrap();
        assert!(r[0].is_ok(), "year_mismatch should be stored: {:?}", r[0]);
        let c = windups::db::open(&d.path().join("m.db")).unwrap();
        let reason: String = c
            .query_row(
                "SELECT reason FROM unresolved WHERE status = 'open'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(reason, "year_mismatch");
        let raw: String = c
            .query_row(
                "SELECT raw_reason FROM unresolved WHERE status = 'open'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(raw, "year_mismatch");
    }

    #[test]
    fn a_made_up_reason_and_an_extra_field_are_stored_not_refused() {
        let d = tempfile::tempdir().unwrap();
        let cfg = StoreCfg {
            enabled: true,
            database: d.path().join("m.db").to_string_lossy().into(),
            busy_timeout_secs: 1,
            ..Default::default()
        };
        let mut dan = Store::new(&cfg);
        dan.config.walter.enabled = false;
        let (_, json) = movie(
            d.path(),
            "Maybe.mkv",
            &[
                ("kind", "movie"),
                ("title", "Maybe"),
                ("lifecycle", "not_identified"),
                ("resolution", "unresolved"),
                ("unresolved_reason", "totally_made_up"),
                ("future_field", "kept"),
            ],
        );
        let r = receive_batch(&dan, &[("jack-x", &json)]).unwrap();
        assert!(
            r[0].is_ok(),
            "unknown reason/field should be stored: {:?}",
            r[0]
        );
        let c = windups::db::open(&d.path().join("m.db")).unwrap();
        let (stored, raw): (String, String) = c
            .query_row(
                "SELECT reason, raw_reason FROM unresolved WHERE status = 'open'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(stored, "other");
        assert_eq!(raw, "totally_made_up");
        let raw_json: String = c
            .query_row(
                "SELECT raw_json FROM media WHERE status = 'chosen'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(raw_json.contains("future_field"), "{raw_json}");
    }
}
