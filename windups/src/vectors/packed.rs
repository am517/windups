//! A packed, load-once index for one model and version.
//!
//! Vectors are copied into a single `f32` matrix when the index is built.
//! By default they are unit-normalized so a later search is a plain dot
//! product. The source blobs (in the catalog) are not changed. The matrix
//! stays in memory for repeated queries; a memory-mapped cache file is left
//! as a later step if a device cannot hold the packed rows.

use super::SearchCfg;
use super::dot::{self, cosine, unit};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::{Arc, Mutex};

/// Identifies one stored vector, matching an `embeddings` row (`owner`, `owner_id`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VectorKey {
    pub owner: String,
    pub owner_id: String,
}

impl VectorKey {
    pub fn new(owner: impl Into<String>, owner_id: impl Into<String>) -> Self {
        Self {
            owner: owner.into(),
            owner_id: owner_id.into(),
        }
    }
}

/// One hit from [`PackedIndex::search`]: the row key and its cosine (or unit
/// dot, which is the same once both sides are normalized).
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub key: VectorKey,
    pub score: f32,
}

/// Packed rows for one model and version.
#[derive(Debug)]
pub struct PackedIndex {
    dim: usize,
    ids: Vec<VectorKey>,
    /// Row-major `ids.len() * dim` values. Unit vectors when `norms` is `None`.
    data: Vec<f32>,
    /// Precomputed L2 norms, only when the index was built without normalizing.
    norms: Option<Vec<f32>>,
}

impl PackedIndex {
    /// Pack `rows` into a matrix. Every row must have the same non-zero
    /// dimension. Empty input is allowed (`dim` is 0).
    ///
    /// If `cfg.normalize` is set (the default), each row is unit-normalized.
    /// If `cfg.prefilter` is not `"off"`, this returns an error: int8 and
    /// binary prefilters are not built yet.
    pub fn build(
        cfg: &SearchCfg,
        rows: impl IntoIterator<Item = (VectorKey, Vec<f32>)>,
    ) -> Result<Self, String> {
        cfg.check()?;
        let mut ids = Vec::new();
        let mut data = Vec::new();
        let mut norms = Vec::new();
        let mut dim = 0usize;
        for (key, mut v) in rows {
            if ids.is_empty() {
                if v.is_empty() {
                    return Err("vector dimension must be greater than 0".into());
                }
                dim = v.len();
            } else if v.len() != dim {
                return Err(format!(
                    "vector for {}/{} has dim {}, expected {dim}",
                    key.owner,
                    key.owner_id,
                    v.len()
                ));
            }
            let n = if cfg.normalize {
                unit(&mut v)
            } else {
                dot::norm(&v)
            };
            ids.push(key);
            data.extend_from_slice(&v);
            norms.push(n);
        }
        Ok(Self {
            dim,
            ids,
            data,
            norms: if cfg.normalize { None } else { Some(norms) },
        })
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    /// Row keys in the order they were packed (the load order).
    pub fn keys(&self) -> &[VectorKey] {
        &self.ids
    }

    /// Packed size of the matrix (and norms, if kept), in bytes.
    pub fn memory_bytes(&self) -> usize {
        let mut n = self.data.len() * 4;
        if let Some(norms) = &self.norms {
            n += norms.len() * 4;
        }
        n
    }

    /// Top `k` rows by cosine similarity to `query`. The query is normalized
    /// when this index stores unit rows. Scores are 0 when the query is a
    /// zero vector or a stored row is. An empty `k` or an empty index yields
    /// no hits. The query must have this index's dimension.
    pub fn search(&self, query: &[f32], k: usize) -> Result<Vec<Hit>, String> {
        if self.is_empty() || k == 0 {
            return Ok(Vec::new());
        }
        if query.len() != self.dim {
            return Err(format!(
                "query dim {} does not match index dim {}",
                query.len(),
                self.dim
            ));
        }
        let mut qbuf: Vec<f32>;
        let (q, qn) = if self.norms.is_none() {
            qbuf = query.to_vec();
            let n = unit(&mut qbuf);
            (qbuf.as_slice(), n)
        } else {
            (query, dot::norm(query))
        };
        // A unit-normalized query against unit rows is a plain dot. Otherwise
        // divide by the product of the norms (precomputed for each row).
        if qn == 0.0 {
            return Ok(Vec::new());
        }
        let mut heap: BinaryHeap<Reverse<Candidate>> = BinaryHeap::new();
        for i in 0..self.len() {
            let row = &self.data[i * self.dim..(i + 1) * self.dim];
            let d = dot::dot(q, row);
            let score = if let Some(norms) = &self.norms {
                let rn = norms[i];
                if rn == 0.0 { 0.0 } else { d / (qn * rn) }
            } else {
                d
            };
            let c = Candidate { score, index: i };
            if heap.len() < k {
                heap.push(Reverse(c));
            } else if let Some(Reverse(min)) = heap.peek()
                && c > *min
            {
                heap.pop();
                heap.push(Reverse(c));
            }
        }
        let mut out: Vec<Hit> = heap
            .into_iter()
            .map(|Reverse(c)| Hit {
                key: self.ids[c.index].clone(),
                score: c.score,
            })
            .collect();
        out.sort_by(|a, b| {
            b.score.total_cmp(&a.score).then_with(|| {
                a.key
                    .owner
                    .cmp(&b.key.owner)
                    .then(a.key.owner_id.cmp(&b.key.owner_id))
            })
        });
        Ok(out)
    }
}

/// Min-heap entry: lower score is evicted first; for a tie, the later row.
#[derive(Clone, Copy)]
struct Candidate {
    score: f32,
    index: usize,
}

impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Candidate {}
impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.score
            .total_cmp(&other.score)
            .then(other.index.cmp(&self.index))
    }
}

