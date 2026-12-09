fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("larry", env!("CARGO_PKG_VERSION"));
    if let Some(as_json) = windups::base::help::requested(&args) {
        let commands = [
            (
                "hash",
                "print each file's content hash, partial by default; --store records it in larry.db (hash [--full] [--store] [-j] [--dry-run] FILE...)",
            ),
            (
                "list",
                "stored files with their hash kinds, and open proposals; read-only (list [-j])",
            ),
            (
                "sync",
                "send hashes to Daniel with the handshake; only new or changed files (sync [--all] [--dry-run])",
            ),
            (
                "full-pass",
                "when the device is idle, give files that only have a partial hash a whole-file hash, and index older files (full-pass [--force] [--reindex] [--max N] [--then-sync] [--dry-run])",
            ),
        ];
        let v = env!("CARGO_PKG_VERSION");
        if as_json {
            println!(
                "{}",
                windups::base::help::json(larry::PROFILE, v, &commands)
            );
        } else {
            print!(
                "{}",
                windups::base::help::human(larry::PROFILE, v, larry::cli::COMMAND_LINE, &commands)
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
        Some("hash") => {
            let r = match larry::cli::parse(&sub) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("larry: {e}");
                    windups::base::diagnostics::exit(2);
                }
            };
            let user = windups::paths::windup_config("larry");
            let cfg = match larry::Config::load(Some(&user)) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("larry: {e}");
                    windups::base::diagnostics::exit(1);
                }
            };
            let results = larry::cli::hash_all(&r, &cfg.hash);
            if r.json {
                print!("{}", larry::cli::json(&results));
            } else {
                print!("{}", larry::cli::human(&results));
            }
            if r.store {
                let mut store = None;
                if !r.dry_run {
                    let db = cfg.store.path();
                    match larry::store::Store::open(&db, cfg.store.busy_timeout_secs) {
                        Ok(s) => store = Some(s),
                        Err(e) => {
                            eprintln!("larry: cannot open {}: {e}", db.display());
                            windups::base::diagnostics::exit(1);
                        }
                    }
                }
                let outcomes = larry::record::record_all(&results, &mut store, r.dry_run);
                if !r.json {
                    eprint!("{}", larry::record::lines(&results, &outcomes));
                }
            }
            if r.lookalike {
                let mut store = None;
                if !r.dry_run {
                    let db = cfg.store.path();
                    match larry::store::Store::open(&db, cfg.store.busy_timeout_secs) {
                        Ok(s) => store = Some(s),
                        Err(e) => {
                            eprintln!("larry: cannot open {}: {e}", db.display());
                            windups::base::diagnostics::exit(1);
                        }
                    }
                }
                let mut report = larry::lookalike::run(&results, &mut store, &cfg.image, r.dry_run);
                report.push_str(&larry::vlookalike::run(
                    &results, &mut store, &cfg.video, r.dry_run,
                ));
                report.push_str(&larry::alookalike::run(
                    &results, &mut store, &cfg.audio, r.dry_run,
                ));
                report.push_str(&larry::tlookalike::run(
                    &results,
                    &mut store,
                    &cfg.text_cfgs(),
                    r.dry_run,
                ));
                if r.json {
                    eprintln!("{report}");
                } else {
                    print!("{report}");
                }
            }
            if results.iter().any(|(_, h)| h.is_err()) {
                windups::base::diagnostics::exit(1);
            }
        }
        Some("list") => match larry::list::run(&sub, flags.json) {
            Ok(s) => print!("{s}"),
            Err(e) => {
                eprintln!("larry: {e}");
                windups::base::diagnostics::exit(2);
            }
        },
        Some("full-pass") => {
            let user = windups::paths::windup_config("larry");
            match larry::Config::load(Some(&user)) {
                Ok(cfg) => windups::base::diagnostics::exit(larry::fullpass::main(&sub, &cfg)),
                Err(e) => {
                    eprintln!("larry: {e}");
                    windups::base::diagnostics::exit(1);
                }
            }
        }
        Some("sync") => {
            let user = windups::paths::windup_config("larry");
            match larry::Config::load(Some(&user)) {
                Ok(cfg) => windups::base::diagnostics::exit(larry::syncrun::main(&sub, &cfg)),
                Err(e) => {
                    eprintln!("larry: {e}");
                    windups::base::diagnostics::exit(1);
                }
            }
        }
        _ => {
            eprintln!("{}", larry::cli::missing_subcommand());
            windups::base::diagnostics::exit(2);
        }
    }
    windups::base::diagnostics::exit(0);
}
