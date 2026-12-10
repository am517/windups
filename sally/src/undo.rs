//! The undo log: one JSON line per move (`op: move`), and one per reversal (`op: undo`, with
//! `of` naming the run it reverses). A run is every move of one `sally --apply`.
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

/// One line of the log.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Line {
    /// Log format version.
    pub v: u32,
    /// `move` or `undo`.
    pub op: String,
    /// The run this line belongs to.
    pub run: String,
    /// For `undo`: the run being reversed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
    /// Unix seconds.
    pub at: u64,
    /// Daniel's files.id.
    pub file_id: i64,
    /// Where the file was.
    pub from: PathBuf,
    /// Where it went.
    pub to: PathBuf,
}

/// Unix seconds now.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A new run id: the time and process id (unique enough for one person's log).
pub fn new_run() -> String {
    format!("{}-{}", now(), std::process::id())
}

/// Appends one line (making the log's folder if needed).
pub fn append(log: &Path, line: &Line) -> Result<(), String> {
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .map_err(|e| format!("{}: {e}", log.display()))?;
    let text = serde_json::to_string(line).map_err(|e| e.to_string())?;
    writeln!(f, "{text}").map_err(|e| format!("{}: {e}", log.display()))
}

/// Every line of the log (a missing log is empty; an unreadable line is an error).
pub fn read(log: &Path) -> Result<Vec<Line>, String> {
    let text = match std::fs::read_to_string(log) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", log.display())),
    };
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(i, l)| {
            serde_json::from_str(l).map_err(|e| format!("{} line {}: {e}", log.display(), i + 1))
        })
        .collect()
}

/// The newest run with moves that has not been undone yet.
pub fn last_open_run(lines: &[Line]) -> Option<String> {
    lines
        .iter()
        .rev()
        .filter(|l| l.op == "move")
        .map(|l| l.run.clone())
        .find(|run| !undone(lines, run))
}

/// True when `run` was already reversed.
pub fn undone(lines: &[Line], run: &str) -> bool {
    lines
        .iter()
        .any(|l| l.op == "undo" && l.of.as_deref() == Some(run))
}

/// The moves of `run`, newest first (the order to reverse them).
pub fn moves_of<'a>(lines: &'a [Line], run: &str) -> Vec<&'a Line> {
    lines
        .iter()
        .rev()
        .filter(|l| l.op == "move" && l.run == run)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mv(run: &str, id: i64) -> Line {
        Line {
            v: 1,
            op: "move".into(),
            run: run.into(),
            of: None,
            at: 1,
            file_id: id,
            from: "/a".into(),
            to: "/b".into(),
        }
    }

    #[test]
    fn the_last_open_run_skips_undone_ones() {
        let d = tempfile::tempdir().unwrap();
        let log = d.path().join("sub/undo.jsonl");
        for l in [mv("r1", 1), mv("r2", 2), mv("r2", 3)] {
            append(&log, &l).unwrap();
        }
        let lines = read(&log).unwrap();
        assert_eq!(last_open_run(&lines).as_deref(), Some("r2"));
        assert_eq!(
            moves_of(&lines, "r2")
                .iter()
                .map(|l| l.file_id)
                .collect::<Vec<_>>(),
            vec![3, 2]
        );
        let mut u = mv("u1", 3);
        u.op = "undo".into();
        u.of = Some("r2".into());
        append(&log, &u).unwrap();
        assert_eq!(last_open_run(&read(&log).unwrap()).as_deref(), Some("r1"));
        assert!(read(&d.path().join("none.jsonl")).unwrap().is_empty());
    }
}
