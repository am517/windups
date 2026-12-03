//! Daniel's tweakables: config/daniel.toml, overlaid by the user's file.
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Config {
    pub walter: WalterCfg,
    pub importance: Importance,
    pub serve: ServeCfg,
    pub catalogs: CatalogsCfg,
    pub records: RecordsCfg,
    pub mentions: MentionsCfg,
    pub find: FindCfg,
    pub connected: ConnectedCfg,
    pub tasks: TasksCfg,
    pub sensitivity: SensitivityCfg,
}

/// `daniel connected`: hops walked, entries shown at most, and the catalogs whose mentions count.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct ConnectedCfg {
    pub depth: u32,
    pub limit: usize,
    pub catalogs: Vec<String>,
}

/// `daniel find`: candidates shown at most, and the catalogs searched when none is named.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct FindCfg {
    pub limit: usize,
    pub catalogs: Vec<String>,
}

/// Storing mentions: below `review_below` confidence a mention is stored for review; the extractor
/// is told about at most `known_limit` known entities, found from at most `max_query_words` words.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct MentionsCfg {
    pub review_below: f64,
    pub known_limit: usize,
    pub max_query_words: usize,
}

/// Where each purpose catalog lives; empty = `<catalog>.db` in Daniel's folder.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct CatalogsCfg {
    pub people: String,
    pub records: String,
    pub maps: String,
    pub photos: String,
}

/// Personal records: `ingest` stays false until Daniel is final.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct RecordsCfg {
    pub ingest: bool,
}

/// Operational tasks database, apart from the catalogs. Empty path = `tasks.db` in Daniel's folder.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct TasksCfg {
    pub path: String,
}

/// DECIDED (Dec 3): three levels, default private. The owner assigns; windups only suggest.
/// Daniel enforces each windup's clearance on reads.
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct SensitivityCfg {
    pub enabled: bool,
    pub default_level: String,
    pub clearances: std::collections::BTreeMap<String, String>,
}

impl Default for SensitivityCfg {
    fn default() -> Self {
        let mut clearances = std::collections::BTreeMap::new();
        clearances.insert("julie".into(), "secret".into());
        clearances.insert("daniel".into(), "secret".into());
        Self {
            enabled: true,
            default_level: "private".into(),
            clearances,
        }
    }
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct ServeCfg {
    pub socket: String,
    pub max_frame_bytes: usize,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Importance {
    pub new_entry: u32,
    pub stage_change: u32,
    pub update: u32,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct WalterCfg {
    pub enabled: bool,
    pub command: Vec<String>,
    pub max_changes: u32,
    pub importance: u32,
    pub max_hours: f64,
}

const DEFAULTS: &str = include_str!("../config/daniel.toml");

impl Config {
    pub fn load(user: Option<&Path>) -> Result<Self, String> {
        let mut v: toml::Table = toml::from_str(DEFAULTS).map_err(|e| e.to_string())?;
        if let Some(t) = user.and_then(|p| std::fs::read_to_string(p).ok()) {
            let u: toml::Table = toml::from_str(&t).map_err(|e| e.to_string())?;
            for (k, x) in u {
                match (v.get_mut(&k), x) {
                    (Some(toml::Value::Table(a)), toml::Value::Table(b)) => a.extend(b),
                    (_, x) => {
                        v.insert(k, x);
                    }
                }
            }
        }
        toml::Value::Table(v).try_into().map_err(|e| e.to_string())
    }
}
