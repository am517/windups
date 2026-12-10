//! The real tammy binary with stand-in windups (`echo` prints the arguments it was given): the
//! modes pass the right flags on, `--diagnostics` is forwarded and stays valid, and a missing
//! windup is E_TOOL_MISSING.
use std::process::Command;

fn config(d: &std::path::Path, jack: &str) -> std::path::PathBuf {
    let p = d.join("tammy.toml");
    std::fs::write(
        &p,
        format!(
            "[jack]\ncommand = \"{jack}\"\nargs = [\"jack\"]\n[lauren]\ncommand = \"echo\"\nargs = [\"lauren\"]\n[suzan]\ncommand = \"echo\"\nargs = [\"suzan\"]\n"
        ),
    )
    .unwrap();
    p
}

fn tammy(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_tammy"))
        .args(args)
        .output()
        .unwrap()
}

fn line<'a>(out: &'a str, who: &str) -> &'a str {
    out.lines()
        .find(|l| l.starts_with(who))
        .unwrap_or_else(|| panic!("no {who} line in:\n{out}"))
}

#[test]
fn modes_and_diagnostics_reach_every_step() {
    let d = tempfile::tempdir().unwrap();
    let cfg = config(d.path(), "echo");
    let c = cfg.to_str().unwrap();
    let o = tammy(&["--diagnostics", "ingest", "--config", c, "<folder>"]);
    let out = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(0), "{out}");
    assert_eq!(line(&out, "jack"), "jack --diagnostics <folder>");
    assert_eq!(
        line(&out, "lauren"),
        "lauren --diagnostics <folder>",
        "preview: no --apply"
    );
    assert!(out.contains("preview"), "{out}");
    let err = String::from_utf8(o.stderr).unwrap();
    windups::base::diagnostics::check_lines(&err).unwrap_or_else(|e| panic!("{e}\n{err}"));
    assert!(
        err.contains("\"name\":\"suzan\""),
        "a phase per step: {err}"
    );

    let o = tammy(&["ingest", "--apply", "--config", c, "<folder>"]);
    let out = String::from_utf8(o.stdout).unwrap();
    assert_eq!(
        line(&out, "jack"),
        "jack <folder>",
        "Jack never gets --apply"
    );
    assert_eq!(line(&out, "suzan"), "suzan --apply <folder>");

    let o = tammy(&["ingest", "--apply", "--dry-run", "--config", c, "<folder>"]);
    let out = String::from_utf8(o.stdout).unwrap();
    assert_eq!(line(&out, "jack"), "jack --dry-run <folder>");
    assert_eq!(
        line(&out, "lauren"),
        "lauren --dry-run <folder>",
        "dry run wins over --apply"
    );
}

#[test]
fn a_missing_windup_is_tool_missing_and_usage_is_two() {
    let d = tempfile::tempdir().unwrap();
    let cfg = config(d.path(), "/nonexistent/jack");
    let o = tammy(&[
        "--diagnostics",
        "ingest",
        "--config",
        cfg.to_str().unwrap(),
        "<folder>",
    ]);
    assert_eq!(o.status.code(), Some(1));
    let out = String::from_utf8(o.stdout).unwrap();
    assert!(out.contains("I couldn't run jack"), "{out}");
    let err = String::from_utf8(o.stderr).unwrap();
    assert!(err.contains("E_TOOL_MISSING"), "{err}");
    windups::base::diagnostics::check_lines(&err).unwrap();
    assert_eq!(tammy(&["ingest"]).status.code(), Some(2));
}
