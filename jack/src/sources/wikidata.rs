//! Wikidata: cross-ids, franchise and series groupings, and the Wikipedia article title.
//!
//! A known id is looked up directly. A title search uses CirrusSearch with a P31 filter
//! (`haswbstatement:P31=Q11424|…`) so film/TV works are found even when a plain
//! `wbsearchentities` ranks them below places and other senses (the 2017 film Mountain
//! is one such case). Hits are then checked with SPARQL (`P31/P279*`) and loaded in one
//! entity request, including the IMDb id (P345) used to merge with other sources.
use crate::meta::Meta;
use crate::providers::{Http, Provider, Query, enc, put, s};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct WikidataCfg {
    pub base_url: String,
    /// Label language, also picks the Wikipedia site ("<language>wiki").
    pub language: String,
    /// Used when a label, description or name is missing in `language` (default English).
    pub fallback_language: String,
    /// SPARQL endpoint used for the film/TV check on title-search hits.
    pub sparql_url: String,
    /// Film/TV classes (P31, including subclasses via P279*). Title-search hits outside these
    /// classes (places, bands, games, the landform "mountain") are left out of the candidates.
    pub film_tv_classes: Vec<String>,
}

/// Default film/TV classes: film, TV series, TV episode, miniseries, TV film,
/// plus animated film and documentary film (often stored as the exact P31).
pub const DEFAULT_FILM_TV_CLASSES: [&str; 7] = [
    "Q11424",
    "Q5398426",
    "Q21191270",
    "Q1259759",
    "Q506240",
    "Q202866",
    "Q93204",
];
pub const DEFAULT_SPARQL_URL: &str = "https://query.wikidata.org/sparql";

/// A Q-id safe to put in a SPARQL query or a CirrusSearch statement.
fn is_qid(s: &str) -> bool {
    s.len() > 1 && s.starts_with('Q') && s[1..].chars().all(|c| c.is_ascii_digit())
}

fn configured_classes(cfg: &WikidataCfg) -> Vec<String> {
    let raw = if cfg.film_tv_classes.is_empty() {
        DEFAULT_FILM_TV_CLASSES
            .iter()
            .map(|c| (*c).to_string())
            .collect()
    } else {
        cfg.film_tv_classes.clone()
    };
    raw.into_iter().filter(|c| is_qid(c)).collect()
}

/// CirrusSearch query: the title and a P31 filter for every configured film/TV class.
/// Wikidata accepts `haswbstatement:P31=Q11424|Q5398426|…` as a single OR of classes.
/// A quoted title keeps a multi-word name together.
pub(crate) fn cirrus_title_query(title: &str, classes: &[String]) -> String {
    let safe = title.replace('"', "").trim().to_string();
    let quoted = format!("\"{safe}\"");
    if classes.is_empty() {
        return quoted;
    }
    format!("{quoted} haswbstatement:P31={}", classes.join("|"))
}

pub struct Wikidata<'a> {
    pub cfg: WikidataCfg,
    pub http: &'a dyn Http,
}

/// Meta key -> Wikidata property, for string-valued ids.
const IDS: [(&str, &str); 6] = [
    ("imdb_id", "P345"),
    ("tmdb_id", "P4947"),
    ("tmdb_series_id", "P4983"),
    ("thetvdb_series_id", "P4835"),
    ("thetvdb_id", "P12196"),
    ("tvmaze_id", "P8600"),
];
/// Meta key -> Wikidata property, for item-valued groupings.
const GROUPS: [(&str, &str); 2] = [("franchise", "P8345"), ("series_group", "P179")];

fn claim(e: &Value, p: &str) -> Option<String> {
    let v = &e["claims"][p][0]["mainsnak"]["datavalue"]["value"];
    s(v).or_else(|| s(&v["id"]))
}

fn langs(cfg: &WikidataCfg) -> (String, String) {
    let lang = if cfg.language.is_empty() {
        "en".into()
    } else {
        cfg.language.clone()
    };
    let fallback = if cfg.fallback_language.is_empty() {
        "en".into()
    } else {
        cfg.fallback_language.clone()
    };
    (lang, fallback)
}

