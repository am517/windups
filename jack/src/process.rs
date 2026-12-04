//! Handling one media file: read it, look it up, and say what it is.
use crate::config::{Config, Settings};
use crate::meta::Meta;
use crate::providers::{self, Http};
use crate::{online, tools};
use crate::{print::*, scan::*};
use std::fmt::Write as _;
use std::path::Path;
use windups::unresolved::Reason;

pub(crate) fn process(
    path: &Path,
    s: &Settings,
    cfg: &Config,
    http: &dyn Http,
    out: &mut String,
    pr: &mut Printed,
    hk: &mut crate::settle::Hooks,
) -> Result<(), String> {
    use crate::escalate::Step;
    let file = path.to_string_lossy().into_owned();
    let dry = Settings::flag(s.dry_run);
    let print = Settings::flag(s.print);
    // the label first: the file's own metadata, kept as a source of its own
    let own = if cfg.embedded.enabled {
        crate::filemeta::read(path, &cfg.online.ffprobe, &cfg.embedded.tags)
    } else {
        Meta::new()
    };
    if !own.is_empty() {
        let _ = writeln!(
            out,
            "    embedded: {}",
            own.keys().cloned().collect::<Vec<_>>().join(", ")
        );
    }
    // look in jack.db before searching
    let guessed = query(path, s, cfg).ok();
    // a user's id outranks the file's tags: they don't pick the jack.db record either
    let no_tags = Meta::new();
    let ids = crate::reuse::known_ids(
        guessed
            .as_ref()
            .unwrap_or(&crate::providers::Query::default()),
        if s.has_id() { &no_tags } else { &own },
    );
    let dbp = std::path::Path::new(&cfg.archive.database);
    let opened = if cfg.archive.database == ":memory:" || dbp.exists() {
        Some(crate::archive::open(&cfg.archive))
    } else {
        None
    };
    if let Some(Err(e)) = &opened {
        let _ = writeln!(out, "    warning: archive: {e}");
    }
    let plan = match &opened {
        Some(Ok(a)) => crate::reuse::plan(a, path, &ids, &cfg.providers.order, &cfg.completeness)?,
        _ => crate::reuse::Plan::Fresh,
    };
    // a user's id outranks an earlier record that doesn't carry it, or never settled
    let plan = match plan {
        crate::reuse::Plan::Skip { ref handoff, .. }
        | crate::reuse::Plan::Fill { ref handoff, .. }
            if s.has_id() && !crate::reuse::agrees_with_flags(&handoff.entry, s) =>
        {
            let _ = writeln!(
                out,
                "    jack.db has an earlier record that doesn't match the id you gave; looking it up again"
            );
            crate::reuse::Plan::Fresh
        }
        p => p,
    };
    // Tags the filename contradicts are low trust, so an earlier record built from them
    // is not reused: look the file up again from the filename.
    let plan = if !s.has_id() && !own.is_empty() {
        let filename = guessed
            .as_ref()
            .map(|q| q.title.clone())
            .unwrap_or_default();
        let heard = crate::embedded_input::hear(&own);
        if crate::embedded_input::contradicted_by_filename(
            &filename,
            &heard,
            crate::similarity::threshold(cfg.matching.fuzzy_threshold),
        ) {
            crate::reuse::Plan::Fresh
        } else {
            plan
        }
    } else {
        plan
    };
    let note = crate::reuse::report(&plan);
    if !note.is_empty() {
        let _ = writeln!(out, "    {note}");
    }
    // an online video is fetched by its own site id: that id identifies the video
    let mut label = online_label(path, s, cfg);
    if let Some(item) = label.as_mut()
        && item.info.is_empty()
        && tools::installed("exiftool")
    {
        match online::exif::read(path) {
            online::exif::Read::Meta(read) if !read.is_empty() => {
                let _ = writeln!(out, "    exiftool: read metadata from the file");
                item.info.extend(read);
            }
            online::exif::Read::Failed(message) => {
                let _ = writeln!(out, "    warning: {message}");
            }
            online::exif::Read::Missing(message) => {
                let _ = writeln!(out, "    {message}");
            }
            online::exif::Read::Meta(_) => {}
        }
    }
    let label = label;
    let by_site_id = label.is_some();
    let (mut meta, mut found, mut unresolved) = if let crate::reuse::Plan::Skip {
        handoff, ..
    } = &plan
    {
        let u = handoff
            .entry
            .get("resolution")
            .is_some_and(|r| r == "unresolved");
        (handoff.entry.clone(), handoff.candidates.clone(), u)
    } else {
        match label {
            Some(l) => {
                let o = match online::fetch(
                    &l,
                    &show_flags(s),
                    cfg,
                    http,
                    &crate::resolver::Strict {
                        threshold: cfg.matching.fuzzy_threshold,
                    },
                    out,
                ) {
                    Ok(o) => o,
                    Err(e) => {
                        return incomplete(
                            path,
                            Step::Lookup,
                            Reason::SourceError,
                            e,
                            &own,
                            s,
                            cfg,
                            hk,
                            out,
                        );
                    }
                };
                (o.meta, o.found, o.unresolved)
            }
            None => {
                let q = match guessed
                    .as_ref()
                    .cloned()
                    .map(Ok)
                    .unwrap_or_else(|| query(path, s, cfg))
                {
                    Ok(q) => q,
                    Err(e) => {
                        return incomplete(
                            path,
                            Step::Parse,
                            Reason::NeedsLlmWindup,
                            e,
                            &own,
                            s,
                            cfg,
                            hk,
                            out,
                        );
                    }
                };
                let (seed, only): (&[_], Option<&[String]>) = match &plan {
                    crate::reuse::Plan::Fill {
                        handoff, sources, ..
                    } => (handoff.candidates.as_slice(), Some(sources.as_slice())),
                    _ => (&[], None),
                };
                let (m, mut f) = match crate::fetch::fetch_from(&q, cfg, http, out, seed, only) {
                    Ok(x) => x,
                    Err(e) => {
                        let r = if e.starts_with(crate::providers::ID_NOT_FOUND) {
                            Reason::IdNotFound
                        } else if e.contains("no match") || e.starts_with("skipped") {
                            Reason::NoMatch
                        } else {
                            Reason::SourceError
                        };
                        return incomplete(path, Step::Lookup, r, e, &own, s, cfg, hk, out);
                    }
                };
                let mut m = m;
                for (_, candidate) in f.iter_mut() {
                    let title = candidate
                        .get("show")
                        .or(candidate.get("title"))
                        .map_or("", |value| value.as_str());
                    let score = crate::similarity::score(&q.title, title);
                    candidate.insert("match_score".into(), format!("{score:.4}"));
                }
                let decision =
                    crate::decide::decide_by(&q, s, &f, &crate::decide::Rules::from(&cfg.matching));
                let score_text = format!("{:.4}", decision.score());
                m.insert("match_score".into(), score_text.clone());
                let recorded: Meta = [("match_score".into(), score_text.clone())].into();
                crate::escalate::apply(
                    &mut m,
                    Step::Match,
                    "jack",
                    &recorded,
                    &format!("similarity {score_text}"),
                );
                if let crate::decide::Decision::Unresolved { reason, detail, .. } = decision {
                    m.insert("resolution".into(), "unresolved".into());
                    m.insert("unresolved_reason".into(), reason.as_str().into());
                    m.insert("unresolved_detail".into(), detail);
                }
                let u = m.contains_key("resolution");
                (m, f, u)
            }
        }
    };
    // Don't record "needs attention" before a person can pick: a later pick would leave
    // two contradictory notes for the same file.
    let will_ask = unresolved
        && !crate::escalate::sammy_available()
        && !cfg.windup
        && (cfg.picks.is_some() || (cfg.candidates.ask && crate::offer::person_is_here()));
    if unresolved && !will_ask {
        // deterministic rules could not decide: escalate with everything known
        let (r, d) = (
            meta.get("unresolved_reason").cloned().unwrap_or_default(),
            meta.get("unresolved_detail").cloned().unwrap_or_default(),
        );
        let mut all = found.clone();
        if !own.is_empty() {
            all.push(("embedded".into(), own.clone()));
        }
        if hk.settle(Step::Match, &file, &r, &d, &mut meta, &all, false, out) {
            for k in ["resolution", "unresolved_reason", "unresolved_detail"] {
                meta.remove(k);
            }
            unresolved = false;
        }
    }
    let mut pick_prompt_shown = false;
    if unresolved && !crate::escalate::sammy_available() && !cfg.windup {
        let mut stdin = || {
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
            line
        };
        let prompt: Option<&mut dyn FnMut() -> String> =
            if cfg.picks.is_none() && cfg.candidates.ask && crate::offer::person_is_here() {
                Some(&mut stdin)
            } else {
                None
            };
        let picked = pick(
            cfg,
            &mut meta,
            &mut found,
            PickAsk {
                path,
                query: guessed.as_ref(),
                disagree: true,
                prompt,
            },
            http,
            out,
        );
        pick_prompt_shown = picked.prompted;
        unresolved = !picked.settled;
        if picked.settled {
            // The earlier "sources disagree" note is stale once the user picked.
            hk.open.retain(|i| i.file != file);
            for k in ["resolution", "unresolved_reason", "unresolved_detail"] {
                meta.remove(k);
            }
        } else if will_ask {
            let (r, d) = (
                meta.get("unresolved_reason").cloned().unwrap_or_default(),
                meta.get("unresolved_detail").cloned().unwrap_or_default(),
            );
            hk.settle(Step::Match, &file, &r, &d, &mut meta, &found, false, out);
        }
    }
    // the user's id outranks the file's tags: tags that disagree with it look wrong
    let user_anchor = s.has_id();
    if user_anchor && !own.is_empty() {
        let bad = crate::facts::suspect(&own, &found);
        if !bad.is_empty() {
            let _ = writeln!(
                out,
                "    file tags look wrong: {}; not used and not counted as a source",
                bad.join(", ")
            );
            meta.insert("suspect_file_tags".into(), bad.join("; "));
        }
    }
    // only an id is proof; the user's --name/--year or channel mapping settles names, not identity
    let id_flag = [
        &s.imdb,
        &s.tmdb,
        &s.thetvdb,
        &s.wikidata,
        &s.wikipedia,
        &s.youtube,
        &s.x,
    ]
    .iter()
    .any(|v| v.as_ref().is_some_and(|v| !v.is_empty()))
        || guessed.as_ref().is_some_and(|q| {
            [&q.imdb, &q.tmdb, &q.thetvdb, &q.wikidata, &q.wikipedia]
                .iter()
                .any(|v| v.as_ref().is_some_and(|v| !v.is_empty()))
        });
    let user_named = s.name.is_some() && s.year.is_some();
    let ev = crate::facts::evidence(&meta, &own, id_flag || by_site_id, user_named);
    let user_picked = meta.get("user_pick").is_some_and(|v| v == "true");
    let filename_title = guessed.as_ref().map(|q| q.title.as_str()).unwrap_or("");
    let embedded_low_trust = !own.is_empty()
        && crate::embedded_input::contradicted_by_filename(
            filename_title,
            &crate::embedded_input::hear(&own),
            crate::similarity::threshold(cfg.matching.fuzzy_threshold),
        );
    if !own.is_empty() {
        if !unresolved && !user_anchor && !user_picked && !embedded_low_trust {
            // the file's facts stand unless independent evidence confirms the source means the same thing
            if let Some(e) = ev {
                meta.insert("evidence".into(), e.into());
            }
            let kept = crate::facts::apply(&mut meta, &own, ev);
            for (f, o, v) in &kept {
                let _ = writeln!(
                    out,
                    "    conflict: {f}: file says \"{o}\", source says \"{v}\"; keeping the file's value; recorded"
                );
            }
            if !kept.is_empty() {
                // tagged with the file's values; still open for research unless escalation decides
                let d: Vec<String> = kept
                    .iter()
                    .map(|(f, o, v)| format!("{f}: file \"{o}\" vs source \"{v}\""))
                    .collect();
                let exact = kept
                    .iter()
                    .all(|(f, _, _)| crate::facts::EXACT.contains(&f.as_str()));
                let (step, reason) = if exact {
                    (Step::Conflict, Reason::NeedsLlmWindup)
                } else {
                    (Step::Refine, Reason::NeedsFlags)
                };
                let mut all = found.clone();
                all.push(("embedded".into(), own.clone()));
                if !hk.settle(
                    step,
                    &file,
                    reason.as_str(),
                    &d.join("; "),
                    &mut meta,
                    &all,
                    true,
                    out,
                ) {
                    meta.insert("research_reason".into(), reason.as_str().into());
                    meta.insert("research_detail".into(), d.join("; "));
                }
            }
        }
        if embedded_low_trust {
            let _ = writeln!(
                out,
                "    file tags look wrong: the filename contradicts them; not used and not counted as a source"
            );
            meta.insert(
                "suspect_file_tags".into(),
                "filename contradicts embedded tags".into(),
            );
        } else {
            found.push(("embedded".into(), own));
        }
    }
    // the user's own word is used, but recorded as theirs (Sammy can review it later)
    if matches!(ev, Some("user") | Some("channel")) && !unresolved {
        let asserted: Meta = ["show", "title", "year"]
            .iter()
            .filter_map(|k| meta.get(*k).map(|v| (k.to_string(), v.clone())))
            .collect();
        let how = if ev == Some("user") {
            "--name/--year"
        } else {
            "channel mapping"
        };
        crate::escalate::apply(&mut meta, Step::Match, "user_asserted", &asserted, how);
    }
    let missing = crate::completeness::missing(&meta, &cfg.completeness);
    if !missing.is_empty() && !unresolved {
        meta.insert("missing_fields".into(), missing.join(","));
    }
    let stage = crate::stage::of(
        unresolved,
        crate::facts::verified(ev),
        meta.contains_key("research_reason") || !missing.is_empty(),
    );
    if stage == "incomplete" && !missing.is_empty() {
        let _ = writeln!(out, "    incomplete: missing {}", missing.join(", "));
    }
    meta.insert("lifecycle".into(), stage.into());
    if let Some(i) = s.imdb.as_deref().and_then(providers::imdb_id) {
        meta.entry("imdb_id".into()).or_insert(i);
    }
    let _ = writeln!(out, "    ids: {}", found_ids(&meta, s));
    // Asking stays the default, even when Jack is more confident. A person at a terminal
    // is offered the combined list before the result is stored. Enter keeps Jack's choice.
    // Sampy's judgment is a later hook and is not built here.
    let already_picked = meta.get("user_pick").is_some_and(|v| v == "true");
    if !unresolved
        && !already_picked
        && !id_flag
        && !cfg.windup
        && cfg.picks.is_none()
        && cfg.candidates.ask
        && crate::offer::person_is_here()
    {
        let mut stdin = || {
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
            line
        };
        pick_prompt_shown |= pick(
            cfg,
            &mut meta,
            &mut found,
            PickAsk {
                path,
                query: guessed.as_ref(),
                disagree: false,
                prompt: Some(&mut stdin),
            },
            http,
            out,
        )
        .prompted;
    }
    if !dry && !print {
        match crate::handoff::hand_over(path, &meta, &found, &cfg.archive) {
            Ok(w) => {
                let _ = writeln!(out, "    {w}");
            }
            Err(e) => {
                let _ = writeln!(out, "    warning: store: {e}");
            }
        }
    }
    hk.done.push((file.clone(), meta.clone()));
    let title = meta
        .get("show")
        .or(meta.get("title"))
        .map_or("", |t| t.as_str());
    let list_anchor = anchor_for(
        title,
        path,
        guessed.as_ref(),
        &found,
        cfg.candidates.year_vote_min,
    );
    hk.lists.push((
        file.clone(),
        crate::pick::list_scored(
            &list_anchor,
            &found,
            &cfg.candidates.unpickable,
            &cfg.candidates.score,
        )
        .json(&found),
    ));
    if unresolved {
        if crate::escalate::sammy_available() {
            // Sammy rows of the can't-decide table. The live client is a later card.
            let _ = writeln!(
                out,
                "    sammy: I would talk this through, but Sammy is not connected yet"
            );
        }
        let _ = writeln!(
            out,
            "    unresolved: {}",
            meta.get("unresolved_detail")
                .map_or("I couldn't decide", |d| d.as_str())
        );
        if print {
            print_meta(path, s, cfg, &meta, pr);
        }
        return Ok(());
    }
    let year_notes = crate::conflicts::apply_earliest_year(&mut meta, &found);
    let title = meta
        .get("show")
        .or(meta.get("title"))
        .map_or("?", |value| value.as_str());
    let year = meta.get("year").map_or("?", |value| value.as_str());
    let score = meta.get("match_score").map_or("?", |value| value.as_str());
    let _ = writeln!(out, "    identified: {title} ({year}), score {score}");
    for n in &year_notes {
        let _ = writeln!(out, "    {n}");
    }
    for line in crate::conflicts::format(&crate::conflicts::find(&meta, &found)) {
        let _ = writeln!(out, "    {line}");
    }
    // A pick prompt already showed the list: confirm the chosen entry, do not ask again.
    // The view-only review is only offered when no pick prompt was shown.
    let mut list = crate::pick::list_scored(
        &anchor_for(
            title,
            path,
            guessed.as_ref(),
            &found,
            cfg.candidates.year_vote_min,
        ),
        &found,
        &cfg.candidates.unpickable,
        &cfg.candidates.score,
    );
    let picked = found
        .iter()
        .any(|(_, m)| m.get("user_pick").is_some_and(|v| v == "true"))
        || meta.get("user_pick").is_some_and(|v| v == "true");
    if picked {
        list = list.only_picked(&found);
    }
    let label = if picked {
        "Your pick; showing for review."
    } else {
        "Sources agree; showing for review."
    };
    let mut stdin = || {
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        line
    };
    let review = if !cfg.windup && cfg.candidates.ask && crate::offer::person_is_here() {
        Some(&mut stdin as &mut dyn FnMut() -> String)
    } else {
        None
    };
    crate::offer::review_or_confirm(
        pick_prompt_shown,
        title,
        year,
        &list.marked(&found, &meta),
        review,
        label,
        out,
    );
    if print {
        print_meta(path, s, cfg, &meta, pr);
    }
    Ok(())
}

