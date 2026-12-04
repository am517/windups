//! Syncing Jack's archive to the database windup named in `[relationships] database`
//! (legacy `[archive] sync_target` is still read when that field is empty).
//! Records are sent in batches; each is marked synced only after its own acknowledgement.
//!
//! Handshake: the two windups are loosely coupled. Before records go out, the sender asks
//! `op: "hello"`. The receiver replies with its protocol version, schema version, supported
//! fields, and known reason codes. An older receiver that does not understand hello is treated
//! as an older peer: only the required core is sent (`file`, `entry`, `from`, and entry
//! `kind`, `title`, `year`, `lifecycle`, `resolution`). Optional fields are sent only when the
//! peer lists them; dropped optional fields are noted in the sync report. The receiver does
//! not refuse an unknown field or reason code. See `docs/sync_handshake.md`.
use crate::archive::Archive;
use windups::base::sync::SyncTarget;

/// Empty means Daniel's own folder / `daniel.sock` (see LAYOUT.md). A set path is used as given.
fn daniel_socket(a: &crate::archive::ArchiveCfg) -> std::path::PathBuf {
    if a.daniel_socket.trim().is_empty() {
        windups::base::layout::resolve(
            "daniel",
            &windups::base::layout::Probe::real("daniel", None),
        )
        .dir
        .join("daniel.sock")
    } else {
        windups::paths::expand(&a.daniel_socket)
    }
}

/// The database windup, if one is configured (`[relationships] database`, or the legacy
/// `[archive] sync_target`). `[store] enabled = false` also means none. The name is only a
/// label from config; the transport is how we talk to the catalog in this workspace.
/// `"none"` (any case) is an explicit opt-out, not a windup name.
pub fn database_name(
    rels: &windups::base::relationships::Relationships,
    a: &crate::archive::ArchiveCfg,
) -> String {
    let mut rels = rels.clone();
    windups::base::relationships::migrate_database(&mut rels, &a.sync_target);
    rels.database
}

fn is_none(s: &str) -> bool {
    s.trim().eq_ignore_ascii_case("none")
}

/// Explicit opt-out: `[relationships] database = "none"`, or a legacy
/// `[archive] sync_target = "none"` when no database name is set.
pub fn opted_out(
    rels: &windups::base::relationships::Relationships,
    a: &crate::archive::ArchiveCfg,
) -> bool {
    let name = database_name(rels, a);
    is_none(&name) || (name.is_empty() && is_none(&a.sync_target))
}

/// Short label for `jack status` (`daniel by library`, `none`, or the default-socket fallback).
pub fn status_target(
    a: &crate::archive::ArchiveCfg,
    store: &daniel::StoreCfg,
    rels: &windups::base::relationships::Relationships,
) -> String {
    if !store.enabled || opted_out(rels, a) {
        return "none".into();
    }
    let name = database_name(rels, a);
    if name.is_empty() {
        let sock = daniel_socket(a);
        if sock.exists() {
            format!("daniel by socket (default: {})", sock.display())
        } else {
            "none".into()
        }
    } else {
        format!(
            "{name} by {}",
            if a.sync_transport.is_empty() {
                "library"
            } else {
                &a.sync_transport
            }
        )
    }
}

fn socket_target(a: &crate::archive::ArchiveCfg) -> Box<dyn SyncTarget> {
    Box::new(windups::base::sync_socket::SocketTarget::new(
        daniel_socket(a),
        std::time::Duration::from_secs(a.socket_timeout_secs.max(1)),
        a.max_frame_bytes.max(1024),
    ))
}

/// What `connect` decided: a target to send to, an optional one-line notice when
/// falling back to Daniel's socket, and an optional hint when there is no target.
pub struct Connected<'a> {
    pub target: Option<Box<dyn SyncTarget + 'a>>,
    pub notice: Option<String>,
    pub hint: Option<String>,
}