/// Label or description in the user's language, then the fallback, then any language present.
fn lang_text(map: &Value, lang: &str, fallback: &str) -> Option<String> {
    s(&map[lang]["value"])
        .or_else(|| s(&map[fallback]["value"]))
        .or_else(|| {
            map.as_object()
                .and_then(|o| o.values().find_map(|v| s(&v["value"])))
        })
}

fn year_of_time(t: &str) -> Option<String> {
    let d: String = t
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take(4)
        .collect();
    if d.len() == 4 && d != "0000" {
        Some(d)
    } else {
        None
    }
}

/// Earliest publication year (P577). Deprecated statements are ignored.
fn year_from(e: &Value) -> Option<String> {
    let mut years: Vec<String> = e["claims"]["P577"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["rank"].as_str() != Some("deprecated"))
        .filter_map(|c| c["mainsnak"]["datavalue"]["value"]["time"].as_str())
        .filter_map(year_of_time)
        .collect();
    years.sort();
    years.into_iter().next()
}

fn entity_id(v: &Value) -> Option<String> {
    s(&v["id"]).or_else(|| v["numeric-id"].as_u64().map(|n| format!("Q{n}")))
}

fn item_ids(e: &Value, p: &str) -> Vec<String> {
    e["claims"][p]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["rank"].as_str() != Some("deprecated"))
        .filter_map(|c| entity_id(&c["mainsnak"]["datavalue"]["value"]))
        .collect()
}

fn language_query(cfg: &WikidataCfg) -> String {
    let (lang, fallback) = langs(cfg);
    if lang == fallback {
        enc(&lang)
    } else {
        enc(&format!("{lang}|{fallback}"))
    }
}

