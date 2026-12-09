//! Jack on the shared core: the universal commands (`jack status`, `jack backup`, `jack talk ...`;
//! see windups/COMMANDS.md) plus his own action, `identify`.
use crate::archive::Archive;
use crate::config::{self, Config};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use windups::base::commands::{self, Action, Command, Hooks, Windup};
use windups::base::layout::Layout;

pub struct Jack {
    pub cfg: Config,
    pub layout: Layout,
    pub archive: Archive,
    config_arg: Option<PathBuf>,
}

const ACTIONS: &[&str] = &["identify", "setup", "ask"];

/// `jack status`, read-only. Exit 0 ok, 2 error.
fn status_only(config_arg: Option<&Path>, json: bool) -> i32 {
    match crate::status::run(config_arg, json) {
        Ok(text) => {
            print!("{}", text);
            0
        }
        Err(e) => {
            if json {
                println!("{}", windups::base::flags::error_json(&e));
            } else {
                eprintln!("jack: {e}");
            }
            2
        }
    }
}

/// `jack <universal command|action> ...`, unless a file or folder of that name is meant.
pub fn is_command(args: &[String]) -> bool {
    let (_, rest) = windups::base::flags::Flags::take(args);
    let (_, rest) = split_config(&rest);
    let Some(first) = rest.first() else {
        return false;
    };
    if Path::new(first).exists() {
        return false;
    }
    commands::parse(&rest).is_some() || ACTIONS.contains(&first.as_str())
}

fn split_config(args: &[String]) -> (Option<PathBuf>, Vec<String>) {
    let (mut cfg, mut rest) = (None, Vec::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.strip_prefix("--config") {
            Some("") => cfg = it.next().map(PathBuf::from),
            Some(v) if v.starts_with('=') => cfg = Some(PathBuf::from(&v[1..])),
            _ => rest.push(a.clone()),
        }
    }
    (cfg, rest)
}

impl Jack {
    pub fn open(config_arg: Option<&Path>) -> Result<Self, String> {
        let cfg = config::load(config_arg)?;
        let archive = crate::archive::open(&cfg.archive)?;
        Ok(Jack {
            layout: config::layout(config_arg),
            cfg,
            archive,
            config_arg: config_arg.map(Path::to_path_buf),
        })
    }
}

/// Sync to the configured target, then keep the event log within its limits. One report line.
pub fn sync_with(a: &mut Archive, cfg: &Config) -> String {
    let line = match crate::sync::connect(&cfg.archive, &cfg.store, &cfg.relationships) {
        Ok(mut c) => {
            let mut line = crate::sync::report(
                a,
                c.target.as_deref_mut(),
                cfg.archive.sync_batch,
                cfg.archive.refusal_notes,
            );
            if let Some(n) = c.notice {
                line = format!("{n}; {line}");
            }
            if let Some(h) = c.hint {
                line = line.replacen("no sync target configured", &h, 1);
            }
            line
        }
        Err(e) => format!("archive: sync skipped ({e})"),
    };
    let detail = line.clone();
    let _ = windups::base::events::append(a.conn(), "sync", &detail);
    match windups::base::events::compact(a.conn(), &cfg.core.events) {
        Ok(_) => line,
        Err(e) => format!("{line}; event log: {e}"),
    }
}

/// The end-of-run sync (opens jack.db itself).
pub fn sync_line(cfg: &Config) -> String {
    match crate::archive::open(&cfg.archive) {
        Ok(mut a) => sync_with(&mut a, cfg),
        Err(e) => format!("warning: archive: {e}"),
    }
}

