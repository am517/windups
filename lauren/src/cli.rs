//! `lauren [--apply] [--config PATH] [--db PATH] [-j] PATH...`: for every file Daniel holds
//! under the given files or folders, write tags and cover art from his record. A dry run (the
//! default) prints what would be written; `--apply` writes.
use crate::config::Config;
use crate::{art, exiftool, plan, report};
use daniel::entries::{self, Entry};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use windups::base::diag_codes::Code;
use windups::base::diagnostics;

/// Usage line.
pub fn usage() -> &'static str {
    "usage: lauren [--apply] [--dry-run] [--config PATH] [--db PATH] [-j] PATH..."
}

/// Parsed command line.
#[derive(Debug, Default)]
struct Args {
    apply: bool,
    json: bool,
    config: Option<PathBuf>,
    db: Option<PathBuf>,
    paths: Vec<PathBuf>,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut dry = false;
    let mut it = args.iter();
    while let Some(s) = it.next() {
        let mut val = |flag: &str| {
            it.next()
                .map(PathBuf::from)
                .ok_or_else(|| format!("{flag} needs a path\n{}", usage()))
        };
        match s.as_str() {
            "--apply" => a.apply = true,
            "--dry-run" | "-n" => dry = true,
            "-j" | "--json" | "-w" | "--windup" => a.json = true,
            "--config" => a.config = Some(val("--config")?),
            "--db" => a.db = Some(val("--db")?),
            f if f.starts_with('-') => return Err(format!("unknown flag: {f}\n{}", usage())),
            p => a.paths.push(PathBuf::from(p)),
        }
    }
    if a.paths.is_empty() {
        return Err(format!("no files or folders given\n{}", usage()));
    }
    a.apply &= !dry;
    Ok(a)
}

/// What happened to one file.
struct Outcome {
    file: PathBuf,
    status: &'static str,
    message: String,
}

impl Outcome {
    fn new(file: &Path, status: &'static str, message: String) -> Self {
        Self {
            file: file.to_path_buf(),
            status,
            message,
        }
    }
}

/// Runs Lauren; returns what to print and the exit code (0 ok, 1 something failed, 2 usage).
pub fn run(args: &[String]) -> (String, i32) {
    let a = match parse(args) {
        Ok(a) => a,
        Err(e) => {
            diagnostics::error(Code::Usage, &e, json!({}));
            return (format!("lauren: {e}\n"), 2);
        }
    };
    match tag_all(&a) {
        Ok(r) => r,
        Err(e) => {
            diagnostics::error(Code::Failed, &e, json!({}));
            (format!("lauren: {e}\n"), 1)
        }
    }
}

fn tag_all(a: &Args) -> Result<(String, i32), String> {
    let cfg = Config::load(a.config.as_deref())?;
    let db = match &a.db {
        Some(p) => p.clone(),
        None => entries::media_db(&cfg.daniel.media)?,
    };
    let Some(c) = (if a.apply && db.exists() {
        Some(windups::db::open(&db)?)
    } else {
        daniel::find::open_read_only(&db)?
    }) else {
        return Ok((
            format!(
                "lauren: no media.db yet ({}); nothing to tag\n",
                db.display()
            ),
            0,
        ));
    };
    diagnostics::phase("read");
    let list = entries::under(&c, &entries::root_forms(&a.paths))?;
    let mut out = String::new();
    if list.is_empty() {
        out.push_str(
            "lauren: Daniel has nothing recorded under those paths; run jack on them first\n",
        );
    }
    let tool = match exiftool::find(&cfg.exiftool.path) {
        Ok(_) => Some(cfg.exiftool.path.clone()),
        Err(m) if a.apply && !list.is_empty() => {
            diagnostics::error(Code::ToolMissing, &m, json!({"path": cfg.exiftool.path}));
            return Ok((format!("lauren: {m}\n"), 1));
        }
        Err(m) => {
            if !list.is_empty() {
                out.push_str(&format!(
                    "note: {m} A dry run still shows the plan; --apply would stop (E_TOOL_MISSING).\n"
                ));
            }
            None
        }
    };
    diagnostics::phase(if a.apply { "write" } else { "plan" });
    let ro = cfg.read_only();
    let outcomes: Vec<Outcome> = list
        .iter()
        .map(|e| one(&c, e, &cfg, &ro, tool.as_deref().filter(|_| a.apply)))
        .collect();
    let count = |s: &str| outcomes.iter().filter(|o| o.status == s).count();
    let failed = count("failed");
    if a.json {
        let items: Vec<Value> = outcomes
            .iter()
            .map(|o| json!({"file": o.file.display().to_string(), "status": o.status, "message": o.message}))
            .collect();
        return Ok((
            windups::base::flags::result_json(failed == 0, &items) + "\n",
            i32::from(failed > 0),
        ));
    }
    for o in &outcomes {
        out.push_str(&format!(
            "{}\n    {}: {}\n",
            o.file.display(),
            o.status,
            o.message
        ));
    }
    out.push_str(&if a.apply {
        format!(
            "lauren: {} written, {} partly, {} skipped, {failed} failed\n",
            count("written"),
            count("partly"),
            count("skipped")
        )
    } else {
        format!(
            "lauren (dry run): {} would be written, {} skipped; nothing was changed (use --apply to write)\n",
            count("would write"),
            count("skipped")
        )
    });
    Ok((out, i32::from(failed > 0)))
}

