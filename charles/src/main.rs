//! `charles search [--config PATH] [--dry-run] QUERY...`
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(run(&args));
}

const USAGE: &str = "usage: charles search [--config PATH] [--dry-run] QUERY...";

/// When a subcommand or query is missing: a sentence, the usage line, one example, and help.
fn missing(sentence: &str) -> String {
    format!("{sentence}\n{USAGE}\nexample: charles search --dry-run mountain\n-h for help")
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
    let mut config = None;
    let mut words = Vec::new();
    let mut i = 1;
    let tail = &rest[1..];
    while i <= tail.len() {
        if i == tail.len() {
            break;
        }
        match tail[i].as_str() {
            "--config" => {
                if let Some(v) = tail.get(i + 1) {
                    config = Some(std::path::PathBuf::from(v));
                    i += 1;
                } else {
                    eprintln!("--config needs a path");
                    return 2;
                }
            }
            "--dry-run" | "-n" => {}
            a if a.starts_with('-') => {
                eprintln!("unknown flag {a}");
                return 2;
            }
            a => words.push(a.to_string()),
        }
        i += 1;
    }
    let query = words.join(" ");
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
}
