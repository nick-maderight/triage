//! ACP transport to a `dsh --profile acp` child over stdin and stdout. The child is owned by
//! this process. A reader thread routes each reply to its caller by JSON-RPC id, and each
//! notification and agent request to the event queue for the session tracker.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// How long the child may stay silent on a request before the caller gives up.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// How long the child may stay silent during a prompt turn before triage gives up on it. A turn
/// lasts as long as its tools, so its length has no limit. The child reports each message, tool
/// call and tool result, and the longest gap between two of them is one model step.
pub const TURN_TIMEOUT: Duration = Duration::from_secs(1800);

/// The ACP protocol version triage speaks. dsh answers `initialize` with the version it serves.
pub const PROTOCOL_VERSION: u64 = 1;

/// The longest frame the reader accepts. A longer line ends the connection.
const MAX_FRAME: usize = 16 * 1024 * 1024;

type Waiting = Arc<Mutex<HashMap<u64, mpsc::Sender<Result<Value, String>>>>>;

/// One dsh child process and the connection to it.
pub struct DshChild {
    child: Child,
    stdin: Mutex<ChildStdin>,
    pending: Waiting,
    next: Mutex<u64>,
    events: mpsc::Receiver<Value>,
    /// False once the reader saw EOF. A caller waiting on a permission request checks it, and a
    /// dead child never leaves a wait running to its deadline.
    alive: Arc<AtomicBool>,
}

/// The argv for one phase's dsh child. It runs the launcher, `--profile acp`, then each `--patch`
/// overlay in order.
pub fn argv(dsh_bin: &Path, patches: &[PathBuf]) -> Vec<String> {
    let mut args = vec![dsh_bin.display().to_string(), "--profile".to_owned(), "acp".to_owned()];
    for patch in patches {
        args.push("--patch".to_owned());
        args.push(patch.display().to_string());
    }
    args
}

/// Start a dsh child in `cwd`. Its sandbox root comes from that directory.
pub fn spawn(dsh_bin: &Path, cwd: &Path, patches: &[PathBuf], env: &[(String, String)]) -> Result<DshChild, String> {
    let args = argv(dsh_bin, patches);
    let mut command = Command::new(&args[0]);
    command
        .args(&args[1..])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command.spawn().map_err(|error| format!("could not start dsh: {error}"))?;
    let stdin = child.stdin.take().ok_or_else(|| "dsh has no stdin".to_owned())?;
    let stdout = child.stdout.take().ok_or_else(|| "dsh has no stdout".to_owned())?;
    let stderr = child.stderr.take().ok_or_else(|| "dsh has no stderr".to_owned())?;
    let pending: Waiting = Arc::default();
    let (events_tx, events) = mpsc::channel();
    let alive: Arc<AtomicBool> = Arc::new(AtomicBool::new(true));
    let reader_pending = Arc::clone(&pending);
    let reader_alive = Arc::clone(&alive);
    thread::spawn(move || read_frames(BufReader::new(stdout), reader_pending, events_tx, reader_alive));
    // stderr is drained so the child never blocks on a full pipe. Its text is discarded because
    // it can carry prompt or path content.
    thread::spawn(move || {
        let mut sink = BufReader::new(stderr);
        let mut line = String::new();
        while sink.read_line(&mut line).map(|read| read > 0).unwrap_or(false) {
            line.clear();
        }
    });
    Ok(DshChild {
        child,
        stdin: Mutex::new(stdin),
        pending,
        next: Mutex::new(1),
        events,
        alive,
    })
}