impl Connected<'_> {
    fn none(hint: Option<String>) -> Self {
        Connected {
            target: None,
            notice: None,
            hint,
        }
    }
}

/// Hint added to "no sync target configured" when nothing is set and Daniel's socket is absent.
pub const UNSET_HINT: &str =
    "no sync target configured (start `daniel serve`, or set [relationships] database)";

pub fn connect<'a>(
    a: &crate::archive::ArchiveCfg,
    store: &'a daniel::StoreCfg,
    rels: &windups::base::relationships::Relationships,
) -> Result<Connected<'a>, String> {
    if !store.enabled || opted_out(rels, a) {
        return Ok(Connected::none(None));
    }
    let name = database_name(rels, a);
    if name.is_empty() {
        let sock = daniel_socket(a);
        if sock.exists() {
            let notice = format!(
                "using Daniel's socket at {} because no target is configured",
                sock.display()
            );
            return Ok(Connected {
                target: Some(socket_target(a)),
                notice: Some(notice),
                hint: None,
            });
        }
        return Ok(Connected::none(Some(UNSET_HINT.into())));
    }
    // A named target keeps the configured transport, including library + "daniel".
    match a.sync_transport.as_str() {
        "library" | "" => Ok(Connected {
            target: Some(Box::new(crate::to_daniel::ToDaniel::new(store))),
            notice: None,
            hint: None,
        }),
        "socket" => Ok(Connected {
            target: Some(socket_target(a)),
            notice: None,
            hint: None,
        }),
        t => Err(format!("sync_transport {t:?} (known: library, socket)")),
    }
}

/// What Daniel gets from a record: facts only (truths stay in jack.db).
fn facts_only(handoff: &str) -> String {
    crate::objective::json_for_database(handoff).unwrap_or_else(|_| handoff.to_string())
}

