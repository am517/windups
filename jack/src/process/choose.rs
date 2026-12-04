//! Candidate-pick prompt: pages, user picks, and the score anchor.
use super::*;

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
pub(super) fn anchor_for(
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