/// In-memory store of packed indexes, keyed by model id and version.
///
/// The first search for a pair builds the matrix; later searches reuse it.
/// There is no eviction: a typical library holds one model and version.
#[derive(Default)]
pub struct IndexCache {
    slots: Mutex<HashMap<(String, String), Arc<PackedIndex>>>,
}

impl IndexCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Return the packed index for `model` / `version`, building it once when
    /// caching is on. When `cfg.cache` is off, `load` runs every time and the
    /// result is not stored.
    pub fn get_or_load<F>(
        &self,
        cfg: &SearchCfg,
        model: &str,
        version: &str,
        load: F,
    ) -> Result<Arc<PackedIndex>, String>
    where
        F: FnOnce() -> Result<PackedIndex, String>,
    {
        if cfg.cache {
            let key = (model.to_string(), version.to_string());
            if let Some(hit) = self
                .slots
                .lock()
                .map_err(|_| "search cache lock was poisoned")?
                .get(&key)
                .cloned()
            {
                return Ok(hit);
            }
        }
        let built = Arc::new(load()?);
        if cfg.cache {
            self.slots
                .lock()
                .map_err(|_| "search cache lock was poisoned")?
                .insert((model.to_string(), version.to_string()), Arc::clone(&built));
        }
        Ok(built)
    }

    pub fn invalidate(&self, model: &str, version: &str) -> Result<(), String> {
        self.slots
            .lock()
            .map_err(|_| "search cache lock was poisoned")?
            .remove(&(model.to_string(), version.to_string()));
        Ok(())
    }

    pub fn clear(&self) -> Result<(), String> {
        self.slots
            .lock()
            .map_err(|_| "search cache lock was poisoned")?
            .clear();
        Ok(())
    }
}

