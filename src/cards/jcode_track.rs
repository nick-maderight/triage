//! Triage's jcode sessions. jcode's daemon runs each session and triage drives it over the
//! v1 harness API. The tracker starts sessions and settles their turns into cards. It also
//! recovers a cut turn, answers Close, Request final report and Open in CLI, and keeps what
//! the poll needs in `jcode-sessions.json` beside the database.

use super::{
    DEFAULT_SESSION, Launch, Start, TickReport, brief_heading, brief_opening, dispatch_prompt,
    finish_cards, ompsdk_track, queued_for_answer, record_swipe, reply_turn, report_request,
    shell_quote, trail, turn_card, workdir,
};
use crate::db::Db;
use crate::events::{self, Card, Source};
use crate::jcode::{self, Client, Route};
use crate::tmux;
use crate::uploads::Upload;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Continuation prompts a reply without a status line earns before triage reports it anyway.
const MAX_CONTINUES: u32 = 5;
/// Revives a session gets after a cut before triage reports it.
const MAX_CUTS: u32 = 5;
/// First and longest wait before a cut session's next revive, in ms.
const CUT_WAIT_MS: (i64, i64) = (60_000, 1_800_000);
/// How long a jcode catalog stays cached.
const CATALOG_TTL_MS: i64 = 60_000;
/// How long Close waits for a canceled turn to stop.
const RELEASE_WAIT: Duration = Duration::from_secs(5);
/// How often Close checks whether the canceled turn stopped.
const RELEASE_POLL: Duration = Duration::from_millis(100);
/// The prompt that resumes a session cut mid-turn.
const CUT_PROMPT: &str = "Continue where you stopped.";

/// Where a tracked session stands in its turn.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    /// A prompt was persisted and its acceptance is not yet certain.
    #[default]
    Sending,
    /// The prompt is accepted and its turn runs.
    Running,
    /// The turn's card is published and the session waits for a follow-up.
    Reported,
    /// The turn stopped, by the user or after the revive limit, and its card is published.
    Stopped,
    /// Close or Open in CLI released the session. The poll never revives it.
    Released,
}

/// One tracked jcode session, as `jcode-sessions.json` keeps it. The file brings a session
/// back after triage or the daemon restarts.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Entry {
    sid: String,
    cwd: String,
    /// The brief the session works on.
    brief: String,
    title: String,
    /// The full model selector, reapplied on every turn because a restart loses the route.
    model: Option<String>,
    effort: Option<String>,
    /// A monotonic count of dispatched turns, which keys their cards.
    turn: u64,
    phase: Phase,
    /// The prompt of the current turn, kept for repeating an uncertain send.
    prompt: String,
    /// Whether the current prompt carried an image, which a repeat cannot resend.
    has_images: bool,
    /// User messages in the history when the current prompt went out.
    prompts: usize,
    /// Continuation prompts sent for this turn.
    continues: u32,
    /// Revives in a row.
    cuts: u32,
    /// Earliest time of the next revive.
    revived_ms: i64,
    /// Whether the session was created read-only for an investigation.
    read_only: bool,
    /// What the session's turn is for. A planner hands its plan to a new executor session.
    stage: Stage,
    /// The executor's model and effort, for a planner that hands off.
    executor: Option<String>,
    executor_effort: Option<String>,
    /// The session id the launch was recorded under, when a handoff moved the work to a new
    /// session. Its trail says whether the launch asked for an investigation.
    origin: String,
}

/// What a tracked session's turn is for.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    /// The session carries out the brief and reports.
    #[default]
    Work,
    /// A read-only session plans the brief. Its reply starts an executor session and makes no card.
    Plan,
}

impl Entry {
    /// The launch key the trail reads, which a handoff keeps at the planner's session.
    fn launch_key(&self) -> String {
        format!("jcode:{}", if self.origin.is_empty() { &self.sid } else { &self.origin })
    }
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    sessions: Vec<Entry>,
}

/// Serializes the read-modify-write of the state file across the poll and the card actions.
static STATE_LOCK: Mutex<()> = Mutex::new(());

type Links = HashMap<(PathBuf, String), Arc<Client>>;

/// One live connection per socket and session. A jcode connection attaches one session.
static LINKS: Mutex<Option<Links>> = Mutex::new(None);

fn state_path(db: &Db) -> PathBuf {
    db.path().with_file_name("jcode-sessions.json")
}

