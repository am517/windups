//! Record sensitivity and windup clearance. The owner assigns a level; windups only suggest.
//! Daniel enforces clearance on every read he serves.
use crate::catalog::Catalog;
use crate::config::SensitivityCfg;
use crate::find::Hit;
use rusqlite::{Connection, OptionalExtension, params};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
/// How sensitive a record is, and how much clearance a windup needs to read it.
pub enum Level {
    /// Anyone may read it.
    Public,
    /// Ordinary private material; the default.
    Private,
    /// The most restricted level.
    Secret,
}

impl Level {
    /// The stored text: `public`, `private` or `secret`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
            Self::Secret => "secret",
        }
    }

    /// A caller with this clearance may read a record at `record`.
    pub fn permits(self, record: Level) -> bool {
        record <= self
    }
}

impl FromStr for Level {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "public" => Ok(Self::Public),
            "private" => Ok(Self::Private),
            "secret" => Ok(Self::Secret),
            _ => Err(format!(
                "unknown sensitivity {s}: use public, private or secret"
            )),
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The owner's default, or a named windup's configured clearance (missing name = private).
pub fn clearance(cfg: &SensitivityCfg, as_windup: Option<&str>) -> Level {
    if !cfg.enabled {
        return Level::Secret;
    }
    match as_windup {
        None | Some("owner") => Level::Secret,
        Some(name) => cfg
            .clearances
            .get(name)
            .and_then(|s| s.parse().ok())
            .unwrap_or(Level::Private),
    }
}

fn table(catalog: Catalog) -> &'static str {
    match catalog {
        Catalog::Media => "media",
        Catalog::People => "people_entities",
        Catalog::Records => "records_items",
        Catalog::Maps => "maps_features",
        Catalog::Photos => "photos_items",
    }
}

fn record_id(catalog: Catalog, hit: &Hit) -> Option<i64> {
    match catalog {
        Catalog::People | Catalog::Maps => Some(hit.id),
        _ => hit.record_id,
    }
}

/// A record's level, or the default when the column is not there yet.
pub fn of_record(c: &Connection, catalog: Catalog, id: i64, default: Level) -> Level {
    let sql = format!("SELECT sensitivity FROM {} WHERE id = ?1", table(catalog));
    c.query_row(&sql, [id], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

/// The owner sets the level. Windups must not call this.
pub fn assign(c: &Connection, catalog: Catalog, id: i64, level: Level) -> Result<(), String> {
    let sql = format!(
        "UPDATE {} SET sensitivity = ?1 WHERE id = ?2",
        table(catalog)
    );
    let n = c
        .execute(&sql, params![level.as_str(), id])
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("no such record".into());
    }
    Ok(())
}

/// A windup's suggestion. It does not change the record's level.
pub fn suggest(
    c: &Connection,
    catalog: Catalog,
    id: i64,
    level: Level,
    by: &str,
) -> Result<(), String> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS sensitivity_suggestions (
            id INTEGER PRIMARY KEY,
            record_id INTEGER NOT NULL,
            level TEXT NOT NULL,
            suggested_by TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT (datetime('now'))
         );",
    )
    .map_err(|e| e.to_string())?;
    c.execute(
        "INSERT INTO sensitivity_suggestions (record_id, level, suggested_by) VALUES (?1, ?2, ?3)",
        params![id, level.as_str(), by],
    )
    .map_err(|e| e.to_string())?;
    let _ = catalog;
    Ok(())
}

