//! Blackbox tests for the nightly stuck-turn audit. Every test runs `run_audit` against a
//! private fake daemon on its own socket and a temporary database. The tracker file is
//! beside that database. The fake speaks the daemon's newline-delimited JSON-RPC, and its
//! status and retire answers come from a small script each test sets.
//!
//! The tracker file is only touched through its JSON, the way the daemon-less paths see it.
//! An intent is asserted by count, never by its private fields.

use crate::cards::Launch;
use super::scan_sockets;
use crate::db::Db;
use crate::events::{Card, CardStatus, Kind, Source, Star};
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use uuid::Uuid;

/// What the fake daemon answers to a retire request.
#[derive(Clone, Copy, PartialEq)]
enum Retire {
    /// The receipt of the cut, built from the request.
    Echo,
    /// A receipt that names another incarnation of the session.
    WrongIncarnation,
    /// Refuse the cut.
    Refused,
    /// Take the request and drop the connection without an answer.
    Drop,
}

struct FakeState {
    status: Value,
    retire: Retire,
    receipts: std::collections::HashMap<String,Value>,
    transcript: PathBuf,
}

struct FakeDaemon {
    socket: PathBuf,
    state: Arc<Mutex<FakeState>>,
    finished: Arc<std::sync::atomic::AtomicBool>,
}

impl FakeDaemon {
    fn spawn(socket: PathBuf, status: Value, retire: Retire) -> Self {
        let _ = fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).unwrap();
        let transcript = socket.with_extension("jsonl");
        fs::write(&transcript, "{\"message\":{\"role\":\"user\",\"content\":\"Ship the report\"}}\n").unwrap();
        let state = Arc::new(Mutex::new(FakeState { status, retire, transcript, receipts: Default::default() }));
        let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
        thread::spawn({
            let state = Arc::downgrade(&state);
            let finished = finished.clone();
            move || {
                for stream in listener.incoming().flatten() {
                    if finished.load(std::sync::atomic::Ordering::Acquire) { break; }
                    let Some(state) = state.upgrade() else { break; };
                    serve(stream, state);
                }
            }
        });
        Self { socket, state, finished }
    }

    fn set(&self, retire: Retire) {
        self.state.lock().unwrap().retire = retire;
    }
}

impl Drop for FakeDaemon {
    fn drop(&mut self) {
        // Wake accept after the last test client leaves.
        self.finished.store(true,std::sync::atomic::Ordering::Release);
        if let Ok(s) = UnixStream::connect(&self.socket) { let _ = s.shutdown(std::net::Shutdown::Both); }
    }
}

fn serve(stream: UnixStream, state: Arc<Mutex<FakeState>>) {
    let reader = stream.try_clone().unwrap();
    let mut writer = stream;
    for line in BufReader::new(reader).lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = message.get("id").cloned() else { continue };
        let params = message["params"].clone();
        let reply = match message["method"].as_str().unwrap_or_default() {
            "initialize" => Some(json!({"_meta": {"ompsdk": {"pool": "triage"}}})),
            "_ompsdk/status" => Some(state.lock().unwrap().status.clone()),
            "_ompsdk/retireStalled" => retire_reply(&params, &mut state.lock().unwrap()),
            _ => Some(Value::Null),
        };
        let Some(result) = reply else { break };
        let answer = json!({"jsonrpc": "2.0", "id": id, "result": result});
        writeln!(writer, "{answer}").unwrap();
    }
}

