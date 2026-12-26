//! Triage's dsh sessions. One `dsh --profile acp` child runs per active phase, directly in the
//! card's cwd, and the durable record next to the database decides what a restart may repeat.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Task;
use crate::db::Db;
use crate::events::Card;
use std::time::{Duration, Instant};

/// The run-key prefix of a follow-up turn's record. It names the card the turn answers.
const FOLLOWUP_PREFIX: &str = "followup:";

/// The line a planner's finished plan ends with. Dsh maps an aborted turn to `end_turn`, and the
/// marker is the only proof a plan finished.
pub const PLAN_MARKER: &str = "TRIAGE_PLAN_READY";

/// Which phase a dsh child serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// The read-only planner a plan-into start consults first.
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

/// The planner's default selector, `<provider>/<model id>`.
pub const PLANNER_ROUTE: &str = "magpie-planner/group/planner-ok";
/// The executor's default selector. Its provider and model id are the two parts of the selector.
pub const EXECUTION_ROUTE: &str = "magpie-execution/group/execution";
/// The effort the planner runs at unless the launch names one.
pub const PLANNER_EFFORT: &str = "xhigh";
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
pub fn catalog(route_dir: &std::path::Path) -> Result<Vec<DshModel>, String> {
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

/// The choices a dsh launch makes. Goal has one session, the executor. Plan into adds a planner.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Choices {
    pub planner: Option<PhaseChoice>,
    pub executor: PhaseChoice,
}

/// Resolve a dsh launch's model and effort choices against the catalog. A blank choice is unset.
pub fn choices(
    rows: &[DshModel],
    mode: &str,
    model: Option<&str>,
    thinking: Option<&str>,
    executor: Option<&str>,
    executor_thinking: Option<&str>,
) -> Result<Choices, String> {
    fn named(value: Option<&str>) -> Option<&str> {
        value.map(str::trim).filter(|value| !value.is_empty())
    }
    let phase = |selector: Option<&str>, effort: Option<&str>, default: &str, default_effort: &str| -> Result<PhaseChoice, String> {
        let selector = named(selector).unwrap_or(default);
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
    };
    match mode {
        "goal" => {
            if named(executor).is_some() || named(executor_thinking).is_some() {
                return Err("executor needs mode plan-into".to_owned());
            }
            Ok(Choices { planner: None, executor: phase(model, thinking, EXECUTION_ROUTE, EXECUTION_EFFORT)? })
        }
        "plan-into" => Ok(Choices {
            planner: Some(phase(model, thinking, PLANNER_ROUTE, PLANNER_EFFORT)?),
            executor: phase(executor, executor_thinking, EXECUTION_ROUTE, EXECUTION_EFFORT)?,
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
            input => crate::omp::redact_credentials(&input.to_string()),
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
/// answer that chooses the one-shot allow grants. A request Triage cannot describe, a card
/// nobody answers, and a child that exits first all refuse.
fn ask_permission(db: &Db, permission: &Permission, alive: impl Fn() -> bool) -> Option<String> {
    if !permission.identifiable() {
        return None;
    }
    let offered: Vec<&str> = permission
        .options
        .iter()
        .map(String::as_str)
        .filter(|kind| matches!(*kind, "allow_once" | "reject_once"))
        .collect();
    let created = crate::events::now_ms();
    let card = super::Card {
        id: format!("dsh-permission:{}:{created}", permission.sid),
        kind: super::Kind::Info,
        priority: 1,
        created_ms: created,
        source: crate::events::Source {
            uri: Session::uri(&permission.sid),
            label: "dsh".to_owned(),
            ..crate::events::Source::default()
        },
        title: format!("dsh wants to run {}", permission.tool_name),
        star: super::Star::default(),
        options: offered
            .iter()
            .map(|kind| super::CardOption {
                label: if *kind == "allow_once" { "Allow once" } else { "Reject" }.to_owned(),
                description: Some(permission.scope.clone()),
                direction: None,
                needs: None,
                draft: None,
                recommended: false,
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
        // The card names no engine. The clients then offer no next prompt to a session that is mid-turn.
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
                return (fresh && permission.grants(chosen)).then(|| "allow_once".to_owned());
            }
            Ok(_) => {}
            Err(_) => return None,
        }
        std::thread::sleep(Duration::from_millis(200));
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
            at_ms: crate::events::now_ms(),
        });
    }
    None
}

/// Run one prompt turn, showing a card for each permission request. Tool call updates are
/// correlated here, and a request that names no known tool is refused.
fn prompt_with_permissions(
    child: &crate::dsh::DshChild,
    db: Option<&Db>,
    sid: &str,
    text: &str,
) -> Result<crate::dsh::Turn, String> {
    let Some(db) = db else {
        return crate::dsh::prompt(child, sid, text);
    };
    let mut calls = ToolCalls::default();
    crate::dsh::prompt_deciding(child, sid, text, |event| {
        calls.observe(event);
        let permission = calls.permission(event)?;
        ask_permission(db, &permission, || child.alive())
    })
}

/// Where an executor prompt stands in the durable record. The state is written before the prompt
/// reaches stdin. A restart can tell a prompt that may have been delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    /// Triage recorded the dispatch attempt and has not written the prompt.
    Attempted,
    /// The prompt reached stdin and no terminal result is durably recorded.
    Sent,
    /// The turn ended. Its stop reason is recorded beside this state.
    Ended,
    /// A restart found the prompt in `Sent` with no terminal result. The turn may have run, and
    /// the same prompt never goes out again. The run continues in its saved session with a new
    /// prompt, or posts a card when the launch saved too little to resume.
    Interrupted,
}


#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt as _;
use std::io::Write as _;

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
    /// The attachment path, when the phase's model supports one.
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
}

impl Session {
    /// The card source URI for a run's child.
    pub fn uri(sid: &str) -> String {
        format!("dsh://session/{sid}")
    }

    /// Whether a restart may continue this run. It needs the brief and choices the launch saved,
    /// a session to reopen, and a resume count under the limit.
    fn resumable(&self) -> bool {
        self.sid.is_some() && self.brief.is_some() && self.choices.is_some() && self.resumes < MAX_RESUMES
    }

    /// A planner that finished its plan before the executor started. A restart in that window
    /// leaves the plan saved and no executor to run it.
    fn awaits_handoff(&self) -> bool {
        self.phase == Some(Phase::Planner) && self.delivery == Some(Delivery::Ended) && self.plan.is_some() && self.executor_sid.is_none()
    }
}

/// The most times restarts resume one run. A run that keeps getting cut off posts a card at
/// the limit and does not start again.
pub const MAX_RESUMES: u32 = 3;

/// Every read and write of the state file in this process takes this lock. A read then never
/// sees a file another run is still writing, and `save_run` keeps its read and write together.
static STATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn locked() -> std::sync::MutexGuard<'static, ()> {
    STATE.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// The durable records, kept in a private JSON file beside the database.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Store {
    pub sessions: Vec<Session>,
}

impl Store {
    /// The state file beside `db_path`. The db stem keeps two databases in one directory apart.
    pub fn path_for(db_path: &std::path::Path) -> std::path::PathBuf {
        let stem = db_path.file_stem().unwrap_or_default().to_string_lossy();
        db_path.with_file_name(format!("{stem}.dsh-sessions.json"))
    }

    /// Read the state beside `db_path`. A missing file is a first run. Unreadable or corrupt
    /// content fails, because those bytes are the only record of what a prompt already did.
    pub fn load(db_path: &std::path::Path) -> Result<Self, String> {
        let _held = locked();
        Self::read(db_path)
    }

    fn read(db_path: &std::path::Path) -> Result<Self, String> {
        let path = Self::path_for(db_path);
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| format!("dsh state at {} is corrupt: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("dsh state at {} is unreadable: {error}", path.display())),
        }
    }

    /// Write the state beside `db_path`. The file names paths and SIDs. It is private.
    pub fn save(&self, db_path: &std::path::Path) -> Result<(), String> {
        let _held = locked();
        self.write(db_path)
    }

