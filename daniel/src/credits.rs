//! Links from a media work to a person in the people catalog, with a role. Person details live
//! only in the people catalog (daniel_spec §12). The older media.db `entities` rows can be copied
//! over; they are never silently merged.
use rusqlite::{Connection, OptionalExtension, params};

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

/// A credit: this person (people catalog id) has `role` on this media work, optionally as
/// `character`, in billing order `ord`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credit {
    /// The media work.
    pub media_id: i64,
    /// The person in the people catalog.
    pub person_id: i64,
    /// The role (director, actor, …).
    pub role: String,
    /// The character name, when the role is a performance.
    pub character: String,
    /// Billing order, when known.
    pub ord: Option<i64>,
    /// Which source provided this credit.
    pub source: String,
}

/// Records a link. The person must already exist. Adding the same link again is a no-op.
pub fn link(media: &Connection, people: &Connection, c: &Credit) -> Result<(), String> {
    if c.role.trim().is_empty() {
        return Err("role_empty: a credit needs a role".into());
    }
    let known: Option<i64> = people
        .query_row(
            "SELECT id FROM people_entities WHERE id = ?1",
            [c.person_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    if known.is_none() {
        return Err(format!("person_not_found: people entity {}", c.person_id));
    }
    media
        .execute(
            "INSERT INTO media_people(media_id, person_id, role, character, ord, source)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(media_id, person_id, role, character) DO NOTHING",
            params![
                c.media_id,
                c.person_id,
                c.role.trim(),
                c.character,
                c.ord,
                c.source
            ],
        )
        .map_err(err)?;
    Ok(())
}

/// Copies person and organization rows from media.db `entities` into the people catalog and
/// rewrites their `media_entities` links as `media_people`. Idempotent: a second run updates
/// nothing already copied. Other entity kinds are skipped. Old tables are left in place.
pub fn migrate_entities(media: &Connection, people: &Connection) -> Result<u64, String> {
    let mut st = media
        .prepare(
            "SELECT id, kind, name, IFNULL(original_name, ''), IFNULL(source, '')
             FROM entities WHERE kind IN ('person', 'organization')",
        )
        .map_err(err)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    let mut copied = 0u64;
    for (old_id, kind, name, original, source) in rows {
        let mark = format!("media:entities:{old_id}");
        let person_id = match existing(people, &mark, &kind, &name)? {
            Some(id) => id,
            None => {
                let id = crate::people::add_entity(people, &kind, &name, None, &mark)?;
                if !original.is_empty() && original != name {
                    crate::people::add_alias(people, id, &original, "", &mark)?;
                }
                copy_external_ids(media, people, old_id, id)?;
                copied += 1;
                id
            }
        };
        let mut links = media
            .prepare(
                "SELECT media_id, role, character, ord, IFNULL(source, '')
                 FROM media_entities WHERE entity_id = ?1",
            )
            .map_err(err)?;
        let credits = links
            .query_map([old_id], |r| {
                Ok(Credit {
                    media_id: r.get(0)?,
                    person_id,
                    role: r.get(1)?,
                    character: r.get(2)?,
                    ord: r.get(3)?,
                    source: {
                        let s: String = r.get(4)?;
                        if s.is_empty() { mark.clone() } else { s }
                    },
                })
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        for c in credits {
            link(media, people, &c)?;
        }
        let _ = source; // kept on the people row via mark
    }
    Ok(copied)
}

fn existing(
    people: &Connection,
    mark: &str,
    kind: &str,
    name: &str,
) -> Result<Option<i64>, String> {
    people
        .query_row(
            "SELECT id FROM people_entities WHERE source = ?1 AND kind = ?2 AND name = ?3",
            params![mark, kind, name],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)
}

fn copy_external_ids(
    media: &Connection,
    people: &Connection,
    old_id: i64,
    person_id: i64,
) -> Result<(), String> {
    let mut st = media
        .prepare("SELECT source, scope, value FROM external_ids WHERE entity_id = ?1")
        .map_err(err)?;
    let ids = st
        .query_map([old_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    for (source, scope, value) in ids {
        // add_external_id proposes rather than merging if the id already exists.
        let _ = crate::people::add_external_id(people, person_id, &source, &scope, &value);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{self, Catalog};
    use crate::people;

    fn media_with(
        title: &str,
        entity: &str,
        kind: &str,
        role: &str,
    ) -> (tempfile::TempDir, Connection, i64, i64) {
        let d = tempfile::tempdir().unwrap();
        let c = windups::db::open(&d.path().join("media.db")).unwrap();
        c.execute(
            "INSERT INTO media(kind, title) VALUES ('movie', ?1)",
            [title],
        )
        .unwrap();
        let media_id = c.last_insert_rowid();
        c.execute(
            "INSERT INTO entities(kind, name, source) VALUES (?1, ?2, 'fixture')",
            params![kind, entity],
        )
        .unwrap();
        let entity_id = c.last_insert_rowid();
        c.execute(
            "INSERT INTO media_entities(media_id, entity_id, role, character, ord, source)
             VALUES (?1, ?2, ?3, '', 1, 'fixture')",
            params![media_id, entity_id, role],
        )
        .unwrap();
        (d, c, media_id, entity_id)
    }

    #[test]
    fn a_credit_is_a_link_with_a_role_and_entities_copy_over_once() {
        let (_d, media, media_id, _old) = media_with("A Film", "Jane Doe", "person", "director");
        let pdir = tempfile::tempdir().unwrap();
        let people_db = catalog::open(Catalog::People, &pdir.path().join("people.db")).unwrap();
        let jane = people::add_entity(&people_db, "person", "Jane Doe", None, "test").unwrap();
        link(
            &media,
            &people_db,
            &Credit {
                media_id,
                person_id: jane,
                role: "director".into(),
                character: String::new(),
                ord: Some(1),
                source: "test".into(),
            },
        )
        .unwrap();
        link(
            &media,
            &people_db,
            &Credit {
                media_id,
                person_id: jane,
                role: "director".into(),
                character: String::new(),
                ord: Some(1),
                source: "test".into(),
            },
        )
        .unwrap();
        let n: i64 = media
            .query_row("SELECT count(*) FROM media_people", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        assert!(
            link(
                &media,
                &people_db,
                &Credit {
                    media_id,
                    person_id: 99999,
                    role: "actor".into(),
                    character: String::new(),
                    ord: None,
                    source: "test".into(),
                },
            )
            .unwrap_err()
            .starts_with("person_not_found")
        );

        let (_d2, media2, media_id2, _) = media_with("A Film", "Jane Doe", "person", "actor");
        let copied = migrate_entities(&media2, &people_db).unwrap();
        assert_eq!(copied, 1);
        assert_eq!(
            migrate_entities(&media2, &people_db).unwrap(),
            0,
            "second run is a no-op"
        );
        let (person_id, role): (i64, String) = media2
            .query_row(
                "SELECT person_id, role FROM media_people WHERE media_id = ?1",
                [media_id2],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(role, "actor");
        let name: String = people_db
            .query_row(
                "SELECT name FROM people_entities WHERE id = ?1",
                [person_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(name, "Jane Doe");
    }
}
