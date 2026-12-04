//! Olivia's tweakables: config/olivia.toml, overlaid by the user's file.
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
/// Olivia's settings: shipped defaults overlaid by the user's file.
pub struct Config {
    pub models: ModelsCfg,
    pub speakers: SpeakersCfg,
    pub files: FilesCfg,
    pub language: LanguageCfg,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct ModelsCfg {
    pub speech: Vec<String>,
    pub backend: String,
    pub binary: String,
    pub server: String,
    pub files: BTreeMap<String, String>,
}

impl Default for ModelsCfg {
    fn default() -> Self {
        Self {
            speech: vec![
                "parakeet-tdt-0.6b-v3".into(),
                "whisper-large-v3-turbo".into(),
            ],
            backend: "binary".into(),
            binary: String::new(),
            server: String::new(),
            files: BTreeMap::new(),
        }
    }
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct SpeakersCfg {
    pub diarizer: String,
    pub above_four: String,
    pub max_sortformer: u32,
}

impl Default for SpeakersCfg {
    fn default() -> Self {
        Self {
            diarizer: "sortformer-v2".into(),
            above_four: "pyannote-community-1".into(),
            max_sortformer: 4,
        }
    }
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct FilesCfg {
    /// Empty = `<olivia-folder>/subtitles/`.
    pub subtitles_dir: String,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct LanguageCfg {
    pub fallback: String,
}

impl Default for LanguageCfg {
    fn default() -> Self {
        Self {
            fallback: "auto".into(),
        }
    }
}

const DEFAULTS: &str = include_str!("../config/olivia.toml");

impl Config {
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

    /// Which speaker tool to use for an estimated speaker count.
    pub fn diarizer_for(&self, speakers: u32) -> &str {
        if speakers > self.speakers.max_sortformer {
            &self.speakers.above_four
        } else {
            &self.speakers.diarizer
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_defaults_list_the_decided_models_and_fall_back_above_four() {
        let c = Config::load(None).unwrap();
        assert_eq!(
            c.models.speech,
            ["parakeet-tdt-0.6b-v3", "whisper-large-v3-turbo"]
        );
        assert_eq!(c.speakers.diarizer, "sortformer-v2");
        assert_eq!(c.diarizer_for(2), "sortformer-v2");
        assert_eq!(c.diarizer_for(5), "pyannote-community-1");
        assert!(c.files.subtitles_dir.is_empty());
    }
}