    /// Save the record of one run and leave every other record as the file holds it. Each run
    /// works on its own copy of the state. A whole-file save from a stale copy would roll back
    /// the runs that moved on since the copy was read.
    pub fn save_run(&self, db_path: &std::path::Path, run: &str) -> Result<(), String> {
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
    pub fn remove_run(db_path: &std::path::Path, run: &str) -> Result<(), String> {
        let _held = locked();
        let mut disk = Self::read(db_path)?;
        disk.sessions.retain(|known| known.run != run);
        disk.write(db_path)
    }

    fn write(&self, db_path: &std::path::Path) -> Result<(), String> {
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
    /// when its prompt is in `Sent`, or when its planner finished and no executor started. One
    /// daemon owns a database, so such a record at startup belongs to a turn that will never finish.
    pub fn recover(&mut self) -> Vec<Session> {
        let mut cut = Vec::new();
        for session in &mut self.sessions {
            if session.run.starts_with(FOLLOWUP_PREFIX) {
                // A follow-up never resumes. Its card either posts now or repeats at this start.
                cut.push(session.clone());
            } else if session.delivery == Some(Delivery::Sent) || session.awaits_handoff() {
                session.delivery = Some(Delivery::Interrupted);
                session.stop_reason = Some("interrupted".to_owned());
                cut.push(session.clone());
            }
        }
        cut
    }
}

/// The runs at work. The prompt is out and no turn end is recorded. The label is the heading of
/// the run's brief.
pub(super) fn working(db_path: &std::path::Path) -> Vec<crate::events::Source> {
    let Ok(store) = Store::load(db_path) else {
        return Vec::new();
    };
    store
        .sessions
        .into_iter()
        .filter(|session| session.delivery == Some(Delivery::Sent))
        .map(|session| crate::events::Source {
            uri: Session::uri(session.sid.as_deref().unwrap_or(&session.run)),
            label: session
                .brief
                .as_deref()
                .and_then(|brief| super::brief_heading(std::path::Path::new(brief), 120).ok())
                .map(|heading| heading.trim_start_matches('#').trim().to_owned())
                .filter(|heading| !heading.is_empty())
                .unwrap_or_else(|| "dsh".to_owned()),
            cwd: session.cwd,
            ..crate::events::Source::default()
        })
        .collect()
}

/// Recover the dsh record after a restart and return how many cut runs it found. A run whose
/// launch saved what a resume needs continues at once on its own thread, in its saved session,
/// with a prompt that says what the restart did. Every other run posts a card that keeps the
/// cut turn in the inbox. A missing record is a first run and marks no run.
pub fn recover(db_path: &std::path::Path, dsh_bin: &std::path::Path, route_dir: Option<&std::path::Path>) -> Result<usize, String> {
    let mut store = Store::load(db_path)?;
    let cut = store.recover();
    let marked = cut.len();
    let (followups, cut): (Vec<Session>, Vec<Session>) = cut.into_iter().partition(|session| session.run.starts_with(FOLLOWUP_PREFIX));
    let (resume, post): (Vec<Session>, Vec<Session>) = cut.into_iter().partition(|session| route_dir.is_some() && session.resumable());
    for session in &resume {
        store.entry(&session.run).resumes += 1;
    }
    if marked > 0 {
        store.save(db_path)?;
    }
    if let Some(route_dir) = route_dir {
        for session in resume {
            let (db_path, dsh_bin, route_dir) = (db_path.to_owned(), dsh_bin.to_owned(), route_dir.to_owned());
            std::thread::spawn(move || resume_run(&db_path, &dsh_bin, &route_dir, &session));
        }
    }
    for session in &post {
        publish_run(
            db_path,
            &session.run,
            session.sid.as_deref(),
            std::path::Path::new(&session.cwd),
            "",
            false,
            Some("Stopped when the daemon restarted during this turn."),
        );
    }
    for session in &followups {
        post_followup(db_path, session);
    }
    Ok(marked)
}

/// Post the card a follow-up turn lost to a restart. It keeps the original card's star and owed
/// state, and its record goes once the card is stored, so a failed post repeats at the next start.
fn post_followup(db_path: &std::path::Path, session: &Session) {
    let Ok(db) = Db::open(db_path) else {
        return;
    };
    let card_id = session.run.trim_start_matches(FOLLOWUP_PREFIX);
    let (star, owed) = match db.card(card_id) {
        Ok(Some((card, _))) => (card.star.clone(), card.status == Some(crate::events::CardStatus::NoFinalReport)),
        _ => (super::Star::default(), false),
    };
    let cwd = std::path::Path::new(&session.cwd);
    let stopped = "Stopped when the daemon restarted during this turn.";
    if publish(&db, session.sid.as_deref(), cwd, star, "", false, owed, Some(stopped)) {
        let _ = Store::remove_run(db_path, &session.run);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;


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
        post_followup(&db_path, &session);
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
        let rows = [
            row("magpie-planner/group/planner-ok", &["low", "xhigh", "max"]),
            row("magpie-execution/group/execution", &["low", "high", "max"]),
            row("magpie-execution/group/hy4", &["high"]),
        ];
        let plan = choices(&rows, "plan-into", None, None, None, None).unwrap();
        assert_eq!(plan.planner.as_ref().unwrap().selector, PLANNER_ROUTE);
        assert_eq!(plan.planner.as_ref().unwrap().effort.as_deref(), Some(PLANNER_EFFORT));
        assert_eq!(plan.executor.selector, EXECUTION_ROUTE);
        assert_eq!(plan.executor.effort.as_deref(), Some(EXECUTION_EFFORT));
        let goal = choices(&rows, "goal", None, None, None, None).unwrap();
        assert!(goal.planner.is_none());
        assert_eq!(goal.executor.selector, EXECUTION_ROUTE);
        let picked = choices(&rows, "plan-into", Some("magpie-planner/group/planner-ok"), Some("max"), Some("magpie-execution/group/hy4"), None).unwrap();
        assert_eq!(picked.planner.as_ref().unwrap().effort.as_deref(), Some("max"));
        assert_eq!(picked.executor.selector, "magpie-execution/group/hy4");
        assert_eq!(picked.executor.effort.as_deref(), Some("high"));
        let goal_override = choices(&rows, "goal", Some("magpie-execution/group/execution"), Some("low"), None, None).unwrap();
        assert_eq!(goal_override.executor.effort.as_deref(), Some("low"));
    }

    #[test]
    fn a_dsh_launch_refuses_an_effort_the_row_lacks_and_an_unknown_model() {
        let rows = [
            row("magpie-planner/group/planner-ok", &["low", "xhigh"]),
            row("magpie-execution/group/execution", &["low", "high"]),
            row("magpie-execution/group/hy4", &["high"]),
        ];
        let lacking = choices(&rows, "plan-into", None, None, Some("magpie-execution/group/hy4"), Some("low")).unwrap_err();
        assert!(lacking.contains("has no effort low, it offers high"), "{lacking}");
        let bad_model = choices(&rows, "goal", Some("nope/x"), None, None, None).unwrap_err();
        assert_eq!(bad_model, "dsh has no model nope/x");
        assert!(choices(&rows, "plan", None, None, None, None).unwrap_err().contains("dsh has no plan start"));
        assert!(choices(&rows, "goal", None, None, Some("magpie-execution/group/execution"), None).is_err());
    }

    #[test]
    fn a_row_without_the_phase_default_effort_runs_at_dsh_default() {
        let rows = [row("magpie-planner/group/planner-ok", &["low", "max"]), row("magpie-execution/group/execution", &["low", "high"])];
        let plan = choices(&rows, "plan-into", None, None, None, None).unwrap();
        assert_eq!(plan.planner.unwrap().effort, None);
    }

    #[test]
    fn catalog_reads_the_overlay_and_refuses_a_duplicate_or_missing_file() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-catalog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(catalog(&dir).unwrap_err().contains("models.patch.json"));
        let body = r#"[{"id":"llm-pi-ai","config":{"providers":{"magpie-planner":{"models":[
            {"id":"group/planner-ok","name":"Planner","reasoningEfforts":{"low":"low","xhigh":"xhigh","off":"off"}},
            {"id":"group/no-reasoning","reasoningEfforts":false}]}}}}]"#;
        std::fs::write(dir.join(OVERLAY), body).unwrap();
        let rows = catalog(&dir).unwrap();
        assert_eq!(rows[0].selector, "magpie-planner/group/planner-ok");
        assert_eq!(rows[0].efforts, vec!["low", "xhigh"]);
        assert!(rows[1].efforts.is_empty());
        std::fs::write(dir.join(OVERLAY), body.replace("group/no-reasoning", "group/planner-ok")).unwrap();
        assert!(catalog(&dir).unwrap_err().contains("listed twice"));
    }

    #[test]
    fn shipped_overlay_lists_the_default_routes() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-shipped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(OVERLAY), include_str!("../../deploy/dsh-models.patch.json")).unwrap();
        let selectors: Vec<String> = catalog(&dir).unwrap().into_iter().map(|row| row.selector).collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(selectors.contains(&PLANNER_ROUTE.to_owned()), "{selectors:?}");
        assert!(selectors.contains(&EXECUTION_ROUTE.to_owned()), "{selectors:?}");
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
        let sources = working(&db_path);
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
        assert_eq!(recover(&db_path, std::path::Path::new("dsh"), None).unwrap(), 1);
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
        assert_eq!(recover(&db_path, std::path::Path::new("dsh"), None).unwrap(), 0);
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
            session.choices = Some(Choices { planner: None, executor: choice });
            session.resumes = MAX_RESUMES;
            session.delivery = Some(Delivery::Sent);
        }
        store.save(&db_path).unwrap();
        assert_eq!(recover(&db_path, std::path::Path::new("dsh"), Some(&dir)).unwrap(), 1);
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
        assert_eq!(recover(&db_path, std::path::Path::new("dsh"), Some(&dir)).unwrap(), 1);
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
pub fn configure(child: &crate::dsh::DshChild, session: &str, choice: &PhaseChoice, config_options: &Value) -> Result<Option<String>, String> {
    let value = model_value(config_options, &choice.provider, &choice.model)
        .ok_or_else(|| format!("dsh offers no model {}", choice.selector))?;
    let reply = child.call(
        "session/set_config_option",
        serde_json::json!({"sessionId": session, "configId": "model", "value": value}),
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
        serde_json::json!({"sessionId": session, "configId": "reasoning_effort", "value": effort}),
    )?;
    let current = config_value(&reply["configOptions"], "reasoning_effort").unwrap_or_default();
    if &current != effort {
        return Err(format!("dsh did not take reasoning_effort={effort}, it reports {current:?}"));
    }
    Ok(Some(current).filter(|value| !value.is_empty()))
}

/// Start a child under `mode` and open its session. A `resume` SID reopens a session dsh saved,
/// which keeps the model and effort it had. Otherwise a new session takes `choice`. The child,
/// the SID and the effort applied come back. A failure shuts the child down.
fn open_session(
    dsh_bin: &std::path::Path,
    route_dir: &std::path::Path,
    cwd: &std::path::Path,
    mode: &str,
    choice: &PhaseChoice,
    resume: Option<&str>,
) -> Result<(crate::dsh::DshChild, String, Option<String>), String> {
    let env = [("DSH_PERMISSION_MODE".to_owned(), mode.to_owned())];
    let overlay = route_dir.join(OVERLAY);
    let child = crate::dsh::spawn(dsh_bin, cwd, std::slice::from_ref(&overlay), &env)?;
    let opened = (|| -> Result<(String, Option<String>), String> {
        let initialized = child.call("initialize", serde_json::json!({"protocolVersion": crate::dsh::PROTOCOL_VERSION}))?;
        if initialized["protocolVersion"] != crate::dsh::PROTOCOL_VERSION {
            return Err("dsh speaks another ACP version".to_owned());
        }
        let (sid, options) = match resume {
            Some(sid) => (sid.to_owned(), crate::dsh::resume_session(&child, sid, &cwd.display().to_string())?),
            None => {
                let created = child.call(
                    "session/new",
                    serde_json::json!({"cwd": cwd.display().to_string(), "mcpServers": []}),
                )?;
                let sid = created["sessionId"].as_str().ok_or("session/new gave no sessionId")?.to_owned();
                (sid, created["configOptions"].clone())
            }
        };
        let effort = configure(&child, &sid, choice, &options)?;
        Ok((sid, effort))
    })();
    match opened {
        Ok((sid, effort)) => Ok((child, sid, effort)),
        Err(error) => {
            child.shutdown();
            Err(error)
        }
    }
}

/// The record a restart marked interrupted for `run`, if there is one.
fn cut<'a>(store: &'a Store, run: &str) -> Option<&'a Session> {
    store.find(run).filter(|session| session.delivery == Some(Delivery::Interrupted))
}

