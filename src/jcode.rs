//! Client for jcode's harness API socket. The bridge speaks versioned newline-delimited JSON.
//! Requests carry `v`, `id` and `req`, replies echo the id as `reply_to`, and turn events carry
//! the session id. One connection attaches one session. The tracker keeps a connection per
//! tracked session, and this module keeps each connection's turn state.

use crate::events::Card;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// The protocol version this client speaks.
const VERSION: u64 = 1;
/// How long a call waits for its reply. Setup on a cold socket may take about 16 seconds.
/// A model turn is never waited on through a call.
const CALL_TIMEOUT: Duration = Duration::from_secs(45);
/// How long one frame may take to write.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// The largest frame this client reads. A history of a long session can be large. This stays
/// well above a normal transcript.
const MAX_FRAME: usize = 16 * 1024 * 1024;

/// Every jcode route triage offers or sends is a magpie routing group, spelled the way jcode's
/// own picker spells it. Nothing else, whatever credentials the daemon holds.
pub(crate) const ROUTE_PREFIX: &str = "magpie:group/";

/// The route a session moves to when it holds a choice outside the routing groups. It is the
/// group jcode's own config starts sessions on. A daemon without it refuses the switch, so the
/// turn fails loudly and never runs on another provider.
pub const FALLBACK_ROUTE: &str = "magpie:group/planner-top";

/// Whether `selector` names a magpie routing group.
pub fn is_route(selector: &str) -> bool {
    selector.strip_prefix(ROUTE_PREFIX).is_some_and(|group| !group.is_empty())
}

/// The URI prefix of a card whose source is a jcode session.
pub const SESSION_URI_PREFIX: &str = "jcode://session/";

/// The jcode session a card belongs to, from its `jcode://session/<sid>` source.
pub fn session_id(card: &Card) -> Option<&str> {
    card.source.uri.strip_prefix(SESSION_URI_PREFIX)
}

/// The socket triage's bridge listens on, `$XDG_RUNTIME_DIR/triage-jcode-api.sock`, or the same
/// path under the user's runtime directory when that variable is unset.
pub fn default_socket() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => PathBuf::from(dir).join("triage-jcode-api.sock"),
        None => PathBuf::from(format!("/run/user/{}/triage-jcode-api.sock", unsafe { libc::getuid() })),
    }
}

/// Where a session's turn stands, as the bridge reports it.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub enum Turn {
    /// The session has no running turn and none ended since this connection attached.
    #[default]
    Idle,
    Running,
    /// The turn ended. Holds whether it succeeded, the stop reason and the error text.
    Ended { success: bool, stop_reason: String, error: Option<String> },
}

/// What a connection knows about its one session.
#[derive(Default, Clone)]
struct Session {
    /// The attached session id.
    id: String,
    turn: Turn,
    /// The daemon's status word, such as `idle` or `running`.
    status: String,
    /// The last abnormal stop or error the bridge sent for the running turn.
    error: Option<String>,
}

impl Session {
    fn busy(&self) -> bool {
        !self.status.is_empty() && self.status != "idle"
    }
}

/// One connection to the bridge.
pub struct Client {
    link: Arc<Link>,
}

/// State shared with the reader thread.
struct Link {
    writer: Mutex<UnixStream>,
    next: AtomicU64,
    open: AtomicBool,
    pending: Mutex<HashMap<u64, mpsc::Sender<Result<Value, String>>>>,
    /// User-message request ids whose acceptance arrives as a `message_accepted` event.
    awaited: Mutex<VecDeque<u64>>,
    session: Mutex<Session>,
}

/// A history row of an attached session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// `user`, `assistant` or `tool`.
    pub role: String,
    pub content: String,
}

/// One provider route the daemon exposes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub model: String,
    pub provider: String,
    pub api_method: String,
    pub available: bool,
}

/// The runtime identity and routes of an attached session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeInfo {
    pub model: Option<String>,
    pub provider: Option<String>,
    pub effort: Option<String>,
    pub routes: Vec<Route>,
}

