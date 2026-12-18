//! Wire tests for the admin audit RPCs. Each test binds a private socket and answers one
//! newline-delimited JSON request. It then checks what the client sent and what it made of the
//! reply.

use super::*;
use std::os::unix::net::UnixListener;

/// One fake daemon connection. The server answers a single request and hands that request back
/// to the test, so the test can check both sides of the wire.
struct FakeDaemon {
    socket: PathBuf,
    server: Option<std::thread::JoinHandle<Value>>,
}

impl FakeDaemon {
    fn start(reply: impl FnOnce(&Value) -> String + Send + 'static) -> Self {
        let dir = std::env::temp_dir().join(format!("triage-audit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            // A client that errors before writing closes the connection. That is not a server bug.
            let _ = reader.read_line(&mut line);
            let request: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            let reply = reply(&request);
            let mut writer = stream;
            let _ = writer.write_all(reply.as_bytes());
            let _ = writer.write_all(b"\n");
            request
        });
        Self { socket, server: Some(server) }
    }

    fn socket(&self) -> &Path {
        &self.socket
    }

    /// Wait for the server, clean up the socket directory, and return the request it read.
    fn request(mut self) -> Value {
        let request = self.server.take().unwrap().join().unwrap();
        let _ = std::fs::remove_dir_all(self.socket.parent().unwrap());
        request
    }
}

impl Drop for FakeDaemon {
    fn drop(&mut self) {
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
        let _ = std::fs::remove_dir_all(self.socket.parent().unwrap());
    }
}

/// The daemon's reply to `request`, echoing its id.
fn reply(request: &Value, result: Value) -> String {
    json!({"jsonrpc": "2.0", "id": request["id"], "result": result}).to_string()
}

/// The daemon's error reply to `request`.
fn error_reply(request: &Value, code: i64, message: &str) -> String {
    json!({"jsonrpc": "2.0", "id": request["id"], "error": {"code": code, "message": message}})
        .to_string()
}

fn pool(name: &str, stale: bool, sessions: Value) -> Value {
    json!({"name": name, "stale": stale, "sessions": sessions})
}

#[test]
fn inventory_needs_boot_and_audit_protocol() {
    let daemon = FakeDaemon::start(|request| {
        reply(
            request,
            json!({
                "boot": "boot-1",
                "audit_protocol": 1,
                "pools": [
                    pool("triage", false, json!([{"id": "s1"}])),
                    pool("other", true, json!([{"id": "s2"}])),
                ],
            }),
        )
    });
    let (boot, rows) = admin_inventory(daemon.socket()).unwrap();
    let request = daemon.request();
    assert_eq!(request["method"], "_ompsdk/status");
    assert_eq!(request["params"], Value::Null);
    assert_eq!(boot, "boot-1");
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].sid.as_str(), rows[0].pool.as_str(), rows[0].stale), ("s1", "triage", false));
    assert_eq!((rows[1].sid.as_str(), rows[1].pool.as_str(), rows[1].stale), ("s2", "other", true));
}

#[test]
fn legacy_status_is_unsupported_not_empty() {
    // A held-only reply from an older hub has pools but neither boot nor a protocol marker.
    let daemon = FakeDaemon::start(|request| {
        reply(request, json!({"pools": [pool("triage", false, json!([{"id": "s1"}]))]}))
    });
    assert!(admin_inventory(daemon.socket()).is_err());
    daemon.request();
}

#[test]
fn inventory_refuses_a_malformed_pool_or_session() {
    let cases = [
        json!({"boot": "b", "audit_protocol": 1, "pools": "nope"}),
        json!({"boot": "b", "audit_protocol": 1, "pools": [{"sessions": []}]}),
        json!({"boot": "b", "audit_protocol": 1, "pools": [{"name": "", "sessions": []}]}),
        json!({"boot": "b", "audit_protocol": 1, "pools": [{"name": "triage"}]}),
        json!({"boot": "b", "audit_protocol": 1, "pools": [{"name": "triage", "sessions": [{}]}]}),
        json!({"boot": "b", "audit_protocol": 1, "pools": [{"name": "triage", "sessions": [{"id": ""}]}]}),
        json!({"boot": "", "audit_protocol": 1, "pools": []}),
    ];
    for status in cases {
        let daemon = FakeDaemon::start(move |request| reply(request, status));
        assert!(admin_inventory(daemon.socket()).is_err());
        daemon.request();
    }
}

