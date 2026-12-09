//! The idle full-hash pass: files that only have a partial hash (`b3p:`, a hint) get a whole-file
//! BLAKE3 hash (`b3:`, proof of identical bytes) when the device is idle, without slowing it:
//!
//! - **Idle only:** before each file, and every `check_every_mb` while reading it, the pass asks
//!   [`crate::idle::busy`]; if the device is busy it stops and leaves the rest for the next run.
//! - **CPU cap:** reading is paced to `max_mb_per_sec` (0 = no cap), so hashing uses a small
//!   share of one core.
//! - **Memory cap:** one read buffer of `buffer_kib`, nothing else grows with file size.
//! - **Smallest first:** more files get proof sooner; a huge file interrupted by a busy device
//!   is retried from the start next time.
//! - Files that moved away or changed since their partial hash are skipped and named.
//!
//! The same run gives index keys to files that have look-alike hashes but no keys yet (older
//! files, hashes received from peers). Two files with the same whole hash are proposed as
//! `possible_same` with score 1.0; nothing is merged.
use crate::idle::{self, IdleCfg};
use crate::index::{self, IndexCfg};
use crate::kinds::HashKind;
use crate::propose::{self, Proposal};
use crate::store::{HashRecord, Store};
use serde::Deserialize;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

/// Settings for the full-hash pass (`[full_pass]`).
#[derive(Deserialize, Debug, Clone)]
#[serde(default)]
pub struct FullPassCfg {
    /// Run the pass at all.
    pub enabled: bool,
    /// Only run when the device is idle (off = always run, still paced).
    pub idle_only: bool,
    /// Read speed cap in MB per second (0 = none).
    pub max_mb_per_sec: u64,
    /// Read buffer size (KiB); the pass's memory use is about this.
    pub buffer_kib: usize,
    /// Re-check idleness after this many MB of one file.
    pub check_every_mb: u64,
    /// Most files hashed in one run (0 = all).
    pub max_files: usize,
    /// Files given index keys between idle checks.
    pub index_batch: usize,
    #[serde(flatten)]
    pub idle: IdleCfg,
}

impl Default for FullPassCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            idle_only: true,
            max_mb_per_sec: 100,
            buffer_kib: 1024,
            check_every_mb: 64,
            max_files: 0,
            index_batch: 200,
            idle: IdleCfg::default(),
        }
    }
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FullPassReport {
    pub hashed: usize,
    pub bytes: u64,
    /// (path, why) for files not hashed.
    pub skipped: Vec<(String, String)>,
    /// (this path, other path) pairs with the same whole hash.
    pub duplicates: Vec<(String, String)>,
    /// Why the run stopped early, if it did.
    pub stopped: Option<String>,
    /// Files still waiting for a whole hash.
    pub remaining: usize,
    /// Files given index keys.
    pub indexed: usize,
}

/// How hashing one file ended.
enum Hashed {
    Done(String),
    /// Stopped part way because the device got busy.
    Interrupted(String),
}

/// Whole-file BLAKE3 of `path`, paced and interruptible.
fn hash_paced(path: &Path, cfg: &FullPassCfg, force: bool) -> std::io::Result<Hashed> {
    let mut f = std::fs::File::open(path)?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; cfg.buffer_kib.max(4) * 1024];
    let cap = cfg.max_mb_per_sec.saturating_mul(1_000_000);
    let every = cfg.check_every_mb.max(1) * 1_000_000;
    let (start, mut bytes, mut next_check) = (Instant::now(), 0u64, every);
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(Hashed::Done(format!("b3:{}", h.finalize().to_hex())));
        }
        h.update(&buf[..n]);
        bytes += n as u64;
        if cap > 0 {
            let due = Duration::from_secs_f64(bytes as f64 / cap as f64);
            if let Some(wait) = due.checked_sub(start.elapsed()) {
                std::thread::sleep(wait);
            }
        }
        if bytes >= next_check {
            next_check += every;
            if cfg.idle_only
                && !force
                && let Some(why) = idle::busy(&cfg.idle)
            {
                return Ok(Hashed::Interrupted(why));
            }
        }
    }
}

type Pending = (i64, String, i64, i64, String);

