fn main() {
    // The --diagnostics argument as given, to pass on to the windups Tammy calls.
    let diag = std::env::args()
        .skip(1)
        .rfind(|a| a == "--diagnostics" || a.starts_with("--diagnostics="));
    let args: Vec<String> = windups::base::diagnostics::args("tammy", env!("CARGO_PKG_VERSION"));
    let v = env!("CARGO_PKG_VERSION");
    if let Some(as_json) = windups::base::help::requested(&args) {
        let commands = [(
            "ingest",
            "identify, catalog, tag and file PATH... by calling jack, lauren and suzan (preview unless --apply; --dry-run writes nothing)",
        )];
        if as_json {
            println!(
                "{}",
                windups::base::help::json(tammy::PROFILE, v, &commands)
            );
        } else {
            let usage = format!("{} | tammy -h [-j] | tammy -V", tammy::usage());
            print!(
                "{}",
                windups::base::help::human(tammy::PROFILE, v, &usage, &commands)
            );
        }
        windups::base::diagnostics::exit(0);
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("tammy {v}");
        windups::base::diagnostics::exit(0);
    }
    let (o, config) = match tammy::parse(&args, diag) {
        Ok(p) => p,
        Err(e) => {
            windups::base::diagnostics::error(
                windups::base::diag_codes::Code::Usage,
                &e,
                serde_json::json!({}),
            );
            eprintln!("tammy: {e}");
            windups::base::diagnostics::exit(2);
        }
    };
    let cfg = match tammy::config::Config::load(config.as_deref()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("tammy: {e}");
            windups::base::diagnostics::exit(2);
        }
    };
    let (out, code) = tammy::ingest::ingest(&cfg, &o, &mut tammy::steps::Processes);
    print!("{out}");
    windups::base::diagnostics::exit(code);
}
