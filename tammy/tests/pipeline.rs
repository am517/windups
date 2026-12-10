//! End to end on a small sample set: Jack's records (as he would sync them) reach Daniel, then
//! Tammy runs the real Lauren and Suzan code in process. A preview changes nothing; --apply tags
//! (when exiftool is there) and moves into the library, never overwriting; Suzan's undo puts
//! everything back. Sample media comes from ffmpeg when it is installed, else stand-in bytes.
use std::path::{Path, PathBuf};
use std::process::Command;
use tammy::config::{Config, Step};
use tammy::ingest::{Options, ingest};
use tammy::steps::{Ran, Runner, StartError};
use windups::handoff::{Daniel, Fields, Handoff};

fn fields(kv: &[(&str, &str)]) -> Fields {
    kv.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn has(tool: &str, flag: &str) -> bool {
    Command::new(tool)
        .arg(flag)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// A one-second MP4 when ffmpeg is there, else a few bytes.
fn sample(p: &Path, ffmpeg: bool) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let made = ffmpeg
        && Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=32x32:d=1",
                "-t",
                "1",
            ])
            .arg(p)
            .status()
            .is_ok_and(|s| s.success());
    if !made {
        std::fs::write(p, b"not really a video").unwrap();
    }
}

/// Stands in for the three programs: "jack" stores the records he would sync, the others run the
/// real Lauren and Suzan code.
struct InProcess {
    db: PathBuf,
    records: Vec<Handoff>,
}

impl Runner for InProcess {
    fn run(
        &mut self,
        name: &str,
        step: &Step,
        args: &[String],
        _keep: bool,
    ) -> Result<Ran, StartError> {
        let all: Vec<String> = step.args.iter().chain(args).cloned().collect();
        let (stdout, code) = match name {
            "jack" if all.iter().any(|a| a == "--dry-run") => (String::new(), 0),
            "jack" => {
                let cfg = daniel::StoreCfg {
                    enabled: true,
                    database: self.db.to_string_lossy().into(),
                    busy_timeout_secs: 1,
                    ..Default::default()
                };
                let mut dan = daniel::Store::new(&cfg);
                dan.config.walter.enabled = false;
                for h in &self.records {
                    dan.accept(h).unwrap();
                }
                (
                    format!("jack: {} media file(s) found\n", self.records.len()),
                    0,
                )
            }
            "lauren" => lauren::cli::run(&all),
            "suzan" => suzan::cli::run(&all),
            _ => return Err(StartError::Missing(name.into())),
        };
        print!("{stdout}");
        Ok(Ran { code, stdout })
    }
}

fn record(file: &Path, entry: &[(&str, &str)]) -> Handoff {
    Handoff {
        file: file.to_path_buf(),
        entry: fields(entry),
        candidates: Vec::new(),
        conflicts: Vec::new(),
        from: "jack".into(),
        caller: None,
        qualities: None,
        labels: Vec::new(),
    }
}

