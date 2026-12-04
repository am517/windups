//! Merge candidates that share ids into one entry.
//!
//! Rounds start with IMDb, then walk every id family (tmdb, thetvdb, wikidata, …)
//! until nothing new links. Clusters whose ids contradict are never joined.
use crate::meta::Meta;

/// Id families used to merge. A series id and a movie id from the same site are one family:
/// if both are present and differ, that is a contradiction.
pub(crate) const FAMILIES: &[(&str, &[&str])] = &[
    ("imdb", &["imdb_id"]),
    ("tmdb", &["tmdb_id", "tmdb_series_id"]),
    ("thetvdb", &["thetvdb_id", "thetvdb_series_id"]),
    ("wikidata", &["wikidata_id"]),
    ("tvmaze", &["tvmaze_id"]),
];

pub(crate) fn family_values(m: &Meta, keys: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = keys
        .iter()
        .filter_map(|k| m.get(*k).filter(|s| !s.is_empty()).cloned())
        .collect();
    v.sort();
    v.dedup();
    v
}

pub(crate) fn contradicts(a: &Meta, b: &Meta) -> bool {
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

/// Merge found-list indexes in rounds until a fixed point.
/// `items` is `(found_index, meta)` for each candidate considered.
pub(crate) fn merge_rounds(items: &[(usize, &Meta)]) -> Vec<Vec<usize>> {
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
            let mut by: std::collections::BTreeMap<String, Vec<usize>> =
                std::collections::BTreeMap::new();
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
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (i, (found_index, _)) in items.iter().enumerate() {
        let r = uf.find(i);
        groups.entry(r).or_default().push(*found_index);
    }
    groups.into_values().collect()
}
