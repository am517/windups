fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("daniel", env!("CARGO_PKG_VERSION"));
    if let Some(as_json) = windups::base::help::requested(&args) {
        let commands = [
            (
                "ingest",
                "load handoff JSON files (or - for stdin) into media.db (ingest [--db PATH] [--dry-run] FILE... | -)",
            ),
            ("accept", "same as ingest"),
            (
                "status",
                "files and their media rows, plus counts; read-only unless --upgrade (status [--db PATH] [--upgrade] [-j])",
            ),
            (
                "connected",
                "everything connected to a person, place, thing, idea or topic (connected [--id N] [--depth N] [-j] [--dry-run] NAME)",
            ),
            (
                "find",
                "word search over the catalogs, a short candidate list (find [--catalog NAME]... [--label L]... [--has Q]... [--limit N] [-j] [--dry-run] [WORDS...])",
            ),
            (
                "serve",
                "take synced records over a Unix socket (serve [--socket PATH] [--db PATH])",
            ),
            (
                "take-subtitles",
                "take Walter's missing-subtitles findings and call Olivia (take-subtitles [--db PATH] [--dry-run])",
            ),
            (
                "record-subtitles",
                "write Olivia's language and speaker judgement (record-subtitles [--db PATH] --id N --language LANG --language-confidence F [--speaker-count N] [--speaker-confidence F] [--dry-run])",
            ),
        ];
        let v = env!("CARGO_PKG_VERSION");
        if as_json {
            println!(
                "{}",
                windups::base::help::json(daniel::PROFILE, v, &commands)
            );
        } else {
            let usage = "daniel ingest|accept [--db PATH] [--dry-run] FILE...|- | daniel find [--catalog NAME]... [--label L]... [--has Q]... [--limit N] [-j] [--dry-run] [WORDS...] | daniel connected [--id N] [--depth N] [-j] [--dry-run] NAME | daniel serve [--socket PATH] [--db PATH] | daniel status [--db PATH] [--upgrade] [-j] | daniel take-subtitles [--db PATH] [--dry-run] | daniel record-subtitles [--db PATH] --id N --language LANG --language-confidence F [--speaker-count N] [--speaker-confidence F] [--dry-run] | daniel -h [-j]";
            print!(
                "{}",
                windups::base::help::human(daniel::PROFILE, v, usage, &commands)
            );
        }
        windups::base::diagnostics::exit(0);
    }
    let (flags, args) = windups::base::flags::Flags::take(&args);
    let sub = |rest: &[String]| -> Vec<String> {
        let mut s = rest.to_vec();
        if flags.dry_run {
            s.push("--dry-run".into());
        }
        if flags.json {
            s.push("-j".into());
        }
        s
    };
    match args.first().map(String::as_str) {
        Some("serve") if flags.dry_run => {
            println!(
                "dry run: would listen for the other windups on my socket; nothing was started"
            );
        }
        Some("serve") => {
            if let Err(e) = daniel::serve::run(&sub(&args[1..])) {
                eprintln!("daniel: {e}");
                windups::base::diagnostics::exit(if e.starts_with("usage:") { 2 } else { 1 });
            }
        }
        Some("connected") => match daniel::connected_cli::run(&sub(&args[1..])) {
            Ok(s) => print!("{s}"),
            Err(e) => {
                eprintln!("daniel: {e}");
                windups::base::diagnostics::exit(if e.contains("usage:") { 2 } else { 1 });
            }
        },
        Some("find") => match daniel::find_cli::run(&sub(&args[1..])) {
            Ok(s) => print!("{s}"),
            Err(e) => {
                eprintln!("daniel: {e}");
                windups::base::diagnostics::exit(if e.contains("usage:") { 2 } else { 1 });
            }
        },
        Some("record-subtitles") => match daniel::subtitles::run_record(&sub(&args[1..])) {
            Ok(s) => print!("{s}"),
            Err(e) => {
                eprintln!("daniel: {e}");
                windups::base::diagnostics::exit(if e.contains("usage:") { 2 } else { 1 });
            }
        },
        Some("take-subtitles") => match daniel::subtitles::run(&sub(&args[1..])) {
            Ok(s) => print!("{s}"),
            Err(e) => {
                eprintln!("daniel: {e}");
                windups::base::diagnostics::exit(if e.contains("usage:") { 2 } else { 1 });
            }
        },
        Some("status") => match daniel::status::run(&sub(&args[1..])) {
            Ok(s) => print!("{s}"),
            Err(e) => {
                eprintln!("daniel: {e}");
                windups::base::diagnostics::exit(if e.contains("usage:") { 2 } else { 1 });
            }
        },
        Some("ingest" | "accept") => match daniel::ingest::run(&sub(&args[1..])) {
            Ok((s, 0)) => print!("{s}"),
            Ok((s, n)) => {
                print!("{s}");
                eprintln!("daniel: {n} failed");
                windups::base::diagnostics::exit(1);
            }
            Err(e) => {
                eprintln!("daniel: {e}");
                windups::base::diagnostics::exit(if e.starts_with("usage:") { 2 } else { 1 });
            }
        },
        _ => {
            eprintln!(
                "no subcommand given; use daniel ingest, find, connected, serve, status, take-subtitles or record-subtitles\n{}\nexample: daniel find --dry-run mountain\n-h for help",
                daniel::ingest::usage().trim_end()
            );
            windups::base::diagnostics::exit(2);
        }
    }
    windups::base::diagnostics::exit(0);
}