#[test]
fn audit_scan_sends_the_probe_and_parses_a_grant() {
    let daemon = FakeDaemon::start(|request| {
        reply(
            request,
            json!({
                "boot": "boot-2",
                "audit_protocol": 1,
                "pools": [pool("triage", false, json!([{
                    "id": "s1",
                    "audit_token": "tok-1",
                    "incarnation": "inc-7",
                    "promptId": "p-3",
                    "revision": 42,
                    "quiet_s": 86400,
                }]))],
            }),
        )
    });
    let rows = admin_audit_sessions(daemon.socket()).unwrap();
    let request = daemon.request();
    assert_eq!(request["method"], "_ompsdk/status");
    assert_eq!(request["params"], json!({"audit": true}));
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.sid, "s1");
    assert_eq!(row.boot, "boot-2");
    assert_eq!(row.token.as_deref(), Some("tok-1"));
    assert_eq!(row.incarnation.as_deref(), Some("inc-7"));
    assert_eq!(row.prompt_id.as_deref(), Some("p-3"));
    assert_eq!(row.revision, Some(42));
    assert_eq!(row.quiet_s, Some(86400));
}

#[test]
fn audit_scan_refuses_an_incomplete_grant() {
    // A token without the identity it binds cannot authorize a cut.
    let grants = [
        json!({"id": "s1", "audit_token": "tok", "incarnation": "inc", "promptId": "p", "revision": 1}),
        json!({"id": "s1", "audit_token": "tok", "incarnation": "inc", "promptId": "", "revision": 1, "quiet_s": 86400}),
        json!({"id": "s1", "audit_token": "", "incarnation": "inc", "promptId": "p", "revision": 1, "quiet_s": 86400}),
        json!({"id": "s1", "audit_token": "tok", "incarnation": "inc", "promptId": "p", "revision": 1, "quiet_s": 86399}),
    ];
    for grant in grants {
        let daemon = FakeDaemon::start(move |request| {
            reply(
                request,
                json!({"boot": "b", "audit_protocol": 1, "pools": [pool("triage", false, json!([grant.clone()]))]}),
            )
        });
        assert!(admin_audit_sessions(daemon.socket()).is_err());
        daemon.request();
    }
}

#[test]
fn audit_scan_refuses_an_unsupported_hub() {
    let daemon = FakeDaemon::start(|request| {
        reply(request, json!({"boot": "b", "audit_protocol": 2, "pools": []}))
    });
    assert!(admin_audit_sessions(daemon.socket()).is_err());
    daemon.request();
}

#[test]
fn held_unions_current_and_stale_triage_rows() {
    // An ordinary owner status is enough for a held answer. This one has neither boot nor a
    // protocol marker.
    let status = json!({
        "pools": [
            pool("triage", false, json!([{"id": "s1"}])),
            pool("triage", true, json!([{"id": "s2"}])),
            pool("other", false, json!([{"id": "s3"}])),
        ],
    });
    let held = held_ids(&status).unwrap();
    assert_eq!(held, HashSet::from(["s1".to_owned(), "s2".to_owned()]));
}

#[test]
fn held_refuses_a_malformed_inventory() {
    let cases = [
        json!({}),
        json!({"pools": [{"sessions": []}]}),
        json!({"pools": [{"name": "triage"}]}),
        json!({"pools": [{"name": "triage", "sessions": [{}]}]}),
        json!({"pools": [{"name": "triage", "sessions": [{"id": ""}]}]}),
        // A malformed non-triage pool still fails, because every row must describe itself.
        json!({"pools": [{"name": "triage", "sessions": []}, {"sessions": [{"id": "s1"}]}]}),
    ];
    for status in cases {
        assert!(held_ids(&status).is_err(), "{status}");
    }
}

