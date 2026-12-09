//! `larry sync` against a real Daniel socket: a current peer, an older peer (no hello), a newer
//! peer (more fields, a higher schema) and a peer that is not there.
use daniel::{Store, StoreCfg};
use larry::kinds::HashKind;
use larry::store::{FileInfo, HashRecord, Store as Larry};
use larry::sync::SyncCfg;
use larry::syncrun;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::time::Duration;
use windups::base::handshake::Capabilities;
use windups::base::sync_socket::SocketTarget;

fn larry_with_files(dir: &Path) -> Larry {
    let mut s = Larry::open(&dir.join("larry.db"), 5).unwrap();
    for (i, p) in ["/a.jpg", "/b.jpg"].iter().enumerate() {
        let info = FileInfo {
            path: (*p).into(),
            size: Some(10),
            mtime: Some(1),
            kind: "image".into(),
        };
        let recs = vec![
            HashRecord::whole(HashKind::Exact, "blake3", &format!("b3:{i}")),
            HashRecord::whole(HashKind::Perceptual, "dhash", "00ff00ff00ff00ff"),
        ];
        s.record(&info, None, &recs).unwrap();
    }
    s
}

/// Daniel serving on a socket. `hello`: `Some(Some(caps))` answers with those capabilities,
/// `Some(None)` answers as Daniel does, `None` is an older Daniel that does not know hello.
fn serve(dir: &Path, hello: Option<Option<Capabilities>>) -> std::path::PathBuf {
    let sock = dir.join("d.sock");
    let l: UnixListener = daniel::serve::bind(&sock).unwrap();
    let db = dir.join("m.db").to_string_lossy().into_owned();
    std::thread::spawn(move || {
        let cfg = StoreCfg {
            enabled: true,
            database: db,
            busy_timeout_secs: 1,
            ..Default::default()
        };
        let store = Store::new(&cfg);
        while let Ok((mut s, _)) = l.accept() {
            let mut h = |recs: &[(&str, &str)]| daniel::receive::receive_batch(&store, recs);
            let mut mine = || daniel::receive::capabilities(&store);
            let custom = hello.clone().flatten();
            let mut fake = move || custom.clone().unwrap();
            let hello_fn: Option<&mut dyn FnMut() -> Capabilities> = match &hello {
                None => None,
                Some(None) => Some(&mut mine),
                Some(Some(_)) => Some(&mut fake),
            };
            let _ = windups::base::wire::answer_with_hello(&mut s, 1 << 20, &mut h, hello_fn);
        }
    });
    sock
}

fn target(sock: &Path) -> SocketTarget {
    SocketTarget::new(sock.to_path_buf(), Duration::from_secs(10), 1 << 20)
}

