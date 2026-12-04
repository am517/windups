//! `tom bakeoff [--config PATH] [--dry-run] [-j]`: score the configured passage set with each
//! candidate model, via llama.cpp as configured. Does not download models.
use crate::Embedder;
use crate::config::{BakeoffCfg, Config};
use crate::llama::{self, LlamaBinary, LlamaServer};
use crate::score::{self, Report};
use std::path::{Path, PathBuf};

pub const COMMAND_LINE: &str = "tom bakeoff [--config PATH] [--dry-run] [-j] | tom bench-search [--count N] [--dim D] [--queries Q] [--k K] [--config PATH] [-j] | tom -h [-j]";

pub fn usage() -> String {
    format!("usage: {COMMAND_LINE}")
}

#[derive(Debug, PartialEq)]
pub struct Request {
    pub config: Option<PathBuf>,
    pub dry_run: bool,
    pub json: bool,
}

pub fn parse(args: &[String]) -> Result<Request, String> {
    let mut r = Request {
        config: None,
        dry_run: false,
        json: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--config" => {
                let v = it
                    .next()
                    .ok_or_else(|| format!("--config needs a path\n{}", usage()))?;
                r.config = Some(PathBuf::from(v));
            }
            "--dry-run" | "-n" => r.dry_run = true,
            "-j" | "--json" => r.json = true,
            s if s.starts_with('-') => return Err(format!("unknown argument: {s}\n{}", usage())),
            s => return Err(format!("unexpected argument: {s}\n{}", usage())),
        }
    }
    Ok(r)
}

/// Load config (the given file over the defaults, else Tom's usual user file).
pub fn load_cfg(config: Option<&Path>) -> Result<Config, String> {
    match config {
        Some(p) => Config::load(Some(p)),
        None => Config::load(Some(&windups::paths::windup_config("tom"))),
    }
}

/// What a bake-off would do. Fails if the passage set or (for the binary backend) a model file
/// is not configured; missing files are named, never downloaded.
pub fn plan(cfg: &BakeoffCfg) -> Result<String, String> {
    if cfg.runtime != "llama.cpp" {
        return Err(format!(
            "runtime {} is not supported; llama.cpp is the default",
            cfg.runtime
        ));
    }
    if cfg.passages.trim().is_empty() {
        return Err(
            "set bakeoff.passages to the passage-set JSON (the notes plus the Bible text, once chosen)"
                .into(),
        );
    }
    let passages = windups::paths::expand(&cfg.passages);
    let backend = cfg.backend.trim();
    let mut out = format!(
        "runtime: llama.cpp\nbackend: {backend}\npassages: {}\ntop_k: {}\n",
        passages.display(),
        cfg.top_k
    );
    if !passages.is_file() {
        out.push_str(&format!(
            "warning: passage set not found at {}\n",
            passages.display()
        ));
    }
    match backend {
        "binary" | "" => {
            let bin = windups::paths::expand(&cfg.binary);
            out.push_str(&format!("binary: {}\n", bin.display()));
            if !llama::binary_on_path(&cfg.binary) && !bin.is_file() {
                out.push_str("warning: llama-embedding is not on PATH and the configured binary was not found\n");
            }
            if cfg.models.is_empty() {
                return Err("set bakeoff.models to the candidate list".into());
            }
            for name in &cfg.models {
                match cfg.files.get(name) {
                    Some(p) => {
                        let path = windups::paths::expand(p);
                        let mark = if path.is_file() {
                            ""
                        } else {
                            " (file not found)"
                        };
                        out.push_str(&format!("  {name}: {}{mark}\n", path.display()));
                    }
                    None => {
                        out.push_str(&format!("  {name}: no GGUF path in bakeoff.files\n"));
                    }
                }
            }
        }
        "server" => {
            out.push_str(&format!("server: {}\n", cfg.server));
            for name in &cfg.models {
                out.push_str(&format!(
                    "  {name}: already loaded on the server (one model at a time)\n"
                ));
            }
            if cfg.models.len() > 1 {
                out.push_str("warning: a llama-server holds one model; use backend = \"binary\" to score every candidate in one command, or set models to the one that is loaded\n");
            }
        }
        other => {
            return Err(format!(
                "unknown backend {other}: use \"binary\" (llama-embedding) or \"server\" (llama-server)"
            ));
        }
    }
    Ok(out)
}

fn require_ready(cfg: &BakeoffCfg) -> Result<(), String> {
    if cfg.passages.trim().is_empty() {
        return Err(
            "set bakeoff.passages to the passage-set JSON (the notes plus the Bible text, once chosen)"
                .into(),
        );
    }
    let passages = windups::paths::expand(&cfg.passages);
    if !passages.is_file() {
        return Err(format!("passage set not found: {}", passages.display()));
    }
    match cfg.backend.trim() {
        "binary" | "" => {
            let bin = windups::paths::expand(&cfg.binary);
            if !llama::binary_on_path(&cfg.binary) && !bin.is_file() {
                return Err(format!(
                    "llama-embedding not found (looked for {})",
                    bin.display()
                ));
            }
            for name in &cfg.models {
                let some = cfg
                    .files
                    .get(name)
                    .ok_or_else(|| format!("bakeoff.files has no GGUF path for {name}"))?;
                let path = windups::paths::expand(some);
                if !path.is_file() {
                    return Err(format!(
                        "model file for {name} not found: {} (place the GGUF there; nothing is downloaded)",
                        path.display()
                    ));
                }
            }
        }
        "server" => {
            if cfg.server.trim().is_empty() {
                return Err("set bakeoff.server to the llama-server base URL".into());
            }
            if cfg.models.is_empty() {
                return Err("set bakeoff.models to the model loaded on the server".into());
            }
        }
        other => {
            return Err(format!(
                "unknown backend {other}: use \"binary\" or \"server\""
            ));
        }
    }
    if cfg.models.is_empty() {
        return Err("set bakeoff.models to the candidate list".into());
    }
    Ok(())
}

