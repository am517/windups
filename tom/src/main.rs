fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(as_json) = windups::base::help::requested(&args) {
        let commands = [(
            "bakeoff",
            "score the configured passage set with each candidate model, via llama.cpp (bakeoff [--config PATH] [--dry-run] [-j])",
        )];
        let v = env!("CARGO_PKG_VERSION");
        if as_json {
            println!("{}", windups::base::help::json(tom::PROFILE, v, &commands));
        } else {
            print!(
                "{}",
                windups::base::help::human(tom::PROFILE, v, tom::cli::COMMAND_LINE, &commands)
            );
        }
        return;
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
                std::process::exit(if e.contains("usage:") { 2 } else { 1 });
            }
        },
        _ => {
            eprintln!("{}", tom::cli::usage());
            std::process::exit(2);
        }
    }
}
