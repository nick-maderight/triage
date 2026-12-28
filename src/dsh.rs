//! ACP transport to a `dsh --profile acp` child over stdin and stdout. The child is owned by
//! this process. A reader thread routes each reply to its caller by JSON-RPC id, and each
//! notification and agent request to the event queue for the session tracker.
//!
//! ACP has no form for a question or for steering. The `triage-bridge` plugin in the child
//! carries both as `_triage/` frames on the same pipes.

use crate::uploads::Upload;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread;
use std::time::{Duration, Instant};

mod log;
pub use log::{Reader, is_log, log_of, subagents, text};

/// How long the child may stay silent on a request before the caller gives up.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// How long the child may stay silent during a prompt turn before triage gives up on it. A turn
/// lasts as long as its tools, so its length has no limit. The child reports each message, tool
/// call and tool result, and the longest gap between two of them is one model step. A question
/// that waits on a person is not silence.
pub const TURN_TIMEOUT: Duration = Duration::from_secs(1800);
/// How long a stopped turn may take to end before its child is let go.
const STOP_GRACE: Duration = Duration::from_secs(5);

/// The ACP protocol version triage speaks. dsh answers `initialize` with the version it serves.
pub const PROTOCOL_VERSION: u64 = 1;

/// The longest frame the reader accepts. A longer line ends the connection.
const MAX_FRAME: usize = 16 * 1024 * 1024;

type Reply = Result<Value, String>;

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// The connection to a running child. Any thread may answer its question, steer its turn or stop
/// it while the run's own thread waits for the turn to end.
pub struct Link {
    /// None once the child is dropped. The closed pipe tells it to exit.
    stdin: Mutex<Option<ChildStdin>>,
    pending: Mutex<HashMap<u64, mpsc::Sender<Reply>>>,
    next: AtomicU64,
    /// False once the reader saw EOF. A caller waiting on a permission request checks it, and a
    /// dead child never leaves a wait running to its deadline.
    alive: AtomicBool,
    /// True once the bridge plugin reads stdin. A frame meant for it is lost before that.
    bridged: AtomicBool,
    /// The ids of the questions the child waits on a person for.
    asks: Mutex<HashSet<String>>,
    /// Set when a person ends the session. The run then stops its turn and posts no card.
    stopped: AtomicBool,
}

/// One dsh child process and the events it sent.
pub struct DshChild {
    child: Child,
    pub link: Arc<Link>,
    events: mpsc::Receiver<Value>,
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
    let mut child = command.spawn().map_err(|error| format!("could not start dsh in {}: {error}", cwd.display()))?;
    let stdin = child.stdin.take().ok_or_else(|| "dsh has no stdin".to_owned())?;
    let stdout = child.stdout.take().ok_or_else(|| "dsh has no stdout".to_owned())?;
    let stderr = child.stderr.take().ok_or_else(|| "dsh has no stderr".to_owned())?;
    let link = Arc::new(Link {
        stdin: Mutex::new(Some(stdin)),
        pending: Mutex::default(),
        next: AtomicU64::new(1),
        alive: AtomicBool::new(true),
        bridged: AtomicBool::new(false),
        asks: Mutex::default(),
        stopped: AtomicBool::new(false),
    });
    let (events_tx, events) = mpsc::channel();
    let reader = Arc::clone(&link);
    thread::spawn(move || read_frames(BufReader::new(stdout), &reader, events_tx));
    // stderr is drained so the child never blocks on a full pipe. Its text is discarded because
    // it can carry prompt or path content.
    thread::spawn(move || {
        let mut sink = BufReader::new(stderr);
        let mut line = String::new();
        while sink.read_line(&mut line).map(|read| read > 0).unwrap_or(false) {
            line.clear();
        }
    });
    Ok(DshChild { child, link, events })
}

