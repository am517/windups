//! `--diagnostics` on the real kate binary: strict JSON Lines on stderr, nothing extra on stdout.
use std::process::Command;

fn run(extra: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_kate"))
        .args(["--version"])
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
    assert_eq!(first["tool"], "kate");
    let end: serde_json::Value = serde_json::from_str(err.lines().last().unwrap()).unwrap();
    assert_eq!(end["exit_code"], diag.status.code().unwrap());
}

#[test]
fn a_path_writes_the_file_and_leaves_stderr_alone() {
    let d = std::env::temp_dir().join(format!("diag-kate-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&d);
    let out = run(&[&format!("--diagnostics={}", d.display())]);
    assert_eq!(out.stderr, run(&[]).stderr, "no diagnostics on stderr");
    let text = std::fs::read_to_string(&d).unwrap();
    windups::base::diagnostics::check_lines(&text).unwrap();
    let _ = std::fs::remove_file(&d);
}