/// The brief prompt a dsh session starts with. It names the brief file and asks for all of it,
/// the same way the other engines' first prompts do.
fn first_prompt(brief: &std::path::Path) -> Result<String, String> {
    let text = std::fs::read_to_string(brief).map_err(|error| format!("could not read brief: {error}"))?;
    Ok(format!(
        "Carry out the triage brief saved at {}. Read the whole file before you start and again before you finish. It holds the full task and the report format. End your reply with the line {GOAL_MARKER} on its own line once the whole brief is finished.\n\n{}",
        brief.display(),
        text.trim()
    ))
}

/// The most goal turns one launch runs. A goal still unfinished then is published as a card
/// instead of running on.
pub const MAX_GOAL_TURNS: u32 = 5;

/// The line a goal reply ends with when the whole brief is finished.
pub const GOAL_MARKER: &str = "TRIAGE_GOAL_DONE";

/// Start a goal session for `brief` in `cwd` and return its `dsh://session/<sid>` id. The run's
/// record holds the SID and delivery state before each prompt is written. A crash after that
/// write then cannot send the prompt again.
///
/// A goal runs up to `MAX_GOAL_TURNS` turns on one SID. Each reply that ends in `end_turn`
/// without the marker asks for a continuation. The run posts one card when it ends, with its
/// report or with the last reply and the reason it stopped early. `read_only` keeps the child
/// from writing, which an Investigate task asks for. A run a restart cut off is marked
/// interrupted. Launching it again reopens its session and goes on from the turn it was cut at.
#[allow(clippy::too_many_arguments)] // Each argument is one input of the run, and grouping them would add a type used once.
fn launch_goal(
    db_path: &std::path::Path,
    dsh_bin: &std::path::Path,
    route_dir: &std::path::Path,
    cwd: &std::path::Path,
    brief: &std::path::Path,
    run: &str,
    choice: &PhaseChoice,
    read_only: bool,
) -> Result<String, String> {
    let mut store = Store::load(db_path)?;
    let resume = cut(&store, run).and_then(|session| session.sid.clone());
    if resume.is_none() && store.find(run).is_some_and(|session| session.sid.is_some()) {
        return Err(format!("run {run} already has a session"));
    }
    let mode = Phase::Executor.permission_mode(if read_only { Task::Investigate } else { Task::Act });
    let (child, sid, effort) = open_session(dsh_bin, route_dir, cwd, mode, choice, resume.as_deref())?;
    let started = (|| -> Result<String, String> {
        let session = store.entry(run);
        session.phase = Some(Phase::Executor);
        session.sid = Some(sid.clone());
        session.cwd = cwd.display().to_string();
        session.brief = Some(brief.display().to_string());
        session.route = Some(choice.selector.clone());
        session.read_only = read_only;
        session.choices = Some(Choices { planner: None, executor: choice.clone() });
        if resume.is_none() {
            session.effort = effort;
            session.turn = 0;
        }
        let cut_turn = session.turn;
        store.save_run(db_path, run)?;
        let (mut text, first) = match resume {
            Some(_) => (goal_resume_prompt(brief), cut_turn.max(1)),
            None => (first_prompt(brief)?, 1),
        };
        for turns in first..=MAX_GOAL_TURNS {
            if let Some(session) = store.sessions.iter_mut().find(|known| known.run == run) {
                session.turn = turns;
                session.delivery = Some(Delivery::Attempted);
            }
            store.save_run(db_path, run)?;
            if let Some(session) = store.sessions.iter_mut().find(|known| known.run == run) {
                session.delivery = Some(Delivery::Sent);
            }
            store.save_run(db_path, run)?;
            let db = crate::db::Db::open(db_path).ok();
            let turn = prompt_with_permissions(&child, db.as_ref(), &sid, &text)?;
            if let Some(session) = store.sessions.iter_mut().find(|known| known.run == run) {
                session.delivery = Some(Delivery::Ended);
                session.stop_reason = Some(turn.stop_reason.clone());
            }
            store.save_run(db_path, run)?;
            let reply = turn.final_text();
            let stopped = if let Some(stopped) = early_stop(&turn) {
                Some(stopped)
            } else if reply.contains(GOAL_MARKER) {
                None
            } else if turns == MAX_GOAL_TURNS {
                Some(format!("Still unfinished after {MAX_GOAL_TURNS} turns."))
            } else {
                text = continue_prompt(brief);
                continue;
            };
            publish_run(db_path, run, Some(&sid), cwd, reply, read_only, stopped.as_deref());
            break;
        }
        Ok(Session::uri(&sid))
    })();
    child.shutdown();
    if started.is_err() {
        end_failed_turn(&mut store, db_path, run);
    }
    started
}

/// The prompt a goal turn gets after an unfinished reply. It repeats the marker contract.
fn continue_prompt(brief: &std::path::Path) -> String {
    format!(
        "Keep going on the brief at {}. Read the whole file again if you need it. End your reply with the line {GOAL_MARKER} on its own line once the whole brief is finished.",
        brief.display()
    )
}

/// The line every resumed prompt opens with. The session's own history shows how far it got.
const RESTART_NOTE: &str = "The daemon restarted and cut your last turn off.";

/// The prompt a resumed goal turn gets. The cut turn may have changed files, which the session
/// checks before it does more.
fn goal_resume_prompt(brief: &std::path::Path) -> String {
    format!(
        "{RESTART_NOTE} Check what your work has already changed, then keep going on the brief at {} without repeating a finished step. End your reply with the line {GOAL_MARKER} on its own line once the whole brief is finished.",
        brief.display()
    )
}

/// The prompt a resumed planner gets. It still only reads, and its plan still ends with the marker.
fn planner_resume_prompt(brief: &std::path::Path) -> String {
    format!(
        "{RESTART_NOTE} Keep planning the brief at {}. Do not change any file or run any command that edits state. Reply with the complete plan as assistant text. End the reply with the line {PLAN_MARKER} on its own line.",
        brief.display()
    )
}

/// The prompt a resumed executor gets. Its history already holds the approved plan.
fn executor_resume_prompt(brief: &std::path::Path) -> String {
    format!(
        "{RESTART_NOTE} Check what your work has already changed, then keep carrying out the approved plan for the brief at {} without repeating a finished step.",
        brief.display()
    )
}

/// Run the user's text as the next turn of an existing dsh session and post the reply as a
/// card. The turn resumes the session in a fresh child. It runs in the same conversation. A
/// tool the session asks to run needs a person's explicit one-shot allow, and anything else is
/// refused. The caller resolves `card` first and gives the turn a thread of its own.
pub fn prompt(
    db: &Db,
    card: &Card,
    sid: &str,
    dsh_bin: &std::path::Path,
    route_dir: &std::path::Path,
    cwd: &std::path::Path,
    text: &str,
) -> bool {
    let mode = Phase::Executor.permission_mode(Task::Act);
    let env = [("DSH_PERMISSION_MODE".to_owned(), mode.to_owned())];
    let overlay = route_dir.join(OVERLAY);
    let sent = crate::dsh::spawn(dsh_bin, cwd, std::slice::from_ref(&overlay), &env).and_then(|child| {
        let sent = (|| -> Result<crate::dsh::Turn, String> {
            let initialized = child.call("initialize", serde_json::json!({"protocolVersion": crate::dsh::PROTOCOL_VERSION}))?;
            if initialized["protocolVersion"] != crate::dsh::PROTOCOL_VERSION {
                return Err("dsh speaks another ACP version".to_owned());
            }
            crate::dsh::resume_session(&child, sid, &cwd.display().to_string())?;
            prompt_with_permissions(&child, Some(db), sid, text)
        })();
        child.shutdown();
        sent
    });
    let (reply, stopped) = match &sent {
        Ok(turn) => (turn.final_text(), early_stop(turn)),
        Err(error) => ("", Some(format!("Stopped with error: {error}"))),
    };
    // The reply keeps the trail of the card it answers. It owes a report only while that card lacks one.
    let owed = card.status == Some(crate::events::CardStatus::NoFinalReport);
    publish(db, Some(sid), cwd, card.star.clone(), reply, false, owed, stopped.as_deref())
}

/// Why a turn ended early, or None for a turn that ended on its own.
fn early_stop(turn: &crate::dsh::Turn) -> Option<String> {
    (turn.stop_reason != "end_turn").then(|| format!("Stopped with {}.", turn.stop_reason))
}

/// Post the card a dsh turn leaves. Every run ends with one. `sid` names the session a next
/// prompt resumes. A run that failed before it had one posts under the launcher. `owed` means
/// the session still owes a report. `stopped` says why the turn ended early, and its card is a
/// warning.
#[allow(clippy::too_many_arguments)] // Each argument is one part of the card, and grouping them would add a type used once.
fn publish(
    db: &Db,
    sid: Option<&str>,
    cwd: &std::path::Path,
    star: super::Star,
    reply: &str,
    investigation: bool,
    owed: bool,
    stopped: Option<&str>,
) -> bool {
    let reply = reply.replace(GOAL_MARKER, "");
    let text = match (reply.trim(), stopped) {
        ("", None) => "The session ended its turn with no reply.".to_owned(),
        ("", Some(stopped)) => stopped.to_owned(),
        (reply, None) => reply.to_owned(),
        (reply, Some(stopped)) => format!("{reply}\n\n{stopped}"),
    };
    let mut turn = super::reply_turn(text, None, investigation, owed);
    // A dsh session takes no report request. Its card never offers one.
    turn.report_due = false;
    if stopped.is_some() {
        turn.action.clear();
        turn.status = crate::events::CardStatus::Incomplete;
        turn.level = "warn";
    }
    let source = crate::events::Source {
        uri: sid.map_or_else(|| "triage://launch".to_owned(), Session::uri),
        label: "dsh".to_owned(),
        cwd: cwd.display().to_string(),
        ..crate::events::Source::default()
    };
    let id = format!("done:dsh:{}:{}", sid.unwrap_or("launch"), crate::events::now_ms());
    let mut card = super::turn_card(id, source, Vec::new(), star, turn);
    card.engine = Some("dsh".to_owned());
    match db.insert_card(&card) {
        Ok(_) => true,
        Err(error) => {
            eprintln!("triage: dsh: could not post {}: {error}", card.id);
            false
        }
    }
}

/// Post a launch's card, headed by the trail of the launch `run` names.
fn publish_run(
    db_path: &std::path::Path,
    run: &str,
    sid: Option<&str>,
    cwd: &std::path::Path,
    reply: &str,
    investigation: bool,
    stopped: Option<&str>,
) {
    match Db::open(db_path) {
        Ok(db) => {
            publish(&db, sid, cwd, super::trail(&db, run, 0).0, reply, investigation, true, stopped);
        }
        Err(error) => eprintln!("triage: dsh: could not post the card of {run}: {error}"),
    }
}

