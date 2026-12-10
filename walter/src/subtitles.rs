//! Walter notices videos with no subtitles and files a finding only. He never calls Olivia.
//! Daniel takes the finding and calls her. `--dry-run` prints what he would add and writes nothing.
use crate::links::{Finding, Paths};
use daniel::subtitles as dan;
use daniel::tasks::{self, NewTask};
use rusqlite::Connection;

/// Video rows in media.db that have no subtitle or transcript extract.
pub fn check(media: &Connection) -> Result<Vec<Finding>, String> {
    let mut st = media
        .prepare(
            "SELECT id, kind FROM media
             WHERE kind IN ('movie', 'episode', 'online_video', 'video', 'short')
             ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (id, kind) in rows {
        if !dan::is_video(&kind) {
            continue;
        }
        if !dan::has_subtitles(media, id)? {
            out.push(Finding {
                catalog: "media".into(),
                record_id: id,
                action: "missing_subtitles".into(),
            });
        }
    }
    Ok(out)
}

fn already_open(tasks: &Connection, f: &Finding) -> Result<bool, String> {
    let n: i64 = tasks
        .query_row(
            "SELECT count(*) FROM tasks
             WHERE kind = 'missing_subtitles' AND assigned_to = 'daniel'
               AND status IN ('pending', 'logged')
               AND catalog = ?1 AND record_id = ?2",
            rusqlite::params![f.catalog, f.record_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(n > 0)
}

/// Report each new missing-subtitles finding to Daniel's task list. `--dry-run` writes nothing.
pub fn report(paths: &Paths, dry_run: bool) -> Result<String, String> {
    if !paths.media.exists() {
        return Ok("no media catalog yet, so no missing-subtitles check\n".into());
    }
    let media = windups::db::open(&paths.media)?;
    let findings = check(&media)?;
    if findings.is_empty() {
        return Ok("no videos are missing subtitles\n".into());
    }
    let mut added = 0u64;
    let mut skipped = 0u64;
    if !dry_run {
        let tasks_db = tasks::open(&paths.tasks)?;
        for f in &findings {
            if already_open(&tasks_db, f)? {
                skipped += 1;
                continue;
            }
            tasks::queue(
                &tasks_db,
                &NewTask {
                    blocked_by: None,
                    caused_by: None,
                    needs_windup: None,
                    kind: "missing_subtitles",
                    assigned_to: "daniel",
                    action: "missing_subtitles",
                    catalog: Some(&f.catalog),
                    record_id: Some(f.record_id),
                    dry_run: false,
                    source: "walter",
                },
            )?;
            added += 1;
        }
    }
    let mut out = if dry_run {
        format!(
            "dry run: would file {} missing-subtitles finding(s) for Daniel:\n",
            findings.len()
        )
    } else {
        format!("filed {added} missing-subtitles finding(s) for Daniel, {skipped} already open:\n")
    };
    for f in &findings {
        out.push_str(&format!(
            "  [{} #{}] {}\n",
            f.catalog, f.record_id, f.action
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::links::Paths;

    fn setup() -> (tempfile::TempDir, Paths, Connection) {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths {
            media: d.path().join("media.db"),
            people: d.path().join("people.db"),
            maps: d.path().join("maps.db"),
            photos: d.path().join("photos.db"),
            tasks: d.path().join("tasks.db"),
        };
        let media = windups::db::open(&paths.media).unwrap();
        (d, paths, media)
    }

    #[test]
    fn a_movie_without_subtitles_is_filed_and_a_dry_run_writes_nothing() {
        let (_d, paths, media) = setup();
        media
            .execute(
                "INSERT INTO media(kind, title) VALUES ('movie', 'Silent'), ('book', 'A Book')",
                [],
            )
            .unwrap();
        media
            .execute(
                "INSERT INTO media(kind, title) VALUES ('episode', 'S01E02')",
                [],
            )
            .unwrap();
        media
            .execute(
                "INSERT INTO media_extracts(record_id, method, quality, made_by)
                 VALUES (3, 'subtitle', 'ok', 'test')",
                [],
            )
            .unwrap();
        let dry = report(&paths, true).unwrap();
        assert!(dry.contains("dry run"), "{dry}");
        assert!(dry.contains("[media #1]"), "{dry}");
        assert!(!dry.contains("#2"), "book should be ignored: {dry}");
        assert!(
            !dry.contains("#3"),
            "episode with subs should be ignored: {dry}"
        );
        assert!(!paths.tasks.exists(), "dry run created tasks.db");
        let got = report(&paths, false).unwrap();
        assert!(got.contains("filed 1"), "{got}");
        let again = report(&paths, false).unwrap();
        assert!(again.contains("already open"), "{again}");
    }
}
