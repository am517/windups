//! Daniel's routing rules, all in one place. On every entry update Daniel decides who acts next
//! by creating tasks; Walter runs the ones whose blockers are done. The rules ([`plan`]) are pure;
//! [`route`] applies them: at most one open task per windup per entry (an open one is reused),
//! a later step waits on an earlier one through `blocked_by`, and `caused_by` chains are bounded
//! so routing cannot loop.
use crate::tasks::{self, NewTask};
use rusqlite::{Connection, params};

/// The catalog tasks name for an entry: a row of media.db's `files`.
pub const ENTRY: &str = "files";

/// What just happened to an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Update<'a> {
    /// Suzan registered a new file.
    Registered,
    /// A windup finished its task on the entry (`ok` false when it failed).
    Finished {
        /// Who finished.
        windup: &'a str,
        /// Whether it succeeded.
        ok: bool,
    },
}

/// What Daniel knows about the entry when he routes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Known {
    /// The entry is identified well enough to tag (see [`crate::entries::RESOLVED`]).
    pub resolved: bool,
}

/// One task the rules call for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Who acts.
    pub windup: &'static str,
    /// The kind of work.
    pub kind: &'static str,
    /// What to do, in words.
    pub action: &'static str,
    /// The index of an earlier step in the same plan that must finish first.
    pub after: Option<usize>,
}

const fn step(windup: &'static str, kind: &'static str, action: &'static str) -> Step {
    Step {
        windup,
        kind,
        action,
        after: None,
    }
}

/// The rules: the steps an update calls for, in order.
///
/// - A new file: Sally moves it to its fallback place, then Jack identifies it.
/// - Jack identified it well: Lauren writes the tags, then Sally sorts it (Lauren first, so
///   Sally never moves a file being written).
/// - Jack's information is weak: Sally sorts as best she can; better information later (Jack
///   finishing again) routes again.
/// - Anything else: nothing more.
pub fn plan(update: &Update, known: Known) -> Vec<Step> {
    match update {
        Update::Registered => vec![
            step(
                "sally",
                "intake",
                "move the new file to its fallback place until it is identified",
            ),
            Step {
                after: Some(0),
                ..step(
                    "jack",
                    "identify",
                    "identify the file and send what you find to Daniel",
                )
            },
        ],
        Update::Finished {
            windup: "jack",
            ok: true,
        } if known.resolved => vec![
            step("lauren", "tag", "write Daniel's tags into the file"),
            Step {
                after: Some(0),
                ..step("sally", "sort", "sort the file by your rules")
            },
        ],
        Update::Finished {
            windup: "jack",
            ok: true,
        } => {
            vec![step(
                "sally",
                "sort",
                "sort the file as best you can with what is known",
            )]
        }
        _ => Vec::new(),
    }
}

/// Applies [`plan`] for the entry `file_id` and returns the task ids (new or reused), in plan
/// order. Refuses (`loop_guard`) when `caused_by` already heads a chain of `max_chain` tasks.
pub fn route(
    c: &Connection,
    file_id: i64,
    update: &Update,
    known: Known,
    caused_by: Option<i64>,
    max_chain: usize,
) -> Result<Vec<i64>, String> {
    let steps = plan(update, known);
    if steps.is_empty() {
        return Ok(Vec::new());
    }
    if let Some(cause) = caused_by {
        let depth = tasks::depth(c, cause)?;
        if depth >= max_chain {
            return Err(format!(
                "loop_guard: task {cause} ends a chain of {depth} tasks (the limit is {max_chain}); no new tasks for entry {file_id}"
            ));
        }
    }
    let mut ids: Vec<i64> = Vec::with_capacity(steps.len());
    for s in &steps {
        let blocked_by = s.after.and_then(|i| ids.get(i).copied());
        let id = match tasks::open_for(c, s.windup, ENTRY, file_id)? {
            Some(open) => {
                if let Some(b) = blocked_by {
                    c.execute(
                        "UPDATE tasks SET blocked_by = ?1 WHERE id = ?2 AND blocked_by IS NULL AND claimed_at IS NULL",
                        params![b, open],
                    )
                    .map_err(|e| e.to_string())?;
                }
                open
            }
            None => tasks::queue(
                c,
                &NewTask {
                    kind: s.kind,
                    assigned_to: s.windup,
                    action: s.action,
                    catalog: Some(ENTRY),
                    record_id: Some(file_id),
                    dry_run: false,
                    source: "daniel",
                    blocked_by,
                    caused_by,
                },
            )?,
        };
        ids.push(id);
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> (tempfile::TempDir, Connection) {
        let d = tempfile::tempdir().unwrap();
        let c = tasks::open(&d.path().join("tasks.db")).unwrap();
        (d, c)
    }

    fn who(c: &Connection, id: i64) -> (String, String, Option<i64>) {
        c.query_row(
            "SELECT assigned_to, kind, blocked_by FROM tasks WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    }

    #[test]
    fn a_new_file_goes_to_sally_then_jack() {
        let (_d, c) = db();
        let ids = route(&c, 5, &Update::Registered, Known::default(), None, 8).unwrap();
        assert_eq!(who(&c, ids[0]), ("sally".into(), "intake".into(), None));
        assert_eq!(
            who(&c, ids[1]),
            ("jack".into(), "identify".into(), Some(ids[0]))
        );
        let ready: Vec<i64> = tasks::ready(&c, 10).unwrap().iter().map(|t| t.id).collect();
        assert_eq!(ready, vec![ids[0]], "Jack waits for Sally");
        let again = route(&c, 5, &Update::Registered, Known::default(), None, 8).unwrap();
        assert_eq!(again, ids, "one open task per windup per entry");
    }

    #[test]
    fn good_metadata_tags_before_sorting_and_weak_metadata_just_sorts() {
        let (_d, c) = db();
        let jack = Update::Finished {
            windup: "jack",
            ok: true,
        };
        let ids = route(&c, 1, &jack, Known { resolved: true }, None, 8).unwrap();
        assert_eq!(who(&c, ids[0]).0, "lauren");
        assert_eq!(
            who(&c, ids[1]),
            ("sally".into(), "sort".into(), Some(ids[0]))
        );
        let weak = route(&c, 2, &jack, Known { resolved: false }, None, 8).unwrap();
        assert_eq!(weak.len(), 1);
        assert_eq!(who(&c, weak[0]), ("sally".into(), "sort".into(), None));
        assert!(
            plan(
                &Update::Finished {
                    windup: "jack",
                    ok: false
                },
                Known::default()
            )
            .is_empty()
        );
        assert!(
            plan(
                &Update::Finished {
                    windup: "sally",
                    ok: true
                },
                Known { resolved: true }
            )
            .is_empty()
        );
    }

    #[test]
    fn long_cause_chains_stop_routing() {
        let (_d, c) = db();
        let first = route(&c, 1, &Update::Registered, Known::default(), None, 8).unwrap()[0];
        let mut cause = first;
        for n in 2..=3 {
            tasks::settle(&c, cause).unwrap();
            let jack = Update::Finished {
                windup: "jack",
                ok: true,
            };
            match route(&c, n, &jack, Known::default(), Some(cause), 3) {
                Ok(ids) => cause = ids[0],
                Err(e) => panic!("{e}"),
            }
        }
        tasks::settle(&c, cause).unwrap();
        let jack = Update::Finished {
            windup: "jack",
            ok: true,
        };
        let e = route(&c, 9, &jack, Known::default(), Some(cause), 3).unwrap_err();
        assert!(e.starts_with("loop_guard"), "{e}");
    }
}
