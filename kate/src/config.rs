//! Kate's tweakables: `config/kate.toml`, overlaid by the user's file.
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
/// Kate's settings: shipped defaults overlaid by the user's file.
pub struct Config {
    pub archive: ArchiveCfg,
    pub embed: EmbedCfg,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
/// Where archived JPEG XL files go, and which local encoder writes them.
pub struct ArchiveCfg {
    /// Empty = `<kate data folder>/archive/`.
    pub dir: String,
    /// Local encoder binary. Empty = `cjxl`.
    pub encoder: String,
    /// Lossless JPEG recompression. Default true.
    pub lossless_jpeg: bool,
    /// Allow PNG and WebP to lossless JPEG XL from pixels. Default false.
    pub pixel_lossless: bool,
}

/// JPEG written for embedding in media files.
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct EmbedCfg {
    /// JPEG quality 1-100.
    pub jpeg_quality: u8,
    /// Longest side in pixels. 0 = do not resize.
    pub max_side: u32,
    /// Convert PNG sources to JPEG.
    pub png_to_jpeg: bool,
    /// Empty = `<kate data folder>/embed/`.
    pub dir: String,
}

impl Default for EmbedCfg {
    fn default() -> Self {
        Self {
            jpeg_quality: 90,
            max_side: 1000,
            png_to_jpeg: true,
            dir: String::new(),
        }
    }
}

impl Default for ArchiveCfg {
    fn default() -> Self {
        Self {
            dir: String::new(),
            encoder: "cjxl".into(),
            lossless_jpeg: true,
            pixel_lossless: false,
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

    /// Where embedded JPEG copies go.
    pub fn embed_dir(&self) -> PathBuf {
        if !self.embed.dir.is_empty() {
            return PathBuf::from(&self.embed.dir);
        }
        let layout = windups::base::layout::resolve(
            "kate",
            &windups::base::layout::Probe::real("kate", None),
        );
        layout.dir.join("embed")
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
