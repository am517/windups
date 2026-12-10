fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("sally", env!("CARGO_PKG_VERSION"));
    let v = env!("CARGO_PKG_VERSION");
    if let Some(as_json) = windups::base::help::requested(&args) {
        let commands = [
            (
                "(paths)",
                "sort the files Daniel holds under PATH... by the rules (dry run unless --apply)",
            ),
            (
                "undo",
                "reverse the last run (or --run ID) from the undo log (dry run unless --apply)",
            ),
            (
                "fallback",
                "show or set where files go that match no rule (and Unsorted)",
            ),
            (
                "rules",
                "list the rules; rules edit changes them in your editor (saved only if valid); rules test FILE shows the match",
            ),
        ];
        if as_json {
            println!(
                "{}",
                windups::base::help::json(sally::PROFILE, v, &commands)
            );
        } else {
            let usage = format!("{} | sally -h [-j] | sally -V", sally::cli::usage());
            print!(
                "{}",
                windups::base::help::human(sally::PROFILE, v, &usage, &commands)
            );
        }
        windups::base::diagnostics::exit(0);
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("sally {v}");
        windups::base::diagnostics::exit(0);
    }
    let (out, code) = sally::cli::run(&args);
    if code == 2 {
        eprint!("{out}");
    } else {
        print!("{out}");
    }
    windups::base::diagnostics::exit(code);
}