fn retire_reply(params: &Value, state: &mut FakeState) -> Option<Value> {
    let session = params["sessionId"].clone();
    let prompt = "prompt-1";
    let cut = params["cutId"].clone();
    let key = cut.as_str().unwrap().to_owned();
    if let Some(receipt) = state.receipts.get(&key) {
        return Some(if params["dryRun"] == true { json!({"outcome":"refused","reason":"already_retired","sessionId":session,"cutId":cut}) } else { receipt.clone() });
    }
    if params["dryRun"] == json!(true) {
        return Some(json!({
            "outcome": "eligible", "sessionId": session, "promptId": prompt, "cutId": cut,
            "incarnation": "inc-1", "revision": 7,
        }));
    }
    let incarnation = match state.retire {
        Retire::WrongIncarnation => json!("inc-resumed"),
        _ => json!("inc-1"),
    };
    let result = match state.retire {
        Retire::Refused => Some(json!({
            "outcome": "refused", "sessionId": session, "cutId": cut, "reason": "stale token",
        })),
        _ => Some(json!({
            "outcome": "retired", "pool": "triage", "sessionId": session, "promptId": prompt,
            "cutId": cut, "incarnation": incarnation, "revision": 7,
            "transcript": state.transcript,
            "cutAt": "2026-12-17T03:17:00Z",
        })),
    };
    if matches!(state.retire,Retire::Echo|Retire::Drop) {
        state.receipts.insert(key,result.clone().unwrap());
        state.status["pools"][0]["sessions"].as_array_mut().unwrap().retain(|row| row["id"] != session);
    }
    if state.retire == Retire::Drop { None } else { result }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("triage-audit-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn db(scratch: &Scratch) -> Db {
    Db::open(&scratch.path().join("triage.db")).unwrap()
}

fn launch(socket: &Path) -> Launch {
    Launch {
        ompsdk_socket: Some(socket.to_path_buf()),
        ..Launch::default()
    }
}

fn run_audit(db: &Db, launch: &Launch, dry: bool) -> Result<usize,String> {
    scan_sockets(db,std::slice::from_ref(launch.ompsdk_socket.as_ref().unwrap()),dry)
}

fn state_path(db: &Db) -> PathBuf {
    db.path().with_file_name("ompsdk-sessions.json")
}

fn seed(db: &Db, sids: &[&str]) {
    let brief = db.path().with_file_name("brief.txt");
    fs::write(&brief,"Ship the report").unwrap();
    fs::File::open(&brief).unwrap().set_times(fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH)).unwrap();
    let sessions: Vec<Value> = sids
        .iter()
        .map(|sid| {
            json!({
                "sid": sid, "cwd": "/tmp", "brief": brief, "parked":false, "cut":false,
                "title": "Report", "loaded": true,
            })
        })
        .collect();
    fs::write(state_path(db), json!({"sessions": sessions}).to_string()).unwrap();
}

fn read_state(db: &Db) -> Value {
    serde_json::from_str(&fs::read_to_string(state_path(db)).unwrap()).unwrap()
}

fn write_state(db: &Db, state: &Value) {
    fs::write(state_path(db), state.to_string()).unwrap();
}

fn entry<'a>(state: &'a Value, sid: &str) -> &'a Value {
    state["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["sid"] == json!(sid))
        .unwrap()
}

fn intents(state: &Value) -> usize {
    state["intents"].as_array().map(Vec::len).unwrap_or(0)
}

fn audit_cards(db: &Db, sid: &str) -> Vec<Card> {
    let prefix = format!("done:ompsdk:{sid}:audit-");
    db.unresolved_cards()
        .unwrap()
        .into_iter()
        .filter(|card| card.id.starts_with(&prefix))
        .collect()
}

fn stuck_row(sid: &str, quiet_s: u64) -> Value {
    if quiet_s < 86_400 {return json!({"id":sid,"owner":true,"quiet_s":quiet_s});}
    json!({
        "id": sid, "owner": true, "lifetime": "durable",
        "audit_token": "tok-1", "incarnation": "inc-1", "promptId": "prompt-1",
        "revision": 7, "quiet_s": quiet_s,
    })
}

fn status(rows: Vec<Value>) -> Value {
    json!({"audit_protocol":1,"boot": "boot-1", "pools": [{"name": "triage", "stale": false, "sessions": rows}]})
}

