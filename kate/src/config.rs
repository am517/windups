//! Kate's tweakables: `config/kate.toml`, overlaid by the user's file.
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Config {
    pub archive: ArchiveCfg,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct ArchiveCfg {
    /// Empty = `<kate data folder>/archive/`.
    pub dir: String,
    /// Local encoder binary. Empty = `cjxl`.
    pub encoder: String,
    /// Lossless JPEG recompression. Default true.
    pub lossless_jpeg: bool,
}

impl Default for ArchiveCfg {
    fn default() -> Self {
        Self {
            dir: String::new(),
            encoder: "cjxl".into(),
            lossless_jpeg: true,
        }
    }
}

const DEFAULTS: &str = include_str!("../config/kate.toml");

impl Config {
    /// Shipped defaults, overlaid by `user` when that file exists.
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

    /// Where archived JPEG XL files go. Configured `archive.dir`, else `<kate folder>/archive`.
    pub fn archive_dir(&self) -> PathBuf {
        if !self.archive.dir.is_empty() {
            return PathBuf::from(&self.archive.dir);
        }
        let layout = windups::base::layout::resolve(
            "kate",
            &windups::base::layout::Probe::real("kate", None),
        );
        layout.dir.join("archive")
    }

    pub fn encoder(&self) -> &str {
        if self.archive.encoder.is_empty() {
            "cjxl"
        } else {
            &self.archive.encoder
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_defaults_keep_lossless_jpeg_and_cjxl() {
        let c = Config::load(None).unwrap();
        assert!(c.archive.lossless_jpeg);
        assert_eq!(c.encoder(), "cjxl");
        assert!(c.archive.dir.is_empty());
    }
}
