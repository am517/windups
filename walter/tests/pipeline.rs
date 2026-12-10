//! End to end on a small sample: `suzan add` registers files with Daniel, `walter run --once`
//! drains the queue (Sally moves each file by her fallback, Jack's stand-in finds nothing, Sally
//! sorts again), and the files land where the fallback says. A dry-run variant changes nothing.
//! Needs the sally binary: run `cargo build --workspace` first.
use std::path::{Path, PathBuf};

fn sally_bin() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../target"));
    let p = target.join("debug/sally");
    assert!(
        p.exists(),
        "{} is missing; run cargo build --workspace first",
        p.display()
    );
    p
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

struct Sample {
    _d: tempfile::TempDir,
    root: PathBuf,
    media: String,
    tasks: String,
    walter: String,
    sally_cfg: String,
}

fn sample() -> Sample {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().to_path_buf();
    let inbox = root.join("inbox");
    std::fs::create_dir_all(inbox.join("sub")).unwrap();
    std::fs::write(inbox.join("a.mp4"), b"a").unwrap();
    std::fs::write(inbox.join("sub/b.mkv"), b"b").unwrap();
    std::fs::write(inbox.join("c.mp4.part"), b"c").unwrap();
    let media = root.join("media.db").to_string_lossy().into_owned();
    let tasks = root.join("tasks.db").to_string_lossy().into_owned();
    let sally_cfg = root.join("sally.toml");
    std::fs::write(
        &sally_cfg,
        format!(
            "[rules]\ndatabase = \"{}\"\n[undo]\nlog = \"{}\"\n",
            root.join("sally.db").display(),
            root.join("undo.jsonl").display()
        ),
    )
    .unwrap();
    let sally_cfg = sally_cfg.to_string_lossy().into_owned();
    let walter = root.join("walter.toml");
    std::fs::write(
        &walter,
        format!(
            "[run]\nconcurrency = 2\n[run.commands]\nsally = [\"{}\", \"--apply\", \"--config\", \"{sally_cfg}\", \"--db\", \"{media}\", \"{{path}}\"]\njack = [\"true\"]\n",
            sally_bin().display()
        ),
    )
    .unwrap();
    let suzan_cfg = root.join("suzan.toml");
    std::fs::write(
        &suzan_cfg,
        format!("[watch]\nstable_secs = 0\n[daniel]\ntasks = \"{tasks}\"\n"),
    )
    .unwrap();
    let (out, code) = suzan::cli::run(&s(&[
        "add",
        "--config",
        &suzan_cfg.to_string_lossy(),
        "--db",
        &media,
        &inbox.to_string_lossy(),
    ]));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("2 registered"), "{out}");
    Sample {
        _d: d,
        walter: walter.to_string_lossy().into_owned(),
        root,
        media,
        tasks,
        sally_cfg,
    }
}

fn walter(x: &Sample, extra: &[&str]) -> String {
    let mut a = s(&[
        "--once", "--config", &x.walter, "--db", &x.media, "--tasks", &x.tasks,
    ]);
    a.extend(s(extra));
    walter::drain::cli(&a).unwrap()
}

#[test]
fn suzan_add_then_walter_run_once_lands_files_by_the_fallback() {
    let x = sample();
    let template = format!("{}/lib/{{century}}/{{decade}}/{{year}}", x.root.display());
    let o = std::process::Command::new(sally_bin())
        .args(["fallback", &template, "--config", &x.sally_cfg])
        .output()
        .unwrap();
    assert!(o.status.success());
    // what Jack would have found for b: a year
    let c = windups::db::open(Path::new(&x.media)).unwrap();
    c.execute("INSERT INTO media(kind, title, year, lifecycle, status) VALUES ('song', 'B', 1975, 'not_identified', 'chosen')", []).unwrap();
    c.execute(
        "UPDATE files SET media_id = ?1 WHERE path LIKE '%b.mkv'",
        [c.last_insert_rowid()],
    )
    .unwrap();

    let out = walter(&x, &[]);
    assert!(out.contains("ran 6 tasks, 0 failed"), "{out}");
    assert!(x.root.join("lib/Unsorted/a.mp4").exists(), "{out}");
    assert!(x.root.join("lib/1900s/1970s/1975/b.mkv").exists(), "{out}");
    assert!(
        x.root.join("inbox/c.mp4.part").exists(),
        "ignored files stay put"
    );
    assert!(!x.root.join("inbox/a.mp4").exists());
    let paths: Vec<String> = c
        .prepare("SELECT path FROM files ORDER BY path")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .flatten()
        .collect();
    assert!(
        paths.iter().all(|p| p.contains("/lib/")),
        "Daniel follows the moves: {paths:?}"
    );
    assert!(
        walter(&x, &[]).contains("ran 0 tasks"),
        "the queue is drained"
    );
}

#[test]
fn a_dry_run_changes_nothing_and_no_fallback_fails_the_task_with_the_fix() {
    let x = sample();
    let out = walter(&x, &["--dry-run"]);
    assert!(
        out.contains("2 tasks ready") && out.contains("would run"),
        "{out}"
    );
    assert!(x.root.join("inbox/a.mp4").exists() && !x.root.join("lib").exists());
    let tdb = daniel::tasks::open(Path::new(&x.tasks)).unwrap();
    assert_eq!(
        daniel::tasks::ready(&tdb, 10).unwrap().len(),
        2,
        "still pending"
    );

    let out = walter(&x, &[]);
    assert!(out.contains("failed"), "{out}");
    assert!(
        x.root.join("inbox/a.mp4").exists(),
        "no fallback, so nothing moved: {out}"
    );
    let log: String = rusqlite::Connection::open(&x.tasks)
        .unwrap()
        .query_row(
            "SELECT log FROM tasks WHERE assigned_to = 'sally' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        log.contains("sally fallback"),
        "the fix is in the task log: {log}"
    );
}
