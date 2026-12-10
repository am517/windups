//! `tammy ingest PATH...`: Jack identifies and catalogs the files (and syncs them to Daniel),
//! Lauren writes tags and art from Daniel's records, Suzan moves the files into the library.
//!
//! Modes:
//! - default (preview): Jack catalogs for real (he never changes a media file); Lauren and Suzan
//!   only say what they would do.
//! - `--apply`: Lauren writes and Suzan moves.
//! - `--dry-run`: nothing is written anywhere, Jack included, so Lauren and Suzan only see files
//!   Daniel already had.
use crate::config::{Config, Step};
use crate::steps::{Ran, Runner, StartError};
use serde_json::json;
use windups::base::diag_codes::Code;
use windups::base::diagnostics;

/// Jack's line when he has nowhere to sync (Daniel then never hears of the files).
pub const NO_SYNC: &str = "no sync target configured";

/// How an ingest runs.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Lauren writes and Suzan moves.
    pub apply: bool,
    /// Nothing is written anywhere.
    pub dry_run: bool,
    /// The `--diagnostics[=PATH]` argument to pass on, when Tammy got one.
    pub diagnostics: Option<String>,
    /// The files and folders to ingest.
    pub paths: Vec<String>,
}

/// One step's result, for the closing sentence.
struct Done {
    name: &'static str,
    code: i32,
}

/// Runs the ingest; returns Tammy's own closing lines and the exit code.
pub fn ingest(cfg: &Config, o: &Options, r: &mut dyn Runner) -> (String, i32) {
    let mut out = String::new();
    let mut done: Vec<Done> = Vec::new();
    for (name, step) in [
        ("jack", &cfg.jack),
        ("lauren", &cfg.lauren),
        ("suzan", &cfg.suzan),
    ] {
        diagnostics::phase(name);
        let args = args_for(name, o);
        let ran = match r.run(name, step, &args, name == "jack") {
            Ok(ran) => ran,
            Err(e) => return (stop(&mut out, name, step, e, &done), 1),
        };
        if name == "jack"
            && let Some(m) = jack_stops(&ran, o)
        {
            diagnostics::error(Code::ConfigMissing, &m, json!({"step": "jack"}));
            out.push_str(&format!("tammy: {m}\n"));
            return (out, 1);
        }
        done.push(Done {
            name,
            code: ran.code,
        });
    }
    out.push_str(&closing(&done, o));
    let code = i32::from(done.iter().any(|d| d.code != 0));
    (out, code)
}

/// The arguments Tammy passes to one step (after the step's own configured ones).
pub fn args_for(name: &str, o: &Options) -> Vec<String> {
    let mut a: Vec<String> = o.diagnostics.iter().cloned().collect();
    if o.dry_run {
        a.push("--dry-run".into());
    } else if o.apply && name != "jack" {
        a.push("--apply".into());
    }
    a.extend(o.paths.iter().cloned());
    a
}

/// Jack exited with a usage or config error, or kept his records to himself.
fn jack_stops(ran: &Ran, o: &Options) -> Option<String> {
    if ran.code >= 2 {
        return Some(format!(
            "I stopped: jack could not run (exit {}), so there is nothing new for Lauren and Suzan",
            ran.code
        ));
    }
    (!o.dry_run && ran.stdout.contains(NO_SYNC)).then(|| {
        "I stopped: Jack identified the files but has no sync target, so Daniel never got them. Add this to Jack's config (jack status shows where it is), then run me again:\n[relationships]\ndatabase = \"daniel\"".to_string()
    })
}

fn stop(out: &mut String, name: &str, step: &Step, e: StartError, done: &[Done]) -> String {
    let m = match e {
        StartError::Missing(c) => {
            let m = format!(
                "I couldn't run {name}: {c} was not found (install it beside me or on PATH, or set [{name}] command in my config)"
            );
            diagnostics::error(
                Code::ToolMissing,
                &m,
                json!({"step": name, "command": step.command}),
            );
            m
        }
        StartError::Failed(why) => {
            let m = format!("I couldn't run {name}: {why}");
            diagnostics::error(Code::Io, &m, json!({"step": name}));
            m
        }
    };
    let ran: Vec<&str> = done.iter().map(|d| d.name).collect();
    if ran.is_empty() {
        out.push_str(&format!("tammy: {m}\n"));
    } else {
        out.push_str(&format!("tammy: I ran {}, but {m}\n", ran.join(" and ")));
    }
    std::mem::take(out)
}

/// "I ran jack, lauren and suzan." or "... but lauren didn't finish cleanly because ..."
fn closing(done: &[Done], o: &Options) -> String {
    let names: Vec<&str> = done.iter().map(|d| d.name).collect();
    let list = match names.as_slice() {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        [one] => (*one).to_string(),
        _ => String::new(),
    };
    let bad: Vec<String> = done
        .iter()
        .filter(|d| d.code != 0)
        .map(|d| {
            format!(
                "{} didn't finish cleanly because it exited with {} (its lines above say why)",
                d.name, d.code
            )
        })
        .collect();
    let mode = if o.dry_run {
        "dry run: nothing was written anywhere"
    } else if o.apply {
        "applied: tags written and files moved where they could be"
    } else {
        "preview: Jack cataloged; Lauren and Suzan changed nothing (add --apply to write tags and move files)"
    };
    if bad.is_empty() {
        format!("tammy: I ran {list} ({mode}).\n")
    } else {
        format!(
            "tammy: I ran {list} ({mode}), but {}.\n",
            bad.join(", and ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_pass_the_right_flags() {
        let mut o = Options {
            paths: vec!["<folder>".into()],
            diagnostics: Some("--diagnostics=/tmp/d.jsonl".into()),
            ..Options::default()
        };
        assert_eq!(
            args_for("jack", &o),
            vec!["--diagnostics=/tmp/d.jsonl", "<folder>"]
        );
        assert_eq!(
            args_for("lauren", &o),
            vec!["--diagnostics=/tmp/d.jsonl", "<folder>"]
        );
        o.apply = true;
        assert_eq!(
            args_for("jack", &o),
            vec!["--diagnostics=/tmp/d.jsonl", "<folder>"]
        );
        assert_eq!(
            args_for("suzan", &o),
            vec!["--diagnostics=/tmp/d.jsonl", "--apply", "<folder>"]
        );
        o.dry_run = true;
        assert_eq!(
            args_for("suzan", &o),
            vec!["--diagnostics=/tmp/d.jsonl", "--dry-run", "<folder>"]
        );
    }

    #[test]
    fn a_jack_without_a_sync_target_stops_the_run() {
        let ran = Ran {
            code: 0,
            stdout: format!("archive: 1 record(s); {NO_SYNC} (start ...)\n"),
        };
        assert!(
            jack_stops(&ran, &Options::default())
                .unwrap()
                .contains("database = \"daniel\"")
        );
        let dry = Options {
            dry_run: true,
            ..Options::default()
        };
        assert!(jack_stops(&ran, &dry).is_none());
    }
}
