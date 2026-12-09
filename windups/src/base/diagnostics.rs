//! `--diagnostics[=PATH]`: a strictly machine-readable run report for a debugging consumer.
//! JSON Lines, one record per line, on stderr (or appended to PATH); never on stdout. Every
//! record carries `"diag_schema": 1` and a `"record"` kind:
//!
//! - `start`: tool, version, git_commit, profile, os, arch, paths (config, data, db), tools
//!   (each external tool found, with its version or null; tools not found are left out), flags.
//! - `phase`: `{name, ms}` when a phase ends.
//! - `db`: `{path, schema, latest, needs_upgrade}` when the run opens a database.
//! - `error`: `{code, message, context}`; `code` is one of [`Code`](crate::base::diag_codes::Code).
//! - `end`: `{exit_code, ms, phases, errors}`.
//!
//! Wiring is generic: a windup's `main` takes its arguments from [`args`] (which removes the flag
//! and writes the start record) and leaves through [`exit`] (which writes the end record). With
//! the flag absent both do nothing extra. Opening a database through `schema::migrate` records the
//! `db` record by itself.
use crate::base::diag_codes::Code;
use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// The record format version.
pub const DIAG_SCHEMA: u32 = 1;

enum Sink {
    Stderr,
    File(std::fs::File),
}

struct State {
    sink: Sink,
    tool: String,
    started: Instant,
    phase: Option<(String, Instant)>,
    phases: Vec<(String, u128)>,
    errors: Vec<Value>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    let m = STATE.get()?;
    let mut s = m.lock().unwrap_or_else(|e| e.into_inner());
    Some(f(&mut s))
}

fn write(s: &mut State, mut rec: Value) {
    rec["diag_schema"] = DIAG_SCHEMA.into();
    let line = format!("{rec}\n");
    // diagnostics must never break the run: a failed write is dropped
    let _ = match &mut s.sink {
        Sink::Stderr => std::io::stderr().write_all(line.as_bytes()),
        Sink::File(f) => f.write_all(line.as_bytes()),
    };
}

/// Whether `--diagnostics` is on for this run.
pub fn enabled() -> bool {
    STATE.get().is_some()
}

/// Takes the command-line arguments (without the program name), removes `--diagnostics` or
/// `--diagnostics=PATH`, and if it was there writes the start record. Use in place of
/// `std::env::args().skip(1).collect()`.
pub fn args(tool: &str, version: &str) -> Vec<String> {
    let all: Vec<String> = std::env::args().skip(1).collect();
    take(tool, version, all)
}

/// [`args`] over given arguments (for tests).
pub fn take(tool: &str, version: &str, all: Vec<String>) -> Vec<String> {
    let mut rest = Vec::with_capacity(all.len());
    let mut on: Option<Option<String>> = None;
    for a in &all {
        if a == "--diagnostics" {
            on = Some(None);
        } else if let Some(p) = a.strip_prefix("--diagnostics=") {
            on = Some(Some(p.to_string()));
        } else {
            rest.push(a.clone());
        }
    }
    let Some(path) = on else { return rest };
    let sink = match path.filter(|p| !p.is_empty()) {
        None => Sink::Stderr,
        Some(p) => match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p)
        {
            Ok(f) => Sink::File(f),
            Err(e) => {
                eprintln!(
                    "{}",
                    json!({"diag_schema": DIAG_SCHEMA, "record": "error", "code": Code::Io.as_str(),
                        "message": format!("cannot open diagnostics file {p}: {e}"), "context": {"path": p}})
                );
                Sink::Stderr
            }
        },
    };
    let _ = STATE.set(Mutex::new(State {
        sink,
        tool: tool.to_string(),
        started: Instant::now(),
        phase: None,
        phases: Vec::new(),
        errors: Vec::new(),
    }));
    phase("setup");
    let rec = start_record(tool, version, &rest);
    with(|s| write(s, rec));
    phase("run");
    rest
}

/// The external tools probed, and how each reports its version.
const TOOLS: [(&str, &str); 5] = [
    ("ffprobe", "-version"),
    ("ffmpeg", "-version"),
    ("exiftool", "-ver"),
    ("yt-dlp", "--version"),
    ("fpcalc", "-version"),
];

