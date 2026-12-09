//! `larry sync [--all] [--dry-run]`: sends hashes to the sync target (Daniel, over his socket)
//! with the handshake of sync.rs, and remembers what each target has acknowledged in the
//! `synced` table, so the next run sends only files that are new or changed (a new hash, a new
//! path). `--all` sends everything again; a repeat is harmless because the receiver upserts.
use crate::store::Store;
use crate::sync::{self, HashSyncReport, SyncCfg};
use rusqlite::OptionalExtension;
use windups::base::sync::SyncTarget;

/// Files with hashes that `target` has not acknowledged in their current state, oldest first.
pub fn pending(store: &mut Store, target: &str, all: bool) -> Result<Vec<i64>, String> {
    let sql = if all {
        "SELECT f.id FROM files f WHERE EXISTS (SELECT 1 FROM hashes h WHERE h.file_id = f.id) ORDER BY f.id"
    } else {
        "SELECT f.id FROM files f
         WHERE EXISTS (SELECT 1 FROM hashes h WHERE h.file_id = f.id)
           AND NOT EXISTS (SELECT 1 FROM synced s WHERE s.file_id = f.id AND s.target = ?1
                 AND s.path = f.path
                 AND s.max_hash_id = (SELECT max(id) FROM hashes WHERE file_id = f.id))
         ORDER BY f.id"
    };
    let mut st = store.conn().prepare(sql).map_err(|e| e.to_string())?;
    let args: Vec<&str> = if all { vec![] } else { vec![target] };
    let rows = st
        .query_map(rusqlite::params_from_iter(args), |r| r.get::<_, i64>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Records that `target` acknowledged these files in their current state.
pub fn mark_synced(store: &mut Store, target: &str, ids: &[i64]) -> Result<(), String> {
    let c = store.conn();
    for id in ids {
        c.execute(
            "INSERT INTO synced(file_id, target, path, max_hash_id, synced_at)
             SELECT f.id, ?2, f.path, COALESCE((SELECT max(id) FROM hashes WHERE file_id = f.id), 0), strftime('%s','now')
             FROM files f WHERE f.id = ?1
             ON CONFLICT(file_id, target) DO UPDATE SET path = excluded.path,
               max_hash_id = excluded.max_hash_id, synced_at = excluded.synced_at",
            rusqlite::params![id, target],
        )
        .map_err(|e| format!("synced upsert: {e}"))?;
    }
    Ok(())
}

/// Sends what `target` has not acknowledged (or everything with `all`) and records the acks.
pub fn run(
    store: &mut Store,
    target: &mut dyn SyncTarget,
    name: &str,
    cfg: &SyncCfg,
    all: bool,
) -> Result<HashSyncReport, String> {
    let ids = pending(store, name, all)?;
    let mut r = sync::sync_files_with(store, target, &ids, cfg)?;
    mark_synced(store, name, &r.acked)?;
    let complete = r.unreachable.is_none() && r.refused.is_empty() && r.too_big.is_empty();
    if let Some(id) = r.peer_catalog_id.clone() {
        let known = known_catalog(store, name)?;
        let changed = known.as_deref().is_some_and(|k| k != id);
        r.rebuilt_hint = (changed || r.peer_says_rebuilt) && !all;
        // A different id than the one Larry saw before is a real rebuild; an empty Daniel with
        // no earlier id only means he has not received hashes yet.
        r.hint_rebuilt = changed;
        // Remember the id after a first sync, or after a full resend that finished.
        if (known.is_none() && !r.peer_says_rebuilt) || (all && complete) {
            remember_catalog(store, name, &id)?;
        }
        r.resend_complete = all && complete;
    } else {
        r.rebuilt_hint = r.peer_says_rebuilt && !all;
    }
    Ok(r)
}

/// The catalog id `target` had when Larry last synced to it fully (or first).
pub fn known_catalog(store: &mut Store, target: &str) -> Result<Option<String>, String> {
    store
        .conn()
        .query_row(
            "SELECT catalog_id FROM peer_catalog WHERE target = ?1",
            [target],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
}

/// Records the catalog id of `target`.
pub fn remember_catalog(store: &mut Store, target: &str, id: &str) -> Result<(), String> {
    store
        .conn()
        .execute(
            "INSERT INTO peer_catalog(target, catalog_id, seen_at) VALUES (?1, ?2, strftime('%s','now'))
             ON CONFLICT(target) DO UPDATE SET catalog_id = excluded.catalog_id, seen_at = excluded.seen_at",
            [target, id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Plain report lines.
pub fn lines(r: &HashSyncReport, pending: usize, name: &str, dry_run: bool) -> String {
    if dry_run {
        return format!("sync to {name}: would send {pending} file(s) (dry run: nothing sent)\n");
    }
    let mut s = format!(
        "sync to {name}: sent {} of {pending} file(s), {:.2} MB",
        r.sent,
        r.bytes as f64 / 1e6
    );
    if r.older_peer && r.unreachable.is_none() {
        s.push_str("; older peer (no hello): core hashes only");
    }
    if !r.dropped_kinds.is_empty() {
        s.push_str(&format!(
            "; kinds the peer does not list: {}",
            r.dropped_kinds.join(", ")
        ));
    }
    s.push('\n');
    if r.rebuilt_hint {
        let line = if r.hint_rebuilt {
            REBUILT_LINE
        } else {
            NO_HASHES_LINE
        };
        s.push_str(&format!("   {line}\n"));
    }
    if r.resend_complete {
        s.push_str(&format!(
            "   {RESEND_DONE_LINE}: {name} holds all {} file(s) again\n",
            r.acked.len()
        ));
    }
    for (p, why) in &r.refused {
        s.push_str(&format!("   refused  {p}: {why}\n"));
    }
    for (p, n) in &r.too_big {
        s.push_str(&format!(
            "   skipped  {p}: record of {n} bytes is over [sync] max_record_bytes\n"
        ));
    }
    if let Some(e) = &r.unreachable {
        s.push_str(&format!(
            "   unreachable: {e}; the rest stays for the next sync\n"
        ));
    }
    s
}

/// The hint printed when Daniel's catalog looks rebuilt.
pub const REBUILT_LINE: &str = "catalog rebuilt: run larry sync --all";
/// The hint when Daniel holds no Larry hashes and Larry has not seen an earlier catalog id.
pub const NO_HASHES_LINE: &str = "no Larry hashes yet: run larry sync --all";

/// Printed after a `--all` resend that the peer acknowledged in full.
pub const RESEND_DONE_LINE: &str = "full resend finished";

/// Usage line for the command.
pub const USAGE: &str = "usage: larry sync [--all] [--dry-run]";

/// The `larry sync` command.
pub fn main(args: &[String], cfg: &crate::Config) -> i32 {
    let (mut all, mut dry_run) = (false, false);
    for a in args {
        match a.as_str() {
            "--all" => all = true,
            "--dry-run" | "-n" => dry_run = true,
            "-j" | "--json" => {}
            other => {
                eprintln!("larry: unknown option {other}\n{USAGE}");
                return 2;
            }
        }
    }
    let s = &cfg.sync;
    let name = s.target.trim().to_ascii_lowercase();
    if name.is_empty() || name == "none" {
        println!("sync: off ([sync] target = \"{}\")", s.target);
        return 0;
    }
    if name != "daniel" {
        eprintln!(
            "larry: [sync] target {:?} has no receive side (known: daniel, none)",
            s.target
        );
        return 1;
    }
    let db = cfg.store.path();
    let mut store = match Store::open(&db, cfg.store.busy_timeout_secs) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("larry: cannot open {}: {e}", db.display());
            return 1;
        }
    };
    let n = match pending(&mut store, &name, all) {
        Ok(p) => p.len(),
        Err(e) => {
            eprintln!("larry: {e}");
            return 1;
        }
    };
    if dry_run {
        print!("{}", lines(&HashSyncReport::default(), n, &name, true));
        return 0;
    }
    let mut target = socket_target(s);
    match run(&mut store, &mut target, &name, s, all) {
        Ok(r) => {
            print!("{}", lines(&r, n, &name, false));
            i32::from(r.unreachable.is_some() || !r.refused.is_empty())
        }
        Err(e) => {
            eprintln!("larry: {e}");
            1
        }
    }
}

/// `larry full-pass --then-sync`: the background job's sync step. Does what `larry sync` does,
/// but quietly when there is nothing to send or Daniel is not reachable, and always returns 0.
pub fn then_sync(cfg: &crate::Config) {
    let s = &cfg.sync;
    let name = s.target.trim().to_ascii_lowercase();
    if name != "daniel" {
        return;
    }
    let db = cfg.store.path();
    let Ok(mut store) = Store::open(&db, cfg.store.busy_timeout_secs) else {
        return;
    };
    let Ok(n) = pending(&mut store, &name, false) else {
        return;
    };
    let mut target = socket_target(s);
    // With nothing pending the hello is still asked, to hear whether Daniel's catalog was rebuilt.
    if let Ok(r) = run(&mut store, &mut target, &name, s, false)
        && r.unreachable.is_none()
        && (!n.is_empty() || r.rebuilt_hint || !r.refused.is_empty())
    {
        print!("{}", lines(&r, n.len(), &name, false));
    }
}

/// A socket target for Daniel from `[sync]`.
pub fn socket_target(s: &SyncCfg) -> windups::base::sync_socket::SocketTarget {
    let path = if s.daniel_socket.trim().is_empty() {
        windups::base::layout::resolve(
            "daniel",
            &windups::base::layout::Probe::real("daniel", None),
        )
        .dir
        .join("daniel.sock")
    } else {
        windups::paths::expand(&s.daniel_socket)
    };
    windups::base::sync_socket::SocketTarget::new(
        path,
        std::time::Duration::from_secs(s.socket_timeout_secs.max(1)),
        s.max_record_bytes.max(1 << 20) + 4096,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kinds::HashKind;
    use crate::store::{FileInfo, HashRecord};
    use crate::sync::{StorePeer, local_capabilities};

    fn add(s: &mut Store, path: &str, extra: &[&str]) -> i64 {
        let info = FileInfo {
            path: path.into(),
            size: Some(10),
            mtime: Some(1),
            kind: "image".into(),
        };
        let mut recs = vec![HashRecord::whole(
            HashKind::Exact,
            "blake3",
            &format!("b3:{path}"),
        )];
        recs.extend(
            extra
                .iter()
                .map(|v| HashRecord::whole(HashKind::Perceptual, "dhash", v)),
        );
        s.record(&info, None, &recs).unwrap().file_id
    }

    #[test]
    fn only_new_or_changed_files_are_sent_and_all_resends_everything() {
        let d = tempfile::tempdir().unwrap();
        let mut a = Store::open(&d.path().join("a.db"), 5).unwrap();
        let mut peer = StorePeer {
            store: Store::open(&d.path().join("b.db"), 5).unwrap(),
            caps: Some(local_capabilities(5)),
            index: Default::default(),
        };
        let cfg = SyncCfg::default();
        let f1 = add(&mut a, "/a.jpg", &["00ff00ff00ff00ff"]);
        add(&mut a, "/b.jpg", &[]);
        assert_eq!(
            run(&mut a, &mut peer, "daniel", &cfg, false).unwrap().sent,
            2
        );
        assert_eq!(
            run(&mut a, &mut peer, "daniel", &cfg, false).unwrap().sent,
            0
        );
        // A new hash on a known file makes it pending again.
        add(&mut a, "/a.jpg", &["00ff00ff00ff00ff", "0f0f0f0f0f0f0f0f"]);
        assert_eq!(pending(&mut a, "daniel", false).unwrap(), vec![f1]);
        assert_eq!(
            run(&mut a, &mut peer, "daniel", &cfg, false).unwrap().sent,
            1
        );
        assert_eq!(
            run(&mut a, &mut peer, "daniel", &cfg, true).unwrap().sent,
            2
        );
        assert_eq!(peer.store.counts().unwrap(), (2, 4));
        // Another target has its own state.
        assert_eq!(pending(&mut a, "other", false).unwrap().len(), 2);
    }

    #[test]
    fn an_unreachable_peer_leaves_everything_pending_and_big_records_are_named() {
        struct Down;
        impl SyncTarget for Down {
            fn hello(
                &mut self,
            ) -> Result<
                Option<windups::base::handshake::Capabilities>,
                windups::base::sync::SendError,
            > {
                Err(windups::base::sync::SendError::Unreachable(
                    "no socket".into(),
                ))
            }
            fn send(&mut self, _: &str, _: &str) -> Result<(), windups::base::sync::SendError> {
                unreachable!()
            }
        }
        let d = tempfile::tempdir().unwrap();
        let mut a = Store::open(&d.path().join("a.db"), 5).unwrap();
        add(&mut a, "/a.jpg", &[]);
        let r = run(&mut a, &mut Down, "daniel", &SyncCfg::default(), false).unwrap();
        assert_eq!((r.sent, r.unreachable.as_deref()), (0, Some("no socket")));
        assert_eq!(pending(&mut a, "daniel", false).unwrap().len(), 1);
        assert!(lines(&r, 1, "daniel", false).contains("unreachable: no socket"));
        let tiny = SyncCfg {
            max_record_bytes: 50,
            ..Default::default()
        };
        let mut peer = StorePeer {
            store: Store::open(&d.path().join("b.db"), 5).unwrap(),
            caps: Some(local_capabilities(5)),
            index: Default::default(),
        };
        let r = run(&mut a, &mut peer, "daniel", &tiny, false).unwrap();
        assert_eq!((r.sent, r.too_big.len()), (0, 1));
    }

    #[test]
    fn requests_are_split_by_bytes() {
        let d = tempfile::tempdir().unwrap();
        let mut a = Store::open(&d.path().join("a.db"), 5).unwrap();
        for i in 0..5 {
            add(&mut a, &format!("/{i}.jpg"), &[]);
        }
        struct Count(Vec<usize>, Vec<()>);
        impl SyncTarget for Count {
            fn send(&mut self, _: &str, _: &str) -> Result<(), windups::base::sync::SendError> {
                Ok(())
            }
            fn send_batch(
                &mut self,
                recs: &[(&str, &str)],
            ) -> Vec<Result<(), windups::base::sync::SendError>> {
                self.0.push(recs.len());
                recs.iter().map(|_| Ok(())).collect()
            }
        }
        let mut t = Count(vec![], vec![]);
        let cfg = SyncCfg {
            batch_bytes: 300,
            ..Default::default()
        };
        run(&mut a, &mut t, "daniel", &cfg, false).unwrap();
        assert!(
            t.0.len() >= 2 && t.0.iter().sum::<usize>() == 5,
            "{:?}",
            t.0
        );
        let _ = t.1;
    }
}
