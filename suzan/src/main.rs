fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("suzan", env!("CARGO_PKG_VERSION"));
    let v = env!("CARGO_PKG_VERSION");
    if let Some(as_json) = windups::base::help::requested(&args) {
        let commands = [
            (
                "add",
                "register new files (or every file under folders) with Daniel, once each has stopped growing",
            ),
            (
                "watch",
                "keep registering new files from the watch folders (--once looks once)",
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
