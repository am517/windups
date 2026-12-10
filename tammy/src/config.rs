//! Tammy's settings: shipped defaults (config/tammy.toml) overlaid by the user's file.
use serde::Deserialize;
use std::path::Path;

/// The shipped defaults, every setting documented.
pub const DEFAULT_CONFIG: &str = include_str!("../config/tammy.toml");

/// One windup Tammy calls.
#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// A program name (beside Tammy, then PATH) or a full path.
    pub command: String,
    /// Extra arguments, before the ones Tammy passes.
    pub args: Vec<String>,
}

/// The three steps of an ingest.
#[derive(Deserialize, Debug, Clone)]
pub struct Config {
    /// Identifies and catalogs (Jack syncs to Daniel).
    pub jack: Step,
    /// Writes tags and art.
    pub lauren: Step,
    /// Moves files into the library.
    pub suzan: Step,
}

impl Config {
    /// Defaults overlaid by `user` (or Tammy's own config.toml when None).
    pub fn load(user: Option<&Path>) -> Result<Self, String> {
        let own = windups::paths::windup_config("tammy");
        windups::base::overlay::load(DEFAULT_CONFIG, Some(user.unwrap_or(&own)), "tammy")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_shipped_config_parses() {
        let c = super::Config::load(Some(std::path::Path::new("/nonexistent"))).unwrap();
        assert_eq!(
            (
                c.jack.command.as_str(),
                c.lauren.command.as_str(),
                c.suzan.command.as_str()
            ),
            ("jack", "lauren", "suzan")
        );
    }
}
