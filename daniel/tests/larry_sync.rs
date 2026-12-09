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