/// Route every frame the child writes. A reply completes its caller, and anything else goes to
/// the event queue. At EOF, every caller still waiting fails.
fn read_frames(
    mut reader: BufReader<ChildStdout>,
    pending: Waiting,
    events: mpsc::Sender<Value>,
    alive: Arc<AtomicBool>,
) {
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if line.len() > MAX_FRAME {
            break;
        }
        let Ok(frame) = serde_json::from_str::<Value>(line.trim_end()) else {
            continue;
        };
        let reply_id = frame.get("id").and_then(Value::as_u64);
        let is_reply = reply_id.is_some() && (frame.get("result").is_some() || frame.get("error").is_some());
        match reply_id {
            Some(id) if is_reply => {
                if let Some(waiting) = pending.lock().unwrap_or_else(|poison| poison.into_inner()).remove(&id) {
                    let outcome = match frame.get("error") {
                        Some(error) => Err(error["message"].as_str().unwrap_or("dsh error").to_owned()),
                        None => Ok(frame["result"].clone()),
                    };
                    let _ = waiting.send(outcome);
                }
            }
            _ => {
                let _ = events.send(frame);
            }
        }
    }
    for (_, waiting) in pending.lock().unwrap_or_else(|poison| poison.into_inner()).drain() {
        let _ = waiting.send(Err("dsh connection closed".to_owned()));
    }
    alive.store(false, Ordering::SeqCst);
}

