//! Triage's ompsdk sessions. The ompsdk daemon runs each one as an omp session in its triage pool.
//! Triage starts them, answers their questions and plan reviews, turns their replies into
//! cards, and keeps what the poll loop needs in `ompsdk-sessions.json` beside the database.

mod audit;
mod bookkeeping;
pub(crate) use audit::run_audit;

use super::{
    DEFAULT_SESSION, Launch, Peek, Start, TickReport, answers_of, brief_heading, brief_opening, default_executor_effort,
    dispatch_prompt, finish_cards, workdir, record_swipe, reply_turn, report_request, shell_quote, spoken,
    reply_has_card, supersede_info_cards, trail, turn_card,
};
use crate::db::Db;
use crate::events::{self, Answer, AnswerReq, Card, CardOption, CardQuestion, CardStatus, Kind, Source, Star};
use crate::omp;
use crate::ompsdk::{self, Client, Elicitation, Turn};
use crate::tmux;
use crate::uploads::Upload;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Continuation prompts a reply without a status line earns before triage reports it anyway.
pub(super) const MAX_CONTINUES: u32 = 5;
/// Polls an ended turn may read as unfinished in its transcript before its session counts as cut.
/// A turn the daemon still runs is never cut, however long it takes.
const RUNNING_TICKS: u32 = 30;
/// Tries a plan-into auto-approval gets before its plan falls back to a card. With the waits
/// of `CALL_WAIT_MS` a busy pool has about ten minutes to take it.
const APPROVE_TRIES: u32 = 8;
/// First and longest wait after a failed connect or state read, in ms.
const CONNECT_WAIT_MS: (i64, i64) = (1_000, 60_000);
/// First and longest wait after a daemon call for one session failed, in ms.
const CALL_WAIT_MS: (i64, i64) = (5_000, 600_000);
/// First and longest wait before a session cut again soon after a revive gets its next revive, in ms.
const CUT_WAIT_MS: (i64, i64) = (60_000, 1_800_000);
/// Work between two cuts that clears the count of revives in a row, in ms.
const CUT_RESET_MS: i64 = 1_800_000;
/// Revives in a row a session gets before triage stops and reports it.
const MAX_CUTS: u32 = 5;
/// First and longest wait before a handed-over session resumes once its CLI lets go, in ms.
const ADOPT_WAIT_MS: (i64, i64) = (1_000, 30_000);
/// First and longest wait before a card action runs again after the daemon or its pool failed it, in ms.
const ACTION_WAIT_MS: (i64, i64) = if cfg!(test) { (5, 20) } else { (2_000, 60_000) };
/// How long a card action keeps trying. It outlasts the daemon's check for a wedged pool.
const ACTION_BUDGET: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 900 });
/// The answers a plan review takes, as `acp-agent.ts` spells them.
const PLAN_APPROVE: &str = "Approve and execute";
const PLAN_REFINE: &str = "Refine plan";
/// The prompt that resumes a session cut mid-turn.
pub(super) const CUT_PROMPT: &str = "Continue where you stopped.";

/// What a session hears once its plan is approved. omp's ACP approval only says that the plan
/// is approved. A session that carries the planner's turns can read its own plan as the
/// result. It then hands the work back instead of doing it.
const PLAN_HANDOFF: &str = "Triage approved the plan. You carry it out yourself, in this session, and no other model or session picks the work up. Read the plan file and do every step in order, with the choices it already made. Do not plan again and do not ask for approval. Read the plan once more before your final report and confirm that each step is done or blocked.";

/// What a session hears when its report leaves a step open. That step gets one more turn
/// before Triage shows the card.
pub(super) const RECHECK_PROMPT: &str = "Triage held your report back because it leaves a step open. Nick has not seen it. You are the session that carries out this brief, and no other model or session picks the work up.\n\nGo through every `Remaining:` line and the `Recommended action:` line.\n\n- If your brief and instructions allow the step, do it now. An approved plan is such a step. If you have not proposed your plan yet, propose it.\n- If the requested outcome does not need the step, such as an extra check or an improvement, take it off those lines and name it in the summary only.\n- If something outside this session blocks the step, such as an approval Nick owns or access the session lacks, keep the line and say what blocks it. Never work around a blocker.\n- A check that waits on a later event belongs on `Pending verification:`, never on `Remaining:`. When such checks are all that is left, the report is `ENVOY_STATUS: complete`.\n\nThen send the whole final report again, in the same format, starting with the ENVOY_STATUS line.";
/// What the next prompt opens with in a session reopened from a transcript omp had stopped saving.
const UNSAVED_PROMPT: &str = "This session was reopened from its saved transcript. omp had stopped saving it, and work you did after that may be gone from your memory. Check what is already done before you repeat a step.\n\n";

/// The wait before try `tries` of a step that failed, in ms. It doubles from the first wait up
/// to the longest. Up to a quarter more is added at random, which keeps sessions that failed
/// together from trying again together.
pub(super) fn wait_ms((first, longest): (i64, i64), tries: u32) -> i64 {
    let wait = first.saturating_mul(1 << tries.saturating_sub(1).min(30)).min(longest);
    let random = std::collections::hash_map::RandomState::new().hash_one(tries);
    wait + (random % (wait as u64 / 4 + 1)) as i64
}

/// What the ompsdk poll remembers between polls. The server keeps it apart from the pane
/// tracker, so a call that waits on a busy pool never holds up the rest of the inbox poll.
#[derive(Default)]
pub struct Memo {
    /// Connection id of the last poll. A new id means a reconnect, which has bound no session yet.
    connection: Option<u64>,
    /// Whether the next poll asks the daemon which sessions it still holds.
    recheck: bool,
    /// Failed connects or state reads in a row, and the earliest next poll.
    failures: u32,
    retry_at_ms: i64,
    /// Polls each ended turn has read as unfinished.
    running: HashMap<String, u32>,
    /// Failed daemon calls in a row and the earliest next try, by session id. A session cut
    /// again soon after a revive waits here as well.
    waits: HashMap<String, (u32, i64)>,
    /// Failed plan-into auto-approvals and the earliest next try, by plan card id.
    approve_tries: HashMap<String, (u32, i64)>,
}

impl Memo {
    /// Drive the ompsdk sessions triage holds and return the number of cards written.
    pub fn tick(&mut self, db: &Db, launch: &Launch) -> TickReport {
        TickReport {
            written: tick(self, db, launch, events::now_ms()),
        }
    }
}

/// One tracked ompsdk session, as `ompsdk-sessions.json` keeps it. The file is what brings a
/// session back after triage, the daemon or its pool restarts.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Entry {
    sid: String,
    cwd: String,
    /// The brief the session works on. A continuation names it.
    brief: String,
    title: String,
    /// What a plan-into launch approves its plan with.
    plan_into: Option<PlanInto>,
    /// Continuation prompts sent since the session last got a brief.
    continues: u32,
    /// Whether a report with a step left open already went back to the session once. The flag
    /// survives a restart, and a new brief clears it.
    rechecked: bool,
    /// Whether the daemon holds the session for triage.
    loaded: bool,
    /// Whether the session's turn was cut. The poll reopens the session and sends the cut prompt.
    cut: bool,
    /// Whether a cut session waits for the user before the poll reopens it. A session cut
    /// while a question was open waits for the answer and costs the pool nothing until then.
    parked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    audit_cut: Option<String>,
    /// Whether the session still plans. omp keeps plan mode in memory only, and a revive sets it again.
    planning: bool,
    /// The model and effort an approved plan runs on. A revive sets them again.
    executor: Option<PlanInto>,
    /// The answers the user gave since the session's last new question. A revive repeats them,
    /// because a cut may have dropped them.
    answers: Vec<Said>,
    /// Revives in a row with less than `CUT_RESET_MS` of work between them, and when the last one was sent.
    cuts: u32,
    revived_ms: i64,
    /// The transcript's length in bytes just before the last revive prompt went out.
    revived_len: u64,
    /// Whether the daemon must still let the session go, and whether triage then forgets it.
    closing: bool,
    forget: bool,
    /// Whether triage took this session over from a CLI. It stays set, and a session with no brief
    /// and this flag owes no report.
    handed_over: bool,
    /// Whether triage still has to resume the handed-over session, which waits for its CLI to exit.
    adopting: bool,
    /// The message a handed-over session gets first. Cleared once sent.
    next: Option<String>,
}

impl Entry {
    /// Whether the poll has work for the session. A parked session waits for the user.
    fn polled(&self) -> bool {
        self.closing || (!self.parked && (self.loaded || self.cut))
    }
}

/// One answer the user gave.
#[derive(Clone, Serialize, Deserialize)]
struct Said {
    /// The elicitation the answer is for.
    key: String,
    /// The answer in words, as the cut prompt repeats it.
    text: String,
    /// The answer to send once its question is open on the connection again. None once it was sent.
    queued: Option<Queued>,
}

/// An answer given while its question was out of reach.
#[derive(Clone, Serialize, Deserialize)]
enum Queued {
    Ask(Vec<Answer>),
    Approve,
    Refine(String),
}

#[derive(Clone, Serialize, Deserialize)]
struct PlanInto {
    model: Option<String>,
    thinking: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    sessions: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    intents: Vec<audit::Intent>,
}

/// Serializes the read-modify-write of the state file across the poll and the card actions.
static STATE_LOCK: Mutex<()> = Mutex::new(());
/// Counts the writes of the state file. The poll reads a session again when a card action wrote since its read.
static STATE_REV: AtomicU64 = AtomicU64::new(0);

fn state_path(db: &Db) -> PathBuf {
    db.path().with_file_name("ompsdk-sessions.json")
}

fn load(db: &Db) -> Result<State, String> {
    match fs::read(state_path(db)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| format!("ompsdk state: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(error) => Err(format!("ompsdk state: {error}")),
    }
}

/// Apply `change` to the state under the lock, then write the state back in one rename.
fn edit<R>(db: &Db, change: impl FnOnce(&mut State) -> R) -> Result<R, String> {
    edit_state(db, false, change)
}

fn edit_state<R>(db: &Db, durable: bool, change: impl FnOnce(&mut State) -> R) -> Result<R, String> {
    let _guard = STATE_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    let mut state = load(db)?;
    let result = change(&mut state);
    let path = state_path(db);
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(&state).map_err(|error| error.to_string())?;
    use std::io::Write;
    (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temp)?;
        file.write_all(&bytes)?;
        if durable { file.sync_all()?; }
        fs::rename(&temp, &path)?;
        if durable { fs::File::open(path.parent().unwrap_or(Path::new(".")))?.sync_all()?; }
        Ok(())
    })().map_err(|error| format!("ompsdk state: {error}"))?;
    STATE_REV.fetch_add(1, Ordering::SeqCst);
    Ok(result)
}

