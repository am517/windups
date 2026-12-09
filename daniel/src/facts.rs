//! Measured qualities of a file and source-stated labels of a work (media.db `media_qualities`,
//! `media_labels`; decided Dec 8: facts only). A label is stored only with the source that states
//! it; nothing here guesses a label from qualities, and no confidence is kept.
use rusqlite::{Connection, params};

pub use windups::handoff::{Qualities, SourceLabel as Label};

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

/// Copies Larry's motion fraction for the file at `path` (his `motion` hash, synced into
/// `larry_hashes`) into the file's qualities. Does nothing until both the catalog's file row and
/// Larry's record exist, so it is tried from both sides (a Larry sync and a Jack handoff).
pub fn apply_motion(c: &Connection, path: &str) -> Result<bool, String> {
    let fraction: Option<String> = c
        .query_row(
            "SELECT h.value FROM larry_hashes h JOIN larry_files lf ON lf.id = h.file_id
             WHERE lf.path = ?1 AND h.kind = 'motion' AND h.algo = 'fraction' LIMIT 1",
            [path],
            |r| r.get(0),
        )
        .ok();
    let file: Option<i64> = c
        .query_row("SELECT id FROM files WHERE path = ?1", [path], |r| r.get(0))
        .ok();
    match (fraction.and_then(|f| f.parse::<f64>().ok()), file) {
        (Some(f), Some(id)) => set_motion_fraction(c, id, f).map(|()| true),
        _ => Ok(false),
    }
}

/// Stores a handoff's qualities (for its file) and labels (for the work the file points at).
/// Returns a short note for the receipt, or None when the handoff carries neither.
pub fn from_handoff(
    c: &Connection,
    h: &windups::handoff::Handoff,
) -> Result<Option<String>, String> {
    let moved = apply_motion(c, &h.file.to_string_lossy())?;
    if h.qualities.is_none() && h.labels.is_empty() {
        return Ok(moved.then(|| "motion fraction".to_string()));
    }
    let Some((file_id, media_id)) = c
        .query_row(
            "SELECT id, media_id FROM files WHERE path = ?1",
            [h.file.to_string_lossy()],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?)),
        )
        .ok()
    else {
        return Ok(None);
    };
    let mut said = Vec::new();
    if let Some(q) = &h.qualities {
        set_qualities(c, file_id, q)?;
        said.push("qualities".to_string());
    }
    if let Some(m) = media_id.filter(|_| !h.labels.is_empty()) {
        for l in &h.labels {
            add_label(c, m, l)?;
        }
        said.push(format!("{} label(s)", h.labels.len()));
    }
    Ok((!said.is_empty()).then(|| said.join(", ")))
}

/// Stores the probed qualities of a file. Measured fields replace earlier ones; fields not
/// measured this time keep what was there. The motion fraction (Larry's) is left alone.
pub fn set_qualities(c: &Connection, file_id: i64, q: &Qualities) -> Result<(), String> {
    let b = |v: Option<bool>| v.map(i64::from);
    c.execute(
        "INSERT INTO media_qualities(file_id, has_moving_video, has_still_image, has_audio, has_subtitles, has_text, duration_ms, probed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, coalesce(?8, CURRENT_TIMESTAMP))
         ON CONFLICT(file_id) DO UPDATE SET
           has_moving_video = coalesce(excluded.has_moving_video, has_moving_video),
           has_still_image = coalesce(excluded.has_still_image, has_still_image),
           has_audio = coalesce(excluded.has_audio, has_audio),
           has_subtitles = coalesce(excluded.has_subtitles, has_subtitles),
           has_text = coalesce(excluded.has_text, has_text),
           duration_ms = coalesce(excluded.duration_ms, duration_ms),
           probed_at = excluded.probed_at",
        params![
            file_id,
            b(q.has_moving_video),
            b(q.has_still_image),
            b(q.has_audio),
            b(q.has_subtitles),
            b(q.has_text),
            q.duration_ms,
            q.probed_at
        ],
    )
    .map_err(err)?;
    Ok(())
}

