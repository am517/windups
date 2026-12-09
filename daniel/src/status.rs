//! `daniel status [--db PATH] [-j]`: the files in media.db and the media row each points at
//! (path, kind, title, year, lifecycle), plus counts. Read-only: media.db is opened read-only and
//! never created or migrated.
use rusqlite::Connection;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Usage line for `daniel status`.
pub fn usage() -> &'static str {
    "usage: daniel status [--db PATH] [--upgrade] [-j] [--dry-run]"
}

/// One file and its media row (media fields are None when the file has no media row).
#[derive(Debug, PartialEq)]
pub struct FileRow {
    /// Path of the file.
    pub path: String,
    /// Media kind (movie, show, ...), when the file has a media row.
    pub kind: Option<String>,
    /// Media title, when known.
    pub title: Option<String>,
    /// Media year, when known.
    pub year: Option<i64>,
    /// Media lifecycle state, when set.
    pub lifecycle: Option<String>,
}

/// Counts over media.db.
#[derive(Debug, PartialEq, Default)]
pub struct Counts {
    /// Rows in `files`.
    pub files: i64,
    /// Rows in `media` that Jack settled on (status `chosen`).
    pub media: i64,
    /// Rows in `media` that are search hits kept for review (status `candidate`): every hit a
    /// source returned is stored against the file it was searched for, and replaced on a resend.
    pub candidates: i64,
    /// Files with no media row.
    pub files_without_media: i64,
    /// Settled works per source-stated label, by label.
    pub labels: Vec<(String, i64)>,
    /// Files whose streams were probed (ffprobe).
    pub files_probed: i64,
    /// Files with a motion fraction from Larry.
    pub files_with_motion: i64,
    /// The catalog's schema version (`PRAGMA user_version`).
    pub schema: i64,
}

/// True when the catalog is older than this build and has not been upgraded yet. Status only
/// reads, so labels and qualities (schema 19) do not exist until something upgrades the catalog.
pub fn behind(n: &Counts) -> bool {
    n.schema < windups::db::latest_version()
}

/// Does media.db have this table yet? (Status is read-only, so an older catalog is not migrated.)
fn has_table(c: &Connection, name: &str) -> bool {
    c.query_row(
        "SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |r| r.get(0),
    )
    .unwrap_or(false)
}

fn label_counts(c: &Connection) -> Result<Vec<(String, i64)>, String> {
    if !has_table(c, "media_labels") {
        return Ok(Vec::new());
    }
    let mut st = c
        .prepare(
            "SELECT l.label, count(DISTINCT l.media_id) FROM media_labels l JOIN media m ON m.id = l.media_id
             WHERE m.status <> 'candidate' GROUP BY l.label ORDER BY l.label",
        )
        .map_err(|e| e.to_string())?;
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())
}

fn count(c: &Connection, sql: &str) -> Result<i64, String> {
    c.query_row(sql, [], |r| r.get(0))
        .map_err(|e| e.to_string())
}

