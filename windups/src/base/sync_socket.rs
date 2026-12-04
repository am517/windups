//! A `SyncTarget` over a Unix domain socket using the `wire` protocol: one request per batch, one
//! result per record. Any receiver that speaks `wire` (Daniel today) can sit at the other end.
use super::sync::{SendError, SyncTarget};
use super::wire::{self, Rec, Request, Response};
use std::path::PathBuf;
use std::time::Duration;

pub struct SocketTarget {
    path: PathBuf,
    timeout: Duration,
    max_frame: usize,
    conn: Option<std::os::unix::net::UnixStream>,
}

impl SocketTarget {
    pub fn new(path: PathBuf, timeout: Duration, max_frame: usize) -> Self {
        Self {
            path,
            timeout,
            max_frame,
            conn: None,
        }
    }

    /// One request, one answer. If the connection drops (the receiver restarted, or a timeout),
    /// reconnect once and send the same request again. Daniel's writes are upserts, so a repeat
    /// does not duplicate a record.
    fn exchange(&mut self, req: &[u8]) -> Result<Response, String> {
        match self.exchange_once(req) {
            Ok(r) => Ok(r),
            Err(first) => {
                self.conn = None;
                self.exchange_once(req)
                    .map_err(|second| format!("{first}; retry after reconnect: {second}"))
            }
        }
    }

    fn exchange_once(&mut self, req: &[u8]) -> Result<Response, String> {
        if self.conn.is_none() {
            let s = std::os::unix::net::UnixStream::connect(&self.path)
                .map_err(|e| format!("{}: {e}", self.path.display()))?;
            s.set_read_timeout(Some(self.timeout))
                .map_err(|e| e.to_string())?;
            s.set_write_timeout(Some(self.timeout))
                .map_err(|e| e.to_string())?;
            self.conn = Some(s);
        }
        let s = self.conn.as_mut().ok_or("not connected")?;
        let r = wire::write_frame(s, req)
            .and_then(|_| wire::read_frame(s, self.max_frame))
            .map_err(|e| e.to_string());
        match r {
            Ok(Some(body)) => serde_json::from_slice(&body).map_err(|e| format!("bad answer: {e}")),
            Ok(None) => {
                self.conn = None;
                Err("the receiver hung up".into())
            }
            Err(e) => {
                self.conn = None;
                Err(e)
            }
        }
    }
}

impl SyncTarget for SocketTarget {
    fn hello(&mut self) -> Result<Option<super::handshake::Capabilities>, SendError> {
        let req = Request {
            v: wire::VERSION,
            op: "hello".into(),
            records: vec![],
        };
        let body = serde_json::to_vec(&req).map_err(|e| SendError::Unreachable(e.to_string()))?;
        match self.exchange(&body) {
            Ok(resp) => {
                if let Some(caps) = resp.hello {
                    return Ok(Some(caps));
                }
                // Older receiver: unsupported op, or bad request because hello has no records.
                Ok(None)
            }
            Err(e) => Err(SendError::Unreachable(e)),
        }
    }

    fn send(&mut self, id: &str, record: &str) -> Result<(), SendError> {
        self.send_batch(&[(id, record)])
            .pop()
            .unwrap_or(Err(SendError::Unreachable("no answer".into())))
    }

