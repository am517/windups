//! `--diagnostics` on the real daniel binary: strict JSON Lines on stderr, nothing extra on stdout.
use std::process::Command;

fn run(extra: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_daniel"))
        .args(["status", "--db", "/nonexistent/media.db", "-j"])
        .args(extra)
        .output()
        .unwrap()
}

#[test]
fn stderr_is_valid_diagnostics_and_stdout_is_unchanged() {
    let plain = run(&[]);
    let diag = run(&["--diagnostics"]);
    assert_eq!(diag.stdout, plain.stdout, "stdout must not change");
    let err = String::from_utf8(diag.stderr).unwrap();
    let n = windups::base::diagnostics::check_lines(&err).unwrap_or_else(|e| panic!("{e}\n{err}"));
    assert!(n >= 2);
    let first: serde_json::Value = serde_json::from_str(err.lines().next().unwrap()).unwrap();
    assert_eq!(first["tool"], "daniel");
    let end: serde_json::Value = serde_json::from_str(err.lines().last().unwrap()).unwrap();
    assert_eq!(end["exit_code"], diag.status.code().unwrap());
}

#[test]
fn a_path_writes_the_file_and_leaves_stderr_alone() {
    let d = std::env::temp_dir().join(format!("diag-daniel-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&d);
    let out = run(&[&format!("--diagnostics={}", d.display())]);
    assert_eq!(out.stderr, run(&[]).stderr, "no diagnostics on stderr");
    let text = std::fs::read_to_string(&d).unwrap();
    windups::base::diagnostics::check_lines(&text).unwrap();
    let _ = std::fs::remove_file(&d);
}

#[test]
fn an_older_catalog_is_reported_with_needs_upgrade_and_a_stable_code() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("old.db");
    {
        let mut c = rusqlite::Connection::open(&p).unwrap();
        let n = windups::db::latest_version() as usize - 1;
        windups::base::schema::migrate(&mut c, "media.db", &windups::db::MIGRATIONS_FOR_TESTS[..n])
            .unwrap();
    }
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_daniel"))
        .args(["status", "--db", p.to_str().unwrap(), "--diagnostics"])
        .output()
        .unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    windups::base::diagnostics::check_lines(&err).unwrap();
    let recs: Vec<serde_json::Value> = err
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let db = recs.iter().find(|r| r["record"] == "db").unwrap();
    assert_eq!(
        (db["needs_upgrade"].as_bool(), db["latest"].as_i64()),
        (Some(true), Some(windups::db::latest_version()))
    );
    assert!(
        recs.iter()
            .any(|r| r["record"] == "error" && r["code"] == "E_DB_SCHEMA_OLD")
    );
}