fn load(db: &Db) -> Result<State, String> {
    match fs::read(state_path(db)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| format!("jcode state: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(error) => Err(format!("jcode state: {error}")),
    }
}

/// Apply `change` to the state under the lock, then write the state back in one rename.
fn edit<R>(db: &Db, change: impl FnOnce(&mut State) -> R) -> Result<R, String> {
    let _guard = STATE_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    let mut state = load(db)?;
    let result = change(&mut state);
    let path = state_path(db);
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(&state).map_err(|error| error.to_string())?;
    fs::write(&temp, bytes)
        .and_then(|()| fs::rename(&temp, &path))
        .map_err(|error| format!("jcode state: {error}"))?;
    Ok(result)
}

fn lookup(db: &Db, sid: &str) -> Option<Entry> {
    load(db).ok()?.sessions.into_iter().find(|entry| entry.sid == sid)
}

fn update(db: &Db, sid: &str, change: impl FnOnce(&mut Entry)) -> Result<(), String> {
    edit(db, |state| {
        if let Some(entry) = state.sessions.iter_mut().find(|entry| entry.sid == sid) {
            change(entry);
        }
    })
}

fn adopt(db: &Db, card: &Card, sid: &str) -> Result<Entry, String> {
    if let Some(entry) = lookup(db, sid) {
        return Ok(entry);
    }
    let entry = Entry {
        sid: sid.to_owned(),
        cwd: workdir(&card.source.cwd)?,
        title: card.source.label.clone(),
        phase: Phase::Reported,
        ..Entry::default()
    };
    edit(db, |state| {
        if !state.sessions.iter().any(|known| known.sid == sid) {
            state.sessions.push(entry.clone());
        }
    })?;
    Ok(entry)
}

/// The socket the jcode engine reaches its bridge on.
fn socket(launch: &Launch) -> Result<PathBuf, String> {
    Ok(launch.jcode_socket.clone().unwrap_or_else(jcode::default_socket))
}

/// The live connection to `sid`, opened and attached on first use and reopened after its
/// reader ended.
fn connection(socket: &Path, sid: &str) -> Result<Arc<Client>, String> {
    let mut slot = LINKS.lock().unwrap_or_else(|poison| poison.into_inner());
    let links = slot.get_or_insert_with(HashMap::new);
    let key = (socket.to_path_buf(), sid.to_owned());
    if let Some(client) = links.get(&key)
        && client.open()
    {
        return Ok(Arc::clone(client));
    }
    let client = Arc::new(Client::connect(socket)?);
    client.attach(sid)?;
    links.insert(key, Arc::clone(&client));
    Ok(client)
}

/// A new connection with a session created in `cwd`, registered for later polls.
fn create_connection(socket: &Path, cwd: &str, read_only: bool) -> Result<(Arc<Client>, String), String> {
    let client = Arc::new(Client::connect(socket)?);
    let sid = client.create(cwd, read_only)?;
    let mut slot = LINKS.lock().unwrap_or_else(|poison| poison.into_inner());
    slot.get_or_insert_with(HashMap::new)
        .insert((socket.to_path_buf(), sid.clone()), Arc::clone(&client));
    Ok((client, sid))
}

/// Set the model and effort a turn runs on. A restart loses the route. Every turn sets it
/// again before its prompt.
fn configure(client: &Client, sid: &str, model: Option<&str>, effort: Option<&str>) -> Result<(), String> {
    if let Some(model) = model {
        let model = route_of(model);
        client.set_model(sid, model)?;
    }
    if let Some(effort) = effort {
        client.set_effort(sid, effort)?;
    }
    Ok(())
}

/// The magpie routing group a stored model runs on. A choice stored before the magpie-only rule
/// moves to a routing group. Skipping it would leave the session on the provider it already runs.
fn route_of(model: &str) -> &str {
    if jcode::is_route(model) {
        return model;
    }
    eprintln!("triage: jcode: stored {model} is no magpie routing group; using {}", jcode::FALLBACK_ROUTE);
    jcode::FALLBACK_ROUTE
}

fn images_of(image: Option<&Upload>) -> Vec<(String, String)> {
    image
        .map(|image| vec![(image.media_type.clone(), image.base64.clone())])
        .unwrap_or_default()
}

/// The brief sentence a recovery prompt carries, empty when the entry knows no brief.
fn brief_at(entry: &Entry) -> String {
    if entry.brief.is_empty() {
        String::new()
    } else {
        format!(" Your brief is at {}.", entry.brief)
    }
}

/// What a planner is told after the brief. The executor session gets the plan and the brief.
const PLAN_PROMPT: &str = "\n\nPlan only. This session can read files and cannot change anything. Study what the task needs, then reply with the plan alone: the steps, the files each step touches and the checks that prove it. Do not write the final report or an ENVOY_STATUS line. A second session carries the plan out.";

/// The first prompt of a session. It names the brief and asks for all of it. jcode expands no
/// `/name` in a message, so the skills the brief names load through `skill_manage`.
fn first_prompt(brief: &Path) -> Result<String, String> {
    Ok(format!(
        "{}\n\nCarry out the triage brief saved at {}. Read the whole file before you start and again before you finish. It holds the full task and the report format. The brief names skills as `skill://name` or `/name`. Load each one with the skill_manage tool (action load, skill name) and follow it.{}",
        brief_heading(brief, 120)?,
        brief.display(),
        brief_opening(brief)?
    ))
}

/// Start a jcode session on `brief` and return its `jcode:<sid>` pane id.
#[allow(clippy::too_many_arguments)]
pub(super) fn launch_new(
    db: &Db,
    launch: &Launch,
    cwd: &str,
    brief: &Path,
    start: Start,
    image: Option<&Upload>,
    title: &str,
    read_only: bool,
) -> Result<String, String> {
    let socket = socket(launch)?;
    let mut prompt = first_prompt(brief)?;
    // Plan into plans in a session that can only read, so no tool call changes anything before
    // the plan is handed to the executor.
    let planning = matches!(start, Start::PlanInto(..));
    let (executor, executor_effort) = match start {
        Start::PlanInto(executor, effort) => (executor.map(str::to_owned), effort.map(str::to_owned)),
        _ => (None, None),
    };
    if planning {
        prompt.push_str(PLAN_PROMPT);
    }
    let images = images_of(image);
    let (client, sid) = create_connection(&socket, cwd, read_only || planning)?;
    let entry = Entry {
        sid: sid.clone(),
        cwd: cwd.to_owned(),
        brief: brief.display().to_string(),
        title: title.to_owned(),
        model: launch.model.clone(),
        effort: launch.thinking.clone(),
        turn: 1,
        phase: Phase::Sending,
        prompt,
        has_images: !images.is_empty(),
        read_only,
        stage: if planning { Stage::Plan } else { Stage::Work },
        executor,
        executor_effort,
        ..Entry::default()
    };
    edit(db, |state| state.sessions.push(entry.clone()))?;
    let begun = configure(&client, &sid, entry.model.as_deref(), entry.effort.as_deref()).and_then(|()| {
        client.expect_turn();
        client.send(&sid, &entry.prompt, &images, false)
    });
    if let Err(error) = begun {
        let _ = edit(db, |state| state.sessions.retain(|known| known.sid != sid));
        let _ = client.archive(&sid);
        return Err(error);
    }
    Ok(format!("jcode:{sid}"))
}

/// Give a brief to the card's session, or start a tracked session for a card that has none.
pub(super) fn launch_brief(
    db: &Db,
    card: &Card,
    launch: &Launch,
    brief: &Path,
    start: Start,
    image: Option<&Upload>,
    read_only: bool,
) -> Result<String, String> {
    let Some(sid) = jcode::session_id(card) else {
        return launch_new(db, launch, &workdir(&card.source.cwd)?, brief, start, image, &card.title, read_only);
    };
    let socket = socket(launch)?;
    let entry = adopt(db, card, sid)?;
    let text = format!("{}{}", dispatch_prompt(brief), brief_opening(brief)?);
    follow_up(db, &socket, &entry, &text, image)?;
    Ok(format!("jcode:{sid}"))
}

/// Persist a new turn, then send its prompt. The persisted prompt lets the poll repeat an
/// uncertain send.
fn follow_up(db: &Db, socket: &Path, entry: &Entry, text: &str, image: Option<&Upload>) -> Result<(), String> {
    let client = connection(socket, &entry.sid)?;
    let prompts = client.history(&entry.sid).map(|history| jcode::user_turns(&history)).unwrap_or(entry.prompts);
    let images = images_of(image);
    update(db, &entry.sid, |entry| {
        entry.turn += 1;
        entry.phase = Phase::Sending;
        entry.prompt = text.to_owned();
        entry.has_images = !images.is_empty();
        entry.prompts = prompts;
        entry.revived_ms = 0;
    })?;
    configure(&client, &entry.sid, entry.model.as_deref(), entry.effort.as_deref())?;
    client.expect_turn();
    client.send(&entry.sid, text, &images, false)
}

/// What the jcode poll remembers between polls.
#[derive(Default)]
pub struct Memo {
    /// Failed reads in a row and the earliest next try, by session id.
    waits: HashMap<String, (u32, i64)>,
}

impl Memo {
    /// Drive the jcode sessions triage holds and return the number of cards written.
    pub fn tick(&mut self, db: &Db, launch: &Launch) -> TickReport {
        TickReport {
            written: tick(self, db, launch, events::now_ms()),
        }
    }
}

fn tick(memo: &mut Memo, db: &Db, launch: &Launch, now: i64) -> usize {
    let Ok(state) = load(db) else {
        return 0;
    };
    let mut written = 0;
    for entry in state
        .sessions
        .iter()
        .filter(|entry| matches!(entry.phase, Phase::Sending | Phase::Running) && entry.revived_ms <= now)
    {
        if memo.waits.get(&entry.sid).is_some_and(|(_, until)| *until > now) {
            continue;
        }
        written += step(memo, db, launch, entry, now);
    }
    written
}

/// Advance one tracked session. A turn that runs is left alone, and long tool work never times
/// out. An idle session either accepted an earlier prompt or was cut.
fn step(memo: &mut Memo, db: &Db, launch: &Launch, entry: &Entry, now: i64) -> usize {
    let socket = match socket(launch) {
        Ok(socket) => socket,
        Err(error) => {
            eprintln!("triage: jcode: {error}");
            return 0;
        }
    };
    let client = match connection(&socket, &entry.sid) {
        Ok(client) => client,
        Err(error) => return retry_later(memo, &entry.sid, now, "connect", &error),
    };
    match client.turn() {
        crate::jcode::Turn::Running => {
            if entry.phase == Phase::Sending {
                let _ = update(db, &entry.sid, |entry| entry.phase = Phase::Running);
            }
            0
        }
        turn @ crate::jcode::Turn::Ended { .. } => settle(memo, db, launch, &client, entry, now, &turn),
        crate::jcode::Turn::Idle => {
            let history = match client.history(&entry.sid) {
                Ok(history) => history,
                Err(error) => return retry_later(memo, &entry.sid, now, "history", &error),
            };
            memo.waits.remove(&entry.sid);
            let prompts = jcode::user_turns(&history);
            if prompts > entry.prompts {
                if jcode::last_reply(&history).is_some() && !client.busy() {
                    return settle(memo, db, launch, &client, entry, now, &crate::jcode::Turn::Ended {
                        success: true,
                        stop_reason: String::new(),
                        error: None,
                    });
                }
                // The prompt landed and the turn still runs, or its events were lost.
                let _ = update(db, &entry.sid, |entry| entry.phase = Phase::Running);
                return 0;
            }
            if entry.phase == Phase::Sending {
                send_again(db, &client, entry)
            } else {
                revive(memo, db, &client, entry, now, prompts)
            }
        }
    }
}

/// Repeat a persisted prompt whose send was uncertain. A prompt with an image is not repeated,
/// because the image cannot be sent twice safely. The turn is marked running instead, and the
/// history decides it later.
fn send_again(db: &Db, client: &Client, entry: &Entry) -> usize {
    if entry.has_images {
        let _ = update(db, &entry.sid, |entry| entry.phase = Phase::Running);
        return 0;
    }
    client.expect_turn();
    match client.send(&entry.sid, &entry.prompt, &[], false) {
        Ok(()) => {
            let _ = update(db, &entry.sid, |entry| entry.phase = Phase::Running);
        }
        Err(error) => eprintln!("triage: jcode: resend {}: {error}", entry.sid),
    }
    0
}

/// Resume a session cut mid-turn on the same route, after a backoff that doubles. The prompt is
/// persisted first. The next poll then sends it once.
fn revive(memo: &mut Memo, db: &Db, client: &Client, entry: &Entry, now: i64, prompts: usize) -> usize {
    let cuts = entry.cuts + 1;
    if cuts > MAX_CUTS {
        return report_stop(memo, db, entry, "The session was cut five times and stopped.");
    }
    let wait = ompsdk_track::wait_ms(CUT_WAIT_MS, cuts);
    let prompt = format!("{CUT_PROMPT}{}\n\nCheck what is already done before you repeat a step.", brief_at(entry));
    let _ = update(db, &entry.sid, |entry| {
        entry.cuts = cuts;
        entry.revived_ms = now + wait;
        entry.phase = Phase::Sending;
        entry.prompt = prompt;
        entry.has_images = false;
        entry.prompts = prompts;
    });
    if let Err(error) = configure(client, &entry.sid, entry.model.as_deref(), entry.effort.as_deref()) {
        eprintln!("triage: jcode: revive route {}: {error}", entry.sid);
    }
    0
}

/// Act on how a turn ended.
fn settle(
    memo: &mut Memo,
    db: &Db,
    launch: &Launch,
    client: &Client,
    entry: &Entry,
    now: i64,
    turn: &crate::jcode::Turn,
) -> usize {
    let (success, stop_reason, error) = match turn {
        crate::jcode::Turn::Ended { success, stop_reason, error } => (*success, stop_reason.as_str(), error.as_deref()),
        _ => (true, "", None),
    };
    let history = match client.history(&entry.sid) {
        Ok(history) => history,
        Err(error) => return retry_later(memo, &entry.sid, now, "history", &error),
    };
    let reply = jcode::last_reply(&history);
    // An interrupted turn was stopped, by triage's Close or by the user. It is never resumed.
    if stop_reason == "interrupted" {
        let text = reply.unwrap_or_else(|| "The session's turn was stopped.".to_owned());
        return publish(db, entry, &text);
    }
    if !success {
        let reason = error.unwrap_or(stop_reason);
        if entry.cuts < MAX_CUTS {
            return revive(memo, db, client, entry, now, jcode::user_turns(&history));
        }
        let text = match reply {
            Some(reply) => format!("{reply}\n\nStopped with error: {reason}"),
            None => format!("Stopped with error: {reason}"),
        };
        return publish(db, entry, &text);
    }
    // A planner's reply is the plan. It needs no status line and makes no card. A new executor
    // session carries it out.
    if entry.stage == Stage::Plan
        && let Some(plan) = reply
    {
        return hand_off(db, launch, entry, &plan);
    }
    let Some(text) = reply else {
        if entry.continues < MAX_CONTINUES {
            return continue_turn(db, client, entry, &history);
        }
        return publish(db, entry, "The session ended its turn with no reply.");
    };
    let (_, investigation) = trail(db, &entry.launch_key(), 0);
    if reply_turn(text.clone(), None, investigation, true).report_due && entry.continues < MAX_CONTINUES {
        return continue_turn(db, client, entry, &history);
    }
    publish(db, entry, &text)
}

/// Start the executor session for a finished plan. The planner is released first, so a restart
/// between the two steps never starts a second executor. A failed start reports the plan.
fn hand_off(db: &Db, launch: &Launch, planner: &Entry, plan: &str) -> usize {
    let _ = update(db, &planner.sid, |entry| entry.phase = Phase::Released);
    match start_executor(db, launch, planner, plan) {
        Ok(()) => 0,
        Err(error) => {
            let text = format!("The plan is ready. The executor session did not start: {error}\n\n{plan}");
            let _ = update(db, &planner.sid, |entry| entry.stage = Stage::Work);
            report_stop(&mut Memo::default(), db, planner, &text)
        }
    }
}

fn start_executor(db: &Db, launch: &Launch, planner: &Entry, plan: &str) -> Result<(), String> {
    let socket = socket(launch)?;
    let brief = Path::new(&planner.brief);
    let prompt = format!("{}{}", first_prompt(brief)?, executor_prompt(plan));
    // An executor the launch names runs at its own effort. Without one, the executor keeps the
    // planner's model and takes only an effort the launch gave it.
    let (model, effort) = match planner.executor.as_deref() {
        Some(executor) => (Some(executor.to_owned()), planner.executor_effort.clone()),
        None => (planner.model.clone(), planner.executor_effort.clone().or_else(|| planner.effort.clone())),
    };
    let (client, sid) = create_connection(&socket, &planner.cwd, planner.read_only)?;
    let entry = Entry {
        sid: sid.clone(),
        cwd: planner.cwd.clone(),
        brief: planner.brief.clone(),
        title: planner.title.clone(),
        model,
        effort,
        turn: 1,
        phase: Phase::Sending,
        prompt,
        read_only: planner.read_only,
        origin: if planner.origin.is_empty() { planner.sid.clone() } else { planner.origin.clone() },
        ..Entry::default()
    };
    edit(db, |state| state.sessions.push(entry.clone()))?;
    let begun = configure(&client, &sid, entry.model.as_deref(), entry.effort.as_deref()).and_then(|()| {
        client.expect_turn();
        client.send(&sid, &entry.prompt, &[], false)
    });
    if let Err(error) = begun {
        let _ = edit(db, |state| state.sessions.retain(|known| known.sid != sid));
        let _ = client.archive(&sid);
        return Err(error);
    }
    release(&socket, &planner.sid);
    Ok(())
}

/// What the executor is told after the brief.
fn executor_prompt(plan: &str) -> String {
    format!("\n\nA planner read the code and wrote this plan. The brief asks for planning first, and that is done. Carry the plan out, check it against the brief, and finish with the report the brief describes.\n\n{plan}")
}

/// Ask a session with an unfinished reply to finish and report, keeping the turn's card.
fn continue_turn(db: &Db, client: &Client, entry: &Entry, history: &[jcode::Message]) -> usize {
    let prompt = if entry.stage == Stage::Plan {
        format!("Continue the triage brief{}. Reply with the plan alone.", brief_at(entry))
    } else {
        format!(
            "Continue the triage brief{}. Finish every open part, then reply with the final report its format describes, starting with the ENVOY_STATUS line.",
            brief_at(entry)
        )
    };
    let _ = update(db, &entry.sid, |entry| {
        entry.continues += 1;
        entry.phase = Phase::Sending;
        entry.prompt = prompt.clone();
        entry.has_images = false;
        entry.prompts = jcode::user_turns(history);
    });
    client.expect_turn();
    match client.send(&entry.sid, &prompt, &[], false) {
        Ok(()) => {
            let _ = update(db, &entry.sid, |entry| entry.phase = Phase::Running);
        }
        Err(error) => eprintln!("triage: jcode: continue {}: {error}", entry.sid),
    }
    0
}

/// Write a turn's card, supersede the session's older info cards, and park the session.
fn publish(db: &Db, entry: &Entry, text: &str) -> usize {
    let (star, investigation) = trail(db, &entry.launch_key(), 0);
    let source = Source {
        uri: format!("{}{}", jcode::SESSION_URI_PREFIX, entry.sid),
        label: if entry.title.is_empty() { entry.sid.chars().take(8).collect() } else { entry.title.clone() },
        cwd: entry.cwd.clone(),
        pane: None,
        target: None,
    };
    let id = format!("done:jcode:{}:{}", entry.sid, entry.turn);
    let mut card = turn_card(id.clone(), source, Vec::new(), star, reply_turn(text.to_owned(), None, investigation, true));
    card.engine = Some("jcode".to_owned());
    let mut written = 0;
    supersede(db, &card.id, &card.source.uri, &mut written);
    if let Ok(true) = db.insert_card(&card) {
        written += 1;
    }
    let _ = update(db, &entry.sid, |entry| {
        entry.phase = Phase::Reported;
        entry.cuts = 0;
        entry.continues = 0;
    });
    written
}

/// Report a turn that stopped for good, and park the session.
fn report_stop(memo: &mut Memo, db: &Db, entry: &Entry, text: &str) -> usize {
    let _ = memo;
    let published = publish(db, entry, text);
    let _ = update(db, &entry.sid, |entry| entry.phase = Phase::Stopped);
    published
}

/// Resolve every queued info card of the same session other than `keep`.
fn supersede(db: &Db, keep: &str, uri: &str, written: &mut usize) {
    let Ok(open) = db.queue(events::now_ms()) else {
        return;
    };
    for older in open.iter().filter(|older| older.kind == events::Kind::Info && older.id != keep && older.source.uri == uri) {
        let answer_lock = db.answer_lock(&older.id);
        let _guard = answer_lock.lock().unwrap();
        let Ok(Some((_, swipe))) = db.card(&older.id) else {
            continue;
        };
        if queued_for_answer(swipe.as_ref())
            && record_swipe(db, &older.id, "done", None, None, None, Some("superseded".to_owned()))
        {
            *written += 1;
        }
    }
}

fn retry_later(memo: &mut Memo, sid: &str, now: i64, what: &str, error: &str) -> usize {
    let tries = memo.waits.get(sid).map_or(1, |(tries, _)| tries + 1);
    let wait = ompsdk_track::wait_ms((1_000, 60_000), tries);
    memo.waits.insert(sid.to_owned(), (tries, now + wait));
    eprintln!("triage: jcode: {what} {sid}: {error}");
    0
}

/// Close a jcode session's work and resolve its cards. The session stays on disk, resumable
/// from the CLI.
pub(super) fn close(db: &Db, card: &Card, sid: &str, launch: &Launch, note: Option<&str>) -> Result<(), String> {
    // The release is persisted before the cancel. A late poll then cannot revive it.
    edit(db, |state| {
        if let Some(entry) = state.sessions.iter_mut().find(|entry| entry.sid == sid) {
            entry.phase = Phase::Released;
        }
    })?;
    if let Ok(socket) = socket(launch) {
        release(&socket, sid);
    }
    // Read the open cards after the release. A card a late poll wrote is resolved too.
    let open = db.unresolved_cards().map_err(|error| error.to_string())?;
    let reason = format!("closed jcode:{sid}");
    if !record_swipe(db, &card.id, "done", None, Some("Close".to_owned()), note.map(str::to_owned), Some(reason.clone())) {
        return Err("could not record swipe".to_owned());
    }
    let others: Vec<Card> = open
        .into_iter()
        .filter(|other| other.id != card.id && other.source.uri == card.source.uri)
        .collect();
    let mut written = 0;
    finish_cards(db, others, &reason, &mut written);
    Ok(())
}

/// Cancel a released session's running turn and wait for it to stop. A daemon that does not
/// answer leaves the session to its own turn, which the release already stopped tracking.
fn release(socket: &Path, sid: &str) {
    let Ok(client) = connection(socket, sid) else {
        return;
    };
    let _ = client.cancel(sid);
    let deadline = Instant::now() + RELEASE_WAIT;
    while client.busy() && Instant::now() < deadline {
        std::thread::sleep(RELEASE_POLL);
    }
    let _ = client.detach(sid);
}

/// Send the user's text as the next prompt of a jcode session the card names. The entry is saved
/// as running before the send. That keeps `send_again` from repeating an uncertain send. History
/// decides its outcome instead.
pub(super) fn prompt(db: &Db, card: &Card, sid: &str, launch: &Launch, text: &str) -> Result<(), String> {
    let entry = adopt(db, card, sid)?;
    let socket = socket(launch)?;
    let client = connection(&socket, sid)?;
    if client.busy() {
        return Err("session is busy".to_owned());
    }
    update(db, sid, |entry| {
        entry.turn += 1;
        entry.phase = Phase::Running;
        entry.prompt = text.to_owned();
        entry.has_images = false;
        entry.revived_ms = 0;
    })?;
    configure(&client, sid, entry.model.as_deref(), entry.effort.as_deref())?;
    client.expect_turn();
    client.send(sid, text, &[], false)?;
    let reason = format!("prompted jcode:{sid}");
    if record_swipe(db, &card.id, "done", None, Some("Send next prompt".to_owned()), Some(text.to_owned()), Some(reason)) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Ask an idle session for its final report.
pub(super) fn request_report(db: &Db, card: &Card, sid: &str, launch: &Launch) -> Result<(), String> {
    let entry = adopt(db, card, sid)?;
    let socket = socket(launch)?;
    let client = connection(&socket, sid)?;
    if client.busy() {
        return Err("session is busy".to_owned());
    }
    let request = report_request(db)?;
    follow_up(db, &socket, &entry, &request, None)?;
    let reason = format!("report requested jcode:{sid}");
    if record_swipe(db, &card.id, "done", None, Some("Request final report".to_owned()), None, Some(reason)) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Hand a jcode session to a tmux window running `jcode --resume`. A running turn is canceled
/// first, and a failed handoff leaves the card retryable.
pub(super) fn open_cli(db: &Db, card: &Card, sid: &str, launch: &Launch) -> Result<(), String> {
    let entry = adopt(db, card, sid)?;
    let socket = socket(launch)?;
    edit(db, |state| {
        if let Some(entry) = state.sessions.iter_mut().find(|entry| entry.sid == sid) {
            entry.phase = Phase::Released;
        }
    })?;
    release(&socket, sid);
    let command = format!("jcode --quiet --no-update --no-selfdev --resume {}", shell_quote(sid));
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
    if record_swipe(db, &card.id, "done", None, Some("Open in CLI".to_owned()), None, Some(reason)) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// A model the jcode picker offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CatalogModel {
    pub selector: String,
    pub name: String,
}

/// What jcode's daemon offers. `default` is the selector of the route a new session starts on,
/// and `effort` its starting effort.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Catalog {
    pub models: Vec<CatalogModel>,
    pub default: Option<String>,
    pub effort: Option<String>,
}

struct Cached {
    at_ms: i64,
    catalog: Catalog,
}

/// Catalog cache by socket. A failed refresh keeps the stale list.
static CATALOG: Mutex<Option<HashMap<PathBuf, Cached>>> = Mutex::new(None);

/// The jcode model choices for `launch`, fetched once per socket per minute. A failed fetch
/// keeps the last list and never blocks another engine's catalog.
pub(super) fn catalog(launch: &Launch) -> Catalog {
    let Ok(socket) = socket(launch) else {
        return Catalog::default();
    };
    let mut slot = CATALOG.lock().unwrap_or_else(|poison| poison.into_inner());
    let catalog = slot.get_or_insert_with(HashMap::new);
    let now = events::now_ms();
    if let Some(cached) = catalog.get(&socket)
        && now - cached.at_ms < CATALOG_TTL_MS
    {
        return cached.catalog.clone();
    }
    let fetched = match fetch_catalog(&socket) {
        Ok(fetched) => fetched,
        Err(error) => {
            eprintln!("triage: jcode models: {error}");
            catalog.get(&socket).map(|cached| cached.catalog.clone()).unwrap_or_default()
        }
    };
    catalog.insert(socket, Cached { at_ms: now, catalog: fetched.clone() });
    fetched
}

fn fetch_catalog(socket: &Path) -> Result<Catalog, String> {
    let client = Client::connect(socket)?;
    let cwd = std::env::temp_dir().display().to_string();
    let sid = client.create(&cwd, false)?;
    let info = client.runtime_info(&sid);
    let _ = client.archive(&sid);
    Ok(catalog_of(&info?))
}

/// The picker choices and the session default from a daemon's runtime info.
fn catalog_of(info: &jcode::RuntimeInfo) -> Catalog {
    let models = selectors(&info.routes);
    // The daemon names its default by model and provider. The picker's selector for that route
    // is the one a launch must send, and only a listed route can be sent.
    let default = info
        .routes
        .iter()
        .find(|route| {
            route.available
                && Some(route.model.as_str()) == info.model.as_deref()
                && Some(route.provider.as_str()) == info.provider.as_deref()
        })
        .map(selector)
        .filter(|selector| models.iter().any(|model| model.selector == *selector));
    Catalog { models, default, effort: info.effort.clone() }
}

/// The picker choices for a route list, the available magpie routing groups. The daemon lists
/// every provider it holds credentials for, and a route outside the groups is never offered.
fn selectors(routes: &[Route]) -> Vec<CatalogModel> {
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for route in routes.iter().filter(|route| route.available) {
        let selector = selector(route);
        if jcode::is_route(&selector) && seen.insert(selector.clone()) {
            // The provider tells apart a model that several routes offer.
            models.push(CatalogModel { selector, name: format!("{} ({})", route.model, route.provider) });
        }
    }
    models
}

/// The selector jcode's own picker emits for a route, from its api method and provider.
fn selector(route: &Route) -> String {
    let api = route.api_method.as_str();
    if let Some(profile) = api.strip_prefix("openai-compatible:") {
        return format!("{profile}:{}", route.model);
    }
    let (method, account) = api.split_once('@').map_or((api, None), |(method, account)| (method, Some(account)));
    let model = route.model.as_str();
    match method {
        "copilot" => format!("copilot:{model}"),
        "grok-build" => format!("grok-build:{model}"),
        "claude-oauth" => match account {
            Some(account) => format!("claude-oauth@{account}:{model}"),
            None => format!("claude-oauth:{model}"),
        },
        "anthropic-api-key" if route.provider == "Anthropic" => format!("claude-api:{model}"),
        "cursor" => format!("cursor:{model}"),
        "bedrock" => format!("bedrock:{model}"),
        "openai-api-key" => format!("openai-api:{model}"),
        "openai-oauth" => match account {
            Some(account) => format!("openai-oauth@{account}:{model}"),
            None => format!("openai-oauth:{model}"),
        },
        "openrouter" if route.provider != "auto" => format!("{model}@{}", route.provider),
        _ if route.provider == "Antigravity" => format!("antigravity:{model}"),
        _ => model.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(model: &str, provider: &str, api_method: &str, available: bool) -> Route {
        Route {
            model: model.to_owned(),
            provider: provider.to_owned(),
            api_method: api_method.to_owned(),
            available,
        }
    }

    // jcode in this setup serves magpie routing groups and nothing else. The daemon also
    // reports Bedrock, OpenAI, Anthropic and every other route it finds credentials for.
    #[test]
    fn the_picker_lists_only_magpie_routing_groups() {
        let routes = vec![
            route("claude-haiku-5-5", "AWS Bedrock", "bedrock", true),
            route("global.anthropic.claude-sonnet-5-5", "Bedrock", "openai-compatible:bedrock-claude", true),
            route("gpt-5", "OpenAI", "openai-api-key", true),
            route("claude-sonnet-4-6", "Anthropic", "claude-oauth", true),
            route("deepseek-v4-flash", "DeepSeek", "openai-compatible:deepseek-api", true),
            route("big-pickle", "OpenCode", "openai-compatible:opencode", true),
            route("raw-model", "magpie", "openai-compatible:magpie", true),
            route("group/planner-top", "magpie", "openai-compatible:magpie", true),
            route("group/planner-ok", "magpie", "openai-compatible:magpie", true),
        ];
        let selectors: Vec<String> = selectors(&routes).into_iter().map(|model| model.selector).collect();
        assert_eq!(selectors, ["magpie:group/planner-top", "magpie:group/planner-ok"]);
    }

    #[test]
    fn a_default_route_outside_the_magpie_groups_names_no_default() {
        let info = jcode::RuntimeInfo {
            model: Some("global.anthropic.claude-sonnet-5-5".to_owned()),
            provider: Some("Bedrock".to_owned()),
            routes: vec![
                route("global.anthropic.claude-sonnet-5-5", "Bedrock", "openai-compatible:bedrock-claude", true),
                route("group/planner-top", "magpie", "openai-compatible:magpie", true),
            ],
            ..Default::default()
        };
        assert_eq!(catalog_of(&info).default, None);
    }

    // `selector` spells a route the way jcode's own picker does. The picker filters first.
    #[test]
    fn native_routes_use_jcodes_own_specs() {
        let specs: Vec<String> = [
            route("gpt-5", "OpenAI", "openai-api-key", true),
            route("claude-sonnet-4-6", "Anthropic", "claude-oauth", true),
            route("llama", "Antigravity", "unknown", true),
            route("group/planner-top", "magpie", "openai-compatible:magpie", true),
        ]
        .iter()
        .map(selector)
        .collect();
        assert_eq!(specs, ["openai-api:gpt-5", "claude-oauth:claude-sonnet-4-6", "antigravity:llama", "magpie:group/planner-top"]);
    }

    #[test]
    fn unavailable_routes_and_duplicates_are_dropped() {
        let routes = vec![
            route("group/planner-top", "magpie", "openai-compatible:magpie", false),
            route("group/planner-top", "magpie", "openai-compatible:magpie", true),
            route("group/planner-top", "magpie", "openai-compatible:magpie", true),
        ];
        assert_eq!(selectors(&routes).len(), 1);
    }

    // A fake bridge answers the protocol the client reads. It sends the hello and attach replies,
    // and a `message_accepted` event for each `send_message`. It records each accepted prompt.
    fn fake_bridge(socket: &Path, status: &'static str) -> Arc<Mutex<Vec<String>>> {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;
        let _ = std::fs::remove_file(socket);
        let listener = UnixListener::bind(socket).unwrap();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&sent);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let mut writer = stream.try_clone().unwrap();
                let log = Arc::clone(&log);
                std::thread::spawn(move || {
                    for line in BufReader::new(stream).lines().map_while(Result::ok) {
                        let Ok(request) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                        let id = request["id"].as_u64().unwrap_or_default();
                        let reply = match request["req"].as_str().unwrap_or_default() {
                            "attach_session" | "create_session" => serde_json::json!({
                                "reply_to": id,
                                "ev": "done",
                                "session": {"session_id": request["session_id"], "status": status}
                            }),
                            "send_message" => {
                                log.lock().unwrap().push(request["content"].as_str().unwrap_or_default().to_owned());
                                serde_json::json!({"reply_to": id, "ev": "done"})
                            }
                            _ => serde_json::json!({"reply_to": id, "ev": "done"}),
                        };
                        let mut out = reply.to_string();
                        out.push('\n');
                        let _ = writer.write_all(out.as_bytes());
                        if request["req"] == "send_message" {
                            let accepted = serde_json::json!({
                                "ev": "message_accepted",
                                "session_id": request["session_id"],
                                "reply_to": id
                            });
                            let mut out = accepted.to_string();
                            out.push('\n');
                            let _ = writer.write_all(out.as_bytes());
                        }
                    }
                });
            }
        });
        sent
    }

    fn jcode_card(root: &Path, sid: &str) -> Card {
        Card {
            id: format!("done:{sid}:prompt"),
            kind: crate::events::Kind::Info,
            priority: 1,
            created_ms: events::now_ms(),
            source: Source {
                uri: format!("{}{sid}", jcode::SESSION_URI_PREFIX),
                label: sid.to_owned(),
                cwd: root.display().to_string(),
                ..Source::default()
            },
            title: "Jcode prompt".to_owned(),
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
            engine: None,
            status: None,
        }
    }

    // The next prompt sends the submitted text once and persists the turn as running. A poll
    // then has no reason to resend it.
    #[test]
    fn a_next_prompt_sends_the_text_once_and_never_replays_it() {
        let root = std::env::temp_dir().join(format!("triage-jcode-prompt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let socket = root.join("jcode.sock");
        let sent = fake_bridge(&socket, "idle");
        let db = Db::open(&root.join("triage.db")).unwrap();
        let card = jcode_card(&root, "sid-prompt");
        db.insert_card(&card).unwrap();
        let launch = crate::cards::Launch {
            jcode_socket: Some(socket.clone()),
            ..Default::default()
        };
        prompt(&db, &card, "sid-prompt", &launch, "Keep the two lines.").unwrap();
        assert_eq!(sent.lock().unwrap().as_slice(), ["Keep the two lines."], "the text is sent once");
        let entry = lookup(&db, "sid-prompt").expect("the session is persisted");
        assert_eq!(entry.phase, Phase::Running, "the turn is persisted running, so a poll does not resend it");
        assert_eq!(entry.prompt, "Keep the two lines.");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_stored_bedrock_model_runs_on_the_magpie_fallback_route() {
        assert_eq!(
            route_of("bedrock-claude:global.anthropic.claude-sonnet-5-5"),
            jcode::FALLBACK_ROUTE
        );
        assert_eq!(route_of("magpie:group/planner-ok"), "magpie:group/planner-ok");
    }

    #[test]
    fn the_first_prompt_tells_jcode_to_load_the_named_skills() {
        let root = std::env::temp_dir().join(format!("triage-jcode-skills-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let brief = root.join("brief.md");
        std::fs::write(&brief, "# Fix it\n\nBody.\n").unwrap();
        let prompt = first_prompt(&brief).unwrap();
        assert!(prompt.contains("skill_manage"), "{prompt}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_busy_session_refuses_a_next_prompt_without_sending() {
        let root = std::env::temp_dir().join(format!("triage-jcode-busy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let socket = root.join("jcode.sock");
        let sent = fake_bridge(&socket, "running");
        let db = Db::open(&root.join("triage.db")).unwrap();
        let card = jcode_card(&root, "sid-busy");
        db.insert_card(&card).unwrap();
        let launch = crate::cards::Launch {
            jcode_socket: Some(socket.clone()),
            ..Default::default()
        };
        let error = prompt(&db, &card, "sid-busy", &launch, "Hold on.").unwrap_err();
        assert_eq!(error, "session is busy");
        assert!(sent.lock().unwrap().is_empty(), "a busy session takes no prompt");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_default_route_is_listed_under_the_selector_a_launch_sends() {
        let routes = vec![
            route("group/planner-top", "magpie", "openai-compatible:magpie", true),
            route("group/planner-ok", "magpie", "openai-compatible:magpie", true),
        ];
        let info = jcode::RuntimeInfo {
            model: Some("group/planner-top".to_owned()),
            provider: Some("magpie".to_owned()),
            effort: Some("low".to_owned()),
            routes,
        };
        let catalog = catalog_of(&info);
        assert_eq!(catalog.default.as_deref(), Some("magpie:group/planner-top"));
        assert_eq!(catalog.effort.as_deref(), Some("low"));
        assert_eq!(catalog.models[0].name, "group/planner-top (magpie)");
    }

    #[test]
    fn a_default_route_the_picker_does_not_list_names_no_default() {
        let info = jcode::RuntimeInfo {
            model: Some("gone".to_owned()),
            provider: Some("magpie".to_owned()),
            routes: vec![route("group/planner-top", "magpie", "openai-compatible:magpie", true)],
            ..Default::default()
        };
        assert_eq!(catalog_of(&info).default, None);
    }

    // A bridge that numbers its sessions and records every request after the hello.
    fn numbering_bridge(socket: &Path) -> Arc<Mutex<Vec<serde_json::Value>>> {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;
        let _ = std::fs::remove_file(socket);
        let listener = UnixListener::bind(socket).unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let count = Arc::new(std::sync::atomic::AtomicU64::new(0));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let mut writer = stream.try_clone().unwrap();
                let (log, count) = (Arc::clone(&log), Arc::clone(&count));
                std::thread::spawn(move || {
                    for line in BufReader::new(stream).lines().map_while(Result::ok) {
                        let Ok(request) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                        let id = request["id"].as_u64().unwrap_or_default();
                        let sid = if request["req"] == "create_session" {
                            format!("sid-{}", count.fetch_add(1, std::sync::atomic::Ordering::SeqCst))
                        } else {
                            request["session_id"].as_str().unwrap_or_default().to_owned()
                        };
                        log.lock().unwrap().push(request.clone());
                        let reply = serde_json::json!({"reply_to": id, "ev": "done", "session": {"session_id": sid, "status": "idle"}});
                        let mut out = reply.to_string();
                        out.push('\n');
                        let _ = writer.write_all(out.as_bytes());
                        if request["req"] == "send_message" {
                            let mut out = serde_json::json!({"ev": "message_accepted", "session_id": sid, "reply_to": id}).to_string();
                            out.push('\n');
                            let _ = writer.write_all(out.as_bytes());
                        }
                    }
                });
            }
        });
        seen
    }

    fn scratch(name: &str) -> (PathBuf, PathBuf, Db) {
        let root = std::env::temp_dir().join(format!("triage-jcode-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let brief = root.join("brief.md");
        std::fs::write(&brief, "# Fix the thing\n\nMake it work.\n").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        (root, brief, db)
    }

    // Plan into on jcode plans in a session that can only read. The executor starts after the plan.
    #[test]
    fn plan_into_starts_a_read_only_planner_that_waits_for_its_plan() {
        let (root, brief, db) = scratch("planner");
        let socket = root.join("jcode.sock");
        let seen = numbering_bridge(&socket);
        let launch = Launch { jcode_socket: Some(socket), ..Default::default() };
        let pane = launch_new(&db, &launch, root.to_str().unwrap(), &brief, Start::PlanInto(Some("magpie:group/execution"), Some("high")), None, "Fix", false).unwrap();
        assert_eq!(pane, "jcode:sid-0");
        let seen = seen.lock().unwrap();
        let create = seen.iter().find(|request| request["req"] == "create_session").unwrap();
        assert_eq!(create["read_only"], true, "the planner cannot change anything");
        let send = seen.iter().find(|request| request["req"] == "send_message").unwrap();
        assert!(send["content"].as_str().unwrap().contains("Plan only"), "the planner is told to plan");
        let entry = lookup(&db, "sid-0").unwrap();
        assert_eq!(entry.stage, Stage::Plan);
        assert_eq!(entry.executor.as_deref(), Some("magpie:group/execution"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_finished_plan_starts_the_executor_on_its_own_model_and_releases_the_planner() {
        let (root, brief, db) = scratch("handoff");
        let socket = root.join("jcode.sock");
        let seen = numbering_bridge(&socket);
        let launch = Launch { jcode_socket: Some(socket), ..Default::default() };
        let planner = Entry {
            sid: "sid-plan".to_owned(),
            cwd: root.display().to_string(),
            brief: brief.display().to_string(),
            title: "Fix".to_owned(),
            model: Some("magpie:group/planner-top".to_owned()),
            effort: Some("low".to_owned()),
            phase: Phase::Running,
            stage: Stage::Plan,
            executor: Some("magpie:group/execution".to_owned()),
            executor_effort: Some("high".to_owned()),
            ..Entry::default()
        };
        edit(&db, |state| state.sessions.push(planner.clone())).unwrap();
        assert_eq!(hand_off(&db, &launch, &planner, "1. Edit a.rs"), 0);
        let seen = seen.lock().unwrap();
        let set_model = seen.iter().find(|request| request["req"] == "set_model").unwrap();
        assert_eq!(set_model["model"], "magpie:group/execution");
        let effort = seen.iter().find(|request| request["req"] == "set_reasoning_effort").unwrap();
        assert_eq!(effort["effort"], "high");
        let prompt = seen.iter().find(|request| request["req"] == "send_message").unwrap()["content"].as_str().unwrap().to_owned();
        assert!(prompt.contains("1. Edit a.rs") && prompt.contains("the report the brief describes"));
        assert!(!prompt.contains("Plan only"));
        assert_eq!(lookup(&db, "sid-plan").unwrap().phase, Phase::Released, "a restart never revives the planner");
        let executor = lookup(&db, "sid-0").unwrap();
        assert_eq!(executor.stage, Stage::Work);
        assert_eq!(executor.origin, "sid-plan", "the report reads the launch's trail");
        assert_eq!(executor.model.as_deref(), Some("magpie:group/execution"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    // A selector stored before the rule, such as one the old picker offered, must never reach
    // the daemon again. Every turn used to set it back, so a session stayed on Bedrock.
    #[test]
    fn a_stored_route_outside_the_magpie_groups_is_never_sent_to_the_daemon() {
        let (root, brief, db) = scratch("legacy-route");
        let socket = root.join("jcode.sock");
        let seen = numbering_bridge(&socket);
        let launch = Launch { jcode_socket: Some(socket), ..Default::default() };
        let planner = Entry {
            sid: "sid-plan".to_owned(),
            cwd: root.display().to_string(),
            brief: brief.display().to_string(),
            title: "Fix".to_owned(),
            model: Some("bedrock-claude:global.anthropic.claude-sonnet-5-5".to_owned()),
            phase: Phase::Running,
            stage: Stage::Plan,
            executor: Some("deepseek-api:deepseek-v4-flash".to_owned()),
            ..Entry::default()
        };
        edit(&db, |state| state.sessions.push(planner.clone())).unwrap();
        assert_eq!(hand_off(&db, &launch, &planner, "1. Edit a.rs"), 0);
        let seen = seen.lock().unwrap();
        let models: Vec<&str> = seen.iter().filter(|request| request["req"] == "set_model").filter_map(|request| request["model"].as_str()).collect();
        assert_eq!(models, ["magpie:group/planner-top"], "the executor lands on a magpie group");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_executor_that_cannot_start_reports_the_plan_instead_of_losing_it() {
        let (root, brief, db) = scratch("nohandoff");
        let launch = Launch { jcode_socket: Some(root.join("missing.sock")), ..Default::default() };
        let planner = Entry {
            sid: "sid-plan".to_owned(),
            cwd: root.display().to_string(),
            brief: brief.display().to_string(),
            phase: Phase::Running,
            stage: Stage::Plan,
            ..Entry::default()
        };
        edit(&db, |state| state.sessions.push(planner.clone())).unwrap();
        assert_eq!(hand_off(&db, &launch, &planner, "1. Edit a.rs"), 1);
        let card = db.card("done:jcode:sid-plan:0").unwrap().expect("the plan is reported").0;
        assert!(card.body.unwrap_or_default().contains("1. Edit a.rs"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
