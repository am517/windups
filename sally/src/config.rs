//! Sally's settings: shipped defaults (config/sally.toml) overlaid by the user's file.
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// The shipped defaults, every setting documented.
pub const DEFAULT_CONFIG: &str = include_str!("../config/sally.toml");

/// Everything Sally reads from config.
#[derive(Deserialize, Debug, Clone)]
pub struct Config {
    /// Her rules database and first-run suggestions.
    pub rules: Rules,
    /// The undo log.
    pub undo: Undo,
    /// Daniel's files.
    pub daniel: Daniel,
    /// Folders never touched.
    pub safety: Safety,
}

/// `[rules]`
#[derive(Deserialize, Debug, Clone)]
pub struct Rules {
    /// sally.db; empty = in Sally's folder.
    pub database: String,
    /// The fallback template suggested on first run.
    pub suggest_fallback: String,
    /// The Unsorted folder name suggested on first run.
    pub suggest_unsorted: String,
}

/// `[undo]`
#[derive(Deserialize, Debug, Clone)]
pub struct Undo {
    /// The JSON Lines log; empty = undo.jsonl in Sally's folder.
    pub log: String,
}

/// `[daniel]`
#[derive(Deserialize, Debug, Clone)]
pub struct Daniel {
    /// media.db; empty = the shared setting.
    pub media: String,
}

/// `[safety]`
#[derive(Deserialize, Debug, Clone)]
pub struct Safety {
    /// Folders never moved out of or into.
    pub read_only: Vec<String>,
    /// Seconds to wait for another windup's lock on a file.
    pub lock_wait_secs: u64,
    /// Seconds after which a leftover lock counts as stale.
    pub lock_stale_secs: u64,
}

fn dir() -> PathBuf {
    windups::base::layout::resolve("sally", &windups::base::layout::Probe::real("sally", None)).dir
}

fn or_in_dir(set: &str, name: &str) -> PathBuf {
    if set.trim().is_empty() {
        dir().join(name)
    } else {
        windups::paths::expand(set)
    }
}

impl Config {
    /// Defaults overlaid by `user` (or Sally's own config.toml when None).
    pub fn load(user: Option<&Path>) -> Result<Self, String> {
        let own = windups::paths::windup_config("sally");
        windups::base::overlay::load(DEFAULT_CONFIG, Some(user.unwrap_or(&own)), "sally")
    }

    /// The undo log's path.
    pub fn undo_log(&self) -> PathBuf {
        or_in_dir(&self.undo.log, "undo.jsonl")
    }

    /// The rules database's path.
    pub fn rules_db(&self) -> PathBuf {
        or_in_dir(&self.rules.database, "sally.db")
    }

    /// The read-only folders, expanded.
    pub fn read_only(&self) -> Vec<PathBuf> {
        self.safety
            .read_only
            .iter()
            .map(|p| windups::paths::expand(p))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_shipped_config_parses() {
        let c = super::Config::load(Some(std::path::Path::new("/nonexistent"))).unwrap();
        assert!(
            c.rules
                .suggest_fallback
                .contains("{century}/{decade}/{year}")
        );
        assert!(c.undo_log().ends_with("undo.jsonl"));
        assert!(c.rules_db().ends_with("sally.db"));
    }
}
