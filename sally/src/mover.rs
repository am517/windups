//! Moving one file without ever overwriting: a rename on the same disk, or a copy (refusing an
//! existing target) and then removing the original when the target is on another disk.
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::Path;

/// How a file got to its new place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How {
    /// Renamed on the same disk.
    Renamed,
    /// Copied to another disk and the original removed.
    Copied,
    /// Copied to another disk, but the original could not be removed (the reason).
    CopiedKeptOriginal(String),
}

/// The refusal when something is already at the target.
pub fn refusal(to: &Path) -> String {
    format!("refusing to overwrite {}", to.display())
}

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Moves `from` to `to`, making folders as needed. Never overwrites: an existing target is an
/// error and nothing is changed.
pub fn move_file(from: &Path, to: &Path) -> Result<How, String> {
    if exists(to) {
        return Err(refusal(to));
    }
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("could not make {}: {e}", dir.display()))?;
    }
    match fs::rename(from, to) {
        Ok(()) => Ok(How::Renamed),
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices || e.raw_os_error() == Some(18) => {
            copy_then_remove(from, to)
        }
        Err(e) => Err(format!("could not move it: {e}")),
    }
}

fn copy_then_remove(from: &Path, to: &Path) -> Result<How, String> {
    let copied = (|| -> io::Result<()> {
        let mut src = File::open(from)?;
        let meta = src.metadata()?;
        // create_new: the copy itself refuses a target that appeared meanwhile.
        let mut dst = OpenOptions::new().write(true).create_new(true).open(to)?;
        io::copy(&mut src, &mut dst)?;
        dst.sync_all()?;
        if let Ok(m) = meta.modified() {
            let _ = dst.set_modified(m);
        }
        if dst.metadata()?.len() != meta.len() {
            return Err(io::Error::other("the copy's size does not match"));
        }
        Ok(())
    })();
    if let Err(e) = copied {
        if e.kind() == io::ErrorKind::AlreadyExists {
            return Err(refusal(to));
        }
        let _ = fs::remove_file(to);
        return Err(format!("could not copy it to the other disk: {e}"));
    }
    match fs::remove_file(from) {
        Ok(()) => Ok(How::Copied),
        Err(e) => Ok(How::CopiedKeptOriginal(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_but_never_overwrites() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a.mp4");
        let b = d.path().join("x/y/b.mp4");
        fs::write(&a, b"one").unwrap();
        assert_eq!(move_file(&a, &b).unwrap(), How::Renamed);
        assert!(!a.exists() && fs::read(&b).unwrap() == b"one");
        fs::write(&a, b"two").unwrap();
        assert_eq!(move_file(&a, &b).unwrap_err(), refusal(&b));
        assert_eq!(
            fs::read(&b).unwrap(),
            b"one",
            "the existing file is untouched"
        );
        assert!(a.exists(), "and the source stays");
    }

    #[test]
    fn the_copy_path_refuses_and_copies() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a");
        let b = d.path().join("b");
        fs::write(&a, b"data").unwrap();
        assert_eq!(copy_then_remove(&a, &b).unwrap(), How::Copied);
        assert!(!a.exists());
        fs::write(&a, b"new").unwrap();
        assert_eq!(copy_then_remove(&a, &b).unwrap_err(), refusal(&b));
        assert_eq!(fs::read(&b).unwrap(), b"data");
    }
}
