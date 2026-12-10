const USAGE: &str = "walter [run [--once] [--dry-run] | note | pending | patrol [--all] [--wake CAPABILITY]] [--db PATH] [--config PATH] | links [--dry-run] | audit | status | health | backup | log | help | talk WORDS... | -h [-j]";

/// Walter's own commands, after the universal ones.
const OWN: [(&str, &str); 6] = [
    (
        "run",
        "run the windups whose tasks in Daniel's queue are ready, a few at a time (run [--once] [--dry-run])",
    ),
    (
        "pending",
        "list unfinished work; read-only, nobody is called",
    ),
    (
        "patrol",
        "discover windups, wake what waits, call Jack with what is due (patrol [--all] [--wake CAPABILITY])",
    ),
    ("note", "same as patrol"),
    ("audit", "read-only checks of every windup's database"),
    (
        "links",
        "check cross-catalog links and missing subtitles (links [--dry-run]); dangling links go to Julie, missing subtitles to Daniel",
    ),
];

fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("walter", env!("CARGO_PKG_VERSION"));
    if let Some(as_json) = windups::base::help::requested(&args) {
        let commands: Vec<(&str, &str)> = windups::base::commands::UNIVERSAL
            .iter()
            .chain(OWN.iter())
            .copied()
            .collect();
        let v = env!("CARGO_PKG_VERSION");
        if as_json {
            println!(
                "{}",
                windups::base::help::json(walter::PROFILE, v, &commands)
            );
        } else {
            print!(
                "{}",
                windups::base::help::human(walter::PROFILE, v, USAGE, &commands)
            );
        }
        windups::base::diagnostics::exit(0);
    }
    let (flags, args) = windups::base::flags::Flags::take(&args);
    if walter::universal::is_command(&args) {
        windups::base::diagnostics::exit(walter::universal::main(&args, flags.dry_run));
    }
    let r = match args.first().map(String::as_str) {
        Some(cmd @ ("pending" | "patrol" | "note")) => {
            let mut rest = args[1..].to_vec();
            if flags.dry_run {
                rest.push("--dry-run".into());
            }
            walter::run(cmd, &rest, &walter::caller::Process)
        }
        Some("run") => {
            let mut rest = args[1..].to_vec();
            if flags.dry_run {
                rest.push("--dry-run".into());
            }
            walter::drain::cli(&rest)
        }
        Some("links") => {
            let mut rest = args[1..].to_vec();
            if flags.dry_run {
                rest.push("--dry-run".into());
            }
            walter::links::cli(&rest)
        }
        _ => Err(format!(
            "no subcommand given; use walter run, pending, patrol, note or links\nusage: {USAGE}\nexample: walter patrol --dry-run\n-h for help"
        )),
    };
    match r {
        Ok(s) => print!("{s}"),
        Err(e) => {
            eprintln!("walter: {e}");
            windups::base::diagnostics::exit(1);
        }
    }
    windups::base::diagnostics::exit(0);
}