fn path_in_daniel(db: &Path, like: &str) -> String {
    let c = rusqlite::Connection::open(db).unwrap();
    c.query_row(
        "SELECT path FROM files WHERE path LIKE ?1",
        [format!("%{like}")],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn a_scratch_folder_is_ingested_into_the_library_and_can_be_undone() {
    let d = tempfile::tempdir().unwrap();
    let base = d.path().canonicalize().unwrap();
    let (scratch, root, db) = (
        base.join("scratch"),
        base.join("Library"),
        base.join("media.db"),
    );
    let ffmpeg = has("ffmpeg", "-version");
    let exiftool = has("exiftool", "-ver");
    let movie = scratch.join("The.Matrix.1999.mp4");
    let ep = scratch.join("sub dir/some.show.s01e01.mp4");
    let loose = scratch.join("clip.mp4");
    for f in [&movie, &ep, &loose] {
        sample(f, ffmpeg);
    }
    let records = vec![
        record(
            &movie,
            &[
                ("kind", "movie"),
                ("title", "The Matrix"),
                ("year", "1999"),
                ("tmdb_id", "603"),
                ("imdb_id", "tt0133093"),
                ("genre", "Action, Science Fiction"),
                ("description", "A hacker learns what the world really is."),
                ("lifecycle", "unverified"),
            ],
        ),
        record(
            &ep,
            &[
                ("kind", "episode"),
                ("title", "Pilot"),
                ("show", "Some Show"),
                ("season", "1"),
                ("episode", "1"),
                ("lifecycle", "unverified"),
            ],
        ),
        record(
            &loose,
            &[
                ("kind", "unknown"),
                ("title", "clip"),
                ("lifecycle", "not_identified"),
            ],
        ),
    ];
    let lauren_cfg = base.join("lauren.toml");
    std::fs::write(&lauren_cfg, "[art]\nfetch = false\n").unwrap();
    let suzan_cfg = base.join("suzan.toml");
    std::fs::write(
        &suzan_cfg,
        format!(
            "[library]\nroot = \"{}\"\n[undo]\nlog = \"{}\"\n[daniel]\ntasks = \"{}\"\n",
            root.display(),
            base.join("undo.jsonl").display(),
            base.join("tasks.db").display()
        ),
    )
    .unwrap();
    let dbs = db.to_string_lossy().to_string();
    let step = |name: &str, cfg: &Path| Step {
        command: name.into(),
        args: vec![
            "--config".into(),
            cfg.to_string_lossy().into(),
            "--db".into(),
            dbs.clone(),
        ],
    };
    let cfg = Config {
        jack: Step {
            command: "jack".into(),
            args: Vec::new(),
        },
        lauren: step("lauren", &lauren_cfg),
        suzan: step("suzan", &suzan_cfg),
    };
    let mut r = InProcess {
        db: db.clone(),
        records,
    };
    // Something already sits where the unidentified clip would go: Suzan must not overwrite it.
    let blocker = root.join("Unsorted/clip.mp4");
    std::fs::create_dir_all(blocker.parent().unwrap()).unwrap();
    std::fs::write(&blocker, b"keep me").unwrap();

    let mut o = Options {
        paths: vec![scratch.to_string_lossy().into()],
        ..Options::default()
    };
    let (out, code) = ingest(&cfg, &o, &mut r);
    assert_eq!(code, 0, "{out}");
    assert!(movie.exists() && ep.exists(), "a preview moves nothing");

    o.apply = true;
    let (out, code) = ingest(&cfg, &o, &mut r);
    let want_movie = root.join("Movies/The Matrix (1999)/The Matrix (1999).mp4");
    let want_ep = root.join("TV/Some Show/Season 01/Some Show - S01E01 - Pilot.mp4");
    assert!(want_movie.exists() && !movie.exists(), "{out}");
    assert!(want_ep.exists() && !ep.exists(), "{out}");
    assert!(loose.exists(), "refused, so the clip stays: {out}");
    assert_eq!(
        std::fs::read(&blocker).unwrap(),
        b"keep me",
        "never overwritten"
    );
    assert_eq!(
        path_in_daniel(&db, "The Matrix (1999).mp4"),
        want_movie.to_string_lossy()
    );
    let tasks = rusqlite::Connection::open(base.join("tasks.db")).unwrap();
    let (settled, open): (i64, i64) = tasks
        .query_row(
            "SELECT sum(status = 'settled'), sum(status IN ('pending', 'logged')) FROM tasks WHERE kind = 'suzan'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((settled, open), (2, 0));
    if exiftool && ffmpeg {
        assert_eq!(code, 0, "{out}");
        let t = Command::new("exiftool")
            .args(["-s3", "-ItemList:Title"])
            .arg(&want_movie)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&t.stdout).trim(), "The Matrix");
    } else {
        // Tammy's closing names the step that failed; Lauren's own reason is in her lines.
        assert_eq!(code, 1, "{out}");
        assert!(out.contains("lauren didn't finish cleanly"), "{out}");
    }

    let undo = |extra: &[&str]| {
        let mut a: Vec<String> = vec![
            "undo".into(),
            "--config".into(),
            suzan_cfg.to_string_lossy().into(),
            "--db".into(),
            dbs.clone(),
        ];
        a.extend(extra.iter().map(|s| s.to_string()));
        suzan::cli::run(&a)
    };
    let (out, code) = undo(&[]);
    assert!(code == 0 && out.contains("would move back"), "{out}");
    assert!(want_movie.exists(), "an undo dry run changes nothing");
    let (out, code) = undo(&["--apply"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        movie.exists() && ep.exists() && !want_movie.exists(),
        "{out}"
    );
    assert_eq!(
        path_in_daniel(&db, "The.Matrix.1999.mp4"),
        movie.to_string_lossy()
    );
    let (out, _) = undo(&[]);
    assert!(out.contains("nothing to undo"), "{out}");
}