/// Close the record of a run whose turn failed. `launch` posts the error card, and a record left
/// in `Sent` would post a second card at the next restart.
fn end_failed_turn(store: &mut Store, db_path: &std::path::Path, run: &str) {
    let sent = store.sessions.iter_mut().find(|known| known.run == run && known.delivery == Some(Delivery::Sent));
    if let Some(session) = sent {
        session.delivery = Some(Delivery::Ended);
        session.stop_reason = Some("error".to_owned());
        if let Err(error) = store.save_run(db_path, run) {
            eprintln!("triage: dsh: could not record the failed turn of {run}: {error}");
        }
    }
}

/// Post the card of a run that stopped on an error. The record names the session the failed
/// phase reached, which a next prompt can resume.
fn post_failure(db_path: &std::path::Path, run: &str, cwd: &std::path::Path, read_only: bool, error: &str) {
    let sid = Store::load(db_path)
        .ok()
        .and_then(|store| store.find(run).and_then(|session| session.sid.clone()));
    publish_run(db_path, run, sid.as_deref(), cwd, "", read_only, Some(&format!("Stopped with error: {error}")));
}

/// Run the phases a launch's choices call for. A goal has no planner. The run's record decides
/// whether this starts a session or reopens the one a restart cut off.
#[allow(clippy::too_many_arguments)] // Each argument is one input of the run, and grouping them would add a type used once.
fn start(
    db_path: &std::path::Path,
    dsh_bin: &std::path::Path,
    route_dir: &std::path::Path,
    cwd: &std::path::Path,
    brief: &std::path::Path,
    run: &str,
    choices: &Choices,
    read_only: bool,
) -> Result<String, String> {
    if choices.planner.is_some() {
        launch_plan_into(db_path, dsh_bin, route_dir, cwd, brief, run, choices, read_only)
    } else {
        launch_goal(db_path, dsh_bin, route_dir, cwd, brief, run, &choices.executor, read_only)
    }
}

/// Run a launch to its end and post a card when it fails. A run that ends on its own posts its
/// own card. The caller gives this a thread, because a run lasts as long as its turns.
#[allow(clippy::too_many_arguments)] // Each argument is one input of the run, and grouping them would add a type used once.
pub fn launch(
    db_path: &std::path::Path,
    dsh_bin: &std::path::Path,
    route_dir: &std::path::Path,
    cwd: &std::path::Path,
    brief: &std::path::Path,
    run: &str,
    choices: &Choices,
    read_only: bool,
) {
    if let Err(error) = start(db_path, dsh_bin, route_dir, cwd, brief, run, choices, read_only) {
        post_failure(db_path, run, cwd, read_only, &error);
    }
}

/// Continue a run a restart cut off. It ends the way a launch does, with its own card or an error card.
fn resume_run(db_path: &std::path::Path, dsh_bin: &std::path::Path, route_dir: &std::path::Path, session: &Session) {
    let cwd = std::path::Path::new(&session.cwd);
    let outcome = match (session.brief.as_deref(), session.choices.as_ref()) {
        (Some(brief), Some(choices)) => start(db_path, dsh_bin, route_dir, cwd, std::path::Path::new(brief), &session.run, choices, session.read_only),
        _ => Err("the run's record lacks its brief or choices".to_owned()),
    };
    if let Err(error) = outcome {
        post_failure(db_path, &session.run, cwd, session.read_only, &error);
    }
}

/// The planner prompt. It asks for the whole plan as assistant text and fixes the marker line
/// the plan must end with.
fn planner_prompt(brief: &std::path::Path) -> Result<String, String> {
    let text = std::fs::read_to_string(brief).map_err(|error| format!("could not read brief: {error}"))?;
    Ok(format!(
        "Plan this task. Do not change any file or run any command that edits state. Reply with the complete plan as assistant text. End the reply with the line {PLAN_MARKER} on its own line.\n\n{}",
        text.trim()
    ))
}

/// The executor prompt. It carries the original brief and the approved plan.
fn executor_prompt(brief: &std::path::Path, plan: &str) -> Result<String, String> {
    let text = std::fs::read_to_string(brief).map_err(|error| format!("could not read brief: {error}"))?;
    Ok(format!(
        "Carry out the approved plan for the brief below. Follow the plan.\n\nApproved plan:\n\n{plan}\n\nBrief:\n\n{}",
        text.trim()
    ))
}

/// Run a plan-into launch. A read-only planner child returns a plan that ends with the marker. The
/// plan is saved first, then a fresh executor child runs it. Each child is shut down after its own
/// turn. A saved plan permits exactly one handoff. `read_only` keeps the executor from writing.
/// A run a restart cut off reopens the phase that was running. A saved plan without an executor
/// goes straight to a new one.
#[allow(clippy::too_many_arguments)] // Each argument is one input of the run, and grouping them would add a type used once.
fn launch_plan_into(
    db_path: &std::path::Path,
    dsh_bin: &std::path::Path,
    route_dir: &std::path::Path,
    cwd: &std::path::Path,
    brief: &std::path::Path,
    run: &str,
    choice: &Choices,
    read_only: bool,
) -> Result<String, String> {
    let mut store = Store::load(db_path)?;
    let resume = cut(&store, run).is_some();
    if !resume && store.find(run).is_some_and(|session| session.sid.is_some()) {
        return Err(format!("run {run} already has a session"));
    }
    if !resume {
        // The record holds what a resume needs before any child starts.
        let session = store.entry(run);
        session.cwd = cwd.display().to_string();
        session.brief = Some(brief.display().to_string());
        session.read_only = read_only;
        session.choices = Some(choice.clone());
        store.save_run(db_path, run)?;
    }
    let plan = match cut(&store, run).and_then(|session| session.plan.clone()) {
        Some(plan) => plan,
        None => {
            let planner = choice.planner.as_ref().ok_or("plan-into needs a planner choice")?;
            run_planner(db_path, &mut store, dsh_bin, route_dir, cwd, brief, run, planner)?
        }
    };
    run_executor(db_path, &mut store, dsh_bin, route_dir, cwd, brief, run, &plan, choice, read_only)
}

/// Run the planner phase and save its plan. A reply that does not end with the marker is refused,
/// and so is any stop reason other than `end_turn`. A cut planner reopens its own session.
#[allow(clippy::too_many_arguments)] // Each argument is one input of the run, and grouping them would add a type used once.
fn run_planner(
    db_path: &std::path::Path,
    store: &mut Store,
    dsh_bin: &std::path::Path,
    route_dir: &std::path::Path,
    cwd: &std::path::Path,
    brief: &std::path::Path,
    run: &str,
    choice: &PhaseChoice,
) -> Result<String, String> {
    let resume = cut(store, run).and_then(|session| session.planner_sid.clone());
    let mode = Phase::Planner.permission_mode(Task::Investigate);
    let (child, sid, effort) = open_session(dsh_bin, route_dir, cwd, mode, choice, resume.as_deref())?;
    let outcome = (|| -> Result<String, String> {
        let text = if resume.is_some() { planner_resume_prompt(brief) } else { planner_prompt(brief)? };
        let session = store.entry(run);
        session.phase = Some(Phase::Planner);
        session.sid = Some(sid.clone());
        session.planner_sid = Some(sid.clone());
        session.cwd = cwd.display().to_string();
        session.brief = Some(brief.display().to_string());
        session.route = Some(choice.selector.clone());
        if resume.is_none() {
            session.effort = effort;
            session.turn = 1;
        }
        session.delivery = Some(Delivery::Sent);
        store.save_run(db_path, run)?;
        let db = crate::db::Db::open(db_path).ok();
        let turn = prompt_with_permissions(&child, db.as_ref(), &sid, &text)?;
        if turn.stop_reason != "end_turn" {
            return Err(format!("planner stopped with {}", turn.stop_reason));
        }
        let plan = plan_from_planner(turn.final_text())
            .ok_or_else(|| "planner reply did not end with the plan marker".to_owned())?
            .to_owned();
        let session = store.entry(run);
        session.delivery = Some(Delivery::Ended);
        session.stop_reason = Some(turn.stop_reason.clone());
        session.plan = Some(plan.clone());
        store.save_run(db_path, run)?;
        Ok(plan)
    })();
    child.shutdown();
    if outcome.is_err() {
        end_failed_turn(store, db_path, run);
    }
    outcome
}

/// Run the executor phase on a saved plan and post its report as a card. The executor is a new
/// child with its own SID. Its prompt is recorded before it is written. A record that already
/// reached `Sent` refuses a second write, so a restart never runs the plan twice. A cut executor
/// reopens its own session with a prompt that names the restart.
#[allow(clippy::too_many_arguments)] // Each argument is one input of the run, and grouping them would add a type used once.
fn run_executor(
    db_path: &std::path::Path,
    store: &mut Store,
    dsh_bin: &std::path::Path,
    route_dir: &std::path::Path,
    cwd: &std::path::Path,
    brief: &std::path::Path,
    run: &str,
    plan: &str,
    choice: &Choices,
    read_only: bool,
) -> Result<String, String> {
    // The executor SID and the Sent state are saved in one write. A SID on the record means a
    // prompt may already have reached the executor. Such a run starts a second one only as a resume.
    let resume = cut(store, run)
        .filter(|session| session.phase == Some(Phase::Executor))
        .and_then(|session| session.executor_sid.clone());
    if resume.is_none() && store.find(run).is_some_and(|session| session.executor_sid.is_some()) {
        return Err(format!("run {run} already handed its plan to an executor"));
    }
    let mode = Phase::Executor.permission_mode(if read_only { Task::Investigate } else { Task::Act });
    let (child, sid, effort) = open_session(dsh_bin, route_dir, cwd, mode, &choice.executor, resume.as_deref())?;
    let outcome = (|| -> Result<String, String> {
        let text = if resume.is_some() { executor_resume_prompt(brief) } else { executor_prompt(brief, plan)? };
        let session = store.entry(run);
        session.phase = Some(Phase::Executor);
        session.sid = Some(sid.clone());
        session.executor_sid = Some(sid.clone());
        session.route = Some(choice.executor.selector.clone());
        if resume.is_none() {
            session.effort = effort;
            session.turn = session.turn.saturating_add(1);
        }
        session.delivery = Some(Delivery::Sent);
        store.save_run(db_path, run)?;
        let db = crate::db::Db::open(db_path).ok();
        let turn = prompt_with_permissions(&child, db.as_ref(), &sid, &text)?;
        let session = store.entry(run);
        session.delivery = Some(Delivery::Ended);
        session.stop_reason = Some(turn.stop_reason.clone());
        store.save_run(db_path, run)?;
        publish_run(db_path, run, Some(&sid), cwd, turn.final_text(), read_only, early_stop(&turn).as_deref());
        Ok(Session::uri(&sid))
    })();
    child.shutdown();
    if outcome.is_err() {
        end_failed_turn(store, db_path, run);
    }
    outcome
}

