//! `walter run`: Walter watches Daniel's tasks queue and runs the windups whose tasks are ready
//! (pending, not started, blocker done), at most `[run] concurrency` at a time, reporting each
//! result back to Daniel, who routes what comes next. `--once` drains the queue and exits;
//! without it Walter looks again every `[run] poll_secs`. `--dry-run` only lists what is ready.
use crate::config::{Config, Run};
use daniel::config::DatesCfg;
use daniel::tasks::{self, Task};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What one task's run came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    /// The task.
    pub task: i64,
    /// Who ran.
    pub windup: String,
    /// The command line (or why there was none).
    pub command: String,
    /// Whether it succeeded.
    pub ok: bool,
    /// Its last output line, or the failure.
    pub note: String,
}

/// Fills a command template for a task: `{path}` (the file), `{task}`, `{file_id}`.
pub fn command_for(template: &[String], t: &Task, path: &Path) -> Vec<String> {
    template
        .iter()
        .map(|a| {
            a.replace("{path}", &path.to_string_lossy())
                .replace("{task}", &t.id.to_string())
                .replace("{file_id}", &t.record_id.unwrap_or_default().to_string())
        })
        .collect()
}

fn path_of(media: &Connection, t: &Task) -> Option<PathBuf> {
    if t.catalog.as_deref() != Some(daniel::routing::ENTRY) {
        return None;
    }
    media
        .query_row(
            "SELECT path FROM files WHERE id = ?1",
            [t.record_id?],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .map(PathBuf::from)
}

/// The last non-empty line of some output, trimmed to a sensible length.
fn last_line(s: &str) -> String {
    let l = s
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    l.chars().take(300).collect()
}

/// The last `n` non-empty lines of some output, joined, so a failure keeps its reason and its fix.
fn tail(s: &str, n: usize) -> String {
    let mut lines: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let keep = lines.split_off(lines.len().saturating_sub(n));
    keep.join(" | ").chars().take(1000).collect()
}

fn exec(cmd: &[String]) -> (bool, String) {
    let Some((prog, rest)) = cmd.split_first() else {
        return (false, "empty command".into());
    };
    match Command::new(prog).args(rest).stdin(Stdio::null()).output() {
        Ok(o) => {
            let out = String::from_utf8_lossy(&o.stdout);
            let err = String::from_utf8_lossy(&o.stderr);
            let note = if o.status.success() {
                last_line(&out)
            } else {
                tail(&format!("{out}\n{err}"), 4)
            };
            (o.status.success(), note)
        }
        Err(e) => (false, format!("{prog} could not start: {e}")),
    }
}

/// Whether a program can be started: a path that exists, or a name found on `PATH`.
fn installed(program: &str) -> bool {
    if program.contains('/') {
        return Path::new(program).exists();
    }
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// Whether a task is waiting for a windup that is not installed yet (no command configured for
/// it, or its program is not found). Walter leaves such tasks pending; they never fail.
pub fn waits_for_install(run: &Run, t: &Task) -> bool {
    let Some(w) = t.needs_windup.as_deref() else {
        return false;
    };
    !run.commands
        .get(w)
        .and_then(|c| c.first())
        .is_some_and(|p| installed(p))
}

/// The ready tasks that are waiting for a windup to be installed.
pub fn waiting(run: &Run, tdb: &Connection) -> Result<Vec<Task>, String> {
    Ok(tasks::ready(tdb, 1000)?
        .into_iter()
        .filter(|t| waits_for_install(run, t))
        .collect())
}

fn waiting_note(w: &[Task]) -> String {
    let mut names: Vec<&str> = w.iter().filter_map(|t| t.needs_windup.as_deref()).collect();
    names.sort_unstable();
    names.dedup();
    if w.is_empty() {
        String::new()
    } else {
        format!(
            "walter: {} waiting for {} to be installed (left pending)
",
            w.len(),
            names.join(", ")
        )
    }
}

/// One wave: claims up to `concurrency` ready tasks, runs them side by side, reports each to
/// Daniel. Returns what ran (empty when nothing was ready).
fn wave(
    run: &Run,
    media: &Connection,
    tdb: &Connection,
    max_chain: usize,
    dates: &DatesCfg,
) -> Result<Vec<Ran>, String> {
    let ready: Vec<Task> = tasks::ready(tdb, 1000)?
        .into_iter()
        .filter(|t| !waits_for_install(run, t))
        .take(run.concurrency.max(1))
        .collect();
    let mut jobs: Vec<(Task, Result<Vec<String>, String>)> = Vec::new();
    for t in ready {
        if !tasks::claim(tdb, t.id)? {
            continue;
        }
        let cmd = match (run.commands.get(&t.assigned_to), path_of(media, &t)) {
            (None, _) => Err(format!(
                "Walter has no command for {} ([run.commands] in his config)",
                t.assigned_to
            )),
            (_, None) => Err("the file is not recorded in Daniel's files".to_string()),
            (Some(tpl), Some(p)) => Ok(command_for(tpl, &t, &p)),
        };
        jobs.push((t, cmd));
    }
    let results: Vec<(bool, String)> = std::thread::scope(|s| {
        let hs: Vec<_> = jobs
            .iter()
            .map(|(_, c)| {
                s.spawn(move || match c {
                    Ok(c) => exec(c),
                    Err(m) => (false, m.clone()),
                })
            })
            .collect();
        hs.into_iter()
            .map(|h| h.join().unwrap_or((false, "the run panicked".into())))
            .collect()
    });
    let mut out = Vec::with_capacity(jobs.len());
    for ((t, cmd), (ok, note)) in jobs.into_iter().zip(results) {
        let mut note = note;
        if let Err(m) = daniel::queue::complete(media, tdb, t.id, ok, &note, max_chain, dates) {
            note = format!("{note} (Daniel: {m})");
        }
        out.push(Ran {
            task: t.id,
            windup: t.assigned_to,
            command: cmd.map(|c| c.join(" ")).unwrap_or_default(),
            ok,
            note,
        });
    }
    Ok(out)
}

/// Runs waves until nothing is ready. Bounded by `[run] max_waves` so a fault cannot spin forever.
pub fn drain(
    run: &Run,
    media: &Connection,
    tdb: &Connection,
    max_chain: usize,
    dates: &DatesCfg,
) -> Result<Vec<Ran>, String> {
    let mut all = Vec::new();
    for _ in 0..run.max_waves.max(1) {
        let ran = wave(run, media, tdb, max_chain, dates)?;
        if ran.is_empty() {
            break;
        }
        all.extend(ran);
    }
    Ok(all)
}

/// Parsed `walter run` arguments.
#[derive(Debug, Default)]
struct Args {
    once: bool,
    dry_run: bool,
    config: Option<PathBuf>,
    db: Option<PathBuf>,
    tasks: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(s) = it.next() {
        let mut val = |f: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{f} needs a value"))
        };
        match s.as_str() {
            "--once" => a.once = true,
            "--dry-run" | "-n" => a.dry_run = true,
            "--config" => a.config = Some(val("--config")?.into()),
            "--db" => a.db = Some(val("--db")?.into()),
            "--tasks" => a.tasks = Some(val("--tasks")?.into()),
            o => {
                return Err(format!(
                    "unknown argument: {o}\nusage: walter run [--once] [--dry-run] [--config PATH] [--db PATH] [--tasks PATH]"
                ));
            }
        }
    }
    Ok(a)
}

fn summary(ran: &[Ran]) -> String {
    let mut s = String::new();
    for r in ran {
        s.push_str(&format!(
            "task {} {}: {} ({})\n    {}\n",
            r.task,
            r.windup,
            if r.ok { "done" } else { "failed" },
            r.command,
            r.note
        ));
    }
    let failed = ran.iter().filter(|r| !r.ok).count();
    s.push_str(&format!(
        "walter: ran {} tasks, {} failed\n",
        ran.len(),
        failed
    ));
    s
}

/// `walter run [--once] [--dry-run]`.
pub fn cli(args: &[String]) -> Result<String, String> {
    let a = parse(args)?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let cfg_path = a
        .config
        .clone()
        .or(home.map(|h| h.join(".config/windups/walter/config.toml")));
    let cfg = Config::load(cfg_path.as_deref())?;
    let media_path = match (&a.db, cfg.run.media.trim()) {
        (Some(p), _) => p.clone(),
        (None, "") => windups::Settings::load()?.database_path(),
        (None, m) => windups::paths::expand(m),
    };
    let dcfg = daniel::config::Config::load(Some(&windups::paths::windup_config("daniel")))
        .unwrap_or_default();
    let dc = dcfg.tasks.clone();
    let dates = dcfg.dates.clone();
    let tasks_path = match (&a.tasks, cfg.run.tasks.trim()) {
        (Some(p), _) => p.clone(),
        (None, "") => tasks::locate(&dc.path, &daniel::catalog::daniel_dir()),
        (None, t) => windups::paths::expand(t),
    };
    let tdb = tasks::open(&tasks_path)?;
    if a.dry_run {
        let media = daniel::find::open_read_only(&media_path)?;
        let ready = tasks::ready(&tdb, 1000)?;
        let mut s = String::new();
        for t in &ready {
            if waits_for_install(&cfg.run, t) {
                s.push_str(&format!(
                    "task {} {} {}: waiting for {} to be installed\n",
                    t.id,
                    t.assigned_to,
                    t.kind,
                    t.needs_windup.as_deref().unwrap_or("")
                ));
                continue;
            }
            let line = match (
                cfg.run.commands.get(&t.assigned_to),
                media.as_ref().and_then(|m| path_of(m, t)),
            ) {
                (Some(tpl), Some(p)) => command_for(tpl, t, &p).join(" "),
                (None, _) => format!("(no command for {})", t.assigned_to),
                (_, None) => "(file not recorded)".into(),
            };
            s.push_str(&format!(
                "task {} {} {}: would run {line}\n",
                t.id, t.assigned_to, t.kind
            ));
        }
        s.push_str(&format!("walter (dry run): {} tasks ready; nothing was run (tasks waiting on others run after them)\n", ready.len()));
        return Ok(s);
    }
    let media = windups::db::open(&media_path)?;
    if a.once {
        let mut s = summary(&drain(&cfg.run, &media, &tdb, dc.max_chain, &dates)?);
        s.push_str(&waiting_note(&waiting(&cfg.run, &tdb)?));
        return Ok(s);
    }
    loop {
        let ran = drain(&cfg.run, &media, &tdb, dc.max_chain, &dates)?;
        if !ran.is_empty() {
            print!("{}", summary(&ran));
        }
        std::thread::sleep(std::time::Duration::from_secs(cfg.run.poll_secs.max(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use std::collections::BTreeMap;

    fn run_cfg(commands: &[(&str, &[&str])], concurrency: usize) -> Run {
        let mut m = BTreeMap::new();
        for (k, v) in commands {
            m.insert(k.to_string(), v.iter().map(|s| s.to_string()).collect());
        }
        Run {
            concurrency,
            max_waves: 50,
            poll_secs: 1,
            media: String::new(),
            tasks: String::new(),
            commands: m,
        }
    }

    #[test]
    fn run_once_drains_ready_tasks_in_order_and_reports_to_daniel() {
        let d = tempfile::tempdir().unwrap();
        let media = windups::db::open(&d.path().join("media.db")).unwrap();
        let tdb = tasks::open(&d.path().join("tasks.db")).unwrap();
        let f = d.path().join("a.mp4");
        std::fs::write(&f, b"x").unwrap();
        let g = d.path().join("b.mp4");
        std::fs::write(&g, b"x").unwrap();
        let r1 = daniel::queue::register(&media, &tdb, &f, 8).unwrap();
        let r2 = daniel::queue::register(&media, &tdb, &g, 8).unwrap();
        let ok: &[&str] = &["true"];
        let ran = drain(
            &run_cfg(&[("sally", ok), ("jack", ok)], 2),
            &media,
            &tdb,
            8,
            &Default::default(),
        )
        .unwrap();
        let order: Vec<(String, bool)> = ran.iter().map(|r| (r.windup.clone(), r.ok)).collect();
        // wave 1: both Sallys; wave 2: both Jacks; wave 3: Sally sorts again (Jack's info was weak)
        assert_eq!(order.len(), 6, "{ran:?}");
        assert!(order[..2].iter().all(|(w, ok)| w == "sally" && *ok));
        assert!(order[2..4].iter().all(|(w, _)| w == "jack"));
        assert!(order[4..].iter().all(|(w, _)| w == "sally"));
        for id in r1.tasks.iter().chain(&r2.tasks) {
            assert_eq!(tasks::status(&tdb, *id).unwrap(), "settled");
        }
        assert!(tasks::ready(&tdb, 10).unwrap().is_empty());

        let h = d.path().join("c.mp4");
        std::fs::write(&h, b"x").unwrap();
        let r3 = daniel::queue::register(&media, &tdb, &h, 8).unwrap();
        let ran = drain(
            &run_cfg(&[("sally", &["false"])], 1),
            &media,
            &tdb,
            8,
            &Default::default(),
        )
        .unwrap();
        assert!(!ran[0].ok);
        assert_eq!(tasks::status(&tdb, r3.tasks[0]).unwrap(), "failed");
        assert!(
            ran.iter()
                .any(|r| r.windup == "jack" && r.note.contains("no command for jack")),
            "{ran:?}"
        );
    }

    #[test]
    fn a_task_waiting_for_an_uninstalled_windup_is_skipped_not_failed() {
        let d = tempfile::tempdir().unwrap();
        let media = windups::db::open(&d.path().join("media.db")).unwrap();
        let tdb = tasks::open(&d.path().join("tasks.db")).unwrap();
        let f = d.path().join("a.mp4");
        std::fs::write(&f, b"x").unwrap();
        let r = daniel::queue::register(&media, &tdb, &f, 8).unwrap();
        // an archival channel: identified by Jack, and its dates need checking
        media.execute("INSERT INTO media(kind, title, lifecycle, status) VALUES ('video', 'V', 'complete', 'chosen')", []).unwrap();
        let m = media.last_insert_rowid();
        media
            .execute("UPDATE files SET media_id = ?1", [m])
            .unwrap();
        media.execute("INSERT INTO entities(kind, name, source) VALUES ('organization', 'Film Archive', 'youtube')", []).unwrap();
        media.execute("INSERT INTO media_entities(media_id, entity_id, role, source) VALUES (?1, ?2, 'channel', 'youtube')", params![m, media.last_insert_rowid()]).unwrap();
        let dates = DatesCfg {
            default: "trust".into(),
            rules: vec![daniel::config::DateRule {
                channel: "*archive*".into(),
                verdict: "check".into(),
                ..Default::default()
            }],
        };
        let ok: &[&str] = &["true"];
        let cfg = run_cfg(&[("sally", ok), ("jack", ok), ("lauren", ok)], 2);
        let ran = drain(&cfg, &media, &tdb, 8, &dates).unwrap();
        assert!(ran.iter().all(|r| r.ok), "{ran:?}");
        let w = waiting(&cfg, &tdb).unwrap();
        assert_eq!(w.len(), 1, "{ran:?}");
        assert_eq!(
            (w[0].assigned_to.as_str(), w[0].needs_windup.as_deref()),
            ("date", Some("date"))
        );
        assert_eq!(
            tasks::status(&tdb, w[0].id).unwrap(),
            "pending",
            "skipped, not failed"
        );
        assert!(waiting_note(&w).contains("waiting for date to be installed"));
        let _ = r;

        // once the date windup is installed, the same task runs and Sally sorts again
        let cfg = run_cfg(
            &[("sally", ok), ("jack", ok), ("lauren", ok), ("date", ok)],
            2,
        );
        assert!(waiting(&cfg, &tdb).unwrap().is_empty());
        let ran = drain(&cfg, &media, &tdb, 8, &dates).unwrap();
        let who: Vec<&str> = ran.iter().map(|r| r.windup.as_str()).collect();
        assert_eq!(who, vec!["date", "sally"], "{ran:?}");
    }
}