/// Files with their media rows, by path.
pub fn files(c: &Connection) -> Result<Vec<FileRow>, String> {
    let mut st = c
        .prepare(
            "SELECT f.path, m.kind, m.title, m.year, m.lifecycle
             FROM files f LEFT JOIN media m ON m.id = f.media_id
             ORDER BY f.path",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| {
            Ok(FileRow {
                path: r.get(0)?,
                kind: r.get(1)?,
                title: r.get(2)?,
                year: r.get(3)?,
                lifecycle: r.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// File and media counts.
pub fn counts(c: &Connection) -> Result<Counts, String> {
    Ok(Counts {
        files: count(c, "SELECT count(*) FROM files")?,
        media: count(c, "SELECT count(*) FROM media WHERE status <> 'candidate'")?,
        candidates: count(c, "SELECT count(*) FROM media WHERE status = 'candidate'")?,
        files_without_media: count(c, "SELECT count(*) FROM files WHERE media_id IS NULL")?,
        schema: count(c, "PRAGMA user_version")?,
        labels: label_counts(c)?,
        files_probed: if has_table(c, "media_qualities") {
            count(
                c,
                "SELECT count(*) FROM media_qualities WHERE probed_at IS NOT NULL",
            )?
        } else {
            0
        },
        files_with_motion: if has_table(c, "media_qualities") {
            count(
                c,
                "SELECT count(*) FROM media_qualities WHERE motion_fraction IS NOT NULL",
            )?
        } else {
            0
        },
    })
}

fn show<T: std::fmt::Display>(v: &Option<T>) -> String {
    v.as_ref()
        .map_or_else(|| "-".to_string(), |x| x.to_string())
}

/// Plain text, same shape as the other windups' lists:
/// ```text
/// files: 2; media: 3; candidates: 12; files without media: 0
/// labels: movie 1, podcast 1, series 1; files probed: 2; with motion fraction: 1
///   path: /media/Mountain.mkv
///     kind: movie
///     title: Mountain
///     year: 2017
///     lifecycle: complete
/// ```
pub fn human(rows: &[FileRow], n: &Counts) -> String {
    let mut out = format!(
        "files: {}; media: {}; candidates: {}; files without media: {}\n",
        n.files, n.media, n.candidates, n.files_without_media
    );
    if behind(n) {
        let _ = writeln!(
            out,
            "labels: not available yet (catalog is on schema {}, this build is {}; `daniel status --upgrade` upgrades it)",
            n.schema,
            windups::db::latest_version()
        );
    } else {
        let labels: Vec<String> = n.labels.iter().map(|(l, k)| format!("{l} {k}")).collect();
        let _ = writeln!(
            out,
            "labels: {}; files probed: {}; with motion fraction: {}",
            if labels.is_empty() {
                "none".to_string()
            } else {
                labels.join(", ")
            },
            n.files_probed,
            n.files_with_motion
        );
    }
    for r in rows {
        let _ = writeln!(out, "  path: {}", r.path);
        let _ = writeln!(out, "    kind: {}", show(&r.kind));
        let _ = writeln!(out, "    title: {}", show(&r.title));
        let _ = writeln!(out, "    year: {}", show(&r.year));
        let _ = writeln!(out, "    lifecycle: {}", show(&r.lifecycle));
    }
    out
}

/// JSON: `{"v":1,"ok":true,"counts":{...},"files":[...]}`.
pub fn json(rows: &[FileRow], n: &Counts) -> String {
    let files: Vec<_> = rows
        .iter()
        .map(|r| {
            serde_json::json!({
                "path": r.path,
                "kind": r.kind,
                "title": r.title,
                "year": r.year,
                "lifecycle": r.lifecycle,
            })
        })
        .collect();
    serde_json::json!({
        "v": 1,
        "ok": true,
        "counts": {
            "files": n.files,
            "media": n.media,
            "candidates": n.candidates,
            "files_without_media": n.files_without_media,
            "labels": n.labels.iter().map(|(l, k)| (l.clone(), serde_json::json!(k))).collect::<serde_json::Map<_, _>>(),
            "files_probed": n.files_probed,
            "files_with_motion": n.files_with_motion,
        },
        "schema": n.schema,
        "schema_latest": windups::db::latest_version(),
        "files": files,
    })
    .to_string()
        + "\n"
}

/// Parse `[--db PATH] [-j]` and read media.db read-only.
pub fn run(args: &[String]) -> Result<String, String> {
    let (mut db, mut json_out, mut upgrade, mut dry_run) = (String::new(), false, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--db" => {
                db = it
                    .next()
                    .ok_or_else(|| format!("--db needs a path\n{}", usage()))?
                    .clone()
            }
            "-j" | "--json" => json_out = true,
            "--upgrade" => upgrade = true,
            // Status only reads, so a dry run is the same run.
            "--dry-run" | "-n" => dry_run = true,
            s => return Err(format!("unexpected argument: {s}\n{}", usage())),
        }
    }
    let path: PathBuf = if db.is_empty() {
        windups::Settings::load()?.database_path()
    } else {
        PathBuf::from(db)
    };
    // The one write: bring an older catalog up to this build's schema, when asked (not on a dry run).
    if upgrade && !dry_run && path.exists() {
        windups::db::open(&path).map_err(|e| format!("cannot upgrade {}: {e}", path.display()))?;
    }
    let Some(c) = crate::find::open_read_only(Path::new(&path))? else {
        let note = format!("no media.db yet ({})", path.display());
        return Ok(if json_out {
            serde_json::json!({"v": 1, "ok": true, "counts": {"files": 0, "media": 0, "candidates": 0, "files_without_media": 0}, "files": [], "note": note}).to_string() + "\n"
        } else {
            format!("{note}\nfiles: 0; media: 0; candidates: 0; files without media: 0\n")
        });
    };
    let rows = files(&c)?;
    let n = counts(&c)?;
    windups::base::diagnostics::db(
        &path,
        n.schema,
        windups::db::latest_version(),
        upgrade && !dry_run,
    );
    let (_, no_larry) = crate::catalog_id::report(&c);
    let mut out = if json_out {
        let mut v: serde_json::Value = serde_json::from_str(&json(&rows, &n)).unwrap_or_default();
        if no_larry {
            v["catalog_rebuilt"] = serde_json::Value::Bool(true);
            v["hint"] = crate::catalog_id::NO_HASHES_LINE.into();
        }
        v.to_string() + "\n"
    } else {
        human(&rows, &n)
    };
    if no_larry && !json_out {
        out.push_str(crate::catalog_id::NO_HASHES_LINE);
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(d: &tempfile::TempDir) -> PathBuf {
        let p = d.path().join("media.db");
        let c = windups::db::open(&p).unwrap();
        c.execute_batch(
            "INSERT INTO media(id, kind, title, year, lifecycle) VALUES (1, 'movie', 'Mountain', 2017, 'complete');
             INSERT INTO files(path, media_id) VALUES ('/media/Mountain.mkv', 1);
             INSERT INTO files(path) VALUES ('/media/loose.mkv');
             INSERT INTO media(kind, title, status, canonical_id) VALUES ('movie', 'Mountain Men', 'candidate', 1), ('movie', 'Mountain Three', 'candidate', 1);",
        )
        .unwrap();
        p
    }

    #[test]
    fn files_show_their_media_row_and_counts() {
        let d = tempfile::tempdir().unwrap();
        let p = fixture(&d);
        let c = crate::find::open_read_only(&p).unwrap().unwrap();
        let rows = files(&c).unwrap();
        let n = counts(&c).unwrap();
        assert_eq!(
            n,
            Counts {
                files: 2,
                media: 1,
                candidates: 2,
                files_without_media: 1,
                labels: Vec::new(),
                files_probed: 0,
                files_with_motion: 0,
                schema: windups::db::latest_version(),
            }
        );
        let text = human(&rows, &n);
        assert!(text.contains("  path: /media/Mountain.mkv\n    kind: movie\n    title: Mountain\n    year: 2017\n    lifecycle: complete"), "{text}");
        assert!(
            text.contains(
                "  path: /media/loose.mkv\n    kind: -\n    title: -\n    year: -\n    lifecycle: -"
            ),
            "{text}"
        );
        let j: serde_json::Value = serde_json::from_str(&json(&rows, &n)).unwrap();
        assert_eq!(j["counts"]["files"], 2);
        assert_eq!(j["files"][0]["kind"], "movie");
        assert!(j["files"][1]["kind"].is_null());
    }

    #[test]
    fn an_older_catalog_says_labels_are_not_available_instead_of_none_and_upgrade_fixes_it() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("old.db");
        {
            let mut c = rusqlite::Connection::open(&p).unwrap();
            windups::base::schema::migrate(
                &mut c,
                "media.db",
                &windups::db::MIGRATIONS_FOR_TESTS[..18],
            )
            .unwrap();
            c.execute_batch("INSERT INTO media(id, kind, title) VALUES (1, 'movie', 'Heat');")
                .unwrap();
        }
        let args = |extra: &[&str]| -> Vec<String> {
            ["--db", p.to_str().unwrap()]
                .iter()
                .chain(extra)
                .map(|s| s.to_string())
                .collect()
        };
        let before = run(&args(&[])).unwrap();
        assert!(
            before.contains("labels: not available yet (catalog is on schema 18"),
            "{before}"
        );
        assert!(
            run(&args(&["--upgrade", "--dry-run"]))
                .unwrap()
                .contains("not available yet")
        );
        let after = run(&args(&["--upgrade"])).unwrap();
        assert!(after.contains("labels: movie 1;"), "{after}");
    }

    #[test]
    fn status_is_read_only_and_does_not_create_media_db() {
        let d = tempfile::tempdir().unwrap();
        let p = fixture(&d);
        let before = std::fs::read(&p).unwrap();
        let out = run(&["--db".into(), p.display().to_string()]).unwrap();
        assert!(
            out.starts_with("files: 2; media: 1; candidates: 2; files without media: 1"),
            "{out}"
        );
        assert_eq!(std::fs::read(&p).unwrap(), before);
        let missing = d.path().join("absent").join("media.db");
        let out = run(&["--db".into(), missing.display().to_string()]).unwrap();
        assert!(out.starts_with("no media.db yet"), "{out}");
        assert!(!missing.exists());
    }
}

#[cfg(test)]
mod rebuilt_tests {
    use super::*;

    #[test]
    fn status_says_when_daniel_holds_no_larry_hashes_and_stops_once_he_does() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("media.db");
        drop(windups::db::open(&p).unwrap());
        let args = |j: bool| {
            let mut v = vec!["--db".to_string(), p.to_string_lossy().into_owned()];
            if j {
                v.push("-j".into());
            }
            v
        };
        let out = run(&args(false)).unwrap();
        assert!(
            out.ends_with("no Larry hashes yet: run larry sync --all\n"),
            "{out}"
        );
        assert!(!out.contains("catalog rebuilt"), "{out}");
        assert!(
            run(&args(true))
                .unwrap()
                .contains("\"catalog_rebuilt\":true")
        );
        // After a Larry record arrives the line goes away.
        let mut c = windups::db::open(&p).unwrap();
        crate::hashes::accept(
            &mut c,
            r#"{"type":"larry.hashes","file":{"path":"/a.jpg"},"hashes":[]}"#,
        )
        .unwrap();
        drop(c);
        let out = run(&args(false)).unwrap();
        assert!(!out.contains("catalog rebuilt"), "{out}");
        assert!(!run(&args(true)).unwrap().contains("catalog_rebuilt"));
    }

    #[test]
    fn a_recreated_catalog_gets_a_new_id_and_the_same_file_keeps_its_id() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("m.db");
        let id = |p: &std::path::Path| {
            let c = windups::db::open(p).unwrap();
            crate::catalog_id::catalog_id(&c).unwrap()
        };
        let first = id(&p);
        assert_eq!(id(&p), first);
        std::fs::remove_file(&p).unwrap();
        assert_ne!(id(&p), first, "a rebuilt catalog has a new id");
    }
}