/// Route every frame the child writes. A reply completes its caller, and anything else goes to
/// the event queue. At EOF, every caller still waiting fails.
fn read_frames(mut reader: BufReader<ChildStdout>, link: &Link, events: mpsc::Sender<Value>) {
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
                if let Some(waiting) = locked(&link.pending).remove(&id) {
                    let outcome = match frame.get("error") {
                        Some(error) => Err(error["message"].as_str().unwrap_or("dsh error").to_owned()),
                        None => Ok(frame["result"].clone()),
                    };
                    let _ = waiting.send(outcome);
                }
            }
            _ => {
                let ask = frame["params"]["id"].as_str().unwrap_or_default();
                match frame["method"].as_str() {
                    Some("_triage/ready") => link.bridged.store(true, Ordering::SeqCst),
                    Some("_triage/ask") => drop(locked(&link.asks).insert(ask.to_owned())),
                    Some("_triage/closed") => drop(locked(&link.asks).remove(ask)),
                    _ => {}
                }
                let _ = events.send(frame);
            }
        }
    }
    link.alive.store(false, Ordering::SeqCst);
    locked(&link.asks).clear();
    for (_, waiting) in locked(&link.pending).drain() {
        let _ = waiting.send(Err("dsh connection closed".to_owned()));
    }
}

impl Link {
    /// Write the frame `frame` builds from a new request id, and return where its reply arrives.
    fn request(&self, frame: impl FnOnce(u64) -> Value) -> Result<(u64, mpsc::Receiver<Reply>), String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        locked(&self.pending).insert(id, tx);
        if let Err(error) = self.write(&frame(id)) {
            locked(&self.pending).remove(&id);
            return Err(error);
        }
        Ok((id, rx))
    }

    /// Write one frame to the child. A frame is one line of JSON.
    fn write(&self, frame: &Value) -> Result<(), String> {
        let mut stdin = locked(&self.stdin);
        let stdin = stdin.as_mut().ok_or("dsh connection closed")?;
        let mut text = frame.to_string();
        text.push('\n');
        stdin
            .write_all(text.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|error| format!("dsh write failed: {error}"))
    }

    /// Whether the child may still answer. False once its output ended.
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Whether the child waits on a person's answer.
    pub fn asking(&self) -> bool {
        !locked(&self.asks).is_empty()
    }

    /// End the session's turn. The run's thread then cancels it and lets the child go.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// Give the running turn a message. It reaches the model at its next step and closes an open
    /// question. False means no turn runs, and the message went nowhere.
    pub fn steer(&self, session: &str, text: &str) -> Result<bool, String> {
        let deadline = Instant::now() + CALL_TIMEOUT;
        while !self.bridged.load(Ordering::SeqCst) {
            if !self.alive() || self.stopped() || Instant::now() >= deadline {
                return Ok(false);
            }
            thread::sleep(Duration::from_millis(20));
        }
        let sent = self.request(|id| {
            json!({"jsonrpc": "2.0", "method": "_triage/steer", "params": {"sessionId": session, "text": text, "replyTo": id}})
        });
        let Ok((id, reply)) = sent else {
            return Ok(false);
        };
        match reply.recv_timeout(CALL_TIMEOUT) {
            // The bridge replies at once to a message it takes. A connection that closed first took none.
            Ok(reply) => Ok(reply.is_ok_and(|reply| reply["steered"] == true)),
            Err(_) => {
                locked(&self.pending).remove(&id);
                Err("dsh did not take the message".to_owned())
            }
        }
    }

    /// Move the session to dsh's human permission preset so its bash calls run without approval
    /// for the rest of the session, while the approval policy keeps asking for guarded actions.
    /// False means no bridge took the setting or the preset is missing.
    pub fn allow_bash(&self, session: &str) -> Result<bool, String> {
        let deadline = Instant::now() + CALL_TIMEOUT;
        while !self.bridged.load(Ordering::SeqCst) {
            if !self.alive() || self.stopped() || Instant::now() >= deadline {
                return Ok(false);
            }
            thread::sleep(Duration::from_millis(20));
        }
        let sent = self.request(|id| {
            json!({"jsonrpc": "2.0", "method": "_triage/allow_bash", "params": {"sessionId": session, "replyTo": id}})
        });
        let Ok((id, reply)) = sent else {
            return Ok(false);
        };
        match reply.recv_timeout(CALL_TIMEOUT) {
            Ok(reply) => Ok(reply.is_ok_and(|reply| reply["allowed"] == true)),
            Err(_) => {
                locked(&self.pending).remove(&id);
                Err("dsh did not take the allow-bash setting".to_owned())
            }
        }
    }

    /// Answer an open question, one entry of `answers` per question it holds.
    pub fn answer(&self, ask: &str, answers: Value) -> Result<(), String> {
        if !locked(&self.asks).contains(ask) {
            return Err("dsh no longer waits on this question".to_owned());
        }
        self.write(&json!({"jsonrpc": "2.0", "id": ask, "result": {"answers": answers}}))
    }
}

