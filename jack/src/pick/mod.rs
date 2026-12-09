//! Candidate picks. One combined list: candidates that share ids are merged in rounds
//! (IMDb first, then other ids, until a fixed point) and never merged when ids contradict.
//! Jack scores the merged entries against the filename and sorts best first. The user picks
//! merged-entry numbers. Asking stays the default; Sampy's judgment is a later hook, not built.
use crate::id_merge::{FAMILIES, family_values, merge_rounds};
use crate::meta::Meta;
use serde::Deserialize;

#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct CandidatesCfg {
    /// Ask on a terminal (never in a pipe or for another windup).
    pub ask: bool,
    /// Hits kept from each source's search list. 0 (default) means the whole page.
    /// `--limit N` caps one run.
    pub per_source: usize,
    /// How many more per source each "more" at the prompt asks for.
    pub more: usize,
    /// Sources left out of the list. Empty by default: every source that returned a hit is shown.
    pub unpickable: Vec<String>,
    /// Say "more confident" when exactly one merged entry scores above this. Still asks.
    pub confident_above: f64,
    /// Entries shown per page of the combined list. "more" at the prompt shows the next page.
    pub page_size: usize,
    /// Weights of the candidate score.
    pub score: crate::score::ScoreWeights,
    /// Title similarity a source row needs before its year votes in the consensus year.
    pub year_vote_min: f64,
}

impl Default for CandidatesCfg {
    fn default() -> Self {
        CandidatesCfg {
            ask: true,
            // 0: no cap. One full page from each source.
            per_source: 0,
            more: 5,
            unpickable: vec![],
            year_vote_min: 0.90,
            confident_above: 0.90,
            page_size: 10,
            score: crate::score::ScoreWeights::default(),
        }
    }
}

/// "tmdb:search" and "tmdb" are one source.
pub fn base(source: &str) -> &str {
    source.split(':').next().unwrap_or(source)
}

/// One merged entry in the combined list.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub n: usize,
    /// Indexes into the found list that were merged into this entry.
    pub members: Vec<usize>,
    /// `Name (years) - score X.XX`, without the entry number.
    pub text: String,
    pub score: f64,
    pub ids: Option<String>,
    pub director: Option<String>,
    pub description: Option<String>,
    /// Later years when ids agree and the earliest year is shown in the headline.
    pub year_notes: Vec<String>,
}

/// One combined list of merged entries, best score first, and sources that found nothing usable.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct List {
    pub rows: Vec<Row>,
    pub not_found: Vec<String>,
}

fn ids_line(ms: &[&Meta]) -> Option<String> {
    let parts = [
        ("imdb", &["imdb_id"][..]),
        ("tmdb", &["tmdb_id", "tmdb_series_id"][..]),
        ("thetvdb", &["thetvdb_id", "thetvdb_series_id"][..]),
        ("wikidata", &["wikidata_id"][..]),
    ];
    let mut out = Vec::new();
    for (name, keys) in parts {
        let mut vals = Vec::new();
        for m in ms {
            for v in family_values(m, keys) {
                if !vals.contains(&v) {
                    vals.push(v);
                }
            }
        }
        if !vals.is_empty() {
            out.push(format!("{name} {}", vals.join("/")));
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out.join(", "))
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn title(m: &Meta) -> Option<&str> {
    m.get("show")
        .or(m.get("title"))
        .map(|t| t.as_str())
        .filter(|t| !t.is_empty())
}

fn year(m: &Meta) -> Option<&str> {
    m.get("year")
        .map(|y| y.as_str())
        .filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()))
}

fn first_field(ms: &[&Meta], key: &str) -> Option<String> {
    ms.iter()
        .find_map(|m| m.get(key).filter(|s| !s.is_empty()).map(|s| one_line(s)))
}

/// No title and no id: nothing to show or count.
pub fn is_empty_row(m: &Meta) -> bool {
    title(m).is_none()
        && FAMILIES
            .iter()
            .all(|(_, keys)| family_values(m, keys).is_empty())
}

#[cfg(test)]
pub fn list(query_title: &str, found: &[(String, Meta)]) -> List {
    list_without(query_title, found, &CandidatesCfg::default().unpickable)
}

/// Combined list. `skip` sources are left out (quietly). Embedded tags are never a candidate.
#[cfg(test)]
pub fn list_without(query_title: &str, found: &[(String, Meta)], skip: &[String]) -> List {
    let anchor = crate::score::Anchor {
        title: query_title.to_string(),
        year: crate::score::consensus_year(
            query_title,
            found,
            CandidatesCfg::default().year_vote_min,
        ),
        kind: None,
    };
    list_scored(&anchor, found, skip, &crate::score::ScoreWeights::default())
}

