//! Scoring harness for the embedding-model bake-off. A passage set is loaded from config; a search
//! is scored by whether the right passage comes back. The runtime (llama.cpp) and the candidate
//! models are listed in config; this module does not download or run those models.
use crate::Embedder;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// One passage and the queries that should retrieve it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passage {
    pub id: String,
    pub text: String,
    pub queries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassageSet {
    pub passages: Vec<Passage>,
}

/// The outcome of one query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub query: String,
    pub expected: String,
    pub got: Vec<String>,
    pub ok: bool,
}

/// Score for one embedder (one model).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub model: String,
    pub hits: usize,
    pub total: usize,
    pub missed: Vec<Hit>,
}

impl Report {
    pub fn all_correct(&self) -> bool {
        self.total > 0 && self.hits == self.total
    }
}

/// One line per model, plus any missed queries.
pub fn human(reports: &[Report]) -> String {
    let mut s = String::new();
    for r in reports {
        s.push_str(&format!("{}: {}/{} hits", r.model, r.hits, r.total));
        if r.all_correct() {
            s.push_str(" (all correct)\n");
        } else {
            s.push('\n');
            for m in &r.missed {
                s.push_str(&format!(
                    "  missed '{}': expected {}, got {}\n",
                    m.query,
                    m.expected,
                    m.got.join(", ")
                ));
            }
        }
    }
    s
}

pub fn json(reports: &[Report]) -> String {
    let v: Vec<serde_json::Value> = reports
        .iter()
        .map(|r| {
            serde_json::json!({
                "model": r.model,
                "hits": r.hits,
                "total": r.total,
                "all_correct": r.all_correct(),
                "missed": r.missed.iter().map(|m| serde_json::json!({
                    "query": m.query,
                    "expected": m.expected,
                    "got": m.got,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::json!({ "v": 1, "reports": v }).to_string()
}

/// Load a passage set from a JSON file (`{ "passages": [ { "id", "text", "queries" } ] }`).
pub fn load(path: &Path) -> Result<PassageSet, String> {
    let s = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&s)
}

pub fn parse(json: &str) -> Result<PassageSet, String> {
    let set: PassageSet = serde_json::from_str(json).map_err(|e| format!("passage set: {e}"))?;
    if set.passages.is_empty() {
        return Err("passage set: no passages".into());
    }
    for p in &set.passages {
        if p.id.trim().is_empty() || p.text.trim().is_empty() || p.queries.is_empty() {
            return Err(format!(
                "passage set: passage {} needs an id, text and at least one query",
                p.id
            ));
        }
    }
    Ok(set)
}

/// A tiny lexical embedder for tests: each token votes for a bucket. It is not a production model
/// and is never used as a stand-in for the bake-off candidates.
pub struct FakeEmbedder {
    pub model: String,
    pub dim: usize,
}

impl Default for FakeEmbedder {
    fn default() -> Self {
        Self {
            model: "fake".into(),
            dim: 128,
        }
    }
}

impl Embedder for FakeEmbedder {
    fn model(&self) -> &str {
        &self.model
    }
    fn embed(&self, text: &str) -> Option<Vec<f32>> {
        let mut v = vec![0.0f32; self.dim.max(1)];
        let dim = v.len();
        let mut any = false;
        for token in text.split(|c: char| !c.is_alphanumeric()) {
            let t = token.to_ascii_lowercase();
            // Skip tiny and common words so the fake hash does not collapse on "the"/"in".
            if t.len() < 3 || matches!(t.as_str(), "the" | "and" | "for" | "did" | "who" | "when") {
                continue;
            }
            any = true;
            let mut h = 0u64;
            for b in t.bytes() {
                h = h.wrapping_mul(16777619) ^ b as u64;
            }
            v[(h as usize) % dim] += 1.0;
        }
        if any { Some(v) } else { None }
    }
}

/// Cosine similarity; 0 when either vector is empty or the lengths differ.
fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0;
    let mut na = 0.0;
    let mut nb = 0.0;
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

/// Embed the passages and score each query: a hit if the expected passage is among the top `k`.
pub fn run(embedder: &dyn Embedder, set: &PassageSet, top_k: usize) -> Result<Report, String> {
    let k = top_k.max(1);
    let mut indexed = Vec::new();
    for p in &set.passages {
        let v = embedder
            .embed(&p.text)
            .ok_or_else(|| format!("embed_failed: passage {}", p.id))?;
        indexed.push((p.id.clone(), v));
    }
    let mut hits = 0usize;
    let mut total = 0usize;
    let mut missed = Vec::new();
    for p in &set.passages {
        for q in &p.queries {
            total += 1;
            let qv = embedder
                .embed(q)
                .ok_or_else(|| format!("embed_failed: query {q}"))?;
            let mut ranked: Vec<(&str, f32)> = indexed
                .iter()
                .map(|(id, v)| (id.as_str(), cosine(&qv, v)))
                .collect();
            ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            let got: Vec<String> = ranked
                .into_iter()
                .take(k)
                .map(|(id, _)| id.to_string())
                .collect();
            let ok = got.iter().any(|id| id == &p.id);
            if ok {
                hits += 1;
            } else {
                missed.push(Hit {
                    query: q.clone(),
                    expected: p.id.clone(),
                    got,
                    ok: false,
                });
            }
        }
    }
    Ok(Report {
        model: embedder.model().into(),
        hits,
        total,
        missed,
    })
}

/// Names of the candidate models in config. Nothing is loaded or downloaded.
pub fn planned_models(models: &[String]) -> &[String] {
    models
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set() -> PassageSet {
        parse(
            r#"{
              "passages": [
                {"id": "river", "text": "The river froze solid in January.", "queries": ["when did the river freeze"]},
                {"id": "bread", "text": "The baker shaped the loaf at dawn.", "queries": ["who shaped the loaf"]}
              ]
            }"#,
        )
        .unwrap()
    }

    #[test]
    fn the_fake_embedder_retrieves_the_right_passage() {
        let r = run(&FakeEmbedder::default(), &set(), 1).unwrap();
        assert_eq!(r.model, "fake");
        assert_eq!((r.hits, r.total), (2, 2), "missed {:?}", r.missed);
        assert!(r.all_correct());
    }

    #[test]
    fn a_query_for_the_other_passage_is_a_miss_at_top_1() {
        let mut set = set();
        set.passages[0].queries = vec!["who shaped the loaf".into()];
        let r = run(&FakeEmbedder::default(), &set, 1).unwrap();
        assert_eq!(
            r.hits, 1,
            "the bread query still hits; the swapped river query misses"
        );
        assert_eq!(r.missed.len(), 1);
        assert_eq!(r.missed[0].expected, "river");
        assert_eq!(r.missed[0].got, ["bread"]);
    }

    #[test]
    fn a_passage_set_is_loaded_from_a_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("passages.json");
        std::fs::write(
            &p,
            r#"{"passages":[{"id":"a","text":"alpha token only","queries":["alpha"]}]}"#,
        )
        .unwrap();
        let set = load(&p).unwrap();
        let r = run(&FakeEmbedder::default(), &set, 1).unwrap();
        assert!(r.all_correct());
        assert!(parse("{}").is_err());
    }
}
