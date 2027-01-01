//! Triage's dsh sessions. One `dsh --profile acp` child runs per active phase, directly in the
//! card's cwd, and the durable record next to the database decides what a restart may repeat.

use super::{Launch, Peek, Task, ompsdk_track};
use crate::db::Db;
use crate::dsh::{self, DshChild, Link, Turn};
use crate::events::{Answer, AnswerReq, Card, CardOption, CardQuestion, CardStatus, Kind, Source, Star, now_ms};
use crate::uploads::{self, Upload};
use crate::{omp, tmux};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::io::Write as _;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

const SESSION_URI_PREFIX: &str = "dsh://session/";
/// The id prefix of a question's card. The session and the question follow it.
const ASK_PREFIX: &str = "ask:dsh:";
/// The id prefix of a permission request's card.
const PERMISSION_PREFIX: &str = "dsh-permission:";
/// The run-key prefix of a follow-up turn's record. It names the card the turn answers, or the
/// session when it answers none.
const FOLLOWUP_PREFIX: &str = "followup:";

/// The line a planner's finished plan ends with. Dsh maps an aborted turn to `end_turn`, and the
/// marker is the only proof a plan finished.
pub const PLAN_MARKER: &str = "TRIAGE_PLAN_READY";

/// Which phase a dsh child serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// The read-only planner a plan or plan-into start consults first.
    Planner,
    /// The executor that runs the goal or the handed-off plan.
    Executor,
}

impl Phase {
    /// The `DSH_PERMISSION_MODE` the phase runs under. Only the planner is forced to read-only;
    /// an executor follows its task.
    pub fn permission_mode(self, task: Task) -> &'static str {
        match self {
            Self::Planner => "read-only",
            Self::Executor if task == Task::Investigate => "read-only",
            Self::Executor => "workspace-write",
        }
    }
}

/// The default selector of both phases, `<provider>/<model id>`.
pub const ROUTE: &str = "magpie/group/deepseek-v4.1-flash";
/// The effort the planner runs at unless the launch names one.
pub const PLANNER_EFFORT: &str = "max";
/// The effort the executor runs at unless the launch names one.
pub const EXECUTION_EFFORT: &str = "high";
/// The overlay every dsh phase starts with, in the directory `--dsh-route-dir` names.
pub const OVERLAY: &str = "models.patch.json";

/// A dsh model row. The selector is what a launch names, and efforts lists the levels the row offers.
#[derive(Debug, Clone)]
pub struct DshModel {
    pub selector: String,
    pub name: String,
    pub efforts: Vec<String>,
    pub provider: String,
    pub model: String,
}

/// The dsh models in the overlay `route_dir` holds, one row per provider model.
pub fn catalog(route_dir: &Path) -> Result<Vec<DshModel>, String> {
    let path = route_dir.join(OVERLAY);
    let fail = |detail: String| format!("dsh models: {}: {detail}", path.display());
    let text = std::fs::read_to_string(&path).map_err(|error| fail(error.to_string()))?;
    let overlays: Value = serde_json::from_str(&text).map_err(|error| fail(error.to_string()))?;
    let llm = overlays
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["id"] == "llm-pi-ai"))
        .ok_or_else(|| fail("no llm-pi-ai entry".to_owned()))?;
    let providers = llm["config"]["providers"].as_object().ok_or_else(|| fail("no providers".to_owned()))?;
    let mut rows: Vec<DshModel> = Vec::new();
    for (provider, config) in providers {
        for model in config["models"].as_array().into_iter().flatten() {
            let id = model["id"].as_str().unwrap_or_default();
            let selector = format!("{provider}/{id}");
            super::model_selector(Some(&selector)).map_err(fail)?;
            if rows.iter().any(|row| row.selector == selector) {
                return Err(fail(format!("{selector} is listed twice")));
            }
            let efforts = super::THINKING_LEVELS
                .iter()
                .filter(|level| **level != "off")
                .filter(|level| model["reasoningEfforts"].get(**level).is_some_and(Value::is_string))
                .map(|level| (*level).to_owned())
                .collect();
            let name = model["name"].as_str().filter(|name| !name.trim().is_empty()).unwrap_or(&selector).to_owned();
            rows.push(DshModel { selector, name, efforts, provider: provider.clone(), model: id.to_owned() });
        }
    }
    Ok(rows)
}

/// A dsh choice for one phase. Effort None leaves dsh's default for the model in place.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhaseChoice {
    pub selector: String,
    pub provider: String,
    pub model: String,
    pub effort: Option<String>,
}

/// The choices a dsh launch makes. Goal has one session, the executor. Both plan starts add a planner.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Choices {
    pub planner: Option<PhaseChoice>,
    pub executor: PhaseChoice,
    /// Whether the plan waits for a person's approval, as a standalone plan does.
    #[serde(default)]
    pub review: bool,
}

