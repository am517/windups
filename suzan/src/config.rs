//! Suzan's settings: shipped defaults (config/suzan.toml) overlaid by the user's file.
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// The shipped defaults, every setting documented.
pub const DEFAULT_CONFIG: &str = include_str!("../config/suzan.toml");

/// Everything Suzan reads from config.
#[derive(Deserialize, Debug, Clone)]
pub struct Config {
    /// The library root.
    pub library: Library,
    /// Folder patterns per kind.
    pub layout: Layout,
    /// The undo log.
    pub undo: Undo,
    /// Daniel's files.
    pub daniel: Daniel,
    /// Folders never touched.
    pub safety: Safety,
}

/// `[library]`
#[derive(Deserialize, Debug, Clone)]
pub struct Library {
    /// The library folder.
    pub root: String,
}

/// `[layout]`: one pattern per kind (see config/suzan.toml for placeholders).
#[derive(Deserialize, Debug, Clone)]
pub struct Layout {
    /// Movies.
    pub movie: String,
    /// TV episodes.
    pub episode: String,
    /// Anything else identified.
    pub other: String,
    /// Not identified yet; empty = leave in place.
    pub unidentified: String,
}

/// `[undo]`
#[derive(Deserialize, Debug, Clone)]
pub struct Undo {
    /// The JSON Lines log; empty = undo.jsonl in Suzan's folder.
    pub log: String,
}

/// `[daniel]`
#[derive(Deserialize, Debug, Clone)]
pub struct Daniel {
    /// media.db; empty = the shared setting.
    pub media: String,
    /// tasks.db; empty = Daniel's own setting.
    pub tasks: String,
}

/// `[safety]`
#[derive(Deserialize, Debug, Clone)]
pub struct Safety {
    /// Folders never moved out of or into.
    pub read_only: Vec<String>,
}

impl Config {
    /// Defaults overlaid by `user` (or Suzan's own config.toml when None).
    pub fn load(user: Option<&Path>) -> Result<Self, String> {
        let own = windups::paths::windup_config("suzan");
        windups::base::overlay::load(DEFAULT_CONFIG, Some(user.unwrap_or(&own)), "suzan")
    }

    /// The library root, expanded.
    pub fn root(&self) -> PathBuf {
        windups::paths::expand(&self.library.root)
    }

    /// The undo log's path.
    pub fn undo_log(&self) -> PathBuf {
        if self.undo.log.trim().is_empty() {
            windups::base::layout::resolve(
                "suzan",
                &windups::base::layout::Probe::real("suzan", None),
            )
            .dir
            .join("undo.jsonl")
        } else {
            windups::paths::expand(&self.undo.log)
        }
    }

    /// Daniel's tasks database.
    pub fn tasks_db(&self) -> Result<PathBuf, String> {
        if !self.daniel.tasks.trim().is_empty() {
            return Ok(windups::paths::expand(&self.daniel.tasks));
        }
        let dc = daniel::config::Config::load(Some(&windups::paths::windup_config("daniel")))?;
        Ok(daniel::tasks::locate(
            &dc.tasks.path,
            &daniel::catalog::daniel_dir(),
        ))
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
        assert!(c.root().ends_with("Windups Library"));
        assert!(c.layout.episode.contains("{season:02}"));
        assert!(c.undo_log().ends_with("undo.jsonl"));
    }
}
