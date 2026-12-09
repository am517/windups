//! A whole run over all given paths.
use crate::config::{self, Settings};
use crate::credentials;
use crate::providers::{self, Http};
use crate::source_id;
use crate::{cli::*, print::*, process::*, scan::*, secrets::*, setflags::*};
use std::fmt::Write as _;

/// Returns (report text, --print output, number of failed files).
pub(crate) fn run(cli: &Cli, http: &dyn Http) -> Result<(String, String, usize), String> {
    if let Some(value) = &cli.x {
        source_id::x_status(value)?;
    }
    if let Some(value) = &cli.wikidata {
        source_id::require_wikidata(value)?;
    }
    if let Some(value) = &cli.wikipedia {
        source_id::require_wikipedia(value)?;
    }
    if let Some(value) = &cli.tvmaze {
        source_id::require_tvmaze(value)?;
    }
    if let Some(value) = &cli.itunes {
        source_id::require_itunes(value)?;
    }
    let key_failures = rejected_keys(cli);
    if let (Some(t), Some(f)) = (
        &cli.kind,
        cli.tv.then_some("tv").or(cli.movie.then_some("movie")),
    ) && t != f
    {
        return Err(format!("--{f} conflicts with --type {t}"));
    }
    let mut pre = String::new();
    if cli.set {
        pre = save_flags(cli)?;
        if cli.paths.is_empty() || has_secret(cli) {
            if has_secret(cli) && !cli.paths.is_empty() {
                pre.push_str(
                    "not scanning: setting a key does not process files (run again without --set)\n",
                );
            }
            return Ok((pre, String::new(), key_failures));
        }
    } else if cli.paths.is_empty() {
        return Err("no files or directories given (see --help)".into());
    }
    let mut cfg = config::load(cli.config.as_deref())?;
    cfg.windup = cli.windup;
    cfg.picks = cli.pick.clone();
    if let Some(n) = cli.limit {
        cfg.candidates.per_source = n.max(1);
    }
    // discover relationships (assistant / matchmaker / database / llm); isolation if nobody answers
    let found = windups::base::relationships::resolve(
        cfg.relationships.clone(),
        &windups::base::relationships::NoDirectory,
    );
    cfg.relationships = found.rels;
    if !cli.windup {
        for n in &found.notes {
            if n.contains("no relationships configured") {
                continue;
            }
            pre.push_str(&format!("{n}\n"));
        }
    }
    if !found.changed.is_empty()
        && let Some(p) = cli.config.as_deref()
        && let Err(e) = config::save_relationships(p, &found.changed)
    {
        pre.push_str(&format!("warning: relationships: {e}\n"));
    }
    if let Some(p) = &cli.providers {
        cfg.providers.order = p.clone();
    }
    // credential flags beat config and embedded keys (this run)
    for key in credentials::check(cli).0 {
        let providers = &mut cfg.providers;
        match key.config_key {
            "providers.tmdb.api_key" => {
                providers.tmdb.api_key = key.value;
                providers.tmdb.read_token.clear();
            }
            "providers.tmdb.read_token" => {
                providers.tmdb.read_token = key.value;
                providers.tmdb.api_key.clear();
            }
            "providers.thetvdb.api_key" => providers.thetvdb.api_key = key.value,
            "providers.thetvdb.pin" => providers.thetvdb.pin = key.value,
            _ => providers.omdb.api_key = key.value,
        }
    }
    if key_failures > 0 && !cli.set {
        pre.push_str(&credentials::sentence(
            &credentials::check(cli)
                .0
                .iter()
                .map(|key| key.label)
                .collect::<Vec<_>>(),
            &credentials::check(cli).1,
        ));
        pre.push('\n');
    }
    let (ib, changed) = providers::normalize_image_base(&cfg.providers.tmdb.image_base);
    if changed && !ib.is_empty() {
        pre += &format!(
            "warning: [providers.tmdb] image_base {:?} -> {ib:?} (sizes come from poster_size etc.; update your config)\n",
            cfg.providers.tmdb.image_base
        );
        cfg.providers.tmdb.image_base = ib;
    }
    let flags = Settings::from(cli);
    let top = flags.clone().over(&cfg.base);
    let found = scan(&cli.paths, &top);
    let dry = Settings::flag(top.dry_run);
    if found.files.is_empty() {
        return Ok(nothing_processed(cli, &pre, &found));
    }
    let mut o = pre
        + &format!(
            "jack{}: {} media file(s) found\n",
            if dry { " dry run" } else { "" },
            found.files.len()
        );
    for n in &found.notes {
        let _ = writeln!(o, "{n}");
    }
    for s in &found.skipped {
        let _ = writeln!(o, "skipped {}: {}", s.path.display(), s.error);
    }
    let mut pr = Printed::default();
    let ex = crate::explain::Templates(&cfg.explain);
    let mut hk = crate::settle::Hooks {
        esc: &crate::escalate::NoSammy,
        ex: &ex,
        open: vec![],
        done: vec![],
        lists: vec![],
    };
    let files = found.files;
    let mut failed = found.skipped.len();
    for p in files {
        let _ = writeln!(o, "{}", p.display());
        let r = process(
            &p,
            &config::resolve(&flags, &cfg.base),
            &cfg,
            http,
            &mut o,
            &mut pr,
            &mut hk,
        );
        if let Err(e) = r {
            failed += 1;
            let _ = writeln!(o, "    error: {e}");
        }
    }
    // Jack's archive: sync what the target (Daniel) doesn't have yet; records stay in jack.db
    let handed = !dry && !Settings::flag(top.print);
    if handed && !hk.done.is_empty() {
        let _ = writeln!(o, "{}", crate::universal::sync_line(&cfg));
    }
    let flagged = crate::review::pass(&cfg.review, &crate::review::NoReview, &hk.done, &mut o);
    hk.open.extend(flagged);
    o += &crate::explain::report(&hk.open, hk.ex);
    // a file Jack could not identify is a failure (exit 1)
    let more = crate::explain::MORE_CONTEXT;
    let mut items = Vec::new();
    for (file, m) in &hk.done {
        let unresolved = m.get("resolution").is_some_and(|r| r == "unresolved");
        if unresolved {
            failed += 1;
        }
        items.push(serde_json::json!({
            "file": file,
            "ok": !unresolved,
            "lifecycle": m.get("lifecycle"),
            "reason": m.get("unresolved_reason"),
            "error": if unresolved { serde_json::Value::String(more.into()) } else { serde_json::Value::Null },
            "metadata": printed_facts(&pr.json, file),
            "candidates": hk.lists.iter().find(|(f, _)| f == file).map(|(_, l)| l.clone()),
        }));
    }
    if cli.windup {
        let ok = failed == 0;
        pr.text = windups::base::flags::result_json(ok, &items) + "\n";
    }
    // where entries stand
    let mut stages = std::collections::BTreeMap::<&str, usize>::new();
    for (_, m) in &hk.done {
        *stages
            .entry(m.get("lifecycle").map_or("unknown", |s| s.as_str()))
            .or_default() += 1;
    }
    if !cli.windup && !stages.is_empty() {
        let l: Vec<String> = stages.iter().map(|(k, v)| format!("{v} {k}")).collect();
        let _ = writeln!(o, "entries: {}; failed: {failed}", l.join(", "));
    }
    if !cli.windup && !pr.json.is_empty() {
        pr.text += &(serde_json::to_string_pretty(&pr.json).map_err(|e| e.to_string())? + "\n");
    }
    if dry && !cli.windup {
        let _ = writeln!(o, "dry run: changed nothing");
    }
    Ok((o, pr.text, failed + key_failures))
}

