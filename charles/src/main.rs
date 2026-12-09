//! `charles search [--config PATH] [--dry-run] QUERY...`
fn main() {
    let args: Vec<String> = windups::base::diagnostics::args("charles", env!("CARGO_PKG_VERSION"));
    windups::base::diagnostics::exit(run(&args));
}

const USAGE: &str = "usage: charles search [--config PATH] [--dry-run] QUERY...";

/// When a subcommand or query is missing: a sentence, the usage line, one example, and help.
fn missing(sentence: &str) -> String {
    format!("{sentence}\n{USAGE}\nexample: charles search --dry-run mountain\n-h for help")
}

/// The words after `search`: `--config PATH` and `--dry-run` may come before, between or after
/// the query words (a quoted query is one word); `--` ends the flags. Returns the config path and
/// the query words joined by single spaces.
fn parse_search(tail: &[String]) -> Result<(Option<std::path::PathBuf>, String), String> {
    let mut config = None;
    let mut words = Vec::new();
    let mut it = tail.iter();
    let mut flags_done = false;
    while let Some(a) = it.next() {
        match a.as_str() {
            _ if flags_done => words.push(a.clone()),
            "--" => flags_done = true,
            "--config" => match it.next() {
                Some(v) => config = Some(std::path::PathBuf::from(v)),
                None => return Err("--config needs a path".into()),
            },
            "--dry-run" | "-n" => {}
            f if f.starts_with('-') && f.len() > 1 => return Err(format!("unknown flag {f}")),
            w => words.push(w.to_string()),
        }
    }
    Ok((config, words.join(" ")))
}

fn run(args: &[String]) -> i32 {
    if let Some(as_json) = windups::base::help::requested(args) {
        let commands = [(
            "search",
            "plan a search: local SearXNG when it answers, else the user's browser (search [--config PATH] [--dry-run] QUERY...)",
        )];
        let v = env!("CARGO_PKG_VERSION");
        if as_json {
            println!(
                "{}",
                windups::base::help::json(charles::PROFILE, v, &commands)
            );
        } else {
            print!(
                "{}",
                windups::base::help::human(
                    charles::PROFILE,
                    v,
                    "charles search [--config PATH] [--dry-run] QUERY... | charles -h [-j] | -V",
                    &commands
                )
            );
        }
        return 0;
    }
    let (flags, rest) = windups::base::flags::Flags::take(args);
    if rest.iter().any(|a| a == "-V" || a == "--version") {
        println!("charles {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    if rest.first().map(String::as_str) != Some("search") {
        let sentence = if rest.is_empty() {
            "no subcommand given; use charles search QUERY..."
        } else {
            "unknown subcommand; use charles search QUERY..."
        };
        eprintln!("{}", missing(sentence));
        return 2;
    }
    let (config, query) = match parse_search(&rest[1..]) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    if query.trim().is_empty() {
        eprintln!("{}", missing("no search query given"));
        return 2;
    }
    let cfg = match charles::config::Config::load(config.as_deref()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    match charles::search::plan(&cfg, &query, &charles::search::HttpInstance) {
        Ok(p) => match charles::search::execute(
            &p,
            flags.dry_run,
            &charles::search::SystemBrowser,
            std::time::Duration::from_secs(cfg.search.request_timeout_secs.max(1)),
        ) {
            Ok(text) => {
                print!("{text}");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                2
            }
        },
        Err(e) => {
            eprintln!("{e}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_subcommand_says_to_use_search() {
        let e = missing("no subcommand given; use charles search QUERY...");
        assert!(
            e.starts_with("no subcommand given; use charles search QUERY...\n"),
            "{e}"
        );
        assert!(e.contains("usage: charles search"), "{e}");
        assert!(
            e.contains("example: charles search --dry-run mountain"),
            "{e}"
        );
        assert!(e.ends_with("-h for help"));
    }

    fn words(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn flags_before_between_and_after_the_query_all_parse() {
        for args in [
            &["--dry-run", "big", "buck", "bunny"][..],
            &["big", "buck", "bunny", "--dry-run"],
            &["big", "--dry-run", "buck", "bunny"],
            &["--dry-run", "big buck bunny"],
            &["big buck bunny", "--dry-run"],
            &["big buck bunny"],
            &["-n", "--", "big", "buck", "bunny"],
        ] {
            let (c, q) = parse_search(&words(args)).unwrap();
            assert_eq!((c, q.as_str()), (None, "big buck bunny"), "{args:?}");
        }
        let (c, q) =
            parse_search(&words(&["--config", "c.toml", "mountain", "--dry-run"])).unwrap();
        assert_eq!(
            (c.unwrap().to_str(), q.as_str()),
            (Some("c.toml"), "mountain")
        );
        let (c, q) = parse_search(&words(&["mountain", "--config", "c.toml"])).unwrap();
        assert_eq!((c.is_some(), q.as_str()), (true, "mountain"));
    }

    #[test]
    fn an_unknown_flag_or_a_missing_config_path_is_an_error_and_no_words_is_empty() {
        assert!(parse_search(&words(&["--nope", "x"])).is_err());
        assert!(parse_search(&words(&["x", "--config"])).is_err());
        assert_eq!(parse_search(&words(&["--dry-run"])).unwrap().1, "");
    }
}
