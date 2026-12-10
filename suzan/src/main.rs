fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("suzan", env!("CARGO_PKG_VERSION"));
    let v = env!("CARGO_PKG_VERSION");
    if let Some(as_json) = windups::base::help::requested(&args) {
        let commands = [
            (
                "(paths)",
                "move the files Daniel holds under PATH... into the library (dry run unless --apply)",
            ),
            (
                "undo",
                "reverse the last run (or --run ID) from the undo log (dry run unless --apply)",
            ),
        ];
        if as_json {
            println!(
                "{}",
                windups::base::help::json(suzan::PROFILE, v, &commands)
            );
        } else {
            let usage = format!("{} | suzan -h [-j] | suzan -V", suzan::cli::usage());
            print!(
                "{}",
                windups::base::help::human(suzan::PROFILE, v, &usage, &commands)
            );
        }
        windups::base::diagnostics::exit(0);
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("suzan {v}");
        windups::base::diagnostics::exit(0);
    }
    let (out, code) = suzan::cli::run(&args);
    if code == 2 {
        eprint!("{out}");
    } else {
        print!("{out}");
    }
    windups::base::diagnostics::exit(code);
}
