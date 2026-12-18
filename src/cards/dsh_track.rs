//! Triage's dsh sessions. One `dsh --profile acp` child runs per active phase, directly in the
//! card's cwd, and the durable record next to the database decides what a restart may repeat.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Task;
use crate::db::Db;
use crate::events::Card;
use std::time::{Duration, Instant};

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
    /// The local adapter route the phase pins. Its row carries the phase's group and wire API.
    pub fn route(self) -> &'static str {
        match self {
            Self::Planner => PLANNER_ROUTE,
            Self::Executor => EXECUTION_ROUTE,
        }
    }
    /// The reasoning effort the phase pins, refused before inference when unsupported.
    pub fn effort(self) -> &'static str {
        match self {
            Self::Planner => PLANNER_EFFORT,
            Self::Executor => EXECUTION_EFFORT,
        }
    }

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

/// The route the planner phase pins, as a client may name it.
pub const PLANNER_ROUTE: &str = "magpie-planner";

/// The route the executor phase pins, as a client may name it.
pub const EXECUTION_ROUTE: &str = "magpie-execution";

/// The effort the planner phase pins.
pub const PLANNER_EFFORT: &str = "xhigh";

/// The effort the executor phase pins.
pub const EXECUTION_EFFORT: &str = "high";

/// The route overlay a phase starts with, read from the directory `--dsh-route-dir` names. Each
/// phase pins its own group, so the planner and the executor never share one overlay.
fn route_patch(route_dir: &std::path::Path, phase: Phase) -> std::path::PathBuf {
    let file = match phase {
        Phase::Planner => "planner.patch.yml",
        Phase::Executor => "execution.patch.yml",
    };
    route_dir.join(file)
}

/// Validate the selectors a dsh launch names. dsh pins its own routes and efforts. A client may
/// name the route of the phase it starts and no other. A vendor model, a swapped group, or an
/// effort the phase does not use is refused before any child starts.
pub fn validate(
    mode: &str,
    model: Option<&str>,
    thinking: Option<&str>,
    executor: Option<&str>,
    executor_thinking: Option<&str>,
) -> Result<(), String> {
    fn named(value: Option<&str>) -> Option<&str> {
        value.map(str::trim).filter(|value| !value.is_empty())
    }
    let model = named(model);
    let thinking = named(thinking);
    let executor = named(executor);
    let executor_thinking = named(executor_thinking);
    if let Some(model) = model
        && model != PLANNER_ROUTE
        && model != EXECUTION_ROUTE
    {
        return Err(format!("dsh has no model {model}"));
    }
    if let Some(executor) = executor && executor != EXECUTION_ROUTE {
        return Err(format!("dsh has no execution model {executor}"));
    }
    match mode {
        "goal" => {
            if let Some(model) = model && model != EXECUTION_ROUTE {
                return Err(format!("dsh goal runs {EXECUTION_ROUTE}, not {model}"));
            }
            if let Some(thinking) = thinking && thinking != EXECUTION_EFFORT {
                return Err(format!("dsh goal runs at {EXECUTION_EFFORT}, not {thinking}"));
            }
        }
        "plan-into" => {
            if let Some(model) = model && model != PLANNER_ROUTE {
                return Err(format!("dsh plans with {PLANNER_ROUTE}, not {model}"));
            }
            if let Some(thinking) = thinking && thinking != PLANNER_EFFORT {
                return Err(format!("dsh plans at {PLANNER_EFFORT}, not {thinking}"));
            }
            if let Some(effort) = executor_thinking && effort != EXECUTION_EFFORT {
                return Err(format!("dsh executes at {EXECUTION_EFFORT}, not {effort}"));
            }
        }
        other => return Err(format!("dsh has no {other} start")),
    }
    Ok(())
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
                recommended: *kind == "allow_once",
            })
            .collect(),
        answerable: true,
        allow_other: false,
        questions: Vec::new(),
        body: Some(permission.scope.clone()),
        refs: Vec::new(),
        level: Some("warning".to_owned()),
        tool_call_id: None,
        record_only: false,
        report_due: false,
        // The card names no engine. The clients then offer no next prompt to a session that is mid-turn.
        engine: None,
        status: None,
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
    /// nothing repeats it. Only an explicit resume on the named SID may continue the work.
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
}

