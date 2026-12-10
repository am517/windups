//! Finding new files: walking the given paths, skipping ignored names, and waiting until each
//! file has stopped growing (same size and modification time over a quiet window).
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn glob(p: &[u8], s: &[u8]) -> bool {
    match (p.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => glob(&p[1..], s) || (!s.is_empty() && glob(p, &s[1..])),
        (Some(b'?'), Some(_)) => glob(&p[1..], &s[1..]),
        (Some(a), Some(b)) if a == b => glob(&p[1..], &s[1..]),
        _ => false,
    }
}

/// Whether a file's name matches one of the ignore patterns (case-insensitively).
pub fn ignored(path: &Path, patterns: &[String]) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    patterns
        .iter()
        .any(|p| glob(p.trim().to_lowercase().as_bytes(), name.as_bytes()))
}

/// Every regular file at or under `paths` whose name (and folders' names) are not ignored, in
/// path order. Unreadable folders are skipped.
pub fn files(paths: &[PathBuf], patterns: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo: Vec<PathBuf> = paths.to_vec();
    while let Some(p) = todo.pop() {
        let Ok(m) = std::fs::metadata(&p) else {
            continue;
        };
        if m.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&p) {
                todo.extend(
                    rd.flatten()
                        .map(|e| e.path())
                        .filter(|c| !ignored(c, patterns)),
                );
            }
        } else if m.is_file() && !ignored(&p, patterns) {
            out.push(p);
        }
    }
    out.sort();
    out
}

fn sample(p: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    std::fs::metadata(p)
        .ok()
        .map(|m| (m.len(), m.modified().ok()))
}

/// Splits `files` into those that held still over a `quiet` window and those still changing,
/// waiting at most `max_wait` overall. Vanished files are dropped.
pub fn settle(
    files: Vec<PathBuf>,
    quiet: Duration,
    max_wait: Duration,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let start = Instant::now();
    let mut stable = Vec::new();
    let mut pending = files;
    loop {
        let before: Vec<_> = pending.iter().map(|p| sample(p)).collect();
        if !quiet.is_zero() {
            std::thread::sleep(quiet);
        }
        let mut still = Vec::new();
        for (p, b) in pending.into_iter().zip(before) {
            match (b, sample(&p)) {
                (Some(b), Some(a)) if a == b => stable.push(p),
                (_, Some(_)) => still.push(p),
                _ => {}
            }
        }
        if still.is_empty() || start.elapsed() + quiet > max_wait {
            return (stable, still);
        }
        pending = still;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_downloads_temp_and_hidden_files_are_ignored() {
        let pats: Vec<String> = ["*.part", "*.crdownload", "*.tmp", "~*", ".*"]
            .map(String::from)
            .to_vec();
        for name in ["a.mp4.part", "b.CRDOWNLOAD", "x.tmp", "~lock", ".DS_Store"] {
            assert!(ignored(Path::new(name), &pats), "{name}");
        }
        assert!(!ignored(Path::new("/in/film.mkv"), &pats));
    }

    #[test]
    fn a_growing_file_waits_until_its_size_holds_still() {
        let d = tempfile::tempdir().unwrap();
        let (done, growing) = (d.path().join("done.mp4"), d.path().join("growing.mp4"));
        std::fs::write(&done, b"x").unwrap();
        std::fs::write(&growing, b"x").unwrap();
        let g = growing.clone();
        let writer = std::thread::spawn(move || {
            for _ in 0..6 {
                std::thread::sleep(Duration::from_millis(100));
                use std::io::Write;
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(&g)
                    .unwrap()
                    .write_all(b"more")
                    .unwrap();
            }
        });
        let (stable, still) = settle(
            vec![done.clone(), growing.clone()],
            Duration::from_millis(400),
            Duration::from_millis(500),
        );
        writer.join().unwrap();
        assert_eq!(stable, vec![done]);
        assert_eq!(still, vec![growing.clone()]);
        let (stable, _) = settle(
            vec![growing.clone()],
            Duration::from_millis(200),
            Duration::from_secs(5),
        );
        assert_eq!(stable, vec![growing]);
    }
}
