//! `larry full-pass --then-sync` (the opt-in launchd job): the full pass, then a sync to Daniel.
//! Quiet, exit 0, when Daniel is not reachable.
#[cfg(test)]
mod cli_tests {
    use larry::kinds::HashKind;
    use larry::store::{FileInfo, HashRecord, Store};
    use std::process::Command;

    /// Runs `larry full-pass --then-sync` in a throwaway home: Larry's and Daniel's folders
    /// point there, so nothing real is touched.
    fn run(dir: &std::path::Path) -> (i32, String, String) {
        let out = Command::new(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../target/debug/larry")
                .to_string_lossy()
                .into_owned(),
        )
        .args(["full-pass", "--force", "--then-sync"])
        .env("HOME", dir)
        .env("LARRY_HOME", dir.join("larry"))
        .env("DANIEL_HOME", dir.join("daniel"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .output()
        .unwrap();
        (
            out.status.code().unwrap(),
            String::from_utf8_lossy(&out.stdout).into(),
            String::from_utf8_lossy(&out.stderr).into(),
        )
    }

    #[test]
    fn then_sync_is_quiet_when_daniel_is_not_reachable_and_sends_when_he_is() {
        let d = tempfile::tempdir().unwrap();
        let mut a = Store::open(&d.path().join("larry").join("larry.db"), 5).unwrap();
        let info = FileInfo {
            path: "/a.jpg".into(),
            size: Some(10),
            mtime: Some(1),
            kind: "image".into(),
        };
        a.record(
            &info,
            None,
            &[HashRecord::whole(HashKind::Exact, "blake3", "b3:a")],
        )
        .unwrap();
        drop(a);
        // No Daniel: exit 0, nothing about the sync on either stream.
        let (code, out, err) = run(d.path());
        assert_eq!(code, 0, "{out}{err}");
        assert!(!out.contains("sync") && !err.contains("sync"), "{out}{err}");
        assert!(!out.contains("unreachable"), "{out}");

        // Daniel serving: the sync step sends the file.
        let sock = d.path().join("daniel").join("daniel.sock");
        std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
        let l = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let db = d.path().join("m.db").to_string_lossy().into_owned();
        std::thread::spawn(move || {
            let cfg = daniel::StoreCfg {
                enabled: true,
                database: db,
                busy_timeout_secs: 1,
                ..Default::default()
            };
            let store = daniel::Store::new(&cfg);
            while let Ok((mut s, _)) = l.accept() {
                let mut h = |r: &[(&str, &str)]| daniel::receive::receive_batch(&store, r);
                let mut hello = || daniel::receive::capabilities(&store);
                let _ = windups::base::wire::answer_with_hello(
                    &mut s,
                    16 << 20,
                    &mut h,
                    Some(&mut hello),
                );
            }
        });
        let (code, out, err) = run(d.path());
        assert_eq!(code, 0, "{out}{err}");
        assert!(out.contains("sync to daniel: sent 1 of 1"), "{out}");
        let c = windups::db::open(&d.path().join("m.db")).unwrap();
        let n: i64 = c
            .query_row("SELECT count(*) FROM larry_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }
}