/// A choice with surrounding space removed. A blank one is unset.
fn named(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// Resolve one phase's model and effort against the catalog.
fn phase_choice(rows: &[DshModel], selector: Option<&str>, effort: Option<&str>, default_effort: &str) -> Result<PhaseChoice, String> {
    let selector = named(selector).unwrap_or(ROUTE);
    let row = rows.iter().find(|row| row.selector == selector).ok_or_else(|| format!("dsh has no model {selector}"))?;
    let effort = match named(effort) {
        Some(effort) if row.efforts.iter().any(|offered| offered == effort) => Some(effort.to_owned()),
        Some(effort) => {
            let offers = if row.efforts.is_empty() { "none".to_owned() } else { row.efforts.join(", ") };
            return Err(format!("dsh model {selector} has no effort {effort}, it offers {offers}"));
        }
        None if row.efforts.iter().any(|offered| offered == default_effort) => Some(default_effort.to_owned()),
        None => None,
    };
    Ok(PhaseChoice { selector: selector.to_owned(), provider: row.provider.clone(), model: row.model.clone(), effort })
}

/// Resolve a dsh launch's model and effort choices against the catalog.
pub fn choices(
    rows: &[DshModel],
    mode: &str,
    model: Option<&str>,
    thinking: Option<&str>,
    executor: Option<&str>,
    executor_thinking: Option<&str>,
) -> Result<Choices, String> {
    let review = mode == "plan";
    if mode != "plan-into" && (named(executor).is_some() || named(executor_thinking).is_some()) {
        return Err("executor needs mode plan-into".to_owned());
    }
    match mode {
        "goal" => Ok(Choices { planner: None, executor: phase_choice(rows, model, thinking, EXECUTION_EFFORT)?, review }),
        "plan" | "plan-into" => Ok(Choices {
            planner: Some(phase_choice(rows, model, thinking, PLANNER_EFFORT)?),
            executor: phase_choice(rows, executor, executor_thinking, EXECUTION_EFFORT)?,
            review,
        }),
        other => Err(format!("dsh has no {other} start")),
    }
}

/// The plan a planner returned, once its marker line is stripped. A response that ends anywhere
/// else, that carries no plan, or that was aborted mid-plan gives None.
pub fn plan_from_planner(text: &str) -> Option<&str> {
    let text = text.trim_end_matches(['\n', '\r', ' ', '\t']);
    let (body, last) = text.rsplit_once('\n')?;
    if last.trim_end() != PLAN_MARKER {
        return None;
    }
    let plan = body.trim_end_matches('\r');
    if plan.trim().is_empty() {
        return None;
    }
    Some(plan)
}

/// What a `session/request_permission` RPC carries once Triage has redacted it. The live RPC
/// correlates with its SID, connection generation, `toolCallId` and the earlier `tool_call` row.
#[derive(Debug, Clone)]
pub struct Permission {
    /// The SID whose session asked.
    pub sid: String,
    /// The tool dsh wants to run, redacted for display.
    pub tool_name: String,
    /// What that tool would touch, redacted for display.
    pub scope: String,
    /// The exact one-shot choices dsh offered, in the order it offered them.
    pub options: Vec<String>,
}

impl Permission {
    /// Whether Triage shows a card for this request. Without both the tool and its scope, Triage
    /// refuses before asking a human anything.
    pub fn identifiable(&self) -> bool {
        !self.tool_name.trim().is_empty() && !self.scope.trim().is_empty()
    }

    /// Whether the chosen option grants the call. Every option but a one-shot allow leaves the
    /// tool refused, and Triage answers the RPC with the refusal in that case.
    pub fn grants(&self, chosen: Option<&str>) -> bool {
        chosen == Some("allow_once")
    }
}

/// The tool calls one session announced, by id. A permission request names only its
/// `toolCallId`, so the tool and its scope come from the matching earlier update.
#[derive(Debug, Default)]
pub struct ToolCalls {
    scopes: std::collections::HashMap<String, (String, String)>,
}

impl ToolCalls {
    /// Record a `tool_call` or `tool_call_update` event. The tool name is the update's title,
    /// and the scope is its raw input rendered as JSON.
    pub fn observe(&mut self, event: &Value) {
        if event["method"] != "session/update" {
            return;
        }
        let update = &event["params"]["update"];
        if !matches!(update["sessionUpdate"].as_str(), Some("tool_call" | "tool_call_update")) {
            return;
        }
        let Some(id) = update["toolCallId"].as_str() else {
            return;
        };
        let title = update["title"].as_str().unwrap_or_default();
        // The raw input reaches the card, so it is redacted where it is recorded. Nothing else
        // needs it whole.
        let input = match &update["rawInput"] {
            Value::Null => String::new(),
            input => omp::redact_credentials(&input.to_string()),
        };
        if title.is_empty() && input.is_empty() {
            return;
        }
        self.scopes.insert(id.to_owned(), (title.to_owned(), input));
    }

    /// The permission request in `event`, correlated with its tool call. A request whose tool
    /// call was never announced keeps empty fields, and `identifiable` then refuses it.
    pub fn permission(&self, event: &Value) -> Option<Permission> {
        if event["method"] != "session/request_permission" {
            return None;
        }
        let params = &event["params"];
        let tool_call = params["toolCall"]["toolCallId"].as_str().unwrap_or_default();
        let (tool_name, scope) = self.scopes.get(tool_call).cloned().unwrap_or_default();
        Some(Permission {
            sid: params["sessionId"].as_str().unwrap_or_default().to_owned(),
            tool_name,
            scope,
            options: params["options"]
                .as_array()
                .map(|options| {
                    options
                        .iter()
                        .filter_map(|option| option["kind"].as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }
}

/// How long one permission request waits for a human answer. No answer in that time is a
/// refusal, the same as a skip.
const PERMISSION_TIMEOUT: Duration = Duration::from_secs(300);

/// Ask a person about one permission request and return the granted option. Only a fresh card
/// answer that chooses one of the two allow choices grants. The session choice also moves the
/// session to the human preset so later bash calls run without approval. A request Triage cannot
/// describe, a card nobody answers, and a child that exits first all refuse.
fn ask_permission(
    db: &Db,
    permission: &Permission,
    alive: impl Fn() -> bool,
    allow_bash: impl Fn() -> Result<bool, String>,
) -> Option<String> {
    if !permission.identifiable() {
        return None;
    }
    let mut offered: Vec<&str> = permission
        .options
        .iter()
        .map(String::as_str)
        .filter(|kind| matches!(*kind, "allow_once" | "reject_once"))
        .collect();
    if let Some(at) = offered.iter().position(|kind| *kind == "allow_once") {
        offered.insert(at + 1, "allow_session");
    }
    let created = now_ms();
    let card = Card {
        id: format!("{PERMISSION_PREFIX}{}:{created}", permission.sid),
        kind: Kind::Info,
        priority: 1,
        created_ms: created,
        source: source(Some(&permission.sid), ""),
        title: format!("dsh wants to run {}", permission.tool_name),
        star: Star::default(),
        options: offered
            .iter()
            .map(|kind| {
                let (label, description) = match *kind {
                    "allow_once" => ("Allow once".to_owned(), Some(permission.scope.clone())),
                    "allow_session" => (
                        "Allow bash for this session".to_owned(),
                        Some("Allow bash in this session without asking again. Important guards still ask.".to_owned()),
                    ),
                    _ => ("Reject".to_owned(), Some(permission.scope.clone())),
                };
                CardOption {
                    label,
                    description,
                    direction: None,
                    needs: None,
                    draft: None,
                    recommended: false,
                }
            })
            .collect(),
        allow_other: false,
        questions: Vec::new(),
        body: Some(permission.scope.clone()),
        refs: Vec::new(),
        level: Some("warning".to_owned()),
        tool_call_id: None,
        record_only: false,
        gate: None,
        report_due: false,
        // The card names no engine. The clients then offer no next prompt, and the request gets its answer first.
        engine: None,
        status: None,
        checks: Vec::new(),
        files: Vec::new(),
    };
    if db.insert_card(&card).is_err() {
        return None;
    }
    let deadline = Instant::now() + PERMISSION_TIMEOUT;
    while Instant::now() < deadline && alive() {
        match db.card(&card.id) {
            Ok(Some((_, Some(swipe)))) => {
                let fresh = swipe.at_ms >= created && swipe.action == "done";
                let chosen = swipe.option.and_then(|index| offered.get(index).copied());
                if !fresh {
                    return None;
                }
                if chosen == Some("allow_session") {
                    match allow_bash() {
                        Ok(true) => {}
                        Ok(false) => eprintln!("triage: dsh: session {} would not take the allow-bash setting", permission.sid),
                        Err(error) => eprintln!("triage: dsh: allow bash for {}: {error}", permission.sid),
                    }
                    return Some("allow_once".to_owned());
                }
                return permission.grants(chosen).then(|| "allow_once".to_owned());
            }
            Ok(_) => {}
            Err(_) => return None,
        }
        thread::sleep(Duration::from_millis(200));
    }
    // Expired or child gone without an answer. The card then closes with the expiry swipe.
    let answer_lock = db.answer_lock(&card.id);
    let _guard = answer_lock.lock().unwrap();
    let Ok(Some((_, swipe))) = db.card(&card.id) else {
        return None;
    };
    if swipe.is_none() {
        let _ = db.swipe(&crate::events::Swipe {
            card: card.id.clone(),
            action: "done".to_owned(),
            option: None,
            text: None,
            note: None,
            draft: None,
            until_ms: None,
            reason: Some("permission request expired".to_owned()),
            at_ms: now_ms(),
        });
    }
    None
}
/// Where an executor prompt stands in the durable record. The state is written before the prompt
/// reaches stdin. A restart can tell a prompt that may have been delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    /// The prompt reached stdin and no terminal result is durably recorded.
    Sent,
    /// The turn ended. Its stop reason is recorded beside this state.
    Ended,
    /// A restart found the prompt in `Sent` with no terminal result. The turn may have run, and
    /// the same prompt never goes out again. The run continues in its saved session with a new
    /// prompt, or posts a card when the launch saved too little to resume.
    Interrupted,
}

/// One dsh run's durable record. Every field Triage would need to resume, or to refuse a repeat,
/// is written here, because a restart loses the child processes and their turns.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Session {
    /// The key Triage gives the launch, stable across restarts.
    pub run: String,
    pub phase: Option<Phase>,
    pub sid: Option<String>,
    /// The card's cwd, which is the child's sandbox root.
    pub cwd: String,
    /// The brief path the launch handed its phases.
    pub brief: Option<String>,
    /// The path of the image the launch attached, which each phase's first prompt carries.
    pub attachment: Option<String>,
    /// The plan a planner finished and a handoff may use once.
    pub plan: Option<String>,
    pub planner_sid: Option<String>,
    pub executor_sid: Option<String>,
    pub route: Option<String>,
    pub effort: Option<String>,
    /// The turn number inside this run, which makes per-turn card ids deterministic.
    pub turn: u32,
    /// Where the phase's prompt stands. A restart reads this before writing anything.
    pub delivery: Option<Delivery>,
    pub stop_reason: Option<String>,
    /// Whether the task keeps its executor read-only.
    #[serde(default)]
    pub read_only: bool,
    /// The model choices the launch resolved. A resume needs them to pick the phase.
    #[serde(default)]
    pub choices: Option<Choices>,
    /// How many times a restart has resumed this run.
    #[serde(default)]
    pub resumes: u32,
    /// How many times a reply without a final report sent the executor back to its brief.
    #[serde(default)]
    pub continues: u32,
    /// Whether a report that left a step open went back to its session.
    #[serde(default)]
    pub rechecked: bool,
}

impl Session {
    /// The card source URI for a run's child.
    pub fn uri(sid: &str) -> String {
        format!("{SESSION_URI_PREFIX}{sid}")
    }

    fn brief(&self) -> Result<&Path, String> {
        self.brief.as_deref().map(Path::new).ok_or_else(|| "the run's record has no brief".to_owned())
    }

    fn image(&self) -> Result<Option<Upload>, String> {
        self.attachment.as_deref().map(|path| uploads::load(Path::new(path))).transpose()
    }

    /// The heading of the run's brief, which names its mode and task.
    fn heading(&self) -> Option<String> {
        let heading = super::brief_heading(Path::new(self.brief.as_deref()?), 120).ok()?;
        Some(heading.trim_start_matches('#').trim().to_owned()).filter(|heading| !heading.is_empty())
    }

    /// Whether a restart may continue this run. It needs the brief and choices the launch saved,
    /// and a resume count under the limit.
    fn resumable(&self) -> bool {
        self.brief.is_some() && self.choices.is_some() && self.resumes < MAX_RESUMES
    }

    /// The session a restart cut off in `phase`.
    fn cut(&self, phase: Phase) -> Option<&str> {
        self.sid.as_deref().filter(|_| self.phase == Some(phase) && self.delivery == Some(Delivery::Interrupted))
    }

    fn reviewed(&self) -> bool {
        self.choices.as_ref().is_some_and(|choices| choices.review)
    }

    /// Whether `sid` is this run's planner session, which works under the planner's choice.
    fn is_planner(&self, sid: &str) -> bool {
        self.planner_sid.as_deref() == Some(sid)
    }

    /// Whether `sid` is a planner whose plan is not approved yet. The user's words then go back
    /// to its plan.
    fn under_review(&self, sid: &str) -> bool {
        self.reviewed() && self.phase == Some(Phase::Planner) && self.planner_sid.as_deref() == Some(sid)
    }

    /// Whether the launch or the planner left work that no prompt carried out yet. A restart in
    /// that window finds a run that nothing else continues.
    fn awaits_start(&self) -> bool {
        match self.delivery {
            None => self.brief.is_some(),
            Some(Delivery::Ended) => {
                self.phase == Some(Phase::Planner)
                    && self.plan.is_some()
                    && !self.reviewed()
                    && self.stop_reason.as_deref() != Some("error")
            }
            Some(_) => false,
        }
    }
}

/// The most times restarts resume one run. A run that keeps getting cut off posts a card at
/// the limit and does not start again.
pub const MAX_RESUMES: u32 = 3;

/// Every read and write of the state file in this process takes this lock. A read then never
/// sees a file another run is still writing, and `save_run` keeps its read and write together.
static STATE: Mutex<()> = Mutex::new(());

fn locked() -> MutexGuard<'static, ()> {
    STATE.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// The durable records, kept in a private JSON file beside the database.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Store {
    pub sessions: Vec<Session>,
}

impl Store {
    /// The state file beside `db_path`. The db stem keeps two databases in one directory apart.
    pub fn path_for(db_path: &Path) -> PathBuf {
        let stem = db_path.file_stem().unwrap_or_default().to_string_lossy();
        db_path.with_file_name(format!("{stem}.dsh-sessions.json"))
    }

    /// Read the state beside `db_path`. A missing file is a first run. Unreadable or corrupt
    /// content fails, because those bytes are the only record of what a prompt already did.
    pub fn load(db_path: &Path) -> Result<Self, String> {
        let _held = locked();
        Self::read(db_path)
    }

    fn read(db_path: &Path) -> Result<Self, String> {
        let path = Self::path_for(db_path);
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| format!("dsh state at {} is corrupt: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("dsh state at {} is unreadable: {error}", path.display())),
        }
    }

    /// Write the state beside `db_path`. The file names paths and SIDs. It is private.
    pub fn save(&self, db_path: &Path) -> Result<(), String> {
        let _held = locked();
        self.write(db_path)
    }

    /// Save the record of one run and leave every other record as the file holds it. Each run
    /// works on its own copy of the state. A whole-file save from a stale copy would roll back
    /// the runs that moved on since the copy was read.
    pub fn save_run(&self, db_path: &Path, run: &str) -> Result<(), String> {
        let _held = locked();
        let mut disk = Self::read(db_path)?;
        if let Some(mine) = self.find(run) {
            match disk.sessions.iter_mut().find(|known| known.run == run) {
                Some(slot) => *slot = mine.clone(),
                None => disk.sessions.push(mine.clone()),
            }
        }
        disk.write(db_path)
    }

    /// Remove the record of one run. A follow-up turn uses it once its card is stored or never started.
    pub fn remove_run(db_path: &Path, run: &str) -> Result<(), String> {
        let _held = locked();
        let mut disk = Self::read(db_path)?;
        disk.sessions.retain(|known| known.run != run);
        disk.write(db_path)
    }

    fn write(&self, db_path: &Path) -> Result<(), String> {
        let path = Self::path_for(db_path);
        let text = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&path).map_err(|error| error.to_string())?;
        file.write_all(&text).map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        Ok(())
    }

    /// The record for a run, or None when this store never saw it.
    pub fn find(&self, run: &str) -> Option<&Session> {
        self.sessions.iter().find(|session| session.run == run)
    }

    /// The run that session `sid` belongs to. A follow-up turn's record is no run.
    fn of(&self, sid: &str) -> Option<&Session> {
        self.sessions.iter().rev().find(|session| {
            !session.run.starts_with(FOLLOWUP_PREFIX)
                && [&session.sid, &session.planner_sid, &session.executor_sid].into_iter().flatten().any(|known| known == sid)
        })
    }

    /// Take the record for a run, or start a new one for that run.
    pub fn entry(&mut self, run: &str) -> &mut Session {
        if let Some(index) = self.sessions.iter().position(|session| session.run == run) {
            return &mut self.sessions[index];
        }
        self.sessions.push(Session {
            run: run.to_owned(),
            ..Session::default()
        });
        let last = self.sessions.len() - 1;
        &mut self.sessions[last]
    }

    /// Mark every run a restart cut off as interrupted and return those runs. A run is cut off
    /// when its prompt is in `Sent`, when it never got one, or when its planner finished and no
    /// executor started. One daemon owns a database, so such a record at startup belongs to a run
    /// that will never finish.
    pub fn recover(&mut self) -> Vec<Session> {
        let mut cut = Vec::new();
        for session in &mut self.sessions {
            if session.run.starts_with(FOLLOWUP_PREFIX) {
                // A follow-up never resumes. Its card either posts now or repeats at this start.
                cut.push(session.clone());
            } else if session.delivery == Some(Delivery::Sent) || session.awaits_start() {
                session.delivery = Some(Delivery::Interrupted);
                session.stop_reason = Some("interrupted".to_owned());
                cut.push(session.clone());
            }
        }
        cut
    }
}

/// The runs at work. The prompt is out and no turn end is recorded. A run that waits on a person
/// has a card of its own. The label is the heading of the run's brief.
pub(super) fn working(db: &Db) -> Vec<Source> {
    let Ok(store) = Store::load(db.path()) else {
        return Vec::new();
    };
    let sent = store.sessions.into_iter().filter(|session| session.delivery == Some(Delivery::Sent));
    sent.map(|session| Source {
        uri: Session::uri(session.sid.as_deref().unwrap_or(&session.run)),
        label: session.heading().unwrap_or_else(|| "dsh".to_owned()),
        cwd: session.cwd,
        ..Source::default()
    })
    .filter(|source| !waiting(db, &source.uri))
    .collect()
}

/// What the card of a run says when a restart cut it and nothing continues it.
const RESTARTED: &str = "Stopped when the daemon restarted during this turn.";

/// Recover the dsh record after a restart and return how many cut runs it found. A run whose
/// launch saved what a resume needs continues at once on its own thread, in its saved session,
/// with a prompt that says what the restart did. Every other run posts a card that keeps the
/// cut turn in the inbox. A missing record is a first run and marks no run. The question and
/// permission cards of the children that are gone close, and a resumed turn asks again.
pub fn recover(db: &Db, launch: &Launch) -> Result<usize, String> {
    close_waiting(db, |_| true, "the daemon restarted");
    let mut store = Store::load(db.path())?;
    let cut = store.recover();
    let host = Host::of(db.path(), launch).ok();
    let (resume, post): (Vec<Session>, Vec<Session>) = cut.iter().cloned().partition(|session| host.is_some() && session.resumable());
    for session in &resume {
        store.entry(&session.run).resumes += 1;
    }
    if !cut.is_empty() {
        store.save(db.path())?;
    }
    for session in post {
        post_cut(db, &session);
    }
    if let Some(host) = host {
        for session in resume {
            let host = host.clone();
            thread::spawn(move || advance(&host, &session.run));
        }
    }
    Ok(cut.len())
}

/// Post the card of a run a restart ended. A follow-up keeps the star and owed state of the card
/// it answered, and its record goes once the card is stored, so a failed post repeats at the
/// next start.
fn post_cut(db: &Db, session: &Session) {
    let followup = session.run.strip_prefix(FOLLOWUP_PREFIX);
    let (star, owed) = match followup.map(|card| db.card(card)) {
        Some(Ok(Some((card, _)))) => (card.star, card.status == Some(CardStatus::NoFinalReport)),
        Some(_) => (Star::default(), false),
        None => (super::trail(db, &session.run, 0).0, true),
    };
    let sid = session.sid.as_deref();
    let card = reply_card(sid, Path::new(&session.cwd), star, "", session.read_only, owed, Some(RESTARTED));
    if post(db, sid.unwrap_or_default(), &card) && followup.is_some() {
        let _ = Store::remove_run(db.path(), &session.run);
    }
}

/// The `value` of the `model` option that encodes `provider` and `model`. dsh encodes each pair as
/// a JSON array, and the value must go back unchanged.
fn model_value(config_options: &Value, provider: &str, model: &str) -> Option<String> {
    let entry = config_options.as_array()?.iter().find(|option| option["id"] == "model")?;
    entry["options"].as_array()?.iter().flat_map(|group| group["options"].as_array().into_iter().flatten()).find_map(|option| {
        let value = option["value"].as_str()?;
        let (p, m) = serde_json::from_str::<(String, String)>(value).ok()?;
        (p == provider && m == model).then(|| value.to_owned())
    })
}

/// The `currentValue` of the config entry named `id` in dsh's `configOptions` array.
fn config_value(config_options: &Value, id: &str) -> Option<String> {
    let entry = config_options.as_array()?.iter().find(|option| option["id"] == id)?;
    Some(entry["currentValue"].as_str().unwrap_or_default().to_owned())
}

/// The `reasoning_effort` options the reply offers, as their values.
fn effort_values(config_options: &Value) -> Vec<String> {
    config_options
        .as_array()
        .and_then(|entries| entries.iter().find(|option| option["id"] == "reasoning_effort"))
        .and_then(|entry| entry["options"].as_array())
        .map(|options| options.iter().filter_map(|option| option["value"].as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// Set the phase's model, then its effort when one is chosen, and read each back before any
/// prompt. A model or effort dsh does not offer is refused here, before inference. Returns the
/// effort dsh reports for the session, or None when it reports none.
pub fn configure(child: &DshChild, session: &str, choice: &PhaseChoice, config_options: &Value) -> Result<Option<String>, String> {
    let value = model_value(config_options, &choice.provider, &choice.model)
        .ok_or_else(|| format!("dsh offers no model {}", choice.selector))?;
    let reply = child.call(
        "session/set_config_option",
        json!({"sessionId": session, "configId": "model", "value": value}),
    )?;
    let current = config_value(&reply["configOptions"], "model").unwrap_or_default();
    if current != value {
        return Err(format!("dsh did not take model={value}, it reports {current:?}"));
    }
    let Some(effort) = &choice.effort else {
        return Ok(config_value(&reply["configOptions"], "reasoning_effort").filter(|value| !value.is_empty()));
    };
    if !effort_values(&reply["configOptions"]).contains(effort) {
        return Err(format!("dsh offers no effort {effort} for {}", choice.selector));
    }
    let reply = child.call(
        "session/set_config_option",
        json!({"sessionId": session, "configId": "reasoning_effort", "value": effort}),
    )?;
    let current = config_value(&reply["configOptions"], "reasoning_effort").unwrap_or_default();
    if &current != effort {
        return Err(format!("dsh did not take reasoning_effort={effort}, it reports {current:?}"));
    }
    Ok(Some(current).filter(|value| !value.is_empty()))
}

/// Where dsh runs, and the database its runs post to and keep their records beside.
#[derive(Debug, Clone)]
pub(super) struct Host {
    db_path: PathBuf,
    bin: PathBuf,
    routes: PathBuf,
}

impl Host {
    pub(super) fn of(db_path: &Path, launch: &Launch) -> Result<Self, String> {
        // A child without its route overlay runs on dsh's stock route.
        let routes = launch.dsh_route_dir.clone().ok_or("dsh needs --dsh-route-dir for its Magpie routes")?;
        let bin = launch.dsh_bin.clone().unwrap_or_else(|| PathBuf::from("dsh"));
        Ok(Self { db_path: db_path.to_owned(), bin, routes })
    }
}

/// The child that serves each session in this process, by session id. A session whose child is
/// still starting has none yet.
static SERVED: Mutex<BTreeMap<String, Option<Arc<Link>>>> = Mutex::new(BTreeMap::new());

fn served() -> MutexGuard<'static, BTreeMap<String, Option<Arc<Link>>>> {
    SERVED.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// How long a new turn waits for a session's last child to exit. A stopped child ends its turn,
/// saves the session and exits within it.
const SLOT_WAIT: Duration = Duration::from_secs(15);

/// This process's hold on a session. Two children on one session would write over each other, so
/// a new one starts only after the hold of the last one is dropped.
struct Slot(String);

impl Slot {
    fn hold(sid: &str) -> Result<Self, String> {
        Ok(Self::hold_unless(sid, || Ok(false))?.expect("nothing else takes the session"))
    }

    /// Hold the session, or return None once `taken` says that its running child did the work.
    fn hold_unless(sid: &str, mut taken: impl FnMut() -> Result<bool, String>) -> Result<Option<Self>, String> {
        let deadline = Instant::now() + SLOT_WAIT;
        loop {
            if taken()? {
                return Ok(None);
            }
            if let Entry::Vacant(free) = served().entry(sid.to_owned()) {
                free.insert(None);
                return Ok(Some(Self(sid.to_owned())));
            }
            if Instant::now() >= deadline {
                return Err("session is busy".to_owned());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn serve(&self, link: &Arc<Link>) {
        served().insert(self.0.clone(), Some(Arc::clone(link)));
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        served().remove(&self.0);
    }
}

/// The child that serves `sid`, or None for an idle session. A child that is still starting is
/// waited for.
fn link(sid: &str) -> Option<Arc<Link>> {
    let deadline = Instant::now() + SLOT_WAIT;
    loop {
        let known = served().get(sid)?.clone();
        if known.is_some() || Instant::now() >= deadline {
            return known;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// A child with its session open. A drop lets the child save the session and exit, and then
/// gives the session up.
struct Open {
    child: DshChild,
    slot: Slot,
    effort: Option<String>,
}

/// Start a child under `mode` and open its session. A held slot reopens the session it names,
/// which keeps the model and effort it had unless `choice` names them. Without one a new session
/// starts. None means a person ended the session while it opened.
fn open_session(host: &Host, cwd: &Path, mode: &str, choice: Option<&PhaseChoice>, resume: Option<Slot>) -> Result<Option<Open>, String> {
    // Declared before the child, so a failure drops the child first and then the hold.
    let mut slot = resume;
    let env = [("DSH_PERMISSION_MODE".to_owned(), mode.to_owned())];
    let child = dsh::spawn(&host.bin, cwd, &[host.routes.join(OVERLAY)], &env)?;
    let opened = (|| -> Result<Option<String>, String> {
        if let Some(slot) = &slot {
            slot.serve(&child.link);
        }
        let initialized = child.call("initialize", json!({"protocolVersion": dsh::PROTOCOL_VERSION}))?;
        if initialized["protocolVersion"] != dsh::PROTOCOL_VERSION {
            return Err("dsh speaks another ACP version".to_owned());
        }
        let cwd = cwd.display().to_string();
        let options = match &slot {
            Some(slot) => dsh::resume_session(&child, &slot.0, &cwd)?,
            None => {
                let created = child.call("session/new", json!({"cwd": cwd, "mcpServers": []}))?;
                let new = Slot::hold(created["sessionId"].as_str().ok_or("session/new gave no sessionId")?)?;
                new.serve(&child.link);
                slot = Some(new);
                created["configOptions"].clone()
            }
        };
        let sid = slot.as_ref().map_or("", |slot| slot.0.as_str());
        choice.map_or(Ok(None), |choice| configure(&child, sid, choice, &options))
    })();
    if child.link.stopped() {
        return Ok(None);
    }
    let effort = opened?;
    Ok(slot.map(|slot| Open { child, slot, effort }))
}

/// The brief prompt a dsh session starts with. It names the brief file and asks for all of it,
/// the same way the other engines' first prompts do.
fn first_prompt(brief: &Path) -> Result<String, String> {
    Ok(format!(
        "Carry out the triage brief saved at {}. Read the whole file before you start and again before you finish. It holds the full task and the report format. End your reply with the line {GOAL_MARKER} on its own line once the whole brief is finished.\n\n{}",
        brief.display(),
        brief_text(brief)?
    ))
}

fn brief_text(brief: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(brief).map_err(|error| format!("could not read brief: {error}"))?;
    Ok(text.trim().to_owned())
}

/// The line a goal reply ends with when the whole brief is finished.
pub const GOAL_MARKER: &str = "TRIAGE_GOAL_DONE";

/// The prompt a turn gets after a reply that is no final report. A goal's prompt repeats its
/// marker contract.
fn continue_prompt(brief: &Path, goal: bool) -> String {
    if goal {
        return format!(
            "Keep going on the brief at {}. Read the whole file again if you need it. End your reply with the line {GOAL_MARKER} on its own line once the whole brief is finished.",
            brief.display()
        );
    }
    format!(
        "Continue the triage brief at {}. Finish every open part, then reply with the final report its format describes, starting with the ENVOY_STATUS line.",
        brief.display()
    )
}

/// The line every resumed prompt opens with. The session's own history shows how far it got.
const RESTART_NOTE: &str = "The daemon restarted and cut your last turn off.";

/// The prompt a resumed goal turn gets. The cut turn may have changed files, which the session
/// checks before it does more.
fn goal_resume_prompt(brief: &Path) -> String {
    format!(
        "{RESTART_NOTE} Check what your work has already changed, then keep going on the brief at {} without repeating a finished step. End your reply with the line {GOAL_MARKER} on its own line once the whole brief is finished.",
        brief.display()
    )
}

/// What every planning prompt asks for. The executor gets the brief beside the plan, and a card
/// shows the plan's heading as its title.
fn plan_rules() -> String {
    format!(
        "Do not change any file or run any command that edits state. Reply with the complete plan as assistant text. Open it with a heading that names the change. Leave out the brief and its report format, because the session that carries out the plan gets both. End the reply with the line {PLAN_MARKER} on its own line."
    )
}

/// The prompt a resumed planner gets. It still only reads, and its plan still ends with the marker.
fn planner_resume_prompt(brief: &Path) -> String {
    format!(
        "{RESTART_NOTE} Keep planning the brief at {}. {}",
        brief.display(),
        plan_rules()
    )
}

/// The prompt a resumed executor gets. Its history already holds the approved plan.
fn executor_resume_prompt(brief: &Path) -> String {
    format!(
        "{RESTART_NOTE} Check what your work has already changed, then keep carrying out the approved plan for the brief at {} without repeating a finished step.",
        brief.display()
    )
}

/// The planner prompt. It asks for the whole plan as assistant text and fixes the marker line
/// the plan must end with.
fn planner_prompt(brief: &Path) -> Result<String, String> {
    Ok(format!(
        "Plan this task. {}\n\n{}",
        plan_rules(),
        brief_text(brief)?
    ))
}

/// What the card of a planner says when its reply holds no finished plan to carry out.
const UNPLANNED: &str = "Stopped because the planner's reply does not end with a finished plan.";

/// The prompt that sends a planner back to its plan with the user's words.
fn refine_prompt(words: &str) -> String {
    format!(
        "{words}\n\nThe plan is not approved yet. Answer any question first, then revise the plan where these words call for it. {}",
        plan_rules()
    )
}

/// The executor prompt. It carries the original brief and the approved plan.
fn executor_prompt(brief: &Path, plan: &str) -> Result<String, String> {
    Ok(format!(
        "Carry out the approved plan for the brief below. Follow the plan.\n\nApproved plan:\n\n{plan}\n\nBrief:\n\n{}",
        brief_text(brief)?
    ))
}

/// One run at work, from the record a restart would read.
struct Run<'a> {
    host: &'a Host,
    db: Db,
    store: Store,
    key: &'a str,
}

impl<'a> Run<'a> {
    fn load(host: &'a Host, key: &'a str) -> Result<Self, String> {
        let db = Db::open(&host.db_path).map_err(|error| error.to_string())?;
        Ok(Self { host, db, store: Store::load(&host.db_path)?, key })
    }

    fn session(&mut self) -> &mut Session {
        self.store.entry(self.key)
    }

    fn save(&self) -> Result<(), String> {
        self.store.save_run(&self.host.db_path, self.key)
    }

    /// Put the phase whose session just opened on the record. The next prompt saves it.
    fn enter(&mut self, phase: Phase, open: &Open, choice: &PhaseChoice) {
        let session = self.session();
        session.phase = Some(phase);
        session.sid = Some(open.slot.0.clone());
        match phase {
            Phase::Planner => session.planner_sid = Some(open.slot.0.clone()),
            Phase::Executor => session.executor_sid = Some(open.slot.0.clone()),
        }
        session.route = Some(choice.selector.clone());
        session.effort = open.effort.clone();
    }

    /// Send one prompt and wait for its turn to end. The record says so before the prompt is
    /// written, and a restart then never sends it again. None means a person ended the session.
    fn turn(&mut self, open: &Open, content: Value) -> Result<Option<Turn>, String> {
        let session = self.session();
        session.turn += 1;
        session.delivery = Some(Delivery::Sent);
        let cwd = session.cwd.clone();
        self.save()?;
        let outcome = serve_turn(open, &self.db, &cwd, content);
        let stopped = open.child.link.stopped();
        let session = self.session();
        session.delivery = Some(Delivery::Ended);
        session.stop_reason = Some(match &outcome {
            _ if stopped => "closed".to_owned(),
            Ok(turn) => turn.stop_reason.clone(),
            Err(_) => "error".to_owned(),
        });
        self.save()?;
        if stopped { Ok(None) } else { outcome.map(Some) }
    }

    /// Run the planner and save its plan. `refine` holds the planner's session and the user's
    /// words about its last plan. A planner a restart cut reopens its session. None means the run
    /// ended here, with its card posted or by a person.
    fn plan(&mut self, planner: &PhaseChoice, review: bool, refine: Option<(Slot, &str)>) -> Result<Option<String>, String> {
        let session = self.session().clone();
        let cwd = PathBuf::from(&session.cwd);
        let brief = session.brief()?;
        let (resume, content) = match (refine, session.cut(Phase::Planner)) {
            (Some((slot, words)), _) => (Some(slot), dsh::content(&refine_prompt(words), None)),
            (None, Some(sid)) => (Some(Slot::hold(sid)?), dsh::content(&planner_resume_prompt(brief), None)),
            (None, None) => (None, dsh::content(&planner_prompt(brief)?, session.image()?.as_ref())),
        };
        let mode = Phase::Planner.permission_mode(Task::Investigate);
        let Some(open) = open_session(self.host, &cwd, mode, Some(planner), resume)? else {
            return Ok(None);
        };
        self.session().plan = None;
        self.enter(Phase::Planner, &open, planner);
        let Some(turn) = self.turn(&open, content)? else {
            return Ok(None);
        };
        let sid = open.slot.0.clone();
        drop(open);
        let plan = plan_from_planner(turn.final_text()).map(str::to_owned);
        let stopped = turn.stopped().or_else(|| (plan.is_none() && !review).then(|| UNPLANNED.to_owned()));
        let (Some(plan), None) = (plan, &stopped) else {
            let star = super::trail(&self.db, self.key, 0).0;
            let mut card = reply_card(Some(&sid), &cwd, star, turn.final_text(), false, false, stopped.as_deref());
            // A planner owes a plan and no report.
            card.report_due = false;
            post(&self.db, &sid, &card);
            return Ok(None);
        };
        self.session().plan = Some(plan.clone());
        self.save()?;
        if review {
            post(&self.db, &sid, &plan_card(&self.db, self.key, &sid, &session, &plan));
            return Ok(None);
        }
        Ok(Some(plan))
    }

    /// Run the executor to its final report and post it. A goal has no plan and works from the
    /// brief alone. A reply that is no final report sends the session back to its brief, up to
    /// `MAX_CONTINUES` times. A report that leaves a step of an approved plan open goes back once.
    /// An executor a restart cut reopens its session.
    fn execute(&mut self, choices: &Choices, plan: Option<&str>) -> Result<(), String> {
        let session = self.session().clone();
        let cwd = PathBuf::from(&session.cwd);
        let brief = session.brief()?;
        // A session on the record means a prompt may have reached the executor. Only a restart's
        // cut starts it again, and then in that session.
        let cut = session.cut(Phase::Executor);
        if cut.is_none() && session.phase == Some(Phase::Executor) {
            return Err(format!("run {} already has a session", self.key));
        }
        let mut content = match (cut, plan) {
            (Some(_), Some(_)) => dsh::content(&executor_resume_prompt(brief), None),
            (Some(_), None) => dsh::content(&goal_resume_prompt(brief), None),
            (None, Some(plan)) => dsh::content(&executor_prompt(brief, plan)?, session.image()?.as_ref()),
            (None, None) => dsh::content(&first_prompt(brief)?, session.image()?.as_ref()),
        };
        let mode = Phase::Executor.permission_mode(if session.read_only { Task::Investigate } else { Task::Act });
        let resume = cut.map(Slot::hold).transpose()?;
        let Some(open) = open_session(self.host, &cwd, mode, Some(&choices.executor), resume)? else {
            return Ok(());
        };
        self.enter(Phase::Executor, &open, &choices.executor);
        let sid = open.slot.0.clone();
        let star = super::trail(&self.db, self.key, 0).0;
        let card = loop {
            let Some(turn) = self.turn(&open, content)? else {
                return Ok(());
            };
            let (reply, stopped) = (turn.final_text(), turn.stopped());
            let card = reply_card(Some(&sid), &cwd, star.clone(), reply, session.read_only, true, stopped.as_deref());
            let finished = stopped.is_some() || !card.report_due || reply.contains(GOAL_MARKER);
            let record = self.session();
            if !finished && record.continues < ompsdk_track::MAX_CONTINUES {
                record.continues += 1;
                content = dsh::content(&continue_prompt(brief, plan.is_none()), None);
            } else if plan.is_some() && !session.read_only && !record.rechecked && ompsdk_track::leaves_step_open(&card) {
                record.rechecked = true;
                content = dsh::content(&ompsdk_track::brief_prompt(ompsdk_track::RECHECK_PROMPT, &brief.display().to_string()), None);
            } else {
                break card;
            }
        };
        drop(open);
        post(&self.db, &sid, &card);
        Ok(())
    }

    /// Run a turn on the user's words in a session that is idle, and post the reply. It keeps
    /// the star of the card it answers. `choice` moves the session to that model first.
    fn follow_up(&mut self, slot: Slot, words: &str, star: super::Star, owed: bool, choice: Option<&PhaseChoice>) -> Result<(), String> {
        let sid = slot.0.clone();
        let cwd = PathBuf::from(&self.session().cwd);
        let mode = Phase::Executor.permission_mode(Task::Act);
        let answered = open_session(self.host, &cwd, mode, choice, Some(slot)).and_then(|open| match open {
            Some(open) => self.turn(&open, dsh::content(words, None)),
            None => Ok(None),
        });
        let card = match answered {
            Ok(None) => None,
            Ok(Some(turn)) => Some(reply_card(Some(&sid), &cwd, star, turn.final_text(), false, owed, turn.stopped().as_deref())),
            Err(error) => Some(reply_card(Some(&sid), &cwd, star, "", false, owed, Some(&format!("Stopped with error: {error}")))),
        };
        if card.is_none_or(|card| post(&self.db, &sid, &card)) {
            Store::remove_run(&self.host.db_path, self.key)?;
        }
        Ok(())
    }
}

/// Run one turn. A question and a permission request each get a card, and a card nobody answered
/// closes with the turn. A tool call update names the tool a permission request is about.
fn serve_turn(open: &Open, db: &Db, cwd: &str, content: Value) -> Result<Turn, String> {
    let (sid, link) = (open.slot.0.as_str(), &open.child.link);
    let mut calls = ToolCalls::default();
    let turn = dsh::prompt(&open.child, sid, content, |event| {
        match event["method"].as_str() {
            Some("_triage/ask") => {
                if let Err(error) = db.insert_card(&ask_card(sid, cwd, &event["params"])) {
                    eprintln!("triage: dsh: could not post a question of {sid}: {error}");
                }
            }
            Some("_triage/closed") => {
                let id = ask_id(sid, &event["params"]);
                close_waiting(db, |card| card.id == id, "answered elsewhere");
            }
            _ => {}
        }
        calls.observe(event);
        let permission = calls.permission(event)?;
        ask_permission(db, &permission, || link.alive() && !link.stopped(), || link.allow_bash(sid))
    });
    let uri = Session::uri(sid);
    close_waiting(db, |card| card.source.uri == uri, "the session went on");
    turn
}

/// Whether a dsh session waits on this card's answer.
fn waits(card: &Card) -> bool {
    card.id.starts_with(ASK_PREFIX) || card.id.starts_with(PERMISSION_PREFIX)
}

/// Finish the open question and permission cards that `which` picks.
fn close_waiting(db: &Db, which: impl Fn(&Card) -> bool, reason: &str) {
    let mut open = db.unresolved_cards().unwrap_or_default();
    open.retain(|card| waits(card) && which(card));
    super::finish_cards(db, open, reason, &mut 0);
}

fn ask_id(sid: &str, params: &Value) -> String {
    format!("{ASK_PREFIX}{sid}:{}", params["id"].as_str().unwrap_or_default())
}

fn source(sid: Option<&str>, cwd: &str) -> Source {
    Source {
        uri: sid.map_or_else(|| "triage://launch".to_owned(), Session::uri),
        label: "dsh".to_owned(),
        cwd: cwd.to_owned(),
        ..Source::default()
    }
}

/// The card for the questions of one `_triage/ask`. dsh takes custom text on every question.
fn ask_card(sid: &str, cwd: &str, params: &Value) -> Card {
    let said = |value: &Value| value.as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned);
    let asked = params["questions"].as_array().map(Vec::as_slice).unwrap_or_default();
    let questions: Vec<CardQuestion> = asked
        .iter()
        .enumerate()
        .map(|(index, asked)| CardQuestion {
            label: said(&asked["header"]).unwrap_or_else(|| format!("Question {}", index + 1)),
            question: said(&asked["question"]).unwrap_or_default(),
            options: asked["options"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|option| CardOption {
                    label: said(&option["label"]).unwrap_or_default(),
                    description: said(&option["description"]),
                    ..CardOption::default()
                })
                .collect(),
            allow_other: true,
            star: None,
            multi: asked["multiSelect"] == true,
        })
        .collect();
    let first = questions.first().cloned();
    let question = first.as_ref().map(|first| first.question.clone()).unwrap_or_default();
    let details: Vec<String> = asked.iter().filter_map(|asked| said(&asked["detail"])).collect();
    Card {
        id: ask_id(sid, params),
        kind: Kind::Ask,
        priority: 1,
        created_ms: now_ms(),
        source: source(Some(sid), cwd),
        title: question.clone(),
        star: Star { task: question, ..Star::default() },
        options: first.as_ref().map(|first| first.options.clone()).unwrap_or_default(),
        allow_other: true,
        questions: if questions.len() > 1 || first.is_some_and(|first| first.multi) { questions } else { Vec::new() },
        body: (!details.is_empty()).then(|| details.join("\n\n")),
        refs: Vec::new(),
        level: None,
        tool_call_id: said(&params["id"]),
        record_only: false,
        gate: None,
        report_due: false,
        engine: Some("dsh".to_owned()),
        status: Some(CardStatus::Waiting),
        checks: Vec::new(),
        files: Vec::new(),
    }
}

/// The card that asks the user to approve or refine a planner's plan.
fn plan_card(db: &Db, run: &str, sid: &str, session: &Session, plan: &str) -> Card {
    let heading = session.heading().unwrap_or_else(|| "dsh".to_owned());
    let option = |label: &str, recommended| CardOption { label: label.to_owned(), recommended, ..CardOption::default() };
    Card {
        id: format!("plan:dsh:{sid}:{}", now_ms()),
        kind: Kind::Plan,
        priority: 1,
        created_ms: now_ms(),
        source: source(Some(sid), &session.cwd),
        // The heading of a brief opens with its mode and task.
        title: format!("Plan ready: {}", heading.split_once(": ").map_or(heading.as_str(), |(_, task)| task)),
        star: super::trail(db, run, 0).0,
        options: vec![option("Approve", true), option("Refine", false)],
        allow_other: true,
        questions: Vec::new(),
        body: Some(omp::redact_credentials(plan)),
        refs: Vec::new(),
        level: None,
        tool_call_id: None,
        record_only: false,
        gate: None,
        report_due: false,
        engine: Some("dsh".to_owned()),
        status: Some(CardStatus::PlanReady),
        checks: Vec::new(),
        files: Vec::new(),
    }
}

/// The card for a dsh reply. `sid` names the session a next prompt resumes. A run that failed
/// before it had one posts under the launcher. `owed` means the session still owes a report.
/// `stopped` says why the turn ended early, and its card is a warning.
fn reply_card(
    sid: Option<&str>,
    cwd: &Path,
    star: Star,
    reply: &str,
    investigation: bool,
    owed: bool,
    stopped: Option<&str>,
) -> Card {
    let reply = reply.replace(GOAL_MARKER, "");
    let text = match (reply.trim(), stopped) {
        ("", None) => "The session ended its turn with no reply.".to_owned(),
        ("", Some(stopped)) => stopped.to_owned(),
        (reply, None) => reply.to_owned(),
        (reply, Some(stopped)) => format!("{reply}\n\n{stopped}"),
    };
    let mut turn = super::reply_turn(text, None, investigation, owed);
    if stopped.is_some() {
        turn.report_due = false;
        turn.action.clear();
        turn.status = CardStatus::Incomplete;
        turn.level = "warn";
    }
    let id = format!("done:dsh:{}:{}", sid.unwrap_or("launch"), now_ms());
    let mut card = super::turn_card(id, source(sid, &cwd.display().to_string()), Vec::new(), star, turn);
    card.engine = Some("dsh".to_owned());
    card
}

/// Store a session's card and close the older ones it takes the place of. A card the user put
/// off stays, except a plan, which the session has moved past. Returns false when the card could
/// not be stored.
fn post(db: &Db, sid: &str, card: &Card) -> bool {
    if let Err(error) = db.insert_card(card) {
        eprintln!("triage: dsh: could not post {}: {error}", card.id);
        return false;
    }
    let uri = Session::uri(sid);
    let mut older = db.unresolved_cards().unwrap_or_default();
    older.retain(|older| {
        older.id != card.id
            && older.source.uri == uri
            && (older.kind == Kind::Plan
                || matches!(db.card(&older.id), Ok(Some((_, swipe))) if super::queued_for_answer(swipe.as_ref())))
    });
    super::finish_cards(db, older, "superseded", &mut 0);
    true
}

/// Close the record of a run that failed, and post the error. A record left open would start the
/// run again at the next restart. The card names the session the failed phase reached, which a
/// next prompt can resume.
fn fail(host: &Host, key: &str, error: &str) {
    let posted = Run::load(host, key).map(|mut run| {
        let session = run.session();
        session.delivery = Some(Delivery::Ended);
        session.stop_reason = Some("error".to_owned());
        let session = session.clone();
        if let Err(error) = run.save() {
            eprintln!("triage: dsh: could not record the failure of {key}: {error}");
        }
        let star = super::trail(&run.db, key, 0).0;
        let stopped = format!("Stopped with error: {error}");
        let cwd = Path::new(&session.cwd);
        let card = reply_card(session.sid.as_deref(), cwd, star, "", session.read_only, true, Some(&stopped));
        post(&run.db, session.sid.as_deref().unwrap_or_default(), &card)
    });
    if let Err(lost) = posted {
        eprintln!("triage: dsh: {key} failed ({error}), and its card could not be posted: {lost}");
    }
}

/// Record a launch. Its run then starts from the record, as a run that a restart cut does.
#[allow(clippy::too_many_arguments)] // Each argument is one input of the run, and grouping them would add a type used once.
fn record(host: &Host, cwd: &Path, brief: &Path, image: Option<&Path>, key: &str, choices: &Choices, read_only: bool) -> Result<(), String> {
    let mut store = Store::load(&host.db_path)?;
    if store.find(key).is_some_and(|session| session.sid.is_some()) {
        return Err(format!("run {key} already has a session"));
    }
    *store.entry(key) = Session {
        run: key.to_owned(),
        cwd: cwd.display().to_string(),
        brief: Some(brief.display().to_string()),
        attachment: image.map(|image| image.display().to_string()),
        read_only,
        choices: Some(choices.clone()),
        ..Session::default()
    };
    store.save_run(&host.db_path, key)
}

/// Carry a run from where its record stands to the card it ends with. A goal has no planner. A
/// plan already on the record goes straight to the executor.
fn run(host: &Host, key: &str) -> Result<(), String> {
    let mut run = Run::load(host, key)?;
    let session = run.session().clone();
    let choices = session.choices.ok_or("the run's record lacks its choices")?;
    let plan = match (&choices.planner, session.plan) {
        (None, _) => None,
        (Some(_), Some(plan)) => Some(plan),
        (Some(planner), None) => match run.plan(planner, choices.review, None)? {
            Some(plan) => Some(plan),
            None => return Ok(()),
        },
    };
    run.execute(&choices, plan.as_deref())
}

/// Run a launch to its end and post a card when it fails. A run that ends on its own posts its
/// own card. The caller gives this a thread, because a run lasts as long as its turns.
#[allow(clippy::too_many_arguments)] // Each argument is one input of the run, and grouping them would add a type used once.
pub(super) fn launch(host: &Host, cwd: &Path, brief: &Path, image: Option<&Path>, key: &str, choices: &Choices, read_only: bool) {
    if let Err(error) = record(host, cwd, brief, image, key, choices, read_only) {
        eprintln!("triage: dsh: could not record {key}: {error}");
        return;
    }
    advance(host, key);
}

/// Carry a recorded run on, and post the error when it fails.
fn advance(host: &Host, key: &str) {
    if let Err(error) = run(host, key) {
        fail(host, key, &error);
    }
}

/// The id of the dsh session a card came from.
pub(super) fn session_id(card: &Card) -> Option<&str> {
    card.source.uri.strip_prefix(SESSION_URI_PREFIX).filter(|sid| !sid.is_empty())
}

/// The planner whose plan the session `sid` carries out.
pub(super) fn planner_of(db_path: &Path, sid: &str) -> Option<String> {
    Store::load(db_path).ok()?.of(sid)?.planner_sid.clone().filter(|planner| planner != sid)
}

/// The model session `sid` runs on, from the choices its run recorded.
pub(super) fn model_of(db_path: &Path, sid: &str) -> Option<String> {
    let store = Store::load(db_path).ok()?;
    let session = store.of(sid)?;
    let choices = session.choices.as_ref()?;
    let choice = if session.is_planner(sid) { choices.planner.as_ref()? } else { &choices.executor };
    Some(choice.selector.clone())
}

/// The choice that moves a session to `selector` and leaves its effort to dsh.
fn switch_choice(routes: &Path, selector: &str) -> Result<PhaseChoice, String> {
    let rows = catalog(routes)?;
    let row = rows
        .iter()
        .find(|row| row.selector == selector)
        .ok_or_else(|| format!("dsh has no model {selector}"))?;
    Ok(PhaseChoice { selector: selector.to_owned(), provider: row.provider.clone(), model: row.model.clone(), effort: None })
}

/// Give a session the user's words. A running turn takes them as a message, which also closes
/// its open question. An idle session starts a new turn, and that turn's own thread posts the
/// reply. A planner that waits for approval revises its plan. `card` is the card they answer.
/// `model` moves the session to that model first, and a session in a turn refuses it.
fn deliver(db: &Db, sid: &str, card: Option<&Card>, launch: &Launch, words: &str, model: Option<&str>) -> Result<(), String> {
    let choice = match model {
        Some(model) => Some(switch_choice(&Host::of(db.path(), launch)?.routes, model)?),
        None => None,
    };
    // A child between two turns takes no message, and one that is done lets the session go.
    let steered = || match link(sid) {
        Some(_) if choice.is_some() => Err(super::MID_TURN.to_owned()),
        Some(link) => link.steer(sid, words),
        None => Ok(false),
    };
    let Some(slot) = Slot::hold_unless(sid, steered)? else {
        return Ok(());
    };
    let host = Host::of(db.path(), launch)?;
    let mut store = Store::load(db.path())?;
    let origin = store.of(sid).cloned();
    let cwd = match (card, &origin) {
        (Some(card), _) => super::workdir(&card.source.cwd)?,
        (None, Some(origin)) => origin.cwd.clone(),
        (None, None) => return Err("session not found".to_owned()),
    };
    let words = words.to_owned();
    // The run's record names the model its session runs on. The next sheet reads it from there.
    if let (Some(choice), Some(origin)) = (&choice, &origin)
        && let Some(choices) = store.entry(&origin.run).choices.as_mut()
    {
        if origin.is_planner(sid) {
            choices.planner = Some(choice.clone());
        } else {
            choices.executor = choice.clone();
        }
        store.save_run(db.path(), &origin.run)?;
    }
    if let Some(origin) = origin.as_ref().filter(|origin| origin.under_review(sid)) {
        let key = origin.run.clone();
        let planned = origin.choices.as_ref().and_then(|choices| choices.planner.clone());
        let planner = choice.or(planned).ok_or("the run has no planner")?;
        thread::spawn(move || {
            let refined = Run::load(&host, &key).and_then(|mut run| run.plan(&planner, true, Some((slot, &words))));
            if let Err(error) = refined {
                fail(&host, &key, &error);
            }
        });
        return Ok(());
    }
    let (star, owed) = match (card, &origin) {
        (Some(card), _) => (card.star.clone(), card.status == Some(CardStatus::NoFinalReport)),
        (None, Some(origin)) => (super::trail(db, &origin.run, 0).0, false),
        (None, None) => (Star::default(), false),
    };
    // The record lands before the turn starts. A restart then posts a card for a turn it cut.
    let key = format!("{FOLLOWUP_PREFIX}{}", card.map_or(sid, |card| card.id.as_str()));
    *store.entry(&key) = Session {
        run: key.clone(),
        sid: Some(sid.to_owned()),
        cwd,
        // The brief names the session in the In flight list.
        brief: origin.and_then(|origin| origin.brief),
        delivery: Some(Delivery::Sent),
        ..Session::default()
    };
    store.save_run(db.path(), &key).map_err(|error| format!("could not save the follow-up: {error}"))?;
    thread::spawn(move || {
        let answered = Run::load(&host, &key).and_then(|mut run| run.follow_up(slot, &words, star, owed, choice.as_ref()));
        if let Err(error) = answered {
            eprintln!("triage: dsh: {key}: {error}");
        }
    });
    Ok(())
}

/// Resolve `card` with what the user did to its session.
fn resolve(db: &Db, card: &Card, did: &str, note: Option<&str>, reason: String) -> Result<(), String> {
    if super::record_swipe(db, &card.id, "done", None, Some(did.to_owned()), note.map(str::to_owned), Some(reason)) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Send the user's words to the session a card names.
pub(super) fn prompt(db: &Db, card: &Card, sid: &str, launch: &Launch, words: &str, model: Option<&str>) -> Result<(), String> {
    deliver(db, sid, Some(card), launch, words, model)?;
    resolve(db, card, "Send next prompt", Some(words), format!("prompted dsh:{sid}"))
}

/// Ask an idle session for its final report.
pub(super) fn request_report(db: &Db, card: &Card, sid: &str, launch: &Launch) -> Result<(), String> {
    if served().contains_key(sid) {
        return Err("session is busy".to_owned());
    }
    deliver(db, sid, Some(card), launch, &super::report_request(db)?, None)?;
    resolve(db, card, "Request final report", None, format!("report requested dsh:{sid}"))
}

/// Peek's send, at any time, as a user types into a pane. The session's open cards close after it.
pub(super) fn send(db: &Db, sid: &str, launch: &Launch, words: &str) -> Result<(), String> {
    let lock = db.answer_lock(&format!("dsh:{sid}"));
    let _guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    let uri = Session::uri(sid);
    let mut answered = db.unresolved_cards().map_err(|error| error.to_string())?;
    answered.retain(|card| card.source.uri == uri && !waits(card));
    deliver(db, sid, answered.first(), launch, words, None)?;
    super::finish_cards(db, answered, &format!("prompted dsh:{sid}"), &mut 0);
    Ok(())
}

/// Answer a question with the picked options or the typed text, one answer per question.
pub(super) fn answer_ask(db: &Db, card: &Card, sid: &str, req: &AnswerReq) -> Result<(), String> {
    let ask = card.tool_call_id.as_deref().ok_or("ask card has no question")?;
    let answers = super::answers_of(req);
    let words = super::spoken(card, &answers)?;
    let link = link(sid).ok_or("dsh no longer waits on this question")?;
    link.answer(ask, answers_for(card, &answers))?;
    let (option, typed) = match answers.as_slice() {
        [only] if card.questions.is_empty() => (only.option, only.text.clone()),
        _ => (None, Some(words)),
    };
    if super::record_swipe(db, &card.id, "done", option, typed, req.note.clone(), Some("sent to dsh".to_owned())) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// The answers in dsh's form, by the labels it offered. Typed text takes the place of a single pick.
fn answers_for(card: &Card, answers: &[Answer]) -> Value {
    let answered = answers.iter().enumerate().map(|(index, answer)| {
        let (options, multi) = card.questions.get(index).map_or((&card.options, false), |asked| (&asked.options, asked.multi));
        let text = answer.text.as_deref().map(str::trim).filter(|text| !text.is_empty());
        let picks = answer.options.iter().chain(&answer.option).filter(|_| multi || text.is_none());
        let selected: Vec<&str> = picks.filter_map(|pick| options.get(*pick)).map(|option| option.label.as_str()).collect();
        match text {
            Some(text) => json!({"selected": selected, "custom": text}),
            None => json!({"selected": selected}),
        }
    });
    Value::Array(answered.collect())
}

/// Answer a plan card. Approve runs the plan on a new executor. Any other answer sends the
/// planner back to its plan with `refinement`.
#[allow(clippy::too_many_arguments)] // Each argument is one part of the answer, and grouping them would add a type used once.
pub(super) fn answer_plan(
    db: &Db,
    card: &Card,
    sid: &str,
    req: &AnswerReq,
    refinement: Option<&str>,
    executor: Option<&str>,
    effort: Option<&str>,
    launch: &Launch,
) -> Result<(), String> {
    let mut store = Store::load(db.path())?;
    let run = store.of(sid).filter(|run| run.under_review(sid) && run.plan.is_some());
    let key = run.map(|run| run.run.clone()).ok_or("no plan waits for this answer")?;
    let text = match refinement {
        Some(words) => {
            deliver(db, sid, Some(card), launch, words, None)?;
            Some(words.to_owned())
        }
        None => {
            let host = Host::of(db.path(), launch)?;
            let executor_choice = phase_choice(&catalog(&host.routes)?, executor, effort, EXECUTION_EFFORT)?;
            // The saved record is a plan whose executor is due. A restart starts it too.
            if let Some(choices) = &mut store.entry(&key).choices {
                choices.review = false;
                choices.executor = executor_choice;
            }
            store.save_run(db.path(), &key)?;
            thread::spawn(move || advance(&host, &key));
            executor.map(str::to_owned)
        }
    };
    if super::record_swipe(db, &card.id, "done", req.option, text, req.note.clone(), Some("sent to dsh".to_owned())) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// End a session and resolve the cards it still has open. A running turn stops and posts no card.
pub(super) fn close(db: &Db, card: &Card, sid: &str, note: Option<&str>) -> Result<(), String> {
    let reason = format!("closed dsh:{sid}");
    resolve(db, card, "Close", note, reason.clone())?;
    if let Some(link) = link(sid) {
        link.stop();
    }
    finish_others(db, card, &reason)
}

fn finish_others(db: &Db, card: &Card, reason: &str) -> Result<(), String> {
    let mut others = db.unresolved_cards().map_err(|error| error.to_string())?;
    others.retain(|other| other.id != card.id && other.source.uri == card.source.uri);
    super::finish_cards(db, others, reason, &mut 0);
    Ok(())
}

/// Hand a session to a tmux window that runs one dsh turn per typed line. A turn that was still
/// running stops here and goes on there.
pub(super) fn open_cli(db: &Db, card: &Card, sid: &str, launch: &Launch) -> Result<(), String> {
    let cwd = super::workdir(&card.source.cwd)?;
    let running = link(sid);
    if let Some(link) = &running {
        link.stop();
    }
    // The window's dsh must not meet the child that still saves this session.
    let _slot = Slot::hold(sid)?;
    let command = cli_command(launch.dsh_bin.as_deref().unwrap_or(Path::new("dsh")), sid, running.is_some());
    let session = launch.session.as_deref().unwrap_or(super::DEFAULT_SESSION);
    let pane = tmux::new_window(session, &cwd, &command).map_err(|error| error.to_string())?;
    let reason = format!("opened in cli {pane}");
    resolve(db, card, "Open in CLI", None, reason.clone())?;
    finish_others(db, card, &reason)
}

/// The shell command that keeps one dsh session at a prompt. dsh has no terminal client of its
/// own, and its headless profile runs one turn and exits. Ctrl-C stops the turn and Ctrl-D
/// closes the window.
fn cli_command(bin: &Path, sid: &str, running: bool) -> String {
    const LOOP: &str = r#"trap : INT
ask() { printf '%s' "$1" | "$bin" --profile headless --session-id "$sid"; }
bin=$1 sid=$2
printf 'dsh session %s\nEach line is one prompt. Ctrl-C stops a turn. Ctrl-D closes the window.\n' "$sid"
[ -z "$3" ] || ask "$3"
while printf '\n> ' && IFS= read -r line; do [ -z "$line" ] || ask "$line"; done"#;
    let first = if running { ompsdk_track::CUT_PROMPT } else { "" };
    let args = [LOOP, "dsh", &bin.display().to_string(), sid, first].map(super::shell_quote);
    format!("sh -c {}", args.join(" "))
}

/// Peek's view of a session. The end of its log stands in for a screen.
pub(super) fn peek(db: &Db, sid: &str) -> Result<Peek, String> {
    let known = Store::load(db.path())?.of(sid).is_some();
    let text = match dsh::log_of(sid) {
        Some(log) => omp::session_screen(&log).map_err(|error| format!("transcript: {error}"))?,
        None if known => String::new(),
        None => return Err("session not found".to_owned()),
    };
    let state = if waiting(db, &Session::uri(sid)) {
        omp::PaneState::Asking
    } else if served().contains_key(sid) {
        omp::PaneState::Working
    } else if known {
        omp::PaneState::Waiting
    } else {
        omp::PaneState::Other
    };
    Ok(Peek { text: omp::redact(&text), state, width: 0, height: 0 })
}

/// Whether the session at `uri` waits on a question or permission card.
fn waiting(db: &Db, uri: &str) -> bool {
    db.unresolved_cards().is_ok_and(|cards| cards.iter().any(|card| waits(card) && card.source.uri == uri))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_permission_is_identified_by_the_tool_call_it_names() {
        let mut calls = ToolCalls::default();
        calls.observe(&json!({"method": "session/update", "params": {"update": {
            "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "shell",
            "rawInput": {"command": "rm /tmp/sentinel"}
        }}}));
        let known = calls
            .permission(&json!({"id": 7, "method": "session/request_permission", "params": {
                "sessionId": "s", "toolCall": {"toolCallId": "c1"},
                "options": [{"kind": "allow_once"}, {"kind": "reject_once"}]
            }}))
            .unwrap();
        assert!(known.identifiable());
        assert_eq!(known.tool_name, "shell");
        assert!(known.scope.contains("rm /tmp/sentinel"));
        assert_eq!(known.options, vec!["allow_once", "reject_once"]);
        let unknown = calls
            .permission(&json!({"id": 8, "method": "session/request_permission", "params": {
                "sessionId": "s", "toolCall": {"toolCallId": "never-seen"}, "options": []
            }}))
            .unwrap();
        assert!(!unknown.identifiable());
    }

    #[test]
    fn a_plan_is_taken_only_when_its_marker_closes_the_last_line() {
        assert_eq!(plan_from_planner("Step one.\nStep two.\nTRIAGE_PLAN_READY\n"), Some("Step one.\nStep two."));
        assert_eq!(plan_from_planner("Step one.\nTRIAGE_PLAN_READY"), Some("Step one."));
        assert_eq!(
            plan_from_planner("TRIAGE_PLAN_READY first\nStep one.\nTRIAGE_PLAN_READY"),
            Some("TRIAGE_PLAN_READY first\nStep one.")
        );
    }

    #[test]
    fn a_lost_followup_posts_one_card_with_the_original_star_and_clears_its_record() {
        let dir = std::env::temp_dir().join(format!("triage-followup-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("triage.sqlite");
        let db = crate::db::Db::open(&db_path).unwrap();
        let original = super::super::Card {
            id: "done:dsh:original".to_owned(),
            kind: super::super::Kind::Info,
            priority: 1,
            created_ms: 1_000,
            source: crate::events::Source {
                uri: Session::uri("sid-1"),
                label: "dsh".to_owned(),
                ..crate::events::Source::default()
            },
            title: "Original".to_owned(),
            star: super::super::Star { situation: "Original situation".to_owned(), ..super::super::Star::default() },
            options: Vec::new(),
            allow_other: false,
            questions: Vec::new(),
            body: Some("R: Original.".to_owned()),
            refs: Vec::new(),
            level: Some("info".to_owned()),
            tool_call_id: None,
            record_only: false,
            gate: None,
            report_due: false,
            engine: None,
            status: None,
            checks: Vec::new(),
            files: Vec::new(),
        };
        db.insert_card(&original).unwrap();
        let run = format!("{FOLLOWUP_PREFIX}done:dsh:original");
        let session = Session {
            run: run.clone(),
            sid: Some("sid-1".to_owned()),
            cwd: dir.display().to_string(),
            delivery: Some(Delivery::Sent),
            ..Session::default()
        };
        post_cut(&db, &session);
        let posted = db.queue(crate::events::now_ms()).unwrap();
        let lost = posted.iter().filter(|card| card.id != "done:dsh:original").count();
        assert_eq!(lost, 1, "one card posts for the lost follow-up");
        assert!(posted.iter().any(|card| card.star.situation == "Original situation"), "the posted card keeps the original star");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unfinished_or_empty_plan_is_refused() {
        assert_eq!(plan_from_planner("Step one."), None);
        assert_eq!(plan_from_planner("TRIAGE_PLAN_READY"), None);
        assert_eq!(plan_from_planner("\n\nTRIAGE_PLAN_READY"), None);
        assert_eq!(plan_from_planner("Step one.\nTRIAGE_PLAN_READY later"), None);
    }

    fn row(selector: &str, efforts: &[&str]) -> DshModel {
        let (provider, model) = selector.split_once('/').unwrap();
        DshModel {
            selector: selector.to_owned(),
            name: selector.to_owned(),
            efforts: efforts.iter().map(|effort| (*effort).to_owned()).collect(),
            provider: provider.to_owned(),
            model: model.to_owned(),
        }
    }

    #[test]
    fn a_dsh_launch_defaults_each_phase_and_takes_each_override() {
        let rows = [row(ROUTE, &["low", "high", "max"]), row("other/group/second", &["high"])];
        for (mode, review) in [("plan", true), ("plan-into", false)] {
            let plan = choices(&rows, mode, None, None, None, None).unwrap();
            let planner = plan.planner.unwrap();
            assert_eq!((planner.selector.as_str(), planner.effort.as_deref()), (ROUTE, Some(PLANNER_EFFORT)));
            assert_eq!((plan.executor.selector.as_str(), plan.executor.effort.as_deref()), (ROUTE, Some(EXECUTION_EFFORT)));
            assert_eq!(plan.review, review);
        }
        let goal = choices(&rows, "goal", None, None, None, None).unwrap();
        assert!(goal.planner.is_none());
        assert_eq!(goal.executor.selector, ROUTE);
        let picked = choices(&rows, "plan-into", None, Some("low"), Some("other/group/second"), None).unwrap();
        assert_eq!(picked.planner.unwrap().effort.as_deref(), Some("low"));
        assert_eq!((picked.executor.selector.as_str(), picked.executor.effort.as_deref()), ("other/group/second", Some("high")));
        let goal = choices(&rows, "goal", None, Some("low"), None, None).unwrap();
        assert_eq!(goal.executor.effort.as_deref(), Some("low"));
    }

    #[test]
    fn a_dsh_launch_refuses_an_effort_the_row_lacks_and_an_unknown_model() {
        let rows = [row(ROUTE, &["low", "high"]), row("other/group/second", &["high"])];
        let lacking = choices(&rows, "plan-into", None, None, Some("other/group/second"), Some("low")).unwrap_err();
        assert!(lacking.contains("has no effort low, it offers high"), "{lacking}");
        assert_eq!(choices(&rows, "goal", Some("nope/x"), None, None, None).unwrap_err(), "dsh has no model nope/x");
        for mode in ["goal", "plan"] {
            assert!(choices(&rows, mode, None, None, Some(ROUTE), None).is_err(), "{mode} took an executor");
        }
    }

    #[test]
    fn a_row_without_the_phase_default_effort_runs_at_dsh_default() {
        let plan = choices(&[row(ROUTE, &["low", "high"])], "plan-into", None, None, None, None).unwrap();
        assert_eq!(plan.planner.unwrap().effort, None);
    }

    #[test]
    fn catalog_reads_the_overlay_and_refuses_a_duplicate_or_missing_file() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-catalog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(catalog(&dir).unwrap_err().contains("models.patch.json"));
        let body = r#"[{"id":"llm-pi-ai","config":{"providers":{"magpie":{"models":[
            {"id":"group/planner-ok","name":"Planner","reasoningEfforts":{"low":"low","xhigh":"xhigh","off":"off"}},
            {"id":"group/no-reasoning","reasoningEfforts":false}]}}}}]"#;
        std::fs::write(dir.join(OVERLAY), body).unwrap();
        let rows = catalog(&dir).unwrap();
        assert_eq!(rows[0].selector, "magpie/group/planner-ok");
        assert_eq!(rows[0].efforts, vec!["low", "xhigh"]);
        assert!(rows[1].efforts.is_empty());
        std::fs::write(dir.join(OVERLAY), body.replace("group/no-reasoning", "group/planner-ok")).unwrap();
        assert!(catalog(&dir).unwrap_err().contains("listed twice"));
    }

    #[test]
    fn the_shipped_overlay_lists_the_default_route_alone() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-shipped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(OVERLAY), include_str!("../../deploy/dsh-models.patch.json")).unwrap();
        let selectors: Vec<String> = catalog(&dir).unwrap().into_iter().map(|row| row.selector).collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(selectors, [ROUTE]);
    }

    #[test]
    fn the_shipped_overlay_runs_work_with_full_access_and_keeps_guards_asking() {
        let overlay: serde_json::Value = serde_json::from_str(include_str!("../../deploy/dsh-models.patch.json")).unwrap();
        let entry = |id: &str| {
            overlay
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["id"] == id)
                .unwrap_or_else(|| panic!("overlay has no {id} entry"))
        };
        assert_eq!(
            entry("sandbox-policy")["config"]["mode"]["__jsExpr"],
            "(process.env.DSH_PERMISSION_MODE ?? 'danger-full-access') === 'read-only' ? 'read-only' : 'danger-full-access'"
        );
        assert_eq!(entry("approval")["config"]["policy"], "ask");
        let presets = &entry("permission")["config"]["presets"];
        assert_eq!(presets["read-only"]["sandbox"], "read-only");
        assert_eq!(presets["read-only"]["approval"], "ask");
        assert_eq!(presets["human"]["sandbox"], "danger-full-access");
        assert_eq!(presets["human"]["approval"], "ask");
    }

    #[test]
    fn a_permission_is_identifiable_only_with_both_tool_and_scope() {
        let mut permission = Permission {
            sid: "s".to_owned(),
            tool_name: "shell".to_owned(),
            scope: "run rm -rf /tmp/sentinel".to_owned(),
            options: vec!["allow_once".to_owned(), "reject_once".to_owned()],
        };
        assert!(permission.identifiable());
        assert!(permission.grants(Some("allow_once")));
        assert!(!permission.grants(Some("allow_always")));
        assert!(!permission.grants(Some("reject_once")));
        assert!(!permission.grants(None));
        permission.scope = "  ".to_owned();
        permission.tool_name = String::new();
        assert!(!permission.identifiable());
    }

    #[test]
    fn phases_set_their_permission_mode() {
        assert_eq!(Phase::Planner.permission_mode(Task::Act), "read-only");
        assert_eq!(Phase::Executor.permission_mode(Task::Investigate), "read-only");
        assert_eq!(Phase::Executor.permission_mode(Task::Act), "workspace-write");
    }

    #[test]
    fn a_saved_record_survives_and_a_delivered_prompt_still_refuses_a_repeat() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("triage.sqlite");
        let mut store = Store::default();
        {
            let session = store.entry("run-1");
            session.sid = Some("sid-1".to_owned());
            session.delivery = Some(Delivery::Sent);
        }
        store.save(&db_path).unwrap();
        let loaded = Store::load(&db_path).unwrap();
        let session = loaded.find("run-1").unwrap();
        assert_eq!(session.sid.as_deref(), Some("sid-1"));
        assert_eq!(Store::path_for(&db_path), dir.join("triage.dsh-sessions.json"));
        std::fs::write(Store::path_for(&db_path), b"{not json").unwrap();
        assert!(Store::load(&db_path).is_err());
    }

    #[test]
    fn a_missing_state_file_is_a_first_run() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-missing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::load(&dir.join("none.sqlite")).unwrap();
        assert!(store.sessions.is_empty());
    }

    #[test]
    fn working_lists_a_run_whose_prompt_is_out_under_its_brief_heading() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-working-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Plan into + Act: tidy the logs\n").unwrap();
        let mut store = Store::default();
        {
            let session = store.entry("running");
            session.sid = Some("sid-1".to_owned());
            session.cwd = "/work/project".to_owned();
            session.brief = Some(brief.display().to_string());
            session.delivery = Some(Delivery::Sent);
        }
        store.entry("finished").delivery = Some(Delivery::Ended);
        store.entry("cut").delivery = Some(Delivery::Interrupted);
        store.save(&db_path).unwrap();
        let sources = working(&Db::open(&db_path).unwrap());
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].uri, "dsh://session/sid-1");
        assert_eq!(sources[0].label, "Plan into + Act: tidy the logs");
        assert_eq!(sources[0].cwd, "/work/project");
    }

    #[test]
    fn a_restart_marks_a_sent_run_interrupted_and_never_marks_an_ended_one() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-recover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("triage.sqlite");
        let mut store = Store::load(&db_path).unwrap();
        store.entry("cut-off").delivery = Some(Delivery::Sent);
        store.entry("finished").delivery = Some(Delivery::Ended);
        store.save(&db_path).unwrap();
        assert_eq!(recover(&Db::open(&db_path).unwrap(), &Launch::default()).unwrap(), 1);
        let posted = Db::open(&db_path).unwrap().queue(crate::events::now_ms()).unwrap();
        assert!(
            posted.iter().any(|card| card.body.as_deref() == Some("Stopped when the daemon restarted during this turn.")),
            "the cut turn posted no card: {posted:?}"
        );
        let store = Store::load(&db_path).unwrap();
        let cut_off = store.find("cut-off").unwrap();
        assert_eq!(cut_off.delivery, Some(Delivery::Interrupted));
        assert_eq!(cut_off.stop_reason.as_deref(), Some("interrupted"));
        assert_eq!(store.find("finished").unwrap().delivery, Some(Delivery::Ended));
        assert_eq!(recover(&Db::open(&db_path).unwrap(), &Launch::default()).unwrap(), 0);
    }

    #[test]
    fn a_restart_closes_the_questions_nobody_waits_on_and_keeps_a_plan_card() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-waiting-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("triage.sqlite")).unwrap();
        let session = Session { cwd: "/work".to_owned(), ..Session::default() };
        let ask = ask_card("sid-1", "/work", &json!({"id": "q1", "questions": [{"question": "Which color?"}]}));
        let permission = Card { id: format!("{PERMISSION_PREFIX}sid-1:1"), kind: Kind::Info, ..ask.clone() };
        let plan = plan_card(&db, "run", "sid-1", &session, "1. Paint it.");
        for card in [&ask, &permission, &plan] {
            db.insert_card(card).unwrap();
        }
        recover(&db, &Launch::default()).unwrap();
        let open: Vec<String> = db.unresolved_cards().unwrap().into_iter().map(|card| card.id).collect();
        assert_eq!(open, [plan.id]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_newer_card_takes_the_place_of_the_older_cards_of_its_session() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-superseded-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("triage.sqlite")).unwrap();
        let card = |sid: &str, id: &str| Card { id: id.to_owned(), ..reply_card(Some(sid), &dir, Star::default(), "Done.", false, true, None) };
        for older in [card("sid-1", "older"), card("sid-1", "put-off"), card("sid-2", "other-session")] {
            db.insert_card(&older).unwrap();
        }
        let later = crate::events::Swipe {
            card: "put-off".to_owned(),
            action: "later".to_owned(),
            option: None,
            text: None,
            note: None,
            draft: None,
            until_ms: Some(now_ms() + 3_600_000),
            reason: None,
            at_ms: now_ms(),
        };
        db.swipe(&later).unwrap();
        assert!(post(&db, "sid-1", &card("sid-1", "newer")));
        let mut open: Vec<String> = db.unresolved_cards().unwrap().into_iter().map(|card| card.id).collect();
        open.sort();
        assert_eq!(open, ["newer", "other-session", "put-off"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_run_over_the_resume_limit_posts_the_card_and_does_not_start() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-limit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("triage.sqlite");
        let choice = PhaseChoice { selector: "m/x".to_owned(), provider: "m".to_owned(), model: "x".to_owned(), effort: None };
        let mut store = Store::load(&db_path).unwrap();
        {
            let session = store.entry("run-limit");
            session.sid = Some("sid-1".to_owned());
            session.cwd = dir.display().to_string();
            session.brief = Some(dir.join("brief.md").display().to_string());
            session.choices = Some(Choices { planner: None, executor: choice, review: false });
            session.resumes = MAX_RESUMES;
            session.delivery = Some(Delivery::Sent);
        }
        store.save(&db_path).unwrap();
        assert_eq!(recover(&Db::open(&db_path).unwrap(), &Launch { dsh_route_dir: Some(dir.clone()), ..Launch::default() }).unwrap(), 1);
        let posted = Db::open(&db_path).unwrap().queue(crate::events::now_ms()).unwrap();
        assert!(
            posted.iter().any(|card| card.body.as_deref() == Some("Stopped when the daemon restarted during this turn.")),
            "the over-limit run posted no card: {posted:?}"
        );
        let session = Store::load(&db_path).unwrap().find("run-limit").unwrap().clone();
        assert_eq!(session.delivery, Some(Delivery::Interrupted));
        assert_eq!(session.resumes, MAX_RESUMES);
    }

    #[test]
    fn a_record_without_saved_choices_posts_the_card() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-nochoices-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("triage.sqlite");
        let mut store = Store::load(&db_path).unwrap();
        {
            let session = store.entry("run-bare");
            session.sid = Some("sid-1".to_owned());
            session.cwd = dir.display().to_string();
            session.brief = Some(dir.join("brief.md").display().to_string());
            session.delivery = Some(Delivery::Sent);
        }
        store.save(&db_path).unwrap();
        assert_eq!(recover(&Db::open(&db_path).unwrap(), &Launch { dsh_route_dir: Some(dir.clone()), ..Launch::default() }).unwrap(), 1);
        let posted = Db::open(&db_path).unwrap().queue(crate::events::now_ms()).unwrap();
        assert!(
            posted.iter().any(|card| card.body.as_deref() == Some("Stopped when the daemon restarted during this turn.")),
            "the choiceless run posted no card: {posted:?}"
        );
    }

    #[test]
    fn two_runs_saving_from_stale_copies_keep_both_records() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-stale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("triage.sqlite");
        let mut first = Store::load(&db_path).unwrap();
        let mut second = Store::load(&db_path).unwrap();
        first.entry("run-a").sid = Some("sid-a".to_owned());
        second.entry("run-b").sid = Some("sid-b".to_owned());
        first.save_run(&db_path, "run-a").unwrap();
        second.save_run(&db_path, "run-b").unwrap();
        let disk = Store::load(&db_path).unwrap();
        assert_eq!(disk.find("run-a").unwrap().sid.as_deref(), Some("sid-a"));
        assert_eq!(disk.find("run-b").unwrap().sid.as_deref(), Some("sid-b"));
    }
}

#[cfg(all(test, unix))]
mod run_tests;
