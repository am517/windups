//! `sally [--apply] PATH...` sorts every file Daniel holds under the given files or folders by her
//! rules (first match wins; no match goes to the fallback). `sally undo [--run ID] [--apply]`
//! reverses a run from the undo log. `sally fallback [TEMPLATE] [--unsorted DIR]` shows or sets
//! the fallback; `sally rules` lists the rules. Moves are dry runs unless `--apply` is given.
use crate::config::Config;
use crate::mover::{self, How};
use crate::rules::{self, Fallback, Rule};
use crate::rules_edit;
use crate::undo;
use daniel::entries::{self, Entry};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use windups::base::diag_codes::Code;
use windups::base::diagnostics;

/// Usage line.
pub fn usage() -> &'static str {
    "usage: sally [--apply] [--dry-run] [--config PATH] [--db PATH] [-j] PATH... | sally undo [--run ID] [--apply] | sally fallback [TEMPLATE] [--unsorted DIR] | sally rules [edit [--editor CMD] | test FILE]"
}

#[derive(Debug, Default, PartialEq)]
enum Cmd {
    #[default]
    Sort,
    Undo,
    Fallback,
    Rules,
}

/// Parsed command line.
#[derive(Debug, Default)]
struct Args {
    cmd: Cmd,
    run: Option<String>,
    unsorted: Option<String>,
    editor: Option<String>,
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
    a.cmd = match it.peek().map(|s| s.as_str()) {
        Some("undo") => Cmd::Undo,
        Some("fallback") => Cmd::Fallback,
        Some("rules") => Cmd::Rules,
        _ => Cmd::Sort,
    };
    if a.cmd != Cmd::Sort {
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
            "--run" if a.cmd == Cmd::Undo => a.run = Some(val("--run")?),
            "--editor" if a.cmd == Cmd::Rules => a.editor = Some(val("--editor")?),
            "--unsorted" if a.cmd == Cmd::Fallback => a.unsorted = Some(val("--unsorted")?),
            f if f.starts_with('-') => return Err(format!("unknown flag: {f}\n{}", usage())),
            p if matches!(a.cmd, Cmd::Sort | Cmd::Fallback | Cmd::Rules) => {
                a.paths.push(PathBuf::from(p))
            }
            p => return Err(format!("unexpected argument: {p}\n{}", usage())),
        }
    }
    if a.cmd == Cmd::Sort && a.paths.is_empty() {
        return Err(format!("no files or folders given\n{}", usage()));
    }
    if a.cmd == Cmd::Fallback && a.paths.len() > 1 {
        return Err(format!(
            "fallback takes one template (quote it)\n{}",
            usage()
        ));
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

/// Runs Sally; returns what to print and the exit code (0 ok, 1 something failed, 2 usage).
pub fn run(args: &[String]) -> (String, i32) {
    let a = match parse(args) {
        Ok(a) => a,
        Err(e) => {
            diagnostics::error(Code::Usage, &e, json!({}));
            return (format!("sally: {e}\n"), 2);
        }
    };
    let r = Config::load(a.config.as_deref()).and_then(|cfg| match a.cmd {
        Cmd::Sort => sort(&a, &cfg),
        Cmd::Undo => undo_run(&a, &cfg),
        Cmd::Fallback => fallback_cmd(&a, &cfg),
        Cmd::Rules => match a.paths.first().and_then(|p| p.to_str()) {
            None => rules_cmd(&cfg),
            Some("edit") if a.paths.len() == 1 => rules_edit_cmd(&a, &cfg),
            Some("test") if a.paths.len() == 2 => rules_test(&a, &cfg),
            _ => Err(format!("rules takes edit or test FILE\n{}", usage())),
        },
    });
    r.unwrap_or_else(|e| {
        diagnostics::error(Code::Failed, &e, json!({}));
        (format!("sally: {e}\n"), 1)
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

/// Asks one question on the terminal; the answer, or `suggest` when it is left empty.
fn ask(question: &str, suggest: &str) -> Result<String, String> {
    eprint!("{question}\n  [{suggest}] ");
    std::io::stderr().flush().ok();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let t = line.trim();
    Ok(if t.is_empty() {
        suggest.to_string()
    } else {
        t.to_string()
    })
}

/// The stored fallback; on first run in a terminal Sally asks for it, otherwise she refuses.
fn ensure_fallback(rdb: &Connection, cfg: &Config) -> Result<Fallback, String> {
    if let Some(f) = rules::fallback(rdb)? {
        return Ok(f);
    }
    let suggest = &cfg.rules.suggest_fallback;
    let unsorted = rules::unsorted_beside(suggest, &cfg.rules.suggest_unsorted);
    if !(std::io::stdin().is_terminal() && std::io::stderr().is_terminal()) {
        return Err(rules::refusal(suggest, &unsorted));
    }
    let template = ask(
        "Where should files go that match none of my rules?",
        suggest,
    )?;
    let unsorted = ask(
        "And files whose year is needed but unknown?",
        &rules::unsorted_beside(&template, &cfg.rules.suggest_unsorted),
    )?;
    let f = Fallback { template, unsorted };
    rules::set_fallback(rdb, &f)?;
    Ok(f)
}

fn fallback_cmd(a: &Args, cfg: &Config) -> Result<(String, i32), String> {
    let rdb = rules::open(&cfg.rules_db())?;
    if let Some(t) = a.paths.first() {
        let template = t.to_string_lossy().into_owned();
        let unsorted = a
            .unsorted
            .clone()
            .unwrap_or_else(|| rules::unsorted_beside(&template, &cfg.rules.suggest_unsorted));
        rules::set_fallback(&rdb, &Fallback { template, unsorted })?;
    }
    Ok(match rules::fallback(&rdb)? {
        Some(f) => (
            format!("fallback: {}\nunsorted: {}\n", f.template, f.unsorted),
            0,
        ),
        None => (
            "sally: no fallback is set yet (sally fallback TEMPLATE sets one)\n".into(),
            0,
        ),
    })
}

fn rules_cmd(cfg: &Config) -> Result<(String, i32), String> {
    let rdb = rules::open(&cfg.rules_db())?;
    let list = rules::load(&rdb)?;
    if list.is_empty() {
        return Ok((
            "sally: no rules yet; every file goes to the fallback\n".into(),
            0,
        ));
    }
    let any = |o: &Option<String>| {
        o.clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "any".into())
    };
    let mut out = String::new();
    for r in &list {
        out.push_str(&format!(
            "{}. {} kind={} ext={} name={} -> {}\n",
            r.position,
            if r.name.is_empty() {
                "(unnamed)"
            } else {
                &r.name
            },
            any(&r.kind),
            any(&r.ext),
            any(&r.name_glob),
            r.destination
        ));
    }
    Ok((out, 0))
}

fn sort(a: &Args, cfg: &Config) -> Result<(String, i32), String> {
    let (db, c) = open(a, cfg)?;
    let Some(c) = c else {
        return Ok((
            format!(
                "sally: no media.db yet ({}); nothing to sort\n",
                db.display()
            ),
            0,
        ));
    };
    diagnostics::phase("read");
    let list = entries::under(&c, &entries::root_forms(&a.paths))?;
    if list.is_empty() {
        return Ok(("sally: Daniel has nothing recorded under those paths; register them with suzan add first\n".into(), 0));
    }
    let rdb = rules::open(&cfg.rules_db())?;
    let rule_list: Vec<Rule> = rules::load(&rdb)?;
    let fb = ensure_fallback(&rdb, cfg)?;
    let (ro, log) = (cfg.read_only(), cfg.undo_log());
    let run = undo::new_run();
    diagnostics::phase(if a.apply { "move" } else { "plan" });
    let mut planned: HashSet<PathBuf> = HashSet::new();
    let mut outcomes = Vec::with_capacity(list.len());
    for e in &list {
        let (to, why) = rules::destination(&rule_list, &fb, e);
        let o = match check(&c, e, &to, &ro, &planned) {
            Err(o) => o,
            Ok(()) => {
                planned.insert(to.clone());
                if a.apply {
                    apply_one(&c, e, &to, &why, &log, &run, cfg)
                } else {
                    outcome(
                        &e.path,
                        "would move",
                        format!("to {} ({why})", to.display()),
                    )
                }
            }
        };
        outcomes.push(o);
    }
    let tail = |n: Count| {
        if a.apply {
            let mut s = format!(
                "sally: {} moved, {} partly, {} skipped, {} failed\n",
                n("moved"),
                n("partly"),
                n("skipped"),
                n("failed")
            );
            if n("moved") + n("partly") > 0 {
                s.push_str(&format!(
                    "undo log: {} (run {run}; sally undo --apply reverses it)\n",
                    log.display()
                ));
            }
            s
        } else {
            format!(
                "sally (dry run): {} would move, {} skipped; nothing was changed (use --apply to move)\n",
                n("would move"),
                n("skipped")
            )
        }
    };
    Ok(report(a.json, String::new(), &outcomes, &tail))
}

/// Why a file is not moved (an outcome), or `Ok` when it can go to `to`.
fn check(
    c: &Connection,
    e: &Entry,
    to: &Path,
    ro: &[PathBuf],
    planned: &HashSet<PathBuf>,
) -> Result<(), Outcome> {
    let skip = |m: String| Err(outcome(&e.path, "skipped", m));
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
        Ok(false) => Ok(()),
        Err(m) => Err(outcome(&e.path, "failed", m)),
    }
}

/// Moves one file, updates Daniel's record and logs the move.
fn apply_one(
    c: &Connection,
    e: &Entry,
    to: &Path,
    why: &str,
    log: &Path,
    run: &str,
    cfg: &Config,
) -> Outcome {
    let wait = std::time::Duration::from_secs(cfg.safety.lock_wait_secs);
    let stale = std::time::Duration::from_secs(cfg.safety.lock_stale_secs);
    let _lock = match windups::base::filelock::acquire(&e.path, "sally", wait, stale) {
        Ok(l) => l,
        Err(m) => return outcome(&e.path, "skipped", m),
    };
    let how = match mover::move_file(&e.path, to) {
        Ok(h) => h,
        Err(m) => return outcome(&e.path, "failed", m),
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
        return outcome(&e.path, "failed", msg);
    }
    let mut problems = Vec::new();
    if let How::CopiedKeptOriginal(w) = &how {
        problems.push(format!("removing the original didn't work because {w}"));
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
    if problems.is_empty() {
        outcome(&e.path, "moved", format!("to {} ({why})", to.display()))
    } else {
        outcome(
            &e.path,
            "partly",
            format!(
                "I moved it to {}, but {}.",
                to.display(),
                problems.join(", and ")
            ),
        )
    }
}

fn undo_run(a: &Args, cfg: &Config) -> Result<(String, i32), String> {
    let log = cfg.undo_log();
    let lines = undo::read(&log)?;
    let run = match &a.run {
        Some(r) => r.clone(),
        None => match undo::last_open_run(&lines) {
            Some(r) => r,
            None => return Ok((format!("sally: nothing to undo in {}\n", log.display()), 0)),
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
                "sally undo (run {run}): {} moved back, {} partly, {} skipped, {} failed\n",
                n("moved back"),
                n("partly"),
                n("skipped"),
                n("failed")
            )
        } else {
            format!(
                "sally undo (dry run, run {run}): {} would move back, {} skipped; nothing was changed (use --apply)\n",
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

/// `sally rules edit`: edit the rules as TOML in the editor, store them only if valid.
fn rules_edit_cmd(a: &Args, cfg: &Config) -> Result<(String, i32), String> {
    let mut rdb = rules::open(&cfg.rules_db())?;
    let current = rules::load(&rdb)?;
    let editor = a.editor.clone().unwrap_or_else(rules_edit::editor);
    let tmp = std::env::temp_dir().join(format!("sally-rules-{}.toml", std::process::id()));
    let interactive = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    let ended = rules_edit::session(
        &mut rdb,
        &current,
        &mut |text| {
            std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
            rules_edit::run_editor(&editor, &tmp)?;
            std::fs::read_to_string(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))
        },
        &mut |problems| {
            eprintln!("sally: those rules were not saved:");
            for p in problems {
                eprintln!("  {p}");
            }
            interactive
                && ask("Edit again? (y/n)", "y").is_ok_and(|r| r.to_lowercase().starts_with('y'))
        },
    );
    let kept = tmp.exists();
    let ended = ended?;
    Ok(match ended {
        rules_edit::Ended::Unchanged => {
            let _ = std::fs::remove_file(&tmp);
            ("sally: no changes; the rules stay as they were\n".into(), 0)
        }
        rules_edit::Ended::Saved(n) => {
            let _ = std::fs::remove_file(&tmp);
            (
                format!("sally: saved {n} rule{}\n", if n == 1 { "" } else { "s" }),
                0,
            )
        }
        rules_edit::Ended::Abandoned(problems, _) => (
            format!(
                "sally: nothing was saved ({} problem{}); your edited text is kept at {}\n",
                problems.len(),
                if problems.len() == 1 { "" } else { "s" },
                if kept {
                    tmp.display().to_string()
                } else {
                    "(gone)".into()
                }
            ),
            1,
        ),
    })
}

/// `sally rules test FILE`: which rule matches and where the file would go; nothing is moved.
fn rules_test(a: &Args, cfg: &Config) -> Result<(String, i32), String> {
    let file = daniel::queue::absolute(&a.paths[1]);
    let rdb = rules::open(&cfg.rules_db())?;
    let list = rules::load(&rdb)?;
    let (_, media) = open(a, cfg)?;
    let record = match media {
        Some(c) => entries::under(&c, std::slice::from_ref(&file))?
            .into_iter()
            .find(|e| e.path == file),
        None => None,
    };
    let known = match &record {
        Some(e) if e.resolved() => format!(
            "{} \"{}\"{}",
            e.kind,
            e.title,
            e.year.map(|y| format!(" ({y})")).unwrap_or_default()
        ),
        Some(_) => "recorded by Daniel but not identified yet".to_string(),
        None => "not recorded by Daniel; treated as not identified".to_string(),
    };
    let entry = record.unwrap_or_else(|| Entry {
        path: file.clone(),
        ..Entry::default()
    });
    let fb = rules::fallback(&rdb)?;
    if fb.is_none() && rules::first_match(&list, &entry).is_none() {
        return Err(rules::refusal(
            &cfg.rules.suggest_fallback,
            &rules::unsorted_beside(&cfg.rules.suggest_fallback, &cfg.rules.suggest_unsorted),
        ));
    }
    let note = if fb.is_none() {
        " (no fallback is set yet)"
    } else {
        ""
    };
    let fb = fb.unwrap_or(Fallback {
        template: "/".into(),
        unsorted: "/Unsorted".into(),
    });
    let (to, why) = rules::destination(&list, &fb, &entry);
    Ok((
        format!(
            "{}\n    Daniel: {known}\n    decided by: {why}{note}\n    would go to: {}\n    nothing was moved\n",
            file.display(),
            to.display()
        ),
        0,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn files_move_only_with_apply_and_undo_puts_them_back() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let db = root.join("media.db");
        let input = root.join("in/a.mp4");
        std::fs::create_dir_all(input.parent().unwrap()).unwrap();
        std::fs::write(&input, b"x").unwrap();
        let c = windups::db::open(&db).unwrap();
        c.execute(
            "INSERT INTO files(path) VALUES (?1)",
            [input.to_string_lossy()],
        )
        .unwrap();
        let cfg = root.join("sally.toml");
        std::fs::write(
            &cfg,
            format!(
                "[rules]\ndatabase = \"{}\"\n[undo]\nlog = \"{}\"\n",
                root.join("sally.db").display(),
                root.join("undo.jsonl").display()
            ),
        )
        .unwrap();
        let (cfg, db, inp) = (
            cfg.to_string_lossy().into_owned(),
            db.to_string_lossy().into_owned(),
            input.to_string_lossy().into_owned(),
        );

        let (out, code) = run(&s(&["--config", &cfg, "--db", &db, &inp]));
        assert_eq!(code, 1, "{out}");
        assert!(
            out.contains("no fallback location is set") && out.contains("sally fallback"),
            "{out}"
        );

        let template = format!("{}/lib/{{century}}/{{decade}}/{{year}}", root.display());
        let (out, code) = run(&s(&["fallback", &template, "--config", &cfg]));
        assert_eq!(code, 0, "{out}");
        assert!(
            out.contains(&format!("unsorted: {}/lib/Unsorted", root.display())),
            "{out}"
        );

        let (out, code) = run(&s(&["--config", &cfg, "--db", &db, &inp]));
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("would move") && input.exists(), "{out}");

        let (out, code) = run(&s(&["--apply", "--config", &cfg, "--db", &db, &inp]));
        assert_eq!(code, 0, "{out}");
        let landed = root.join("lib/Unsorted/a.mp4");
        assert!(landed.exists() && !input.exists(), "{out}");
        let path: String = c
            .query_row("SELECT path FROM files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(Path::new(&path), landed);

        let (out, code) = run(&s(&["undo", "--apply", "--config", &cfg, "--db", &db]));
        assert_eq!(code, 0, "{out}");
        assert!(input.exists() && !landed.exists(), "{out}");
    }

    #[test]
    fn rules_edit_validates_and_rules_test_shows_the_match_without_moving() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let cfg = root.join("sally.toml");
        std::fs::write(
            &cfg,
            format!(
                "[rules]\ndatabase = \"{}\"\n",
                root.join("sally.db").display()
            ),
        )
        .unwrap();
        let cfg = cfg.to_string_lossy().into_owned();
        let good = root.join("good.toml");
        let lib = root.join("lib");
        std::fs::write(
            &good,
            format!(
                "[[rule]]\nname = \"clips\"\next = \"mp4\"\ndestination = \"{}/Clips\"\n",
                lib.display()
            ),
        )
        .unwrap();
        let bad = root.join("bad.toml");
        std::fs::write(&bad, "[[rule]]\ndestination = \"relative\"\n").unwrap();

        let (out, code) = run(&s(&[
            "rules",
            "edit",
            "--editor",
            &format!("cp {}", bad.display()),
            "--config",
            &cfg,
        ]));
        assert_eq!(code, 1, "{out}");
        assert!(out.contains("nothing was saved"), "{out}");
        assert!(
            run(&s(&["rules", "--config", &cfg]))
                .0
                .contains("no rules yet")
        );

        let (out, code) = run(&s(&[
            "rules",
            "edit",
            "--editor",
            &format!("cp {}", good.display()),
            "--config",
            &cfg,
        ]));
        assert_eq!((code, out.as_str()), (0, "sally: saved 1 rule\n"));
        assert!(run(&s(&["rules", "--config", &cfg])).0.contains("1. clips"));
        let (out, _) = run(&s(&["rules", "edit", "--editor", "true", "--config", &cfg]));
        assert!(out.contains("no changes"), "{out}");

        let file = root.join("in/Clip.mp4");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"x").unwrap();
        let (out, code) = run(&s(&[
            "rules",
            "test",
            &file.to_string_lossy(),
            "--config",
            &cfg,
            "--db",
            &root.join("media.db").to_string_lossy(),
        ]));
        assert_eq!(code, 0, "{out}");
        assert!(
            out.contains("rule 1 (clips)")
                && out.contains(&format!("{}/Clips/Clip.mp4", lib.display())),
            "{out}"
        );
        assert!(file.exists(), "nothing moved");
        let other = root.join("in/x.avi");
        let (out, code) = run(&s(&[
            "rules",
            "test",
            &other.to_string_lossy(),
            "--config",
            &cfg,
            "--db",
            &root.join("media.db").to_string_lossy(),
        ]));
        assert_eq!(code, 1);
        assert!(out.contains("no fallback location is set"), "{out}");
    }
}