fn lookup(db: &Db, sid: &str) -> Option<Entry> {
    load(db).ok()?.sessions.into_iter().find(|entry| entry.sid == sid)
}

/// Whether triage still tracks session `sid`.
pub(super) fn tracked(db: &Db, sid: &str) -> bool {
    lookup(db, sid).is_some()
}

/// Whether `path` is the transcript of a session triage tracks.
pub(super) fn tracks_transcript(db: &Db, path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    load(db).is_ok_and(|state| state.sessions.iter().any(|entry| name.ends_with(&format!("_{}.jsonl", entry.sid))))
}

/// Take a live CLI session into the pool. The poll resumes it once the CLI lets go of its lease.
/// `next` is the message it gets first, or none to resume it with no message. A CLI that is still
/// open can ask again, and one reopened outside triage can hand over a session triage only remembers.
pub(super) fn hand_over(
    db: &Db,
    launch: &Launch,
    sid: &str,
    cwd: &str,
    title: &str,
    planning: bool,
    next: Option<String>,
) -> Result<(), String> {
    socket(launch)?;
    audit::available(db, sid)?;
    transcript_of(sid).ok_or("transcript not found")?;
    let mut entry = Entry {
        sid: sid.to_owned(),
        cwd: workdir(cwd)?,
        title: title.to_owned(),
        planning,
        cut: true,
        handed_over: true,
        adopting: true,
        next,
        ..Entry::default()
    };
    edit(db, |state| {
        if let Some(index) = state.sessions.iter().position(|known| known.sid == sid) {
            if state.sessions[index].loaded {
                return Err("session is already in the pool".to_owned());
            }
            let known = state.sessions.remove(index);
            entry.next = entry.next.take().or(known.next);
        }
        state.sessions.push(entry);
        Ok(())
    })?
}

/// A session handed over with no brief has no brief to report against.
fn briefless(entry: &Entry) -> bool {
    entry.handed_over && entry.brief.is_empty()
}

fn update(db: &Db, sid: &str, change: impl FnOnce(&mut Entry)) -> Result<(), String> {
    edit(db, |state| {
        if let Some(entry) = state.sessions.iter_mut().find(|entry| entry.sid == sid) {
            change(entry);
        }
    })
}
fn rebuilt(card: &Card, sid: &str) -> Result<Entry, String> {
    Ok(Entry {
        sid: sid.to_owned(),
        cwd: workdir(&card.source.cwd)?,
        title: card.source.label.clone(),
        ..Entry::default()
    })
}

fn adopt(db: &Db, card: &Card, sid: &str) -> Result<Entry, String> {
    audit::available(db, sid)?;
    if let Some(entry) = lookup(db, sid) {
        return Ok(entry);
    }
    if held_elsewhere(sid)? {
        return Err("session is held by another omp".to_owned());
    }
    let entry = rebuilt(card, sid)?;
    edit(db, |state| {
        if !state.sessions.iter().any(|known| known.sid == sid) {
            state.sessions.push(entry.clone());
        }
    })?;
    Ok(entry)
}

/// The socket the ompsdk engine reaches the daemon on.
fn socket(launch: &Launch) -> Result<&Path, String> {
    launch
        .ompsdk_socket
        .as_deref()
        .ok_or_else(|| "ompsdk engine has no daemon socket".to_owned())
}

/// The transcript omp keeps for session `sid`, which sits at `sessions/<cwd>/<stamp>_<sid>.jsonl`.
pub(super) fn transcript_of(sid: &str) -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("HOME")?).join(".omp/agent/sessions");
    let suffix = format!("_{sid}.jsonl");
    fs::read_dir(root).ok()?.flatten().find_map(|dir| {
        fs::read_dir(dir.path())
            .ok()?
            .flatten()
            .map(|file| file.path())
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with(&suffix))
            })
    })
}

/// The length in bytes of the session's transcript.
fn transcript_len(sid: &str) -> Option<u64> {
    Some(fs::metadata(transcript_of(sid)?).ok()?.len())
}

/// Whether the transcript never took the last revive prompt, which means omp stopped saving the session.
fn unsaved(entry: &Entry) -> bool {
    entry.revived_len > 0 && transcript_len(&entry.sid) == Some(entry.revived_len)
}

/// Match the provider's reason, not an outer error quoting it after retries ran out.
pub(crate) fn is_mid_reply_loss(message: &str) -> bool {
    let Some((provider, reason)) = message.split_once(": ") else { return false };
    !provider.starts_with("Retry budget exhausted")
        && (reason == "connection lost mid-reply" || reason.starts_with("connection lost mid-reply ("))
}

fn transcript_refs(sid: &str) -> Vec<String> {
    transcript_of(sid)
        .map(|path| path.display().to_string())
        .into_iter()
        .collect()
}

fn card_source(entry: &Entry) -> Source {
    let label = if entry.title.is_empty() {
        entry.sid.chars().take(8).collect()
    } else {
        entry.title.clone()
    };
    Source {
        uri: format!("{}{}", ompsdk::SESSION_URI_PREFIX, entry.sid),
        label,
        cwd: entry.cwd.clone(),
        pane: None,
        target: None,
    }
}

/// The tracked sessions at work. A turn runs and no question waits on the user.
pub(super) fn working(db: &Db, launch: &Launch) -> Vec<Source> {
    let Some(socket) = launch.ompsdk_socket.as_deref() else {
        return Vec::new();
    };
    let Ok(state) = load(db) else {
        return Vec::new();
    };
    let live: Vec<&Entry> = state.sessions.iter().filter(|entry| entry.polled() && !entry.closing).collect();
    // Only a tracked session needs the daemon. An inbox with none opens no connection here.
    if live.is_empty() {
        return Vec::new();
    }
    let Ok(client) = ompsdk::client(socket) else {
        return Vec::new();
    };
    live.into_iter()
        .filter(|entry| client.turn(&entry.sid) == Turn::Running && client.elicitations(&entry.sid).is_empty())
        .map(card_source)
        .collect()
}

fn prompt_blocks(text: &str, image: Option<&Upload>) -> Value {
    let mut blocks = vec![json!({"type": "text", "text": text})];
    if let Some(image) = image {
        blocks.push(json!({"type": "image", "mimeType": image.media_type, "data": image.base64}));
    }
    Value::Array(blocks)
}

/// One question an ask elicitation carries, read from its schema the way `acp-agent.ts` writes it.
pub(super) struct Question {
    pub(super) key: String,
    pub(super) text: String,
    pub(super) multi: bool,
    /// Each option's value, label and description.
    pub(super) options: Vec<(String, String, Option<String>)>,
    /// Option values the schema `default` names, which omp shows as recommended or checked.
    pub(super) recommended: Vec<String>,
    /// The custom-text field, present when the dialog offers Other.
    pub(super) other: Option<String>,
    /// A lone checkbox or a booldeck card, which omp takes as a JSON boolean.
    pub(super) boolean: bool,
}

pub(super) fn questions(schema: &Value) -> Vec<Question> {
    let Some(properties) = schema["properties"].as_object() else {
        return Vec::new();
    };
    let mut keys: Vec<&String> = properties.keys().filter(|key| !key.ends_with("__other")).collect();
    keys.sort_by_key(|key| (question_rank(key), key.to_string()));
    keys.into_iter()
        .map(|key| {
            let property = &properties[key];
            let boolean = property["type"] == "boolean";
            let multi_choices = property["items"]["anyOf"].as_array();
            let choices = if boolean {
                let mut choices = vec![
                    json!({"const": "true", "title": "Yes"}),
                    json!({"const": "false", "title": "No"}),
                ];
                // A booldeck card is optional and has no default. Its empty value leaves it unanswered.
                let required = schema["required"].as_array().is_some_and(|required| required.iter().any(|name| name == key));
                if property["default"].is_null() && !required {
                    choices.push(json!({"const": "", "title": "Skip"}));
                }
                choices
            } else {
                multi_choices
                    .or_else(|| property["oneOf"].as_array())
                    .cloned()
                    .unwrap_or_default()
            };
            let other = format!("{key}__other");
            let recommended = match &property["default"] {
                Value::String(value) => vec![value.clone()],
                Value::Bool(value) => vec![value.to_string()],
                Value::Array(values) => values.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
                _ => Vec::new(),
            };
            Question {
                key: key.clone(),
                text: property["title"].as_str().unwrap_or_default().to_owned(),
                multi: multi_choices.is_some(),
                boolean,
                options: choices
                    .iter()
                    .map(|choice| {
                        let value = choice["const"].as_str().unwrap_or_default();
                        let title = choice["title"].as_str().map(str::trim).filter(|title| !title.is_empty());
                        (
                            value.to_owned(),
                            title.unwrap_or(value).to_owned(),
                            choice["description"].as_str().map(str::to_owned),
                        )
                    })
                    .collect(),
                recommended,
                other: properties.contains_key(&other).then_some(other),
            }
        })
        .collect()
}

/// Ask-tool questions sort by their `q<N>` number; form fields follow by name.
fn question_rank(key: &str) -> u32 {
    key.strip_prefix('q').and_then(|rest| rest.parse().ok()).unwrap_or(u32::MAX)
}

/// Whether an elicitation is a plan review, the select that offers Approve and execute.
pub(super) fn is_plan_review(schema: &Value) -> bool {
    schema["properties"]["value"]["enum"]
        .as_array()
        .is_some_and(|choices| choices.iter().any(|choice| choice == PLAN_APPROVE))
}