/// Plans (and with `tool`, writes) one file.
fn one(
    c: &rusqlite::Connection,
    e: &Entry,
    cfg: &Config,
    ro: &[PathBuf],
    tool: Option<&str>,
) -> Outcome {
    let skip = |why: String| Outcome::new(&e.path, "skipped", why);
    if entries::within(&e.path, ro) {
        return skip("in a read-only folder ([safety] read_only); I never write there".into());
    }
    if !e.resolved() {
        let stage = if e.lifecycle.is_empty() {
            "no identity"
        } else {
            &e.lifecycle
        };
        return skip(format!(
            "not identified yet ({stage}); I only write entries Daniel holds as resolved"
        ));
    }
    let Some(fam) = plan::family(&e.path, cfg) else {
        return skip(format!(
            "exiftool can't write .{} files (only the [formats] extensions are written)",
            plan::ext(&e.path)
        ));
    };
    let tags = plan::tags(e, fam, cfg);
    let wants_art = fam == plan::Family::QuickTime && cfg.art.embed && !e.poster.is_empty();
    if tags.is_empty() && !wants_art {
        return skip("Daniel's record has nothing to write".into());
    }
    let Some(tool) = tool else {
        let mut parts: Vec<String> = tags
            .iter()
            .map(|t| format!("{} \"{}\"", t.what, short(&t.value)))
            .collect();
        parts.dedup();
        if wants_art {
            parts.push(format!("cover art from {}", short(&e.poster)));
        }
        return Outcome::new(&e.path, "would write", parts.join("; "));
    };
    if !e.path.exists() {
        return Outcome::new(&e.path, "failed", "the file is missing".into());
    }
    let wait = std::time::Duration::from_secs(cfg.safety.lock_wait_secs);
    let stale = std::time::Duration::from_secs(cfg.safety.lock_stale_secs);
    let _lock = match windups::base::filelock::acquire(&e.path, "lauren", wait, stale) {
        Ok(l) => l,
        Err(why) => return Outcome::new(&e.path, "skipped", why),
    };
    let mut failed: Vec<(&str, String)> = Vec::new();
    let image = if wants_art {
        art::obtain(&e.poster, &cfg.art).unwrap_or_else(|why| {
            failed.push(("cover art", why));
            None
        })
    } else {
        None
    };
    let keep = cfg.exiftool.keep_original;
    let mut art_saved = false;
    let mut result = exiftool::write(
        tool,
        &e.path,
        &tags,
        image.as_ref().map(|i| i.path.as_path()),
        keep,
    );
    if result.is_ok() {
        art_saved = image.is_some();
    } else if let (Err(why), Some(_)) = (&result, &image) {
        failed.push(("cover art", why.clone()));
        result = exiftool::write(tool, &e.path, &tags, None, keep);
    }
    let mut saved = plan::covers(&tags);
    if art_saved {
        saved.push("cover art");
    }
    if let Err(why) = result {
        failed.retain(|(w, _)| *w != "cover art");
        failed.insert(0, ("tags", why));
        return Outcome::new(&e.path, "failed", report::sentence(&[], &failed));
    }
    if let Err(why) = entries::mark_tagged(c, e.file_id) {
        failed.push(("tagged stamp in Daniel's record", why));
    }
    if let Err(why) = daniel::queue::refresh(c, e.file_id, None) {
        failed.push(("new size and date in Daniel's record", why));
    }
    let status = if failed.is_empty() {
        "written"
    } else {
        "partly"
    };
    Outcome::new(&e.path, status, report::sentence(&saved, &failed))
}

/// A value shortened for a one-line plan.
fn short(s: &str) -> String {
    let one = s.replace('\n', " ");
    if one.chars().count() <= 60 {
        one
    } else {
        one.chars().take(57).collect::<String>() + "..."
    }
}
