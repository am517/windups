//! Daniel's tweakables: config/daniel.toml, overlaid by the user's file.
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
/// Daniel's settings: shipped defaults overlaid by the user's file.
pub struct Config {
    /// When and how Daniel calls Walter.
    pub walter: WalterCfg,
    /// How much each kind of change counts toward an alert.
    pub importance: Importance,
    /// The `daniel serve` socket and frame size.
    pub serve: ServeCfg,
    /// Paths of the purpose catalogs.
    pub catalogs: CatalogsCfg,
    /// Whether personal records may be ingested yet.
    pub records: RecordsCfg,
    /// Mention storage and extractor limits.
    pub mentions: MentionsCfg,
    /// Defaults for `daniel find`.
    pub find: FindCfg,
    /// Defaults for `daniel connected`.
    pub connected: ConnectedCfg,
    /// Where the tasks database lives.
    pub tasks: TasksCfg,
    /// Which sources and channels get their dates checked.
    pub dates: DatesCfg,
    /// Sensitivity levels and each windup's clearance.
    pub sensitivity: SensitivityCfg,
}

/// `daniel connected`: hops walked, entries shown at most, and the catalogs whose mentions count.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct ConnectedCfg {
    /// How many hops to walk.
    pub depth: u32,
    /// Mentions shown at most.
    pub limit: usize,
    /// Catalogs whose mentions count; empty = the defaults.
    pub catalogs: Vec<String>,
}

/// `daniel find`: candidates shown at most, and the catalogs searched when none is named.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct FindCfg {
    /// Candidates shown at most.
    pub limit: usize,
    /// Catalogs searched when none is named.
    pub catalogs: Vec<String>,
}

/// Storing mentions: below `review_below` confidence a mention is stored for review; the extractor
/// is told about at most `known_limit` known entities, found from at most `max_query_words` words.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct MentionsCfg {
    /// Mentions below this confidence are stored for review.
    pub review_below: f64,
    /// Known entities told to the extractor, at most.
    pub known_limit: usize,
    /// Words used to look up known entities, at most.
    pub max_query_words: usize,
}

/// Where each purpose catalog lives; empty = `<catalog>.db` in Daniel's folder.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct CatalogsCfg {
    /// Path of the people catalog; empty = `people.db` in Daniel's folder.
    pub people: String,
    /// Path of the records catalog; empty = `records.db`.
    pub records: String,
    /// Path of the maps catalog; empty = `maps.db`.
    pub maps: String,
    /// Path of the photos catalog; empty = `photos.db`.
    pub photos: String,
}

/// Personal records: `ingest` stays false until Daniel is final.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct RecordsCfg {
    /// Whether personal records may be ingested. Stays false until Daniel is final.
    pub ingest: bool,
}

/// Date-trust rules: which entries get a date-check task for the date windup.
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct DatesCfg {
    /// What to do with an entry no rule matches: "check" or "trust".
    pub default: String,
    /// The rules, in priority order; the first match wins.
    pub rules: Vec<DateRule>,
}

impl Default for DatesCfg {
    fn default() -> Self {
        Self {
            default: "trust".into(),
            rules: Vec::new(),
        }
    }
}

/// One date-trust rule. Conditions left out match anything (name patterns use * and ?,
/// case-insensitive).
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct DateRule {
    /// A label for people.
    pub name: String,
    /// The site the entry came from (youtube, ...).
    pub site: String,
    /// The channel it came from.
    pub channel: String,
    /// "check" (the date windup looks into it) or "trust" (its stated dates stand).
    pub verdict: String,
}

/// Operational tasks database, apart from the catalogs. Empty path = `tasks.db` in Daniel's folder.
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct TasksCfg {
    /// Path of the tasks database; empty = `tasks.db` in Daniel's folder.
    pub path: String,
    /// The longest chain of tasks one task's completion may lead to before routing stops (a
    /// guard against loops).
    pub max_chain: usize,
}

impl Default for TasksCfg {
    fn default() -> Self {
        Self {
            path: String::new(),
            max_chain: 8,
        }
    }
}

/// DECIDED (Dec 3): three levels, default private. The owner assigns; windups only suggest.
/// Daniel enforces each windup's clearance on reads.
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct SensitivityCfg {
    /// When false, sensitivity is not enforced.
    pub enabled: bool,
    /// Level used when a record has none assigned.
    pub default_level: String,
    /// Each windup's clearance, by name.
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
/// The Unix socket `daniel serve` listens on, and the largest accepted frame.
pub struct ServeCfg {
    /// Socket path; empty = Daniel's default socket.
    pub socket: String,
    /// Largest accepted frame, in bytes.
    pub max_frame_bytes: usize,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
/// How much each kind of stored change counts toward alerting Walter.
pub struct Importance {
    /// Weight of a new entry.
    pub new_entry: u32,
    /// Weight of a stage or lifecycle change.
    pub stage_change: u32,
    /// Weight of an update to an existing entry.
    pub update: u32,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
/// When Daniel calls Walter, and the command he runs.
pub struct WalterCfg {
    /// When false, Daniel does not call Walter.
    pub enabled: bool,
    /// The command used to start Walter's patrol.
    pub command: Vec<String>,
    /// Call Walter after this many counted changes.
    pub max_changes: u32,
    /// Call Walter when accumulated importance reaches this.
    pub importance: u32,
    /// Call Walter after this many hours even if the other thresholds are not met.
    pub max_hours: f64,
}

const DEFAULTS: &str = include_str!("../config/daniel.toml");

impl Config {
    /// Shipped defaults, overlaid by `user` when that file can be read.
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
