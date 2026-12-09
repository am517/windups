mod archive;
mod ask;
mod candidates;
mod cli;
mod completeness;
mod config;
mod conflicts;
mod credentials;
mod decide;
mod embedded_input;
mod escalate;
mod explain;
mod facts;
mod fetch;
mod filemeta;
mod handoff;
mod id_merge;
mod labels;
mod matcher;
mod meta;
mod objective;
mod offer;
mod online;
mod page_details;
mod pick;
mod print;
mod process;
mod profile;
mod providers;
mod qualities;
mod resolver;
mod reuse;
mod review;
mod run;
mod scan;
mod score;
mod secrets;
mod setcfg;
mod setflags;
mod settle;
mod similarity;
mod sorter;
mod source_id;
mod sources;
mod stage;
mod status;
mod sync;
#[cfg(test)]
mod testutil;
mod to_daniel;
mod tools;
mod universal;

fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("jack", env!("CARGO_PKG_VERSION"));
    if universal::is_command(&args) {
        windups::base::diagnostics::exit(universal::main(&args));
    }
    let cli = cli::Cli::read(std::iter::once("jack".to_string()).chain(args.iter().cloned()))
        .unwrap_or_else(|e| e.exit());
    if cli.help {
        print!("{}", profile::help(cli.windup));
        windups::base::diagnostics::exit(0);
    }
    // A dry run makes no folder and writes no config.
    if !cli.dry_run {
        universal::ensure_folder(cli.config.as_deref());
    }
    crate::handoff::set_caller(cli.caller.clone());
    if !cli.windup && !cli.paths.is_empty() && !(cli.set && secrets::has_secret(&cli)) {
        let listed = cli
            .paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let kind = if cli.dry_run {
            "dry run"
        } else if cli.print {
            "print"
        } else {
            "identify"
        };
        eprintln!("jack: {kind}: {listed}");
        let _ = std::io::Write::flush(&mut std::io::stderr());
    }
    // One cache for the whole run: repeated lookups of the same record are answered once.
    let http = providers::CachedHttp::new(&providers::Ureq);
    match run::run(&cli, &http) {
        Ok((s, printed, failed)) => {
            if cli.windup {
                // machine-readable result or failure only
                print!("{printed}");
            } else if s.trim().is_empty() && printed.trim().is_empty() {
                eprintln!("jack: finished without saying what happened");
                windups::base::diagnostics::exit(1);
            } else if printed.is_empty() {
                print!("{s}");
            } else {
                eprint!("{s}");
                print!("{printed}");
            }
            let _ = std::io::Write::flush(&mut std::io::stdout());
            let _ = std::io::Write::flush(&mut std::io::stderr());
            if failed > 0 {
                windups::base::diagnostics::exit(1);
            }
        }
        Err(e) => {
            if cli.windup {
                println!("{}", windups::base::flags::error_json(&e));
            } else {
                eprintln!("jack: {e}");
            }
            windups::base::diagnostics::exit(2);
        }
    }
    windups::base::diagnostics::exit(0);
}
