//! Suzan (intake): watches folders and takes `suzan add PATH...`, waits until each new file has
//! stopped growing, skips partial downloads and temp files, and registers it with Daniel by path
//! (docs/suzan_spec.md). Daniel routes what happens next.
pub mod cli;
pub mod config;
pub mod intake;

/// Suzan's profile (who she is, what she does).
pub const PROFILE: &str = include_str!("../PROFILE.toml");

#[cfg(test)]
mod tests {
    #[test]
    fn profile_names_me() {
        assert!(super::PROFILE.contains("name = \"suzan\""));
    }
}
