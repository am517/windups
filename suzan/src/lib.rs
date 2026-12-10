//! Suzan (files): renames, moves and organizes files into the library from Daniel's records,
//! never overwriting, with an undo log and at most one open Suzan task per entry. Dry run by
//! default; `--apply` moves (docs/suzan_spec.md).
pub mod cli;
pub mod config;
pub mod layout;
pub mod mover;
pub mod task;
pub mod undo;

/// Suzan's profile (who she is, what she does).
pub const PROFILE: &str = include_str!("../PROFILE.toml");

#[cfg(test)]
mod tests {
    #[test]
    fn profile_names_me() {
        assert!(super::PROFILE.contains("name = \"suzan\""));
    }
}