impl Session {
    /// The card source URI for a run's child.
    pub fn uri(sid: &str) -> String {
        format!("dsh://session/{sid}")
    }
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

    /// Mark every run a restart left in `Sent` as interrupted. Nothing is sent again. One daemon
    /// owns a database, so a `Sent` record at startup belongs to a turn that will never finish.
    pub fn recover(&mut self) -> usize {
        let mut marked = 0;
        for session in &mut self.sessions {
            if session.delivery == Some(Delivery::Sent) {
                session.delivery = Some(Delivery::Interrupted);
                session.stop_reason = Some("interrupted".to_owned());
                marked += 1;
            }
        }
        marked
    }
}

/// Recover the dsh record after a restart. A run left in `Sent` is marked interrupted, and the
/// count returned is how many were. Each one posts a card that keeps the cut turn in the inbox.
/// A missing record is a first run and marks nothing.
pub fn recover(db_path: &std::path::Path) -> Result<usize, String> {
    let mut store = Store::load(db_path)?;
    let cut: Vec<Session> = store
        .sessions
        .iter()
        .filter(|session| session.delivery == Some(Delivery::Sent))
        .cloned()
        .collect();
    let marked = store.recover();
    if marked > 0 {
        store.save(db_path)?;
    }
    for session in &cut {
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
    Ok(marked)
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
    fn an_unfinished_or_empty_plan_is_refused() {
        assert_eq!(plan_from_planner("Step one."), None);
        assert_eq!(plan_from_planner("TRIAGE_PLAN_READY"), None);
        assert_eq!(plan_from_planner("\n\nTRIAGE_PLAN_READY"), None);
        assert_eq!(plan_from_planner("Step one.\nTRIAGE_PLAN_READY later"), None);
    }

    #[test]
    fn a_dsh_launch_may_name_only_its_phase_route_and_effort() {
        assert!(validate("goal", Some(EXECUTION_ROUTE), Some(EXECUTION_EFFORT), None, None).is_ok());
        assert!(validate("plan-into", Some(PLANNER_ROUTE), Some(PLANNER_EFFORT), Some(EXECUTION_ROUTE), Some(EXECUTION_EFFORT)).is_ok());
        assert!(validate("goal", Some("deepseek-v4-flash"), None, None, None).is_err());
        assert!(validate("goal", Some(PLANNER_ROUTE), None, None, None).is_err());
        assert!(validate("plan-into", Some(EXECUTION_ROUTE), None, None, None).is_err());
        assert!(validate("goal", None, Some("xhigh"), None, None).is_err());
        assert!(validate("plan-into", None, None, Some(PLANNER_ROUTE), None).is_err());
        assert!(validate("plan", None, None, None, None).is_err());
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
    fn phases_pin_their_route_effort_and_permission_mode() {
        assert_eq!(Phase::Planner.route(), "magpie-planner");
        assert_eq!(Phase::Planner.effort(), "xhigh");
        assert_eq!(Phase::Planner.permission_mode(Task::Act), "read-only");
        assert_eq!(Phase::Executor.route(), "magpie-execution");
        assert_eq!(Phase::Executor.effort(), "high");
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
    fn a_restart_marks_a_sent_run_interrupted_and_never_marks_an_ended_one() {
        let dir = std::env::temp_dir().join(format!("triage-dsh-recover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("triage.sqlite");
        let mut store = Store::load(&db_path).unwrap();
        store.entry("cut-off").delivery = Some(Delivery::Sent);
        store.entry("finished").delivery = Some(Delivery::Ended);
        store.save(&db_path).unwrap();
        assert_eq!(recover(&db_path).unwrap(), 1);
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
        assert_eq!(recover(&db_path).unwrap(), 0);
    }
}

/// The `model` select option whose value names `route`, found by matching the route against each
/// option's value or display name. Dsh encodes the provider/model pair opaquely. The adapter route
/// id is what a caller can name, and the option's own value is what it must send back.
fn model_value(config_options: &Value, route: &str) -> Option<String> {
    // dsh lists each provider as a group that holds its models. The route names the group.
    let model = config_options.as_array()?.iter().find(|option| option["id"] == "model")?;
    model["options"].as_array()?.iter().find_map(|group| {
        let group_name = group["group"].as_str().unwrap_or_default();
        group["options"].as_array()?.iter().find_map(|option| {
            let value = option["value"].as_str()?;
            (group_name == route).then(|| value.to_owned())
        })
    })
}

/// The `currentValue` of the config entry named `id` in dsh's `configOptions` array.
fn config_value(config_options: &Value, id: &str) -> Option<String> {
    let entry = config_options.as_array()?.iter().find(|option| option["id"] == id)?;
    Some(entry["currentValue"].as_str().unwrap_or_default().to_owned())
}

/// Pin the phase's route and effort, then read each back before any prompt. A route or effort dsh
/// does not offer is refused here, which stops the launch before inference.
pub fn configure(child: &crate::dsh::DshChild, session: &str, phase: Phase, config_options: &Value) -> Result<(), String> {
    let route = model_value(config_options, phase.route())
        .ok_or_else(|| format!("dsh offers no route {}", phase.route()))?;
    for (id, value) in [("model", route.as_str()), ("reasoning_effort", phase.effort())] {
        let reply = child.call(
            "session/set_config_option",
            serde_json::json!({"sessionId": session, "configId": id, "value": value}),
        )?;
        let current = config_value(&reply["configOptions"], id).unwrap_or_default();
        if current != value {
            return Err(format!("dsh did not take {id}={value}, it reports {current:?}"));
        }
    }
    Ok(())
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
/// from writing, which an Investigate task asks for.
fn launch_goal(
    db_path: &std::path::Path,
    dsh_bin: &std::path::Path,
    route_dir: &std::path::Path,
    cwd: &std::path::Path,
    brief: &std::path::Path,
    run: &str,
    read_only: bool,
) -> Result<String, String> {
    let mut store = Store::load(db_path)?;
    if store.find(run).is_some_and(|session| session.sid.is_some()) {
        return Err(format!("run {run} already has a session"));
    }
    let mode = Phase::Executor.permission_mode(if read_only { Task::Investigate } else { Task::Act });
    let env = [("DSH_PERMISSION_MODE".to_owned(), mode.to_owned())];
    let overlay = route_patch(route_dir, Phase::Executor);
    let child = crate::dsh::spawn(dsh_bin, cwd, std::slice::from_ref(&overlay), &env)?;
    let started = (|| -> Result<String, String> {
        let initialized = child.call("initialize", serde_json::json!({"protocolVersion": crate::dsh::PROTOCOL_VERSION}))?;
        if initialized["protocolVersion"] != crate::dsh::PROTOCOL_VERSION {
            return Err("dsh speaks another ACP version".to_owned());
        }
        let created = child.call(
            "session/new",
            serde_json::json!({"cwd": cwd.display().to_string(), "mcpServers": []}),
        )?;
        let sid = created["sessionId"].as_str().ok_or("session/new gave no sessionId")?.to_owned();
        configure(&child, &sid, Phase::Executor, &created["configOptions"])?;
        let session = store.entry(run);
        session.phase = Some(Phase::Executor);
        session.sid = Some(sid.clone());
        session.cwd = cwd.display().to_string();
        session.brief = Some(brief.display().to_string());
        session.route = Some(Phase::Executor.route().to_owned());
        session.effort = Some(Phase::Executor.effort().to_owned());
        session.turn = 0;
        store.save(db_path)?;
        let mut text = first_prompt(brief)?;
        for turns in 1..=MAX_GOAL_TURNS {
            if let Some(session) = store.sessions.iter_mut().find(|known| known.run == run) {
                session.turn = turns;
                session.delivery = Some(Delivery::Attempted);
            }
            store.save(db_path)?;
            if let Some(session) = store.sessions.iter_mut().find(|known| known.run == run) {
                session.delivery = Some(Delivery::Sent);
            }
            store.save(db_path)?;
            let db = crate::db::Db::open(db_path).ok();
            let turn = prompt_with_permissions(&child, db.as_ref(), &sid, &text)?;
            if let Some(session) = store.sessions.iter_mut().find(|known| known.run == run) {
                session.delivery = Some(Delivery::Ended);
                session.stop_reason = Some(turn.stop_reason.clone());
            }
            store.save(db_path)?;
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
) -> Result<(), String> {
    let mode = Phase::Executor.permission_mode(Task::Act);
    let env = [("DSH_PERMISSION_MODE".to_owned(), mode.to_owned())];
    let overlay = route_patch(route_dir, Phase::Executor);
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
    publish(db, Some(sid), cwd, card.star.clone(), reply, false, owed, stopped.as_deref());
    sent.map(|_| ())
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
) {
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
    if let Err(error) = db.insert_card(&card) {
        eprintln!("triage: dsh: could not post {}: {error}", card.id);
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
        Ok(db) => publish(&db, sid, cwd, super::trail(&db, run, 0).0, reply, investigation, true, stopped),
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
        if let Err(error) = store.save(db_path) {
            eprintln!("triage: dsh: could not record the failed turn of {run}: {error}");
        }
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
    plan_into: bool,
    read_only: bool,
) {
    let outcome = if plan_into {
        launch_plan_into(db_path, dsh_bin, route_dir, cwd, brief, run, read_only)
    } else {
        launch_goal(db_path, dsh_bin, route_dir, cwd, brief, run, read_only)
    };
    if let Err(error) = outcome {
        // The record names the session the failed phase reached, which a next prompt can resume.
        let sid = Store::load(db_path)
            .ok()
            .and_then(|store| store.find(run).and_then(|session| session.sid.clone()));
        publish_run(db_path, run, sid.as_deref(), cwd, "", read_only, Some(&format!("Stopped with error: {error}")));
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
fn launch_plan_into(
    db_path: &std::path::Path,
    dsh_bin: &std::path::Path,
    route_dir: &std::path::Path,
    cwd: &std::path::Path,
    brief: &std::path::Path,
    run: &str,
    read_only: bool,
) -> Result<String, String> {
    let mut store = Store::load(db_path)?;
    if store.find(run).is_some_and(|session| session.sid.is_some()) {
        return Err(format!("run {run} already has a session"));
    }
    let plan = run_planner(db_path, &mut store, dsh_bin, route_dir, cwd, brief, run)?;
    run_executor(db_path, &mut store, dsh_bin, route_dir, cwd, brief, run, &plan, read_only)
}

/// Run the planner phase and save its plan. A reply that does not end with the marker is refused,
/// and so is any stop reason other than `end_turn`.
fn run_planner(
    db_path: &std::path::Path,
    store: &mut Store,
    dsh_bin: &std::path::Path,
    route_dir: &std::path::Path,
    cwd: &std::path::Path,
    brief: &std::path::Path,
    run: &str,
) -> Result<String, String> {
    let mode = Phase::Planner.permission_mode(Task::Investigate);
    let env = [("DSH_PERMISSION_MODE".to_owned(), mode.to_owned())];
    let overlay = route_patch(route_dir, Phase::Planner);
    let child = crate::dsh::spawn(dsh_bin, cwd, std::slice::from_ref(&overlay), &env)?;
    let outcome = (|| -> Result<String, String> {
        let initialized = child.call("initialize", serde_json::json!({"protocolVersion": crate::dsh::PROTOCOL_VERSION}))?;
        if initialized["protocolVersion"] != crate::dsh::PROTOCOL_VERSION {
            return Err("dsh speaks another ACP version".to_owned());
        }
        let created = child.call(
            "session/new",
            serde_json::json!({"cwd": cwd.display().to_string(), "mcpServers": []}),
        )?;
        let sid = created["sessionId"].as_str().ok_or("session/new gave no sessionId")?.to_owned();
        configure(&child, &sid, Phase::Planner, &created["configOptions"])?;
        let text = planner_prompt(brief)?;
        let session = store.entry(run);
        session.phase = Some(Phase::Planner);
        session.sid = Some(sid.clone());
        session.planner_sid = Some(sid.clone());
        session.cwd = cwd.display().to_string();
        session.brief = Some(brief.display().to_string());
        session.route = Some(Phase::Planner.route().to_owned());
        session.effort = Some(Phase::Planner.effort().to_owned());
        session.turn = 1;
        session.delivery = Some(Delivery::Sent);
        store.save(db_path)?;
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
        store.save(db_path)?;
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
/// reached `Sent` refuses a second write, so a restart never runs the plan twice.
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
    read_only: bool,
) -> Result<String, String> {
    // The executor SID and the Sent state are saved in one write. A SID on the record means a
    // prompt may already have reached the executor. Such a run never starts a second one.
    if store.find(run).is_some_and(|session| session.executor_sid.is_some()) {
        return Err(format!("run {run} already handed its plan to an executor"));
    }
    let mode = Phase::Executor.permission_mode(if read_only { Task::Investigate } else { Task::Act });
    let env = [("DSH_PERMISSION_MODE".to_owned(), mode.to_owned())];
    let overlay = route_patch(route_dir, Phase::Executor);
    let child = crate::dsh::spawn(dsh_bin, cwd, std::slice::from_ref(&overlay), &env)?;
    let outcome = (|| -> Result<String, String> {
        let initialized = child.call("initialize", serde_json::json!({"protocolVersion": crate::dsh::PROTOCOL_VERSION}))?;
        if initialized["protocolVersion"] != crate::dsh::PROTOCOL_VERSION {
            return Err("dsh speaks another ACP version".to_owned());
        }
        let created = child.call(
            "session/new",
            serde_json::json!({"cwd": cwd.display().to_string(), "mcpServers": []}),
        )?;
        let sid = created["sessionId"].as_str().ok_or("session/new gave no sessionId")?.to_owned();
        configure(&child, &sid, Phase::Executor, &created["configOptions"])?;
        let text = executor_prompt(brief, plan)?;
        let session = store.entry(run);
        session.phase = Some(Phase::Executor);
        session.sid = Some(sid.clone());
        session.executor_sid = Some(sid.clone());
        session.route = Some(Phase::Executor.route().to_owned());
        session.effort = Some(Phase::Executor.effort().to_owned());
        session.turn = session.turn.saturating_add(1);
        session.delivery = Some(Delivery::Sent);
        store.save(db_path)?;
        let db = crate::db::Db::open(db_path).ok();
        let turn = prompt_with_permissions(&child, db.as_ref(), &sid, &text)?;
        let session = store.entry(run);
        session.delivery = Some(Delivery::Ended);
        session.stop_reason = Some(turn.stop_reason.clone());
        store.save(db_path)?;
        publish_run(db_path, run, Some(&sid), cwd, turn.final_text(), read_only, early_stop(&turn).as_deref());
        Ok(Session::uri(&sid))
    })();
    child.shutdown();
    if outcome.is_err() {
        end_failed_turn(store, db_path, run);
    }
    outcome
}

/// Write the two route overlays a phase reads. The fake children ignore their contents. The
/// test checks only that each phase reaches its own file.
#[cfg(all(test, unix))]
fn overlays(dir: &std::path::Path) {
    std::fs::write(dir.join("planner.patch.yml"), "# planner overlay\n").unwrap();
    std::fs::write(dir.join("execution.patch.yml"), "# execution overlay\n").unwrap();
}

#[cfg(all(test, unix))]
mod configure_tests {
    use super::*;
    use crate::dsh;
    use serde_json::json;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("triage-dsh-configure-{name}-{}", std::process::id()));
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
val=$(printf '%s' "$line" | sed 's/.*"value":"\([^"]*\)".*/\1/')
printf '%s\n' "$cfg" >> '{}'
printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"%s","currentValue":"%s"}}]}}}}\n' "$id" "$cfg" "{reply}"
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

    // dsh sends an array of entries keyed by id. The model entry lists each provider as a group
    // of its models.
    fn options() -> Value {
        json!([
            {"id": "model", "options": [
                {"group": "magpie-execution", "name": "magpie-execution", "options": [{"value": "magpie-execution", "name": "Execution"}]},
                {"group": "magpie-planner", "name": "magpie-planner", "options": [{"value": "magpie-planner", "name": "Planner"}]},
            ]},
            {"id": "reasoning_effort", "options": [{"value": "high"}, {"value": "xhigh"}]},
        ])
    }

    #[test]
    fn configure_pins_model_then_effort() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("order");
        let bin = fake_child(&dir, "$val");
        let child = dsh::spawn(&bin, &dir, &[], &[]).unwrap();
        configure(&child, "sid", Phase::Planner, &options()).unwrap();
        let log = std::fs::read_to_string(dir.join("config.log")).unwrap();
        assert_eq!(log.lines().collect::<Vec<_>>(), vec!["model", "reasoning_effort"]);
        child.shutdown();
    }

    #[test]
    fn configure_refuses_a_read_back_that_differs() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("mismatch");
        let bin = fake_child(&dir, "something-else");
        let child = dsh::spawn(&bin, &dir, &[], &[]).unwrap();
        let error = configure(&child, "sid", Phase::Executor, &options()).unwrap_err();
        assert!(error.contains("did not take model"), "{error}");
        child.shutdown();
    }

    #[test]
    fn configure_refuses_a_missing_route_before_any_request() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("missing");
        let bin = fake_child(&dir, "$val");
        let child = dsh::spawn(&bin, &dir, &[], &[]).unwrap();
        let error = configure(&child, "sid", Phase::Planner, &json!([])).unwrap_err();
        assert!(error.contains("no route magpie-planner"), "{error}");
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
*'"method":"session/new"'*)
  count=$(cat "$count_file" 2>/dev/null || echo 0); count=$((count + 1)); printf '%s' "$count" > "$count_file"
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sid-%s","configOptions":[{{"id":"model","options":[{{"group":"magpie-execution","name":"magpie-execution","options":[{{"value":"magpie-execution","name":"magpie-execution"}}]}},{{"group":"magpie-planner","name":"magpie-planner","options":[{{"value":"magpie-planner","name":"magpie-planner"}}]}}]}}]}}}}\n' "$id" "$count" ;;
*'"method":"session/set_config_option"'*)
  cfg=$(printf '%s' "$line" | sed 's/.*"configId":"\([^"]*\)".*/\1/')
  val=$(printf '%s' "$line" | sed 's/.*"value":"\([^"]*\)".*/\1/')
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"%s","currentValue":"%s"}}]}}}}\n' "$id" "$cfg" "$val" ;;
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
        let uri = launch_plan_into(&db_path, &bin, &dir, &dir, &brief, "run-p", false).unwrap();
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
    fn a_planner_reply_without_the_marker_hands_off_nothing() {
        let _serial = crate::dsh::TEST_SPAWN.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = scratch("no-marker");
        let db_path = dir.join("triage.sqlite");
        let brief = dir.join("brief.md");
        std::fs::write(&brief, "# Fix: parser\n\nFix the parser.\n").unwrap();
        let bin = fake_dsh(&dir, "Step one only.");
        overlays(&dir);
        let error = launch_plan_into(&db_path, &bin, &dir, &dir, &brief, "run-m", false).unwrap_err();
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
*'"method":"session/new"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sid-p","configOptions":[{{"id":"model","options":[{{"group":"magpie-execution","name":"magpie-execution","options":[{{"value":"magpie-execution","name":"magpie-execution"}}]}},{{"group":"magpie-planner","name":"magpie-planner","options":[{{"value":"magpie-planner","name":"magpie-planner"}}]}}]}}]}}}}\n' "$id" ;;
*'"method":"session/set_config_option"'*)
  cfg=$(printf '%s' "$line" | sed 's/.*"configId":"\([^"]*\)".*/\1/')
  val=$(printf '%s' "$line" | sed 's/.*"value":"\([^"]*\)".*/\1/')
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"%s","currentValue":"%s"}}]}}}}\n' "$id" "$cfg" "$val" ;;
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
        launch_plan_into(&db_path, &path, &dir, &dir, &brief, "run-env", false).unwrap();
        // An Investigate task keeps the executor read-only too.
        launch_plan_into(&db_path, &path, &dir, &dir, &brief, "run-env-investigate", true).unwrap();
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
        launch_plan_into(&db_path, &bin, &dir, &dir, &brief, "run-r", false).unwrap();
        let first = std::fs::read_to_string(dir.join("prompts.log")).unwrap();
        // A crash after the executor's Sent save leaves the record ahead of any second write.
        let mut store = Store::load(&db_path).unwrap();
        let session = store.entry("run-r");
        session.delivery = Some(Delivery::Sent);
        store.save(&db_path).unwrap();
        let error = launch_plan_into(&db_path, &bin, &dir, &dir, &brief, "run-r", false).unwrap_err();
        assert!(error.contains("already"), "{error}");
        let after = std::fs::read_to_string(dir.join("prompts.log")).unwrap();
        assert_eq!(first, after, "a restart re-sent a prompt");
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
*'"method":"session/new"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sid-fake","configOptions":[{{"id":"model","options":[{{"group":"magpie-execution","name":"magpie-execution","options":[{{"value":"magpie-execution","name":"magpie-execution"}}]}},{{"group":"magpie-planner","name":"magpie-planner","options":[{{"value":"magpie-planner","name":"magpie-planner"}}]}}]}}]}}}}\n' "$id" ;;
*'"method":"session/resume"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[]}}}}\n' "$id" ;;
*'"method":"session/set_config_option"'*)
  cfg=$(printf '%s' "$line" | sed 's/.*"configId":"\([^"]*\)".*/\1/')
  val=$(printf '%s' "$line" | sed 's/.*"value":"\([^"]*\)".*/\1/')
  printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"%s","currentValue":"%s"}}]}}}}\n' "$id" "$cfg" "$val" ;;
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
        let uri = launch_goal(&db_path, &bin, &dir, &dir, &brief, "run-a", false).unwrap();
        assert_eq!(uri, "dsh://session/sid-fake");
        let store = Store::load(&db_path).unwrap();
        let session = store.find("run-a").unwrap();
        assert_eq!(session.sid.as_deref(), Some("sid-fake"));
        assert_eq!(session.delivery, Some(Delivery::Ended));
        assert_eq!(session.stop_reason.as_deref(), Some("end_turn"));
        assert_eq!(session.route.as_deref(), Some("magpie-execution"));
        assert_eq!(std::fs::read_to_string(dir.join("prompts.log")).unwrap().lines().count(), 1);
        assert!(launch_goal(&db_path, &bin, &dir, &dir, &brief, "run-a", false).is_err());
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
        launch_goal(&db_path, &bin, &dir, &dir, &brief, "run-b", false).unwrap();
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
            launch(&db_path, &bin, &dir, &dir, &brief, "run-failed", plan_into, false);
            let store = Store::load(&db_path).unwrap();
            let session = store.find("run-failed").unwrap();
            assert_eq!(session.delivery, Some(Delivery::Ended), "{case}");
            assert_eq!(session.stop_reason.as_deref(), Some("error"), "{case}");
            let db = crate::db::Db::open(&db_path).unwrap();
            assert_eq!(reports(&db, "sid-fake").len(), 1, "{case}");
            assert_eq!(recover(&db_path), Ok(0), "{case}");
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
            answerable: true,
            allow_other: false,
            questions: Vec::new(),
            body: Some("Earlier report".to_owned()),
            refs: Vec::new(),
            level: Some("info".to_owned()),
            tool_call_id: None,
            record_only: false,
            report_due: false,
            engine: Some("dsh".to_owned()),
            status: None,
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
        launch_goal(&db_path, &bin, &dir, &dir, &brief, "run-s", false).unwrap();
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
        launch(&db_path, &dir.join("missing-dsh"), &dir, &dir, &brief, "dsh:run-x", false, false);
        let posted = Db::open(&db_path).unwrap().queue(crate::events::now_ms()).unwrap();
        assert_eq!(posted.len(), 1, "{posted:?}");
        assert_eq!(posted[0].source.uri, "triage://launch");
        assert!(posted[0].title.starts_with("Stopped with error: could not start dsh"), "{}", posted[0].title);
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
        prompt(&db, &card, "sid-perm", &bin, &dir, &dir, "write it").unwrap();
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
        prompt(&db, &card, "sid-perm", &bin, &dir, &dir, "write it").unwrap();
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
        prompt(&db, &card, "sid-perm", &bin, &dir, &dir, "write it").unwrap();
        let answer = std::fs::read_to_string(dir.join("answers.log")).unwrap();
        assert!(answer.contains("reject-once"), "no rejection was sent: {answer}");
        let shown = db.queue(crate::events::now_ms()).unwrap();
        assert!(!shown.iter().any(|card| card.id.starts_with("dsh-permission:")), "a card was shown for an unknown tool");
    }
}