/// Write the route overlay every phase starts with. The fake children ignore its contents, and
/// the test checks only that each phase is started with it.
#[cfg(all(test, unix))]
fn overlays(dir: &std::path::Path) {
    std::fs::write(
        dir.join(OVERLAY),
        r#"[{"id":"llm-pi-ai","config":{"providers":{"magpie-planner":{"models":[{"id":"group/planner-ok","reasoningEfforts":{"xhigh":"xhigh"}},{"id":"group/haiku-latest","reasoningEfforts":{"low":"low","xhigh":"xhigh"}}]},"magpie-execution":{"models":[{"id":"group/execution","reasoningEfforts":{"high":"high"}},{"id":"group/deepseek-v4.1-flash","reasoningEfforts":{"low":"low","high":"high"}}]}}}}]"#,
    )
    .unwrap();
}

#[cfg(all(test, unix))]
fn planner() -> PhaseChoice {
    PhaseChoice { selector: PLANNER_ROUTE.to_owned(), provider: "magpie-planner".to_owned(), model: "group/planner-ok".to_owned(), effort: Some(PLANNER_EFFORT.to_owned()) }
}

#[cfg(all(test, unix))]
fn executor() -> PhaseChoice {
    PhaseChoice { selector: EXECUTION_ROUTE.to_owned(), provider: "magpie-execution".to_owned(), model: "group/execution".to_owned(), effort: Some(EXECUTION_EFFORT.to_owned()) }
}

#[cfg(all(test, unix))]
fn both() -> Choices {
    Choices { planner: Some(planner()), executor: executor() }
}

#[cfg(all(test, unix))]
mod configure_tests {
    use super::*;
    use crate::dsh;
    use serde_json::json;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("triage-dsh-configure-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    // The fake child logs each configId it is asked to set and echoes that value back as current.
    fn fake_child(dir: &std::path::Path, reply: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("fake-dsh");
        let log = dir.join("config.log");
        std::fs::write(
            &path,
            format!(
                r#"#!/bin/sh
while read -r line; do
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
cfg=$(printf '%s' "$line" | sed 's/.*"configId":"\([^"]*\)".*/\1/')
val=$(printf '%s' "$line" | sed -E 's/.*"value":"((\\.|[^"\\])*)".*/\1/')
printf '%s\n' "$cfg" >> '{}'
printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"%s","currentValue":"%s"}},{{"id":"reasoning_effort","currentValue":"high","options":[{{"value":"low"}},{{"value":"high"}},{{"value":"xhigh"}}]}}]}}}}\n' "$id" "$cfg" "{reply}"
done"#,
                log.display()
            ),
        )
        .unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        path
    }

    // The model entry lists each provider as a group of models. Each value is a JSON pair, and two
    // models share one group, so a match by group alone would pick the wrong one.
    fn options() -> Value {
        json!([
            {"id": "model", "options": [
                {"group": "magpie-execution", "name": "magpie-execution", "options": [
                    {"value": "[\"magpie-execution\",\"group/execution\"]", "name": "Execution"},
                    {"value": "[\"magpie-execution\",\"group/hy4\"]", "name": "Hy4"}]},
                {"group": "magpie-planner", "name": "magpie-planner", "options": [
                    {"value": "[\"magpie-planner\",\"group/planner-ok\"]", "name": "Planner"}]},
            ]},
            {"id": "reasoning_effort", "options": [{"value": "high"}, {"value": "xhigh"}]},
        ])
    }

    fn choice(selector: &str, provider: &str, model: &str, effort: Option<&str>) -> PhaseChoice {
        PhaseChoice { selector: selector.to_owned(), provider: provider.to_owned(), model: model.to_owned(), effort: effort.map(str::to_owned) }
    }

    #[test]
    fn configure_sets_model_then_effort() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("order");
        let bin = fake_child(&dir, "$val");
        let child = dsh::spawn(&bin, &dir, &[], &[]).unwrap();
        let planner = choice("magpie-planner/group/planner-ok", "magpie-planner", "group/planner-ok", Some("xhigh"));
        assert_eq!(configure(&child, "sid", &planner, &options()).unwrap().as_deref(), Some("xhigh"));
        let log = std::fs::read_to_string(dir.join("config.log")).unwrap();
        assert_eq!(log.lines().collect::<Vec<_>>(), vec!["model", "reasoning_effort"]);
        child.shutdown();
    }

    #[test]
    fn configure_picks_the_model_row_not_the_first_in_its_group() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("second");
        let bin = fake_child(&dir, "$val");
        let child = dsh::spawn(&bin, &dir, &[], &[]).unwrap();
        let hy4 = choice("magpie-execution/group/hy4", "magpie-execution", "group/hy4", None);
        configure(&child, "sid", &hy4, &options()).unwrap();
        child.shutdown();
        let log = std::fs::read_to_string(dir.join("config.log")).unwrap();
        assert_eq!(log.lines().collect::<Vec<_>>(), vec!["model"], "an unset effort sends no effort");
    }

    #[test]
    fn configure_refuses_a_read_back_that_differs() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("mismatch");
        let bin = fake_child(&dir, "something-else");
        let child = dsh::spawn(&bin, &dir, &[], &[]).unwrap();
        let planner = choice("magpie-planner/group/planner-ok", "magpie-planner", "group/planner-ok", None);
        let error = configure(&child, "sid", &planner, &options()).unwrap_err();
        assert!(error.contains("did not take model"), "{error}");
        child.shutdown();
    }

    #[test]
    fn configure_refuses_an_effort_the_reply_lacks_before_sending_it() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("no-effort");
        let bin = fake_child(&dir, "$val");
        let child = dsh::spawn(&bin, &dir, &[], &[]).unwrap();
        let planner = choice("magpie-planner/group/planner-ok", "magpie-planner", "group/planner-ok", Some("max"));
        let error = configure(&child, "sid", &planner, &options()).unwrap_err();
        assert!(error.contains("offers no effort max"), "{error}");
        child.shutdown();
        let log = std::fs::read_to_string(dir.join("config.log")).unwrap();
        assert_eq!(log.lines().collect::<Vec<_>>(), vec!["model"], "the effort was sent");
    }

    #[test]
    fn configure_refuses_a_missing_model_before_any_request() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("missing");
        let bin = fake_child(&dir, "$val");
        let child = dsh::spawn(&bin, &dir, &[], &[]).unwrap();
        let planner = choice("magpie-planner/group/planner-ok", "magpie-planner", "group/planner-ok", None);
        let error = configure(&child, "sid", &planner, &json!([])).unwrap_err();
        assert_eq!(error, "dsh offers no model magpie-planner/group/planner-ok");
        assert_eq!(std::fs::read_to_string(dir.join("config.log")).unwrap_or_default(), "");
        child.shutdown();
    }
}

#[cfg(all(test, unix))]
mod handoff_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    // Each new session gets its own SID, and the planner and executor stay distinct. The fake
    // answers a planner prompt with a marked plan and answers an executor prompt cleanly. Every
    // prompt is logged, which lets the test read what each child received.
    fn fake_dsh(dir: &std::path::Path, planner_reply: &str) -> std::path::PathBuf {
        let path = dir.join("fake-dsh");
        let log = dir.join("prompts.log");
        let config_log = dir.join("config.log");
        let count = dir.join("session-count");
        std::fs::write(
            &path,
            format!(
                r#"#!/bin/sh
count_file='{count}'
while read -r line; do
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
case "$line" in
*'"method":"initialize"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id" ;;
*'"method":"session/resume"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"model","options":[{{"group":"magpie-execution","name":"magpie-execution","options":[{{"value":"[\\\"magpie-execution\\\",\\\"group/execution\\\"]","name":"Execution"}},{{"value":"[\\\"magpie-execution\\\",\\\"group/deepseek-v4.1-flash\\\"]","name":"DeepSeek"}}]}},{{"group":"magpie-planner","name":"magpie-planner","options":[{{"value":"[\\\"magpie-planner\\\",\\\"group/planner-ok\\\"]","name":"Planner"}},{{"value":"[\\\"magpie-planner\\\",\\\"group/haiku-latest\\\"]","name":"Haiku"}}]}}]}},{{"id":"reasoning_effort","options":[{{"value":"low"}},{{"value":"high"}},{{"value":"xhigh"}}]}}]}}}}\n' "$id" ;;
*'"method":"session/new"'*)
  count=$(cat "$count_file" 2>/dev/null || echo 0); count=$((count + 1)); printf '%s' "$count" > "$count_file"
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sid-%s","configOptions":[{{"id":"model","options":[{{"group":"magpie-execution","name":"magpie-execution","options":[{{"value":"[\\\"magpie-execution\\\",\\\"group/execution\\\"]","name":"Execution"}},{{"value":"[\\\"magpie-execution\\\",\\\"group/deepseek-v4.1-flash\\\"]","name":"DeepSeek"}}]}},{{"group":"magpie-planner","name":"magpie-planner","options":[{{"value":"[\\\"magpie-planner\\\",\\\"group/planner-ok\\\"]","name":"Planner"}},{{"value":"[\\\"magpie-planner\\\",\\\"group/haiku-latest\\\"]","name":"Haiku"}}]}}]}},{{"id":"reasoning_effort","options":[{{"value":"low"}},{{"value":"high"}},{{"value":"xhigh"}}]}}]}}}}\n' "$id" "$count" ;;
*'"method":"session/set_config_option"'*)
  cfg=$(printf '%s' "$line" | sed 's/.*"configId":"\([^"]*\)".*/\1/')
  val=$(printf '%s' "$line" | sed -E 's/.*"value":"((\\.|[^"\\])*)".*/\1/')
  printf '%s=%s\n' "$cfg" "$val" >> '{config_log}'
  case "$val" in *haiku*) efforts='{{"value":"low"}},{{"value":"xhigh"}}' ;; *deepseek*) efforts='{{"value":"low"}},{{"value":"high"}}' ;; *) efforts='{{"value":"high"}},{{"value":"xhigh"}}' ;; esac
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"%s","currentValue":"%s"}},{{"id":"reasoning_effort","currentValue":"high","options":[%s]}}]}}}}\n' "$id" "$cfg" "$val" "$efforts" ;;
*'"method":"session/prompt"'*)
  printf '%s\n' "$line" >> '{log}'
  case "$line" in
  *'TRIAGE_PLAN_READY'*)
    printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","messageId":"p1","content":{{"type":"text","text":"%s"}}}}}}}}\n' '{planner_reply}'
    printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
  *)
    printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","messageId":"e1","content":{{"type":"text","text":"executed"}}}}}}}}\n'
    printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
  esac ;;
