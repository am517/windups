//! `suzan [--apply] PATH...` moves every file Daniel holds under the given files or folders into
//! the library; `suzan undo [--run ID] [--apply]` reverses a run from the undo log. Both are dry
//! runs unless `--apply` is given.
use crate::config::Config;
use crate::mover::{self, How};
use crate::{layout, task, undo};
use daniel::entries::{self, Entry};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use windups::base::diag_codes::Code;
use windups::base::diagnostics;

/// Usage line.
pub fn usage() -> &'static str {
    "usage: suzan [--apply] [--dry-run] [--config PATH] [--db PATH] [-j] PATH... | suzan undo [--run ID] [--apply] [--dry-run] [--config PATH] [--db PATH] [-j]"
}

/// Parsed command line.
#[derive(Debug, Default)]
struct Args {
    undo: bool,
    run: Option<String>,
    apply: bool,
    json: bool,
    config: Option<PathBuf>,
    db: Option<PathBuf>,
    paths: Vec<PathBuf>,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut dry = false;
    let mut it = args.iter().peekable();
    if it.peek().is_some_and(|s| *s == "undo") {
        a.undo = true;
        it.next();
    }
    while let Some(s) = it.next() {
        let mut val = |flag: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value\n{}", usage()))
        };
        match s.as_str() {
            "--apply" => a.apply = true,
            "--dry-run" | "-n" => dry = true,
            "-j" | "--json" | "-w" | "--windup" => a.json = true,
            "--config" => a.config = Some(val("--config")?.into()),
            "--db" => a.db = Some(val("--db")?.into()),
            "--run" if a.undo => a.run = Some(val("--run")?),
            f if f.starts_with('-') => return Err(format!("unknown flag: {f}\n{}", usage())),
            p if !a.undo => a.paths.push(PathBuf::from(p)),
            p => return Err(format!("unexpected argument: {p}\n{}", usage())),
        }
    }
    if !a.undo && a.paths.is_empty() {
        return Err(format!("no files or folders given\n{}", usage()));
    }
    a.apply &= !dry;
    Ok(a)
}

/// What happened to one file.
struct Outcome {
    file: PathBuf,
    status: &'static str,
    message: String,
}

fn outcome(file: &Path, status: &'static str, message: String) -> Outcome {
    Outcome {
        file: file.to_path_buf(),
        status,
        message,
    }
}

fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// Runs Suzan; returns what to print and the exit code (0 ok, 1 something failed, 2 usage).
pub fn run(args: &[String]) -> (String, i32) {
    let a = match parse(args) {
        Ok(a) => a,
        Err(e) => {
            diagnostics::error(Code::Usage, &e, json!({}));
            return (format!("suzan: {e}\n"), 2);
        }
    };
    let r = Config::load(a.config.as_deref()).and_then(|cfg| {
        if a.undo {
            undo_run(&a, &cfg)
        } else {
            organize(&a, &cfg)
        }
    });
    r.unwrap_or_else(|e| {
        diagnostics::error(Code::Failed, &e, json!({}));
        (format!("suzan: {e}\n"), 1)
    })
}

/// Opens media.db: read-only for a dry run, read-write to apply. None when it does not exist.
fn open(a: &Args, cfg: &Config) -> Result<(PathBuf, Option<Connection>), String> {
    let db = match &a.db {
        Some(p) => p.clone(),
        None => entries::media_db(&cfg.daniel.media)?,
    };
    let c = if a.apply && db.exists() {
        Some(windups::db::open(&db)?)
    } else {
        daniel::find::open_read_only(&db)?
    };
    Ok((db, c))
}

