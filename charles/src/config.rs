//! Charles's tweakables: `config/charles.toml`, overlaid by the user's file.
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
/// Charles's settings: shipped defaults overlaid by the user's file.
pub struct Config {
    pub search: SearchCfg,
    pub files: FilesCfg,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
/// How Charles chooses between a local SearXNG and the user's browser.
pub struct SearchCfg {
    /// `searxng` (default) or `browser`.
    pub prefer: String,
    /// Local SearXNG base URL. Empty = not configured.
    pub searxng_url: String,
    pub timeout_ms: u64,
    /// Seconds to wait for a SearXNG search response.
    pub request_timeout_secs: u64,
    /// Optional browser URL template with `{query}`.
    pub browser_search_url: String,
}

impl Default for SearchCfg {
    fn default() -> Self {
        Self {
            prefer: "searxng".into(),
            searxng_url: String::new(),
            timeout_ms: 800,
            request_timeout_secs: 15,
            browser_search_url: String::new(),
        }
    }
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct FilesCfg {
    /// Empty = `<charles data folder>/downloads/`.
    pub download_dir: String,
}

const DEFAULTS: &str = include_str!("../config/charles.toml");

impl Config {
    /// Shipped defaults, overlaid by `user` when that file can be read.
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
}