/// Ids in the metadata (else the requested ones).
pub(crate) fn found_ids(m: &Meta, s: &Settings) -> String {
    let v: Vec<String> = [
        "imdb_id",
        "tmdb_id",
        "tmdb_episode_id",
        "thetvdb_id",
        "thetvdb_episode_id",
        "wikidata_id",
    ]
    .iter()
    .filter_map(|k| {
        m.get(*k)
            .map(|v| format!("{}={v}", k.trim_end_matches("_id")))
    })
    .collect();
    if v.is_empty() { ids(s) } else { v.join(" ") }
}

pub(crate) fn ids(s: &Settings) -> String {
    let v: Vec<String> = [
        ("imdb", &s.imdb),
        ("tmdb", &s.tmdb),
        ("thetvdb", &s.thetvdb),
        ("youtube", &s.youtube),
        ("wikidata", &s.wikidata),
        ("wikipedia", &s.wikipedia),
        ("x", &s.x),
        ("name", &s.name),
        ("year", &s.year),
    ]
    .iter()
    .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k}={v}")))
    .collect();
    if v.is_empty() {
        "-".into()
    } else {
        v.join(" ")
    }
}

/// Online label: flags first, then what the file itself says.
fn online_label(path: &Path, s: &Settings, cfg: &Config) -> Option<online::Label> {
    online::from_flags(s.youtube.as_deref(), s.x.as_deref()).or_else(|| {
        cfg.online
            .enabled
            .then(|| online::detect(path, &cfg.online))
            .flatten()
    })
}