/// The key of the plan review a session's agent waits on. omp keeps an earlier review open
/// when the agent proposes again, and the daemon numbers its requests in the order they came.
fn live_review(open: &[Elicitation]) -> Option<String> {
    open.iter()
        .enumerate()
        .filter(|(_, elicitation)| is_plan_review(&elicitation.schema))
        .max_by_key(|(at, elicitation)| (request_number(&elicitation.key()), *at))
        .map(|(_, elicitation)| elicitation.key())
}

/// The number a request id ends in, or 0 when it ends in none.
fn request_number(key: &str) -> u64 {
    let digits = key.len() - key.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    key[key.len() - digits..].parse().unwrap_or(0)
}

fn card_id(sid: &str, elicitation: &Elicitation) -> String {
    let kind = if is_plan_review(&elicitation.schema) { "plan" } else { "ask" };
    format!("{kind}:ompsdk:{sid}:{}", elicitation.key())
}

fn question_options(question: &Question) -> Vec<CardOption> {
    question
        .options
        .iter()
        .map(|(value, label, description)| CardOption {
            label: label.clone(),
            description: description.clone(),
            recommended: question.recommended.contains(value),
            ..CardOption::default()
        })
        .collect()
}

/// The HTML form an elicitation came from, read from the session's pending ask call. Only a form
/// whose field names are the schema's question keys counts.
fn form_of(sid: &str, asked: &[Question]) -> Option<(Vec<omp::Question>, omp::HtmlAskForm)> {
    let call = omp::pending_ask(&transcript_of(sid)?).ok()??;
    let form = call.form?;
    let mut ids: Vec<&str> = call.questions.iter().map(|question| question.id.as_str()).collect();
    let mut keys: Vec<&str> = asked.iter().map(|question| question.key.as_str()).collect();
    ids.sort_unstable();
    keys.sort_unstable();
    (ids == keys).then_some((call.questions, form))
}

/// The card for one open elicitation, a plan review or a question.
fn prompt_card(entry: &Entry, elicitation: &Elicitation) -> Card {
    let refs = transcript_refs(&entry.sid);
    let tool_call_id = Some(elicitation.key());
    if is_plan_review(&elicitation.schema) {
        let name = if entry.title.is_empty() { "plan" } else { entry.title.as_str() };
        let body = plan_body(&entry.sid, &elicitation.message).unwrap_or_else(|| elicitation.message.clone());
        return Card {
            id: card_id(&entry.sid, elicitation),
            kind: Kind::Plan,
            priority: 1,
            created_ms: events::now_ms(),
            source: card_source(entry),
            title: format!("Plan ready: {name}"),
            star: Star::default(),
            options: vec![
                CardOption {
                    label: "Approve".to_owned(),
                    recommended: true,
                    ..CardOption::default()
                },
                CardOption {
                    label: "Refine".to_owned(),
                    ..CardOption::default()
                },
            ],
            allow_other: true,
            questions: Vec::new(),
            body: Some(omp::redact_credentials(&body)),
            refs,
            level: None,
            tool_call_id,
            record_only: false,
            gate: None,
            report_due: false,
            engine: Some("ompsdk".to_owned()),
            status: Some(CardStatus::PlanReady),
            checks: Vec::new(),
            files: Vec::new(),
        };
    }
    let asked = questions(&elicitation.schema);
    let first = asked.first();
    let form = form_of(&entry.sid, &asked);
    // A question whose form omp already wrote to the transcript shows the way a tmux card does.
    let field = |question: &Question| {
        form.as_ref()?.0.iter().find(|field| field.id == question.key)
    };
    let (title, star) = match (first, &form) {
        (None, _) => (elicitation.message.clone(), Star::default()),
        (Some(question), Some((_, form))) => match field(question) {
            Some(field) => super::html_card(field, form, asked.len() > 1),
            None => (
                question.text.clone(),
                Star {
                    task: question.text.clone(),
                    ..Star::default()
                },
            ),
        },
        (Some(question), None) => (
            question.text.clone(),
            Star {
                task: question.text.clone(),
                ..Star::default()
            },
        ),
    };
    let options_of = |question: &Question| {
        let mut options = question_options(question);
        // A booldeck card names its own sides, which its schema leaves out.
        if question.boolean && question.recommended.is_empty() && let Some(field) = field(question) {
            for (option, named) in options.iter_mut().zip(&field.options) {
                option.label.clone_from(&named.label);
            }
        }
        options
    };
    Card {
        id: card_id(&entry.sid, elicitation),
        kind: Kind::Ask,
        priority: 1,
        created_ms: events::now_ms(),
        source: card_source(entry),
        title,
        star,
        options: first.map(options_of).unwrap_or_default(),
        allow_other: first.is_none_or(|question| question.other.is_some() || question.options.is_empty()),
        questions: if asked.len() > 1 || first.is_some_and(|question| question.multi) {
            asked
                .iter()
                .enumerate()
                .map(|(index, question)| match field(question) {
                    Some(field) => {
                        let (label, star) = super::html_step(field);
                        CardQuestion {
                            label,
                            question: question.text.clone(),
                            options: options_of(question),
                            allow_other: question.other.is_some() || question.options.is_empty(),
                            star: Some(star),
                            multi: question.multi,
                        }
                    }
                    None => CardQuestion {
                        label: format!("Question {}", index + 1),
                        question: question.text.clone(),
                        options: options_of(question),
                        allow_other: question.other.is_some() || question.options.is_empty(),
                        star: None,
                        multi: question.multi,
                    },
                })
                .collect()
        } else {
            Vec::new()
        },
        body: None,
        refs,
        level: None,
        tool_call_id,
        record_only: false,
        gate: None,
        report_due: false,
        engine: Some("ompsdk".to_owned()),
        status: Some(CardStatus::Waiting),
        checks: Vec::new(),
        files: Vec::new(),
    }
}

/// The plan file a plan review asks about, in full. omp's ACP agent holds the propose call open
/// until the review is answered, so the transcript names no plan file yet, and the review
/// message carries only the title and the plan's first 12 lines. The plan is the markdown file
/// in the session's `local/` directory that begins with those lines. The title's
/// `<slug>-plan.md` is tried first, then the others newest first.
fn plan_body(sid: &str, message: &str) -> Option<String> {
    let (head, preview) = message.split_once("\n\n")?;
    let preview = preview.strip_suffix("\n…").unwrap_or(preview);
    // omp keeps the plan for title `<slug>` or `<slug>-plan` at `local://<slug>-plan.md`.
    let slug_file = head
        .strip_prefix("Approve plan \"")
        .and_then(|rest| rest.strip_suffix("\" and start implementation?"))
        .map(|title| format!("{}-plan.md", title.strip_suffix("-plan").unwrap_or(title)));
    let local = transcript_of(sid)?.with_extension("").join("local");
    let mut plans: Vec<_> = fs::read_dir(local)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|extension| extension == "md"))
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            let named = entry.file_name().to_str() == slug_file.as_deref();
            Some((!named, std::cmp::Reverse(modified), entry.path()))
        })
        .collect();
    plans.sort();
    plans.into_iter().find_map(|(_, _, path)| {
        let text = fs::read_to_string(path).ok()?;
        // omp cuts the preview the same way: the first 12 pieces between `\n`s.
        (text.split('\n').take(12).collect::<Vec<_>>().join("\n") == preview).then_some(text)
    })
}

/// The info card for a turn that ended. Its id names the turn by its transcript entry.
fn report_card(
    db: &Db,
    entry: &Entry,
    entry_id: &str,
    transcript: &str,
    text: String,
    report: Option<String>,
    failed: bool,
) -> Card {
    let key = format!("ompsdk:{}", entry.sid);
    let (star, investigation) = trail(db, &key, 0);
    let source = card_source(entry);
    let briefed_ms = db
        .pane_launch_since(&key, 0)
        .ok()
        .flatten()
        .map_or(0, |(_, swipe)| swipe.at_ms);
    let owed = !briefless(entry) && !db.reported_since(&source.uri, briefed_ms).unwrap_or(false);
    let mut turn = reply_turn(text, report, investigation, owed);
    if failed {
        turn.report_due = false;
        turn.action.clear();
        turn.status = CardStatus::Incomplete;
        turn.level = "warn";
    }
    let mut card = turn_card(
        format!("done:ompsdk:{}:{entry_id}", entry.sid),
        source,
        vec![transcript.to_owned()],
        star,
        turn,
    );
    card.engine = Some("ompsdk".to_owned());
    card
}

pub(super) fn tick(memo: &mut Memo, db: &Db, launch: &Launch, now: i64) -> usize {
    let Some(socket) = launch.ompsdk_socket.as_deref() else {
        return 0;
    };
    if now < memo.retry_at_ms {
        return 0;
    }
    let revision = STATE_REV.load(Ordering::SeqCst);
    let state = match load(db) {
        Ok(state) => state,
        Err(error) => {
            backoff(memo, now, &error);
            return 0;
        }
    };
    let work: Vec<Entry> = state.sessions.into_iter().filter(|e| e.polled() && !state.intents.iter().any(|i| i.sid == e.sid)).collect();
    if work.is_empty() {
        return 0;
    }
    let client = match ompsdk::client(socket) {
        Ok(client) => client,
        Err(error) => {
            backoff(memo, now, &error);
            return 0;
        }
    };
    let mut written = 0;
    if memo.connection != Some(client.id) || memo.recheck {
        let held = match client.held() {
            Ok(held) => held,
            Err(error) => {
                backoff(memo, now, &error);
                return 0;
            }
        };
        memo.connection = Some(client.id);
        memo.recheck = false;
        memo.failures = 0;
        // A restart of the daemon or its pool took these sessions and cut their turns.
        for entry in &work {
            let lock = db.answer_lock(&format!("ompsdk:{}", entry.sid));
            let Ok(_guard) = lock.try_lock() else { memo.recheck = true; continue };
            let Ok(Some(fresh)) = audit::poll_entry(db, &entry.sid) else { continue };
            if fresh.loaded && !fresh.closing && !held.contains(&fresh.sid) && serde_json::to_value(entry).ok() == serde_json::to_value(&fresh).ok() {
                written += cut(memo, db, &fresh, now, false);
            }
        }
        return written;
    }
    memo.failures = 0;
    let mut called = false;
    for entry in &work {
        // A card action holds its session's lock, sometimes while it waits on the pool. The
        // poll leaves that session to the action and moves on.
        let lock = db.answer_lock(&format!("ompsdk:{}", entry.sid));
        let _guard = match lock.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::Poisoned(poison)) => poison.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => continue,
        };
        if STATE_REV.load(Ordering::SeqCst) == revision {
            written += step(memo, db, &client, entry, now, &mut called);
        } else if let Ok(Some(fresh)) = audit::poll_entry(db, &entry.sid) {
            written += step(memo, db, &client, &fresh, now, &mut called);
        }
    }
    written
}

