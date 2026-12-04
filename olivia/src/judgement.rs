//! Olivia is the boss of subtitles: she determines language and speaker count, with confidence.
//! Daniel is the sole writer of those fields on the media record.
use crate::language;
use serde::Serialize;

/// What Olivia returns to Daniel for one media record.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Judgement {
    pub language: String,
    pub language_confidence: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker_confidence: Option<f64>,
}

impl Judgement {
    /// Language from file clues, then auto. Speaker fields stay unset until a model run fills them.
    pub fn from_clues(indicators: &[&str], fallback: &str) -> Self {
        let (language, language_confidence) = language::determine(indicators, fallback);
        Self {
            language,
            language_confidence,
            speaker_count: None,
            speaker_confidence: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clues_set_language_and_leave_speakers_for_the_model() {
        let j = Judgement::from_clues(&["French interview"], "auto");
        assert_eq!(j.language, "fr");
        assert_eq!(j.language_confidence, 0.9);
        assert!(j.speaker_count.is_none() && j.speaker_confidence.is_none());
        let auto = Judgement::from_clues(&[], "auto");
        assert_eq!(auto.language, "auto");
        assert_eq!(auto.language_confidence, 0.0);
    }
}