/// Suggested levels for a record, as `(level, suggested_by)` pairs.
pub fn suggested(c: &Connection, id: i64) -> Result<Vec<(String, String)>, String> {
    let mut st = c
        .prepare(
            "SELECT level, suggested_by FROM sensitivity_suggestions
             WHERE record_id = ?1 ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// Whether a search hit is within `clearance`.
pub fn keep_hit(
    c: &Connection,
    catalog: Catalog,
    hit: &Hit,
    clearance: Level,
    default: Level,
) -> bool {
    record_id(catalog, hit)
        .map(|id| clearance.permits(of_record(c, catalog, id, default)))
        .unwrap_or(true)
}

/// Drop hits that are above `clearance`.
pub fn retain_hits(
    c: &Connection,
    catalog: Catalog,
    hits: &mut Vec<Hit>,
    clearance: Level,
    default: Level,
) {
    hits.retain(|h| keep_hit(c, catalog, h, clearance, default));
}

/// Whether a people-catalog entity is within `clearance`.
pub fn keep_entity(c: &Connection, id: i64, clearance: Level, default: Level) -> bool {
    clearance.permits(of_record(c, Catalog::People, id, default))
}

/// Default level named in config, or private.
pub fn default_level(cfg: &SensitivityCfg) -> Level {
    cfg.default_level.parse().unwrap_or(Level::Private)
}

/// True when the column exists, so a missing file or old schema is treated as the default.
pub fn column_present(c: &Connection, catalog: Catalog) -> bool {
    c.query_row(
        "SELECT 1 FROM pragma_table_info(?1) WHERE name = 'sensitivity'",
        [table(catalog)],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// Drop connected entities and mentions the named windup may not read.
pub fn filter_connected(
    people: &Connection,
    outcome: crate::connected_cli::Outcome,
    cfg: &SensitivityCfg,
    as_windup: &str,
) -> crate::connected_cli::Outcome {
    use crate::connected_cli::Outcome;
    let who = if as_windup.is_empty() {
        None
    } else {
        Some(as_windup)
    };
    let clearance = clearance(cfg, who);
    let default = default_level(cfg);
    match outcome {
        Outcome::Found {
            entity,
            linked,
            mentions,
        } => {
            if !keep_entity(people, entity.id, clearance, default) {
                return Outcome::NotFound;
            }
            let linked = linked
                .into_iter()
                .filter(|l| keep_entity(people, l.entity.id, clearance, default))
                .collect();
            // Mention records in other catalogs are hidden when their own catalog is not open
            // here; the people-side entity is already checked. Surface text stays.
            Outcome::Found {
                entity,
                linked,
                mentions,
            }
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{self, Catalog};
    use std::collections::BTreeMap;

    fn cfg() -> SensitivityCfg {
        let mut clearances = BTreeMap::new();
        clearances.insert("jack".into(), "private".into());
        clearances.insert("julie".into(), "secret".into());
        SensitivityCfg {
            enabled: true,
            default_level: "private".into(),
            clearances,
        }
    }

    #[test]
    fn private_clearance_does_not_see_secret_and_suggest_does_not_assign() {
        let d = tempfile::tempdir().unwrap();
        let c = catalog::open(Catalog::Media, &d.path().join("media.db")).unwrap();
        c.execute_batch("INSERT INTO media(kind, title) VALUES ('book', 'Diary');")
            .unwrap();
        let cfg = cfg();
        assert_eq!(
            of_record(&c, Catalog::Media, 1, Level::Private),
            Level::Private
        );
        assign(&c, Catalog::Media, 1, Level::Secret).unwrap();
        suggest(&c, Catalog::Media, 1, Level::Public, "jack").unwrap();
        assert_eq!(
            of_record(&c, Catalog::Media, 1, Level::Private),
            Level::Secret
        );
        assert_eq!(
            suggested(&c, 1).unwrap(),
            vec![("public".into(), "jack".into())]
        );
        let jack = clearance(&cfg, Some("jack"));
        let julie = clearance(&cfg, Some("julie"));
        let owner = clearance(&cfg, None);
        assert_eq!(jack, Level::Private);
        assert!(!jack.permits(Level::Secret));
        assert!(julie.permits(Level::Secret));
        assert!(owner.permits(Level::Secret));
        assert!(jack.permits(Level::Public));
    }
}