fn organize(a: &Args, cfg: &Config) -> Result<(String, i32), String> {
    let (db, c) = open(a, cfg)?;
    let Some(c) = c else {
        let m = format!(
            "suzan: no media.db yet ({}); nothing to organize\n",
            db.display()
        );
        return Ok((m, 0));
    };
    diagnostics::phase("read");
    let list = entries::under(&c, &entries::root_forms(&a.paths))?;
    let (root, ro, log) = (cfg.root(), cfg.read_only(), cfg.undo_log());
    let tasks = if a.apply && !list.is_empty() {
        Some(daniel::tasks::open(&cfg.tasks_db()?)?)
    } else {
        None
    };
    let run = undo::new_run();
    diagnostics::phase(if a.apply { "move" } else { "plan" });
    let mut planned: HashSet<PathBuf> = HashSet::new();
    let mut outcomes = Vec::with_capacity(list.len());
    for e in &list {
        let to = layout::target(e, &cfg.layout, &root);
        let o = match check(&c, e, to.as_deref(), &ro, &planned) {
            Err(o) => o,
            Ok(to) => {
                planned.insert(to.clone());
                match &tasks {
                    None => outcome(&e.path, "would move", format!("to {}", to.display())),
                    Some(t) => apply_one(&c, t, e, &to, &log, &run),
                }
            }
        };
        outcomes.push(o);
    }
    let mut head = String::new();
    if list.is_empty() {
        head.push_str(
            "suzan: Daniel has nothing recorded under those paths; run jack on them first\n",
        );
    }
    let tail = |n: Count| {
        if a.apply {
            let mut s = format!(
                "suzan: {} moved, {} partly, {} skipped, {} failed\n",
                n("moved"),
                n("partly"),
                n("skipped"),
                n("failed")
            );
            if n("moved") + n("partly") > 0 {
                s.push_str(&format!(
                    "undo log: {} (run {run}; suzan undo --apply reverses it)\n",
                    log.display()
                ));
            }
            s
        } else {
            format!(
                "suzan (dry run): {} would move into {}, {} skipped; nothing was changed (use --apply to move)\n",
                n("would move"),
                root.display(),
                n("skipped")
            )
        }
    };
    Ok(report(a.json, head, &outcomes, &tail))
}

/// Why a file is not moved (an outcome), or where it goes.
fn check(
    c: &Connection,
    e: &Entry,
    to: Option<&Path>,
    ro: &[PathBuf],
    planned: &HashSet<PathBuf>,
) -> Result<PathBuf, Outcome> {
    let skip = |m: String| Err(outcome(&e.path, "skipped", m));
    let Some(to) = to else {
        return skip(
            "left in place (not identified yet, and [layout] unidentified is empty)".into(),
        );
    };
    if entries::within(&e.path, ro) || entries::within(to, ro) {
        return skip(
            "in a read-only folder ([safety] read_only); I never move files there or from there"
                .into(),
        );
    }
    if to == e.path {
        return skip("already in place".into());
    }
    if !e.path.exists() {
        return Err(outcome(&e.path, "failed", "the file is missing".into()));
    }
    if exists(to) {
        return skip(mover::refusal(to));
    }
    if planned.contains(to) {
        return skip(format!(
            "another file in this run goes to {} first",
            to.display()
        ));
    }
    match entries::path_taken(c, to) {
        Ok(true) => skip(format!(
            "Daniel already has a file recorded at {}",
            to.display()
        )),
        Ok(false) => Ok(to.to_path_buf()),
        Err(m) => Err(outcome(&e.path, "failed", m)),
    }
}

/// Moves one file under an open Suzan task, updates Daniel's record and logs the move.
fn apply_one(
    c: &Connection,
    t: &Connection,
    e: &Entry,
    to: &Path,
    log: &Path,
    run: &str,
) -> Outcome {
    let action = format!("move {} -> {}", e.path.display(), to.display());
    let id = match task::begin(t, e, &action) {
        Ok(id) => id,
        Err(m) => return outcome(&e.path, "skipped", m),
    };
    let how = match mover::move_file(&e.path, to) {
        Ok(h) => h,
        Err(m) => {
            task::failed(t, id, &m);
            return outcome(&e.path, "failed", m);
        }
    };
    if let Err(m) = entries::set_path(c, e.file_id, to) {
        let back = match how {
            How::CopiedKeptOriginal(_) => std::fs::remove_file(to).map_err(|x| x.to_string()),
            _ => mover::move_file(to, &e.path).map(|_| ()),
        };
        let msg = match back {
            Ok(()) => format!(
                "I moved it, but Daniel's record didn't update because {m}, so I put it back"
            ),
            Err(b) => format!(
                "I moved it to {}, but Daniel's record didn't update because {m}, and putting it back didn't work because {b}",
                to.display()
            ),
        };
        task::failed(t, id, &msg);
        return outcome(&e.path, "failed", msg);
    }
    let mut problems = Vec::new();
    if let How::CopiedKeptOriginal(why) = &how {
        problems.push(format!("removing the original didn't work because {why}"));
    }
    let line = undo::Line {
        v: 1,
        op: "move".into(),
        run: run.into(),
        of: None,
        at: undo::now(),
        file_id: e.file_id,
        from: e.path.clone(),
        to: to.to_path_buf(),
    };
    if let Err(m) = undo::append(log, &line) {
        problems.push(format!("the undo log didn't save because {m}"));
    }
    if let Err(m) = task::done(t, id, &action) {
        problems.push(format!("settling the task didn't work because {m}"));
    }
    if problems.is_empty() {
        outcome(&e.path, "moved", format!("to {}", to.display()))
    } else {
        let m = format!(
            "I moved it to {}, but {}.",
            to.display(),
            problems.join(", and ")
        );
        outcome(&e.path, "partly", m)
    }
}