/// First line of the tool's version output, or None when it ran but said nothing usable;
/// `Err` when it is not found.
fn tool_version(tool: &str, flag: &str) -> Result<Option<String>, ()> {
    let o = std::process::Command::new(tool)
        .arg(flag)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|_| ())?;
    let text = String::from_utf8_lossy(if o.stdout.is_empty() {
        &o.stderr
    } else {
        &o.stdout
    })
    .lines()
    .next()
    .map(|l| l.trim().to_string());
    Ok(text.filter(|t| !t.is_empty()))
}

fn start_record(tool: &str, version: &str, flags: &[String]) -> Value {
    let layout = crate::base::layout::resolve(tool, &crate::base::layout::Probe::real(tool, None));
    let tools: serde_json::Map<String, Value> = TOOLS
        .iter()
        .filter_map(|(t, flag)| {
            tool_version(t, flag)
                .ok()
                .map(|v| (t.to_string(), json!(v)))
        })
        .collect();
    json!({
        "record": "start",
        "tool": tool,
        "version": version,
        "git_commit": env!("WINDUPS_GIT_COMMIT"),
        "profile": env!("WINDUPS_BUILD_PROFILE"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "paths": {
            "config": layout.config.display().to_string(),
            "data": layout.dir.display().to_string(),
            "db": layout.db.display().to_string(),
        },
        "tools": tools,
        "flags": flags,
    })
}

/// Marks the start of a phase (closing the one before, which writes its `phase` record).
pub fn phase(name: &str) {
    with(|s| {
        close_phase(s);
        s.phase = Some((name.to_string(), Instant::now()));
    });
}

fn close_phase(s: &mut State) {
    if let Some((name, at)) = s.phase.take() {
        let ms = at.elapsed().as_millis();
        s.phases.push((name.clone(), ms));
        write(s, json!({"record": "phase", "name": name, "ms": ms}));
    }
}

/// Records a structured error (written at once, and repeated in the end record).
pub fn error(code: Code, message: &str, context: Value) {
    with(|s| {
        let e = json!({"code": code.as_str(), "message": message, "context": context});
        s.errors.push(e.clone());
        write(
            s,
            json!({"record": "error", "code": code.as_str(), "message": message, "context": context}),
        );
    });
}

/// Records the database a run opened: its schema version at open, the latest this build knows,
/// and whether it needed an upgrade. `upgrading` is false for a read-only open that leaves an
/// older schema as it is, which is also an `E_DB_SCHEMA_OLD` error.
pub fn db(path: &Path, schema: i64, latest: i64, upgrading: bool) {
    if !enabled() {
        return;
    }
    let needs = schema < latest;
    with(|s| {
        write(
            s,
            json!({"record": "db", "path": path.display().to_string(), "schema": schema,
                   "latest": latest, "needs_upgrade": needs}),
        )
    });
    if needs && !upgrading {
        error(
            Code::DbSchemaOld,
            "the catalog is on an older schema than this build",
            json!({"path": path.display().to_string(), "schema": schema, "latest": latest}),
        );
    }
}

/// Writes the end record (with the exit code) and exits. Use in place of `std::process::exit`.
pub fn exit(code: i32) -> ! {
    finish(code);
    std::process::exit(code)
}

fn finish(code: i32) {
    with(|s| {
        close_phase(s);
        if code != 0 && s.errors.is_empty() {
            let e = json!({"code": Code::Failed.as_str(),
                "message": "the run ended with a non-zero exit code", "context": {"exit_code": code}});
            s.errors.push(e.clone());
            write(
                s,
                json!({"record": "error", "code": Code::Failed.as_str(),
                "message": "the run ended with a non-zero exit code", "context": {"exit_code": code}}),
            );
        }
        let phases: Vec<Value> = s
            .phases
            .iter()
            .map(|(n, ms)| json!({"name": n, "ms": ms}))
            .collect();
        let rec = json!({"record": "end", "tool": s.tool, "exit_code": code,
            "ms": s.started.elapsed().as_millis(), "phases": phases, "errors": s.errors});
        write(s, rec);
    });
}

/// Checks a whole `--diagnostics` output: every line is a JSON object with `diag_schema` 1 and a
/// known `record`; it opens with `start` (with every required field) and closes with `end`
/// (with an exit code); errors have `{code, message, context}` with a code from [`Code`].
/// Returns the number of records. For the tests of every windup that has the flag.
pub fn check_lines(text: &str) -> Result<usize, String> {
    let recs: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).map_err(|e| format!("not JSON ({e}): {l}")))
        .collect::<Result<_, _>>()?;
    let kind = |r: &Value| r["record"].as_str().unwrap_or("").to_string();
    for r in &recs {
        if r["diag_schema"] != DIAG_SCHEMA {
            return Err(format!("diag_schema is not {DIAG_SCHEMA}: {r}"));
        }
        if !["start", "phase", "db", "error", "end"].contains(&kind(r).as_str()) {
            return Err(format!("unknown record: {r}"));
        }
    }
    let first = recs.first().ok_or("no records")?;
    if kind(first) != "start" {
        return Err("the first record is not start".into());
    }
    for k in ["tool", "version", "git_commit", "profile", "os", "arch"] {
        if !first[k].is_string() {
            return Err(format!("start lacks {k}"));
        }
    }
    for k in ["config", "data"] {
        if !first["paths"][k].is_string() {
            return Err(format!("start lacks paths.{k}"));
        }
    }
    if !first["tools"].is_object() || !first["flags"].is_array() {
        return Err("start lacks tools or flags".into());
    }
    let last = recs.last().ok_or("no records")?;
    if kind(last) != "end" || !last["exit_code"].is_i64() || !last["ms"].is_u64() {
        return Err("the last record is not an end with exit_code and ms".into());
    }
    if !last["phases"].is_array() || !last["errors"].is_array() {
        return Err("end lacks phases or errors".into());
    }
    for r in recs.iter().filter(|r| kind(r) == "error") {
        let known = Code::ALL
            .iter()
            .any(|c| r["code"].as_str() == Some(c.as_str()));
        if !known || !r["message"].is_string() || r.get("context").is_none() {
            return Err(format!("bad error record: {r}"));
        }
    }
    for r in recs.iter().filter(|r| kind(r) == "db") {
        if !r["schema"].is_i64() || !r["latest"].is_i64() || !r["needs_upgrade"].is_boolean() {
            return Err(format!("bad db record: {r}"));
        }
    }
    Ok(recs.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_is_removed_and_off_means_nothing_changes() {
        let rest = take("t", "1", vec!["a".into(), "--x".into()]);
        assert_eq!(rest, ["a", "--x"]);
        assert!(!enabled());
    }

    #[test]
    fn the_checker_accepts_a_good_run_and_refuses_a_bad_one() {
        let start = r#"{"diag_schema":1,"record":"start","tool":"t","version":"1","git_commit":"unknown","profile":"debug","os":"linux","arch":"x86_64","paths":{"config":"c","data":"d"},"tools":{},"flags":[]}"#;
        let end = r#"{"diag_schema":1,"record":"end","tool":"t","exit_code":0,"ms":3,"phases":[],"errors":[]}"#;
        assert_eq!(check_lines(&format!("{start}\n{end}\n")), Ok(2));
        assert!(check_lines(&format!("{start}\n")).is_err(), "no end");
        assert!(check_lines(&format!("{start}\nplain text\n{end}")).is_err());
        let bad = end.replace("\"diag_schema\":1", "\"diag_schema\":2");
        assert!(check_lines(&format!("{start}\n{bad}")).is_err());
    }

    #[test]
    fn codes_are_stable_unique_strings() {
        let names: std::collections::BTreeSet<_> = Code::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(names.len(), Code::ALL.len());
        assert!(names.iter().all(|n| n.starts_with("E_")));
        assert_eq!(Code::DbSchemaOld.as_str(), "E_DB_SCHEMA_OLD");
    }
}
