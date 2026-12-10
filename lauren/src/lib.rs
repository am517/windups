//! Lauren (tags): writes tags and cover art into files from what Daniel's catalog already knows,
//! as a thin front end to exiftool. Dry run by default; `--apply` writes. She only writes
//! entries Daniel holds as resolved, never a guess (docs/lauren_spec.md).
pub mod art;
pub mod cli;
pub mod config;
pub mod exiftool;
pub mod plan;
pub mod report;

/// Lauren's profile (who she is, what she does).
pub const PROFILE: &str = include_str!("../PROFILE.toml");

#[cfg(test)]
mod tests {
    #[test]
    fn profile_names_me() {
        assert!(super::PROFILE.contains("name = \"lauren\""));
    }
}