#[test]
fn retire_sends_exact_params_and_parses_the_cut() {
    let daemon = FakeDaemon::start(|request| {
        reply(
            request,
            json!({
                "outcome": "retired",
                "pool": "triage",
                "sessionId": "s1",
                "promptId": "p-1",
                "cutId": "cut-1",
                "incarnation": "inc-7",
                "revision": 43,
                "transcript": "/tmp/transcript.jsonl",
                "cutAt": "2026-12-16T03:17:00Z",
            }),
        )
    });
    let cut = admin_retire_stalled(daemon.socket(), "triage", "s1", "tok-1", "cut-1", false).unwrap();
    let request = daemon.request();
    assert_eq!(request["method"], "_ompsdk/retireStalled");
    assert_eq!(
        request["params"],
        json!({"pool": "triage", "sessionId": "s1", "token": "tok-1", "cutId": "cut-1", "dryRun": false})
    );
    assert_eq!(cut.outcome, "retired");
    assert_eq!(cut.sid, "s1");
    assert_eq!(cut.prompt_id.as_deref(), Some("p-1"));
    assert_eq!(cut.cut_id, "cut-1");
    assert_eq!(cut.incarnation.as_deref(), Some("inc-7"));
    assert_eq!(cut.revision, Some(43));
    assert_eq!(cut.transcript.as_deref(), Some("/tmp/transcript.jsonl"));
    assert_eq!(cut.cut_at.as_deref(), Some("2026-12-16T03:17:00Z"));
}

#[test]
fn dry_run_sets_the_flag_and_never_retires() {
    let daemon = FakeDaemon::start(|request| {
        reply(request, json!({"outcome": "eligible", "sessionId": "s1", "cutId": "cut-1"}))
    });
    let cut = admin_retire_stalled(daemon.socket(), "triage", "s1", "tok-1", "cut-1", true).unwrap();
    let request = daemon.request();
    assert_eq!(request["params"]["dryRun"], true);
    assert_eq!(cut.outcome, "eligible");
}

#[test]
fn retire_keeps_a_stale_token_refusal() {
    let daemon = FakeDaemon::start(|request| {
        reply(request, json!({"outcome": "refused", "sessionId": "s1", "cutId": "cut-1", "reason": "stale_token"}))
    });
    let cut = admin_retire_stalled(daemon.socket(), "triage", "s1", "tok-old", "cut-1", false).unwrap();
    daemon.request();
    assert_eq!(cut.outcome, "refused");
    assert_eq!(cut.reason.as_deref(), Some("stale_token"));
}

#[test]
fn retire_surfaces_the_daemon_error() {
    let daemon = FakeDaemon::start(|request| error_reply(request, -32602, "no such session"));
    let Err(error) = admin_retire_stalled(daemon.socket(), "triage", "s1", "tok", "cut-1", false) else { panic!("expected refusal") };
    daemon.request();
    assert!(error.contains("no such session"), "{error}");
}

#[test]
fn admin_rpc_rejects_a_wrong_id_or_protocol() {
    let replies = [
        json!({"jsonrpc": "2.0", "id": 2, "result": {}}).to_string(),
        json!({"jsonrpc": "1.0", "id": 1, "result": {}}).to_string(),
        json!({"jsonrpc": "2.0", "id": 1}).to_string(),
    ];
    for reply in replies {
        let daemon = FakeDaemon::start(move |_| reply);
        assert!(admin_rpc(daemon.socket(), "_ompsdk/status", Value::Null).is_err());
        daemon.request();
    }
}

#[test]
fn admin_rpc_rejects_an_oversized_or_malformed_reply() {
    let oversized = "a".repeat(4 * 1024 * 1024);
    let daemon = FakeDaemon::start(move |_| oversized.clone());
    assert!(admin_rpc(daemon.socket(), "_ompsdk/status", Value::Null).is_err());
    daemon.request();

    let daemon = FakeDaemon::start(|_| "not json".to_owned());
    assert!(admin_rpc(daemon.socket(), "_ompsdk/status", Value::Null).is_err());
    daemon.request();
}

#[test]
fn admin_rpc_reports_an_absent_socket() {
    let missing = std::env::temp_dir().join(format!("triage-audit-missing-{}", uuid::Uuid::new_v4()));
    assert!(admin_inventory(&missing).is_err());
    assert!(admin_audit_sessions(&missing).is_err());
    assert!(admin_retire_stalled(&missing, "triage", "s1", "tok", "cut-1", false).is_err());
}