    fn send_batch(&mut self, recs: &[(&str, &str)]) -> Vec<Result<(), SendError>> {
        let all = |e: String| {
            recs.iter()
                .map(|_| Err(SendError::Unreachable(e.clone())))
                .collect()
        };
        let req = Request {
            v: wire::VERSION,
            op: "sync".into(),
            records: recs
                .iter()
                .map(|(i, r)| Rec {
                    id: (*i).into(),
                    record: (*r).into(),
                })
                .collect(),
        };
        let body = match serde_json::to_vec(&req) {
            Ok(b) => b,
            Err(e) => return all(e.to_string()),
        };
        drop(req);
        let resp = match self.exchange(&body) {
            Ok(r) => r,
            Err(e) => return all(e),
        };
        if let Some(e) = resp.error {
            return all(e);
        }
        // match answers by id, in order; anything unanswered counts as not acknowledged
        let mut it = resp.results.into_iter().peekable();
        recs.iter()
            .map(|(id, _)| match it.next_if(|o| o.id == *id) {
                Some(o) if o.ok => Ok(()),
                Some(o) => Err(SendError::Rejected(o.detail)),
                None => Err(SendError::Unreachable(format!("no answer for {id}"))),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn a_batch_round_trips_with_one_result_per_record() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("r.sock");
        let l = UnixListener::bind(&p).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut h = |recs: &[(&str, &str)]| {
                Ok(recs
                    .iter()
                    .map(|(i, _)| {
                        if *i == "bad" {
                            Err("no".to_string())
                        } else {
                            Ok("kept".into())
                        }
                    })
                    .collect())
            };
            wire::answer(&mut s, 1 << 20, &mut h).unwrap();
        });
        let mut t = SocketTarget::new(p.clone(), Duration::from_secs(5), 1 << 20);
        let r = t.send_batch(&[("a", "{}"), ("bad", "{}")]);
        assert_eq!(r, vec![Ok(()), Err(SendError::Rejected("no".into()))]);
        assert_eq!(t.send("c", "{}"), Ok(()), "the connection is reused");
        drop(t);
        server.join().unwrap();
        let mut gone = SocketTarget::new(p, Duration::from_secs(1), 1 << 20);
        assert!(matches!(
            gone.send("a", "{}"),
            Err(SendError::Unreachable(_))
        ));
    }

    fn one_response(s: &mut std::os::unix::net::UnixStream, resp: &wire::Response) {
        let body = serde_json::to_vec(resp).unwrap();
        let _ = wire::read_frame(s, 1 << 20);
        let _ = wire::write_frame(s, &body);
    }

    #[test]
    fn hello_timeout_is_unreachable_not_an_older_peer() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("slow.sock");
        let l = UnixListener::bind(&p).unwrap();
        l.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let mut held = Vec::new();
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while held.len() < 2 && std::time::Instant::now() < deadline {
                match l.accept() {
                    Ok((s, _)) => held.push(s),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        });
        let mut t = SocketTarget::new(p, Duration::from_millis(120), 1 << 20);
        match t.hello() {
            Err(SendError::Unreachable(_)) => {}
            other => panic!("expected unreachable, got {other:?}"),
        }
        drop(t);
        let _ = server.join();
    }

    #[test]
    fn a_restart_between_requests_reconnects_once() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("restart.sock");
        let l = UnixListener::bind(&p).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let hello = wire::Response {
                hello: Some(crate::base::handshake::local(16, vec![])),
                ..Default::default()
            };
            one_response(&mut s, &hello);
            drop(s);
            let (mut s, _) = l.accept().unwrap();
            let ok = wire::Response {
                results: vec![wire::Outcome {
                    id: "a".into(),
                    ok: true,
                    detail: String::new(),
                }],
                ..Default::default()
            };
            one_response(&mut s, &ok);
        });
        let mut t = SocketTarget::new(p, Duration::from_secs(2), 1 << 20);
        assert!(t.hello().unwrap().is_some());
        assert_eq!(t.send("a", "{}"), Ok(()));
        drop(t);
        server.join().unwrap();
    }

    #[test]
    fn hello_from_an_older_peer_is_no_handshake() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("old.sock");
        let l = UnixListener::bind(&p).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut h = |_recs: &[(&str, &str)]| Ok(vec![]);
            // No hello callback: same as an older receiver.
            wire::answer(&mut s, 1 << 20, &mut h).unwrap();
        });
        let mut t = SocketTarget::new(p, Duration::from_secs(5), 1 << 20);
        assert_eq!(t.hello().unwrap(), None);
        drop(t);
        server.join().unwrap();
    }

    #[test]
    fn hello_from_a_matching_peer_reports_capabilities() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("new.sock");
        let l = UnixListener::bind(&p).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut h = |_recs: &[(&str, &str)]| Ok(vec![]);
            let mut hello =
                || crate::base::handshake::local(16, vec!["year_mismatch".into(), "other".into()]);
            wire::answer_with_hello(&mut s, 1 << 20, &mut h, Some(&mut hello)).unwrap();
        });
        let mut t = SocketTarget::new(p, Duration::from_secs(5), 1 << 20);
        let caps = t.hello().unwrap().expect("matching peer answers hello");
        assert_eq!(caps.protocol, 1);
        assert_eq!(caps.schema, 16);
        assert!(
            caps.fields.iter().any(|f| f == "entry.*"),
            "{:?}",
            caps.fields
        );
        assert!(caps.reasons.iter().any(|r| r == "year_mismatch"));
        drop(t);
        server.join().unwrap();
    }
}
