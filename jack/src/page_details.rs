//! Full details for the candidate entries on the page being shown.
//!
//! Search hits carry only a title, a year and the source's own id. Fetching every hit's
//! details before showing the list was slow, so details (cross-ids, director, description)
//! are fetched only for the entries on the current page, and for a picked entry.
//! Page entries are fetched concurrently on scoped threads.
use crate::config::Config;
use crate::meta::Meta;
use crate::providers::Http;

const FIELDS: [&str; 8] = [
    "imdb_id",
    "tmdb_id",
    "tmdb_series_id",
    "thetvdb_id",
    "thetvdb_series_id",
    "wikidata_id",
    "director",
    "description",
];

fn missing(m: &Meta) -> bool {
    ["director", "description", "imdb_id"]
        .iter()
        .any(|k| m.get(*k).is_none_or(|v| v.is_empty()))
}

/// Fills missing ids, director and description on the found-list rows `members`
/// (search hits only), fetching concurrently. Failures leave the hit as it was.
pub fn enrich_members(
    found: &mut [(String, Meta)],
    members: &[usize],
    cfg: &Config,
    http: &dyn Http,
) {
    let jobs: Vec<(usize, String, Meta)> = members
        .iter()
        .copied()
        .filter(|&i| {
            found
                .get(i)
                .is_some_and(|(src, m)| crate::candidates::is_search(src) && missing(m))
        })
        .map(|i| {
            (
                i,
                crate::pick::base(&found[i].0).to_string(),
                found[i].1.clone(),
            )
        })
        .collect();
    if jobs.is_empty() {
        return;
    }
    let results: Vec<(usize, Option<Meta>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .iter()
            .map(|(i, base, m)| {
                scope.spawn(move || {
                    let d = crate::pick::details(base, m, cfg, http).ok();
                    (*i, d)
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    for (i, d) in results {
        let m = &mut found[i].1;
        let Some(d) = d else { continue };
        for k in FIELDS {
            if m.get(k).is_none_or(|v| v.is_empty())
                && let Some(v) = d.get(k).filter(|v| !v.is_empty())
            {
                m.insert(k.into(), v.clone());
            }
        }
    }
}

/// Members of the entries `rows[from..to]` of the combined list.
pub fn page_members(list: &crate::pick::List, from: usize, to: usize) -> Vec<usize> {
    list.rows
        .iter()
        .skip(from)
        .take(to.saturating_sub(from))
        .flat_map(|r| r.members.iter().copied())
        .collect()
}