impl DshChild {
    /// Send a request and wait for its reply. The call fails once the child has been silent for
    /// `CALL_TIMEOUT`.
    pub fn call(&self, method: &str, params: Value) -> Reply {
        self.call_serving(method, params, CALL_TIMEOUT, |_| {})
    }

    /// Send a request and wait for its reply while `serve` handles each event that arrives in
    /// the meantime. A child that waits on a permission request keeps running, because the
    /// request is served before its reply is awaited again. `timeout` bounds the child's
    /// silence. Every event the child sends starts that wait again, and an open question holds
    /// it. A stopped session gets `STOP_GRACE` to end its turn.
    pub fn call_serving(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        mut serve: impl FnMut(Value),
    ) -> Reply {
        let cancel = json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": params["sessionId"]}});
        let (id, reply) = self.link.request(|id| json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let mut deadline = Instant::now() + timeout;
        let mut cancelled = false;
        loop {
            let mut heard = false;
            for event in self.drain_events() {
                serve(event);
                heard = true;
            }
            if self.link.stopped() && !cancelled {
                cancelled = true;
                self.link.write(&cancel)?;
                deadline = Instant::now() + STOP_GRACE;
            }
            // The wait starts again after the events are served, so the time a person takes to
            // answer a permission request is not counted as the child's silence.
            if !cancelled && (heard || self.link.asking()) {
                deadline = Instant::now() + timeout;
            }
            match reply.recv_timeout(Duration::from_millis(20)) {
                Ok(outcome) => return outcome,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("dsh connection closed".to_owned()),
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                    locked(&self.link.pending).remove(&id);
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
        self.link.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}}))
    }

    /// Drain the notifications and agent requests received since the last call.
    pub fn drain_events(&self) -> Vec<Value> {
        self.events.try_iter().collect()
    }
}

impl Drop for DshChild {
    /// Stop the child this transport started. Stdin closes first, and the child then gets five
    /// seconds to save its session and exit before it is killed.
    fn drop(&mut self) {
        drop(locked(&self.link.stdin).take());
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
    /// The reason dsh recorded for the turn's end, which the bridge sends. ACP reports a turn
    /// that failed as `end_turn`.
    pub end: Value,
}

impl Turn {
    /// The last assistant message's text. Commentary that preceded the final message is dropped,
    /// and the private word the caller asks for slices out the payload the final message carries.
    pub fn final_text(&self) -> &str {
        self.messages.last().map(|(_, text)| text.as_str()).unwrap_or_default()
    }

