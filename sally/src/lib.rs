//! Sally (organizer): owns file management. She sorts files by her rules (kept in sally.db, in
//! priority order, first match wins; none shipped), sends the rest to a fallback she asks for on
//! first run, never overwrites, logs every move for `sally undo`, and is a dry run by default.
pub mod cli;
pub mod config;
pub mod layout;
pub mod mover;
pub mod rules;
pub mod rules_edit;
pub mod undo;

/// Sally's profile (who she is, what she does).
pub const PROFILE: &str = include_str!("../PROFILE.toml");

#[cfg(test)]
mod tests {
    #[test]
    fn profile_names_me() {
        assert!(super::PROFILE.contains("name = \"sally\""));
    }
}
