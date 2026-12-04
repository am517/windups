//! Daniel calls Olivia only when a video has no subtitles: after ingest, or when he takes
//! Walter's missing-subtitles finding. `--dry-run` writes nothing and does not call her.
use crate::config::Config;
use crate::tasks::{self, NewTask};
use rusqlite::Connection;
use std::path::Path;

/// Playable video kinds that can have subtitles. Shows and seasons are containers.
pub fn is_video(kind: &str) -> bool {
    matches!(
        kind,
        "movie" | "episode" | "online_video" | "video" | "short"
    )
}

pub fn has_subtitles(c: &Connection, media_id: i64) -> Result<bool, String> {
    let n: i64 = c
        .query_row(
            "SELECT count(*) FROM media_extracts
             WHERE record_id = ?1 AND method IN ('subtitle', 'transcript')",
            [media_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(n > 0)
}

fn kind_of(c: &Connection, media_id: i64) -> Result<Option<String>, String> {
    use rusqlite::OptionalExtension;
    c.query_row("SELECT kind FROM media WHERE id = ?1", [media_id], |r| {
        r.get(0)
    })
    .optional()
    .map_err(|e| e.to_string())
}

fn media_id_for_file(c: &Connection, file: &Path) -> Result<Option<i64>, String> {
    use rusqlite::OptionalExtension;
    c.query_row(
        "SELECT media_id FROM files WHERE path = ?1 AND media_id IS NOT NULL",
        [file.to_string_lossy()],
        |r| r.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}

fn already_open(tasks: &Connection, media_id: i64) -> Result<bool, String> {
    let n: i64 = tasks
        .query_row(
            "SELECT count(*) FROM tasks
             WHERE assigned_to = 'olivia' AND status IN ('pending', 'logged')
               AND catalog = 'media' AND record_id = ?1 AND action = 'transcribe'",
            [media_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(n > 0)
}

/// Queue a call to Olivia for this media row, if it is a video with no subtitles.
/// Returns a short message, or None when there is nothing to do.
pub fn call_for(
    media: &Connection,
    tasks: &Connection,
    media_id: i64,
    dry_run: bool,
) -> Result<Option<String>, String> {
    let Some(kind) = kind_of(media, media_id)? else {
        return Ok(None);
    };
    if !is_video(&kind) || has_subtitles(media, media_id)? {
        return Ok(None);
    }
    if dry_run {
        return Ok(Some(format!(
            "dry run: would call Olivia for media #{media_id} (no subtitles)"
        )));
    }
    if already_open(tasks, media_id)? {
        return Ok(Some(format!(
            "Olivia already has a pending transcribe task for media #{media_id}"
        )));
    }
    let id = tasks::queue(
        tasks,
        &NewTask {
            kind: "subtitles",
            assigned_to: "olivia",
            action: "transcribe",
            catalog: Some("media"),
            record_id: Some(media_id),
            dry_run: false,
            source: "daniel",
        },
    )?;
    Ok(Some(format!(
        "called Olivia: task {id} to transcribe media #{media_id}"
    )))
}

/// After a video is stored: look it up by file path and call Olivia if subtitles are missing.
pub fn after_video_saved(
    media_db: &Path,
    file: &Path,
    cfg: &Config,
    dry_run: bool,
) -> Result<Option<String>, String> {
    let media = windups::db::open(media_db)?;
    let Some(id) = media_id_for_file(&media, file)? else {
        return Ok(None);
    };
    let dir = media_db.parent().unwrap_or(Path::new("."));
    if dry_run {
        return call_for(&media, &media, id, true);
    }
    let tasks = tasks::open(&tasks::locate(&cfg.tasks.path, dir))?;
    call_for(&media, &tasks, id, false)
}

/// Take Walter's pending missing-subtitles findings and call Olivia for each.
/// Interpretation, pending the owner's confirmation: Walter only files the finding.
pub fn take_findings(
    media: &Connection,
    tasks: &Connection,
    dry_run: bool,
) -> Result<Vec<String>, String> {
    let mut st = tasks
        .prepare(
            "SELECT id, record_id FROM tasks
             WHERE kind = 'missing_subtitles' AND assigned_to = 'daniel'
               AND status = 'pending'
             ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (task_id, record_id) in rows {
        let Some(media_id) = record_id else {
            continue;
        };
        if dry_run {
            out.push(format!(
                "dry run: would take finding {task_id} and call Olivia for media #{media_id}"
            ));
            continue;
        }
        if let Some(msg) = call_for(media, tasks, media_id, false)? {
            out.push(msg);
        }
        tasks::settle(tasks, task_id)?;
    }
    Ok(out)
}

/// `daniel take-subtitles [--db PATH] [--dry-run]`: take Walter's pending findings and call Olivia.
pub fn usage() -> &'static str {
    "usage: daniel take-subtitles [--db PATH] [--dry-run]"
}

pub fn run(args: &[String]) -> Result<String, String> {
    let mut db = String::new();
    let mut dry_run = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--db" => {
                db = it
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("--db needs a path\n{}", usage()))?;
            }
            "--dry-run" | "-n" => dry_run = true,
            "-h" | "--help" => return Err(usage().into()),
            s if s.starts_with('-') => return Err(format!("unknown argument: {s}\n{}", usage())),
            s => return Err(format!("unexpected argument: {s}\n{}", usage())),
        }
    }
    let user_cfg = std::env::var_os("HOME")
        .map(|h| std::path::Path::new(&h).join(".config/windups/daniel/config.toml"));
    let cfg = crate::config::Config::load(user_cfg.as_deref()).unwrap_or_default();
    let media_path = if db.is_empty() {
        crate::store::db_path(&crate::StoreCfg {
            enabled: true,
            database: String::new(),
            fallback_suffix: ".json".into(),
            busy_timeout_secs: 5,
            ..Default::default()
        })?
    } else {
        std::path::PathBuf::from(db)
    };
    if !media_path.exists() {
        return Ok("no media catalog yet, so no missing-subtitles findings to take\n".into());
    }
    let media = windups::db::open(&media_path)?;
    let dir = media_path.parent().unwrap_or(std::path::Path::new("."));
    let tasks_path = crate::tasks::locate(&cfg.tasks.path, dir);
    if dry_run && !tasks_path.exists() {
        return Ok("dry run: no tasks database, so no findings to take\n".into());
    }
    let tasks = crate::tasks::open(&tasks_path)?;
    let msgs = take_findings(&media, &tasks, dry_run)?;
    if msgs.is_empty() {
        return Ok(if dry_run {
            "dry run: no pending missing-subtitles findings\n".into()
        } else {
            "no pending missing-subtitles findings\n".into()
        });
    }
    Ok(msgs.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn media_and_tasks() -> (tempfile::TempDir, Connection, Connection) {
        let d = tempfile::tempdir().unwrap();
        let media = windups::db::open(&d.path().join("media.db")).unwrap();
        let tasks = tasks::open(&d.path().join("tasks.db")).unwrap();
        (d, media, tasks)
    }

    #[test]
    fn a_video_without_subtitles_is_queued_and_a_dry_run_writes_nothing() {
        let (_d, media, tasks) = media_and_tasks();
        media
            .execute(
                "INSERT INTO media(kind, title) VALUES ('movie', 'A Film')",
                [],
            )
            .unwrap();
        let dry = call_for(&media, &tasks, 1, true).unwrap().unwrap();
        assert!(dry.contains("dry run"), "{dry}");
        assert_eq!(
            count(&tasks, "SELECT count(*) FROM tasks"),
            0,
            "dry run wrote a task"
        );
        let msg = call_for(&media, &tasks, 1, false).unwrap().unwrap();
        assert!(msg.contains("called Olivia"), "{msg}");
        assert_eq!(
            count(
                &tasks,
                "SELECT count(*) FROM tasks WHERE assigned_to = 'olivia' AND action = 'transcribe'"
            ),
            1
        );
        // A second call does not add another open task.
        let again = call_for(&media, &tasks, 1, false).unwrap().unwrap();
        assert!(again.contains("already"), "{again}");
        assert_eq!(
            count(
                &tasks,
                "SELECT count(*) FROM tasks WHERE assigned_to = 'olivia' AND status = 'pending'"
            ),
            1
        );
        // A book, or a movie that already has a transcript, is left alone.
        media
            .execute(
                "INSERT INTO media(kind, title) VALUES ('book', 'A Book')",
                [],
            )
            .unwrap();
        assert!(call_for(&media, &tasks, 2, false).unwrap().is_none());
        media
            .execute(
                "INSERT INTO media_extracts(record_id, method, quality, made_by)
                 VALUES (1, 'transcript', 'ok', 'test')",
                [],
            )
            .unwrap();
        // The extract is now present, so a new tasks db gets no call.
        let d2 = tempfile::tempdir().unwrap();
        let tasks2 = tasks::open(&d2.path().join("t.db")).unwrap();
        assert!(call_for(&media, &tasks2, 1, false).unwrap().is_none());
    }

    #[test]
    fn walter_findings_are_taken_by_daniel_and_a_dry_run_settles_nothing() {
        let (_d, media, tasks) = media_and_tasks();
        media
            .execute(
                "INSERT INTO media(kind, title) VALUES ('episode', 'S01E01')",
                [],
            )
            .unwrap();
        tasks::queue(
            &tasks,
            &NewTask {
                kind: "missing_subtitles",
                assigned_to: "daniel",
                action: "missing_subtitles",
                catalog: Some("media"),
                record_id: Some(1),
                dry_run: false,
                source: "walter",
            },
        )
        .unwrap();
        let dry = take_findings(&media, &tasks, true).unwrap();
        assert!(dry[0].contains("dry run"), "{dry:?}");
        assert_eq!(
            count(
                &tasks,
                "SELECT count(*) FROM tasks WHERE assigned_to = 'daniel' AND status = 'pending'"
            ),
            1
        );
        let got = take_findings(&media, &tasks, false).unwrap();
        assert!(got.iter().any(|s| s.contains("called Olivia")), "{got:?}");
        assert_eq!(
            count(
                &tasks,
                "SELECT count(*) FROM tasks WHERE assigned_to = 'daniel' AND status = 'settled'"
            ),
            1
        );
        assert_eq!(
            count(
                &tasks,
                "SELECT count(*) FROM tasks WHERE assigned_to = 'olivia' AND action = 'transcribe'"
            ),
            1
        );
    }

    fn count(c: &Connection, sql: &str) -> i64 {
        c.query_row(sql, [], |r| r.get(0)).unwrap()
    }
}
