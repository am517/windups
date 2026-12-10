//! The exiftool front end: find the program, and write one file's tags (and cover art) in a
//! single call. exiftool is run as a separate program, never linked; nothing goes over a network.
use crate::plan::Tag;
use std::path::Path;
use std::process::{Command, Stdio};

/// What to say when exiftool is not there (with E_TOOL_MISSING).
pub fn missing_message(path: &str) -> String {
    format!(
        "I can't write tags: exiftool was not found ({path}). Install it (macOS: brew install exiftool; Debian/Ubuntu: apt install libimage-exiftool-perl), or set [exiftool] path in my config."
    )
}

/// Checks that exiftool runs; returns its version.
pub fn find(path: &str) -> Result<String, String> {
    let o = Command::new(path)
        .arg("-ver")
        .stdin(Stdio::null())
        .output()
        .map_err(|_| missing_message(path))?;
    if !o.status.success() {
        return Err(missing_message(path));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// The exiftool group that takes cover art, for a file type that has one.
const COVER: &str = "ItemList:CoverArt";

/// Writes `tags` (and `art`, an image file, when given) into `file` in one exiftool call.
/// On failure returns exiftool's own first error line.
pub fn write(
    tool: &str,
    file: &Path,
    tags: &[Tag],
    art: Option<&Path>,
    keep_original: bool,
) -> Result<(), String> {
    let mut cmd = Command::new(tool);
    if !keep_original {
        cmd.arg("-overwrite_original");
    }
    cmd.args(["-q", "-q"]);
    for t in tags {
        cmd.arg(t.arg());
    }
    if let Some(a) = art {
        cmd.arg(format!("-{COVER}<={}", a.display()));
    }
    cmd.arg(file).stdin(Stdio::null());
    let o = cmd
        .output()
        .map_err(|e| format!("exiftool did not start: {e}"))?;
    if o.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&o.stderr);
    let first = text
        .lines()
        .find(|l| l.starts_with("Error"))
        .or_else(|| text.lines().next())
        .unwrap_or("no message")
        .trim();
    Err(format!("exiftool said: {first}"))
}
