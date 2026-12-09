fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("olivia", env!("CARGO_PKG_VERSION"));
    if let Some(as_json) = windups::base::help::requested(&args) {
        let commands = [
            (
                "verify",
                "check that existing subtitles are present and usable (verify [--path FILE] [--dry-run] [-j])",
            ),
            (
                "transcribe",
                "plan or run speech-to-text when subtitles are missing (transcribe [--path FILE] [--config PATH] [--dry-run] [-j])",
            ),
        ];
        let v = env!("CARGO_PKG_VERSION");
        if as_json {
            println!(
                "{}",
                windups::base::help::json(olivia::PROFILE, v, &commands)
            );
        } else {
            print!(
                "{}",
                windups::base::help::human(
                    olivia::PROFILE,
                    v,
                    olivia::cli::COMMAND_LINE,
                    &commands
                )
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
        Some("verify") => finish(olivia::cli::run("verify", &sub)),
        Some("transcribe") => finish(olivia::cli::run("transcribe", &sub)),
        _ => {
            eprintln!(
                "{}",
                olivia::cli::missing("no subcommand given; use olivia verify or olivia transcribe")
            );
            windups::base::diagnostics::exit(2);
        }
    }
}

fn finish(r: Result<String, String>) {
    match r {
        Ok(s) => print!("{s}"),
        Err(e) => {
            eprintln!("olivia: {e}");
            windups::base::diagnostics::exit(if e.contains("usage:") { 2 } else { 1 });
        }
    }
    windups::base::diagnostics::exit(0);
}