fn counts(dir: &Path) -> (i64, i64) {
    let c = windups::db::open(&dir.join("m.db")).unwrap();
    c.query_row(
        "SELECT (SELECT count(*) FROM larry_files), (SELECT count(*) FROM larry_hashes)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap()
}

#[test]
fn a_current_daniel_stores_everything_and_repeats_add_nothing() {
    let d = tempfile::tempdir().unwrap();
    let mut a = larry_with_files(d.path());
    let sock = serve(d.path(), Some(None));
    let cfg = SyncCfg::default();
    let r = syncrun::run(&mut a, &mut target(&sock), "daniel", &cfg, false).unwrap();
    assert_eq!((r.sent, r.older_peer, r.dropped_kinds.len()), (2, false, 0));
    assert_eq!(counts(d.path()), (2, 4));
    let r = syncrun::run(&mut a, &mut target(&sock), "daniel", &cfg, false).unwrap();
    assert_eq!(r.sent, 0, "nothing new");
    let r = syncrun::run(&mut a, &mut target(&sock), "daniel", &cfg, true).unwrap();
    assert_eq!(r.sent, 2);
    assert_eq!(counts(d.path()), (2, 4), "a full resend does not duplicate");
}

#[test]
fn an_older_daniel_gets_the_core_only() {
    let d = tempfile::tempdir().unwrap();
    let mut a = larry_with_files(d.path());
    let sock = serve(d.path(), None);
    let r = syncrun::run(
        &mut a,
        &mut target(&sock),
        "daniel",
        &SyncCfg::default(),
        false,
    )
    .unwrap();
    assert_eq!((r.sent, r.older_peer), (2, true));
    assert_eq!(r.dropped_kinds, vec!["perceptual".to_string()]);
    assert_eq!(counts(d.path()), (2, 2), "exact hashes only");
}

#[test]
fn a_newer_daniel_with_more_fields_is_fine_and_a_picky_one_gets_less() {
    let d = tempfile::tempdir().unwrap();
    let mut a = larry_with_files(d.path());
    let mut caps = larry::sync::capabilities_for(99, &["exact", "perceptual", "holographic"]);
    caps.fields.push("file.color".into());
    let sock = serve(d.path(), Some(Some(caps)));
    let r = syncrun::run(
        &mut a,
        &mut target(&sock),
        "daniel",
        &SyncCfg::default(),
        false,
    )
    .unwrap();
    assert_eq!((r.sent, r.older_peer, r.dropped_kinds.len()), (2, false, 0));
    assert_eq!(counts(d.path()), (2, 4));

    let d2 = tempfile::tempdir().unwrap();
    let mut b = larry_with_files(d2.path());
    let picky = larry::sync::capabilities_for(17, &["exact"]);
    let sock = serve(d2.path(), Some(Some(picky)));
    let r = syncrun::run(
        &mut b,
        &mut target(&sock),
        "daniel",
        &SyncCfg::default(),
        false,
    )
    .unwrap();
    assert_eq!(r.dropped_kinds, vec!["perceptual".to_string()]);
    assert_eq!(counts(d2.path()), (2, 2));
}

#[test]
fn no_daniel_leaves_everything_pending_for_the_next_run() {
    let d = tempfile::tempdir().unwrap();
    let mut a = larry_with_files(d.path());
    let r = syncrun::run(
        &mut a,
        &mut target(&d.path().join("nobody.sock")),
        "daniel",
        &SyncCfg::default(),
        false,
    )
    .unwrap();
    assert_eq!(r.sent, 0);
    assert!(r.unreachable.is_some(), "{r:?}");
    assert_eq!(syncrun::pending(&mut a, "daniel", false).unwrap().len(), 2);
    // Daniel comes up later: the next run sends it all.
    let sock = serve(d.path(), Some(None));
    let r = syncrun::run(
        &mut a,
        &mut target(&sock),
        "daniel",
        &SyncCfg::default(),
        false,
    )
    .unwrap();
    assert_eq!(r.sent, 2);
}

/// Daniel on a socket whose catalog can be swapped for a fresh one (a rebuild).
struct Swappable {
    db: std::sync::Arc<std::sync::Mutex<String>>,
}

fn serve_swappable(dir: &Path) -> (std::path::PathBuf, Swappable) {
    let sock = dir.join("swap.sock");
    let l = daniel::serve::bind(&sock).unwrap();
    let db = std::sync::Arc::new(std::sync::Mutex::new(
        dir.join("m1.db").to_string_lossy().into_owned(),
    ));
    let d2 = db.clone();
    std::thread::spawn(move || {
        while let Ok((mut s, _)) = l.accept() {
            let cfg = StoreCfg {
                enabled: true,
                database: d2.lock().unwrap().clone(),
                busy_timeout_secs: 1,
                ..Default::default()
            };
            let store = Store::new(&cfg);
            let mut h = |recs: &[(&str, &str)]| daniel::receive::receive_batch(&store, recs);
            let mut hello = || daniel::receive::capabilities(&store);
            let _ =
                windups::base::wire::answer_with_hello(&mut s, 1 << 20, &mut h, Some(&mut hello));
        }
    });
    (sock, Swappable { db })
}

fn daniel_rows(db: &str) -> i64 {
    let c = windups::db::open(Path::new(db)).unwrap();
    c.query_row("SELECT count(*) FROM larry_files", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_rebuilt_daniel_catalog_is_reported_and_all_clears_it() {
    let d = tempfile::tempdir().unwrap();
    let mut a = larry_with_files(d.path());
    let (sock, sw) = serve_swappable(d.path());
    let cfg = SyncCfg::default();
    // Daniel has no Larry hashes yet, and Larry saw no earlier catalog id: the "no hashes" hint.
    let r = syncrun::run(&mut a, &mut target(&sock), "daniel", &cfg, false).unwrap();
    assert!(r.rebuilt_hint && !r.hint_rebuilt && r.sent == 2, "{r:?}");
    let out = syncrun::lines(&r, 2, "daniel", false);
    assert!(
        out.contains("no Larry hashes yet: run larry sync --all"),
        "{out}"
    );
    assert!(!out.contains("catalog rebuilt"), "{out}");
    // Second run: same catalog id, Daniel now holds the files: no hint.
    let r = syncrun::run(&mut a, &mut target(&sock), "daniel", &cfg, false).unwrap();
    assert!(!r.rebuilt_hint && r.sent == 0, "{r:?}");

    // Daniel's catalog is rebuilt: a new, empty media.db. Larry has nothing pending.
    let m2 = d.path().join("m2.db").to_string_lossy().into_owned();
    *sw.db.lock().unwrap() = m2.clone();
    let r = syncrun::run(&mut a, &mut target(&sock), "daniel", &cfg, false).unwrap();
    assert!(r.rebuilt_hint && r.hint_rebuilt && r.sent == 0, "{r:?}");
    let out = syncrun::lines(&r, 0, "daniel", false);
    assert!(
        out.contains("catalog rebuilt: run larry sync --all"),
        "{out}"
    );
    assert_eq!(daniel_rows(&m2), 0);
    // The hint stays until a full resend.
    let r = syncrun::run(&mut a, &mut target(&sock), "daniel", &cfg, false).unwrap();
    assert!(r.rebuilt_hint && r.hint_rebuilt, "{r:?}");
    // Nothing resends on its own: plain syncs and the background step send nothing.
    let r = syncrun::run(&mut a, &mut target(&sock), "daniel", &cfg, false).unwrap();
    assert_eq!(r.sent, 0, "{r:?}");
    assert_eq!(daniel_rows(&m2), 0);
    let r = syncrun::run(&mut a, &mut target(&sock), "daniel", &cfg, true).unwrap();
    assert!(!r.rebuilt_hint && r.sent == 2 && r.resend_complete, "{r:?}");
    let out = syncrun::lines(&r, 2, "daniel", false);
    assert!(
        out.contains("full resend finished: daniel holds all 2 file(s) again"),
        "{out}"
    );
    assert_eq!(daniel_rows(&m2), 2);
    // One `--all` brings Daniel's stored hashes back to exactly Larry's.
    assert_eq!(daniel_hash_set(&m2), larry_hash_set(&mut a));
    let r = syncrun::run(&mut a, &mut target(&sock), "daniel", &cfg, false).unwrap();
    assert!(!r.rebuilt_hint && !r.resend_complete, "{r:?}");
}

type HashRow = (String, String, String, String);

/// (path, kind, algo, value) of every hash Daniel holds from Larry, sorted.
fn daniel_hash_set(db: &str) -> Vec<HashRow> {
    let c = windups::db::open(Path::new(db)).unwrap();
    let mut st = c
        .prepare(
            "SELECT f.path, h.kind, h.algo, h.value FROM larry_hashes h
             JOIN larry_files f ON f.id = h.file_id ORDER BY 1, 2, 3, 4",
        )
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// The same set from Larry's own store.
fn larry_hash_set(s: &mut Larry) -> Vec<HashRow> {
    let mut st = s
        .conn()
        .prepare(
            "SELECT f.path, h.kind, h.algo, h.value FROM hashes h
             JOIN files f ON f.id = h.file_id ORDER BY 1, 2, 3, 4",
        )
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn an_older_daniel_without_the_new_hello_fields_never_hints() {
    let d = tempfile::tempdir().unwrap();
    let mut a = larry_with_files(d.path());
    // A hello that lists kinds but has no catalog id and no rebuilt flag.
    let caps = larry::sync::local_capabilities(16);
    assert!(caps.catalog_id.is_none() && caps.catalog_rebuilt.is_none());
    let sock = serve(d.path(), Some(Some(caps)));
    let cfg = SyncCfg::default();
    for all in [false, true] {
        let r = syncrun::run(&mut a, &mut target(&sock), "daniel", &cfg, all).unwrap();
        assert!(!r.rebuilt_hint, "{r:?}");
    }
    // And an older Larry reading a newer hello ignores the extra fields.
    let newer = r#"{"protocol":1,"schema":18,"fields":[],"reasons":[],"catalog_id":"ab12","catalog_rebuilt":true,"future":1}"#;
    let c: windups::base::handshake::Capabilities = serde_json::from_str(newer).unwrap();
    assert_eq!(c.catalog_id.as_deref(), Some("ab12"));
}
