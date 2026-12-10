//! Cross-catalog link check: Walter only reports, by adding items to Julie's task list in the
//! operational tasks database (daniel_spec §12 Q12). He never writes the catalogs. `--dry-run`
//! prints what he would add and writes nothing.
use daniel::catalog::{self, Catalog};
use daniel::config::Config;
use daniel::tasks::{self, NewTask};
use rusqlite::Connection;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub catalog: String,
    pub record_id: i64,
    pub action: String,
}

/// Locations of the catalogs and the tasks database.
#[derive(Debug, Clone)]
pub struct Paths {
    pub media: PathBuf,
    pub people: PathBuf,
    pub maps: PathBuf,
    pub photos: PathBuf,
    pub tasks: PathBuf,
}

impl Paths {
    /// From Daniel's config and folder. `media` is the shared media.db path.
    pub fn from_daniel(cfg: &Config, dir: &Path, media: &Path) -> Self {
        Self {
            media: catalog::locate(Catalog::Media, &cfg.catalogs, dir, media),
            people: catalog::locate(Catalog::People, &cfg.catalogs, dir, media),
            maps: catalog::locate(Catalog::Maps, &cfg.catalogs, dir, media),
            photos: catalog::locate(Catalog::Photos, &cfg.catalogs, dir, media),
            tasks: tasks::locate(&cfg.tasks.path, dir),
        }
    }
}

/// Dangling cross-catalog links: a media credit whose person is missing, a photo whose place is
/// missing, or a mention whose entity is missing.
pub fn check(paths: &Paths) -> Result<Vec<Finding>, String> {
    let mut out = Vec::new();
    if paths.media.exists() && paths.people.exists() {
        let media = open_media(&paths.media)?;
        let people = catalog::open(Catalog::People, &paths.people)?;
        out.extend(missing_people(&media, &people)?);
    } else if paths.media.exists() {
        let media = open_media(&paths.media)?;
        // Credits exist but there is no people catalog yet: every credit is dangling.
        out.extend(all_credits_dangling(&media)?);
    }
    if paths.photos.exists() && paths.maps.exists() {
        let photos = catalog::open(Catalog::Photos, &paths.photos)?;
        let maps = catalog::open(Catalog::Maps, &paths.maps)?;
        out.extend(missing_places(&photos, &maps)?);
    } else if paths.photos.exists() {
        let photos = catalog::open(Catalog::Photos, &paths.photos)?;
        out.extend(all_places_dangling(&photos)?);
    }
    if paths.people.exists() {
        let people = catalog::open(Catalog::People, &paths.people)?;
        out.extend(missing_mention_entities(&people)?);
    }
    Ok(out)
}

fn open_media(path: &Path) -> Result<Connection, String> {
    windups::db::open(path)
}

fn missing_people(media: &Connection, people: &Connection) -> Result<Vec<Finding>, String> {
    let rows = query_triples(
        media,
        "SELECT media_id, person_id, role FROM media_people ORDER BY media_id, person_id",
    )?;
    let mut out = Vec::new();
    for (media_id, person_id, role) in rows {
        if !exists(
            people,
            "SELECT 1 FROM people_entities WHERE id = ?1",
            person_id,
        )? {
            out.push(Finding {
                catalog: "media".into(),
                record_id: media_id,
                action: format!(
                    "dangling people link: media {media_id} -> person {person_id} (role {role})"
                ),
            });
        }
    }
    Ok(out)
}

fn all_credits_dangling(media: &Connection) -> Result<Vec<Finding>, String> {
    let rows = query_triples(
        media,
        "SELECT media_id, person_id, role FROM media_people ORDER BY media_id, person_id",
    )?;
    Ok(rows
        .into_iter()
        .map(|(media_id, person_id, role)| Finding {
            catalog: "media".into(),
            record_id: media_id,
            action: format!(
                "dangling people link: media {media_id} -> person {person_id} (role {role})"
            ),
        })
        .collect())
}

fn missing_places(photos: &Connection, maps: &Connection) -> Result<Vec<Finding>, String> {
    let mut st = photos
        .prepare("SELECT id, place_feature_id FROM photos_items WHERE place_feature_id IS NOT NULL ORDER BY id")
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (photo_id, place_id) in rows {
        if !exists(maps, "SELECT 1 FROM maps_features WHERE id = ?1", place_id)? {
            out.push(Finding {
                catalog: "photos".into(),
                record_id: photo_id,
                action: format!("dangling place link: photo {photo_id} -> maps feature {place_id}"),
            });
        }
    }
    Ok(out)
}

fn all_places_dangling(photos: &Connection) -> Result<Vec<Finding>, String> {
    let mut st = photos
        .prepare("SELECT id, place_feature_id FROM photos_items WHERE place_feature_id IS NOT NULL ORDER BY id")
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|(photo_id, place_id)| Finding {
            catalog: "photos".into(),
            record_id: photo_id,
            action: format!("dangling place link: photo {photo_id} -> maps feature {place_id}"),
        })
        .collect())
}

