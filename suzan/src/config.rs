//! Suzan's settings: shipped defaults (config/suzan.toml) overlaid by the user's file.
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// The shipped defaults, every setting documented.
pub const DEFAULT_CONFIG: &str = include_str!("../config/suzan.toml");

/// Everything Suzan reads from config.
#[derive(Deserialize, Debug, Clone)]
pub struct Config {
    /// Watch folders and timing.
    pub watch: Watch,
    /// Daniel's files.
    pub daniel: Daniel,
}

/// `[watch]`
#[derive(Deserialize, Debug, Clone)]
pub struct Watch {
    /// Folders `suzan watch` looks in.
    pub folders: Vec<String>,
    /// Seconds a file's size and mtime must hold still.
    pub stable_secs: u64,
    /// Seconds between looks.
    pub poll_secs: u64,
    /// Longest wait for a growing file in `suzan add`.
    pub max_wait_secs: u64,
    /// File name patterns never registered.
    pub ignore: Vec<String>,
}

/// `[daniel]`
#[derive(Deserialize, Debug, Clone)]
pub struct Daniel {
    /// media.db; empty = the shared setting.
    pub media: String,
    /// tasks.db; empty = Daniel's own setting.
    pub tasks: String,
}

impl Config {
    /// Defaults overlaid by `user` (or Suzan's own config.toml when None).
    pub fn load(user: Option<&Path>) -> Result<Self, String> {
        let own = windups::paths::windup_config("suzan");
        windups::base::overlay::load(DEFAULT_CONFIG, Some(user.unwrap_or(&own)), "suzan")
    }

    /// The watch folders, expanded.
    pub fn folders(&self) -> Vec<PathBuf> {
        self.watch
            .folders
            .iter()
            .map(|p| windups::paths::expand(p))
            .collect()
    }

    /// Daniel's tasks database and his routing loop guard.
    pub fn tasks(&self) -> Result<(PathBuf, usize), String> {
        let dc = daniel::config::Config::load(Some(&windups::paths::windup_config("daniel")))
            .map(|c| c.tasks)
            .unwrap_or_default();
        let path = if self.daniel.tasks.trim().is_empty() {
            daniel::tasks::locate(&dc.path, &daniel::catalog::daniel_dir())
        } else {
            windups::paths::expand(&self.daniel.tasks)
        };
        Ok((path, dc.max_chain))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_shipped_config_parses() {
        let c = super::Config::load(Some(std::path::Path::new("/nonexistent"))).unwrap();
        assert!(c.watch.ignore.iter().any(|p| p == "*.crdownload"));
        assert!(c.folders().is_empty());
    }
}
