//! `olivia verify` and `olivia transcribe`. Neither downloads a model.
use crate::config::Config;
use crate::runner;
use crate::subtitles;
use std::path::{Path, PathBuf};

pub const COMMAND_LINE: &str = "olivia verify [--path FILE] [--dry-run] [-j] | olivia transcribe [--path FILE] [--config PATH] [--dry-run] [-j] | olivia -h [-j]";

pub fn usage() -> String {
    format!("usage: {COMMAND_LINE}")
}

/// When a subcommand is missing: a sentence, the usage line, one example, and how to get help.
pub fn missing(sentence: &str) -> String {
    format!(
        "{sentence}\n{}\nexample: olivia verify --path talk.mp4 --dry-run\n-h for help",
        usage()
    )
}

#[derive(Debug, PartialEq)]
pub struct Request {
    pub command: &'static str,
    pub path: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub dry_run: bool,
    pub json: bool,
    pub indicators: Vec<String>,
}

pub fn parse(command: &'static str, args: &[String]) -> Result<Request, String> {
    let mut r = Request {
        command,
        path: None,
        config: None,
        dry_run: false,
        json: false,
        indicators: Vec::new(),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value\n{}", usage()))
        };
        match a.as_str() {
            "--path" => r.path = Some(PathBuf::from(val()?)),
            "--config" => r.config = Some(PathBuf::from(val()?)),
            "--indicator" => r.indicators.push(val()?),
            "--dry-run" | "-n" => r.dry_run = true,
            "-j" | "--json" => r.json = true,
            s if s.starts_with('-') => return Err(format!("unknown argument: {s}\n{}", usage())),
            s => {
                if r.path.is_none() {
                    r.path = Some(PathBuf::from(s));
                } else {
                    return Err(format!("unexpected argument: {s}\n{}", usage()));
                }
            }
        }
    }
    Ok(r)
}

fn load_cfg(config: Option<&Path>) -> Result<Config, String> {
    match config {
        Some(p) => Config::load(Some(p)),
        None => Config::load(Some(&windups::paths::windup_config("olivia"))),
    }
}

pub fn run(command: &'static str, args: &[String]) -> Result<String, String> {
    let r = parse(command, args)?;
    let cfg = load_cfg(r.config.as_deref())?;
    match r.command {
        "verify" => verify(&r, &cfg),
        "transcribe" => transcribe(&r, &cfg),
        _ => Err(usage()),
    }
}

fn verify(r: &Request, _cfg: &Config) -> Result<String, String> {
    let media = r.path.as_deref();
    let found = subtitles::locate(media, None).or_else(|| media.map(Path::to_path_buf));
    let Some(path) = found else {
        return Err("nothing to verify: pass --path to a subtitle or media file".into());
    };
    if r.dry_run {
        return Ok(if r.json {
            serde_json::json!({"v":1,"ok":true,"dry_run":true,"would":"verify","path":path})
                .to_string()
                + "\n"
        } else {
            format!("would verify {}\n", path.display())
        });
    }
    let report = if path.extension().and_then(|e| e.to_str()) == Some("mp4")
        || path.extension().and_then(|e| e.to_str()) == Some("mkv")
        || path.extension().and_then(|e| e.to_str()) == Some("webm")
        || path.extension().and_then(|e| e.to_str()) == Some("mov")
    {
        match subtitles::locate(Some(&path), None) {
            Some(p) => subtitles::verify(&p),
            None => {
                return Err("no companion subtitles found".into());
            }
        }
    } else {
        subtitles::verify(&path)
    };
    if r.json {
        Ok(serde_json::json!({
            "v": 1,
            "ok": report.usable,
            "path": report.path,
            "cues": report.cues,
            "reason": report.reason,
        })
        .to_string()
            + "\n")
    } else if report.usable {
        Ok(format!(
            "usable: {} ({} cues)\n",
            report.path.display(),
            report.cues
        ))
    } else {
        Err(format!(
            "not usable: {} ({})",
            report.path.display(),
            report.reason.as_deref().unwrap_or("unknown")
        ))
    }
}

fn transcribe(r: &Request, cfg: &Config) -> Result<String, String> {
    let path = r
        .path
        .as_deref()
        .ok_or_else(|| format!("transcribe needs --path\n{}", usage()))?;
    if let Some(existing) = subtitles::locate(Some(path), None) {
        let report = subtitles::verify(&existing);
        if report.usable {
            return if r.json {
                Ok(serde_json::json!({
                    "v":1,"ok":true,"skipped":"already_usable","path":report.path,"cues":report.cues
                })
                .to_string()
                    + "\n")
            } else {
                Ok(format!(
                    "already usable: {} ({} cues); nothing to transcribe\n",
                    report.path.display(),
                    report.cues
                ))
            };
        }
    }
    let clues: Vec<&str> = r.indicators.iter().map(String::as_str).collect();
    let judgement = crate::judgement::Judgement::from_clues(&clues, &cfg.language.fallback);
    let model = cfg
        .models
        .speech
        .first()
        .ok_or_else(|| "set models.speech to the approved list".to_string())?;
    let plan = runner::plan(cfg, path, model, &judgement.language, 2)?;
    if r.dry_run {
        return Ok(if r.json {
            serde_json::json!({
                "v":1,"ok":true,"dry_run":true,
                "binary":plan.binary,"args":plan.args,
                "model":plan.model,"diarizer":plan.diarizer,
                "language":judgement.language,
                "language_confidence":judgement.language_confidence,
                "speaker_count":judgement.speaker_count,
                "speaker_confidence":judgement.speaker_confidence,
            })
            .to_string()
                + "\n"
        } else {
            let mut out = runner::human_plan(&plan);
            out.push_str(&format!(
                "would return language {} (confidence {}), speaker_count {:?}, speaker_confidence {:?}\n",
                judgement.language,
                judgement.language_confidence,
                judgement.speaker_count,
                judgement.speaker_confidence
            ));
            out
        });
    }
    Err(
        "transcribe is not run here without --dry-run: set a local model path and run on the machine that has the weights"
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_reads_path_and_flags() {
        let r = parse("verify", &args(&["--path", "a.srt", "-n", "-j"])).unwrap();
        assert_eq!(r.path.as_deref(), Some(Path::new("a.srt")));
        assert!(r.dry_run && r.json);
    }
}
