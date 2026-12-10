//! `suzan add PATH...` registers new files (or every file under folders) with Daniel by path;
//! `suzan watch [--once]` does the same for the configured watch folders, again and again. A file
//! is registered only once its size holds still; ignored names (partial downloads, temp files)
//! never are. Daniel then routes the work (Sally, Jack, ...) and Walter runs it.
use crate::config::Config;
use crate::intake;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;
use windups::base::diag_codes::Code;
use windups::base::diagnostics;

/// Usage line.
pub fn usage() -> &'static str {
    "usage: suzan add [--config PATH] [--db PATH] [-j] PATH... | suzan watch [--once] [--config PATH] [--db PATH] [-j]"
}

/// Parsed command line.
#[derive(Debug, Default)]
struct Args {
    watch: bool,
    once: bool,
    json: bool,
    config: Option<PathBuf>,
    db: Option<PathBuf>,
    paths: Vec<PathBuf>,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = args.iter();
    match it.next().map(String::as_str) {
        Some("add") => {}
        Some("watch") => a.watch = true,
        _ => return Err(usage().to_string()),
    }
    while let Some(s) = it.next() {
        let mut val = |flag: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value\n{}", usage()))
        };
        match s.as_str() {
            "--once" if a.watch => a.once = true,
            "-j" | "--json" | "-w" | "--windup" => a.json = true,
            "--config" => a.config = Some(val("--config")?.into()),
            "--db" => a.db = Some(val("--db")?.into()),
            f if f.starts_with('-') => return Err(format!("unknown flag: {f}\n{}", usage())),
            p if !a.watch => a.paths.push(PathBuf::from(p)),
            p => return Err(format!("unexpected argument: {p}\n{}", usage())),
        }
    }
    if !a.watch && a.paths.is_empty() {
        return Err(format!("no files or folders given\n{}", usage()));
    }
    Ok(a)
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
        if !a.watch {
            return pass(&a, &cfg, &a.paths, Duration::from_secs(cfg.watch.max_wait_secs));
        }
        let folders = cfg.folders();
        if folders.is_empty() {
            return Err("no watch folders are set ([watch] folders in Suzan's config); suzan add PATH... registers files by hand".into());
        }
        loop {
            let quiet = Duration::from_secs(cfg.watch.stable_secs);
            let out = pass(&a, &cfg, &folders, quiet)?;
            if a.once {
                return Ok(out);
            }
            print!("{}", out.0);
            std::thread::sleep(Duration::from_secs(cfg.watch.poll_secs.max(1)));
        }
    });
    r.unwrap_or_else(|e| {
        diagnostics::error(Code::Failed, &e, json!({}));
        (format!("suzan: {e}\n"), 1)
    })
}

/// One look: find files Daniel doesn't know, wait for them to hold still, register them.
fn pass(
    a: &Args,
    cfg: &Config,
    paths: &[PathBuf],
    max_wait: Duration,
) -> Result<(String, i32), String> {
    let db = match &a.db {
        Some(p) => p.clone(),
        None => daniel::entries::media_db(&cfg.daniel.media)?,
    };
    let media = windups::db::open(&db)?;
    let (tasks_path, max_chain) = cfg.tasks()?;
    let tasks = daniel::tasks::open(&tasks_path)?;
    diagnostics::phase("scan");
    let known = |p: &PathBuf| {
        daniel::entries::path_taken(&media, &daniel::queue::absolute(p)).unwrap_or(false)
    };
    let found: Vec<PathBuf> = intake::files(paths, &cfg.watch.ignore)
        .into_iter()
        .filter(|p| !known(p))
        .collect();
    diagnostics::phase("settle");
    let (stable, growing) =
        intake::settle(found, Duration::from_secs(cfg.watch.stable_secs), max_wait);
    diagnostics::phase("register");
    let mut items: Vec<Value> = Vec::new();
    let mut failed = 0;
    for p in &stable {
        let item = match daniel::queue::register(&media, &tasks, p, max_chain) {
            Ok(r) if r.new => {
                json!({"file": p.display().to_string(), "status": "registered", "file_id": r.file_id, "tasks": r.tasks})
            }
            Ok(r) => {
                json!({"file": p.display().to_string(), "status": "known", "file_id": r.file_id})
            }
            Err(m) => {
                failed += 1;
                json!({"file": p.display().to_string(), "status": "failed", "message": m})
            }
        };
        items.push(item);
    }
    for p in &growing {
        items.push(json!({"file": p.display().to_string(), "status": "still growing", "message": "left for the next look"}));
    }
    if a.json {
        return Ok((
            windups::base::flags::result_json(failed == 0, &items) + "\n",
            i32::from(failed > 0),
        ));
    }
    let mut out = String::new();
    for i in &items {
        let msg = i["message"]
            .as_str()
            .map(|m| format!(": {m}"))
            .unwrap_or_default();
        out.push_str(&format!(
            "{}\n    {}{msg}\n",
            i["file"].as_str().unwrap_or(""),
            i["status"].as_str().unwrap_or("")
        ));
    }
    let n = |s: &str| items.iter().filter(|i| i["status"] == s).count();
    out.push_str(&format!(
        "suzan: {} registered with Daniel, {} still growing, {} failed{}\n",
        n("registered"),
        n("still growing"),
        failed,
        if n("registered") > 0 {
            "; walter run --once does the rest"
        } else {
            ""
        }
    ));
    Ok((out, i32::from(failed > 0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_files_are_registered_once_and_partial_downloads_are_ignored() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let inbox = root.join("inbox");
        std::fs::create_dir_all(inbox.join("sub")).unwrap();
        std::fs::write(inbox.join("a.mp4"), b"a").unwrap();
        std::fs::write(inbox.join("sub/b.mkv"), b"b").unwrap();
        std::fs::write(inbox.join("c.mp4.part"), b"c").unwrap();
        let cfg = root.join("suzan.toml");
        std::fs::write(
            &cfg,
            format!(
                "[watch]\nstable_secs = 0\nfolders = [\"{}\"]\n[daniel]\ntasks = \"{}\"\n",
                inbox.display(),
                root.join("tasks.db").display()
            ),
        )
        .unwrap();
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let (cfg, db) = (
            cfg.to_string_lossy().into_owned(),
            root.join("media.db").to_string_lossy().into_owned(),
        );
        let (out, code) = run(&s(&[
            "add",
            "--config",
            &cfg,
            "--db",
            &db,
            &inbox.to_string_lossy(),
        ]));
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("2 registered"), "{out}");
        assert!(!out.contains(".part"), "{out}");
        let (out, _) = run(&s(&["watch", "--once", "--config", &cfg, "--db", &db]));
        assert!(out.contains("0 registered"), "already known: {out}");
        let t = daniel::tasks::open(&root.join("tasks.db")).unwrap();
        let ready: Vec<String> = daniel::tasks::ready(&t, 10)
            .unwrap()
            .into_iter()
            .map(|t| t.assigned_to)
            .collect();
        assert_eq!(
            ready,
            vec!["sally", "sally"],
            "Sally first; Jack waits for her"
        );
    }
}