fn missing_mention_entities(people: &Connection) -> Result<Vec<Finding>, String> {
    let mut st = people
        .prepare(
            "SELECT id, entity_id, catalog, record_id FROM people_mentions
             WHERE entity_id IS NOT NULL ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (_id, entity_id, catalog, record_id) in rows {
        if !exists(
            people,
            "SELECT 1 FROM people_entities WHERE id = ?1",
            entity_id,
        )? {
            out.push(Finding {
                catalog,
                record_id,
                action: format!("dangling mention: record {record_id} -> person {entity_id}"),
            });
        }
    }
    Ok(out)
}

fn query_triples(c: &Connection, sql: &str) -> Result<Vec<(i64, i64, String)>, String> {
    let mut st = c.prepare(sql).map_err(|e| e.to_string())?;
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

fn exists(c: &Connection, sql: &str, id: i64) -> Result<bool, String> {
    use rusqlite::OptionalExtension;
    Ok(c.query_row(sql, [id], |_| Ok(()))
        .optional()
        .map_err(|e| e.to_string())?
        .is_some())
}

fn already_open(tasks: &Connection, f: &Finding) -> Result<bool, String> {
    let n: i64 = tasks
        .query_row(
            "SELECT count(*) FROM tasks
             WHERE assigned_to = 'julie' AND status IN ('pending', 'logged')
               AND catalog = ?1 AND record_id = ?2 AND action = ?3",
            rusqlite::params![f.catalog, f.record_id, f.action],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(n > 0)
}

/// Checks the catalogs and reports each new finding to Julie's task list. `--dry-run` writes nothing.
pub fn report(paths: &Paths, dry_run: bool) -> Result<String, String> {
    let findings = check(paths)?;
    if findings.is_empty() {
        return Ok("no dangling cross-catalog links\n".into());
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
                    kind: "julie",
                    assigned_to: "julie",
                    action: &f.action,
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
            "dry run: would add {} item(s) to Julie's task list:\n",
            findings.len()
        )
    } else {
        format!("added {added} item(s) to Julie's task list, {skipped} already open:\n")
    };
    for f in &findings {
        out.push_str(&format!(
            "  [{} #{}] {}\n",
            f.catalog, f.record_id, f.action
        ));
    }
    Ok(out)
}

/// `walter links [--dry-run] [--media PATH] [--dir PATH]`: check and report.
pub fn cli(args: &[String]) -> Result<String, String> {
    let mut dry_run = false;
    let mut media = None;
    let mut dir = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or(format!("{a} needs a path"));
        match a.as_str() {
            "--dry-run" | "-n" => dry_run = true,
            "--media" => media = Some(PathBuf::from(val()?)),
            "--dir" => dir = Some(PathBuf::from(val()?)),
            s if s.starts_with('-') => return Err(format!("unknown argument: {s}")),
            s => return Err(format!("unexpected argument: {s}")),
        }
    }
    let dir = dir.unwrap_or_else(catalog::daniel_dir);
    let cfg = Config::load(Some(&windups::paths::windup_config("daniel"))).unwrap_or_default();
    let media = media.unwrap_or_else(|| dir.join("media.db"));
    let paths = Paths::from_daniel(&cfg, &dir, &media);
    let links = report(&paths, dry_run)?;
    let subs = crate::subtitles::report(&paths, dry_run)?;
    Ok(links + &subs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use daniel::credits::{self, Credit};
    use daniel::people;
    use daniel::photos::{self, Item};

    fn setup() -> (tempfile::TempDir, Paths, Connection, Connection) {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths {
            media: d.path().join("media.db"),
            people: d.path().join("people.db"),
            maps: d.path().join("maps.db"),
            photos: d.path().join("photos.db"),
            tasks: d.path().join("tasks.db"),
        };
        let media = windups::db::open(&paths.media).unwrap();
        let people_db = catalog::open(Catalog::People, &paths.people).unwrap();
        let _maps = catalog::open(Catalog::Maps, &paths.maps).unwrap();
        let _photos = catalog::open(Catalog::Photos, &paths.photos).unwrap();
        (d, paths, media, people_db)
    }

    #[test]
    fn a_dangling_credit_is_reported_to_julie_and_a_dry_run_writes_nothing() {
        let (_d, paths, media, people_db) = setup();
        media
            .execute(
                "INSERT INTO media(kind, title) VALUES ('movie', 'A Film')",
                [],
            )
            .unwrap();
        let media_id = media.last_insert_rowid();
        let jane = people::add_entity(&people_db, "person", "Jane Doe", None, "test").unwrap();
        credits::link(
            &media,
            &people_db,
            &Credit {
                media_id,
                person_id: jane,
                role: "director".into(),
                character: String::new(),
                ord: None,
                source: "test".into(),
            },
        )
        .unwrap();
        // A credit whose person was never created (id that does not exist).
        media
            .execute(
                "INSERT INTO media_people(media_id, person_id, role, character, source)
                 VALUES (?1, 999, 'actor', '', 'test')",
                [media_id],
            )
            .unwrap();

        let dry = report(&paths, true).unwrap();
        assert!(dry.starts_with("dry run: would add 1 item"), "{dry}");
        assert!(dry.contains("person 999"), "{dry}");
        assert!(
            !paths.tasks.exists(),
            "a dry run does not create the tasks database"
        );

        let written = report(&paths, false).unwrap();
        assert!(written.starts_with("added 1 item"), "{written}");
        let again = report(&paths, false).unwrap();
        assert!(
            again.contains("0 item") || again.contains("already open"),
            "{again}"
        );
        let tasks_db = tasks::open(&paths.tasks).unwrap();
        let n: i64 = tasks_db
            .query_row(
                "SELECT count(*) FROM tasks WHERE assigned_to = 'julie' AND status = 'pending'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);

        // A photo pointing at a missing maps feature is also reported.
        let photos = catalog::open(Catalog::Photos, &paths.photos).unwrap();
        photos::add_item(
            &photos,
            &Item {
                kind: "photo",
                place_feature_id: Some(42),
                ..Item::default()
            },
        )
        .unwrap();
        let found = check(&paths).unwrap();
        assert!(
            found
                .iter()
                .any(|f| f.catalog == "photos" && f.action.contains("maps feature 42")),
            "{found:?}"
        );
    }
}
