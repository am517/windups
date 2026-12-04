//! Sends a windup's unsynced records to its sync target, a batch at a time, and marks each one
//! synced only after its own acknowledgement. The windup only shapes the body it sends.
//!
//! Before the first batch, the sender asks the target for a handshake ([`super::handshake`]).
//! If the target answers, optional fields it did not list are dropped and noted. If the target
//! does not understand hello, it is an older peer: only the required core is sent.
use super::records::{Records, now};
use super::sync::{SendError, SyncTarget};

/// One record the target refused, with enough to name it in a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub seq: i64,
    pub file: String,
    pub reason: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub sent: usize,
    pub rejected: usize,
    pub refusals: Vec<Refusal>,
    pub unreachable: Option<String>,
    /// Optional fields dropped because the peer did not advertise them (or did not handshake).
    pub dropped_fields: Vec<String>,
}

/// `refused: <file> - <reason>` lines, then a count of any not shown.
pub fn format_refusals(refusals: &[Refusal], cap: usize) -> String {
    let show = if cap == 0 {
        refusals.len()
    } else {
        cap.min(refusals.len())
    };
    let mut parts: Vec<String> = refusals
        .iter()
        .take(show)
        .map(|r| {
            let file = if r.file.is_empty() {
                "unknown file"
            } else {
                r.file.as_str()
            };
            format!("refused: {file} - {reason}", reason = r.reason)
        })
        .collect();
    let rest = refusals.len().saturating_sub(show);
    if rest > 0 {
        parts.push(format!("and {rest} more"));
    }
    parts.join("; ")
}

/// Sends every unsynced record, `batch` at a time. `body` turns a stored record into what the
/// target gets (for example, facts only). Unreachable stops the run; a refusal skips one record.
pub fn sync(
    records: &Records,
    target: &mut dyn SyncTarget,
    batch: usize,
    body: &dyn Fn(&str) -> String,
) -> Result<SyncReport, String> {
    let mut r = SyncReport::default();
    let peer = match target.hello() {
        Ok(caps) => caps,
        Err(SendError::Unreachable(e)) => {
            r.unreachable = Some(e);
            return Ok(r);
        }
        Err(SendError::Rejected(_)) => None,
    };
    let mut dropped = std::collections::BTreeSet::new();
    let mut after = 0;
    loop {
        let rows = records.unsynced(after, batch.max(1))?;
        let Some(last) = rows.last() else {
            r.dropped_fields = dropped.into_iter().collect();
            return Ok(r);
        };
        after = last.seq;
        let payloads: Vec<(String, String)> = rows
            .iter()
            .map(|u| {
                let shaped = body(&u.handoff);
                match super::handshake::trim(&shaped, peer.as_ref()) {
                    Ok((trimmed, drop)) => {
                        dropped.extend(drop);
                        (u.id.clone(), trimmed)
                    }
                    Err(_) => (u.id.clone(), shaped),
                }
            })
            .collect();
        let recs: Vec<(&str, &str)> = payloads
            .iter()
            .map(|(id, h)| (id.as_str(), h.as_str()))
            .collect();
        let results = target.send_batch(&recs);
        for (u, res) in rows
            .iter()
            .zip(results.into_iter().chain(std::iter::repeat_with(|| {
                Err(SendError::Unreachable("no answer for this record".into()))
            })))
        {
            match res {
                Ok(()) => {
                    records.mark_synced(u.seq, now())?;
                    r.sent += 1;
                }
                Err(SendError::Rejected(reason)) => {
                    records.mark_refusal(u.seq, &reason)?;
                    r.refusals.push(Refusal {
                        seq: u.seq,
                        file: u.file.clone(),
                        reason,
                    });
                    r.rejected += 1;
                }
                Err(SendError::Unreachable(e)) => {
                    r.unreachable = Some(e);
                    r.dropped_fields = dropped.into_iter().collect();
                    return Ok(r);
                }
            }
        }
    }
}

/// One line for a run report and the `sync` command, e.g.
/// `archive: 3 record(s) in jack.db, 0 not yet synced; synced 3`.
pub fn report(
    records: &Records,
    db_name: &str,
    target: Option<&mut (dyn SyncTarget + '_)>,
    batch: usize,
    body: &dyn Fn(&str) -> String,
    refusal_cap: usize,
) -> String {
    let synced = match target {
        None => Ok(None),
        Some(t) => sync(records, t, batch, body).map(Some),
    };
    let (all, left) = records.counts().unwrap_or((0, 0));
    let tail = match &synced {
        Err(e) => format!("sync failed ({e})"),
        Ok(None) => "no sync target configured".into(),
        Ok(Some(r)) => match &r.unreachable {
            Some(e) => format!("synced {}; target unreachable ({e})", r.sent),
            None if r.rejected > 0 => format!(
                "synced {}; target refused {}; {}",
                r.sent,
                r.rejected,
                format_refusals(&r.refusals, refusal_cap)
            ),
            None => format!("synced {}", r.sent),
        },
    };
    let tail = if let Ok(Some(r)) = &synced {
        if r.dropped_fields.is_empty() {
            tail
        } else {
            format!(
                "{tail}; dropped optional fields: {}",
                r.dropped_fields.join(", ")
            )
        }
    } else {
        tail
    };
    format!("archive: {all} record(s) in {db_name}, {left} not yet synced; {tail}")
}