impl Windup for Jack {
    fn name(&self) -> &str {
        "jack"
    }
    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }
    fn layout(&self) -> &Layout {
        &self.layout
    }
    fn core_cfg(&self) -> &windups::base::config::BaseCfg {
        &self.cfg.core
    }
    fn conn(&mut self) -> &mut rusqlite::Connection {
        self.archive.conn()
    }
    fn status(&mut self) -> Result<String, String> {
        let (all, left) = self.archive.counts()?;
        let a = &self.cfg.archive;
        let target = crate::sync::status_target(a, &self.cfg.store, &self.cfg.relationships);
        let mut out =
            format!("records: {all} kept, {left} not yet synced (sync target: {target})\n");
        for (file, reason) in self.archive.refusals()? {
            let file = if file.is_empty() {
                "unknown file".into()
            } else {
                file
            };
            out.push_str(&format!("  refused: {file} - {reason}\n"));
        }
        out.push_str(&crate::status::human(&crate::status::records(
            self.archive.conn(),
        )?));
        Ok(out)
    }
    fn sync(&mut self) -> Result<String, String> {
        Ok(sync_with(&mut self.archive, &self.cfg))
    }
    /// Every record as handoff JSON v1, one per line: `-` (or nothing) = stdout, else a folder.
    fn export(&mut self, dest: Option<&str>) -> Result<String, String> {
        let (mut w, to): (Box<dyn std::io::Write>, String) = match dest {
            None | Some("-") => (Box::new(std::io::stdout().lock()), "stdout".into()),
            Some(dir) => {
                std::fs::create_dir_all(dir).map_err(|e| format!("{dir}: {e}"))?;
                let p = Path::new(dir).join(format!("jack-export-{}.jsonl", crate::archive::now()));
                let f = std::fs::File::create(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                (
                    Box::new(std::io::BufWriter::new(f)),
                    p.display().to_string(),
                )
            }
        };
        let (mut after, mut n) = (0, 0);
        loop {
            let page = self
                .archive
                .page(after, self.cfg.archive.sync_batch.max(1))?;
            let Some(last) = page.last() else { break };
            after = last.seq;
            for r in &page {
                writeln!(w, "{}", r.handoff).map_err(|e| e.to_string())?;
                n += 1;
            }
        }
        w.flush().map_err(|e| e.to_string())?;
        Ok(format!("exported {n} record(s) to {to}"))
    }
    fn actions(&self) -> Vec<Action> {
        actions()
    }
    fn action(&mut self, name: &str, rest: &[String]) -> Result<String, String> {
        if name == "setup" {
            if rest.iter().any(|a| a == "--dry-run") {
                return Ok(
                    "dry run: would make my folder and write a starter config; nothing was done"
                        .into(),
                );
            }
            let n = first_run(&self.layout)?;
            return Ok(if n.is_empty() {
                "already set up".into()
            } else {
                n.join("\n")
            });
        }
        if name == "ask" {
            let (kind, filter) = crate::ask::Filter::parse(rest)?;
            return crate::ask::query(&self.archive, kind, &filter);
        }
        if name != "identify" {
            return Err(format!("I don't know how to {name}"));
        }
        if rest.is_empty() {
            return Err("identify what? give file or folder paths".into());
        }
        let mut argv = vec!["jack".to_string()];
        argv.extend(rest.iter().cloned());
        if let Some(c) = &self.config_arg {
            argv.push("--config".into());
            argv.push(c.to_string_lossy().into_owned());
        }
        let cli = crate::cli::Cli::read(argv).map_err(|e| e.to_string())?;
        crate::run::run(&cli, &crate::providers::Ureq).map(|(s, _, _)| s)
    }
}

/// Starter config written into a new data folder (the full defaults are built in).
const STARTER_CONFIG: &str = "# Jack's config. Every setting and its default: config/jack.toml in the windups repo\n# (Debian: /usr/share/windups-jack/config.toml.example). Add only what you change.\n";

/// Makes the data folder and ~/.local/bin/jack when this is the default folder (see LAYOUT.md).
pub fn first_run(l: &Layout) -> Result<Vec<String>, String> {
    let (Ok(exe), Some(home)) = (std::env::current_exe(), std::env::var_os("HOME")) else {
        return Ok(vec![]);
    };
    let bin = Path::new(&home).join(".local/bin");
    let notes = windups::base::install::first_run(l, &exe, &bin, STARTER_CONFIG)?;
    Ok(quiet_not_ours(l, notes))
}

