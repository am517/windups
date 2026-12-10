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

/// Whether this media row already has a subtitle or transcript extract.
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
            blocked_by: None,
            caused_by: None,
            needs_windup: None,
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
/// Walter only files the finding; Daniel is the one who calls her.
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

/// Fields Olivia returns; Daniel is the sole writer of them on the media record.
#[derive(Debug, Clone, PartialEq)]
pub struct Judgement {
    /// Language Olivia determined, or `auto`.
    pub language: String,
    /// Confidence for the language, from 0 to 1.
    pub language_confidence: f64,
    /// Speaker count, when a model run filled it in.
    pub speaker_count: Option<i64>,
    /// Confidence for the speaker count, from 0 to 1.
    pub speaker_confidence: Option<f64>,
}

fn confidence(name: &str, v: f64) -> Result<f64, String> {
    if (0.0..=1.0).contains(&v) {
        Ok(v)
    } else {
        Err(format!("{name} must be between 0 and 1, not {v}"))
    }
}

/// Write Olivia's judgement onto the media record. `--dry-run` writes nothing.
pub fn write_judgement(
    media: &Connection,
    media_id: i64,
    j: &Judgement,
    dry_run: bool,
) -> Result<String, String> {
    let language = j.language.trim();
    if language.is_empty() {
        return Err("language is required".into());
    }
    let language_confidence = confidence("language_confidence", j.language_confidence)?;
    if let Some(n) = j.speaker_count
        && n < 0
    {
        return Err(format!("speaker_count cannot be negative, not {n}"));
    }
    if let Some(v) = j.speaker_confidence {
        confidence("speaker_confidence", v)?;
    }
    let exists: i64 = media
        .query_row(
            "SELECT count(*) FROM media WHERE id = ?1",
            [media_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if exists == 0 {
        return Err(format!("no media record #{media_id}"));
    }
    let summary = format!(
        "language {language} (confidence {language_confidence}), speaker_count {:?}, speaker_confidence {:?}",
        j.speaker_count, j.speaker_confidence
    );
    if dry_run {
        return Ok(format!(
            "dry run: would write {summary} on media #{media_id}"
        ));
    }
    let n = media
        .execute(
            "UPDATE media
             SET language = ?1,
                 language_confidence = ?2,
                 speaker_count = ?3,
                 speaker_confidence = ?4,
                 updated_at = CURRENT_TIMESTAMP
             WHERE id = ?5",
            rusqlite::params![
                language,
                language_confidence,
                j.speaker_count,
                j.speaker_confidence,
                media_id
            ],
        )
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err(format!("no media record #{media_id}"));
    }
    Ok(format!("wrote {summary} on media #{media_id}"))
}

/// `daniel take-subtitles [--db PATH] [--dry-run]`: take Walter's pending findings and call Olivia.
pub fn usage() -> &'static str {
    "usage: daniel take-subtitles [--db PATH] [--dry-run]"
}

/// Run `daniel take-subtitles`: take Walter's findings and call Olivia.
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

/// `daniel record-subtitles [--db PATH] --id N --language LANG --language-confidence F
/// [--speaker-count N] [--speaker-confidence F] [--dry-run]`: write Olivia's judgement.
pub fn record_usage() -> &'static str {
    "usage: daniel record-subtitles [--db PATH] --id N --language LANG --language-confidence F [--speaker-count N] [--speaker-confidence F] [--dry-run]"
}

