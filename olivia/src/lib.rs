//! Olivia, the subtitle windup: timestamped speech-to-text when they are missing.
pub mod cli;
pub mod config;
pub mod judgement;
pub mod language;
pub mod runner;
pub mod subtitles;

pub const PROFILE: &str = include_str!("../PROFILE.toml");