/// Show ids given as flags alongside an online video.
fn show_flags(s: &Settings) -> Meta {
    let mut m = Meta::new();
    for (k, v) in [
        ("tmdb_series_id", &s.tmdb),
        ("thetvdb_series_id", &s.thetvdb),
        ("imdb_id", &s.imdb),
    ] {
        if let Some(v) = v.as_ref().filter(|v| !v.is_empty()) {
            m.insert(k.into(), v.trim_start_matches("/tv/").into());
        }
    }
    m
}

/// Nothing usable came back, or the file could not be read: still kept (marked incomplete),
/// escalated, explained. Never silently dropped. Returns the original error.
#[allow(clippy::too_many_arguments)]
fn incomplete(
    path: &Path,
    step: crate::escalate::Step,
    reason: Reason,
    e: String,
    own: &Meta,
    s: &Settings,
    cfg: &Config,
    hk: &mut crate::settle::Hooks,
    out: &mut String,
) -> Result<(), String> {
    let mut m = Meta::new();
    m.insert("kind".into(), "unknown".into());
    let stem = path
        .file_stem()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_default();
    m.insert("title".into(), own.get("title").cloned().unwrap_or(stem));
    m.insert("resolution".into(), "unresolved".into());
    m.insert("unresolved_reason".into(), reason.as_str().into());
    m.insert("unresolved_detail".into(), e.clone());
    let found: Vec<(String, Meta)> = if own.is_empty() {
        vec![]
    } else {
        vec![("embedded".into(), own.clone())]
    };
    // a decision here only adds facts; the entry stays incomplete until a later run confirms it
    hk.settle(
        step,
        &path.to_string_lossy(),
        reason.as_str(),
        &e,
        &mut m,
        &found,
        false,
        out,
    );
    m.insert("completeness".into(), "incomplete".into());
    // file purgatory: only the file's own values, kept under a stable id until identified or merged
    m.insert("lifecycle".into(), crate::stage::UNDETERMINED.into());
    if !Settings::flag(s.dry_run) {
        match crate::handoff::hand_over(path, &m, &found, &cfg.archive) {
            Ok(w) => {
                let _ = writeln!(out, "    kept as incomplete: {w}");
            }
            Err(x) => {
                let _ = writeln!(out, "    warning: store: {x}");
            }
        }
    }
    hk.done.push((path.to_string_lossy().into_owned(), m));
    Ok(())
}

