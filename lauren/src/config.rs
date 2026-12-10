//! Lauren's settings: shipped defaults (config/lauren.toml) overlaid by the user's file.
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// The shipped defaults, every setting documented.
pub const DEFAULT_CONFIG: &str = include_str!("../config/lauren.toml");

/// Everything Lauren reads from config.
#[derive(Deserialize, Debug, Clone)]
pub struct Config {
    /// The exiftool program and how it writes.
    pub exiftool: Exiftool,
    /// Which extensions get which tag family.
    pub formats: Formats,
    /// Cover art.
    pub art: Art,
    /// Tag limits.
    pub tags: Tags,
    /// Where Daniel's catalog is.
    pub daniel: Daniel,
    /// Folders never written in.
    pub safety: Safety,
}

/// `[exiftool]`
#[derive(Deserialize, Debug, Clone)]
pub struct Exiftool {
    /// A name on PATH or a full path.
    pub path: String,
    /// Keep exiftool's `<file>_original` backup.
    pub keep_original: bool,
}

/// `[formats]`
#[derive(Deserialize, Debug, Clone)]
pub struct Formats {
    /// Extensions written as QuickTime/MP4 ItemList tags.
    pub quicktime: Vec<String>,
    /// Extensions written as XMP.
    pub xmp: Vec<String>,
}

/// `[art]`
#[derive(Deserialize, Debug, Clone)]
pub struct Art {
    /// Embed the poster as cover art.
    pub embed: bool,
    /// Download a poster that has only a URL.
    pub fetch: bool,
    /// Download time limit.
    pub timeout_secs: u64,
    /// Largest image taken.
    pub max_bytes: u64,
}

/// `[tags]`
#[derive(Deserialize, Debug, Clone)]
pub struct Tags {
    /// Longest short description.
    pub description_max: usize,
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
    /// Folders never written in.
    pub read_only: Vec<String>,
    /// Seconds to wait for another windup's lock on a file.
    pub lock_wait_secs: u64,
    /// Seconds after which a leftover lock counts as stale.
    pub lock_stale_secs: u64,
}

impl Config {
    /// Defaults overlaid by `user` (or Lauren's own config.toml when None).
    pub fn load(user: Option<&Path>) -> Result<Self, String> {
        let own = windups::paths::windup_config("lauren");
        windups::base::overlay::load(DEFAULT_CONFIG, Some(user.unwrap_or(&own)), "lauren")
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
        assert_eq!(c.exiftool.path, "exiftool");
        assert!(c.formats.quicktime.iter().any(|e| e == "mp4"));
        assert!(!c.formats.xmp.iter().any(|e| e == "mkv"));
    }
}