    /// Why the turn ended early, or None for a turn that ended on its own.
    pub fn stopped(&self) -> Option<String> {
        match self.end["kind"].as_str() {
            Some("error") => {
                let message = self.end["error"]["message"].as_str().unwrap_or("dsh gave no message");
                Some(format!("Stopped with error: {message}"))
            }
            Some("completed") | None => {
                (self.stop_reason != "end_turn").then(|| format!("Stopped with {}.", self.stop_reason))
            }
            Some(kind) => Some(format!("Stopped with {kind}.")),
        }
    }
}

/// A prompt's content. The text goes first, then the image when there is one.
pub fn content(text: &str, image: Option<&Upload>) -> Value {
    let mut blocks = vec![json!({"type": "text", "text": text})];
    blocks.extend(image.map(|image| json!({"type": "image", "mimeType": image.media_type, "data": image.base64})));
    Value::Array(blocks)
}

/// Resume a persisted session in this child and return the config options it restores. The
/// session's working directory must match `cwd`. dsh advertises `session/resume` and has no
/// `session/load`.
pub fn resume_session(child: &DshChild, session: &str, cwd: &str) -> Reply {
    let reply = child.call(
        "session/resume",
        json!({"sessionId": session, "cwd": cwd, "mcpServers": []}),
    )?;
    Ok(reply["configOptions"].clone())
}

/// Run one prompt turn on `session` and return its messages and why it ended. A turn that stops
/// for any reason is still returned, so the caller decides whether that stop is usable.
///
/// `decide` sees every event the child sends during the wait. A permission request arrives while
/// the prompt reply is still pending, and the child waits for its answer before it goes on. The
/// answer is what `decide` returns. Only `allow_once` grants, and anything else refuses.
pub fn prompt(
    child: &DshChild,
    session: &str,
    content: Value,
    mut decide: impl FnMut(&Value) -> Option<String>,
) -> Result<Turn, String> {
    // Every event served during the wait is kept, because the turn is built from all of them
    // afterward. The decider sees each one, and only a permission request is answered here.
    let mut kept = Vec::new();
    let mut serve = |event: Value| {
        let chosen = decide(&event).filter(|chosen| chosen == "allow_once");
        if event["method"] == "session/request_permission" {
            let _ = child.answer_permission(&event, chosen.as_deref());
        } else {
            kept.push(event);
        }
    };
    let reply = child.call_serving("session/prompt", json!({"sessionId": session, "prompt": content}), TURN_TIMEOUT, &mut serve)?;
    child.drain_events().into_iter().for_each(serve);
    let mut turn = Turn {
        stop_reason: reply["stopReason"].as_str().unwrap_or_default().to_owned(),
        ..Turn::default()
    };
    for event in kept {
        // A subagent's turn ends inside the turn of the session that started it.
        if event["method"] == "_triage/turn-end" && event["params"]["sessionId"] == session {
            turn.end = event["params"]["reason"].clone();
        }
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

/// Write an executable script from another process. A script this process held open for writing
/// would pass that descriptor to a child another test forks, and exec then fails with ETXTBSY.
#[cfg(all(test, unix))]
pub(crate) fn write_script(path: &Path, script: &str) {
    let write = r#"cat > "$0" && chmod 755 "$0""#;
    let mut child = Command::new("sh").args(["-c", write]).arg(path).stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    // The fake child reads one request line, sends a notification, then answers that request's id.
    fn fake_child(dir: &Path, script: &str) -> PathBuf {
        let path = dir.join("fake-dsh");
        write_script(&path, &format!("#!/bin/sh\n{script}\n"));
        path
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("triage-dsh-{name}-{}", std::process::id()));
        // A script from an earlier run may still be executing, and writing over it fails.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reply_reaches_its_caller_past_an_interleaved_notification() {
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
        drop(child);
    }

    #[test]
    fn allow_bash_switches_the_session_through_the_bridge() {
        let dir = scratch("allow-bash");
        let bin = fake_child(
            &dir,
            r#"printf '{"jsonrpc":"2.0","method":"_triage/ready","params":{}}\n'
read -r line
printf '%s' "$line" > frame
id=$(printf '%s' "$line" | sed 's/.*"replyTo":\([0-9]*\).*/\1/')
printf '{"jsonrpc":"2.0","id":%s,"result":{"allowed":true}}\n' "$id"
sleep 0.2"#,
        );
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        assert_eq!(child.link.allow_bash("sid-1"), Ok(true));
        let frame: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("frame")).unwrap()).unwrap();
        assert_eq!(frame["method"], "_triage/allow_bash");
        assert_eq!(frame["params"]["sessionId"], "sid-1");
        drop(child);
    }

    #[test]
    fn a_child_that_closes_stdout_fails_the_waiting_call() {
        let dir = scratch("eof");
        let bin = fake_child(&dir, "read -r line\nexit 0");
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let error = child.call("initialize", json!({})).unwrap_err();
        assert_eq!(error, "dsh connection closed");
        drop(child);
    }

    #[test]
    fn a_child_that_keeps_reporting_outlasts_the_limit() {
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
        drop(child);
    }

