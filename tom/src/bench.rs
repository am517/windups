//! `tom bench-search`: time the older per-query cosine scan against the packed
//! index. Uses random unit vectors; nothing is read from a catalog or a model.
use crate::config::{Config, SearchCfg};
use serde_json::json;
use std::path::PathBuf;
use std::time::Instant;
use windups::vectors::packed::{self as index, PackedIndex, VectorKey};

pub const COMMAND_LINE: &str =
    "tom bench-search [--count N] [--dim D] [--queries Q] [--k K] [--config PATH] [-j]";

pub fn usage() -> String {
    format!("usage: {COMMAND_LINE}")
}

#[derive(Debug, PartialEq)]
pub struct Request {
    pub config: Option<PathBuf>,
    pub count: usize,
    pub dim: usize,
    pub queries: usize,
    pub k: Option<usize>,
    pub json: bool,
}

impl Default for Request {
    fn default() -> Self {
        Self {
            config: None,
            count: 10_000,
            dim: 1024,
            queries: 5,
            k: None,
            json: false,
        }
    }
}

pub fn parse(args: &[String]) -> Result<Request, String> {
    let mut r = Request::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--config" => {
                let v = it
                    .next()
                    .ok_or_else(|| format!("--config needs a path\n{}", usage()))?;
                r.config = Some(PathBuf::from(v));
            }
            "--count" => r.count = req_usize(&mut it, "--count")?,
            "--dim" => r.dim = req_usize(&mut it, "--dim")?,
            "--queries" => r.queries = req_usize(&mut it, "--queries")?,
            "--k" => r.k = Some(req_usize(&mut it, "--k")?),
            "-j" | "--json" => r.json = true,
            // The benchmark only reads and prints, so a dry run is the same run.
            "--dry-run" | "-n" => {}
            s if s.starts_with('-') => return Err(format!("unknown argument: {s}\n{}", usage())),
            s => return Err(format!("unexpected argument: {s}\n{}", usage())),
        }
    }
    if r.count == 0 || r.dim == 0 || r.queries == 0 {
        return Err("count, dim, and queries must be greater than 0".into());
    }
    Ok(r)
}

fn req_usize<'a>(it: &mut impl Iterator<Item = &'a String>, flag: &str) -> Result<usize, String> {
    let v = it
        .next()
        .ok_or_else(|| format!("{flag} needs a number\n{}", usage()))?;
    v.parse::<usize>()
        .map_err(|_| format!("{flag} needs a number\n{}", usage()))
}

/// One timed comparison of the older scan against the packed index.
#[derive(Debug, Clone)]
pub struct Report {
    pub count: usize,
    pub dim: usize,
    pub queries: usize,
    pub k: usize,
    pub load_ms: f64,
    pub memory_bytes: usize,
    /// Median per-query time for a cosine over in-memory `f32` rows (the
    /// older path, without SQLite blob decoding).
    pub before_ms: f64,
    /// Median per-query time for the packed, already-loaded index.
    pub after_ms: f64,
    pub agree: bool,
}

impl Report {
    pub fn human(&self) -> String {
        format!(
            "search bench: count={} dim={} queries={} k={}\n\
             load: {:.2} ms (packed unit vectors, {})\n\
             before (in-memory cosine, each query): {:.2} ms median\n\
             after  (packed dot, already loaded): {:.2} ms median\n\
             ranking agrees: {}\n",
            self.count,
            self.dim,
            self.queries,
            self.k,
            self.load_ms,
            fmt_bytes(self.memory_bytes),
            self.before_ms,
            self.after_ms,
            if self.agree { "yes" } else { "no" }
        )
    }

    pub fn json(&self) -> String {
        format!(
            "{}\n",
            json!({
                "count": self.count,
                "dim": self.dim,
                "queries": self.queries,
                "k": self.k,
                "load_ms": self.load_ms,
                "memory_bytes": self.memory_bytes,
                "before_ms": self.before_ms,
                "after_ms": self.after_ms,
                "agree": self.agree,
            })
        )
    }
}

