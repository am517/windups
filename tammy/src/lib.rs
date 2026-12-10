//! Tammy (ingest): the super windup. `tammy ingest PATH...` calls Jack, Lauren and Suzan in
//! turn, as separate programs, so a folder of new files ends up identified, cataloged, tagged and
//! in the library. She never does their jobs herself.
pub mod config;
pub mod ingest;
pub mod steps;

/// Tammy's profile (who she is, what she does).
pub const PROFILE: &str = include_str!("../PROFILE.toml");

/// Usage line.
pub fn usage() -> &'static str {
    "usage: tammy ingest [--apply] [--dry-run] [--diagnostics[=PATH]] [--config PATH] PATH..."
}

/// Parses `ingest ...` (the arguments after diagnostics and help were taken out). `diag` is the
/// `--diagnostics` argument Tammy was given, to pass on.
pub fn parse(
    args: &[String],
    diag: Option<String>,
) -> Result<(ingest::Options, Option<std::path::PathBuf>), String> {
    let mut it = args.iter();
    if it.next().map(String::as_str) != Some("ingest") {
        return Err(format!("no command given\n{}", usage()));
    }
    let mut o = ingest::Options {
        diagnostics: diag,
        ..ingest::Options::default()
    };
    let mut config = None;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--apply" => o.apply = true,
            "--dry-run" | "-n" => o.dry_run = true,
            "--config" => {
                config = Some(
                    it.next()
                        .ok_or_else(|| format!("--config needs a path\n{}", usage()))?
                        .into(),
                )
            }
            f if f.starts_with('-') => return Err(format!("unknown flag: {f}\n{}", usage())),
            p => o.paths.push(p.to_string()),
        }
    }
    if o.paths.is_empty() {
        return Err(format!("no files or folders given\n{}", usage()));
    }
    Ok((o, config))
}

#[cfg(test)]
mod tests {
    #[test]
    fn profile_names_me() {
        assert!(super::PROFILE.contains("name = \"tammy\""));
    }

    #[test]
    fn parse_takes_ingest_its_flags_and_paths() {
        let a: Vec<String> = ["ingest", "--apply", "<a>", "--config", "<c>", "<b>"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (o, c) = super::parse(&a, None).unwrap();
        assert!(o.apply && !o.dry_run);
        assert_eq!(o.paths, vec!["<a>", "<b>"]);
        assert_eq!(c.unwrap(), std::path::PathBuf::from("<c>"));
        assert!(super::parse(&a[..1], None).is_err());
    }
}
