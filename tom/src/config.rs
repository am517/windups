//! Tom's tweakables: config/tom.toml, overlaid by the user's file.
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Config {
    pub bakeoff: BakeoffCfg,
}

/// The decided model test: candidates on llama.cpp, scored by whether a search retrieves the
/// right passage. The passage path stays empty until the set is chosen; nothing is downloaded here.
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct BakeoffCfg {
    pub runtime: String,
    pub top_k: usize,
    pub passages: String,
    pub models: Vec<String>,
}

impl Default for BakeoffCfg {
    fn default() -> Self {
        Self {
            runtime: "llama.cpp".into(),
            top_k: 1,
            passages: String::new(),
            models: vec![
                "multilingual-e5-large".into(),
                "EmbeddingGemma".into(),
                "arctic-embed-l-v2.0".into(),
                "bge-m3".into(),
            ],
        }
    }
}

const DEFAULTS: &str = include_str!("../config/tom.toml");

impl Config {
    pub fn load(user: Option<&Path>) -> Result<Self, String> {
        let mut t: toml::Table = toml::from_str(DEFAULTS).map_err(|e| e.to_string())?;
        if let Some(Ok(s)) = user.map(std::fs::read_to_string) {
            let user: toml::Table = toml::from_str(&s).map_err(|e| format!("tom config: {e}"))?;
            for (k, v) in user {
                match (t.get_mut(&k), v) {
                    (Some(toml::Value::Table(a)), toml::Value::Table(b)) => a.extend(b),
                    (_, v) => {
                        t.insert(k, v);
                    }
                }
            }
        }
        t.try_into().map_err(|e| format!("tom config: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_name_the_proposed_models_and_llama_cpp() {
        let c = Config::load(None).unwrap();
        assert_eq!(c.bakeoff.runtime, "llama.cpp");
        assert_eq!(c.bakeoff.top_k, 1);
        assert!(c.bakeoff.passages.is_empty());
        assert_eq!(
            c.bakeoff.models,
            [
                "multilingual-e5-large",
                "EmbeddingGemma",
                "arctic-embed-l-v2.0",
                "bge-m3"
            ]
        );
    }
}
