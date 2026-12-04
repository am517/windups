//! Call a configured whisper.cpp / llama.cpp-style binary. Never download a model.
use crate::config::Config;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq)]
/// The local speech-to-text command Olivia would run. Models are never downloaded.
pub struct Plan {
    pub binary: String,
    pub args: Vec<String>,
    pub model: String,
    pub language: String,
    pub diarizer: String,
}

/// The command that would be run. `binary` in config, or a conventional name on PATH.
pub fn plan(
    cfg: &Config,
    media: &Path,
    model: &str,
    language: &str,
    speakers: u32,
) -> Result<Plan, String> {
    if cfg.models.backend != "binary" && cfg.models.backend != "server" {
        return Err(format!("unknown models.backend {}", cfg.models.backend));
    }
    if cfg.models.backend == "server" && cfg.models.server.is_empty() {
        return Err("set models.server to the running endpoint".into());
    }
    let file = cfg
        .models
        .files
        .get(model)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let binary = if cfg.models.binary.is_empty() {
        default_binary(model)
    } else {
        cfg.models.binary.clone()
    };
    let mut args = Vec::new();
    if let Some(path) = file {
        args.push("-m".into());
        args.push(path.to_string());
    } else if cfg.models.backend == "binary" {
        return Err(format!(
            "set models.files.{model} to a local model path (Olivia never downloads models)"
        ));
    }
    args.push("-l".into());
    args.push(language.to_string());
    args.push("-f".into());
    args.push(media.display().to_string());
    Ok(Plan {
        binary,
        args,
        model: model.to_string(),
        language: language.to_string(),
        diarizer: cfg.diarizer_for(speakers).to_string(),
    })
}

fn default_binary(model: &str) -> String {
    if model.starts_with("parakeet") {
        "parakeet-cli".into()
    } else {
        "whisper-cli".into()
    }
}

pub fn human_plan(p: &Plan) -> String {
    let args = p.args.join(" ");
    format!(
        "would run: {} {}  (model {}, language {}, speakers via {})\n",
        p.binary, args, p.model, p.language, p.diarizer
    )
}

/// Run the plan. `--dry-run` never reaches here.
pub fn run(p: &Plan) -> Result<String, String> {
    let out = Command::new(&p.binary)
        .args(&p.args)
        .output()
        .map_err(|_| format!("cannot start {}", p.binary))?;
    if !out.status.success() {
        return Err(format!("{} exited unsuccessfully", p.binary));
    }
    String::from_utf8(out.stdout).map_err(|_| "output_not_utf8".into())
}

/// Where Olivia saves subtitle files.
/// Configured `[files] subtitles_dir`, else `<olivia data folder>/subtitles`.
/// The default is inside Olivia's folder, so saved files stay user-accessible.
pub fn subtitles_dir(cfg: &Config) -> PathBuf {
    if !cfg.files.subtitles_dir.is_empty() {
        return PathBuf::from(&cfg.files.subtitles_dir);
    }
    let layout = windups::base::layout::resolve(
        "olivia",
        &windups::base::layout::Probe::real("olivia", None),
    );
    layout.dir.join("subtitles")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::path::Path;

    #[test]
    fn dry_run_prints_the_plan_and_does_not_run_the_binary() {
        let mut cfg = Config::load(None).unwrap();
        cfg.models
            .files
            .insert("whisper-large-v3-turbo".into(), "/models/turbo.gguf".into());
        let p = plan(
            &cfg,
            Path::new("talk.mp4"),
            "whisper-large-v3-turbo",
            "ja",
            2,
        )
        .unwrap();
        assert_eq!(p.binary, "whisper-cli");
        assert_eq!(p.diarizer, "sortformer-v2");
        let text = human_plan(&p);
        assert!(text.starts_with("would run: whisper-cli "), "{text}");
        assert!(text.contains("-m /models/turbo.gguf"), "{text}");
        assert!(text.contains("speakers via sortformer-v2"), "{text}");
        // The binary is not on PATH and is never started in this test.
        assert!(which_missing(&p.binary));
        let e = plan(&cfg, Path::new("talk.mp4"), "parakeet-tdt-0.6b-v3", "en", 5).unwrap_err();
        assert!(e.contains("never downloads"), "{e}");
        assert_eq!(cfg.diarizer_for(5), "pyannote-community-1");
    }

    #[test]
    fn subtitles_default_is_inside_olivias_folder() {
        let cfg = Config::load(None).unwrap();
        let dir = subtitles_dir(&cfg);
        assert!(dir.ends_with("olivia/subtitles"), "{}", dir.display());
        let mut cfg = cfg;
        cfg.files.subtitles_dir = "/tmp/chosen-subs".into();
        assert_eq!(subtitles_dir(&cfg), Path::new("/tmp/chosen-subs"));
    }

    fn which_missing(name: &str) -> bool {
        std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).all(|d| !d.join(name).exists()))
            .unwrap_or(true)
    }
}