/// Stores Larry's motion fraction (share of sampled frames that change, 0..=1) for a file.
pub fn set_motion_fraction(c: &Connection, file_id: i64, fraction: f64) -> Result<(), String> {
    if !(0.0..=1.0).contains(&fraction) {
        return Err(format!("motion fraction {fraction} is not between 0 and 1"));
    }
    c.execute(
        "INSERT INTO media_qualities(file_id, motion_fraction) VALUES (?1, ?2)
         ON CONFLICT(file_id) DO UPDATE SET motion_fraction = excluded.motion_fraction",
        params![file_id, fraction],
    )
    .map_err(err)?;
    Ok(())
}

/// Stores a label from a source. The same label from the same source is refreshed, not doubled.
pub fn add_label(c: &Connection, media_id: i64, l: &Label) -> Result<(), String> {
    if l.label.trim().is_empty() || l.source.trim().is_empty() {
        return Err("a label needs a label and a source".into());
    }
    c.execute(
        "INSERT INTO media_labels(media_id, label, source, source_id, url, fetched_at)
         VALUES (?1, ?2, ?3, ?4, ?5, coalesce(?6, CURRENT_TIMESTAMP))
         ON CONFLICT(media_id, label, source) DO UPDATE SET source_id = excluded.source_id,
           url = excluded.url, fetched_at = excluded.fetched_at",
        params![
            media_id,
            l.label.trim().to_lowercase(),
            l.source.trim(),
            l.source_id,
            l.url,
            l.fetched_at
        ],
    )
    .map_err(err)?;
    Ok(())
}