    #[test]
    fn an_open_question_holds_the_silence_limit() {
        let dir = scratch("asking");
        let bin = fake_child(
            &dir,
            r#"read -r line
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
printf '{"jsonrpc":"2.0","id":"q1","method":"_triage/ask","params":{"sessionId":"s","id":"q1","questions":[]}}\n'
read -r answer
printf '%s' "$answer" > answer
printf '{"jsonrpc":"2.0","method":"_triage/closed","params":{"sessionId":"s","id":"q1"}}\n'
printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
sleep 0.2"#,
        );
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let link = Arc::clone(&child.link);
        let person = std::thread::spawn(move || {
            // Twice the limit below, which leaves a loaded machine time to start the child.
            std::thread::sleep(Duration::from_secs(4));
            link.answer("q1", json!([{"selected": ["Blue"]}]))
        });
        let reply = child.call_serving("session/prompt", json!({}), Duration::from_secs(2), |_| {});
        assert_eq!(reply, Ok(json!({"stopReason": "end_turn"})));
        assert_eq!(person.join().unwrap(), Ok(()));
        let answer: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("answer")).unwrap()).unwrap();
        assert_eq!((&answer["id"], &answer["result"]["answers"][0]["selected"][0]), (&json!("q1"), &json!("Blue")));
        assert_eq!(child.link.answer("q1", json!([])), Err("dsh no longer waits on this question".to_owned()));
        drop(child);
    }

    #[test]
    fn a_silent_child_fails_the_call_at_the_limit() {
        let dir = scratch("silent");
        let bin = fake_child(&dir, "read -r line\nsleep 2");
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let error = child.call_serving("session/prompt", json!({}), Duration::from_millis(300), |_| {}).unwrap_err();
        assert_eq!(error, "dsh session/prompt timed out");
        drop(child);
    }

    #[test]
    fn an_rpc_error_reply_is_returned_as_an_error() {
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
        drop(child);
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
        let turn = prompt(&child, "sid", content("go", None), |_| None).unwrap();
        assert_eq!(turn.stop_reason, "end_turn");
        assert_eq!(
            turn.messages,
            vec![
                ("m1".to_owned(), "commentary run".to_owned()),
                ("m2".to_owned(), "final plan".to_owned()),
            ]
        );
        assert_eq!(turn.final_text(), "final plan");
        drop(child);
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
        let dir = scratch("permission-refuse");
        let log = dir.join("answers.log");
        let bin = fake_child(&dir, &asks_permission(&log));
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let turn = prompt(&child, "s", content("do it", None), |_| None).unwrap();
        assert_eq!(turn.stop_reason, "end_turn");
        let answer = std::fs::read_to_string(&log).unwrap();
        assert!(answer.contains("reject-once"), "no rejection was sent: {answer}");
        drop(child);
    }

    #[test]
    fn a_permission_is_granted_only_when_the_decider_chooses_allow_once() {
        let dir = scratch("permission-allow");
        let log = dir.join("answers.log");
        let bin = fake_child(&dir, &asks_permission(&log));
        let child = spawn(&bin, &dir, &[], &[]).unwrap();
        let mut seen_tool = None;
        let turn = prompt(&child, "s", content("do it", None), |event| {
            seen_tool = event["params"]["toolCall"]["toolCallId"].as_str().map(str::to_owned);
            Some("allow_once".to_owned())
        })
        .unwrap();
        assert_eq!(turn.stop_reason, "end_turn");
        assert_eq!(seen_tool.as_deref(), Some("t"));
        let answer = std::fs::read_to_string(&log).unwrap();
        assert!(answer.contains("allow-once"), "no grant was sent: {answer}");
        drop(child);
    }

    // A chunk that arrives while a permission request waits for its answer still belongs to the
    // turn. The serve callback must keep it and answer only the request.
    #[test]
    fn a_chunk_served_during_a_permission_wait_stays_in_the_turn() {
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
        let turn = prompt(&child, "s", content("do it", None), |_| None).unwrap();
        assert_eq!(turn.messages, vec![("m1".to_owned(), "before the ask".to_owned())]);
        drop(child);
    }
}