/// Result of a candidate pick: whether it settled the match, and whether a person was prompted.
pub(crate) struct PickResult {
    pub settled: bool,
    pub prompted: bool,
}

/// Inputs for a pick prompt other than the record being decided.
pub(crate) struct PickAsk<'a> {
    pub path: &'a Path,
    pub query: Option<&'a providers::Query>,
    pub disagree: bool,
    pub prompt: Option<&'a mut dyn FnMut() -> String>,
}

/// Can't decide, no Sammy: show the combined candidate list in pages and take the user's picks
/// (typed on a terminal via `prompt`, or `--pick`). "more" shows the next page. Details are
/// fetched for the page on screen, and again for a picked entry, before consensus.
pub(crate) fn pick(
    cfg: &Config,
    meta: &mut Meta,
    found: &mut Vec<(String, Meta)>,
    ask: PickAsk<'_>,
    http: &dyn Http,
    out: &mut String,
) -> PickResult {
    let PickAsk {
        path,
        query: q,
        disagree,
        prompt,
    } = ask;
    let prompted = prompt.is_some();
    // Score against the filename/query, not embedded tags the filename contradicts.
    let title = q
        .map(|q| q.title.clone())
        .filter(|t| !t.is_empty())
        .or_else(|| meta.get("show").or(meta.get("title")).cloned())
        .unwrap_or_default();
    let anchor = anchor_for(&title, path, q, found, cfg.candidates.year_vote_min);
    let mut list = crate::pick::list_scored(
        &anchor,
        found,
        &cfg.candidates.unpickable,
        &cfg.candidates.score,
    );
    let page_size = cfg.candidates.page_size.max(1);
    let typed = match (&cfg.picks, prompt) {
        (Some(p), _) => {
            let members = crate::page_details::page_members(&list, 0, page_size);
            crate::page_details::enrich_members(found, &members, cfg, http);
            list = crate::pick::list_scored(
                &anchor,
                found,
                &cfg.candidates.unpickable,
                &cfg.candidates.score,
            );
            for line in list.page_lines(found, None, 0, page_size, true) {
                let _ = writeln!(out, "    {line}");
            }
            Some(p.clone())
        }
        (None, Some(read)) => {
            let mut from = 0usize;
            loop {
                let to = (from + page_size).min(list.rows.len());
                let members = crate::page_details::page_members(&list, from, to);
                crate::page_details::enrich_members(found, &members, cfg, http);
                // Details can add cross-ids, so entries may merge: rebuild and keep the page start.
                list = crate::pick::list_scored(
                    &anchor,
                    found,
                    &cfg.candidates.unpickable,
                    &cfg.candidates.score,
                );
                let to = (from + page_size).min(list.rows.len());
                let remaining = list.rows.len().saturating_sub(to);
                let next = (remaining > 0).then(|| page_size.min(remaining));
                let standing = standing(&list, found, &anchor, disagree);
                let prompt = crate::offer::prompt_text(&standing, next);
                let lines = list.page_lines(found, None, from, to, from == 0);
                let default_pick = match standing {
                    crate::offer::Standing::Best { n, .. } => Some(n),
                    _ => None,
                };
                let t = crate::offer::choose_page(&lines, &prompt, read, out, default_pick);
                if t.trim().eq_ignore_ascii_case("more") {
                    if remaining > 0 {
                        from = to;
                    } else {
                        eprintln!("No more candidates.");
                    }
                    continue;
                }
                if t.trim().is_empty()
                    && let crate::offer::Standing::Best { n, .. } = standing
                {
                    break Some(n.to_string());
                }
                break Some(t);
            }
        }
        (None, None) => {
            // not on a terminal: show the first page so `--pick` can name the numbers
            let members = crate::page_details::page_members(&list, 0, page_size);
            crate::page_details::enrich_members(found, &members, cfg, http);
            list = crate::pick::list_scored(
                &anchor,
                found,
                &cfg.candidates.unpickable,
                &cfg.candidates.score,
            );
            if !list.is_empty() {
                let _ = writeln!(
                    out,
                    "    candidates (pick with --pick \"N ...\", merged-entry numbers, spaces, commas, or both):"
                );
                for line in list.page_lines(found, None, 0, page_size, true) {
                    let _ = writeln!(out, "    {line}");
                }
            }
            None
        }
    };
    let Some(typed) = typed else {
        return PickResult {
            settled: false,
            prompted,
        };
    };
    let picks = match list.parse(&typed) {
        Ok(p) if p.is_empty() => {
            return PickResult {
                settled: false,
                prompted,
            };
        }
        Ok(p) => p,
        Err(e) => {
            let _ = writeln!(out, "    pick: {e}");
            return PickResult {
                settled: false,
                prompted,
            };
        }
    };
    // a pick from a search list carries only a name, a year and an id: fetch its full details
    let mut rows: Vec<(String, Meta)> = vec![];
    let mut fetched = false;
    for &i in &picks {
        let (src, m) = &found[i];
        let base = crate::pick::base(src).to_string();
        if !crate::candidates::is_search(src) {
            rows.push((base, m.clone()));
            continue;
        }
        match crate::pick::details(&base, m, cfg, http) {
            Ok(d) => {
                fetched = true;
                rows.push((base, d));
            }
            Err(e) => {
                let _ = writeln!(
                    out,
                    "    pick: couldn't fetch the details of the {base} pick: {e}; nothing accepted"
                );
                meta.insert(
                    "unresolved_reason".into(),
                    Reason::PickFetchFailed.as_str().into(),
                );
                meta.insert("unresolved_detail".into(), format!("{base}: {e}"));
                return PickResult {
                    settled: false,
                    prompted,
                };
            }
        }
    }
    match crate::decide::picked(&rows, &crate::decide::Rules::from(&cfg.matching)) {
        crate::decide::Decision::Sure { .. } => {
            let mut m = crate::sorter::merge(&rows, &cfg.merge);
            // A user pick confirms the candidate: score 1.00, marked as the user's pick.
            m.insert("match_score".into(), "1.0000".into());
            m.insert("user_pick".into(), "true".into());
            m.insert("evidence".into(), "user".into());
            let mut names: Vec<&str> = Vec::new();
            for (s, _) in &rows {
                if !names.contains(&s.as_str()) {
                    names.push(s.as_str());
                }
            }
            let asserted: Meta = ["show", "title", "year"]
                .iter()
                .filter_map(|k| m.get(*k).map(|v| (k.to_string(), v.clone())))
                .collect();
            crate::escalate::apply(
                &mut m,
                crate::escalate::Step::Match,
                "user_picked",
                &asserted,
                &names.join(", "),
            );
            let _ = writeln!(
                out,
                "    picked: {} ({}confirmed by your pick)",
                names.join(", "),
                if fetched {
                    "full details fetched; "
                } else {
                    ""
                }
            );
            // the fetched details join the record's sources
            for &i in &picks {
                found[i].1.insert("match_score".into(), "1.0000".into());
                found[i].1.insert("user_pick".into(), "true".into());
            }
            for (s, d) in &rows {
                let mut d = d.clone();
                d.insert("match_score".into(), "1.0000".into());
                d.insert("user_pick".into(), "true".into());
                if !found.iter().any(|(fs, fm)| fs == s && fm == &d) {
                    found.push((s.clone(), d));
                }
            }
            *meta = m;
            PickResult {
                settled: true,
                prompted,
            }
        }
        crate::decide::Decision::Unresolved { reason, detail, .. } => {
            let _ = writeln!(out, "    pick: {detail}");
            meta.insert("unresolved_reason".into(), reason.as_str().into());
            meta.insert("unresolved_detail".into(), detail);
            PickResult {
                settled: false,
                prompted,
            }
        }
    }
}