/// Wait before the next poll after a failed connect or state read. The wait doubles while the
/// failure lasts, and the error prints only on the first failure in a row.
fn backoff(memo: &mut Memo, now: i64, error: &str) {
    if memo.failures == 0 {
        eprintln!("triage: ompsdk: {error}");
    }
    memo.failures += 1;
    memo.retry_at_ms = now + wait_ms(CONNECT_WAIT_MS, memo.failures);
}

/// Wait before the session's next daemon call after one failed. The wait doubles while the
/// failure lasts. The next poll also asks the daemon which sessions it still holds, because a
/// failed call often means the pool restarted.
fn retry_later(memo: &mut Memo, sid: &str, now: i64, what: &str, error: &str) {
    let tries = memo.waits.get(sid).map_or(0, |(tries, _)| *tries) + 1;
    if tries == 1 {
        eprintln!("triage: ompsdk: {what} {sid}: {error}");
    }
    memo.waits.insert(sid.to_owned(), (tries, now + wait_ms(CALL_WAIT_MS, tries)));
    memo.recheck = true;
}

/// Advance one session. `called` is set once this poll made a daemon call that takes the
/// pool's time, and the sessions that need such a call then take turns, one a poll. A restart
/// that cuts every session at once never sends the pool a pile of resumes.
fn step(memo: &mut Memo, db: &Db, client: &Client, entry: &Entry, now: i64, called: &mut bool) -> usize {
    let sid = entry.sid.as_str();
    let due = !*called && memo.waits.get(sid).is_none_or(|(_, due)| now >= *due);
    if entry.closing {
        if !entry.loaded {
            released(memo, db, entry);
        } else if due {
            *called = true;
            release(memo, db, client, entry, now);
        }
        return 0;
    }
    if entry.parked {
        return 0;
    }
    if entry.cut || !client.bound(sid) {
        if !due {
            return 0;
        }
        if entry.adopting && held_elsewhere(sid).unwrap_or(true) {
            // The CLI that handed the session over still holds its lease.
            let tries = memo.waits.get(sid).map_or(0, |(tries, _)| *tries) + 1;
            memo.waits.insert(sid.to_owned(), (tries, now + wait_ms(ADOPT_WAIT_MS, tries)));
            return 0;
        }
        // A session the daemon still holds binds at once. A cut one may come back from disk,
        // which takes seconds of the pool's time.
        *called = entry.cut;
        let written = reopen(memo, db, client, entry, now);
        *called |= memo.recheck;
        return written;
    }
    tend(memo, db, client, entry, now, called)
}

/// Mark a session's turn cut and set when the poll reopens it. `loaded` says whether the
/// daemon still holds the session. A session with a question open waits parked for its answer.
/// A session cut again soon after a revive waits longer each time, and stops with a card
/// after `MAX_CUTS` revives in a row.
fn cut(memo: &mut Memo, db: &Db, entry: &Entry, now: i64, loaded: bool) -> usize {
    let sid = entry.sid.as_str();
    memo.running.remove(sid);
    let cuts = if now - entry.revived_ms > CUT_RESET_MS { 0 } else { entry.cuts };
    if cuts >= MAX_CUTS {
        let reason = format!("its turn was cut {} times in a row", cuts + 1);
        return give_up(memo, db, entry, loaded, loaded, &reason);
    }
    let parked = has_question(db, entry);
    let _ = update(db, sid, |entry| {
        entry.cut = true;
        entry.loaded = loaded;
        entry.parked = parked;
        entry.cuts = cuts;
    });
    let wait = if cuts == 0 { 0 } else { wait_ms(CUT_WAIT_MS, cuts) };
    memo.waits.insert(sid.to_owned(), (0, now + wait));
    0
}

/// Whether the session has an ask or plan card the user has yet to answer.
fn has_question(db: &Db, entry: &Entry) -> bool {
    let uri = card_source(entry).uri;
    db.unresolved_cards().is_ok_and(|cards| {
        cards.iter().any(|card| {
            card.engine.as_deref() == Some("ompsdk")
                && card.source.uri == uri
                && matches!(card.kind, Kind::Ask | Kind::Plan)
        })
    })
}

/// Stop reviving a session and tell the user why. The session stays tracked and parked, and
/// a brief dispatched to the card continues it. A `release` session is closed in the daemon
/// first, and an unreleased one stays open in the pool.
fn give_up(memo: &mut Memo, db: &Db, entry: &Entry, loaded: bool, release: bool, reason: &str) -> usize {
    let sid = entry.sid.as_str();
    memo.waits.remove(sid);
    eprintln!("triage: ompsdk: stopped {sid}: {reason}");
    let transcript = transcript_of(sid).map_or_else(|| entry.brief.clone(), |path| path.display().to_string());
    let text = format!("Stopped: {reason}. Dispatch a brief to this card to continue the session.");
    let card = report_card(db, entry, &format!("stopped{now}", now = events::now_ms()), &transcript, text, None, true);
    let written = usize::from(matches!(db.insert_card(&card), Ok(true)));
    let _ = update(db, sid, |entry| {
        entry.cut = true;
        entry.parked = true;
        entry.cuts = 0;
        entry.loaded = loaded;
        entry.closing = release;
        entry.forget = false;
    });
    written
}

/// Bind a session to this connection. A session the daemon still held keeps its turn, and the
/// next poll tends it. A session whose turn was cut gets its mode and model back and then the
/// cut prompt, unless its turn runs on or had ended on its own.
fn reopen(memo: &mut Memo, db: &Db, client: &Client, entry: &Entry, now: i64) -> usize {
    let sid = entry.sid.as_str();
    let resumed = match client.resume(sid, &entry.cwd) {
        Ok(resumed) => resumed,
        Err(error) if ompsdk::transient(&error) => {
            retry_later(memo, sid, now, "resume", &error);
            return 0;
        }
        Err(error) => {
            let reason = format!("the session could not be reopened ({error})");
            return give_up(memo, db, entry, false, false, &reason);
        }
    };
    if !entry.cut {
        memo.waits.remove(sid);
        if resumed.held || resumed.running {
            return 0;
        }
        // The daemon read it back from disk. A restart cut its turn after the poll last asked.
        return cut(memo, db, entry, now, true);
    }
    let nudged = !resumed.running && !turn_over(sid);
    // Measured before the prompt goes out, so a transcript that takes the prompt grows past it.
    let saved = if nudged { transcript_len(sid).unwrap_or(0) } else { 0 };
    let sent = if nudged {
        let said = entry.next.as_deref().map(|next| format!("\n\n{next}")).unwrap_or_default();
        nudge(client, entry, &said, None)
    } else {
        hand_next(client, entry, resumed.running)
    };
    if let Err(error) = sent {
        if ompsdk::transient(&error) {
            retry_later(memo, sid, now, "continue", &error);
            return 0;
        }
        let reason = format!("the session could not be continued ({error})");
        return give_up(memo, db, entry, true, true, &reason);
    }
    memo.waits.remove(sid);
    memo.running.remove(sid);
    let _ = update(db, sid, |entry| {
        entry.cut = false;
        entry.loaded = true;
        entry.adopting = false;
        entry.next = None;
        if nudged {
            entry.cuts += 1;
            entry.revived_ms = now;
            entry.revived_len = saved;
            // The cut prompt carried every answer in words.
            for said in &mut entry.answers {
                said.queued = None;
            }
        }
    });
    0
}

/// Put a handed-over session back in plan mode when its turn had ended, then send the message it
/// was handed over with. A turn that still runs takes the message as a steer.
fn hand_next(client: &Client, entry: &Entry, running: bool) -> Result<(), String> {
    let sid = entry.sid.as_str();
    if entry.adopting && entry.planning && !running {
        client.set_config(sid, "mode", "plan")?;
    }
    let Some(next) = entry.next.as_deref() else {
        return Ok(());
    };
    if running && client.steer(sid, next)? == "injected" {
        return Ok(());
    }
    client.prompt(sid, prompt_blocks(next, None))
}

/// Whether the session's last turn ended on its own, with a reply or an error, as its transcript tells.
fn turn_over(sid: &str) -> bool {
    match transcript_of(sid).and_then(|path| omp::turn_end(&path).ok().flatten()) {
        Some(omp::TurnEnd::Reply { .. }) => true,
        Some(omp::TurnEnd::Error { message, .. }) => !is_mid_reply_loss(&message),
        _ => false,
    }
}

/// Put a cut session back in its mode and on its model, then send the cut prompt with `said` after it.
fn nudge(client: &Client, entry: &Entry, said: &str, model: Option<&str>) -> Result<(), String> {
    let sid = entry.sid.as_str();
    if entry.planning {
        client.set_config(sid, "mode", "plan")?;
    }
    if let Some(model) = model {
        configure(client, sid, Some(model), None)?;
    } else if let Some(executor) = &entry.executor {
        configure(client, sid, executor.model.as_deref(), executor.thinking.as_deref())?;
    }
    client.prompt(sid, prompt_blocks(&format!("{}{said}", cut_prompt(entry)), None))
}

/// The prompt a cut session continues on. It names the brief, because the cut may have taken
/// the prompt that handed the brief over. It repeats the user's answers for the same reason.
fn cut_prompt(entry: &Entry) -> String {
    let mut prompt = format!("{CUT_PROMPT} Your last turn was cut short. Check what it left unfinished, including any job it had running.");
    if !entry.brief.is_empty() {
        prompt.push_str(&format!(" Your brief is at {}.", entry.brief));
    }
    if !entry.answers.is_empty() {
        prompt.push_str("\n\nThe user sent these answers before the cut. Use them in case they did not reach you.\n");
        for said in &entry.answers {
            prompt.push_str(&format!("- {}\n", said.text));
        }
    }
    prompt
}

