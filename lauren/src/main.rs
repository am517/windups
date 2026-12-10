fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("lauren", env!("CARGO_PKG_VERSION"));
    let v = env!("CARGO_PKG_VERSION");
    if let Some(as_json) = windups::base::help::requested(&args) {
        let commands = [(
            "(paths)",
            "write tags and cover art from Daniel's records into the files under PATH... (dry run unless --apply)",
        )];
        if as_json {
            println!(
                "{}",
                windups::base::help::json(lauren::PROFILE, v, &commands)
            );
        } else {
            let usage = format!("{} | lauren -h [-j] | lauren -V", lauren::cli::usage());
            print!(
                "{}",
                windups::base::help::human(lauren::PROFILE, v, &usage, &commands)
            );
        }
        windups::base::diagnostics::exit(0);
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("lauren {v}");
        windups::base::diagnostics::exit(0);
    }
    let (out, code) = lauren::cli::run(&args);
    if code == 2 {
        eprint!("{out}");
    } else {
        print!("{out}");
    }
    windups::base::diagnostics::exit(code);
}