/// Exact cosine over unpacked rows, used as the "before" path in the bench
/// and as a correctness check. This is what a fresh scan of in-memory `f32`
/// slices did before the packed index.
pub fn scan_cosine(rows: &[(VectorKey, Vec<f32>)], query: &[f32], k: usize) -> Vec<Hit> {
    let mut hits: Vec<Hit> = rows
        .iter()
        .map(|(key, v)| Hit {
            key: key.clone(),
            score: cosine(query, v),
        })
        .collect();
    hits.sort_by(|a, b| {
        b.score.total_cmp(&a.score).then_with(|| {
            a.key
                .owner
                .cmp(&b.key.owner)
                .then(a.key.owner_id.cmp(&b.key.owner_id))
        })
    });
    hits.truncate(k);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> SearchCfg {
        SearchCfg::default()
    }

    fn rows() -> Vec<(VectorKey, Vec<f32>)> {
        vec![
            (VectorKey::new("text", "1"), vec![1.0, 0.0]),
            (VectorKey::new("text", "2"), vec![0.0, 1.0]),
            (VectorKey::new("text", "3"), vec![0.6, 0.8]),
        ]
    }

    #[test]
    fn packed_search_matches_a_cosine_scan() {
        let rows = rows();
        let index = PackedIndex::build(&cfg(), rows.clone()).unwrap();
        let q = vec![1.0, 0.1];
        let got = index.search(&q, 3).unwrap();
        let expect = scan_cosine(&rows, &q, 3);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].key.owner_id, "1");
        for (a, b) in got.iter().zip(&expect) {
            assert_eq!(a.key, b.key);
            assert!(
                (a.score - b.score).abs() < 1e-6,
                "{} vs {}",
                a.score,
                b.score
            );
        }
        assert!(index.search(&q, 0).unwrap().is_empty());
        assert!(index.search(&[1.0, 0.0], 1).unwrap()[0].key.owner_id == "1");
    }

    #[test]
    fn a_second_load_reuses_the_matrix() {
        let cache = IndexCache::new();
        let builds = std::sync::atomic::AtomicUsize::new(0);
        let a = cache
            .get_or_load(&cfg(), "m", "1", || {
                builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                PackedIndex::build(&cfg(), rows())
            })
            .unwrap();
        let b = cache
            .get_or_load(&cfg(), "m", "1", || panic!("should be cached"))
            .unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(builds.load(std::sync::atomic::Ordering::SeqCst), 1);
        cache.invalidate("m", "1").unwrap();
        let c = cache
            .get_or_load(&cfg(), "m", "1", || {
                builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                PackedIndex::build(&cfg(), rows())
            })
            .unwrap();
        assert!(!Arc::ptr_eq(&a, &c));
        assert_eq!(builds.load(std::sync::atomic::Ordering::SeqCst), 2);
        let mut off = cfg();
        off.cache = false;
        let d = cache
            .get_or_load(&off, "m", "1", || {
                builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                PackedIndex::build(&cfg(), rows())
            })
            .unwrap();
        let e = cache
            .get_or_load(&off, "m", "1", || {
                builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                PackedIndex::build(&cfg(), rows())
            })
            .unwrap();
        assert!(!Arc::ptr_eq(&d, &e));
        assert_eq!(builds.load(std::sync::atomic::Ordering::SeqCst), 4);
    }

    #[test]
    fn wrong_dimensions_and_unknown_prefilter_are_refused() {
        let err = PackedIndex::build(
            &cfg(),
            vec![
                (VectorKey::new("t", "1"), vec![1.0, 0.0]),
                (VectorKey::new("t", "2"), vec![1.0]),
            ],
        )
        .unwrap_err();
        assert!(err.contains("expected 2"), "{err}");
        let mut cfg = cfg();
        cfg.prefilter = "binary".into();
        let err = PackedIndex::build(&cfg, rows()).unwrap_err();
        assert!(err.contains("prefilter"), "{err}");
        let index = PackedIndex::build(&SearchCfg::default(), rows()).unwrap();
        assert!(index.search(&[1.0], 1).is_err());
    }

    #[test]
    fn unnormalized_rows_still_rank_by_cosine() {
        let mut cfg = cfg();
        cfg.normalize = false;
        let rows = rows();
        let index = PackedIndex::build(&cfg, rows.clone()).unwrap();
        assert!(index.norms.is_some());
        let q = vec![0.6, 0.8];
        let got = index.search(&q, 1).unwrap();
        assert_eq!(got[0].key.owner_id, "3");
        assert!((got[0].score - 1.0).abs() < 1e-6);
    }
}