/// "left <path> alone (not ours)" is shown once; a marker in Jack's data folder remembers it.
/// Later runs stay quiet. Leaner than threading --verbose through every entry point.
fn quiet_not_ours(l: &Layout, notes: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for n in notes {
        if n.contains("not ours") {
            let marker = l.dir.join("bin-not-ours");
            if marker.exists() {
                continue;
            }
            let _ = std::fs::write(
                &marker,
                format!(
                    "{n}
"
                ),
            );
        }
        out.push(n);
    }
    out
}

/// Called once before any run; quiet unless it made something.
pub fn ensure_folder(config_arg: Option<&Path>) {
    match first_run(&config::layout(config_arg)) {
        Ok(n) => n.iter().for_each(|l| eprintln!("jack: {l}")),
        Err(e) => eprintln!("jack: warning: setup: {e}"),
    }
}

/// Jack's own commands (his one job), after the universal ones.
pub fn actions() -> Vec<Action> {
    vec![
        Action {
            name: "identify",
            keywords: &["identify", "metadata", "fetch", "lookup"],
            help: "find out what files are (identify PATH...; same as jack PATH...)",
        },
        Action {
            name: "setup",
            keywords: &["setup", "install", "folder"],
            help: "make Jack's data folder and the ~/.local/bin/jack link (first run does it too)",
        },
        Action {
            name: "ask",
            keywords: &["ask", "summaries", "images", "posters"],
            help: "subjective data from jack.db as JSON (ask summaries|images [--file PATH] [--id ID])",
        },
    ]
}