/// Run `daniel record-subtitles`: write Olivia's judgement onto a media record.
pub fn run_record(args: &[String]) -> Result<String, String> {
    let mut db = String::new();
    let mut dry_run = false;
    let mut id: Option<i64> = None;
    let mut language = String::new();
    let mut language_confidence: Option<f64> = None;
    let mut speaker_count: Option<i64> = None;
    let mut speaker_confidence: Option<f64> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value\n{}", record_usage()))
        };
        match a.as_str() {
            "--db" => db = val()?,
            "--id" => {
                let v = val()?;
                id =
                    Some(v.parse().map_err(|_| {
                        format!("--id needs a number, not {v}\n{}", record_usage())
                    })?);
            }
            "--language" => language = val()?,
            "--language-confidence" => {
                let v = val()?;
                language_confidence = Some(v.parse().map_err(|_| {
                    format!(
                        "--language-confidence needs a number, not {v}\n{}",
                        record_usage()
                    )
                })?);
            }
            "--speaker-count" => {
                let v = val()?;
                speaker_count = Some(v.parse().map_err(|_| {
                    format!(
                        "--speaker-count needs a number, not {v}\n{}",
                        record_usage()
                    )
                })?);
            }
            "--speaker-confidence" => {
                let v = val()?;
                speaker_confidence = Some(v.parse().map_err(|_| {
                    format!(
                        "--speaker-confidence needs a number, not {v}\n{}",
                        record_usage()
                    )
                })?);
            }
            "--dry-run" | "-n" => dry_run = true,
            "-h" | "--help" => return Err(record_usage().into()),
            s if s.starts_with('-') => {
                return Err(format!("unknown argument: {s}\n{}", record_usage()));
            }
            s => return Err(format!("unexpected argument: {s}\n{}", record_usage())),
        }
    }
    let media_id = id.ok_or_else(|| format!("--id is required\n{}", record_usage()))?;
    let language_confidence = language_confidence
        .ok_or_else(|| format!("--language-confidence is required\n{}", record_usage()))?;
    if language.trim().is_empty() {
        return Err(format!("--language is required\n{}", record_usage()));
    }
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
        return Err(format!("no media catalog at {}", media_path.display()));
    }
    let media = windups::db::open(&media_path)?;
    let msg = write_judgement(
        &media,
        media_id,
        &Judgement {
            language,
            language_confidence,
            speaker_count,
            speaker_confidence,
        },
        dry_run,
    )?;
    Ok(msg + "\n")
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
                blocked_by: None,
                caused_by: None,
                needs_windup: None,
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

    #[test]
    fn olivia_judgement_is_written_and_a_dry_run_writes_nothing() {
        let (_d, media, _tasks) = media_and_tasks();
        media
            .execute(
                "INSERT INTO media(kind, title) VALUES ('movie', 'A Film')",
                [],
            )
            .unwrap();
        let j = Judgement {
            language: "ja".into(),
            language_confidence: 0.9,
            speaker_count: Some(2),
            speaker_confidence: Some(0.8),
        };
        let dry = write_judgement(&media, 1, &j, true).unwrap();
        assert!(dry.contains("dry run"), "{dry}");
        let (lang, conf, speakers, sconf): (Option<String>, Option<f64>, Option<i64>, Option<f64>) =
            media
                .query_row(
                    "SELECT language, language_confidence, speaker_count, speaker_confidence FROM media WHERE id = 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap();
        assert!(lang.is_none() && conf.is_none() && speakers.is_none() && sconf.is_none());
        let got = write_judgement(&media, 1, &j, false).unwrap();
        assert!(got.contains("wrote language ja"), "{got}");
        let (lang, conf, speakers, sconf): (String, f64, i64, f64) = media
            .query_row(
                "SELECT language, language_confidence, speaker_count, speaker_confidence FROM media WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((lang, speakers), ("ja".into(), 2));
        assert!((conf - 0.9).abs() < 1e-9 && (sconf - 0.8).abs() < 1e-9);
        // A second write is fine (latest judgement wins).
        let again = write_judgement(
            &media,
            1,
            &Judgement {
                language: "en".into(),
                language_confidence: 0.7,
                speaker_count: Some(1),
                speaker_confidence: Some(0.6),
            },
            false,
        )
        .unwrap();
        assert!(again.contains("language en"), "{again}");
        assert!(
            write_judgement(&media, 99, &j, false)
                .unwrap_err()
                .contains("no media record")
        );
        assert!(
            write_judgement(
                &media,
                1,
                &Judgement {
                    language: "en".into(),
                    language_confidence: 1.5,
                    speaker_count: None,
                    speaker_confidence: None,
                },
                false,
            )
            .unwrap_err()
            .contains("language_confidence")
        );
    }

    fn count(c: &Connection, sql: &str) -> i64 {
        c.query_row(sql, [], |r| r.get(0)).unwrap()
    }
}