impl Client {
    /// Connect to `socket` and finish the version handshake.
    pub fn connect(socket: &Path) -> Result<Client, String> {
        let stream = UnixStream::connect(socket)
            .map_err(|error| format!("could not reach jcode at {}: {error}", socket.display()))?;
        stream.set_write_timeout(Some(WRITE_TIMEOUT)).map_err(|error| format!("jcode: {error}"))?;
        let reader = BufReader::new(stream.try_clone().map_err(|error| format!("jcode: {error}"))?);
        let link = Arc::new(Link {
            writer: Mutex::new(stream),
            next: AtomicU64::new(1),
            open: AtomicBool::new(true),
            pending: Mutex::new(HashMap::new()),
            awaited: Mutex::new(VecDeque::new()),
            session: Mutex::new(Session::default()),
        });
        let read_link = Arc::clone(&link);
        std::thread::Builder::new()
            .name("triage-jcode".to_owned())
            .spawn(move || read_link.read(reader))
            .map_err(|error| format!("jcode: {error}"))?;
        let client = Client { link };
        client.call(json!({
            "req": "hello",
            "min_version": VERSION,
            "max_version": VERSION,
            "client": "triage/0.1",
        }))?;
        Ok(client)
    }

    /// Whether the connection is still open.
    pub fn open(&self) -> bool {
        self.link.open.load(Ordering::SeqCst)
    }

    /// Send one request and wait for its reply.
    fn call(&self, request: Value) -> Result<Value, String> {
        self.exchange(request, false)
    }

    /// Send `request` and wait for the reply, or for `message_accepted` when the harness answers
    /// that event instead of a request reply.
    fn exchange(&self, request: Value, await_accept: bool) -> Result<Value, String> {
        if !self.open() {
            return Err("jcode connection closed".to_owned());
        }
        let id = self.link.next.fetch_add(1, Ordering::SeqCst);
        let mut frame = request;
        frame["v"] = json!(VERSION);
        frame["id"] = json!(id);
        let (tx, rx) = mpsc::channel();
        self.link.pending.lock().unwrap_or_else(|poison| poison.into_inner()).insert(id, tx);
        let line = format!("{frame}\n");
        let written = {
            let mut writer = self.link.writer.lock().unwrap_or_else(|poison| poison.into_inner());
            if await_accept {
                self.link.awaited.lock().unwrap_or_else(|poison| poison.into_inner()).push_back(id);
            }
            writer.write_all(line.as_bytes())
        };
        if let Err(error) = written {
            self.forget(id);
            self.link.open.store(false, Ordering::SeqCst);
            return Err(format!("jcode write failed: {error}"));
        }
        match rx.recv_timeout(CALL_TIMEOUT) {
            Ok(reply) => reply,
            Err(_) => {
                self.forget(id);
                Err(format!("jcode {} timed out", frame["req"].as_str().unwrap_or("call")))
            }
        }
    }

    /// Drop the waiter for `id` after a failed write or timeout.
    fn forget(&self, id: u64) {
        self.link.pending.lock().unwrap_or_else(|poison| poison.into_inner()).remove(&id);
        self.link
            .awaited
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .retain(|pending| *pending != id);
    }

    /// Create a session in `cwd` and attach to it. A read-only session is for an investigation
    /// and refuses tools that write. Returns its id.
    pub fn create(&self, cwd: &str, read_only: bool) -> Result<String, String> {
        let reply = self.call(json!({"req": "create_session", "working_dir": cwd, "read_only": read_only}))?;
        let id = reply["session"]["session_id"].as_str().unwrap_or_default().to_owned();
        if id.is_empty() {
            return Err("jcode created no session".to_owned());
        }
        self.note_attached(&reply);
        Ok(id)
    }

    /// Attach to an existing session and subscribe to its events.
    pub fn attach(&self, sid: &str) -> Result<(), String> {
        let reply = self.call(json!({"req": "attach_session", "session_id": sid}))?;
        self.note_attached(&reply);
        Ok(())
    }

    fn note_attached(&self, reply: &Value) {
        let mut session = self.link.session.lock().unwrap_or_else(|poison| poison.into_inner());
        session.id = reply["session"]["session_id"].as_str().unwrap_or_default().to_owned();
        session.status = reply["session"]["status"].as_str().unwrap_or_default().to_owned();
        session.turn = if session.busy() { Turn::Running } else { Turn::Idle };
    }