fn open_card(db: &Db, sid: &str, kind: Kind, id: &str, status: CardStatus) {
    db.insert_card(&Card {
        id: id.to_owned(),
        kind,
        priority: 1,
        created_ms: 0,
        source: Source {
            uri: format!("ompsdk://session/{sid}"),
            label: "Report".to_owned(),
            cwd: "/tmp".to_owned(),
            ..Source::default()
        },
        title: "Proceed?".to_owned(),
        star: Star::default(),
        options: Vec::new(),
        allow_other: false,
        questions: vec![],
        body: None,
        refs: vec![],
        level: None,
        tool_call_id: Some("q1".to_owned()),
        report_due: false,
        engine: Some("ompsdk".to_owned()),
        status: Some(status),
        record_only: false,
        gate: None,
        checks: Vec::new(),
        files: Vec::new(),
    })
    .unwrap();
}

#[test]
fn a_dry_run_writes_nothing() {
    let scratch = Scratch::new();
    let db = db(&scratch);
    let fake = FakeDaemon::spawn(
        scratch.path().join("ompsdk.sock"),
        status(vec![stuck_row("sid-1", 86_400)]),
        Retire::Echo,
    );
    seed(&db, &["sid-1"]);
    let before = fs::read(state_path(&db)).unwrap();

    assert_eq!(run_audit(&db, &launch(&fake.socket), true).unwrap(),0);

    let after = fs::read(state_path(&db)).unwrap();
    assert_eq!(before, after);
    assert!(audit_cards(&db, "sid-1").is_empty());
}

#[test]
fn a_confirmed_cut_reports_once_and_stays_parked() {
    let scratch = Scratch::new();
    let db = db(&scratch);
    let fake = FakeDaemon::spawn(
        scratch.path().join("ompsdk.sock"),
        status(vec![stuck_row("sid-1", 86_400)]),
        Retire::Echo,
    );
    seed(&db, &["sid-1"]);

    assert_eq!(run_audit(&db, &launch(&fake.socket), false).unwrap(), 1);

    assert_eq!(audit_cards(&db, "sid-1").len(), 1);
    let state = read_state(&db);
    assert_eq!(intents(&state), 0);
    let parked = entry(&state, "sid-1");
    assert_eq!(parked["parked"], json!(true));
    assert_eq!(parked["loaded"], json!(false));
    assert_eq!(parked["cut"], json!(true));
    assert_eq!(parked["closing"], json!(false));

    assert_eq!(run_audit(&db, &launch(&fake.socket), false).unwrap(), 0);
    assert_eq!(audit_cards(&db, "sid-1").len(), 1);
}

#[test]
fn a_lost_reply_is_retried_under_the_same_cut() {
    let scratch = Scratch::new();
    let db = db(&scratch);
    let fake = FakeDaemon::spawn(
        scratch.path().join("ompsdk.sock"),
        status(vec![stuck_row("sid-1", 86_400)]),
        Retire::Drop,
    );
    seed(&db, &["sid-1"]);

    assert!(run_audit(&db, &launch(&fake.socket), false).is_err());

    let state = read_state(&db);
    assert_eq!(intents(&state), 1);
    assert!(audit_cards(&db, "sid-1").is_empty());
    let kept = entry(&state, "sid-1");
    assert_eq!(kept["parked"], json!(false));
    assert_eq!(kept["loaded"], json!(true));

    fake.set(Retire::Echo);
    assert_eq!(run_audit(&db, &launch(&fake.socket), false).unwrap(), 1);
    assert_eq!(audit_cards(&db, "sid-1").len(), 1);
    assert_eq!(intents(&read_state(&db)), 0);

    assert_eq!(run_audit(&db, &launch(&fake.socket), false).unwrap(), 0);
    assert_eq!(audit_cards(&db, "sid-1").len(), 1);
}