esac
done
"#,
                count = count.display(),
                log = log.display(),
                config_log = config_log.display(),
                planner_reply = planner_reply,
            ),
        )
        .unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        path
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("triage-dsh-handoff-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }


    #[test]
    fn plan_into_hands_the_saved_plan_to_a_fresh_executor() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("ok");
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Fix: parser\n\nFix the parser.\n").unwrap();
        overlays(&dir);
        let bin = fake_dsh(&dir, "Step one.\\nStep two.\\nTRIAGE_PLAN_READY");
        let uri = launch_plan_into(&db_path, &bin, &dir, &dir, &brief, "run-p", &both(), false).unwrap();
        assert_eq!(uri, "dsh://session/sid-2");
        let store = Store::load(&db_path).unwrap();
        let session = store.find("run-p").unwrap();
        assert_eq!(session.planner_sid.as_deref(), Some("sid-1"));
        assert_eq!(session.executor_sid.as_deref(), Some("sid-2"));
        assert_eq!(session.plan.as_deref(), Some("Step one.\nStep two."));
        assert_eq!(session.delivery, Some(Delivery::Ended));
        let prompts = std::fs::read_to_string(dir.join("prompts.log")).unwrap();
        let executor_prompt = prompts.lines().last().unwrap();
        assert!(executor_prompt.contains("Step two."), "executor got no plan: {executor_prompt}");
        assert!(!executor_prompt.contains("TRIAGE_PLAN_READY"), "marker leaked into the executor: {executor_prompt}");
    }
    #[test]
    fn plan_into_applies_each_phase_its_own_model_and_effort() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("choices");
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Fix: parser\n\nFix the parser.\n").unwrap();
        overlays(&dir);
        let bin = fake_dsh(&dir, "Step one.\\nTRIAGE_PLAN_READY");
        let rows = catalog(&dir).unwrap();
        let picked = choices(&rows, "plan-into", Some("magpie-planner/group/haiku-latest"), Some("low"), Some("magpie-execution/group/deepseek-v4.1-flash"), Some("high")).unwrap();
        launch_plan_into(&db_path, &bin, &dir, &dir, &brief, "run-c", &picked, false).unwrap();
        let config = std::fs::read_to_string(dir.join("config.log")).unwrap();
        let lines: Vec<&str> = config.lines().collect();
        assert_eq!(
            lines,
            [
                r#"model=[\"magpie-planner\",\"group/haiku-latest\"]"#,
                "reasoning_effort=low",
                r#"model=[\"magpie-execution\",\"group/deepseek-v4.1-flash\"]"#,
                "reasoning_effort=high",
            ]
        );
    }

    #[test]
    fn a_planner_reply_without_the_marker_hands_off_nothing() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("no-marker");
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Fix: parser\n\nFix the parser.\n").unwrap();
        let bin = fake_dsh(&dir, "Step one only.");
        overlays(&dir);
        let error = launch_plan_into(&db_path, &bin, &dir, &dir, &brief, "run-m", &both(), false).unwrap_err();
        assert!(error.contains("plan marker"), "{error}");
        let store = Store::load(&db_path).unwrap();
        let session = store.find("run-m").unwrap();
        assert!(session.executor_sid.is_none());
        assert!(session.plan.is_none());
        let prompts = std::fs::read_to_string(dir.join("prompts.log")).unwrap();
        assert_eq!(prompts.lines().count(), 1, "only the planner may prompt");
    }

    #[test]
    fn each_phase_child_starts_under_its_own_permission_mode() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("permission-env");
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Fix: parser\n\nFix the parser.\n").unwrap();
        let modes = dir.join("modes.log");
        let path = dir.join("fake-dsh");
        // Each child records the mode it was started with, then answers as a planner or executor.
        std::fs::write(
            &path,
            format!(
                r#"#!/bin/sh
echo "$DSH_PERMISSION_MODE" >> '{modes}'
while read -r line; do
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
case "$line" in
*'"method":"initialize"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id" ;;
*'"method":"session/new"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sid-p","configOptions":[{{"id":"model","options":[{{"group":"magpie-execution","name":"magpie-execution","options":[{{"value":"[\\\"magpie-execution\\\",\\\"group/execution\\\"]","name":"Execution"}}]}},{{"group":"magpie-planner","name":"magpie-planner","options":[{{"value":"[\\\"magpie-planner\\\",\\\"group/planner-ok\\\"]","name":"Planner"}}]}}]}},{{"id":"reasoning_effort","options":[{{"value":"high"}},{{"value":"xhigh"}}]}}]}}}}\n' "$id" ;;
*'"method":"session/set_config_option"'*)
  cfg=$(printf '%s' "$line" | sed 's/.*"configId":"\([^"]*\)".*/\1/')
  val=$(printf '%s' "$line" | sed -E 's/.*"value":"((\\.|[^"\\])*)".*/\1/')
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"%s","currentValue":"%s"}},{{"id":"reasoning_effort","currentValue":"high","options":[{{"value":"high"}},{{"value":"xhigh"}}]}}]}}}}\n' "$id" "$cfg" "$val" ;;
*'"method":"session/prompt"'*)
  case "$line" in
  *'TRIAGE_PLAN_READY'*) printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","messageId":"p1","content":{{"type":"text","text":"1. Fix it.\\nTRIAGE_PLAN_READY"}}}}}}}}\n' ;;
  esac
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
esac
done
"#,
                modes = modes.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        overlays(&dir);
        launch_plan_into(&db_path, &path, &dir, &dir, &brief, "run-env", &both(), false).unwrap();
        // An Investigate task keeps the executor read-only too.
        launch_plan_into(&db_path, &path, &dir, &dir, &brief, "run-env-investigate", &both(), true).unwrap();
        let logged = std::fs::read_to_string(&modes).unwrap();
        assert_eq!(logged.lines().collect::<Vec<_>>(), ["read-only", "workspace-write", "read-only", "read-only"]);
    }

    #[test]
    fn a_restart_after_a_sent_executor_prompt_never_writes_it_again() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("resend");
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Fix: parser\n\nFix the parser.\n").unwrap();
        let bin = fake_dsh(&dir, r"Step one.\nTRIAGE_PLAN_READY");
        overlays(&dir);
        launch_plan_into(&db_path, &bin, &dir, &dir, &brief, "run-r", &both(), false).unwrap();
        let first = std::fs::read_to_string(dir.join("prompts.log")).unwrap();
        // A crash after the executor's Sent save leaves the record ahead of any second write.
        let mut store = Store::load(&db_path).unwrap();
        let session = store.entry("run-r");
        session.delivery = Some(Delivery::Sent);
        store.save(&db_path).unwrap();
        let error = launch_plan_into(&db_path, &bin, &dir, &dir, &brief, "run-r", &both(), false).unwrap_err();
        assert!(error.contains("already"), "{error}");
        let after = std::fs::read_to_string(dir.join("prompts.log")).unwrap();
        assert_eq!(first, after, "a restart re-sent a prompt");
    }

    // The record of one run, as a restart that just marked it interrupted holds it.
    fn cut_record(store: &mut Store, run: &str, cwd: &std::path::Path, brief: &std::path::Path) {
        let session = store.entry(run);
        session.cwd = cwd.display().to_string();
        session.brief = Some(brief.display().to_string());
        session.read_only = false;
        session.choices = Some(both());
        session.delivery = Some(Delivery::Interrupted);
    }

    // The resumed run's record, once its turn has ended with an executor on the books.
    fn finished(store_path: &std::path::Path, run: &str) -> Session {
        (0..500)
            .find_map(|_| {
                std::thread::sleep(Duration::from_millis(20));
                Store::load(store_path).ok()?.find(run).cloned().filter(|session| {
                    session.delivery == Some(Delivery::Ended) && session.executor_sid.is_some()
                })
            })
            .expect("the resumed run never finished")
    }

    #[test]
    fn a_cut_planner_resumes_its_saved_session() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("resume-planner");
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Fix: parser\n\nFix the parser.\n").unwrap();
        overlays(&dir);
        let bin = fake_dsh(&dir, "Step one.\\nTRIAGE_PLAN_READY");
        let mut store = Store::load(&db_path).unwrap();
        cut_record(&mut store, "run-cp", &dir, &brief);
        {
            let session = store.entry("run-cp");
            session.phase = Some(Phase::Planner);
            session.sid = Some("sid-1".to_owned());
            session.planner_sid = Some("sid-1".to_owned());
            session.effort = Some(PLANNER_EFFORT.to_owned());
            session.turn = 1;
            session.delivery = Some(Delivery::Sent);
        }
        store.save(&db_path).unwrap();
        assert_eq!(recover(&db_path, &bin, Some(&dir)).unwrap(), 1);
        let done = finished(&db_path, "run-cp");
        assert_eq!(done.planner_sid.as_deref(), Some("sid-1"), "the planner reopened a new session");
        assert_eq!(done.executor_sid.as_deref(), Some("sid-1"), "the planner's resume opened no executor session");
        assert_eq!(done.plan.as_deref(), Some("Step one."));
        let prompts = std::fs::read_to_string(dir.join("prompts.log")).unwrap();
        let lines: Vec<&str> = prompts.lines().collect();
        assert_eq!(lines.len(), 2, "{prompts}");
        assert!(lines[0].contains("The daemon restarted"), "the planner got no resume prompt: {}", lines[0]);
        assert!(lines[0].contains("Keep planning"), "{}", lines[0]);
        assert!(lines[1].contains("Carry out the approved plan"), "{}", lines[1]);
    }

    #[test]
    fn a_cut_executor_resumes_its_own_session() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("resume-executor");
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Fix: parser\n\nFix the parser.\n").unwrap();
        let bin = fake_dsh(&dir, r"Step one.\nTRIAGE_PLAN_READY");
        overlays(&dir);
        launch_plan_into(&db_path, &bin, &dir, &dir, &brief, "run-ce", &both(), false).unwrap();
        let before = std::fs::read_to_string(dir.join("prompts.log")).unwrap();
        // The executor's prompt was sent and the restart cut the turn before any result.
        let mut store = Store::load(&db_path).unwrap();
        store.entry("run-ce").delivery = Some(Delivery::Sent);
        store.save(&db_path).unwrap();
        assert_eq!(recover(&db_path, &bin, Some(&dir)).unwrap(), 1);
        let done = finished(&db_path, "run-ce");
        assert_eq!(done.executor_sid.as_deref(), Some("sid-2"), "the executor reopened a new session");
        assert_eq!(done.plan.as_deref(), Some("Step one."));
        let prompts = std::fs::read_to_string(dir.join("prompts.log")).unwrap();
        let lines: Vec<&str> = prompts.lines().collect();
        assert_eq!(lines.len(), 3, "{prompts}");
        assert!(lines[2].contains("The daemon restarted"), "the executor got no resume prompt: {}", lines[2]);
        assert!(lines[2].contains("approved plan"), "{}", lines[2]);
        assert!(before.lines().count() == 2);
    }

    #[test]
    fn a_plan_saved_without_an_executor_goes_to_a_new_executor() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("handoff-cut");
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Fix: parser\n\nFix the parser.\n").unwrap();
        overlays(&dir);
        let bin = fake_dsh(&dir, "unused");
        let mut store = Store::load(&db_path).unwrap();
        cut_record(&mut store, "run-h", &dir, &brief);
        {
            let session = store.entry("run-h");
            session.phase = Some(Phase::Planner);
            session.sid = Some("sid-1".to_owned());
            session.planner_sid = Some("sid-1".to_owned());
            session.plan = Some("Step one.".to_owned());
            session.delivery = Some(Delivery::Ended);
        }
        store.save(&db_path).unwrap();
        assert_eq!(recover(&db_path, &bin, Some(&dir)).unwrap(), 1);
        let done = finished(&db_path, "run-h");
        assert_eq!(done.executor_sid.as_deref(), Some("sid-1"));
        assert_eq!(done.plan.as_deref(), Some("Step one."));
        let prompts = std::fs::read_to_string(dir.join("prompts.log")).unwrap();
        let lines: Vec<&str> = prompts.lines().collect();
        assert_eq!(lines.len(), 1, "the saved plan was planned again: {prompts}");
        assert!(lines[0].contains("Carry out the approved plan"), "{}", lines[0]);
        assert!(lines[0].contains("Step one."), "{}", lines[0]);
    }
}