/// Ask the daemon to let a session go. An error from omp itself means it holds nothing more.
fn release(memo: &mut Memo, db: &Db, client: &Client, entry: &Entry, now: i64) {
    match client.close(&entry.sid) {
        Err(error) if ompsdk::transient(&error) => retry_later(memo, &entry.sid, now, "close", &error),
        outcome => {
            if let Err(error) = outcome {
                eprintln!("triage: ompsdk: close {}: {error}", entry.sid);
            }
            released(memo, db, entry);
        }
    }
}

/// Stop holding a session the daemon let go, and forget one the user closed.
fn released(memo: &mut Memo, db: &Db, entry: &Entry) {
    let sid = entry.sid.as_str();
    memo.waits.remove(sid);
    memo.running.remove(sid);
    let _ = if entry.forget {
        edit(db, |state| state.sessions.retain(|entry| entry.sid != sid))
    } else {
        update(db, sid, |entry| {
            entry.loaded = false;
            entry.closing = false;
        })
    };
}

/// Count a poll that found an ended turn unfinished in its transcript. The last message can
/// reach the disk a moment late. A turn that stays unfinished is cut.
fn stalled(memo: &mut Memo, db: &Db, entry: &Entry, now: i64) -> usize {
    let ticks = memo.running.entry(entry.sid.clone()).or_default();
    *ticks += 1;
    if *ticks < RUNNING_TICKS {
        return 0;
    }
    // Another revive cannot help a session omp stopped saving, and a close can drop the
    // work only the pool still holds. The user decides, and `reopened` acts on a brief.
    if unsaved(entry) {
        memo.running.remove(&entry.sid);
        return give_up(memo, db, entry, true, false, "omp stopped saving its transcript, and the session stays open in the pool with its unsaved work. A brief reopens the session from the transcript and drops any work omp still cannot save");
    }
    cut(memo, db, entry, now, true)
}

/// Advance one bound session. Answers that waited for their question go out first. Every
/// other open elicitation gets an answer or a card, and the cards of answered ones are
/// finished. A turn that has ended is settled. Returns the cards written.
fn tend(memo: &mut Memo, db: &Db, client: &Client, entry: &Entry, now: i64, called: &mut bool) -> usize {
    let sid = entry.sid.as_str();
    let mut open = client.elicitations(sid);
    // Only the review the agent waits on gets an answer or a card. Approving it accepts the rest.
    let live = live_review(&open);
    open.retain(|elicitation| !is_plan_review(&elicitation.schema) || live.as_deref() == Some(elicitation.key().as_str()));
    let mut written = 0;
    for elicitation in &open {
        let key = elicitation.key();
        let queued = entry
            .answers
            .iter()
            .find(|said| said.key == key)
            .and_then(|said| said.queued.as_ref());
        let Some(queued) = queued else {
            written += answer_or_card(memo, db, client, entry, elicitation, now, called);
            continue;
        };
        if *called || memo.waits.get(sid).is_some_and(|(_, due)| now < *due) {
            continue;
        }
        // The user answered while the question was out of reach. It is open again.
        *called = true;
        match deliver(client, entry, elicitation, queued) {
            Err(error) if ompsdk::transient(&error) => retry_later(memo, sid, now, "answer", &error),
            outcome => {
                if let Err(error) = outcome {
                    eprintln!("triage: ompsdk: answer {sid}: {error}");
                }
                memo.waits.remove(sid);
                let _ = update(db, sid, |entry| {
                    for said in entry.answers.iter_mut().filter(|said| said.key == key) {
                        said.queued = None;
                    }
                });
            }
        }
    }
    finish_gone(db, entry, &open, &mut written);
    if !open.is_empty() || client.turn(sid) == Turn::Running {
        // A session that waits on the user or still runs its turn is not running out of time.
        memo.running.remove(sid);
        return written;
    }
    written + settle(memo, db, client, entry, now)
}

/// Send an answer that waited for its question to the open elicitation.
fn deliver(client: &Client, entry: &Entry, elicitation: &Elicitation, queued: &Queued) -> Result<(), String> {
    let sid = entry.sid.as_str();
    match queued {
        Queued::Ask(answers) => {
            let content = content_of(&elicitation.schema, answers)?;
            client.respond(sid, &elicitation.rpc_id, json!({"action": "accept", "content": content}))
        }
        Queued::Approve => {
            let executor = entry.executor.as_ref();
            approve_and_hand_off(
                client,
                sid,
                elicitation,
                executor.and_then(|executor| executor.model.as_deref()),
                executor.and_then(|executor| executor.thinking.as_deref()),
                PLAN_HANDOFF,
            )
        }
        Queued::Refine(feedback) => refine(client, sid, elicitation, feedback),
    }
}

/// Approve a plan review of a plan-into session, or write the card for an elicitation. Triage
/// approves every plan of a plan-into session itself. The first runs on the model the launch
/// named, and a later one on the model the session already runs on. A failed approval tries
/// again on later polls, after waits that double. After `APPROVE_TRIES` the plan also gets a
/// card, which shows the failure, and the tries go on until one works or the user answers it.
fn answer_or_card(
    memo: &mut Memo,
    db: &Db,
    client: &Client,
    entry: &Entry,
    elicitation: &Elicitation,
    now: i64,
    called: &mut bool,
) -> usize {
    let id = card_id(&entry.sid, elicitation);
    let carded = matches!(db.card(&id), Ok(Some(_)));
    if is_plan_review(&elicitation.schema)
        && let Some(plan_into) = &entry.plan_into
    {
        let (tries, due) = memo.approve_tries.get(&id).copied().unwrap_or_default();
        if *called || now < due {
            return 0;
        }
        *called = true;
        let run = entry.executor.as_ref().unwrap_or(plan_into);
        let executor = run.model.as_deref().unwrap_or("@smol");
        let approved = approve_and_hand_off(
            client,
            &entry.sid,
            elicitation,
            Some(executor),
            run.thinking.as_deref(),
            &brief_prompt(PLAN_HANDOFF, &entry.brief),
        );
        match approved {
            Ok(()) => {
                memo.approve_tries.remove(&id);
                let executor = PlanInto {
                    model: Some(executor.to_owned()),
                    thinking: run.thinking.clone(),
                };
                let _ = update(db, &entry.sid, |entry| {
                    entry.planning = false;
                    entry.executor = Some(executor);
                });
                return 0;
            }
            Err(error) => {
                if tries == 0 {
                    eprintln!("triage: ompsdk: plan approval {}: {error}", entry.sid);
                }
                memo.approve_tries
                    .insert(id, (tries + 1, now + wait_ms(CALL_WAIT_MS, tries + 1)));
                if carded || tries + 1 < APPROVE_TRIES {
                    return 0;
                }
                // A plan that will not approve also gets a card for the user to answer.
            }
        }
    } else if carded {
        return 0;
    }
    // A new question means the session read the answers the user gave before it.
    if !entry.answers.is_empty() {
        let _ = update(db, &entry.sid, |entry| entry.answers.clear());
    }
    match db.insert_card(&prompt_card(entry, elicitation)) {
        Ok(inserted) => usize::from(inserted),
        Err(error) => {
            eprintln!("triage: ompsdk: card for {}: {error}", entry.sid);
            0
        }
    }
}

/// Finish the open ask and plan cards of `entry` whose elicitation the session no longer waits on.
fn finish_gone(db: &Db, entry: &Entry, open: &[Elicitation], written: &mut usize) {
    let keys: HashSet<String> = open.iter().map(Elicitation::key).collect();
    let uri = card_source(entry).uri;
    let Ok(cards) = db.unresolved_cards() else {
        return;
    };
    let gone: Vec<Card> = cards
        .into_iter()
        .filter(|card| {
            card.engine.as_deref() == Some("ompsdk")
                && card.source.uri == uri
                && matches!(card.kind, Kind::Ask | Kind::Plan)
                && card.tool_call_id.as_ref().is_some_and(|key| !keys.contains(key))
        })
        .collect();
    finish_cards(db, gone, "answered elsewhere", written);
}

/// Read the transcript of a session whose turn ended, and act on how the turn ended.
fn settle(memo: &mut Memo, db: &Db, client: &Client, entry: &Entry, now: i64) -> usize {
    let sid = entry.sid.as_str();
    let Some(path) = transcript_of(sid) else {
        return stalled(memo, db, entry, now);
    };
    let end = match omp::turn_end(&path) {
        Ok(Some(end)) => end,
        Ok(None) | Err(_) => omp::TurnEnd::Running,
    };
    let transcript = path.display().to_string();
    match end {
        omp::TurnEnd::Running => stalled(memo, db, entry, now),
        // Triage never aborts a tracked turn. The daemon canceled a flood, or a restart cut the turn.
        omp::TurnEnd::Aborted => cut(memo, db, entry, now, true),
        omp::TurnEnd::Error { entry_id, message } => {
            if is_mid_reply_loss(&message) {
                if unsaved(entry) {
                    return stalled(memo, db, entry, now);
                }
                eprintln!("triage: ompsdk: mid-reply loss {sid}");
                return cut(memo, db, entry, now, true);
            }
            let text = if message.trim().is_empty() {
                "Stopped with error".to_owned()
            } else {
                format!("Stopped with error: {message}")
            };
            let card = report_card(db, entry, &entry_id, &transcript, text, None, true);
            publish(memo, db, entry, card)
        }
        omp::TurnEnd::Reply { entry_id, text, report, .. } => {
            let card = report_card(db, entry, &entry_id, &transcript, text, report, false);
            // A bare status line is no report. It gets the same request as a reply with no status line.
            if card.report_due && entry.continues < MAX_CONTINUES && !briefless(entry) {
                let at = if entry.brief.is_empty() { String::new() } else { format!(" at {}", entry.brief) };
                let prompt = format!(
                    "Continue the triage brief{at}. Finish every open part, then reply with the final report its format describes, starting with the ENVOY_STATUS line."
                );
                memo.running.remove(sid);
                match client.prompt(sid, prompt_blocks(&prompt, None)) {
                    Ok(()) => {
                        let _ = update(db, sid, |entry| entry.continues += 1);
                    }
                    Err(error) => eprintln!("triage: ompsdk: continue {sid}: {error}"),
                }
                return 0;
            }
            // A report that leaves a step open goes back to its session once. The session then
            // finishes what it can before Nick reads a card about unfinished work.
            if recheck_due(db, entry, &card) {
                memo.running.remove(sid);
                match client.prompt(sid, prompt_blocks(&brief_prompt(RECHECK_PROMPT, &entry.brief), None)) {
                    Ok(()) => {
                        let _ = update(db, sid, |entry| entry.rechecked = true);
                        return 0;
                    }
                    // A session that takes no prompt still owes Nick its report.
                    Err(error) => eprintln!("triage: ompsdk: recheck {sid}: {error}"),
                }
            }
            publish(memo, db, entry, card)
        }
    }
}

