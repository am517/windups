//! Advisory lock files. A windup that writes into or moves a media file holds
//! `.<name>.windups-lock` beside it for the duration, so Lauren never writes a file Sally is
//! moving and Sally never moves a file Lauren is writing. Hidden names, so intake ignores them.
//! A lock older than its stale age (a crashed holder) is taken over.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// A held lock; dropping it removes the lock file.
#[derive(Debug)]
pub struct Lock {
    path: PathBuf,
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The lock file for `file`.
pub fn lock_path(file: &Path) -> PathBuf {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    file.with_file_name(format!(".{name}.windups-lock"))
}

fn stale(p: &Path, age: Duration) -> bool {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|d| d > age)
}

/// Takes the lock on `file` for `who`, waiting up to `wait` for another holder to finish.
pub fn acquire(
    file: &Path,
    who: &str,
    wait: Duration,
    stale_after: Duration,
) -> Result<Lock, String> {
    let path = lock_path(file);
    let start = Instant::now();
    loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                let _ = writeln!(f, "{who} {}", std::process::id());
                return Ok(Lock { path });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if stale(&path, stale_after) {
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
                if start.elapsed() >= wait {
                    let holder = std::fs::read_to_string(&path).unwrap_or_default();
                    let holder = holder.split_whitespace().next().unwrap_or("another windup");
                    return Err(format!(
                        "{} is busy ({holder} holds its lock); try again later",
                        file.display()
                    ));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_holder_at_a_time_and_stale_locks_are_taken_over() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a.mp4");
        std::fs::write(&f, b"x").unwrap();
        let held = acquire(&f, "lauren", Duration::ZERO, Duration::from_secs(60)).unwrap();
        let e = acquire(
            &f,
            "sally",
            Duration::from_millis(150),
            Duration::from_secs(60),
        )
        .unwrap_err();
        assert!(e.contains("lauren holds its lock"), "{e}");
        drop(held);
        assert!(!lock_path(&f).exists());
        let _again = acquire(&f, "sally", Duration::ZERO, Duration::from_secs(60)).unwrap();
        let taken = acquire(&f, "lauren", Duration::ZERO, Duration::ZERO);
        assert!(taken.is_ok(), "a lock past its stale age is taken over");
    }
}