pub fn main(args: &[String]) -> i32 {
    let (uf, args) = windups::base::flags::Flags::take(args);
    let (config_arg, rest) = split_config(&args);
    let cmd = if let Some(c) = commands::parse(&rest) {
        c
    } else if rest.first().is_some_and(|s| ACTIONS.contains(&s.as_str())) {
        Command::Action(rest[0].clone(), rest[1..].to_vec())
    } else {
        return 2;
    };
    let cmd = if uf.dry_run {
        match commands::apply_dry_run(cmd) {
            Ok(c) => c,
            Err(r) => {
                println!("{}", r.text);
                return 0;
            }
        }
    } else {
        cmd
    };
    let to_stdout = matches!(&cmd, Command::Export(None))
        || matches!(&cmd, Command::Export(Some(d)) if d == "-");
    let talk = matches!(cmd, Command::Talk(_));
    // `status` only reads: no first-run setup, and jack.db is opened read-only.
    if matches!(cmd, Command::Status) {
        return status_only(config_arg.as_deref(), uf.json || uf.windup);
    }
    // `jack talk status` is the same read-only status; talk's event log entry is skipped.
    if let Command::Talk(words) = &cmd
        && words.trim().eq_ignore_ascii_case("status")
    {
        eprintln!("ran: jack status");
        return status_only(config_arg.as_deref(), uf.json || uf.windup);
    }
    if !uf.dry_run {
        ensure_folder(config_arg.as_deref());
    }
    let r = Jack::open(config_arg.as_deref()).and_then(|mut j| {
        let hooks = Hooks {
            helper: &windups::base::talk::NoHelper,
            off_device: &windups::base::snapshot::NoOffDevice,
        };
        commands::dispatch(&mut j, cmd, &hooks)
    });
    match r {
        Ok(r) => {
            if talk {
                eprintln!("ran: jack {}", r.ran);
            }
            let text = r.text.trim_end();
            if to_stdout {
                eprintln!("{text}");
            } else {
                println!("{text}");
            }
            0
        }
        Err(e) => {
            if uf.windup || uf.json {
                println!("{}", windups::base::flags::error_json(&e));
            } else {
                eprintln!("jack: {e}");
            }
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windups::base::snapshot::NoOffDevice;
    use windups::base::talk::NoHelper;

    const H: Hooks = Hooks {
        helper: &NoHelper,
        off_device: &NoOffDevice,
    };

    fn jack(d: &tempfile::TempDir) -> Jack {
        let c = d.path().join("config.toml");
        let backups = d.path().join("backups");
        std::fs::write(
            &c,
            format!(
                "[store]\nenabled = false\n[core.snapshots]\ndir = {:?}\n[providers.tmdb]\nread_token = \"sekrit\"\n",
                backups.to_str().unwrap()
            ),
        )
        .unwrap();
        Jack::open(Some(&c)).unwrap()
    }

    fn run(j: &mut Jack, args: &[&str]) -> commands::Reply {
        let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        commands::dispatch(j, commands::parse(&a).unwrap(), &H).unwrap()
    }

    #[test]
    fn jack_answers_the_universal_commands_from_his_own_folder() {
        let d = tempfile::tempdir().unwrap();
        let mut j = jack(&d);
        assert_eq!(j.layout.db, d.path().join("jack.db"));
        assert_eq!(
            std::path::PathBuf::from(&j.cfg.archive.database),
            j.layout.db
        );
        j.archive
            .write(&crate::archive::tests::handoff("Heat"))
            .unwrap();
        let s = run(&mut j, &["status"]).text;
        assert!(
            s.contains("schema v4") && s.contains("records: 1 kept, 1 not yet synced"),
            "{s}"
        );
        assert!(run(&mut j, &["version"]).text.starts_with("jack 0."));
        let b = run(&mut j, &["backup"]).text;
        assert!(b.contains("checked ok") && b.contains("backups"), "{b}");
        assert!(
            run(&mut j, &["health"])
                .text
                .contains("integrity: ok; schema v4; backups: ok")
        );
        let c = run(&mut j, &["config"]).text;
        assert!(c.contains("<hidden>") && !c.contains("sekrit"), "{c}");
        let out = d.path().join("out");
        let e = run(&mut j, &["export", out.to_str().unwrap()]).text;
        assert!(e.starts_with("exported 1 record(s)"), "{e}");
        let s = run(&mut j, &["sync"]).text;
        assert!(s.contains("no sync target configured"), "{s}");
        let log = run(&mut j, &["log"]).text;
        assert!(
            log.contains(" record jack-") && log.contains(" backup "),
            "{log}"
        );
        let e = commands::dispatch(&mut j, Command::Talk("please identify".into()), &H)
            .err()
            .unwrap();
        assert!(
            e.contains("identify what?"),
            "talk found Jack's own action: {e}"
        );
        assert!(
            run(&mut j, &["log"])
                .text
                .contains("\"please identify\" -> identify")
        );
    }

    #[test]
    fn a_real_path_named_like_a_command_is_a_path() {
        assert!(is_command(&["talk".into(), "hi".into()]));
        assert!(is_command(&["ask".into(), "summaries".into()]));
        assert!(is_command(&[
            "--windup".into(),
            "ask".into(),
            "images".into()
        ]));
        assert!(!is_command(&["movie.mkv".into()]));
        let (c, rest) = split_config(&[
            "log".into(),
            "--config".into(),
            "/x.toml".into(),
            "5".into(),
        ]);
        assert_eq!(
            (c, rest),
            (
                Some(PathBuf::from("/x.toml")),
                vec!["log".into(), "5".into()]
            )
        );
        let (c, _) = split_config(&["status".into(), "--config=/y.toml".into()]);
        assert_eq!(c, Some(PathBuf::from("/y.toml")));
    }

    #[test]
    fn the_not_ours_notice_is_shown_once_then_remembered() {
        let d = tempfile::tempdir().unwrap();
        let l = Layout {
            name: "jack".into(),
            dir: d.path().to_path_buf(),
            ..config::layout(None)
        };
        let line = format!("left {} alone (not ours)", d.path().join("jack").display());
        let first = quiet_not_ours(&l, vec![line.clone(), "made a folder".into()]);
        assert_eq!(first, vec![line.clone(), "made a folder".to_string()]);
        assert!(d.path().join("bin-not-ours").exists());
        let second = quiet_not_ours(&l, vec![line, "made a folder".into()]);
        assert_eq!(second, vec!["made a folder".to_string()]);
    }
}