/// Whether a report goes back to its session once before Nick sees its card. Only a plan-into
/// launch sent to carry work out qualifies, and only while its report leaves a step open. An
/// investigation carries its own recommendation, which the report must keep.
fn recheck_due(db: &Db, entry: &Entry, card: &Card) -> bool {
    entry.plan_into.is_some()
        && !entry.rechecked
        && leaves_step_open(card)
        && !trail(db, &format!("ompsdk:{}", entry.sid), 0).1
}

/// Whether a report names a step that is still open.
pub(super) fn leaves_step_open(card: &Card) -> bool {
    match card.status {
        Some(CardStatus::StepOpen) => true,
        Some(CardStatus::Incomplete) => {
            !card.star.action.is_empty() || card.body.as_deref().is_some_and(|body| !omp::remaining_items(body).is_empty())
        }
        _ => false,
    }
}

/// Write a turn's card, supersede the session's older info cards, and mark the session for
/// release. The poll then closes it in the daemon, and waits before each further try when a
/// close fails.
fn publish(memo: &mut Memo, db: &Db, entry: &Entry, card: Card) -> usize {
    let mut written = 0;
    let transcript = card.refs.first().map_or("", String::as_str).to_owned();
    // A reply a pane already settled keeps its verdict. The pane list is empty. An open pane card
    // closes as `pane exited` and moves to ompsdk once.
    let entry_id = card.id.rsplit_once(':').map_or("", |(_, entry)| entry).to_owned();
    let known = match reply_has_card(db, &[], "done", &entry_id, &card.id, &mut written) {
        None => {
            eprintln!("triage: ompsdk: could not read {}", card.id);
            return 0;
        }
        Some(known) => known,
    };
    if !known {
        match db.insert_card(&card) {
            Ok(inserted) => written += usize::from(inserted),
            Err(error) => {
                eprintln!("triage: ompsdk: could not post {}: {error}", card.id);
                return 0;
            }
        }
    }
    supersede_info_cards(db, &card.id, &transcript, None, &mut written);
    memo.running.remove(&entry.sid);
    let _ = update(db, &entry.sid, |entry| {
        entry.closing = true;
        entry.forget = false;
        entry.cuts = 0;
        entry.executor = None;
        entry.answers.clear();
    });
    written
}

/// Set the executor model and effort, then accept a plan review with Approve and execute.
pub(super) fn approve(
    client: &Client,
    sid: &str,
    elicitation: &Elicitation,
    executor: Option<&str>,
    effort: Option<&str>,
) -> Result<(), String> {
    if executor.is_some() {
        configure(client, sid, executor, effort)?;
    }
    let accept = json!({"action": "accept", "content": {"value": PLAN_APPROVE}});
    // omp keeps a review open when its agent proposes again. Each earlier one is accepted
    // first, so none stays open to hold the session's report back.
    let earlier = client.elicitations(sid);
    for review in earlier
        .iter()
        .filter(|open| is_plan_review(&open.schema) && open.rpc_id != elicitation.rpc_id)
    {
        client.respond(sid, &review.rpc_id, accept.clone())?;
    }
    client.respond(sid, &elicitation.rpc_id, accept)
}

/// The message a Plan into session gets from `message`. A plan nobody reviewed can leave an
/// item out. The message names the brief that authorized it.
pub(super) fn brief_prompt(message: &str, brief: &str) -> String {
    if brief.is_empty() {
        return message.to_owned();
    }
    format!(
        "{message} Your brief is at {brief}. Do every item that brief asks for, including an item the plan left out, unless the task's limits or a real blocker stop you."
    )
}

/// Tell a session whose plan was just approved to carry the plan out.
fn hand_off(client: &Client, sid: &str, message: &str) {
    // The message joins the turn that is still proposing, as the steering `refine` sends.
    // It becomes a prompt when no turn takes it.
    let sent = match client.steer(sid, message) {
        Ok(outcome) if outcome == "injected" => Ok(()),
        _ => client.prompt(sid, prompt_blocks(message, None)),
    };
    // A handoff that fails leaves the approval standing, because the plan is approved either
    // way.
    if let Err(error) = sent {
        eprintln!("triage: ompsdk: plan handoff {sid}: {error}");
    }
}

/// Accept a plan review, then tell the session to carry the plan out.
fn approve_and_hand_off(
    client: &Client,
    sid: &str,
    elicitation: &Elicitation,
    executor: Option<&str>,
    effort: Option<&str>,
    handoff: &str,
) -> Result<(), String> {
    approve(client, sid, elicitation, executor, effort)?;
    hand_off(client, sid, handoff);
    Ok(())
}

/// Set the model a selector names, then the thinking level. A selector-less launch sets only the level.
fn configure(client: &Client, sid: &str, selector: Option<&str>, thinking: Option<&str>) -> Result<(), String> {
    let Some(selector) = selector else {
        return match thinking {
            Some(level) => client.set_config(sid, "thinking", level),
            None => Ok(()),
        };
    };
    let resolved = ompsdk::resolve_model(selector, thinking, &client.options(sid))?;
    client.set_config(sid, "model", &resolved.model)?;
    match resolved.thinking {
        Some(level) => client.set_config(sid, "thinking", &level),
        None => Ok(()),
    }
}

/// The plan-into settings a start carries, which the session keeps to approve its plan with.
fn plan_into_of(start: Start) -> Option<PlanInto> {
    match start {
        Start::PlanInto(model, thinking) => Some(PlanInto {
            model: model.map(str::to_owned),
            thinking: thinking
                .map(str::to_owned)
                .or_else(|| default_executor_effort(model)),
        }),
        Start::Goal | Start::Plan => None,
    }
}

/// The first prompt of a session. A goal names the brief and asks for all of it, while a plan
/// reads the brief the way a dispatch does. Both quote the start of the brief's task.
fn first_prompt(brief: &Path, start: Start) -> Result<String, String> {
    let opening = brief_opening(brief)?;
    Ok(match start {
        Start::Goal => format!(
            "{}\n\nCarry out the triage brief saved at {}. Read the whole file before you start and again before you finish; it holds the full task and the report format.{opening}",
            brief_heading(brief, 120)?,
            brief.display()
        ),
        Start::Plan | Start::PlanInto(..) => format!("{}{opening}", dispatch_prompt(brief)),
    })
}

/// Run a card action again after the daemon or its pool failed it. The waits between tries
/// double, and the action gives up after `ACTION_BUDGET`. An error from omp itself returns at once.
fn retrying<T>(mut action: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    let deadline = Instant::now() + ACTION_BUDGET;
    let mut tries = 0;
    loop {
        match action() {
            Err(error) if ompsdk::transient(&error) && Instant::now() < deadline => {
                tries += 1;
                if tries == 1 {
                    eprintln!("triage: ompsdk: {error}; trying again");
                }
                thread::sleep(Duration::from_millis(wait_ms(ACTION_WAIT_MS, tries) as u64));
            }
            outcome => return outcome,
        }
    }
}

/// Start an ompsdk session on `brief` and return its `ompsdk:<sid>` pane id.
pub(super) fn launch_new(
    db: &Db,
    launch: &Launch,
    cwd: &str,
    brief: &Path,
    start: Start,
    image: Option<&Upload>,
    title: &str,
) -> Result<String, String> {
    let text = first_prompt(brief, start)?;
    retrying(|| {
        let client = ompsdk::client(socket(launch)?)?;
        let sid = client.new_session(cwd)?;
        let entry = Entry {
            sid: sid.clone(),
            cwd: cwd.to_owned(),
            brief: brief.display().to_string(),
            title: title.to_owned(),
            plan_into: plan_into_of(start),
            planning: matches!(start, Start::Plan | Start::PlanInto(..)),
            loaded: true,
            ..Entry::default()
        };
        // A session that started but is not tracked would run on with no poll to report it.
        let begun = begin(&client, &sid, launch, start, &text, image)
            .and_then(|()| edit(db, |state| state.sessions.push(entry)));
        if let Err(error) = begun {
            let _ = client.close(&sid);
            return Err(error);
        }
        Ok(format!("ompsdk:{sid}"))
    })
}

/// Start a turn on the launch's model and thinking, in plan mode for a plan. A brief into a
/// session that already ran starts its turn here too. Otherwise it would plan or work on the
/// model its last turn ended on, which after a plan-into run is the execution model.
pub(super) fn begin(
    client: &Client,
    sid: &str,
    launch: &Launch,
    start: Start,
    text: &str,
    image: Option<&Upload>,
) -> Result<(), String> {
    if matches!(start, Start::Plan | Start::PlanInto(..)) {
        client.set_config(sid, "mode", "plan")?;
    }
    configure(client, sid, launch.model.as_deref(), launch.thinking.as_deref())?;
    client.prompt(sid, prompt_blocks(text, image))
}