impl DshChild {
    /// Send a request and wait for its reply. The call fails once the child has been silent for
    /// `CALL_TIMEOUT`.
    pub fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.call_serving(method, params, CALL_TIMEOUT, |_| {})
    }

    /// Send a request and wait for its reply while `serve` handles each event that arrives in
    /// the meantime. A child that waits on a permission request keeps running, because the
    /// request is served before its reply is awaited again. `timeout` bounds the child's
    /// silence, and every event the child sends starts that wait again.
    pub fn call_serving(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        mut serve: impl FnMut(Value),
    ) -> Result<Value, String> {
        let id = {
            let mut next = self.next.lock().unwrap_or_else(|poison| poison.into_inner());
            let id = *next;
            *next += 1;
            id
        };
        let (tx, rx) = mpsc::channel();
        self.pending.lock().unwrap_or_else(|poison| poison.into_inner()).insert(id, tx);
        let frame = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Err(error) = self.write(&frame) {
            self.pending.lock().unwrap_or_else(|poison| poison.into_inner()).remove(&id);
            return Err(error);
        }
        let mut deadline = Instant::now() + timeout;
        loop {
            let mut heard = false;
            for event in self.drain_events() {
                serve(event);
                heard = true;
            }
            // The wait starts again after the events are served, so the time a person takes to
            // answer a permission request is not counted as the child's silence.
            if heard {
                deadline = Instant::now() + timeout;
            }
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(outcome) => return outcome,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.pending.lock().unwrap_or_else(|poison| poison.into_inner()).remove(&id);
                    return Err("dsh connection closed".to_owned());
                }
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                    self.pending.lock().unwrap_or_else(|poison| poison.into_inner()).remove(&id);
                    return Err(format!("dsh {method} timed out"));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Answer a `session/request_permission` request. `granted` is the chosen option's kind, and
    /// only `allow_once` grants. Any other value, or a request that offers no matching option,
    /// is answered as a refusal, so a permission is never left waiting.
    pub fn answer_permission(&self, request: &Value, granted: Option<&str>) -> Result<(), String> {
        let id = request.get("id").cloned().ok_or_else(|| "permission request has no id".to_owned())?;
        let offered = request["params"]["options"].as_array().map(Vec::as_slice).unwrap_or_default();
        let kind = |option: &Value| option["kind"].as_str().unwrap_or_default().to_owned();
        let allow = offered.iter().find(|option| kind(option) == "allow_once");
        let outcome = match (granted, allow) {
            (Some("allow_once"), Some(option)) => json!({"outcome": "selected", "optionId": option["optionId"]}),
            _ => match offered.iter().find(|option| kind(option) == "reject_once") {
                Some(option) => json!({"outcome": "selected", "optionId": option["optionId"]}),
                None => json!({"outcome": "cancelled"}),
            },
        };
        self.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}}))
    }

    /// Write one frame to the child. A frame is one line of JSON.
    fn write(&self, frame: &Value) -> Result<(), String> {
        let mut stdin = self.stdin.lock().unwrap_or_else(|poison| poison.into_inner());
        let mut text = frame.to_string();
        text.push('\n');
        stdin
            .write_all(text.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|error| format!("dsh write failed: {error}"))
    }

    /// Drain the notifications and agent requests received since the last call.
    pub fn drain_events(&self) -> Vec<Value> {
        self.events.try_iter().collect()
    }

    /// Whether the child may still answer. False once its output ended.
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Stop the child this transport started. Stdin closes first, and the child then gets five
    /// seconds to exit before it is killed.
    pub fn shutdown(mut self) {
        drop(self.stdin.get_mut().map(|stdin| stdin.flush()));
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The assistant messages one turn produced, in arrival order. dsh sends `agent_thought_chunk`
/// for reasoning. Every `agent_message_chunk` belongs to an assistant message. Several messages
/// in one turn mean commentary preceded the final one.
#[derive(Default)]
pub struct Turn {
    /// Each assistant message's text, keyed by dsh's `messageId`, in the order its first chunk
    /// arrived.
    pub messages: Vec<(String, String)>,
    pub stop_reason: String,
}

impl Turn {
    /// The last assistant message's text. Commentary that preceded the final message is dropped,
    /// and the private word the caller asks for slices out the payload the final message carries.
    pub fn final_text(&self) -> &str {
        self.messages.last().map(|(_, text)| text.as_str()).unwrap_or_default()
    }
}

/// Run one prompt turn on `session` and return its messages and stop reason. A turn that stops
/// for any reason is still returned, so the caller decides whether that stop is usable.
///
/// A permission request arrives while the prompt reply is still pending, and the child waits
/// for an answer before it finishes. `decide` is asked for each request, and a request it
/// refuses is answered with a rejection. That keeps the child moving and never grants silently.
pub fn prompt(child: &DshChild, session: &str, text: &str) -> Result<Turn, String> {
    prompt_deciding(child, session, text, |_| None)
}

/// Resume a persisted session in this child and return the config options it restores. The
/// session's working directory must match `cwd`. dsh advertises `session/resume` and has no
/// `session/load`.
pub fn resume_session(child: &DshChild, session: &str, cwd: &str) -> Result<Value, String> {
    let reply = child.call(
        "session/resume",
        json!({"sessionId": session, "cwd": cwd, "mcpServers": []}),
    )?;
    Ok(reply["configOptions"].clone())
}

/// Run one prompt turn, answering permission requests through `decide`. `decide` sees every
/// event the child sends during the wait, and its answer applies only to a permission request.
/// Only `allow_once` grants. Anything else is answered as a refusal.
pub fn prompt_deciding(
    child: &DshChild,
    session: &str,
    text: &str,
    mut decide: impl FnMut(&Value) -> Option<String>,
) -> Result<Turn, String> {
    // Every event served during the wait is kept, because the turn is built from all of them
    // afterward. The decider sees each one, and only a permission request is answered here.
    let mut kept = Vec::new();
    let reply = child.call_serving(
        "session/prompt",
        json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]}),
        TURN_TIMEOUT,
        |event| {
            let permission = event["method"] == "session/request_permission";
            if !permission {
                kept.push(event.clone());
            }
            let chosen = decide(&event).filter(|chosen| chosen == "allow_once");
            if permission {
                let _ = child.answer_permission(&event, chosen.as_deref());
            }
        },
    )?;
    let mut turn = Turn {
        stop_reason: reply["stopReason"].as_str().unwrap_or_default().to_owned(),
        ..Turn::default()
    };
    for event in kept.into_iter().chain(child.drain_events()) {
        if event["method"] != "session/update" {
            continue;
        }
        let update = &event["params"]["update"];
        if update["sessionUpdate"] != "agent_message_chunk" {
            continue;
        }
        let Some(chunk) = update["content"]["text"].as_str() else {
            continue;
        };
        let message_id = update["messageId"].as_str().unwrap_or_default().to_owned();
        match turn.messages.iter_mut().find(|(id, _)| id == &message_id) {
            Some((_, text)) => text.push_str(chunk),
            None => turn.messages.push((message_id, chunk.to_owned())),
        }
    }
    Ok(turn)
}
#[cfg(all(test, unix))]
/// Serialize tests that write a script and spawn it. A fork in one test inherits another's open
/// write descriptor, and exec then fails with ETXTBSY.
pub(crate) static TEST_SPAWN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    // The fake child reads one request line, sends a notification, then answers that request's id.
    fn fake_child(dir: &Path, script: &str) -> PathBuf {
        let path = dir.join("fake-dsh");
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        path
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("triage-dsh-{name}-{}", std::process::id()));
        // A stale script from an earlier run may still be executing, and writing over it fails
        // with ETXTBSY. A fresh directory gives a fresh inode.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reply_reaches_its_caller_past_an_interleaved_notification() {
        let _serial = TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("interleave");
        let bin = fake_child(
            &dir,
            r#"read -r line
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
printf '{"jsonrpc":"2.0","method":"session/update","params":{"x":1}}\n'
printf '{"jsonrpc":"2.0","id":%s,"result":{"ok":true}}\n' "$id"
sleep 0.2"#,
        );
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let reply = child.call("initialize", json!({})).unwrap();
        let events = child.drain_events();
        assert_eq!(reply, json!({"ok": true}));
        assert!(events.iter().any(|event| event["method"] == "session/update"));
        child.shutdown();
    }

    #[test]
    fn a_child_that_closes_stdout_fails_the_waiting_call() {
        let _serial = TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("eof");
        let bin = fake_child(&dir, "read -r line\nexit 0");
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let error = child.call("initialize", json!({})).unwrap_err();
        assert_eq!(error, "dsh connection closed");
        child.shutdown();
    }

    #[test]
    fn a_child_that_keeps_reporting_outlasts_the_limit() {
        let _serial = TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("reporting");
        // Eight events a quarter second apart take two seconds, longer than the limit below.
        let bin = fake_child(
            &dir,
            r#"read -r line
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
for beat in 1 2 3 4 5 6 7 8; do
  sleep 0.25
  printf '{"jsonrpc":"2.0","method":"session/update","params":{"x":1}}\n'
done
printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
sleep 0.2"#,
        );
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let mut served = 0;
        let reply = child.call_serving("session/prompt", json!({}), Duration::from_millis(1500), |_| served += 1);
        assert_eq!(reply, Ok(json!({"stopReason": "end_turn"})));
        // The reply can overtake the last event, which then waits in the queue.
        assert_eq!(served + child.drain_events().len(), 8);
        child.shutdown();
    }

    #[test]
    fn a_silent_child_fails_the_call_at_the_limit() {
        let _serial = TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("silent");
        let bin = fake_child(&dir, "read -r line\nsleep 2");
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let error = child.call_serving("session/prompt", json!({}), Duration::from_millis(300), |_| {}).unwrap_err();
        assert_eq!(error, "dsh session/prompt timed out");
        child.shutdown();
    }

    #[test]
    fn an_rpc_error_reply_is_returned_as_an_error() {
        let _serial = TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("rpc-error");
        let bin = fake_child(
            &dir,
            r#"read -r line
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32602,"message":"unknown reasoning effort"}}\n' "$id"
sleep 0.2"#,
        );
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let error = child.call("session/set_config_option", json!({})).unwrap_err();
        assert_eq!(error, "unknown reasoning effort");
        child.shutdown();
    }

    #[test]
    fn argv_puts_each_patch_after_the_acp_profile_in_order() {
        let args = argv(Path::new("/opt/dsh"), &[PathBuf::from("/a.yml"), PathBuf::from("/b.yml")]);
        assert_eq!(
            args,
            vec!["/opt/dsh", "--profile", "acp", "--patch", "/a.yml", "--patch", "/b.yml"]
        );
    }

    // The fake child sends a thought, two chunks of a commentary message, one final chunk, then
    // its reply. Only the final assistant message is the turn's text.
    #[test]
    fn prompt_collects_final_assistant_text_and_drops_thoughts() {
        let _serial = TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("prompt");
        let bin = fake_child(
            &dir,
            r#"read -r line
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
printf '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk","messageId":"m0","content":{"type":"text","text":"thinking"}}}}\n'
printf '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","messageId":"m1","content":{"type":"text","text":"commen"}}}}\n'
printf '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","messageId":"m1","content":{"type":"text","text":"tary run"}}}}\n'
printf '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","messageId":"m2","content":{"type":"text","text":"final plan"}}}}\n'
printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
sleep 0.2"#,
        );
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let turn = prompt(&child, "sid", "go").unwrap();
        assert_eq!(turn.stop_reason, "end_turn");
        assert_eq!(
            turn.messages,
            vec![
                ("m1".to_owned(), "commentary run".to_owned()),
                ("m2".to_owned(), "final plan".to_owned()),
            ]
        );
        assert_eq!(turn.final_text(), "final plan");
        child.shutdown();
    }

    // The fake asks permission mid-prompt and finishes only after it reads the answer. The
    // permission frame carries a method and an id, and the serve callback receives it.
    fn asks_permission(log: &Path) -> String {
        format!(
            r#"read -r line
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
printf '{{"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{{"sessionId":"s","toolCall":{{"toolCallId":"t"}},"options":[{{"optionId":"allow-once","name":"Allow once","kind":"allow_once"}},{{"optionId":"reject-once","name":"Reject","kind":"reject_once"}}]}}}}\n'
read -r answer
printf '%s\n' "$answer" >> '{log}'
printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
sleep 0.2"#,
            log = log.display()
        )
    }

    #[test]
    fn a_permission_the_decider_refuses_is_answered_as_a_rejection() {
        let _serial = TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("permission-refuse");
        let log = dir.join("answers.log");
        let bin = fake_child(&dir, &asks_permission(&log));
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let turn = prompt(&child, "s", "do it").unwrap();
        assert_eq!(turn.stop_reason, "end_turn");
        let answer = std::fs::read_to_string(&log).unwrap();
        assert!(answer.contains("reject-once"), "no rejection was sent: {answer}");
        child.shutdown();
    }

    #[test]
    fn a_permission_is_granted_only_when_the_decider_chooses_allow_once() {
        let _serial = TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("permission-allow");
        let log = dir.join("answers.log");
        let bin = fake_child(&dir, &asks_permission(&log));
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let mut seen_tool = None;
        let turn = prompt_deciding(&child, "s", "do it", |event| {
            seen_tool = event["params"]["toolCall"]["toolCallId"].as_str().map(str::to_owned);
            Some("allow_once".to_owned())
        })
        .unwrap();
        assert_eq!(turn.stop_reason, "end_turn");
        assert_eq!(seen_tool.as_deref(), Some("t"));
        let answer = std::fs::read_to_string(&log).unwrap();
        assert!(answer.contains("allow-once"), "no grant was sent: {answer}");
        child.shutdown();
    }

    // A chunk that arrives while a permission request waits for its answer still belongs to the
    // turn. The serve callback must keep it and answer only the request.
    #[test]
    fn a_chunk_served_during_a_permission_wait_stays_in_the_turn() {
        let _serial = TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("permission-chunk");
        let bin = fake_child(
            &dir,
            r#"read -r line
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
printf '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","messageId":"m1","content":{"type":"text","text":"before the ask"}}}}\n'
printf '{"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{"sessionId":"s","toolCall":{"toolCallId":"t"},"options":[{"optionId":"reject-once","name":"Reject","kind":"reject_once"}]}}\n'
read -r answer
printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
sleep 0.2"#,
        );
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let turn = prompt(&child, "s", "do it").unwrap();
        assert_eq!(turn.messages, vec![("m1".to_owned(), "before the ask".to_owned())]);
        child.shutdown();
    }
}
