//! Candidate picks. One combined list: candidates that share ids are merged in rounds
//! (IMDb first, then other ids, until a fixed point) and never merged when ids contradict.
//! Jack scores the merged entries against the filename and sorts best first. The user picks
//! merged-entry numbers. Asking stays the default; Sampy's judgment is a later hook, not built.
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
}

impl Default for CandidatesCfg {
    fn default() -> Self {
        CandidatesCfg {
            ask: true,
            // 0: no cap. One full page from each source.
            per_source: 0,
            more: 5,
            unpickable: vec![],
            confident_above: 0.90,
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

/// Id families used to merge. A series id and a movie id from the same site are one family:
/// if both are present and differ, that is a contradiction.
const FAMILIES: &[(&str, &[&str])] = &[
    ("imdb", &["imdb_id"]),
    ("tmdb", &["tmdb_id", "tmdb_series_id"]),
    ("thetvdb", &["thetvdb_id", "thetvdb_series_id"]),
    ("wikidata", &["wikidata_id"]),
    ("tvmaze", &["tvmaze_id"]),
];

fn family_values(m: &Meta, keys: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = keys
        .iter()
        .filter_map(|k| m.get(*k).filter(|s| !s.is_empty()).cloned())
        .collect();
    v.sort();
    v.dedup();
    v
}

fn contradicts(a: &Meta, b: &Meta) -> bool {
    for (_, keys) in FAMILIES {
        let (x, y) = (family_values(a, keys), family_values(b, keys));
        if !x.is_empty() && !y.is_empty() && x.iter().all(|v| !y.contains(v)) {
            return true;
        }
    }
    false
}

struct Uf(Vec<usize>);
impl Uf {
    fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[b] = a;
        }
    }
}

/// Merge found indexes in rounds: IMDb first, then every other id family, until nothing new links.
/// Never merge clusters whose ids contradict.
fn merge_rounds(items: &[(usize, &Meta)]) -> Vec<Vec<usize>> {
    let n = items.len();
    let mut uf = Uf((0..n).collect());
    // Round 1 is IMDb only. Later rounds use every id family, repeating until a fixed point.
    let mut round = 0;
    loop {
        let mut changed = false;
        let families: Vec<usize> = if round == 0 {
            vec![0]
        } else {
            (0..FAMILIES.len()).collect()
        };
        for fi in families {
            let keys = FAMILIES[fi].1;
            let mut by: std::collections::BTreeMap<String, Vec<usize>> = std::collections::BTreeMap::new();
            for (i, (_, m)) in items.iter().enumerate() {
                for v in family_values(m, keys) {
                    by.entry(v).or_default().push(i);
                }
            }
            for group in by.values() {
                for &j in group.iter().skip(1) {
                    let a = uf.find(group[0]);
                    let b = uf.find(j);
                    if a == b {
                        continue;
                    }
                    let left: Vec<usize> = (0..n).filter(|&x| uf.find(x) == a).collect();
                    let right: Vec<usize> = (0..n).filter(|&x| uf.find(x) == b).collect();
                    let clash = left
                        .iter()
                        .any(|&x| right.iter().any(|&y| contradicts(items[x].1, items[y].1)));
                    if clash {
                        continue;
                    }
                    uf.union(a, b);
                    changed = true;
                }
            }
        }
        round += 1;
        if round > 1 && !changed {
            break;
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for (i, (found_index, _)) in items.iter().enumerate() {
        let r = uf.find(i);
        groups.entry(r).or_default().push(*found_index);
    }
    groups.into_values().collect()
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
    m.get("year").map(|y| y.as_str()).filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()))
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
pub fn list_without(query_title: &str, found: &[(String, Meta)], skip: &[String]) -> List {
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
        let (name, score) = match best {
            Some((t, sc)) => (t.to_string(), sc),
            None => ("no title or year".into(), 0.0),
        };
        let mut years: Vec<String> = ms.iter().filter_map(|m| year(m).map(|y| y.to_string())).collect();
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
    rows.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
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

    pub fn lines(&self) -> Vec<String> {
        self.lines_for(&[], None)
    }

    /// One combined list, a blank line between entries:
    /// ```text
    /// 1. Name (years) - score
    ///     1. ids: imdb ..., tmdb ..., thetvdb ..., wikidata ...
    ///     2. director: ...
    ///     3. description: ...
    /// ```
    pub fn lines_for(&self, found: &[(String, Meta)], chosen: Option<&Meta>) -> Vec<String> {
        let mut v = vec![];
        for (i, r) in self.rows.iter().enumerate() {
            if i > 0 {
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
            v.push(format!(
                "    1. ids: {}",
                r.ids.as_deref().unwrap_or("unknown")
            ));
            v.push(format!(
                "    2. director: {}",
                r.director.as_deref().unwrap_or("unknown")
            ));
            v.push(format!(
                "    3. description: {}",
                r.description.as_deref().unwrap_or("unknown")
            ));
            for note in &r.year_notes {
                v.push(format!("    note: {note}"));
            }
        }
        if !self.not_found.is_empty() {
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
mod tests {
    use super::*;
    fn m(pairs: &[(&str, &str)]) -> Meta {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn found() -> Vec<(String, Meta)> {
        vec![
            (
                "thetvdb".into(),
                m(&[
                    ("title", "Mountain"),
                    ("year", "2017"),
                    ("thetvdb_id", "27498"),
                ]),
            ),
            (
                "tmdb".into(),
                m(&[
                    ("title", "Brokeback Mountain"),
                    ("year", "2005"),
                    ("tmdb_id", "142"),
                ]),
            ),
            (
                "tmdb:search".into(),
                m(&[
                    ("title", "Mountain"),
                    ("year", "2017"),
                    ("tmdb_id", "462145"),
                ]),
            ),
            (
                "tmdb:search".into(),
                m(&[
                    ("title", "Brokeback Mountain"),
                    ("year", "2005"),
                    ("tmdb_id", "142"),
                ]),
            ),
            ("wikidata".into(), m(&[])),
            ("itunes".into(), m(&[("title", "")])),
            ("embedded".into(), m(&[("title", "Brokeback Mountain")])),
        ]
    }

    #[test]
    fn one_combined_list_is_sorted_by_score_and_empty_rows_are_not_found() {
        let l = list("Mountain", &found());
        assert_eq!(
            l.lines(),
            [
                "1. Mountain (2017) - score 1.00",
                "    1. ids: thetvdb 27498",
                "    2. director: unknown",
                "    3. description: unknown",
                "",
                "2. Mountain (2017) - score 1.00",
                "    1. ids: tmdb 462145",
                "    2. director: unknown",
                "    3. description: unknown",
                "",
                "3. Brokeback Mountain (2005) - score 0.44",
                "    1. ids: tmdb 142",
                "    2. director: unknown",
                "    3. description: unknown",
                "",
                "no data: wikidata, itunes",
            ]
        );
    }

    #[test]
    fn picks_name_merged_entries_with_spaces_or_commas() {
        let l = list("Mountain", &found());
        // entry 1 is thetvdb Mountain (index 0); entry 2 is tmdb search Mountain (index 2)
        assert_eq!(l.parse("1 2"), Ok(vec![0, 2]));
        assert_eq!(l.parse(""), Ok(vec![]));
        assert_eq!(l.parse("0"), Ok(vec![]));
        assert_eq!(l.parse("2,1"), l.parse("2 1"));
        assert!(l.parse("9").unwrap_err().contains("not in the list"));
        assert!(l.parse("x").unwrap_err().contains("not a number"));
    }

    #[test]
    fn ids_link_candidates_across_rounds_but_never_against_a_contradiction() {
        let f = vec![
            (
                "omdb".into(),
                m(&[("title", "Mountain"), ("year", "2017"), ("imdb_id", "tt6203570")]),
            ),
            (
                "tmdb".into(),
                m(&[
                    ("title", "Mountain"),
                    ("year", "2018"),
                    ("imdb_id", "tt6203570"),
                    ("tmdb_id", "462145"),
                ]),
            ),
            (
                "thetvdb:search".into(),
                m(&[
                    ("title", "Mountain"),
                    ("year", "2017"),
                    ("tmdb_id", "462145"),
                    ("thetvdb_id", "27498"),
                ]),
            ),
            (
                "wikidata".into(),
                m(&[
                    ("title", "Mountain"),
                    ("thetvdb_id", "27498"),
                    ("wikidata_id", "Q48672740"),
                ]),
            ),
            // same tmdb id as Mountain, but a different imdb id: must stay separate
            (
                "tmdb:search".into(),
                m(&[
                    ("title", "Other Mountain"),
                    ("imdb_id", "tt0000001"),
                    ("tmdb_id", "462145"),
                ]),
            ),
        ];
        let l = list("Mountain", &f);
        let merged = l
            .rows
            .iter()
            .find(|r| r.members.contains(&0))
            .unwrap();
        let mut members = merged.members.clone();
        members.sort();
        assert_eq!(members, vec![0, 1, 2, 3], "linked through imdb, then tmdb, then thetvdb");
        assert!(
            l.rows.iter().any(|r| r.members == vec![4]),
            "contradicting imdb stays its own entry: {:?}",
            l.rows
        );
        let text = l.lines().join("\n");
        assert!(text.contains("1. Mountain (2017) - score 1.00"), "{text}");
        assert!(text.contains("note: also dated 2018; earliest year kept"), "{text}");
        assert!(
            text.contains("ids: imdb tt6203570, tmdb 462145, thetvdb 27498, wikidata Q48672740"),
            "{text}"
        );
    }

    #[test]
    fn exactly_one_entry_above_the_threshold_is_noted_but_still_asks() {
        let f = vec![
            ("tmdb".into(), m(&[("title", "Mountain"), ("year", "2017")])),
            (
                "omdb".into(),
                m(&[("title", "Brokeback Mountain"), ("year", "2005")]),
            ),
        ];
        let note = list("Mountain", &f).confidence_note(0.90).unwrap();
        assert!(note.contains("more confident about 1."), "{note}");
        assert!(note.contains("please pick"), "{note}");
        let tie = vec![
            ("tmdb".into(), m(&[("title", "Mountain"), ("tmdb_id", "1")])),
            ("omdb".into(), m(&[("title", "Mountain"), ("imdb_id", "tt2")])),
        ];
        assert!(list("Mountain", &tie).confidence_note(0.90).is_none());
    }

    #[test]
    fn unpickable_sources_are_left_out_only_when_configured_and_chosen_rows_are_marked() {
        let mut f = found();
        f.push((
            "tvmaze:search".into(),
            m(&[("title", "Mountain"), ("year", "2017"), ("tvmaze_id", "3")]),
        ));
        let skip = vec!["tvmaze".to_string(), "itunes".to_string()];
        let l = list_without("Mountain", &f, &skip);
        let text = l.lines().join("\n");
        assert!(!text.contains("tvmaze"), "{text}");
        let chosen = m(&[
            ("title", "Mountain"),
            ("year", "2017"),
            ("tmdb_id", "462145"),
        ]);
        let marked = l.marked(&f, &chosen);
        let text = marked.join("\n");
        assert!(
            marked
                .iter()
                .any(|x| x.contains("Mountain (2017) - score 1.00 *")),
            "{text}"
        );
        assert!(text.contains("ids: tmdb 462145"), "{text}");
    }

    #[test]
    fn a_candidate_lists_ids_director_and_a_one_line_description() {
        let f = vec![(
            "thetvdb".into(),
            m(&[
                ("title", "Mountain"),
                ("year", "2017"),
                ("imdb_id", "tt6203570"),
                ("tmdb_id", "462145"),
                ("thetvdb_id", "27498"),
                ("director", "Jennifer  Peedom"),
                ("description", "A  journey\nthrough mountains."),
            ]),
        )];
        let text = list("Mountain", &f).lines().join("\n");
        assert!(text.contains("1. Mountain (2017) - score 1.00"), "{text}");
        assert!(
            text.contains("    1. ids: imdb tt6203570, tmdb 462145, thetvdb 27498"),
            "{text}"
        );
        assert!(text.contains("    2. director: Jennifer Peedom"), "{text}");
        assert!(
            text.contains("    3. description: A journey through mountains."),
            "{text}"
        );
        let emptyish = vec![("wikidata".into(), m(&[("imdb_id", "tt6203570")]))];
        let text = list("Mountain", &emptyish).lines().join("\n");
        assert!(text.contains("1. no title or year"), "{text}");
        assert!(text.contains("    1. ids: imdb tt6203570"), "{text}");
        assert!(!text.contains("? (?)"), "{text}");
    }
}