fn undo_run(a: &Args, cfg: &Config) -> Result<(String, i32), String> {
    let log = cfg.undo_log();
    let lines = undo::read(&log)?;
    let run = match &a.run {
        Some(r) => r.clone(),
        None => match undo::last_open_run(&lines) {
            Some(r) => r,
            None => return Ok((format!("suzan: nothing to undo in {}\n", log.display()), 0)),
        },
    };
    let moves = undo::moves_of(&lines, &run);
    if moves.is_empty() {
        return Err(format!("no moves for run {run} in {}", log.display()));
    }
    let (_, c) = open(a, cfg)?;
    let me = undo::new_run();
    diagnostics::phase(if a.apply { "undo" } else { "plan" });
    let mut outcomes = Vec::with_capacity(moves.len());
    for m in moves {
        let o = if !exists(&m.to) && exists(&m.from) {
            outcome(
                &m.to,
                "skipped",
                format!("already back at {}", m.from.display()),
            )
        } else if !exists(&m.to) {
            outcome(&m.to, "failed", "it is no longer there".into())
        } else if exists(&m.from) {
            outcome(&m.to, "skipped", mover::refusal(&m.from))
        } else if !a.apply {
            outcome(&m.to, "would move back", format!("to {}", m.from.display()))
        } else {
            back_one(c.as_ref(), m, &log, &me, &run)
        };
        outcomes.push(o);
    }
    let tail = |n: Count| {
        if a.apply {
            format!(
                "suzan undo (run {run}): {} moved back, {} partly, {} skipped, {} failed\n",
                n("moved back"),
                n("partly"),
                n("skipped"),
                n("failed")
            )
        } else {
            format!(
                "suzan undo (dry run, run {run}): {} would move back, {} skipped; nothing was changed (use --apply)\n",
                n("would move back"),
                n("skipped")
            )
        }
    };
    Ok(report(a.json, String::new(), &outcomes, &tail))
}

/// Moves one logged file back and records it.
fn back_one(c: Option<&Connection>, m: &undo::Line, log: &Path, me: &str, of: &str) -> Outcome {
    let how = match mover::move_file(&m.to, &m.from) {
        Ok(h) => h,
        Err(x) => return outcome(&m.to, "failed", x),
    };
    let mut problems = Vec::new();
    if let How::CopiedKeptOriginal(why) = &how {
        problems.push(format!(
            "removing the library copy didn't work because {why}"
        ));
    }
    if let Some(c) = c
        && let Err(x) = entries::set_path(c, m.file_id, &m.from)
    {
        problems.push(format!("Daniel's record didn't update because {x}"));
    }
    let line = undo::Line {
        op: "undo".into(),
        run: me.into(),
        of: Some(of.into()),
        at: undo::now(),
        ..m.clone()
    };
    if let Err(x) = undo::append(log, &line) {
        problems.push(format!("the undo log didn't save because {x}"));
    }
    if problems.is_empty() {
        outcome(&m.to, "moved back", format!("to {}", m.from.display()))
    } else {
        let msg = format!(
            "I moved it back to {}, but {}.",
            m.from.display(),
            problems.join(", and ")
        );
        outcome(&m.to, "partly", msg)
    }
}

/// Counts outcomes by status (for the summary line).
type Count<'a> = &'a dyn Fn(&str) -> usize;

/// Prints the outcomes (or JSON), then the summary from `tail`; exit 1 when any failed.
fn report(
    as_json: bool,
    head: String,
    outcomes: &[Outcome],
    tail: &dyn Fn(Count) -> String,
) -> (String, i32) {
    let n = |s: &str| outcomes.iter().filter(|o| o.status == s).count();
    let failed = n("failed");
    if as_json {
        let items: Vec<Value> = outcomes
            .iter()
            .map(|o| json!({"file": o.file.display().to_string(), "status": o.status, "message": o.message}))
            .collect();
        return (
            windups::base::flags::result_json(failed == 0, &items) + "\n",
            i32::from(failed > 0),
        );
    }
    let mut out = head;
    for o in outcomes {
        out.push_str(&format!(
            "{}\n    {}: {}\n",
            o.file.display(),
            o.status,
            o.message
        ));
    }
    out.push_str(&tail(&n));
    (out, i32::from(failed > 0))
}