/// The labels of a work, with their sources.
pub fn labels(c: &Connection, media_id: i64) -> Result<Vec<Label>, String> {
    let mut st = c
        .prepare(
            "SELECT label, source, source_id, url, fetched_at FROM media_labels
             WHERE media_id = ?1 ORDER BY label, source",
        )
        .map_err(err)?;
    st.query_map([media_id], |r| {
        Ok(Label {
            label: r.get(0)?,
            source: r.get(1)?,
            source_id: r.get(2)?,
            url: r.get(3)?,
            fetched_at: r.get(4)?,
        })
    })
    .map_err(err)?
    .collect::<Result<_, _>>()
    .map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> (tempfile::TempDir, Connection) {
        let d = tempfile::tempdir().unwrap();
        let c = windups::db::open(&d.path().join("media.db")).unwrap();
        c.execute_batch(
            "INSERT INTO media(id, kind, title) VALUES (1, 'show', 'Talk Hour');
             INSERT INTO files(id, path, media_id) VALUES (1, '/m/talk.mp4', 1);",
        )
        .unwrap();
        (d, c)
    }

    #[test]
    fn one_work_carries_each_sources_label_and_unknown_stays_null() {
        let (_d, c) = db();
        for (label, source, id) in [("podcast", "itunes", "1442"), ("series", "thetvdb", "305")] {
            let l = Label {
                label: label.into(),
                source: source.into(),
                source_id: Some(id.into()),
                url: None,
                fetched_at: None,
            };
            add_label(&c, 1, &l).unwrap();
            add_label(&c, 1, &l).unwrap();
        }
        let got: Vec<_> = labels(&c, 1)
            .unwrap()
            .into_iter()
            .map(|l| (l.label, l.source))
            .collect();
        assert_eq!(
            got,
            [
                ("podcast".into(), "itunes".into()),
                ("series".into(), "thetvdb".into())
            ]
        );
        let q = Qualities {
            has_audio: Some(true),
            has_moving_video: Some(false),
            ..Default::default()
        };
        set_qualities(&c, 1, &q).unwrap();
        set_motion_fraction(&c, 1, 0.25).unwrap();
        set_qualities(&c, 1, &Qualities::default()).unwrap();
        let row: (Option<i64>, Option<i64>, Option<i64>, Option<f64>) = c
            .query_row(
                "SELECT has_audio, has_moving_video, has_text, motion_fraction FROM media_qualities WHERE file_id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(row, (Some(1), Some(0), None, Some(0.25)));
        assert!(set_motion_fraction(&c, 1, 1.5).is_err());
    }

    #[test]
    fn a_handoffs_qualities_and_labels_are_stored_for_its_file_and_work() {
        let (_d, c) = db();
        let h = windups::handoff::Handoff {
            file: "/m/talk.mp4".into(),
            entry: Default::default(),
            candidates: vec![],
            conflicts: vec![],
            from: "jack".into(),
            caller: None,
            qualities: Some(Qualities {
                has_audio: Some(true),
                ..Default::default()
            }),
            labels: vec![Label {
                label: "podcast".into(),
                source: "itunes".into(),
                ..Default::default()
            }],
        };
        assert_eq!(
            from_handoff(&c, &h).unwrap().as_deref(),
            Some("qualities, 1 label(s)")
        );
        assert_eq!(labels(&c, 1).unwrap().len(), 1);
        let probed: Option<String> = c
            .query_row(
                "SELECT probed_at FROM media_qualities WHERE file_id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(probed.is_some(), "stamped when received");
        let none = windups::handoff::Handoff {
            qualities: None,
            labels: vec![],
            ..h
        };
        assert_eq!(from_handoff(&c, &none).unwrap(), None);
    }

    #[test]
    fn larrys_motion_fraction_reaches_the_file_from_either_side() {
        let (_d, mut c) = db();
        let rec = r#"{"v":1,"type":"larry.hashes","file":{"path":"/m/talk.mp4","size":1,"mtime":1,"kind":"video"},
            "hashes":[{"kind":"motion","algo":"fraction","value":"0.4231","params":"change_distance=4"}]}"#;
        crate::hashes::accept(&mut c, rec).unwrap();
        let got: f64 = c
            .query_row(
                "SELECT motion_fraction FROM media_qualities WHERE file_id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!((got - 0.4231).abs() < 1e-9);
        // Larry first, file not in the catalog yet: nothing stored, then the handoff completes it
        c.execute("DELETE FROM media_qualities", []).unwrap();
        c.execute("UPDATE files SET path = '/m/other.mp4'", [])
            .unwrap();
        crate::hashes::accept(&mut c, rec).unwrap();
        assert_eq!(
            c.query_row("SELECT count(*) FROM media_qualities", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        c.execute("UPDATE files SET path = '/m/talk.mp4'", [])
            .unwrap();
        assert!(apply_motion(&c, "/m/talk.mp4").unwrap());
    }

    #[test]
    fn the_migration_turns_each_settled_kind_into_a_legacy_label_but_not_an_unidentified_guess() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("old.db");
        {
            let mut c = Connection::open(&p).unwrap();
            windups::base::schema::migrate(
                &mut c,
                "media.db",
                &windups::db::MIGRATIONS_FOR_TESTS[..18],
            )
            .unwrap();
            c.execute_batch(
                "INSERT INTO media(id, kind, title) VALUES (1, 'movie', 'Mountain'), (2, 'unknown', 'x');
                 INSERT INTO media(id, kind, title, lifecycle) VALUES (4, 'movie', 'Brokeback Mountain', 'not_identified');
                 INSERT INTO media(id, kind, title, status) VALUES (3, 'movie', 'Hit', 'candidate');",
            )
            .unwrap();
        }
        let c = windups::db::open(&p).unwrap();
        let rows: Vec<(i64, String, String)> = c
            .prepare("SELECT media_id, label, source FROM media_labels ORDER BY media_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows, [(1, "movie".to_string(), "legacy".to_string())]);
    }
}