/// Files with a partial hash and no whole hash, smallest first: (id, path, size, mtime, kind).
fn pending(store: &mut Store, limit: usize) -> Result<Vec<Pending>, String> {
    let mut st = store
        .conn()
        .prepare(
            "SELECT f.id, f.path, COALESCE(f.size, -1), COALESCE(f.mtime, -1), f.kind FROM files f
             WHERE EXISTS (SELECT 1 FROM hashes h WHERE h.file_id = f.id AND h.kind = 'exact_partial')
               AND NOT EXISTS (SELECT 1 FROM hashes h WHERE h.file_id = f.id AND h.kind = 'exact')
             ORDER BY f.size, f.id LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Why a stored file cannot be hashed now, or None when it is where and what it was.
fn unchanged(path: &str, size: i64, mtime: i64) -> Option<String> {
    let Ok(m) = std::fs::metadata(path) else {
        return Some("not on this device".into());
    };
    let t = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(-1, |d| d.as_secs() as i64);
    ((size >= 0 && m.len() as i64 != size) || (mtime >= 0 && t != mtime))
        .then(|| "changed since its partial hash (hash it again with --store)".into())
}

/// Runs the pass. `force` skips the idle checks; `dry_run` writes nothing and reports what
/// would be done.
pub fn run(
    store: &mut Store,
    cfg: &FullPassCfg,
    idx: &IndexCfg,
    force: bool,
    dry_run: bool,
) -> Result<FullPassReport, String> {
    let mut r = FullPassReport::default();
    let guard = |r: &mut FullPassReport| -> bool {
        if cfg.idle_only
            && !force
            && let Some(why) = idle::busy(&cfg.idle)
        {
            r.stopped = Some(why);
            return true;
        }
        false
    };
    // 1. Index keys for files that have none.
    if idx.enabled {
        loop {
            let ids = index::unindexed(store.conn(), cfg.index_batch.max(1))?;
            if ids.is_empty() {
                break;
            }
            if dry_run {
                r.indexed = index::unindexed(store.conn(), usize::MAX >> 1)?.len();
                break;
            }
            if guard(&mut r) {
                return Ok(r);
            }
            for id in ids {
                // Files whose hashes yield no key still count as done, so the loop ends.
                index::index_file(store, idx, id)?;
                r.indexed += 1;
            }
        }
    }
    // 2. Whole hashes.
    let limit = if cfg.max_files == 0 {
        usize::MAX >> 1
    } else {
        cfg.max_files
    };
    let todo = pending(store, limit)?;
    r.remaining = todo.len();
    for (id, path, size, mtime, kind) in todo {
        if let Some(why) = unchanged(&path, size, mtime) {
            r.skipped.push((path, why));
            r.remaining -= 1;
            continue;
        }
        if dry_run {
            r.hashed += 1;
            r.bytes += size.max(0) as u64;
            continue;
        }
        if guard(&mut r) {
            return Ok(r);
        }
        match hash_paced(Path::new(&path), cfg, force).map_err(|e| format!("{path}: {e}")) {
            Ok(Hashed::Interrupted(why)) => {
                r.stopped = Some(why);
                return Ok(r);
            }
            Ok(Hashed::Done(full)) => {
                let rec = HashRecord::whole(HashKind::Exact, "blake3", &full);
                store.record_file(Path::new(&path), &kind, Some(&full), &[rec])?;
                r.hashed += 1;
                r.remaining -= 1;
                r.bytes += size.max(0) as u64;
                duplicates(store, id, &path, &full, &mut r)?;
            }
            Err(e) => {
                r.skipped.push((path, e));
                r.remaining -= 1;
            }
        }
    }
    Ok(r)
}

/// Proposes `possible_same` (score 1.0) for other files with the same whole hash.
fn duplicates(
    store: &mut Store,
    id: i64,
    path: &str,
    full: &str,
    r: &mut FullPassReport,
) -> Result<(), String> {
    let mut st = store
        .conn()
        .prepare(
            "SELECT f.id, f.path FROM hashes h JOIN files f ON f.id = h.file_id
             WHERE h.kind = 'exact' AND h.value = ?1 AND h.file_id <> ?2 ORDER BY f.id",
        )
        .map_err(|e| e.to_string())?;
    let others: Vec<(i64, String)> = st
        .query_map(rusqlite::params![full, id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    drop(st);
    for (oid, opath) in others {
        propose::propose(
            store.conn(),
            &Proposal {
                a_file: id,
                b_file: oid,
                relation: propose::POSSIBLE_SAME.into(),
                score: 1.0,
                offset_ms: None,
                length_ms: None,
                evidence: format!("identical bytes (same whole-file hash {full})"),
            },
        )?;
        r.duplicates.push((path.into(), opath));
    }
    Ok(())
}

/// Plain report lines.
pub fn lines(r: &FullPassReport, dry_run: bool) -> String {
    let mut s = String::new();
    let (hashed, indexed) = if dry_run {
        ("would hash", "would index")
    } else {
        ("hashed", "indexed")
    };
    s.push_str(&format!(
        "full pass: {hashed} {} file(s), {:.1} MB; {indexed} {} file(s); {} still waiting\n",
        r.hashed,
        r.bytes as f64 / 1e6,
        r.indexed,
        r.remaining
    ));
    for (p, why) in &r.skipped {
        s.push_str(&format!("   skipped  {p}: {why}\n"));
    }
    for (a, b) in &r.duplicates {
        s.push_str(&format!(
            "   identical bytes: {a} and {b} (proposal only, nothing merged)\n"
        ));
    }
    if let Some(why) = &r.stopped {
        s.push_str(&format!(
            "   stopped: {why}; the rest waits for the next run\n"
        ));
    }
    s
}

/// The `larry full-pass [--force] [--reindex] [--max N] [--dry-run]` command.
pub fn main(args: &[String], cfg: &crate::Config) -> i32 {
    let (mut force, mut dry_run, mut max, mut reindex, mut then_sync) =
        (false, false, None, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--force" => force = true,
            "--reindex" => reindex = true,
            "--then-sync" => then_sync = true,
            "--dry-run" | "-n" => dry_run = true,
            "--max" => match it.next().and_then(|n| n.parse::<usize>().ok()) {
                Some(n) => max = Some(n),
                None => {
                    eprintln!("larry: --max needs a number\n{}", USAGE);
                    return 2;
                }
            },
            "-j" | "--json" => {}
            other => {
                eprintln!("larry: unknown option {other}\n{}", USAGE);
                return 2;
            }
        }
    }
    if !cfg.full_pass.enabled {
        println!("full pass: off ([full_pass] enabled = false)");
        return 0;
    }
    let mut pass = cfg.full_pass.clone();
    if let Some(n) = max {
        pass.max_files = n;
    }
    let db = cfg.store.path();
    let mut store = match Store::open(&db, cfg.store.busy_timeout_secs) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("larry: cannot open {}: {e}", db.display());
            return 1;
        }
    };
    if reindex && !dry_run {
        // Forget every index key; the pass then rebuilds them from the stored hashes.
        if let Err(e) = store.conn().execute("DELETE FROM hash_bands", []) {
            eprintln!("larry: cannot clear the index: {e}");
            return 1;
        }
    }
    match run(&mut store, &pass, &cfg.index, force, dry_run) {
        Ok(r) => {
            print!("{}", lines(&r, dry_run));
            // The background job syncs only when the pass finished and the device is still idle:
            // a pass that stopped because the device got busy leaves the sync for the next run.
            if then_sync && !dry_run && r.stopped.is_none() && !busy_now(&pass, force) {
                drop(store);
                crate::syncrun::then_sync(cfg);
            }
            0
        }
        Err(e) => {
            eprintln!("larry: {e}");
            1
        }
    }
}

/// Whether the device is busy now (false when idle checks are off or `force` is given).
fn busy_now(pass: &FullPassCfg, force: bool) -> bool {
    pass.idle_only && !force && idle::busy(&pass.idle).is_some()
}

/// Usage line for the command.
pub const USAGE: &str =
    "usage: larry full-pass [--force] [--reindex] [--max N] [--then-sync] [--dry-run]";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::{HashCfg, file_hash};

    /// Records `path` with a partial hash (small chunk sizes so test files are "big").
    fn record_partial(s: &mut Store, path: &Path) -> i64 {
        let cfg = HashCfg {
            chunk_bytes: 1000,
            full_below_bytes: 0,
            ..Default::default()
        };
        let h = file_hash(path, &cfg).unwrap();
        assert!(h.starts_with("b3p:"), "{h}");
        let rec = HashRecord::whole(HashKind::of_blake3(&h), "blake3", &h);
        s.record_file(path, "other", Some(&h), &[rec])
            .unwrap()
            .file_id
    }

    fn quick() -> FullPassCfg {
        FullPassCfg {
            idle_only: false,
            max_mb_per_sec: 0,
            ..Default::default()
        }
    }

    #[test]
    fn partial_hashes_become_whole_hashes_and_identical_files_are_proposed() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        let body: Vec<u8> = (0..20_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let (a, b, c) = (
            d.path().join("a.bin"),
            d.path().join("b.bin"),
            d.path().join("c.bin"),
        );
        std::fs::write(&a, &body).unwrap();
        std::fs::write(&b, &body).unwrap();
        let mut other = body.clone();
        other[10_000] ^= 1; // same size and same start/middle/end? the middle sample sees it
        std::fs::write(&c, &other).unwrap();
        for p in [&a, &b, &c] {
            record_partial(&mut s, p);
        }
        let idx = IndexCfg::default();
        let dry = run(&mut s, &quick(), &idx, false, true).unwrap();
        assert_eq!((dry.hashed, dry.bytes), (3, 60_000));
        assert_eq!(s.counts().unwrap().1, 3, "a dry run stores nothing");
        let r = run(&mut s, &quick(), &idx, false, false).unwrap();
        assert_eq!(
            (r.hashed, r.remaining, r.stopped.clone()),
            (3, 0, None),
            "{r:?}"
        );
        assert_eq!(r.duplicates.len(), 1, "{r:?}");
        assert!(lines(&r, false).contains("identical bytes"));
        let whole = format!("b3:{}", blake3::hash(&body).to_hex());
        let has = |id: i64| s.hashes_of(id).unwrap().iter().any(|h| h.value == whole);
        assert!(has(1) && has(2) && !has(3));
        assert_eq!(propose::list(s.conn()).unwrap().len(), 1);
        let again = run(&mut s, &quick(), &idx, false, false).unwrap();
        assert_eq!(again.hashed, 0);
    }

    #[test]
    fn moved_or_changed_files_are_skipped_and_a_busy_device_stops_the_run() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Store::open(&d.path().join("larry.db"), 5).unwrap();
        let (a, b) = (d.path().join("a.bin"), d.path().join("b.bin"));
        std::fs::write(&a, vec![1u8; 5000]).unwrap();
        std::fs::write(&b, vec![2u8; 6000]).unwrap();
        record_partial(&mut s, &a);
        record_partial(&mut s, &b);
        std::fs::remove_file(&a).unwrap();
        let idx = IndexCfg::default();
        let r = run(&mut s, &quick(), &idx, false, false).unwrap();
        assert_eq!(r.hashed, 1);
        assert_eq!(r.skipped.len(), 1);
        assert!(r.skipped[0].1.contains("not on this device"), "{r:?}");
        // A device that is always busy: nothing is hashed, and the run says why.
        let busy = FullPassCfg {
            idle_only: true,
            idle: IdleCfg {
                max_load_per_cpu: -1.0,
                skip_on_battery: false,
            },
            ..quick()
        };
        let c = d.path().join("c.bin");
        std::fs::write(&c, vec![3u8; 7000]).unwrap();
        record_partial(&mut s, &c);
        if idle::load_per_cpu().is_some() {
            let r = run(&mut s, &busy, &idx, false, false).unwrap();
            assert_eq!(r.hashed, 0);
            assert!(r.stopped.as_deref().unwrap().starts_with("busy"), "{r:?}");
            // `--force` overrides the idle check.
            assert_eq!(run(&mut s, &busy, &idx, true, false).unwrap().hashed, 1);
        }
    }

    #[test]
    fn the_launchd_agent_runs_the_pass_at_login_and_hourly() {
        let p = include_str!("../launchd/com.windups.larry.fullpass.plist");
        for want in [
            "<string>full-pass</string>",
            "<string>--then-sync</string>",
            "<key>RunAtLoad</key>",
            "<integer>3600</integer>",
        ] {
            assert!(p.contains(want), "{want}");
        }
        assert!(
            !p.contains("--force"),
            "the agent must respect the idle check"
        );
    }

    #[test]
    fn pacing_caps_the_read_speed() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("big.bin");
        std::fs::write(&f, vec![9u8; 3_000_000]).unwrap();
        let cfg = FullPassCfg {
            max_mb_per_sec: 10,
            idle_only: false,
            ..Default::default()
        };
        let t = Instant::now();
        let Hashed::Done(h) = hash_paced(&f, &cfg, false).unwrap() else {
            panic!("not interrupted")
        };
        assert!(t.elapsed().as_millis() >= 280, "{:?}", t.elapsed());
        assert_eq!(
            h,
            format!("b3:{}", blake3::hash(&vec![9u8; 3_000_000]).to_hex())
        );
    }
}