#[cfg(all(test, unix))]
mod launch_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    // A fake dsh answers each method it knows. Every prompt is logged and answered with `reply`,
    // which lets a test count turns and see what each one received. A `delay` file in `dir` holds
    // the seconds a prompt waits, and a `stop` file names the stop reason it ends with.
    // A `hangup` file holds text, and a prompt that carries it makes the fake exit with no reply.
    fn fake_dsh(dir: &std::path::Path, reply: &str) -> std::path::PathBuf {
        let path = dir.join("fake-dsh");
        let log = dir.join("prompts.log");
        std::fs::write(
            &path,
            format!(
                r#"#!/bin/sh
while read -r line; do
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
case "$line" in
*'"method":"initialize"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id" ;;
*'"method":"session/new"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sid-fake","configOptions":[{{"id":"model","options":[{{"group":"magpie-execution","name":"magpie-execution","options":[{{"value":"[\\\"magpie-execution\\\",\\\"group/execution\\\"]","name":"Execution"}}]}},{{"group":"magpie-planner","name":"magpie-planner","options":[{{"value":"[\\\"magpie-planner\\\",\\\"group/planner-ok\\\"]","name":"Planner"}}]}}]}},{{"id":"reasoning_effort","options":[{{"value":"high"}},{{"value":"xhigh"}}]}}]}}}}\n' "$id" ;;
*'"method":"session/resume"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[]}}}}\n' "$id" ;;
*'"method":"session/set_config_option"'*)
  cfg=$(printf '%s' "$line" | sed 's/.*"configId":"\([^"]*\)".*/\1/')
  val=$(printf '%s' "$line" | sed -E 's/.*"value":"((\\.|[^"\\])*)".*/\1/')
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"%s","currentValue":"%s"}},{{"id":"reasoning_effort","currentValue":"high","options":[{{"value":"high"}},{{"value":"xhigh"}}]}}]}}}}\n' "$id" "$cfg" "$val" ;;
*'"method":"session/prompt"'*)
  printf '%s\n' "$line" >> '{log}'
  hangup=$(cat '{dir}/hangup' 2>/dev/null)
  if [ -n "$hangup" ]; then case "$line" in *"$hangup"*) exit 0 ;; esac; fi
  sleep "$(cat '{dir}/delay' 2>/dev/null || echo 0)"
  printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","messageId":"m1","content":{{"type":"text","text":"%s"}}}}}}}}\n' '{reply}'
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"%s"}}}}\n' "$id" "$(cat '{dir}/stop' 2>/dev/null || echo end_turn)" ;;
esac
done
"#,
                log = log.display(),
                dir = dir.display(),
                reply = reply,
            ),
        )
        .unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        path
    }

    #[test]
    fn a_goal_launch_records_the_sid_then_ends_the_turn_and_refuses_a_second_launch() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = std::env::temp_dir().join(format!("triage-dsh-launch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Act: ship it\n\nDo the work.\n").unwrap();
        let bin = fake_dsh(&dir, "done TRIAGE_GOAL_DONE");
        overlays(&dir);
        let uri = launch_goal(&db_path, &bin, &dir, &dir, &brief, "run-a", &executor(), false).unwrap();
        assert_eq!(uri, "dsh://session/sid-fake");
        let store = Store::load(&db_path).unwrap();
        let session = store.find("run-a").unwrap();
        assert_eq!(session.sid.as_deref(), Some("sid-fake"));
        assert_eq!(session.delivery, Some(Delivery::Ended));
        assert_eq!(session.stop_reason.as_deref(), Some("end_turn"));
        assert_eq!(session.route.as_deref(), Some(EXECUTION_ROUTE));
        assert_eq!(std::fs::read_to_string(dir.join("prompts.log")).unwrap().lines().count(), 1);
        assert!(launch_goal(&db_path, &bin, &dir, &dir, &brief, "run-a", &executor(), false).is_err());
    }

    #[test]
    fn a_goal_without_the_marker_runs_to_the_cap_and_publishes_what_is_left() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = std::env::temp_dir().join(format!("triage-dsh-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Act: ship it\n\nDo the work.\n").unwrap();
        let bin = fake_dsh(&dir, "still working");
        overlays(&dir);
        launch_goal(&db_path, &bin, &dir, &dir, &brief, "run-b", &executor(), false).unwrap();
        let prompts = std::fs::read_to_string(dir.join("prompts.log")).unwrap();
        assert_eq!(prompts.lines().count(), MAX_GOAL_TURNS as usize);
        assert!(prompts.lines().last().unwrap().contains("Keep going"), "no continuation prompt was sent");
        let published = reports(&crate::db::Db::open(&db_path).unwrap(), "sid-fake");
        assert!(
            published.iter().any(|card| {
                card.body.as_deref() == Some("still working\n\nStill unfinished after 5 turns.") && card.level.as_deref() == Some("warn")
            }),
            "the unfinished work was not published: {published:?}"
        );
    }

    #[test]
    fn a_failed_turn_closes_its_record_and_a_restart_posts_no_second_card() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        // Each case names the prompt text at which the fake hangs up, which fails that phase.
        for (case, plan_into, hangup) in [
            ("goal", false, "session/prompt"),
            ("planner", true, "Plan this task"),
            ("executor", true, "Carry out the approved plan"),
        ] {
            let dir = std::env::temp_dir().join(format!("triage-dsh-failed-{case}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let db_path = dir.join("triage.sqlite");
            let brief = dir.join("brief.md");
            std::fs::write(&brief, "# Act: ship it\n\nDo the work.\n").unwrap();
            let bin = fake_dsh(&dir, "Step one.\\nTRIAGE_PLAN_READY");
            overlays(&dir);
            std::fs::write(dir.join("hangup"), hangup).unwrap();
            let choices = if plan_into { both() } else { Choices { planner: None, executor: executor() } };
            launch(&db_path, &bin, &dir, &dir, &brief, "run-failed", &choices, false);
            let store = Store::load(&db_path).unwrap();
            let session = store.find("run-failed").unwrap();
            assert_eq!(session.delivery, Some(Delivery::Ended), "{case}");
            assert_eq!(session.stop_reason.as_deref(), Some("error"), "{case}");
            let db = crate::db::Db::open(&db_path).unwrap();
            assert_eq!(reports(&db, "sid-fake").len(), 1, "{case}");
            assert_eq!(recover(&db_path, std::path::Path::new("dsh"), None), Ok(0), "{case}");
            assert_eq!(reports(&db, "sid-fake").len(), 1, "{case}");
        }
    }

    fn dsh_card(dir: &std::path::Path, sid: &str) -> Card {
        Card {
            id: format!("done:{sid}:prompt"),
            kind: crate::events::Kind::Info,
            priority: 1,
            created_ms: crate::events::now_ms(),
            source: crate::events::Source {
                uri: format!("dsh://session/{sid}"),
                label: sid.to_owned(),
                cwd: dir.display().to_string(),
                ..crate::events::Source::default()
            },
            title: "Dsh prompt".to_owned(),
            star: crate::events::Star::default(),
            options: Vec::new(),
            allow_other: false,
            questions: Vec::new(),
            body: Some("Earlier report".to_owned()),
            refs: Vec::new(),
            level: Some("info".to_owned()),
            tool_call_id: None,
            record_only: false,
            gate: None,
            report_due: false,
            engine: Some("dsh".to_owned()),
            status: None,
            checks: Vec::new(),
            files: Vec::new(),
        }
    }

    // The report cards session `sid` has posted so far.
    fn reports(db: &Db, sid: &str) -> Vec<Card> {
        let prefix = format!("done:dsh:{sid}:");
        db.queue(crate::events::now_ms()).unwrap().into_iter().filter(|card| card.id.starts_with(&prefix)).collect()
    }

    // The report a run on another thread posts, once it is there.
    fn awaited_report(db: &Db, sid: &str) -> Card {
        (0..500)
            .find_map(|_| {
                std::thread::sleep(Duration::from_millis(20));
                reports(db, sid).pop()
            })
            .expect("the run posted no card")
    }

    fn dsh_launch(dir: &std::path::Path, bin: std::path::PathBuf) -> super::super::Launch {
        super::super::Launch {
            engine: super::super::Engine::Dsh,
            dsh_bin: Some(bin),
            dsh_route_dir: Some(dir.to_owned()),
            ..Default::default()
        }
    }

    #[test]
    fn a_card_dispatch_starts_dsh_at_once_and_the_run_posts_its_report() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = permission_scratch("dispatch");
        let db = Db::open(&dir.join("triage.sqlite")).unwrap();
        let bin = fake_dsh(&dir, "All done.\\nTRIAGE_GOAL_DONE");
        overlays(&dir);
        std::fs::write(dir.join("delay"), "1").unwrap();
        let card = dsh_card(&dir, "sid-old");
        db.insert_card(&card).unwrap();
        super::super::dispatch(&db, &card, super::super::Start::Goal, Task::Act, None, &dsh_launch(&dir, bin), None, true).unwrap();
        // The dispatch answered while the turn was still running, and the card left the queue.
        assert!(reports(&db, "sid-fake").is_empty(), "the dispatch waited for the run");
        let reason = db.card(&card.id).unwrap().unwrap().1.and_then(|swipe| swipe.reason).unwrap();
        assert!(reason.starts_with("launched dsh:"), "{reason}");
        let report = awaited_report(&db, "sid-fake");
        assert_eq!(report.body.as_deref(), Some("All done."));
        // The clients offer Send next prompt on engine dsh, and the turn resumes in this cwd.
        assert_eq!(report.engine.as_deref(), Some("dsh"));
        assert_eq!(report.source.uri, "dsh://session/sid-fake");
        assert_eq!(report.source.cwd, dir.display().to_string());
        assert_eq!(report.star.situation, card.title);
        assert!(!report.report_due);
    }

    #[test]
    fn a_turn_that_stops_early_posts_its_reason_as_a_warning() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = permission_scratch("refusal");
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Act: ship it\n\nDo the work.\n").unwrap();
        let bin = fake_dsh(&dir, "I cannot do that.");
        overlays(&dir);
        std::fs::write(dir.join("stop"), "refusal").unwrap();
        launch_goal(&db_path, &bin, &dir, &dir, &brief, "run-s", &executor(), false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("prompts.log")).unwrap().lines().count(), 1, "a refused goal ran on");
        let published = reports(&Db::open(&db_path).unwrap(), "sid-fake");
        assert_eq!(published.len(), 1, "{published:?}");
        assert_eq!(published[0].body.as_deref(), Some("I cannot do that.\n\nStopped with refusal."));
        assert_eq!(published[0].level.as_deref(), Some("warn"));
    }

    #[test]
    fn a_run_that_cannot_start_posts_the_error() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = permission_scratch("no-binary");
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Act: ship it\n\nDo the work.\n").unwrap();
        launch(&db_path, &dir.join("missing-dsh"), &dir, &dir, &brief, "dsh:run-x", &Choices { planner: None, executor: executor() }, false);
        let posted = Db::open(&db_path).unwrap().queue(crate::events::now_ms()).unwrap();
        assert_eq!(posted.len(), 1, "{posted:?}");
        assert_eq!(posted[0].source.uri, "triage://launch");
        assert!(posted[0].title.starts_with("Stopped with error: could not start dsh"), "{}", posted[0].title);
    }

    #[test]
    fn a_failed_resume_posts_the_error_and_leaves_the_record_interrupted() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = permission_scratch("failed-resume");
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Act: ship it\n\nDo the work.\n").unwrap();
        let mut store = Store::load(&db_path).unwrap();
        {
            let session = store.entry("run-dead");
            session.sid = Some("sid-1".to_owned());
            session.cwd = dir.display().to_string();
            session.brief = Some(brief.display().to_string());
            session.read_only = false;
            session.choices = Some(Choices { planner: None, executor: executor() });
            session.resumes = 1;
            session.delivery = Some(Delivery::Interrupted);
        }
        store.save(&db_path).unwrap();
        resume_run(&db_path, &dir.join("missing-dsh"), &dir, store.find("run-dead").unwrap());
        let posted = Db::open(&db_path).unwrap().queue(crate::events::now_ms()).unwrap();
        assert!(posted.iter().any(|card| card.title.starts_with("Stopped with error: could not start dsh")), "{posted:?}");
        let session = Store::load(&db_path).unwrap().find("run-dead").unwrap().clone();
        assert_eq!(session.delivery, Some(Delivery::Interrupted), "the failed resume closed the record");
        assert_eq!(session.resumes, 1);
    }

    #[test]
    fn a_next_prompt_resumes_the_session_and_sends_the_text_once() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = std::env::temp_dir().join(format!("triage-dsh-next-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("triage.sqlite")).unwrap();
        let bin = fake_dsh(&dir, "ok");
        overlays(&dir);
        std::fs::write(dir.join("delay"), "1").unwrap();
        let card = dsh_card(&dir, "sid-next");
        db.insert_card(&card).unwrap();
        super::super::next_prompt(&db, &card, &dsh_launch(&dir, bin), "Keep both lines.").unwrap();
        // The card resolved while the turn was still running.
        assert!(reports(&db, "sid-next").is_empty(), "the next prompt waited for the turn");
        let reason = db.card(&card.id).unwrap().unwrap().1.and_then(|swipe| swipe.reason);
        assert_eq!(reason.as_deref(), Some("prompted dsh:sid-next"));
        let reply = awaited_report(&db, "sid-next");
        assert_eq!(reply.body.as_deref(), Some("ok"));
        // The card it answers owes no report. The answer is a plain reply.
        assert_eq!(reply.status, Some(crate::events::CardStatus::Reply));
        assert_eq!(reply.engine.as_deref(), Some("dsh"));
        assert_eq!(reply.source.cwd, dir.display().to_string());
        let logged = std::fs::read_to_string(dir.join("prompts.log")).unwrap();
        assert_eq!(logged.lines().count(), 1, "the text is sent once");
        assert!(logged.contains("Keep both lines."), "the exact text reaches the session");
    }
    // A fake dsh that announces a write tool and then asks to run it. It logs the permission
    // answer it receives. `announced` adds the tool call the request names.
    fn fake_dsh_asking(dir: &std::path::Path, announced: bool) -> std::path::PathBuf {
        let path = dir.join("fake-dsh");
        let answers = dir.join("answers.log");
        let tool_call = if announced {
            r#"printf '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"write","rawInput":{"path":"sentinel.txt"}}}}\n'"#
        } else {
            ""
        };
        std::fs::write(
            &path,
            format!(
                r#"#!/bin/sh
while read -r line; do
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
case "$line" in
*'"method":"initialize"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id" ;;
*'"method":"session/resume"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[]}}}}\n' "$id" ;;
*'"method":"session/prompt"'*)
  {tool_call}
  printf '{{"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{{"sessionId":"sid-perm","toolCall":{{"toolCallId":"t1"}},"options":[{{"optionId":"allow-once","name":"Allow once","kind":"allow_once"}},{{"optionId":"reject-once","name":"Reject","kind":"reject_once"}}]}}}}\n'
  read -r answer
  printf '%s\n' "$answer" >> '{answers}'
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
esac
done"#,
                answers = answers.display(),
                tool_call = tool_call,
            ),
        )
        .unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        path
    }

    // Answer the permission card the way a client does, once it appears, and record `option`.
    fn answer_when_shown(db_path: std::path::PathBuf, option: usize) {
        std::thread::spawn(move || {
            let db = Db::open(&db_path).unwrap();
            for _ in 0..250 {
                let shown = db.queue(crate::events::now_ms()).unwrap_or_default();
                if let Some(card) = shown.iter().find(|card| card.id.starts_with("dsh-permission:")) {
                    db.swipe(&crate::events::Swipe {
                        card: card.id.clone(),
                        action: "done".to_owned(),
                        option: Some(option),
                        text: None,
                        note: None,
                        draft: None,
                        until_ms: None,
                        reason: None,
                        at_ms: crate::events::now_ms(),
                    })
                    .unwrap();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        });
    }

    fn permission_scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("triage-dsh-perm-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_permission_card_answer_grants_only_the_one_shot_allow() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = permission_scratch("grant");
        let db_path = dir.join("triage.sqlite");
        let db = Db::open(&db_path).unwrap();
        let bin = fake_dsh_asking(&dir, true);
        overlays(&dir);
        let card = dsh_card(&dir, "sid-perm");
        db.insert_card(&card).unwrap();
        answer_when_shown(db_path.clone(), 0);
        assert!(prompt(&db, &card, "sid-perm", &bin, &dir, &dir, "write it"));
        let answer = std::fs::read_to_string(dir.join("answers.log")).unwrap();
        assert!(answer.contains("allow-once"), "no grant was sent: {answer}");
    }

    #[test]
    fn a_permission_card_answer_that_rejects_sends_a_rejection() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = permission_scratch("reject");
        let db_path = dir.join("triage.sqlite");
        let db = Db::open(&db_path).unwrap();
        let bin = fake_dsh_asking(&dir, true);
        overlays(&dir);
        let card = dsh_card(&dir, "sid-perm");
        db.insert_card(&card).unwrap();
        answer_when_shown(db_path.clone(), 1);
        assert!(prompt(&db, &card, "sid-perm", &bin, &dir, &dir, "write it"));
        let answer = std::fs::read_to_string(dir.join("answers.log")).unwrap();
        assert!(answer.contains("reject-once"), "no rejection was sent: {answer}");
    }

    #[test]
    fn a_permission_for_an_unknown_tool_is_refused_without_a_card() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = permission_scratch("unknown");
        let db_path = dir.join("triage.sqlite");
        let db = Db::open(&db_path).unwrap();
        let bin = fake_dsh_asking(&dir, false);
        overlays(&dir);
        let card = dsh_card(&dir, "sid-perm");
        db.insert_card(&card).unwrap();
        assert!(prompt(&db, &card, "sid-perm", &bin, &dir, &dir, "write it"));
        let answer = std::fs::read_to_string(dir.join("answers.log")).unwrap();
        assert!(answer.contains("reject-once"), "no rejection was sent: {answer}");
        let shown = db.queue(crate::events::now_ms()).unwrap();
        assert!(!shown.iter().any(|card| card.id.starts_with("dsh-permission:")), "a card was shown for an unknown tool");
    }
}