/// With `-p -j`, the facts printed for `file`; otherwise null.
fn printed_facts(printed: &[serde_json::Value], file: &str) -> serde_json::Value {
    printed
        .iter()
        .find(|p| p["file"].as_str() == Some(file))
        .map_or(serde_json::Value::Null, |p| p["metadata"].clone())
}

/// No media was processed. Human mode says why; windup mode returns a structured failure.
fn nothing_processed(cli: &Cli, pre: &str, found: &Scan) -> (String, String, usize) {
    let mut human = String::new();
    human.push_str(pre);
    human.push_str("jack: nothing processed\n");
    if found.skipped.is_empty() && found.notes.is_empty() {
        human.push_str("no media files were given\n");
    }
    for n in &found.notes {
        human.push_str(n);
        human.push('\n');
    }
    for s in &found.skipped {
        if s.detail.is_empty() {
            let _ = writeln!(human, "skipped {}: {}", s.path.display(), s.error);
        } else {
            let _ = writeln!(
                human,
                "skipped {}: {} ({})",
                s.path.display(),
                s.error,
                s.detail
            );
        }
    }
    if cli.windup {
        let items: Vec<serde_json::Value> = found
            .skipped
            .iter()
            .map(|s| {
                serde_json::json!({
                    "file": s.path.display().to_string(),
                    "ok": false,
                    "error": s.error,
                    "detail": if s.detail.is_empty() { serde_json::Value::Null } else { serde_json::Value::String(s.detail.clone()) },
                })
            })
            .collect();
        let printed = serde_json::json!({
            "v": 1,
            "ok": false,
            "error": "nothing processed",
            "items": items,
        })
        .to_string()
            + "\n";
        (String::new(), printed, 1)
    } else {
        (human, String::new(), 1)
    }
}

#[cfg(test)]
mod tests;