/// Combined list scored against `anchor` (title, year, media type) with the configured weights.
pub fn list_scored(
    anchor: &crate::score::Anchor,
    found: &[(String, Meta)],
    skip: &[String],
    weights: &crate::score::ScoreWeights,
) -> List {
    let query_title = anchor.title.as_str();
    let mut l = List::default();
    let mut items: Vec<(usize, &Meta)> = Vec::new();
    for (index, (source, m)) in found.iter().enumerate() {
        if source == "embedded" || skip.iter().any(|s| s == base(source)) {
            continue;
        }
        let src = base(source).to_string();
        if is_empty_row(m) {
            if !l.not_found.contains(&src) {
                l.not_found.push(src);
            }
            continue;
        }
        l.not_found.retain(|s| *s != src);
        items.push((index, m));
    }
    let clusters = merge_rounds(&items);
    let mut rows = Vec::new();
    for members in clusters {
        let ms: Vec<&Meta> = members.iter().map(|&i| &found[i].1).collect();
        // Display the member title closest to the filename/query. The filename is the anchor:
        // embedded metadata is corrupted before filenames are.
        let mut best: Option<(&str, f64)> = None;
        for m in &ms {
            if let Some(t) = title(m) {
                let sc = crate::similarity::score(query_title, t);
                if best.is_none_or(|(_, b)| sc > b) {
                    best = Some((t, sc));
                }
            }
        }
        let (name, title_sim) = match best {
            Some((t, sc)) => (t.to_string(), sc),
            None => ("no title or year".into(), 0.0),
        };
        let mut years: Vec<String> = ms
            .iter()
            .filter_map(|m| year(m).map(|y| y.to_string()))
            .collect();
        years.sort();
        years.dedup();
        let years_text = if years.is_empty() {
            if best.is_some() {
                "year unknown".into()
            } else {
                String::new()
            }
        } else {
            // Earliest year in the headline; later years are notes.
            years[0].clone()
        };
        let score = crate::score::score(anchor, title_sim, found, &members, weights);
        let headline = if best.is_none() {
            "no title or year".into()
        } else if years_text.is_empty() {
            format!("{name} - score {score:.2}")
        } else {
            format!("{name} ({years_text}) - score {score:.2}")
        };
        let year_notes = if years.len() > 1 {
            vec![format!(
                "also dated {}; earliest year kept",
                years[1..].join(", ")
            )]
        } else {
            vec![]
        };
        rows.push(Row {
            n: 0,
            members,
            text: headline,
            score,
            ids: ids_line(&ms),
            director: first_field(&ms, "director"),
            description: first_field(&ms, "description"),
            year_notes,
        });
    }
    rows.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for (i, r) in rows.iter_mut().enumerate() {
        r.n = i + 1;
    }
    l.rows = rows;
    l
}

/// The full record of a picked search hit, fetched from its own source by the hit's id.
/// An error when the source has no id lookup, the hit has no id, or the fetch fails.
pub fn details(
    source: &str,
    hit: &Meta,
    cfg: &crate::config::Config,
    http: &dyn crate::providers::Http,
) -> Result<Meta, String> {
    let tv = hit.get("kind").is_some_and(|k| k != "movie");
    let mut q = crate::providers::Query {
        title: title(hit).unwrap_or("").to_string(),
        year: hit.get("year").cloned(),
        kind: Some(if tv { "tv" } else { "movie" }.into()),
        ..Default::default()
    };
    let id = match source {
        "tmdb" => {
            q.tmdb = hit.get("tmdb_series_id").or(hit.get("tmdb_id")).cloned();
            q.tmdb.clone()
        }
        "thetvdb" => {
            q.thetvdb = hit.get("thetvdb_id").cloned();
            q.thetvdb.clone()
        }
        "omdb" => {
            q.imdb = hit.get("imdb_id").cloned();
            q.imdb.clone()
        }
        "wikidata" => {
            q.wikidata = hit.get("wikidata_id").cloned();
            if q.wikidata.is_none() {
                q.imdb = hit.get("imdb_id").cloned();
            }
            q.wikidata.clone().or_else(|| q.imdb.clone())
        }
        "tvmaze" => {
            q.tvmaze = hit.get("tvmaze_id").cloned();
            q.tvmaze.clone()
        }
        "itunes" => {
            q.itunes = hit.get("itunes_id").cloned();
            q.itunes.clone()
        }
        _ => return Err(format!("{source} has no lookup by id in Jack yet")),
    };
    if id.is_none_or(|i| i.is_empty()) {
        return Err("the hit has no id to look up".into());
    }
    let only = [source.to_string()];
    let (_, f) = crate::fetch::fetch_from(&q, cfg, http, &mut String::new(), &[], Some(&only))?;
    f.into_iter()
        .find(|(s, _)| s == source)
        .map(|(_, m)| m)
        .ok_or(format!("{source} returned no details"))
}

fn shares_id(a: &Meta, b: &Meta) -> bool {
    FAMILIES.iter().any(|(_, keys)| {
        let (x, y) = (family_values(a, keys), family_values(b, keys));
        x.iter().any(|v| y.contains(v))
    })
}