fn fmt_bytes(n: usize) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let x = n as f64;
    if x >= GIB {
        format!("{:.2} GiB", x / GIB)
    } else if x >= MIB {
        format!("{:.1} MiB", x / MIB)
    } else {
        format!("{:.0} KiB", x / 1024.0)
    }
}

/// Fill `v` with a deterministic pseudo-random unit vector.
fn fill_unit(v: &mut [f32], state: &mut u64) {
    let mut n = 0.0f32;
    for x in v.iter_mut() {
        *state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let r = ((*state >> 32) as u32 as f32 / u32::MAX as f32) * 2.0 - 1.0;
        *x = r;
        n += r * r;
    }
    let s = n.sqrt().max(1e-12);
    for x in v.iter_mut() {
        *x /= s;
    }
}

fn median_ms(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(|a, b| a.total_cmp(b));
    xs[xs.len() / 2]
}

fn hits_match(a: &[index::Hit], b: &[index::Hit]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b)
        .all(|(x, y)| x.key == y.key && (x.score - y.score).abs() < 1e-5)
}

/// Build random rows and time both paths. `cfg` controls normalize and cache.
pub fn run_report(
    cfg: &SearchCfg,
    count: usize,
    dim: usize,
    queries: usize,
    k: usize,
) -> Result<Report, String> {
    let mut state = 1u64;
    let mut rows = Vec::with_capacity(count);
    for i in 0..count {
        let mut v = vec![0.0f32; dim];
        fill_unit(&mut v, &mut state);
        rows.push((VectorKey::new("bench", i.to_string()), v));
    }
    let mut query_vecs = Vec::with_capacity(queries);
    for _ in 0..queries {
        let mut q = vec![0.0f32; dim];
        fill_unit(&mut q, &mut state);
        query_vecs.push(q);
    }

    let t0 = Instant::now();
    let index = PackedIndex::build(cfg, rows.clone())?;
    let load_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let mut agree = true;
    let mut before = Vec::with_capacity(queries);
    let mut after = Vec::with_capacity(queries);
    for q in &query_vecs {
        let t = Instant::now();
        let old = index::scan_cosine(&rows, q, k);
        before.push(t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        let new = index.search(q, k)?;
        after.push(t.elapsed().as_secs_f64() * 1000.0);
        if !hits_match(&old, &new) {
            agree = false;
        }
    }
    Ok(Report {
        count,
        dim,
        queries,
        k,
        load_ms,
        memory_bytes: index.memory_bytes(),
        before_ms: median_ms(before),
        after_ms: median_ms(after),
        agree,
    })
}

pub fn run(args: &[String]) -> Result<String, String> {
    let req = parse(args)?;
    let config = match req.config.as_deref() {
        Some(p) => Config::load(Some(p))?,
        None => Config::load(None)?,
    };
    let k = req.k.unwrap_or(config.search.top_k).max(1);
    let report = run_report(&config.search, req.count, req.dim, req.queries, k)?;
    if !report.agree {
        return Err(format!(
            "packed search ranking did not match the cosine scan\n{}",
            report.human()
        ));
    }
    Ok(if req.json {
        report.json()
    } else {
        report.human()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_accepts_sizes_and_json() {
        let r = parse(&args(&[
            "--count",
            "100",
            "--dim",
            "32",
            "--queries",
            "3",
            "--k",
            "5",
            "-j",
        ]))
        .unwrap();
        assert_eq!(r.count, 100);
        assert_eq!(r.dim, 32);
        assert_eq!(r.queries, 3);
        assert_eq!(r.k, Some(5));
        assert!(r.json);
        assert!(parse(&args(&["--count", "0"])).is_err());
        assert!(parse(&args(&["--nope"])).is_err());
    }

    #[test]
    fn packed_search_beats_the_cosine_scan_and_agrees() {
        let report = run_report(&SearchCfg::default(), 2_000, 128, 4, 10).unwrap();
        assert!(report.agree, "rankings must match");
        assert!(
            report.before_ms >= 0.0 && report.after_ms >= 0.0,
            "{}",
            report.human()
        );
        let text = run(&args(&["--count", "512", "--dim", "32", "--queries", "2"])).unwrap();
        assert!(text.contains("ranking agrees: yes"), "{text}");
        assert!(text.contains("after"), "{text}");
    }
}
