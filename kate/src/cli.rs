//! Parse `kate archive [--config PATH] [--dry-run] FILE...`.
use crate::archive;
use crate::config::Config;
use std::path::PathBuf;

pub const COMMAND_LINE: &str = "kate archive|embed [--config PATH] [--dry-run] FILE... | kate list [--config PATH] [-j] | kate -h [-j] | -V";

pub fn usage() -> String {
    format!("usage: {COMMAND_LINE}\n")
}

/// When a required image or subcommand is missing: a sentence, the usage line, one example, and help.
pub fn missing(sentence: &str) -> String {
    format!(
        "{sentence}\n{}example: kate archive --dry-run photo.jpg\n-h for help",
        usage()
    )
}

struct Request {
    files: Vec<PathBuf>,
    config: Option<PathBuf>,
    dry_run: bool,
}

fn parse(args: &[String]) -> Result<Request, String> {
    let mut files = Vec::new();
    let mut config = None;
    let mut dry_run = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dry-run" | "-n" => dry_run = true,
            "--config" => {
                let v = args.get(i + 1).ok_or("--config needs a path")?;
                config = Some(PathBuf::from(v));
                i += 1;
            }
            a if a.starts_with('-') => return Err(format!("unknown flag {a}")),
            a => files.push(PathBuf::from(a)),
        }
        i += 1;
    }
    if files.is_empty() {
        return Err(missing("no image file given"));
    }
    Ok(Request {
        files,
        config,
        dry_run,
    })
}

/// Run `archive`. Returns the report text.
pub fn run_archive(args: &[String]) -> Result<String, String> {
    let r = parse(args)?;
    let cfg = Config::load(r.config.as_deref())?;
    let mut out = String::new();
    let mut failed = false;
    for f in &r.files {
        match archive::archive(&cfg, f, r.dry_run) {
            Ok(s) => out.push_str(&s),
            Err(e) => {
                failed = true;
                out.push_str(&format!("refused: {e}\n"));
            }
        }
    }
    if failed && out.lines().all(|l| l.starts_with("refused:")) {
        return Err(out.trim_end().to_string());
    }
    Ok(out)
}

fn finish(r: Result<String, String>) -> i32 {
    match r {
        Ok(s) => {
            print!("{s}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

/// Run `embed`.
pub fn run_embed(args: &[String]) -> Result<String, String> {
    let r = parse(args)?;
    let cfg = Config::load(r.config.as_deref())?;
    let mut out = String::new();
    let mut failed = false;
    for f in &r.files {
        match crate::embed::embed(&cfg, f, r.dry_run) {
            Ok(s) => out.push_str(&s),
            Err(e) => {
                failed = true;
                out.push_str(&format!("refused: {e}\n"));
            }
        }
    }
    if failed && out.lines().all(|l| l.starts_with("refused:")) {
        return Err(out.trim_end().to_string());
    }
    Ok(out)
}

/// Entry used by `main`. Exit 0 ok, 2 usage or refusal.
pub fn main(args: &[String]) -> i32 {
    if let Some(as_json) = windups::base::help::requested(args) {
        let commands = [
            (
                "archive",
                "store artwork as lossless JPEG XL (archive [--config PATH] [--dry-run] FILE...)",
            ),
            (
                "embed",
                "write a JPEG for embedding, quality and longest side from config (embed [--config PATH] [--dry-run] FILE...)",
            ),
            (
                "list",
                "archived .jxl files in the archive folder, with source and size; read-only (list [--config PATH] [-j])",
            ),
        ];
        let v = env!("CARGO_PKG_VERSION");
        if as_json {
            println!(
                "{}",
                windups::base::help::json(crate::PROFILE, v, &commands)
            );
        } else {
            print!(
                "{}",
                windups::base::help::human(crate::PROFILE, v, COMMAND_LINE, &commands)
            );
        }
        return 0;
    }
    let (flags, rest) = windups::base::flags::Flags::take(args);
    if rest.iter().any(|a| a == "-V" || a == "--version") {
        println!("kate {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    let mut sub = rest.get(1..).unwrap_or(&[]).to_vec();
    if flags.dry_run {
        sub.push("--dry-run".into());
    }
    match rest.first().map(String::as_str) {
        Some("archive") => finish(run_archive(&sub)),
        Some("embed") => finish(run_embed(&sub)),
        Some("list") => finish(crate::list::run(&sub, flags.json)),
        _ => {
            eprint!(
                "{}",
                missing(
                    "no subcommand given; use kate archive FILE..., kate embed FILE... or kate list"
                )
            );
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_image_explains_usage_and_an_example() {
        let e = missing("no image file given");
        assert!(e.starts_with("no image file given\n"), "{e}");
        assert!(e.contains("usage: kate archive|embed"), "{e}");
        assert!(
            e.contains("example: kate archive --dry-run photo.jpg"),
            "{e}"
        );
        assert!(e.contains("-h for help"), "{e}");
    }
}