impl List {
    /// The list for `-j`: one combined list of merged entries.
    pub fn json(&self, found: &[(String, Meta)]) -> serde_json::Value {
        let entries: Vec<serde_json::Value> = self
            .rows
            .iter()
            .map(|r| {
                let sources: Vec<&str> = r
                    .members
                    .iter()
                    .filter_map(|&i| found.get(i).map(|(s, _)| base(s)))
                    .collect();
                serde_json::json!({
                    "n": r.n,
                    "text": r.text,
                    "score": (r.score * 100.0).round() / 100.0,
                    "ids": r.ids,
                    "director": r.director,
                    "description": r.description,
                    "sources": sources,
                    "year_notes": r.year_notes,
                })
            })
            .collect();
        serde_json::json!({ "entries": entries, "not_found": self.not_found })
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    /// Entries that are the chosen work, marked `*`.
    pub fn marked(&self, found: &[(String, Meta)], chosen: &Meta) -> Vec<String> {
        self.lines_for(found, Some(chosen))
    }
    /// After a user pick: only the picked entry.
    pub fn only_picked(&self, found: &[(String, Meta)]) -> List {
        let rows = self
            .rows
            .iter()
            .filter(|r| {
                r.members.iter().any(|&i| {
                    found
                        .get(i)
                        .is_some_and(|(_, m)| m.get("user_pick").is_some_and(|v| v == "true"))
                })
            })
            .cloned()
            .collect();
        List {
            rows,
            not_found: vec![],
        }
    }

    #[cfg(test)]
    pub fn lines(&self) -> Vec<String> {
        self.lines_for(&[], None)
    }

    /// One combined list, a blank line between entries. Choices are numbered;
    /// detail lines are not:
    /// ```text
    /// 1. Name (years) - score
    ///    ids: imdb ..., tmdb ..., thetvdb ..., wikidata ...
    ///    director: ...
    ///    description: ...
    ///    note: ... (only if any)
    /// ```
    pub fn lines_for(&self, found: &[(String, Meta)], chosen: Option<&Meta>) -> Vec<String> {
        self.page_lines(found, chosen, 0, self.rows.len(), true)
    }

    /// Lines for entries `from..to` (a page). `footer`: add the "no data" line.
    pub fn page_lines(
        &self,
        found: &[(String, Meta)],
        chosen: Option<&Meta>,
        from: usize,
        to: usize,
        footer: bool,
    ) -> Vec<String> {
        let mut v = vec![];
        for (i, r) in self
            .rows
            .iter()
            .enumerate()
            .skip(from)
            .take(to.saturating_sub(from))
        {
            if i > from {
                v.push(String::new());
            }
            let user_pick = r.members.iter().any(|&i| {
                found
                    .get(i)
                    .is_some_and(|(_, m)| m.get("user_pick").is_some_and(|v| v == "true"))
            });
            let star = chosen.is_some_and(|c| {
                r.members
                    .iter()
                    .any(|&i| found.get(i).is_some_and(|(_, m)| shares_id(m, c)))
            });
            let mark = if user_pick {
                " * user pick"
            } else if star {
                " *"
            } else {
                ""
            };
            v.push(format!("{n}. {text}{mark}", n = r.n, text = r.text));
            v.push(format!("   ids: {}", r.ids.as_deref().unwrap_or("unknown")));
            v.push(format!(
                "   director: {}",
                r.director.as_deref().unwrap_or("unknown")
            ));
            v.push(format!(
                "   description: {}",
                r.description.as_deref().unwrap_or("unknown")
            ));
            for note in &r.year_notes {
                v.push(format!("   note: {note}"));
            }
        }
        if footer && !self.not_found.is_empty() {
            if !v.is_empty() {
                v.push(String::new());
            }
            v.push(format!("no data: {}", self.not_found.join(", ")));
        }
        v
    }

    /// Picks typed as merged-entry numbers separated by spaces, commas, or both.
    /// Empty or `0`: none. Returns every found-list index inside the picked entries.
    pub fn parse(&self, text: &str) -> Result<Vec<usize>, String> {
        let mut out = Vec::new();
        for tok in text.split([' ', ',', '\t', '\n']).filter(|t| !t.is_empty()) {
            let n: usize = tok
                .parse()
                .map_err(|_| format!("\"{tok}\" is not a number from the list"))?;
            if n == 0 {
                continue;
            }
            let row = self
                .rows
                .iter()
                .find(|r| r.n == n)
                .ok_or(format!("{n} is not in the list"))?;
            for &i in &row.members {
                if !out.contains(&i) {
                    out.push(i);
                }
            }
        }
        Ok(out)
    }

    /// Exactly one entry scores above `threshold`: say so, but still ask.
    /// Asking stays the default until Sampy's judgment is built (hook only; not built).
    #[cfg(test)]
    pub fn confidence_note(&self, threshold: f64) -> Option<String> {
        let above: Vec<&Row> = self.rows.iter().filter(|r| r.score > threshold).collect();
        if above.len() == 1 {
            Some(format!(
                "I'm more confident about {n}. {text}, but please pick.",
                n = above[0].n,
                text = above[0].text
            ))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests;
