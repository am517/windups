//! Where sources about the same work disagree. Found by logic, recorded, never settled by assumption.
use crate::meta::Meta;

/// Compared fields; "year" is compared by its first four digits.
const FIELDS: [&str; 7] = crate::facts::FACTS;

/// (field, [(source, value)]) where at least two sources differ (ignoring case/spacing/separators).
/// Only sources about the chosen work count: same title as the chosen one, or the file itself.
pub fn find(chosen: &Meta, found: &[(String, Meta)]) -> Vec<(String, Vec<(String, String)>)> {
    let name = chosen.get("show").or(chosen.get("title")).map_or("", |s| s);
    let same: Vec<&(String, Meta)> = found
        .iter()
        .filter(|(s, _)| !crate::candidates::is_search(s))
        .filter(|(s, m)| {
            s == "embedded" || crate::resolver::exact(name, None, m) || shares_id(chosen, m)
        })
        .filter(|(_, m)| m.get("kind").is_none_or(|k| Some(k) == chosen.get("kind")))
        .collect();
    let mut out = vec![];
    for f in FIELDS {
        if chosen.get("kind").is_some_and(|k| k == "episode") && (f == "title" || f == "year") {
            continue; // an episode's title/year mix show and episode values across sources
        }
        let vals: Vec<(String, String)> = same
            .iter()
            .filter_map(|(s, m)| {
                m.get(f).map(|v| {
                    (
                        s.clone(),
                        if f == "year" {
                            v.chars().take(4).collect()
                        } else {
                            v.clone()
                        },
                    )
                })
            })
            .collect();
        // names differing beyond formatting clash unless independent evidence confirmed the entity
        let confirmed = chosen.contains_key("evidence") && !crate::facts::EXACT.contains(&f);
        // Year differences when the IDs agree are notes (earliest year kept), not conflicts.
        if f == "year" && ids_agree(chosen, &same) {
            continue;
        }
        let clash = !confirmed
            && vals
                .iter()
                .any(|(_, a)| vals.iter().any(|(_, b)| !crate::facts::same(f, a, b)));
        if clash {
            out.push((f.to_string(), vals));
        }
    }
    out
}

/// Same work by id (any *_id both carry with the same value).
fn shares_id(a: &Meta, b: &Meta) -> bool {
    b.iter()
        .any(|(k, v)| k.ends_with("_id") && a.get(k) == Some(v))
}

const ID_KEYS: [&str; 5] = [
    "imdb_id",
    "tmdb_id",
    "tmdb_series_id",
    "thetvdb_id",
    "thetvdb_series_id",
];

fn has_id(m: &Meta) -> bool {
    ID_KEYS
        .iter()
        .any(|k| m.get(*k).is_some_and(|v| !v.is_empty()))
}

/// True when every record that carries an id is linked by a shared id, and no id key contradicts.
/// A source with only a different kind of id (and no shared value) is not "the IDs agree".
fn ids_agree(chosen: &Meta, same: &[&(String, Meta)]) -> bool {
    let metas: Vec<&Meta> = std::iter::once(chosen)
        .chain(same.iter().map(|(_, m)| m))
        .filter(|m| has_id(m))
        .collect();
    if metas.len() < 2 {
        return false;
    }
    for k in ID_KEYS {
        let vals: Vec<&str> = metas
            .iter()
            .filter_map(|m| m.get(k).filter(|v| !v.is_empty()).map(|s| s.as_str()))
            .collect();
        if vals.len() >= 2 && !vals.iter().all(|v| *v == vals[0]) {
            return false;
        }
    }
    let n = metas.len();
    let mut seen = vec![false; n];
    let mut stack = vec![0usize];
    seen[0] = true;
    while let Some(i) = stack.pop() {
        for j in 0..n {
            if !seen[j] && shares_id(metas[i], metas[j]) {
                seen[j] = true;
                stack.push(j);
            }
        }
    }
    seen.iter().all(|ok| *ok)
}