/// Score anchor for this file: filename or folder year, else the year most sources give for the title.
fn anchor_for(
    title: &str,
    path: &Path,
    q: Option<&providers::Query>,
    found: &[(String, Meta)],
    year_vote_min: f64,
) -> crate::score::Anchor {
    let q_year = q.and_then(|q| q.year.as_deref());
    let year = crate::score::file_year(path, q_year)
        .or_else(|| crate::score::consensus_year(title, found, year_vote_min));
    let kind = q.and_then(|q| {
        if q.kind.as_deref() == Some("tv") || (q.kind.is_none() && q.is_tv()) {
            Some("tv".into())
        } else if q.kind.as_deref() == Some("movie") {
            Some("movie".into())
        } else {
            None
        }
    });
    crate::score::Anchor {
        title: title.to_string(),
        year,
        kind,
    }
}

/// True when the entry's title matches the filename, and its year matches if the file has one.
/// Used so Enter never keeps a match that goes against the filename.
fn matches_filename(
    found: &[(String, Meta)],
    members: &[usize],
    anchor: &crate::score::Anchor,
) -> bool {
    let ms: Vec<&Meta> = members
        .iter()
        .filter_map(|&i| found.get(i).map(|(_, m)| m))
        .collect();
    let title_ok = ms.iter().any(|m| {
        let t = m
            .get("show")
            .or(m.get("title"))
            .map(String::as_str)
            .unwrap_or("");
        crate::similarity::score(&anchor.title, t) >= 0.90
    });
    if !title_ok {
        return false;
    }
    match &anchor.year {
        Some(y) => ms.iter().any(|m| m.get("year").is_some_and(|ey| ey == y)),
        None => true,
    }
}

/// How to word the pick prompt. "Sources disagree" only when there is a real conflict.
/// "Best match" only when one merged multi-source entry clearly leads and matches the filename.
fn standing(
    list: &crate::pick::List,
    found: &[(String, Meta)],
    anchor: &crate::score::Anchor,
    disagree: bool,
) -> crate::offer::Standing {
    let Some(best) = list.rows.first() else {
        return crate::offer::Standing::Open;
    };
    let sources = crate::score::source_count(found, &best.members);
    let unique = list
        .rows
        .get(1)
        .is_none_or(|second| best.score > second.score);
    let filename_ok = matches_filename(found, &best.members, anchor);
    if unique && sources >= 2 && filename_ok {
        return crate::offer::Standing::Best { n: best.n, sources };
    }
    let close = list.rows.get(1).is_some_and(|second| {
        second.score + 0.05 >= best.score || crate::score::source_count(found, &second.members) >= 2
    });
    if disagree || close {
        crate::offer::Standing::Disagree
    } else {
        crate::offer::Standing::Open
    }
}