impl Wikidata<'_> {
    fn api(&self, q: &str) -> Result<Value, String> {
        self.http
            .get(&format!("{}?format=json&{q}", self.cfg.base_url), &[])
    }

    /// The item id for the first known id, e.g. haswbstatement:P345=tt0133093.
    fn find(&self, q: &Query) -> Result<Option<String>, String> {
        let tmdb = q.tmdb.as_deref().map(|t| match t.strip_prefix("/tv/") {
            Some(x) => ("P4983", x.to_string()),
            None => ("P4947", t.trim_start_matches("/movie/").to_string()),
        });
        let mut keys: Vec<(&str, String)> = Vec::new();
        if let Some(i) = q.imdb.clone() {
            keys.push(("P345", i));
        }
        if let Some((p, v)) = tmdb {
            keys.push((p, v));
        }
        if let Some(t) = q.thetvdb.clone() {
            // series id, then movie id
            keys.push(("P4835", t.clone()));
            keys.push(("P12196", t));
        }
        for (p, v) in keys {
            let r = self.api(&format!(
                "action=query&list=search&srlimit=1&srsearch={}",
                enc(&format!("haswbstatement:{p}={v}"))
            ))?;
            if let Some(id) = s(&r["query"]["search"][0]["title"]) {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    /// Items among `ids` that are a film or TV work: P31 is one of the configured classes or a
    /// subclass of one (P279*). One SPARQL request. `None` when the check is off (no classes)
    /// or the endpoint failed: then no hit is dropped.
    fn film_tv_items(&self, ids: &[String]) -> Option<std::collections::HashSet<String>> {
        let classes = configured_classes(&self.cfg);
        let items: Vec<&String> = ids.iter().filter(|i| is_qid(i)).collect();
        if classes.is_empty() || items.is_empty() {
            return None;
        }
        let values = |v: &[&String]| {
            v.iter()
                .map(|i| format!("wd:{i}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let class_values = classes
            .iter()
            .map(|i| format!("wd:{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let query = format!(
            "SELECT DISTINCT ?item WHERE {{ VALUES ?item {{ {} }} ?item wdt:P31/wdt:P279* ?class . VALUES ?class {{ {} }} }}",
            values(&items),
            class_values
        );
        let base = if self.cfg.sparql_url.is_empty() {
            DEFAULT_SPARQL_URL
        } else {
            self.cfg.sparql_url.as_str()
        };
        let url = format!("{base}?format=json&query={}", enc(&query));
        let r = self.http.get(&url, &[]).ok()?;
        Some(
            r["results"]["bindings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|b| s(&b["item"]["value"]))
                .filter_map(|u| u.rsplit('/').next().map(String::from))
                .collect(),
        )
    }

    /// Title hits from CirrusSearch, already limited to items with a film/TV P31.
    /// Plain `wbsearchentities` can miss the work (Q48672740 for Mountain is an example).
    fn title_search_ids(&self, title: &str) -> Result<Vec<String>, String> {
        let classes = configured_classes(&self.cfg);
        let r = self.api(&format!(
            "action=query&list=search&srlimit=50&srsearch={}",
            enc(&cirrus_title_query(title, &classes))
        ))?;
        Ok(r["query"]["search"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|h| s(&h["title"]))
            .filter(|id| is_qid(id))
            .collect())
    }

    fn labels(&self, ids: &[String]) -> Result<Value, String> {
        self.api(&format!(
            "action=wbgetentities&props=labels&languages={}&languagefallback=1&ids={}",
            language_query(&self.cfg),
            enc(&ids.join("|"))
        ))
    }
}

impl Provider for Wikidata<'_> {
    fn name(&self) -> &'static str {
        "wikidata"
    }
    fn lookup(&self, q: &Query) -> Result<Option<Meta>, String> {
        if let Some(id) = q.wikidata.as_ref().filter(|id| !id.is_empty()) {
            return self.by_qid(id);
        }
        if let Some(title) = q.wikipedia.as_ref().filter(|title| !title.is_empty()) {
            return self.by_wikipedia(title);
        }
        let Some(qid) = self.find(q)? else {
            return Ok(None);
        };
        self.entity(&qid, false)
    }

    /// Several title hits, each a film/TV item with ids (including P345), year and description.
    fn lookup_all(&self, q: &Query) -> Result<(Option<Meta>, Vec<Meta>), String> {
        let one = self.lookup(q)?;
        if q.title.is_empty() {
            return Ok((one, vec![]));
        }
        let ids = match self.title_search_ids(&q.title) {
            Ok(ids) if !ids.is_empty() => ids,
            _ => return Ok((one, vec![])),
        };
        // Subclass check: drop any Cirrus hit whose P31 is not under a configured class.
        let ids = match self.film_tv_items(&ids) {
            Some(keep) => ids
                .into_iter()
                .filter(|id| keep.contains(id))
                .collect::<Vec<_>>(),
            None => ids,
        };
        if ids.is_empty() {
            return Ok((one, vec![]));
        }
        let ents = self.api(&format!(
            "action=wbgetentities&props=claims%7Csitelinks%7Clabels%7Cdescriptions&languages={}&languagefallback=1&ids={}",
            language_query(&self.cfg),
            enc(&ids.join("|"))
        ))?;
        // One labels request for every director and grouping on the kept hits.
        let mut label_ids: Vec<String> = Vec::new();
        for id in &ids {
            let e = &ents["entities"][id];
            for (_, p) in GROUPS {
                if let Some(gid) = claim(e, p)
                    && !label_ids.contains(&gid)
                {
                    label_ids.push(gid);
                }
            }
            for gid in item_ids(e, "P57") {
                if !label_ids.contains(&gid) {
                    label_ids.push(gid);
                }
            }
        }
        let pre = if label_ids.is_empty() {
            None
        } else {
            self.labels(&label_ids).ok()
        };
        let mut cands = Vec::new();
        for id in &ids {
            if let Some(m) = self.meta_of(id, &ents["entities"][id], pre.as_ref())? {
                cands.push(m);
            }
        }
        let one = one.or_else(|| cands.first().cloned());
        Ok((one, cands))
    }
}

impl Wikidata<'_> {
    /// A Q-id the user gave. Other sources are checked with the ids this returns.
    pub fn by_qid(&self, qid: &str) -> Result<Option<Meta>, String> {
        self.entity(qid, true)
    }

    /// A Wikipedia title or link, resolved through Wikidata's sitelink.
    pub fn by_wikipedia(&self, title: &str) -> Result<Option<Meta>, String> {
        let title = title.replace(' ', "_");
        let site = format!("{}wiki", self.cfg.language);
        let r = self.api(&format!(
            "action=wbgetentities&sites={site}&titles={}&props=claims%7Csitelinks%7Clabels%7Cdescriptions&languages={}&languagefallback=1",
            enc(&title),
            language_query(&self.cfg)
        ))?;
        let Some(qid) = r["entities"].as_object().and_then(|entities| {
            entities
                .keys()
                .find(|id| !id.starts_with('-') && id.starts_with('Q'))
                .cloned()
        }) else {
            return Ok(None);
        };
        self.meta_of(&qid, &r["entities"][&qid], None)
    }

    fn entity(&self, qid: &str, _with_label: bool) -> Result<Option<Meta>, String> {
        let r = self.api(&format!(
            "action=wbgetentities&props=claims%7Csitelinks%7Clabels%7Cdescriptions&languages={}&languagefallback=1&ids={}",
            language_query(&self.cfg),
            enc(qid)
        ))?;
        if r["entities"][qid].is_null() {
            return Ok(None);
        }
        self.meta_of(qid, &r["entities"][qid], None)
    }

    /// `labels`: preloaded wbgetentities labels. `None` means fetch them when needed.
    fn meta_of(
        &self,
        qid: &str,
        e: &Value,
        labels: Option<&Value>,
    ) -> Result<Option<Meta>, String> {
        let mut m = Meta::new();
        let (lang, fallback) = langs(&self.cfg);
        m.insert("wikidata_id".into(), qid.to_string());
        let title = lang_text(&e["labels"], &lang, &fallback).or_else(|| {
            s(&e["sitelinks"][format!("{lang}wiki")]["title"])
                .or_else(|| s(&e["sitelinks"][format!("{fallback}wiki")]["title"]))
        });
        if let Some(title) = title {
            m.insert("title".into(), title);
        }
        if let Some(d) = lang_text(&e["descriptions"], &lang, &fallback) {
            m.insert("description".into(), d);
        }
        put(&mut m, "year", year_from(e));
        for (k, p) in IDS {
            put(&mut m, k, claim(e, p));
        }
        put(
            &mut m,
            "wikipedia_title",
            s(&e["sitelinks"][format!("{lang}wiki")]["title"])
                .or_else(|| s(&e["sitelinks"][format!("{fallback}wiki")]["title"])),
        );
        let mut items: Vec<(String, String)> = GROUPS
            .iter()
            .filter_map(|(k, p)| claim(e, p).map(|id| ((*k).to_string(), id)))
            .collect();
        let directors = item_ids(e, "P57");
        items.extend(directors.iter().cloned().map(|id| ("director".into(), id)));
        if !items.is_empty() {
            let ids: Vec<String> = items.iter().map(|x| x.1.clone()).collect();
            let fetched;
            let l = match labels {
                Some(v) => v,
                None => {
                    fetched = self.labels(&ids).unwrap_or(Value::Null);
                    &fetched
                }
            };
            let mut director_names: Vec<String> = Vec::new();
            for (k, id) in items {
                let name = lang_text(&l["entities"][&id]["labels"], &lang, &fallback);
                if k == "director" {
                    if let Some(n) = name {
                        director_names.push(n);
                    }
                } else {
                    put(&mut m, &k, name);
                }
            }
            if !director_names.is_empty() {
                m.insert("director".into(), director_names.join(", "));
            }
        }
        Ok(Some(m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::fake::FakeHttp;
    use serde_json::json;

    #[test]
    fn ids_groups_and_wikipedia_title_from_known_imdb() {
        let item = |v: &str| json!([{"mainsnak":{"datavalue":{"value":{"id":v}}}}]);
        let st = |v: &str| json!([{"mainsnak":{"datavalue":{"value":v}}}]);
        let h = FakeHttp::new(vec![
            (
                "srsearch=haswbstatement%3AP345%3Dtt0133093",
                json!({"query":{"search":[{"title":"Q83495"}]}}),
            ),
            (
                "props=claims",
                json!({"entities":{"Q83495":{"claims":{"P4947":st("603"),"P8345":item("Q1"),"P179":item("Q2")},"sitelinks":{"enwiki":{"title":"The Matrix"}}}}}),
            ),
            (
                "props=labels",
                json!({"entities":{"Q1":{"labels":{"en":{"value":"The Matrix franchise"}}},"Q2":{"labels":{"en":{"value":"The Matrix trilogy"}}}}}),
            ),
        ]);
        let w = Wikidata {
            cfg: WikidataCfg {
                base_url: "http://w".into(),
                language: "en".into(),
                fallback_language: "en".into(),
                ..Default::default()
            },
            http: &h,
        };
        let m = w
            .lookup(&Query {
                imdb: Some("tt0133093".into()),
                ..Default::default()
            })
            .unwrap()
            .unwrap();
        assert_eq!(m["wikidata_id"], "Q83495");
        assert_eq!(m["tmdb_id"], "603");
        assert_eq!(
            (m["franchise"].as_str(), m["series_group"].as_str()),
            ("The Matrix franchise", "The Matrix trilogy")
        );
        assert_eq!(m["wikipedia_title"], "The Matrix");
        assert!(
            w.lookup(&Query {
                title: "x".into(),
                ..Default::default()
            })
            .unwrap()
            .is_none(),
            "no id: no guessing"
        );
    }

    #[test]
    fn a_wikidata_or_wikipedia_flag_loads_that_item() {
        let item = json!({"entities":{"Q83495":{
            "labels":{"en":{"value":"The Matrix"}},
            "claims":{"P345":[{"mainsnak":{"datavalue":{"value":"tt0133093"}}}]},
            "sitelinks":{"enwiki":{"title":"The Matrix"}}
        }}});
        let h = FakeHttp::new(vec![("ids=Q83495", item.clone())]);
        let w = Wikidata {
            cfg: WikidataCfg {
                base_url: "http://w".into(),
                language: "en".into(),
                fallback_language: "en".into(),
                ..Default::default()
            },
            http: &h,
        };
        let m = w
            .lookup(&Query {
                wikidata: Some("Q83495".into()),
                ..Default::default()
            })
            .unwrap()
            .unwrap();
        assert_eq!(
            (
                m["title"].as_str(),
                m["imdb_id"].as_str(),
                m["wikipedia_title"].as_str()
            ),
            ("The Matrix", "tt0133093", "The Matrix")
        );
        let h = FakeHttp::new(vec![("sites=enwiki", item)]);
        let w = Wikidata {
            cfg: WikidataCfg {
                base_url: "http://w".into(),
                language: "en".into(),
                fallback_language: "en".into(),
                ..Default::default()
            },
            http: &h,
        };
        let m = w.by_wikipedia("The Matrix").unwrap().unwrap();
        assert_eq!(m["wikidata_id"], "Q83495");
        assert_eq!(m["imdb_id"], "tt0133093");
    }

    #[test]
    fn a_lookup_by_imdb_fills_title_year_director_and_description() {
        let item = |v: &str| json!([{"mainsnak":{"datavalue":{"value":{"id":v}}}}]);
        let time = json!([{"mainsnak":{"datavalue":{"value":{"time":"+2017-08-25T00:00:00Z","precision":11}}}}]);
        let h = FakeHttp::new(vec![
            (
                "srsearch=haswbstatement%3AP345%3Dtt6203570",
                json!({"query":{"search":[{"title":"Q33121441"}]}}),
            ),
            (
                "props=claims",
                json!({"entities":{"Q33121441":{
                    "labels":{"en":{"value":"Mountain"}},
                    "descriptions":{"en":{"value":"2017 documentary film"}},
                    "claims":{"P345":[{"mainsnak":{"datavalue":{"value":"tt6203570"}}}],"P577":time,"P57":item("Q1")},
                    "sitelinks":{"enwiki":{"title":"Mountain (2017 film)"}}
                }}}),
            ),
            (
                "props=labels",
                json!({"entities":{"Q1":{"labels":{"en":{"value":"Jennifer Peedom"}}}}}),
            ),
        ]);
        let w = Wikidata {
            cfg: WikidataCfg {
                base_url: "http://w".into(),
                language: "ja".into(),
                fallback_language: "en".into(),
                ..Default::default()
            },
            http: &h,
        };
        let m = w
            .lookup(&Query {
                imdb: Some("tt6203570".into()),
                ..Default::default()
            })
            .unwrap()
            .unwrap();
        assert_eq!(m["title"], "Mountain");
        assert_eq!(m["year"], "2017");
        assert_eq!(m["director"], "Jennifer Peedom");
        assert_eq!(m["description"], "2017 documentary film");
        assert_eq!(m["imdb_id"], "tt6203570");
        assert_eq!(m["wikipedia_title"], "Mountain (2017 film)");
    }

    /// Recorded wbgetentities response for the 2017 film Mountain (Q48672740).
    #[test]
    fn recorded_wikidata_entity_gives_label_earliest_year_director_and_ids() {
        let item: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/wikidata_Q48672740.json"))
                .unwrap();
        let labels: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/wikidata_Q22279616_labels.json"
        ))
        .unwrap();
        let h = FakeHttp::new(vec![
            (
                "srsearch=haswbstatement%3AP345%3Dtt6203570",
                json!({"query":{"search":[{"title":"Q48672740"}]}}),
            ),
            ("ids=Q48672740", item),
            ("props=labels", labels),
        ]);
        let w = Wikidata {
            cfg: WikidataCfg {
                base_url: "http://w".into(),
                language: "en".into(),
                fallback_language: "en".into(),
                ..Default::default()
            },
            http: &h,
        };
        let m = w
            .lookup(&Query {
                imdb: Some("tt6203570".into()),
                ..Default::default()
            })
            .unwrap()
            .unwrap();
        assert_eq!(m["title"], "Mountain");
        assert_eq!(m["year"], "2017");
        assert_eq!(m["director"], "Jennifer Peedom");
        assert_eq!(
            m["description"],
            "2017 documentary film directed by Jennifer Peedom"
        );
        assert_eq!(m["imdb_id"], "tt6203570");
        assert_eq!(m["tmdb_id"], "462145");
        assert_eq!(m["thetvdb_id"], "27498");
    }

    #[test]
    fn cirrus_title_search_keeps_the_2017_film_and_its_imdb_id() {
        let item: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/wikidata_Q48672740.json"))
                .unwrap();
        let labels: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/wikidata_Q22279616_labels.json"
        ))
        .unwrap();
        let h = FakeHttp::new(vec![
            (
                "list=search",
                json!({"query":{"search":[
                    {"title":"Q8502"},
                    {"title":"Q48672740"}
                ]}}),
            ),
            (
                "query.wikidata.org",
                json!({"results":{"bindings":[
                    {"item":{"value":"http://www.wikidata.org/entity/Q48672740"}}
                ]}}),
            ),
            ("ids=Q48672740", item),
            ("props=labels", labels),
        ]);
        let w = Wikidata {
            cfg: WikidataCfg {
                base_url: "http://w".into(),
                language: "en".into(),
                fallback_language: "en".into(),
                sparql_url: "http://query.wikidata.org".into(),
                film_tv_classes: vec![],
            },
            http: &h,
        };
        let (_one, cands) = w
            .lookup_all(&Query {
                title: "Mountain".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(cands.len(), 1, "the landform is dropped, the film is kept");
        let m = &cands[0];
        assert_eq!(m["title"], "Mountain");
        assert_eq!(m["year"], "2017");
        assert_eq!(m["imdb_id"], "tt6203570");
        assert_eq!(m["tmdb_id"], "462145");
        assert_eq!(m["wikidata_id"], "Q48672740");
        let q = cirrus_title_query("Mountain", &["Q11424".into(), "Q5398426".into()]);
        assert!(q.contains("\"Mountain\""), "{q}");
        assert!(q.contains("haswbstatement:P31=Q11424|Q5398426"), "{q}");
    }
}