/// Give a brief to the card's session, rebuilding a missing state entry from its card.
pub(super) fn launch_brief(
    db: &Db,
    card: &Card,
    launch: &Launch,
    brief: &Path,
    start: Start,
    image: Option<&Upload>,
) -> Result<String, String> {
    let Some(sid) = ompsdk::session_id(card) else {
        return launch_new(db, launch, &workdir(&card.source.cwd)?, brief, start, image, &card.title);
    };
    let entry = adopt(db, card, sid)?;
    let planning = matches!(start, Start::Plan | Start::PlanInto(..));
    let text = format!("{}{}", dispatch_prompt(brief), brief_opening(brief)?);
    let taken = retrying(|| {
        let client = ompsdk::client(socket(launch)?)?;
        if bind(db, &client, &entry)? && client.steer(sid, &text)? == "injected" {
            return Ok(true);
        }
        let lost = reopened(&client, &entry)?;
        begin(&client, sid, launch, start, &format!("{lost}{text}"), image)?;
        Ok(false)
    })?;
    let plan_into = plan_into_of(start);
    update(db, sid, |entry| {
        entry.loaded = true;
        entry.cut = false;
        entry.parked = false;
        entry.audit_cut = None;
        entry.closing = false;
        entry.adopting = false;
        entry.next = None;
        entry.continues = 0;
        entry.rechecked = false;
        entry.cuts = 0;
        entry.plan_into = plan_into;
        // A brief steered into a running turn leaves that turn's mode as it was.
        if !taken {
            entry.planning = planning;
        }
        entry.executor = None;
        entry.answers.clear();
        entry.brief = brief.display().to_string();
    })?;
    Ok(format!("ompsdk:{sid}"))
}

/// Whether a turn runs in the session. A session this connection has yet to bind is resumed
/// first, which also brings one back that the daemon no longer holds.
fn bind(db: &Db, client: &Client, entry: &Entry) -> Result<bool, String> {
    let sid = entry.sid.as_str();
    if client.bound(sid) {
        return Ok(client.turn(sid) == Turn::Running);
    }
    if entry.adopting && held_elsewhere(sid).unwrap_or(true) {
        return Err("session is held by another omp".to_owned());
    }
    let resumed = client.resume(sid, &entry.cwd)?;
    // The daemon holds the session again. A later close must release it.
    update(db, sid, |entry| entry.loaded = true)?;
    Ok(resumed.running)
}

/// Reopen an idle session from its transcript when omp stopped saving it, and return what
/// its next prompt opens with. The copy the pool holds can still take a prompt, but its
/// reply never reaches the transcript triage reads. The close drops whatever that copy
/// still cannot save.
fn reopened(client: &Client, entry: &Entry) -> Result<&'static str, String> {
    if !(entry.loaded && unsaved(entry)) {
        return Ok("");
    }
    client.close(&entry.sid)?;
    client.resume(&entry.sid, &entry.cwd)?;
    Ok(UNSAVED_PROMPT)
}

/// The question a card stands for, when this connection has it open.
fn open_question(launch: &Launch, sid: &str, key: &str) -> Option<(std::sync::Arc<Client>, Elicitation)> {
    let client = ompsdk::client(socket(launch).ok()?).ok()?;
    let open = client.elicitation(sid, key)?;
    Some((client, open))
}

