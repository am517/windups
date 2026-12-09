fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("tom", env!("CARGO_PKG_VERSION"));
    if let Some(as_json) = windups::base::help::requested(&args) {
        let commands = [
            (
                "bakeoff",
                "score the configured passage set with each candidate model, via llama.cpp (bakeoff [--config PATH] [--dry-run] [-j])",
            ),
            (
                "bench-search",
                "time the older cosine scan against the packed index on random unit vectors (bench-search [--count N] [--dim D] [--queries Q] [--k K] [--config PATH] [-j])",
            ),
        ];
        let v = env!("CARGO_PKG_VERSION");
        if as_json {
            println!("{}", windups::base::help::json(tom::PROFILE, v, &commands));
        } else {
            print!(
                "{}",
                windups::base::help::human(tom::PROFILE, v, tom::cli::COMMAND_LINE, &commands)
            );
        }
        windups::base::diagnostics::exit(0);
    }
    let (flags, args) = windups::base::flags::Flags::take(&args);
    let mut sub = args.get(1..).unwrap_or(&[]).to_vec();
    if flags.dry_run {
        sub.push("--dry-run".into());
    }
    if flags.json {
        sub.push("-j".into());
    }
    match args.first().map(String::as_str) {
        Some("bakeoff") => match tom::cli::run(&sub) {
            Ok(s) => print!("{s}"),
            Err(e) => {
                eprintln!("tom: {e}");
                windups::base::diagnostics::exit(if e.contains("usage:") { 2 } else { 1 });
            }
        },
        Some("bench-search") => match tom::bench::run(&sub) {
            Ok(s) => print!("{s}"),
            Err(e) => {
                eprintln!("tom: {e}");
                windups::base::diagnostics::exit(if e.contains("usage:") { 2 } else { 1 });
            }
        },
        _ => {
            eprintln!(
                "no subcommand given; use tom bakeoff or tom bench-search\n{}\nexample: tom bakeoff --dry-run\n-h for help",
                tom::cli::usage().trim_end()
            );
            windups::base::diagnostics::exit(2);
        }
    }
    windups::base::diagnostics::exit(0);
}