#[test]
fn a_crash_after_the_card_writes_no_second_card() {
    let scratch = Scratch::new();
    let db = db(&scratch);
    let fake = FakeDaemon::spawn(
        scratch.path().join("ompsdk.sock"),
        status(vec![stuck_row("sid-1", 86_400)]),
        Retire::Drop,
    );
    seed(&db, &["sid-1"]);

    assert!(run_audit(&db, &launch(&fake.socket), false).is_err());
    let before_card = read_state(&db);

    fake.set(Retire::Echo);
    assert_eq!(run_audit(&db, &launch(&fake.socket), false).unwrap(), 1);

    // Put the intent back the way a crash right after the card insert would leave it.
    let card = audit_cards(&db,"sid-1").pop().unwrap();
    crate::cards::answer(&db,&card,&Default::default(),&launch(&fake.socket),None).unwrap();
    write_state(&db, &before_card);

    assert_eq!(run_audit(&db, &launch(&fake.socket), false).unwrap(), 0);
    assert!(db.card(&card.id).unwrap().is_some());
    assert!(audit_cards(&db,"sid-1").is_empty());
    assert_eq!(entry(&read_state(&db),"sid-1")["parked"],true);
    assert_eq!(intents(&read_state(&db)), 0);
}

#[test]
fn a_refused_cut_keeps_ordinary_tracking() {
    let scratch = Scratch::new();
    let db = db(&scratch);
    let fake = FakeDaemon::spawn(
        scratch.path().join("ompsdk.sock"),
        status(vec![stuck_row("sid-1", 86_400)]),
        Retire::Refused,
    );
    seed(&db, &["sid-1"]);

    assert_eq!(run_audit(&db, &launch(&fake.socket), false).unwrap(),0);

    let state = read_state(&db);
    assert_eq!(intents(&state), 0);
    assert!(audit_cards(&db, "sid-1").is_empty());
    let kept = entry(&state, "sid-1");
    assert_eq!(kept["loaded"], json!(true));
    assert_eq!(kept["parked"], json!(false));
    assert_eq!(kept["cut"], json!(false));
}

#[test]
fn a_receipt_for_another_incarnation_keeps_the_intent() {
    let scratch = Scratch::new();
    let db = db(&scratch);
    let fake = FakeDaemon::spawn(
        scratch.path().join("ompsdk.sock"),
        status(vec![stuck_row("sid-1", 86_400)]),
        Retire::WrongIncarnation,
    );
    seed(&db, &["sid-1"]);

    assert!(run_audit(&db, &launch(&fake.socket), false).is_err());
    assert_eq!(intents(&read_state(&db)), 1);
    assert!(audit_cards(&db, "sid-1").is_empty());

    fake.set(Retire::Echo);
    assert_eq!(run_audit(&db, &launch(&fake.socket), false).unwrap(), 1);
    assert_eq!(audit_cards(&db, "sid-1").len(), 1);
    assert_eq!(intents(&read_state(&db)), 0);
}

#[test]
fn an_open_ask_and_an_open_plan_block_the_cut() {
    let scratch = Scratch::new();
    let db = db(&scratch);
    let fake = FakeDaemon::spawn(
        scratch.path().join("ompsdk.sock"),
        status(vec![stuck_row("sid-1", 86_400), stuck_row("sid-2", 86_400)]),
        Retire::Echo,
    );
    seed(&db, &["sid-1", "sid-2"]);
    open_card(&db, "sid-1", Kind::Ask, "ask:ompsdk:sid-1:q1", CardStatus::Waiting);
    open_card(&db, "sid-2", Kind::Plan, "plan:ompsdk:sid-2:review", CardStatus::PlanReady);

    assert_eq!(run_audit(&db, &launch(&fake.socket), false).unwrap(),0);

    let state = read_state(&db);
    assert_eq!(intents(&state), 0);
    assert!(audit_cards(&db, "sid-1").is_empty());
    assert!(audit_cards(&db, "sid-2").is_empty());
    for sid in ["sid-1", "sid-2"] {
        let kept = entry(&state, sid);
        assert_eq!(kept["loaded"], json!(true));
        assert_eq!(kept["parked"], json!(false));
        assert_eq!(kept["cut"], json!(false));
    }
}

