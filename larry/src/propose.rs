//! Proposals: "these two files may be the same" hints, stored in Larry's own `proposals` table.
//! A proposal is never a merge (PROFILE `never`): the user or a judging windup decides.
use rusqlite::{Connection, params};

/// Relations a proposal can carry.
pub const POSSIBLE_SAME: &str = "possible_same";
pub const NEAR_DUP: &str = "near_dup";
pub const CLIP_OF: &str = "clip_of";

/// One proposal to store.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub a_file: i64,
    pub b_file: i64,
    pub relation: String,
    pub score: f64,
    pub offset_ms: Option<i64>,
    pub length_ms: Option<i64>,
    pub evidence: String,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Stores a proposal (pair order normalised so a < b). Returns true if it is new.
pub fn propose(c: &Connection, p: &Proposal) -> Result<bool, String> {
    let (a, b) = (p.a_file.min(p.b_file), p.a_file.max(p.b_file));
    if a == b {
        return Ok(false);
    }
    let n = c
        .execute(
            "INSERT INTO proposals(a_file, b_file, relation, score, offset_ms, length_ms, evidence, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(a_file, b_file, relation) DO UPDATE SET score = excluded.score, evidence = excluded.evidence,
               offset_ms = excluded.offset_ms, length_ms = excluded.length_ms",
            params![a, b, p.relation, p.score, p.offset_ms, p.length_ms, p.evidence, now()],
        )
        .map_err(|e| format!("proposals insert: {e}"))?;
    Ok(n > 0 && c.changes() > 0)
}

/// One stored proposal as listed: (a path, b path, relation, score, evidence).
pub type ListedProposal = (String, String, String, f64, String);

/// All proposals, oldest first.
pub fn list(c: &Connection) -> Result<Vec<ListedProposal>, String> {
    let mut st = c
        .prepare(
            "SELECT fa.path, fb.path, p.relation, p.score, p.evidence FROM proposals p
             JOIN files fa ON fa.id = p.a_file JOIN files fb ON fb.id = p.b_file ORDER BY p.id",
        )
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}