/// Run the bake-off with the configured llama.cpp backend. Never downloads a model.
pub fn bakeoff(cfg: &BakeoffCfg) -> Result<Vec<Report>, String> {
    require_ready(cfg)?;
    let set = score::load(&windups::paths::expand(&cfg.passages))?;
    let mut reports = Vec::new();
    match cfg.backend.trim() {
        "binary" | "" => {
            let binary = windups::paths::expand(&cfg.binary);
            for name in &cfg.models {
                let model_file = windups::paths::expand(cfg.files.get(name).unwrap());
                let e = LlamaBinary {
                    binary: binary.clone(),
                    model_file,
                    model_name: name.clone(),
                };
                reports.push(score::run(&e as &dyn Embedder, &set, cfg.top_k)?);
            }
        }
        "server" => {
            for name in &cfg.models {
                let e = LlamaServer {
                    base: cfg.server.clone(),
                    model_name: name.clone(),
                };
                reports.push(score::run(&e as &dyn Embedder, &set, cfg.top_k)?);
            }
        }
        _ => unreachable!(),
    }
    Ok(reports)
}

/// Parse and run, or print the plan when `--dry-run`.
pub fn run(args: &[String]) -> Result<String, String> {
    let r = parse(args)?;
    let cfg = load_cfg(r.config.as_deref())?;
    if r.dry_run {
        let mut s = plan(&cfg.bakeoff)?;
        s.insert_str(
            0,
            "dry run: would score as follows (nothing is started or downloaded)\n",
        );
        return Ok(s);
    }
    let reports = bakeoff(&cfg.bakeoff)?;
    Ok(if r.json {
        score::json(&reports)
    } else {
        score::human(&reports)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_accepts_config_and_dry_run() {
        let r = parse(&args(&["--config", "/tmp/bakeoff.toml", "-n", "-j"])).unwrap();
        assert_eq!(r.config.as_deref(), Some(Path::new("/tmp/bakeoff.toml")));
        assert!(r.dry_run && r.json);
        assert!(parse(&args(&["--nope"])).is_err());
    }

    #[test]
    fn a_dry_run_names_the_plan_and_starts_nothing() {
        let d = tempfile::tempdir().unwrap();
        let passages = d.path().join("passages.json");
        std::fs::write(
            &passages,
            r#"{"passages":[{"id":"a","text":"alpha","queries":["alpha"]}]}"#,
        )
        .unwrap();
        let cfg = d.path().join("bakeoff.toml");
        let model = d.path().join("model.gguf");
        std::fs::write(&model, b"not a real model").unwrap();
        std::fs::write(
            &cfg,
            format!(
                r#"
[bakeoff]
passages = "{}"
backend = "binary"
binary = "llama-embedding"
models = ["multilingual-e5-large"]
[bakeoff.files]
"multilingual-e5-large" = "{}"
"#,
                passages.display(),
                model.display()
            ),
        )
        .unwrap();
        let out = run(&args(&["--config", cfg.to_str().unwrap(), "--dry-run"])).unwrap();
        assert!(out.starts_with("dry run:"), "{out}");
        assert!(out.contains("backend: binary"), "{out}");
        assert!(out.contains("multilingual-e5-large"), "{out}");
        assert!(out.contains(&model.display().to_string()), "{out}");
    }

    #[test]
    fn bakeoff_refuses_to_start_without_a_passage_set() {
        let d = tempfile::tempdir().unwrap();
        let cfg = d.path().join("bakeoff.toml");
        std::fs::write(&cfg, "[bakeoff]\npassages = \"\"\n").unwrap();
        let e = run(&args(&["--config", cfg.to_str().unwrap()])).unwrap_err();
        assert!(e.contains("bakeoff.passages"), "{e}");
    }

    #[test]
    fn a_stand_in_binary_scores_the_passage_set() {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("llama-embedding");
        std::fs::write(
            &bin,
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"-p\" ]; then t=\"$2\"; shift 2; continue; fi\n  shift\ndone\ncase \"$t\" in\n  *river*|*freeze*) echo '[1,0,0,0]' ;;\n  *loaf*|*baker*|*shaped*) echo '[0,1,0,0]' ;;\n  *) echo '[0,0,1,0]' ;;\nesac\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&bin).unwrap().permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&bin, p).unwrap();
        }
        let passages = d.path().join("passages.json");
        std::fs::write(
            &passages,
            r#"{
              "passages": [
                {"id": "river", "text": "The river froze solid in January.", "queries": ["when did the river freeze"]},
                {"id": "bread", "text": "The baker shaped the loaf at dawn.", "queries": ["who shaped the loaf"]}
              ]
            }"#,
        )
        .unwrap();
        let model = d.path().join("stand-in.gguf");
        std::fs::write(&model, b"x").unwrap();
        let cfg = d.path().join("bakeoff.toml");
        std::fs::write(
            &cfg,
            format!(
                r#"
[bakeoff]
passages = "{}"
backend = "binary"
binary = "{}"
models = ["stand-in"]
[bakeoff.files]
"stand-in" = "{}"
"#,
                passages.display(),
                bin.display(),
                model.display()
            ),
        )
        .unwrap();
        let out = run(&args(&["--config", cfg.to_str().unwrap()])).unwrap();
        assert!(out.contains("stand-in: 2/2 hits (all correct)"), "{out}");
    }
}