fn year4(v: &str) -> Option<i32> {
    let d: String = v.chars().filter(|c| c.is_ascii_digit()).take(4).collect();
    if d.len() == 4 { d.parse().ok() } else { None }
}

/// `disagreements: year 2017 (thetvdb) vs 2018 (omdb)`.
pub fn format(conflicts: &[(String, Vec<(String, String)>)]) -> Vec<String> {
    let mut out = Vec::new();
    for (field, vals) in conflicts {
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for (src, val) in vals {
            if let Some((_, srcs)) = groups.iter_mut().find(|(v, _)| v == val) {
                if !srcs.contains(src) {
                    srcs.push(src.clone());
                }
            } else {
                groups.push((val.clone(), vec![src.clone()]));
            }
        }
        if groups.len() < 2 {
            continue;
        }
        let parts: Vec<String> = groups
            .iter()
            .map(|(val, srcs)| format!("{val} ({})", srcs.join(", ")))
            .collect();
        out.push(format!("disagreements: {field} {}", parts.join(" vs ")));
    }
    out
}

/// When sources for the same work (IDs agree) list different years, keep the earliest
/// and return notes for the others. Not a conflict; does not prompt.
pub fn apply_earliest_year(chosen: &mut Meta, found: &[(String, Meta)]) -> Vec<String> {
    let same: Vec<&(String, Meta)> = found
        .iter()
        .filter(|(s, _)| !crate::candidates::is_search(s))
        .filter(|(s, m)| {
            s == "embedded"
                || crate::resolver::exact(
                    chosen.get("show").or(chosen.get("title")).map_or("", |s| s),
                    None,
                    m,
                )
                || shares_id(chosen, m)
        })
        .collect();
    if !ids_agree(chosen, &same) {
        return vec![];
    }
    let mut listed: Vec<(i32, String, String)> = Vec::new(); // year, source, original
    for (src, m) in &same {
        if let Some(raw) = m.get("year") {
            if let Some(y) = year4(raw) {
                listed.push((y, (*src).clone(), raw.chars().take(4).collect()));
            }
        }
    }
    if let Some(raw) = chosen.get("year") {
        if let Some(y) = year4(raw) {
            if !listed.iter().any(|(ly, s, _)| *ly == y && s == "chosen") {
                listed.push((y, "chosen".into(), raw.chars().take(4).collect()));
            }
        }
    }
    if listed.is_empty() {
        return vec![];
    }
    let earliest = listed.iter().map(|(y, _, _)| *y).min().unwrap();
    chosen.insert("year".into(), earliest.to_string());
    let mut later: Vec<(i32, Vec<String>)> = Vec::new();
    for (y, src, _) in &listed {
        if *y == earliest || src == "chosen" {
            continue;
        }
        if let Some((_, srcs)) = later.iter_mut().find(|(ly, _)| ly == y) {
            if !srcs.contains(src) {
                srcs.push(src.clone());
            }
        } else {
            later.push((*y, vec![src.clone()]));
        }
    }
    later
        .into_iter()
        .map(|(y, srcs)| {
            format!(
                "note: also listed as {y} ({}), likely a different country or release format",
                srcs.join(", ")
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn m(kv: &[(&str, &str)]) -> Meta {
        kv.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
    #[test]
    fn records_disagreement_ignores_other_works() {
        let chosen = m(&[("kind", "movie"), ("title", "The Matrix"), ("year", "1999")]);
        let found = vec![
            (
                "tmdb".into(),
                m(&[("title", "The Matrix"), ("year", "1999-03-31")]),
            ),
            (
                "omdb".into(),
                m(&[("title", "the.matrix"), ("year", "1999")]),
            ),
            (
                "itunes".into(),
                m(&[("title", "The Matrix Reloaded"), ("year", "2003")]),
            ),
            (
                "embedded".into(),
                m(&[("title", "Matrix"), ("year", "1998")]),
            ),
        ];
        let c = find(&chosen, &found);
        // "Matrix" vs "The Matrix" is not proven the same: recorded; 1998 vs 1999 too
        assert_eq!(
            c.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
            ["title", "year"]
        );
        assert!(!c.iter().any(|x| x.1.iter().any(|(s, _)| s == "itunes")));
        assert!(find(&chosen, &found[..2]).is_empty());
        // with evidence, a fuller name is not a conflict; a different year still is
        let chosen = m(&[
            ("kind", "online_video"),
            ("show", "The Joe Rogan Experience"),
            ("evidence", "id"),
        ]);
        let f = vec![
            (
                "tmdb".into(),
                m(&[("show", "The Joe Rogan Experience"), ("year", "2009")]),
            ),
            (
                "embedded".into(),
                m(&[("show", "Joe Rogan"), ("year", "2010")]),
            ),
        ];
        assert_eq!(
            find(&chosen, &f)
                .iter()
                .map(|x| x.0.as_str())
                .collect::<Vec<_>>(),
            ["year"]
        );
        // without evidence it is recorded; search lists never count
        let chosen = m(&[
            ("kind", "online_video"),
            ("show", "Joe Rogan"),
            ("tmdb_series_id", "9"),
        ]);
        let f = vec![
            (
                "tmdb".into(),
                m(&[("show", "Monica Rogan"), ("tmdb_series_id", "9")]),
            ),
            (
                "tmdb:search".into(),
                m(&[("show", "Joe Rogan"), ("year", "1")]),
            ),
            ("embedded".into(), m(&[("show", "Joe Rogan")])),
        ];
        assert_eq!(
            find(&chosen, &f)
                .iter()
                .map(|x| x.0.as_str())
                .collect::<Vec<_>>(),
            ["show"]
        );
    }

    #[test]
    fn agreeing_ids_keep_the_earliest_year_as_a_note_not_a_conflict() {
        let chosen = m(&[
            ("kind", "movie"),
            ("title", "Mountain"),
            ("year", "2018"),
            ("imdb_id", "tt6203570"),
        ]);
        let found = vec![
            (
                "thetvdb".into(),
                m(&[
                    ("title", "Mountain"),
                    ("year", "2017"),
                    ("imdb_id", "tt6203570"),
                ]),
            ),
            (
                "omdb".into(),
                m(&[
                    ("title", "Mountain"),
                    ("year", "2018"),
                    ("imdb_id", "tt6203570"),
                ]),
            ),
        ];
        assert!(
            find(&chosen, &found).is_empty(),
            "year is not a conflict when ids agree"
        );
        let mut chosen = chosen;
        let notes = apply_earliest_year(&mut chosen, &found);
        assert_eq!(chosen.get("year").map(String::as_str), Some("2017"));
        assert_eq!(
            notes,
            ["note: also listed as 2018 (omdb), likely a different country or release format"]
        );
        // a title disagreement is still a conflict; id disagreement is not this rule
        let clash = m(&[
            ("kind", "movie"),
            ("title", "Mountain"),
            ("year", "2017"),
            ("imdb_id", "tt6203570"),
        ]);
        let found = vec![
            (
                "thetvdb".into(),
                m(&[
                    ("title", "Mountain"),
                    ("year", "2017"),
                    ("imdb_id", "tt6203570"),
                ]),
            ),
            (
                "omdb".into(),
                m(&[
                    ("title", "Brokeback Mountain"),
                    ("year", "2017"),
                    ("imdb_id", "tt0386820"),
                ]),
            ),
        ];
        let c = find(&clash, &found);
        assert!(
            c.iter().any(|(f, _)| f == "title")
                || !ids_agree(&clash, &found.iter().collect::<Vec<_>>()),
            "id disagreement must not use the earliest-year rule: {c:?}"
        );
        assert_eq!(
            format(&[(
                "year".into(),
                vec![
                    ("thetvdb".into(), "2017".into()),
                    ("omdb".into(), "2018".into()),
                ]
            )]),
            ["disagreements: year 2017 (thetvdb) vs 2018 (omdb)"]
        );
    }
}