    /// Detach from the session, leaving it running in the daemon.
    pub fn detach(&self, sid: &str) -> Result<(), String> {
        self.call(json!({"req": "detach_session", "session_id": sid})).map(|_| ())
    }

    /// Send a prompt. `images` are MIME type and base64 pairs.
    pub fn send(&self, sid: &str, text: &str, images: &[(String, String)], no_reply: bool) -> Result<(), String> {
        let images: Vec<Value> = images.iter().map(|(mime, data)| json!([mime, data])).collect();
        let request = json!({
            "req": "send_message",
            "session_id": sid,
            "content": text,
            "images": images,
            "no_reply": no_reply,
        });
        if no_reply {
            self.call(request).map(|_| ())
        } else {
            self.exchange(request, true).map(|_| ())
        }
    }

    /// The session's history.
    pub fn history(&self, sid: &str) -> Result<Vec<Message>, String> {
        let reply = self.call(json!({"req": "get_history", "session_id": sid}))?;
        Ok(reply["messages"]
            .as_array()
            .map(|messages| {
                messages
                    .iter()
                    .map(|message| Message {
                        role: message["role"].as_str().unwrap_or_default().to_owned(),
                        content: message["content"].as_str().unwrap_or_default().to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Switch the session to `selector`.
    pub fn set_model(&self, sid: &str, selector: &str) -> Result<(), String> {
        self.call(json!({"req": "set_model", "session_id": sid, "model": selector})).map(|_| ())
    }

    /// Set the session's reasoning effort. The daemon refuses an effort its model lacks.
    pub fn set_effort(&self, sid: &str, effort: &str) -> Result<(), String> {
        self.call(json!({"req": "set_reasoning_effort", "session_id": sid, "effort": effort})).map(|_| ())
    }

    /// The session's runtime identity and routes.
    pub fn runtime_info(&self, sid: &str) -> Result<RuntimeInfo, String> {
        let reply = self.call(json!({"req": "get_runtime_info", "session_id": sid}))?;
        Ok(RuntimeInfo {
            model: reply["model"].as_str().map(str::to_owned),
            provider: reply["provider"].as_str().map(str::to_owned),
            effort: reply["reasoning_effort"].as_str().map(str::to_owned),
            routes: reply["routes"]
                .as_array()
                .map(|routes| {
                    routes
                        .iter()
                        .filter_map(|route| {
                            Some(Route {
                                model: route["model"].as_str()?.to_owned(),
                                provider: route["provider"].as_str()?.to_owned(),
                                api_method: route["api_method"].as_str()?.to_owned(),
                                available: route["available"].as_bool().unwrap_or(false),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    /// Hide a session from jcode's default list. Its transcript stays on disk.
    pub fn archive(&self, sid: &str) -> Result<(), String> {
        self.call(json!({"req": "archive_session", "session_id": sid})).map(|_| ())
    }

    /// Cancel the session's running turn.
    pub fn cancel(&self, sid: &str) -> Result<(), String> {
        self.call(json!({"req": "cancel", "session_id": sid})).map(|_| ())
    }

    /// The attached session's turn state.
    pub fn turn(&self) -> Turn {
        self.link.session.lock().unwrap_or_else(|poison| poison.into_inner()).turn.clone()
    }

    /// Whether the daemon reports a turn running for the attached session.
    pub fn busy(&self) -> bool {
        self.link.session.lock().unwrap_or_else(|poison| poison.into_inner()).busy()
    }

    /// Mark the turn as ours before its first event.
    pub fn expect_turn(&self) {
        let mut session = self.link.session.lock().unwrap_or_else(|poison| poison.into_inner());
        session.turn = Turn::Running;
        session.error = None;
    }
}

impl Link {
    fn read(&self, mut reader: BufReader<UnixStream>) {
        loop {
            let mut line = Vec::new();
            let read = reader.by_ref().take(MAX_FRAME as u64).read_until(b'\n', &mut line);
            match read {
                Ok(0) => break,
                Ok(n) if n == MAX_FRAME && !line.ends_with(b"\n") => {
                    eprintln!("triage: jcode: frame over {MAX_FRAME} bytes, dropping the connection");
                    break;
                }
                Ok(_) => {}
                Err(error) => {
                    eprintln!("triage: jcode: read {error}");
                    break;
                }
            }
            if let Ok(frame) = serde_json::from_slice::<Value>(&line) {
                self.route(frame);
            }
        }
        self.open.store(false, Ordering::SeqCst);
        // A call waiting on a reply that can never come fails now instead of at its timeout.
        let pending = std::mem::take(&mut *self.pending.lock().unwrap_or_else(|poison| poison.into_inner()));
        for waiter in pending.into_values() {
            let _ = waiter.send(Err("jcode connection closed".to_owned()));
        }
    }

    fn route(&self, frame: Value) {
        if let Some(id) = frame.get("reply_to").and_then(Value::as_u64) {
            self.awaited
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .retain(|pending| *pending != id);
            let waiter = self.pending.lock().unwrap_or_else(|poison| poison.into_inner()).remove(&id);
            if let Some(waiter) = waiter {
                let reply = if frame["ev"] == "error" {
                    Err(format!("jcode: {}", frame["message"].as_str().unwrap_or("request failed")))
                } else {
                    Ok(frame)
                };
                let _ = waiter.send(reply);
            }
            return;
        }
        let mut session = self.session.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(id) = frame["session_id"].as_str()
            && !session.id.is_empty()
            && id != session.id
        {
            return;
        }
        match frame["ev"].as_str().unwrap_or_default() {
            "attached" => {
                session.status = frame["session"]["status"].as_str().unwrap_or_default().to_owned();
                if session.busy() {
                    session.turn = Turn::Running;
                }
            }
            "message_accepted" => {
                session.turn = Turn::Running;
                session.status = "running".to_owned();
                let id = self.awaited.lock().unwrap_or_else(|poison| poison.into_inner()).pop_front();
                drop(session);
                if let Some(id) = id
                    && let Some(waiter) =
                        self.pending.lock().unwrap_or_else(|poison| poison.into_inner()).remove(&id)
                {
                    let _ = waiter.send(Ok(frame.clone()));
                }
            }
            "turn_stopped" => {
                session.error = Some(frame["message"].as_str().unwrap_or_default().to_owned());
            }
            "turn_done" => {
                let stop_reason = frame["stop_reason"].as_str().unwrap_or_default().to_owned();
                session.turn = Turn::Ended {
                    success: frame["success"].as_bool().unwrap_or(false),
                    stop_reason,
                    error: session.error.take(),
                };
                session.status = "idle".to_owned();
            }
            "error" => {
                session.error = Some(frame["message"].as_str().unwrap_or_default().to_owned());
            }
            _ => {}
        }
    }
}

/// The newest nonempty assistant text after the last user message. That text is the turn's
/// reply, and tool output before it is skipped.
pub fn last_reply(history: &[Message]) -> Option<String> {
    let start = history.iter().rposition(|message| message.role == "user").map_or(0, |index| index + 1);
    let reply = history[start..]
        .iter()
        .filter(|message| message.role == "assistant")
        .map(|message| message.content.trim())
        .filter(|content| !content.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    (!reply.is_empty()).then_some(reply)
}

/// The number of user messages in `history`.
pub fn user_turns(history: &[Message]) -> usize {
    history.iter().filter(|message| message.role == "user").count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(role: &str, content: &str) -> Message {
        Message { role: role.to_owned(), content: content.to_owned() }
    }

    #[test]
    fn last_reply_skips_tool_output_and_older_turns() {
        let history = vec![
            message("user", "first"),
            message("assistant", "old reply"),
            message("user", "second"),
            message("assistant", "thinking out loud"),
            message("tool", "tool output"),
            message("assistant", "final answer"),
        ];
        assert_eq!(last_reply(&history).as_deref(), Some("thinking out loud\n\nfinal answer"));
    }

    #[test]
    fn last_reply_is_none_before_the_turn_answers() {
        let history = vec![message("user", "only a prompt"), message("tool", "output")];
        assert_eq!(last_reply(&history), None);
    }

    #[test]
    fn user_turns_counts_prompts() {
        let history = vec![message("user", "a"), message("assistant", "b"), message("user", "c")];
        assert_eq!(user_turns(&history), 2);
    }
}
