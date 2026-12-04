//! Tom's tweakables: config/tom.toml, overlaid by the user's file.
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Config {
    pub bakeoff: BakeoffCfg,
    pub search: SearchCfg,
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
    /// "binary" (llama-embedding) or "server" (llama-server HTTP).
    pub backend: String,
    /// llama-embedding (or an equivalent) on PATH, or a path to it.
    pub binary: String,
    /// Base URL of an already-running `llama-server --embedding`.
    pub server: String,
    /// Model name -> GGUF path, required when backend is "binary".
    pub files: BTreeMap<String, String>,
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
            backend: "binary".into(),
            binary: "llama-embedding".into(),
            server: "http://127.0.0.1:8080".into(),
            files: BTreeMap::new(),
        }
    }
}

/// How Tom packs and searches stored vectors. Tweakable; the catalog blobs are
/// not changed.
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct SearchCfg {
    /// Hits to return when a caller does not pass `k`.
    pub top_k: usize,
    /// Unit-normalize each row when the index is built, so a search is a plain
    /// dot product.
    pub normalize: bool,
    /// Keep one packed matrix per model and version, and reuse it.
    pub cache: bool,
    /// Exact f32 scan when `"off"` (the default). `"binary"` and `"int8"` are
    /// reserved for a later prefilter plus f32 rescore; they are not built yet
    /// and a search will refuse them.
    pub prefilter: String,
}

impl Default for SearchCfg {
    fn default() -> Self {
        Self {
            top_k: 10,
            normalize: true,
            cache: true,
            prefilter: "off".into(),
        }
    }
}

impl SearchCfg {
    /// Refuse a reserved prefilter that is not implemented yet.
    pub fn check(&self) -> Result<(), String> {
        match self.prefilter.trim() {
            "off" | "" => Ok(()),
            other => Err(format!(
                "search.prefilter {other} is not implemented; use off (int8 and binary prefilters are a later step)"
            )),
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
        assert_eq!(c.bakeoff.backend, "binary");
        assert_eq!(c.bakeoff.binary, "llama-embedding");
        assert_eq!(c.bakeoff.top_k, 1);
        assert!(c.bakeoff.passages.is_empty());
        assert!(c.bakeoff.files.is_empty());
        assert_eq!(
            c.bakeoff.models,
            [
                "multilingual-e5-large",
                "EmbeddingGemma",
                "arctic-embed-l-v2.0",
                "bge-m3"
            ]
        );
        assert_eq!(c.search.top_k, 10);
        assert!(c.search.normalize && c.search.cache);
        assert_eq!(c.search.prefilter, "off");
        assert!(c.search.check().is_ok());
    }
}