/// One line for the run report (and the `sync` command).
pub fn report(
    a: &Archive,
    target: Option<&mut (dyn SyncTarget + '_)>,
    batch: usize,
    refusal_cap: usize,
) -> String {
    windups::base::sync_records::report(
        a,
        crate::archive::DB_NAME,
        target,
        batch,
        &facts_only,
        refusal_cap,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use windups::base::sync::SendError;
    use windups::base::sync_records::SyncReport;

    fn sync(a: &Archive, t: &mut dyn SyncTarget, batch: usize) -> Result<SyncReport, String> {
        windups::base::sync_records::sync(a, t, batch, &facts_only)
    }
    use crate::archive::tests::{handoff, open_temp};
    use std::collections::BTreeMap;

    /// A target in a jar: keeps what it's sent by id, and can be made to sulk.
    #[derive(Default)]
    struct Jar {
        got: BTreeMap<String, String>,
        deliveries: usize,
        batches: usize,
        down: bool,
        refuse: Option<String>,
        fail_after: Option<usize>,
    }

    impl SyncTarget for Jar {
        fn send(&mut self, id: &str, rec: &str) -> Result<(), SendError> {
            if self.down || self.fail_after == Some(self.deliveries) {
                return Err(SendError::Unreachable("connection refused".into()));
            }
            if self.refuse.as_deref() == Some(id) {
                return Err(SendError::Rejected("no thanks".into()));
            }
            self.deliveries += 1;
            self.got.insert(id.into(), rec.into());
            Ok(())
        }
    }

    /// Acks a whole batch at once, with a result per record.
    #[derive(Default)]
    struct BatchJar(Jar);

    impl SyncTarget for BatchJar {
        fn send(&mut self, id: &str, rec: &str) -> Result<(), SendError> {
            self.0.send(id, rec)
        }
        fn send_batch(&mut self, recs: &[(&str, &str)]) -> Vec<Result<(), SendError>> {
            self.0.batches += 1;
            recs.iter().map(|(i, r)| self.0.send(i, r)).collect()
        }
    }

    #[test]
    fn ack_marks_synced_and_records_stay() {
        let d = tempfile::tempdir().unwrap();
        let a = open_temp(&d);
        let (id, _) = a.write(&handoff("A")).unwrap();
        a.write(&handoff("B")).unwrap();
        let mut t = Jar::default();
        let r = sync(&a, &mut t, 1).unwrap();
        assert_eq!((r.sent, r.unreachable), (2, None));
        assert!(a.synced_at(&id).unwrap().unwrap().is_some());
        assert_eq!(
            a.counts().unwrap(),
            (2, 0),
            "Jack keeps his records after syncing"
        );
        let h = windups::handoff::Handoff::read_json(t.got[&id].as_bytes()).unwrap();
        assert_eq!(h, handoff("A"), "the target gets handoff JSON v1");
    }

    #[test]
    fn failed_send_leaves_unsynced_and_retry_does_not_duplicate() {
        let d = tempfile::tempdir().unwrap();
        let a = open_temp(&d);
        for t in ["A", "B", "C"] {
            a.write(&handoff(t)).unwrap();
        }
        let mut t = Jar {
            fail_after: Some(1),
            ..Default::default()
        };
        let r = sync(&a, &mut t, 32).unwrap();
        assert_eq!(r.sent, 1);
        assert!(r.unreachable.is_some());
        assert_eq!(a.counts().unwrap(), (3, 2), "unacked records stay unsynced");
        t.fail_after = None;
        assert_eq!(sync(&a, &mut t, 32).unwrap().sent, 2);
        assert_eq!(sync(&a, &mut t, 32).unwrap().sent, 0, "nothing sent twice");
        assert_eq!((t.deliveries, t.got.len()), (3, 3));
        a.write(&handoff("A")).unwrap();
        assert_eq!(a.counts().unwrap(), (3, 0));
    }

    #[test]
    fn batch_acks_carry_a_result_per_record() {
        let d = tempfile::tempdir().unwrap();
        let a = open_temp(&d);
        let (bad, _) = a.write(&handoff("A")).unwrap();
        for t in ["B", "C", "D"] {
            a.write(&handoff(t)).unwrap();
        }
        let mut t = BatchJar(Jar {
            refuse: Some(bad.clone()),
            ..Default::default()
        });
        let r = sync(&a, &mut t, 2).unwrap();
        assert_eq!((r.sent, r.rejected, t.0.batches), (3, 1, 2));
        assert_eq!(r.refusals.len(), 1);
        assert_eq!(r.refusals[0].reason, "no thanks");
        assert!(
            r.refusals[0].file.ends_with("A.mkv"),
            "{}",
            r.refusals[0].file
        );
        assert_eq!(
            a.synced_at(&bad).unwrap(),
            Some(None),
            "the refused one waits"
        );
        assert_eq!(
            a.refusals().unwrap(),
            vec![(r.refusals[0].file.clone(), "no thanks".into())]
        );
        let line = report(&a, Some(&mut t), 2, 5);
        assert!(
            line.contains("target refused 1")
                && line.contains("refused:")
                && line.contains("no thanks"),
            "{line}"
        );
        let capped = windups::base::sync_records::format_refusals(&r.refusals, 0);
        assert!(
            capped.contains("refused:") && capped.contains("A.mkv"),
            "{capped}"
        );
    }

    #[test]
    fn no_target_keeps_everything() {
        let d = tempfile::tempdir().unwrap();
        let a = open_temp(&d);
        a.write(&handoff("A")).unwrap();
        let off = daniel::StoreCfg::default();
        let cfg = |t: &str, tr: &str| crate::archive::ArchiveCfg {
            sync_target: t.into(),
            sync_transport: tr.into(),
            ..Default::default()
        };
        let none = windups::base::relationships::Relationships::default();
        assert!(
            connect(&cfg("daniel", "library"), &off, &none)
                .unwrap()
                .target
                .is_none(),
            "[store] enabled = false"
        );
        assert!(
            connect(&cfg("none", ""), &off, &none)
                .unwrap()
                .target
                .is_none()
        );
        assert!(connect(&cfg("", ""), &off, &none).unwrap().target.is_none());
        let on = daniel::StoreCfg {
            enabled: true,
            ..Default::default()
        };
        assert!(
            connect(&cfg("daniel", "socket"), &on, &none)
                .unwrap()
                .target
                .is_some()
        );
        assert!(connect(&cfg("daniel", "smoke signals"), &on, &none).is_err());
        // a relationship name is enough; the old sync_target is only a fallback
        let named = windups::base::relationships::Relationships {
            database: "daniel".into(),
            ..Default::default()
        };
        assert!(
            connect(&cfg("", "library"), &on, &named)
                .unwrap()
                .target
                .is_some()
        );
        let line = report(&a, None, 32, 5);
        assert!(
            line.contains("1 record(s) in jack.db, 1 not yet synced"),
            "{line}"
        );
        let mut down = Jar {
            down: true,
            ..Default::default()
        };
        let line = report(&a, Some(&mut down), 32, 5);
        assert!(line.contains("target unreachable"), "{line}");
        assert_eq!(a.counts().unwrap(), (1, 1));
    }

    #[test]
    fn syncs_into_daniels_catalog_by_library_call() {
        let d = tempfile::tempdir().unwrap();
        let a = open_temp(&d);
        let media = d.path().join("Heat.1995.mkv");
        std::fs::write(&media, b"x").unwrap();
        let mut h = handoff("Heat");
        h.file = media;
        a.write(&h).unwrap();
        let store = daniel::StoreCfg {
            enabled: true,
            database: d.path().join("media.db").to_string_lossy().into_owned(),
            busy_timeout_secs: 1,
            ..Default::default()
        };
        let mut t = crate::to_daniel::ToDaniel::quiet(&store);
        assert_eq!(sync(&a, &mut t, 32).unwrap().sent, 1);
        let c = windups::db::open(&d.path().join("media.db")).unwrap();
        let n: i64 = c
            .query_row("SELECT count(*) FROM files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let gone = daniel::StoreCfg {
            database: d.path().to_string_lossy().into_owned(),
            ..store.clone()
        };
        a.write(&handoff("Other")).unwrap();
        let r = sync(&a, &mut crate::to_daniel::ToDaniel::quiet(&gone), 32).unwrap();
        assert!(r.unreachable.unwrap().starts_with("no database"));
        assert_eq!(a.counts().unwrap(), (2, 1));
    }

    #[test]
    fn syncs_into_daniels_catalog_over_the_socket_and_resends_safely() {
        let d = tempfile::tempdir().unwrap();
        let a = open_temp(&d);
        let media = d.path().join("Heat.1995.mkv");
        std::fs::write(&media, b"x").unwrap();
        let mut h = handoff("Heat");
        h.file = media;
        let (id, _) = a.write(&h).unwrap();
        let sock = d.path().join("daniel.sock");
        let l = daniel::serve::bind(&sock).unwrap();
        let db = d.path().join("media.db").to_string_lossy().into_owned();
        let server = std::thread::spawn(move || {
            let cfg = daniel::StoreCfg {
                enabled: true,
                database: db,
                busy_timeout_secs: 1,
                ..Default::default()
            };
            let mut s = daniel::Store::new(&cfg);
            s.config.walter.enabled = false;
            daniel::serve::serve(&l, &s, 1 << 20, Some(2)).unwrap();
        });
        let acfg = crate::archive::ArchiveCfg {
            sync_target: "daniel".into(),
            sync_transport: "socket".into(),
            daniel_socket: sock.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let on = daniel::StoreCfg {
            enabled: true,
            ..Default::default()
        };
        let mut t = connect(
            &acfg,
            &on,
            &windups::base::relationships::Relationships::default(),
        )
        .unwrap()
        .target
        .unwrap();
        assert_eq!(sync(&a, t.as_mut(), 32).unwrap().sent, 1);
        drop(t);
        // a resend of the same record (as after a lost ack) is acknowledged and adds nothing
        let rec = a.page(0, 1).unwrap().remove(0).handoff;
        let mut again = connect(
            &acfg,
            &on,
            &windups::base::relationships::Relationships::default(),
        )
        .unwrap()
        .target
        .unwrap();
        assert_eq!(again.send(&id, &rec), Ok(()));
        drop(again);
        server.join().unwrap();
        let c = windups::db::open(&d.path().join("media.db")).unwrap();
        let n: i64 = c
            .query_row("SELECT count(*) FROM files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(a.counts().unwrap(), (1, 0));
    }

    #[test]
    fn an_empty_name_uses_daniels_socket_when_it_is_there() {
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join("daniel.sock");
        std::fs::write(&sock, b"").unwrap();
        let acfg = crate::archive::ArchiveCfg {
            daniel_socket: sock.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let on = daniel::StoreCfg {
            enabled: true,
            ..Default::default()
        };
        let none = windups::base::relationships::Relationships::default();
        let c = connect(&acfg, &on, &none).unwrap();
        assert!(c.target.is_some(), "fallback to the socket");
        let notice = c.notice.expect("says so once");
        assert!(
            notice.contains("using Daniel's socket at")
                && notice.contains(&sock.display().to_string())
                && notice.contains("because no target is configured"),
            "{notice}"
        );
        assert!(c.hint.is_none());
        // library + a daniel name is unchanged, even when the socket exists
        let named = windups::base::relationships::Relationships {
            database: "daniel".into(),
            ..Default::default()
        };
        let lib = crate::archive::ArchiveCfg {
            sync_transport: "library".into(),
            daniel_socket: sock.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let c = connect(&lib, &on, &named).unwrap();
        assert!(c.target.is_some());
        assert!(c.notice.is_none(), "named library path is left as is");
    }

    #[test]
    fn none_opts_out_even_when_daniels_socket_exists() {
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join("daniel.sock");
        std::fs::write(&sock, b"").unwrap();
        let on = daniel::StoreCfg {
            enabled: true,
            ..Default::default()
        };
        let path = sock.to_string_lossy().into_owned();
        let none = windups::base::relationships::Relationships::default();
        let by_legacy = crate::archive::ArchiveCfg {
            sync_target: "none".into(),
            daniel_socket: path.clone(),
            ..Default::default()
        };
        let c = connect(&by_legacy, &on, &none).unwrap();
        assert!(c.target.is_none() && c.notice.is_none() && c.hint.is_none());
        let by_rel = windups::base::relationships::Relationships {
            database: "none".into(),
            ..Default::default()
        };
        let empty = crate::archive::ArchiveCfg {
            daniel_socket: path,
            ..Default::default()
        };
        let c = connect(&empty, &on, &by_rel).unwrap();
        assert!(c.target.is_none() && c.hint.is_none());
        assert!(opted_out(&by_rel, &empty));
    }

    #[test]
    fn no_socket_keeps_the_message_and_hints_how_to_sync() {
        let d = tempfile::tempdir().unwrap();
        let missing = d.path().join("no.sock");
        let acfg = crate::archive::ArchiveCfg {
            daniel_socket: missing.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let on = daniel::StoreCfg {
            enabled: true,
            ..Default::default()
        };
        let none = windups::base::relationships::Relationships::default();
        let c = connect(&acfg, &on, &none).unwrap();
        assert!(c.target.is_none());
        assert_eq!(c.hint.as_deref(), Some(UNSET_HINT));
        assert!(
            UNSET_HINT.contains("no sync target configured")
                && UNSET_HINT.contains("daniel serve")
                && UNSET_HINT.contains("[relationships] database"),
            "{UNSET_HINT}"
        );
    }
}