/// Whether an answer reached the daemon. A failure of the daemon or its pool reads as not
/// sent, and the answer then waits in the session's entry. An error from omp itself is returned.
fn sent(outcome: Result<(), String>) -> Result<bool, String> {
    match outcome {
        Ok(()) => Ok(true),
        Err(error) if ompsdk::transient(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Keep an answer in the session's entry. One that was not sent also marks the session for
/// the poll, which sends it to its question once that is open again, or reopens a cut session
/// with the answer in the cut prompt.
fn remember(db: &Db, card: &Card, sid: &str, said: Said, change: impl FnOnce(&mut Entry)) -> Result<(), String> {
    adopt(db, card, sid)?;
    update(db, sid, |entry| {
        if said.queued.is_some() {
            entry.cut = true;
            entry.parked = false;
        }
        entry.answers.push(said);
        change(entry);
    })
}

/// The elicitation content for the user's answers, one field per question of the schema.
fn content_of(schema: &Value, answers: &[Answer]) -> Result<serde_json::Map<String, Value>, String> {
    let asked = questions(schema);
    if answers.len() != asked.len() {
        return Err("ask answer needs one answer per question".to_owned());
    }
    let mut content = serde_json::Map::new();
    for (question, answer) in asked.iter().zip(answers) {
        let text = answer.text.as_deref().map(str::trim).filter(|text| !text.is_empty());
        let value = |index: usize| question.options.get(index).map(|(value, _, _)| value.as_str());
        if question.multi {
            // A card stored before multi-select answers existed answers with one `option`.
            let picked = answer.options.iter().chain(&answer.option).map(|index| value(*index));
            let picked: Vec<&str> = picked.collect::<Option<_>>().ok_or("option is out of range")?;
            content.insert(question.key.clone(), json!(picked));
            if let Some(text) = text {
                let slot = question.other.clone().ok_or("question does not accept Other")?;
                content.insert(slot, json!(text));
            }
            continue;
        }
        if let Some(text) = text {
            if question.boolean {
                return Err("question does not accept Other".to_owned());
            }
            let slot = question.other.clone().unwrap_or_else(|| question.key.clone());
            content.insert(slot, json!(text));
            continue;
        }
        let picked = answer.option.and_then(value).ok_or("ask answer needs an option or text")?;
        match question.boolean {
            true if picked.is_empty() => None,
            true => content.insert(question.key.clone(), json!(picked == "true")),
            false => content.insert(question.key.clone(), json!(picked)),
        };
    }
    Ok(content)
}

/// Answer an ompsdk question with the picked options or the typed text, one answer per
/// question. An answer whose question is out of reach, after a restart or before the poll bound
/// the session again, is kept and returns at once. The poll sends it.
pub(super) fn answer_ask(db: &Db, card: &Card, sid: &str, req: &AnswerReq, launch: &Launch) -> Result<(), String> {
    audit::available(db, sid)?;
    let key = card.tool_call_id.as_deref().ok_or("ask card has no question")?;
    let answers = answers_of(req);
    let text = spoken(card, &answers)?;
    let delivered = match open_question(launch, sid, key) {
        Some((client, open)) => {
            let content = content_of(&open.schema, &answers)?;
            sent(client.respond(sid, &open.rpc_id, json!({"action": "accept", "content": content})))?
        }
        None => false,
    };
    let (option, typed) = match answers.as_slice() {
        [only] if card.questions.is_empty() => (only.option, only.text.clone()),
        _ => (None, Some(text.clone())),
    };
    let said = Said {
        key: key.to_owned(),
        text,
        queued: (!delivered).then_some(Queued::Ask(answers)),
    };
    remember(db, card, sid, said, |_| {})?;
    let reason = if delivered { "sent to ompsdk" } else { "queued for ompsdk" };
    if record_swipe(db, &card.id, "done", option, typed, req.note.clone(), Some(reason.to_owned())) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Answer a plan review with Refine. The feedback goes into the running turn, or into a new
/// prompt when no turn takes it.
fn refine(client: &Client, sid: &str, open: &Elicitation, feedback: &str) -> Result<(), String> {
    client.respond(
        sid,
        &open.rpc_id,
        json!({"action": "accept", "content": {"value": PLAN_REFINE}}),
    )?;
    if client.steer(sid, feedback)? != "injected" {
        client.prompt(sid, prompt_blocks(feedback, None))?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct PlanChoice<'a> {
    pub(super) option: Option<usize>,
    pub(super) refinement: Option<&'a str>,
    pub(super) executor: Option<&'a str>,
    pub(super) executor_effort: Option<&'a str>,
}

/// Answer an ompsdk plan review. Approve sets the executor first. The plan then runs on it. A
/// review that is out of reach keeps the answer, as `answer_ask` does.
pub(super) fn answer_plan(
    db: &Db,
    card: &Card,
    sid: &str,
    req: &AnswerReq,
    choice: PlanChoice<'_>,
    launch: &Launch,
) -> Result<(), String> {
    audit::available(db, sid)?;
    let PlanChoice { option, refinement, executor, executor_effort } = choice;
    let key = card.tool_call_id.as_deref().ok_or("plan card has no review")?;
    let feedback = match option {
        Some(0) => None,
        _ => Some(refinement.ok_or("Refine requires nonempty text")?),
    };
    let delivered = match (open_question(launch, sid, key), feedback) {
        (Some((client, open)), None) => sent(approve_and_hand_off(&client, sid, &open, executor, executor_effort, PLAN_HANDOFF))?,
        (Some((client, open)), Some(feedback)) => sent(refine(&client, sid, &open, feedback))?,
        (None, _) => false,
    };
    let said = match feedback {
        None => Said {
            key: key.to_owned(),
            text: "The plan is approved. Carry it out now.".to_owned(),
            queued: (!delivered).then_some(Queued::Approve),
        },
        Some(feedback) => Said {
            key: key.to_owned(),
            text: format!("Refine the plan: {feedback}"),
            queued: (!delivered).then(|| Queued::Refine(feedback.to_owned())),
        },
    };
    let ran_on = executor.map(|model| PlanInto {
        model: Some(model.to_owned()),
        thinking: executor_effort.map(str::to_owned),
    });
    remember(db, card, sid, said, |entry| {
        if feedback.is_none() {
            entry.planning = false;
            entry.executor = ran_on;
        }
    })?;
    let text = feedback.or(executor).map(str::to_owned);
    let reason = if delivered { "sent to ompsdk" } else { "queued for ompsdk" };
    if record_swipe(db, &card.id, "done", option, text, req.note.clone(), Some(reason.to_owned())) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Close an ompsdk session and resolve the cards it still has open. The close returns at
/// once. The poll tells the daemon, and waits before each further try when the pool does not answer.
pub(super) fn close(db: &Db, card: &Card, sid: &str, note: Option<&str>) -> Result<(), String> {
    audit::available(db, sid)?;
    let open = db.unresolved_cards().map_err(|error| error.to_string())?;
    let reason = format!("closed ompsdk:{sid}");
    if !record_swipe(
        db,
        &card.id,
        "done",
        None,
        Some("Close".to_owned()),
        note.map(str::to_owned),
        Some(reason.clone()),
    ) {
        return Err("could not record swipe".to_owned());
    }
    edit(db, |state| {
        // A session the daemon no longer holds has nothing to release.
        state.sessions.retain(|entry| entry.sid != sid || entry.loaded);
        if let Some(entry) = state.sessions.iter_mut().find(|entry| entry.sid == sid) {
            entry.closing = true;
            entry.forget = true;
        }
    })?;
    let others: Vec<Card> = open
        .into_iter()
        .filter(|other| other.id != card.id && other.source.uri == card.source.uri)
        .collect();
    let mut written = 0;
    finish_cards(db, others, &reason, &mut written);
    Ok(())
}

/// Ask an idle ompsdk session for its final report. A session still running, or waiting on an
/// answer, refuses the request.
pub(super) fn request_report(db: &Db, card: &Card, sid: &str, launch: &Launch) -> Result<(), String> {
    let entry = adopt(db, card, sid)?;
    let request = report_request(db)?;
    retrying(|| {
        let client = ompsdk::client(socket(launch)?)?;
        if bind(db, &client, &entry)? || !client.elicitations(sid).is_empty() {
            return Err("session is busy".to_owned());
        }
        let lost = reopened(&client, &entry)?;
        client.prompt(sid, prompt_blocks(&format!("{lost}{request}"), None))
    })?;
    update(db, sid, |entry| {
        entry.loaded = true;
        entry.cut = false;
        entry.parked = false;
        entry.closing = false;
    })?;
    let reason = format!("report requested ompsdk:{sid}");
    if record_swipe(
        db,
        &card.id,
        "done",
        None,
        Some("Request final report".to_owned()),
        None,
        Some(reason),
    ) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Send the user's text as the next prompt of an ompsdk session the card names. A running turn
/// takes it by steering.
pub(super) fn prompt(db: &Db, card: &Card, sid: &str, launch: &Launch, text: &str, model: Option<&str>) -> Result<(), String> {
    let entry = adopt(db, card, sid)?;
    deliver_text(db, &entry, launch, text, model)?;
    let reason = format!("prompted ompsdk:{sid}");
    if record_swipe(db, &card.id, "done", None, Some("Send next prompt".to_owned()), Some(text.to_owned()), Some(reason)) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Give the session the user's words. A running turn is steered, which closes its open ask. An idle
/// session gets a new prompt, and a cut one gets them after its cut prompt. `model` moves the
/// session to that model first. A running turn takes none. Triage never retries a send whose
/// outcome is unknown.
fn deliver_text(db: &Db, entry: &Entry, launch: &Launch, text: &str, model: Option<&str>) -> Result<(), String> {
    let sid = entry.sid.as_str();
    let (client, running) = retrying(|| {
        let client = ompsdk::client(socket(launch)?)?;
        let running = bind(db, &client, entry)?;
        Ok((client, running))
    })?;
    let open = client.elicitations(sid);
    let was_cut = entry.cut && !running;
    if running {
        if model.is_some() {
            return Err(super::MID_TURN.to_owned());
        }
        if client.steer(sid, text)? != "injected" {
            return Err("the running turn did not take the text".to_owned());
        }
        // omp closes an ask on a user's message and leaves its request open, which the daemon would
        // replay. Cancel it. A plan review stays open for its answer.
        for ask in open.iter().filter(|ask| !is_plan_review(&ask.schema)) {
            if let Err(error) = client.respond(sid, &ask.rpc_id, json!({"action": "cancel"})) {
                eprintln!("triage: ompsdk: close the question of {sid}: {error}");
            }
        }
    } else if !open.is_empty() {
        // A turn omp woke on its own asked this. A new prompt would cut it.
        return Err("session is busy".to_owned());
    } else {
        let lost = reopened(&client, entry)?;
        if was_cut {
            // The cut lost the session's mode and model, which the cut prompt path restores.
            nudge(&client, entry, &format!("\n\n{lost}{text}"), model)?;
        } else {
            if let Some(model) = model {
                configure(&client, sid, Some(model), None)?;
            }
            client.prompt(sid, prompt_blocks(&format!("{lost}{text}"), None))?;
        }
    }
    update(db, sid, |entry| {
        // The cut prompt carried every answer in words.
        if was_cut {
            entry.answers.iter_mut().for_each(|said| said.queued = None);
        }
        // A revive sets the plan's execution model again. The model the user moved the session to takes its place.
        if let (Some(model), Some(executor)) = (model, entry.executor.as_mut()) {
            executor.model = Some(model.to_owned());
            executor.thinking = None;
        }
        entry.loaded = true;
        entry.cut = false;
        entry.parked = false;
        entry.closing = false;
    })
}

/// Peek's view of a session. The end of its transcript stands in for a screen.
pub(super) fn peek(db: &Db, launch: &Launch, sid: &str) -> Result<Peek, String> {
    // A session the user closed is only its transcript.
    let entry = lookup(db, sid).filter(|entry| !entry.forget);
    let text = match transcript_of(sid) {
        Some(path) => omp::session_screen(&path).map_err(|error| format!("transcript: {error}"))?,
        None if entry.is_some() => String::new(),
        None => return Err("session not found".to_owned()),
    };
    let state = match entry {
        Some(entry) => state_of(db, launch, &entry),
        None => omp::PaneState::Other,
    };
    Ok(Peek { text: omp::redact(&text), state, width: 0, height: 0 })
}

/// Where a session stands, in a pane's words. `Other` means triage cannot tell.
fn state_of(db: &Db, launch: &Launch, entry: &Entry) -> omp::PaneState {
    if entry.parked && has_question(db, entry) {
        return omp::PaneState::Asking;
    }
    // The poll is about to revive a cut session that no question parks.
    if entry.cut && !entry.parked {
        return omp::PaneState::Working;
    }
    let Some(client) = socket(launch).ok().and_then(|socket| ompsdk::client(socket).ok()) else {
        return omp::PaneState::Other;
    };
    let sid = entry.sid.as_str();
    if !client.elicitations(sid).is_empty() {
        omp::PaneState::Asking
    } else if client.turn(sid) == Turn::Running {
        omp::PaneState::Working
    } else if entry.loaded && !client.bound(sid) {
        // A new connection learns a held session's turn when the poll binds it.
        omp::PaneState::Other
    } else {
        omp::PaneState::Waiting
    }
}

/// Peek's send, at any time, as a user types into a pane. Its open info cards close after the send.
pub(super) fn send(db: &Db, sid: &str, launch: &Launch, text: &str) -> Result<(), String> {
    let lock = db.answer_lock(&format!("ompsdk:{sid}"));
    let _guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    audit::available(db, sid)?;
    let entry = lookup(db, sid).filter(|entry| !entry.forget).ok_or("session not found")?;
    deliver_text(db, &entry, launch, text, None)?;
    let uri = card_source(&entry).uri;
    let mut answered = db.unresolved_cards().map_err(|error| error.to_string())?;
    answered.retain(|card| card.kind == Kind::Info && card.source.uri == uri);
    finish_cards(db, answered, &format!("prompted ompsdk:{sid}"), &mut 0);
    Ok(())
}

/// Hand an ompsdk session to a tmux window that runs `omp --resume` on its transcript. A turn
/// that was still running, or that a restart cut, resumes with the cut prompt. The work then
/// goes on where it stopped.
pub(super) fn open_cli(db: &Db, card: &Card, sid: &str, launch: &Launch) -> Result<(), String> {
    audit::available(db, sid)?;
    let entry = match lookup(db, sid) {
        Some(entry) => entry,
        None => rebuilt(card, sid)?,
    };
    let mut running = entry.cut && entry.audit_cut.is_none();
    if entry.loaded {
        running |= retrying(|| {
            let client = ompsdk::client(socket(launch)?)?;
            let running = bind(db, &client, &entry)?;
            client.close(sid)?;
            Ok(running)
        })?;
        // The daemon no longer holds it. A refusal below must not leave the poll resuming it.
        update(db, sid, |entry| {
            entry.loaded = false;
            entry.cut = false;
            entry.parked = false;
            entry.closing = false;
        })?;
    }
    if held_elsewhere(sid)? {
        return Err("session is held by another omp".to_owned());
    }
    let path = transcript_of(sid).ok_or("transcript not found")?;
    let continue_arg = if running {
        format!(" {}", shell_quote(CUT_PROMPT))
    } else {
        String::new()
    };
    let command = format!(
        "omp --resume={}{continue_arg}",
        shell_quote(&path.display().to_string())
    );
    let session = launch.session.as_deref().unwrap_or(DEFAULT_SESSION);
    let pane = tmux::new_window(session, &entry.cwd, &command).map_err(|error| error.to_string())?;
    edit(db, |state| state.sessions.retain(|entry| entry.sid != sid))?;
    let reason = format!("opened in cli {pane}");
    let open = db.unresolved_cards().map_err(|error| error.to_string())?;
    let others: Vec<Card> = open
        .into_iter()
        .filter(|other| other.id != card.id && other.source.uri == card.source.uri)
        .collect();
    let mut written = 0;
    finish_cards(db, others, &reason, &mut written);
    if record_swipe(
        db,
        &card.id,
        "done",
        None,
        Some("Open in CLI".to_owned()),
        None,
        Some(reason),
    ) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Whether another omp holds the session, for a person's own action on a card. A lease omp
/// cannot probe does not refuse the action, because omp takes the lease itself when it resumes
/// the session.
fn held_elsewhere(sid: &str) -> Result<bool, String> {
    let held = lease_held(sid)?;
    if held.is_none() {
        eprintln!("triage: ompsdk: omp could not probe the lease of {sid}");
    }
    Ok(held == Some(true))
}

/// Whether omp reports the session held by a process, so a second omp on it would clash.
/// `None` means omp could not probe the lease.
fn lease_held(sid: &str) -> Result<Option<bool>, String> {
    let output = Command::new("omp")
        .args(["session", "lease", "--json", "--", sid])
        .output()
        .map_err(|error| format!("omp session lease: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "omp session lease: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let lease: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| format!("omp session lease: {error}"))?;
    held_by(&lease, sid)
}

/// Whether omp's lease report lists `sid` as held, or `None` when omp could not probe a lease.
/// Both arrays must be present and valid, because a malformed report is not an empty inventory.
pub(super) fn held_by(lease: &Value, sid: &str) -> Result<Option<bool>, String> {
    for field in ["held", "unknown"] {
        let ids = lease[field].as_array().ok_or_else(|| format!("lease report has no {field} array"))?;
        if ids.iter().any(|id| !id.as_str().is_some_and(|s| !s.is_empty())) {
            return Err(format!("invalid {field} lease ID"));
        }
    }
    if !lease["unknown"].as_array().unwrap().is_empty() { return Ok(None); }
    Ok(Some(lease["held"].as_array().unwrap().iter().any(|id| id == sid)))
}
