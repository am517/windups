//! Kate, the image windup. Converts artwork: JPEG for embedding in media files (players read it
//! everywhere), JPEG XL for the archive (smaller, lossless from JPEG).
//!
//! `kate archive` stores a JPEG as lossless JPEG XL with a local `cjxl`. The source is never
//! altered. Non-JPEG sources are refused until that choice is decided. The archive folder defaults
//! to `<kate data folder>/archive` and is set with `[archive] dir`.
use std::path::{Path, PathBuf};

pub mod archive;
pub mod cli;
pub mod config;
pub mod embed;
pub mod list;

pub const PROFILE: &str = include_str!("../PROFILE.toml");

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    /// For embedding in media files.
    EmbedJpeg,
    /// For the image archive.
    ArchiveJxl,
}

pub trait Converter {
    fn convert(&self, src: &Path, to: Target) -> Result<PathBuf, String>;
}

/// Stub: converts nothing yet. The archive path is `kate archive` (see `archive`).
pub struct NoConverter;

impl Converter for NoConverter {
    fn convert(&self, src: &Path, to: Target) -> Result<PathBuf, String> {
        Err(format!(
            "kate: {:?} of {} not implemented yet",
            to,
            src.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn stub_refuses_plainly() {
        use super::*;
        assert!(
            NoConverter
                .convert(Path::new("a.png"), Target::ArchiveJxl)
                .is_err()
        );
        assert!(PROFILE.contains("name = \"kate\""));
    }
}