#[test]
fn a_fresh_sibling_is_not_cut() {
    let scratch = Scratch::new();
    let db = db(&scratch);
    let fake = FakeDaemon::spawn(
        scratch.path().join("ompsdk.sock"),
        status(vec![
            stuck_row("sid-1", 86_400),
            stuck_row("sid-2", 5),
            stuck_row("sid-3", 86_399),
        ]),
        Retire::Echo,
    );
    seed(&db, &["sid-1", "sid-2", "sid-3"]);

    assert_eq!(run_audit(&db, &launch(&fake.socket), false).unwrap(), 1);

    let state = read_state(&db);
    assert_eq!(entry(&state, "sid-1")["parked"], json!(true));
    for sid in ["sid-2", "sid-3"] {
        assert_eq!(entry(&state, sid)["parked"], json!(false));
        assert_eq!(entry(&state, sid)["loaded"], json!(true));
        assert!(audit_cards(&db, sid).is_empty());
    }
}

#[test]
fn malformed_status_fails_closed() {
    let scratch = Scratch::new();
    let db = db(&scratch);
    let fake = FakeDaemon::spawn(scratch.path().join("ompsdk.sock"), json!({}), Retire::Echo);
    seed(&db, &["sid-1"]);
    let before = fs::read(state_path(&db)).unwrap();

    assert!(run_audit(&db, &launch(&fake.socket), false).is_err());

    let after = fs::read(state_path(&db)).unwrap();
    assert_eq!(before, after);
    assert!(audit_cards(&db, "sid-1").is_empty());
}

#[test]
fn queued_answers_parked_work_and_a_new_brief_stay_with_the_owner() {
    let scratch = Scratch::new();
    let db = db(&scratch);
    let ids = ["answer", "parked", "new-brief"];
    let fake = FakeDaemon::spawn(scratch.path().join("ompsdk.sock"),status(ids.iter().map(|id| stuck_row(id,86_400)).collect()),Retire::Echo);
    seed(&db,&ids);
    let brief = scratch.path().join("new.txt");
    fs::write(&brief,"New assignment").unwrap();
    let mut state = read_state(&db);
    state["sessions"][0]["answers"] = json!([{"key":"review","text":"yes","queued":"Approve"}]);
    state["sessions"][1]["parked"] = json!(true);
    state["sessions"][2]["brief"] = json!(brief);
    write_state(&db,&state);
    assert_eq!(run_audit(&db,&launch(&fake.socket),false).unwrap(),0);
    assert_eq!(read_state(&db),state);
    assert!(db.unresolved_cards().unwrap().is_empty());
    assert!(fake.state.lock().unwrap().receipts.is_empty());
}

#[test]
fn a_late_receipt_preserves_the_new_owner_of_the_same_sid() {
    let scratch = Scratch::new();
    let db = db(&scratch);
    let fake = FakeDaemon::spawn(scratch.path().join("ompsdk.sock"),status(vec![stuck_row("sid-1",86_400)]),Retire::Drop);
    seed(&db,&["sid-1"]);
    assert!(run_audit(&db,&launch(&fake.socket),false).is_err());
    fake.state.lock().unwrap().status = status(vec![json!({"id":"sid-1","quiet_s":0})]);
    let mut state = read_state(&db);
    state["sessions"][0]["title"] = json!("Different assignment");
    write_state(&db,&state);
    assert_eq!(run_audit(&db,&launch(&fake.socket),false).unwrap(),1);
    let entry = &read_state(&db)["sessions"][0];
    assert_eq!(entry["title"],"Different assignment");
    assert_eq!(entry["loaded"],true);
    assert_ne!(entry["parked"],true);
    let card = audit_cards(&db,"sid-1").pop().unwrap();
    assert!(card.engine.is_none());
    assert!(crate::ompsdk::session_id(&card).is_none());
}
