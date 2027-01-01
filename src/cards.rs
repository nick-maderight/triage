//! Pane tracker and card actions. Owner: tmux worker (after tmux.rs and omp.rs).
//! Binds pane snapshots to the store and executes the user's answers.

use crate::db::Db;
use crate::events::{self, AnswerReq, Card, CardOption, CardQuestion, Kind, Source, Star, Swipe};
use crate::omp::{self, PaneState};
use crate::ompsdk;
use crate::tmux;
use crate::uploads::Upload;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) mod draft;
pub(crate) mod recap;
mod ompsdk_track;
mod dsh_track;
pub use dsh_track::{catalog as dsh_catalog, choices as dsh_choices, recover as dsh_recover, DshModel, EXECUTION_EFFORT, PLANNER_EFFORT, ROUTE as DSH_ROUTE};
pub(crate) use ompsdk_track::run_audit;

pub use ompsdk_track::Memo as OmpsdkMemo;

/// Remembers each pane's last state so only transitions produce cards.
#[derive(Default)]
pub struct Tracker {
    pub states: HashMap<String, PaneState>,
    pending_ask_ids: HashMap<String, String>,
    pending_ask_cache: HashMap<String, CachedAsk>,
    pending_proposals: HashMap<String, u32>,
    /// Pane id -> ticks since an omp pane settled with no proposal the tracker can read. A
    /// plan review still on screen when the count ends becomes an inbox card.
    review_watch: HashMap<String, u32>,
    proposal_cache: HashMap<String, CachedProposals>,
    pending_panes: HashSet<String>,
    exit_scans: HashMap<String, CachedExit>,
    /// Pane id -> transcript path and length at the last info-card check that read
    /// the run as still going.
    stalled_info: HashMap<String, (PathBuf, u64)>,
    /// Pane id -> the reply an info-card check held because omp will start the next turn itself.
    held_info: HashMap<String, HeldReply>,
    /// Pane id -> transcript path and length when a capture last showed omp's wait or
    /// retry row, and when it did.
    paused_info: HashMap<String, (PathBuf, u64, Instant)>,
    /// Pane id -> last snapshot and transcript of every pane where omp itself runs, so a
    /// pane that disappears can still have its session audited.
    seen: HashMap<String, (tmux::Pane, PathBuf)>,
    /// Panes whose gone-pane close ran but whose session audit has not yet succeeded.
    /// A retried audit must not sweep the information cards its first run raised.
    audit_pending: HashSet<String>,
    /// Launch commands already relaunched once after a no-model start. A repeat start of the same
    /// command raises a card instead (see `recover_no_model_launch`).
    relaunched: HashSet<String>,
    /// Launches seen running omp with no session yet, keyed by their shell command (see
    /// `watch_startup`). A window that dies inside `STARTUP_WINDOW` with omp's SQLITE_BUSY
    /// startup crash is relaunched after a backoff (see `recover_dead_startup`).
    startup: HashMap<String, Startup>,
    /// Pane id -> the launch command its window runs, so a watched pane is claimed once.
    startup_panes: HashMap<String, String>,
    #[cfg(test)]
    pending_ask_reads: usize,
    #[cfg(test)]
    proposal_reads: usize,
}
struct CachedAsk {
    path: PathBuf,
    length: u64,
    call: Option<omp::AskCall>,
}

struct CachedProposals {
    path: PathBuf,
    length: u64,
    proposals: Vec<omp::Propose>,
}

/// One audit of a pane whose omp process is gone: the transcript it ran and its
/// length, so an unchanged file is not parsed again on later polls.
struct CachedExit {
    path: PathBuf,
    length: u64,
}

/// A launch seen running omp before its session existed. `command` is the shell command a
/// relaunch repeats, `pane` the window running the current attempt (its snapshot keeps the pid
/// whose omp log names the crash), and `pending` the window a relaunch just opened, which the
/// next poll claims. `seen` is when the current attempt's window first appeared.
struct Startup {
    command: String,
    cwd: String,
    session: String,
    tries: u8,
    seen: Instant,
    pane: Option<tmux::Pane>,
    pending: Option<String>,
    due: Option<Instant>,
}

/// How long after a launch window first appears its disappearance still counts as a startup
/// death. Load can stretch omp's SQLite busy timeouts into tens of seconds before it gives up.
const STARTUP_WINDOW: Duration = Duration::from_secs(60);

/// Delays before each relaunch of a launch that died at startup. A launch that dies again after
/// the last one raises a card instead of retrying forever.
const STARTUP_BACKOFF: [u64; 4] = [1, 2, 4, 8];

/// Spread added to each delay so launches retrying together do not open windows in lockstep.
const STARTUP_JITTER_MS: u64 = 400;

/// A finished reply whose card waits because omp starts the session's next turn itself.
/// It keeps the transcript version the reply was read from, and whether the goal was
/// active then. Later polls recheck only the hold while the file stays unchanged.
struct HeldReply {
    path: PathBuf,
    length: u64,
    goal: bool,
}

/// Outcome of one tick: how many events were written. The caller broadcasts a
/// queue change when it is above zero.
pub struct TickReport {
    pub written: usize,
}

impl Tracker {
    pub fn from_db(db: &Db) -> crate::db::Result<Self> {
        let pending_panes = db.unresolved_panes()?;
        Ok(Self {
            states: HashMap::new(),
            pending_ask_ids: HashMap::new(),
            pending_ask_cache: HashMap::new(),
            pending_proposals: HashMap::new(),
            review_watch: HashMap::new(),
            proposal_cache: HashMap::new(),
            pending_panes,
            exit_scans: HashMap::new(),
            stalled_info: HashMap::new(),
            held_info: HashMap::new(),
            paused_info: HashMap::new(),
            seen: HashMap::new(),
            audit_pending: HashSet::new(),
            relaunched: HashSet::new(),
            startup: HashMap::new(),
            startup_panes: HashMap::new(),
            #[cfg(test)]
            pending_ask_reads: 0,
            #[cfg(test)]
            proposal_reads: 0,
        })
    }

    fn refresh_ask_cache(&mut self, pane: &tmux::Pane) {
        let Some(path) = omp::transcript_path(pane) else {
            self.pending_ask_cache.remove(&pane.id);
            return;
        };
        let Ok(length) = fs::metadata(&path).map(|metadata| metadata.len()) else {
            self.pending_ask_cache.remove(&pane.id);
            return;
        };
        let unchanged = self
            .pending_ask_cache
            .get(&pane.id)
            .is_some_and(|cached| cached.path == path && cached.length == length);
        if unchanged {
            return;
        }
        #[cfg(test)]
        {
            self.pending_ask_reads += 1;
        }
        let Ok(call) = omp::pending_ask(&path) else {
            self.pending_ask_cache.remove(&pane.id);
            return;
        };
        self.pending_ask_cache.insert(
            pane.id.clone(),
            CachedAsk { path, length, call },
        );
    }

    fn refresh_proposal_cache(&mut self, pane: &tmux::Pane) -> bool {
        let Some(path) = omp::transcript_path(pane) else {
            self.proposal_cache.remove(&pane.id);
            return false;
        };
        let Ok(length) = fs::metadata(&path).map(|metadata| metadata.len()) else {
            self.proposal_cache.remove(&pane.id);
            return false;
        };
        if self
            .proposal_cache
            .get(&pane.id)
            .is_some_and(|cached| cached.path == path && cached.length == length)
        {
            return false;
        }
        #[cfg(test)]
        {
            self.proposal_reads += 1;
        }
        let Ok(proposals) = omp::proposes(&path) else {
            self.proposal_cache.remove(&pane.id);
            return false;
        };
        let previous = self
            .proposal_cache
            .get(&pane.id)
            .filter(|cached| cached.path == path)
            .and_then(|cached| cached.proposals.last());
        let gained = proposals
            .last()
            .is_some_and(|proposal| previous.is_none_or(|previous| proposal != previous));
        self.proposal_cache.insert(
            pane.id.clone(),
            CachedProposals {
                path,
                length,
                proposals,
            },
        );
        gained
    }

    /// A pane whose omp process is gone while its shell survives. Audit its session
    /// once per transcript version (see [`audit_ended_session`]). `seen_live` means the
    /// tracker read this transcript while omp ran in the pane. A breadcrumb counts only
    /// for its own pane, and a reply that the user already dealt with under an earlier pane
    /// id keeps its verdict across a restart. False means retry next tick.
    #[allow(clippy::too_many_arguments)]
    fn audit_exited_pane(
        &mut self,
        db: &Db,
        pane: &tmux::Pane,
        panes: &[tmux::Pane],
        path: PathBuf,
        length: u64,
        seen_live: bool,
        written: &mut usize,
    ) -> bool {
        if self
            .exit_scans
            .get(&pane.id)
            .is_some_and(|cached| cached.path == path && cached.length == length)
        {
            return true;
        }
        if !audit_ended_session(db, pane, panes, &path, seen_live, written) {
            return false;
        }
        self.exit_scans.insert(pane.id.clone(), CachedExit { path, length });
        true
    }

    /// Audit the session of a pane that disappeared, once, from the transcript the pane
    /// last showed while omp ran in it. A pane closed from one of its cards adds nothing.
    /// False means retry next tick.
    fn audit_gone_pane(
        &self,
        db: &Db,
        pane: &str,
        panes: &[tmux::Pane],
        live: &HashSet<PathBuf>,
        written: &mut usize,
    ) -> bool {
        let Some((snapshot, path)) = self.seen.get(pane) else {
            return true;
        };
        if live.contains(path) {
            return true;
        }
        // `close` holds the pane lock from `kill-pane` until its swipe is recorded.
        let pane_mutex = pane_lock(db, pane);
        let _pane_guard = pane_mutex.lock().unwrap();
        match db.pane_closed_since(pane, events::now_ms() - 60_000) {
            Ok(true) => true,
            Ok(false) => audit_ended_session(db, snapshot, panes, path, true, written),
            Err(_) => false,
        }
    }

    /// One poll. `tmux::list_panes`, classify each omp pane, and on a transition:
    /// - `-> Asking`: read `omp::pending_ask`; insert an ask card
    ///   (id `ask:<pane>:<tool_call_id>`, options from the call, situation = last assistant text).
    /// - `Asking -> anything`: swipe every queued ask card of the pane as done,
    ///   reason `answered in pane` plus the selection from `omp::ask_result` when present.
    /// - `Working -> Waiting`: insert an info card (id `done:<pane>:<assistant entry id>`)
    ///   only when the run stopped, read from the transcript's last assistant message
    ///   (`omp::turn_end`), and swipe older queued info cards of the same transcript as done,
    ///   reason `superseded`. omp shows `π >` for every settled run and for a run that
    ///   only waits on background jobs, so the title alone cannot tell a stop. A `stop`
    ///   reply earns a card; an `error` stop earns a `Stopped with error` card with level
    ///   `error`; an `aborted` turn (an interrupt) earns none. A mid-turn message, a
    ///   working row that shows a background-job wait or auto-retry (`omp::run_paused`,
    ///   read on three captures because omp redraws the row on every spinner tick), or a
    ///   reply followed by a delivered background-job result (`async-result`) or
    ///   supervised-process exit (`launch-completion`) means the run continues. Check
    ///   again on later polls. omp drops the wait row when a job finishes, seconds before
    ///   its result reaches the transcript. A reply last seen with that row waits
    ///   `WAIT_ROW_GRACE` while the transcript stays unchanged. Replies without a status
    ///   line also wait when omp starts the next turn itself. This occurs while the session
    ///   owns a supervised process that reports its exit (`omp::service_wake_pending`), or
    ///   for `GOAL_CONTINUATION_GRACE` after a transcript update during an active goal
    ///   (`omp::goal_active`). Later polls check those holds until the transcript changes.
    ///   When the reply is
    ///   a final report (opens with a `*_STATUS: complete|agent-done|incomplete` line, see
    ///   `omp::final_report`), the card body is the report; a report written before a
    ///   background wait carries over, followed by the closing reply. A reply without a
    ///   status line is titled with its first non-empty line and has the reply as body.
    ///   A pane first seen Waiting gets the same check, so a short run whose Working
    ///   window fell between polls still reports; the card id makes the check idempotent.
    ///   A new final report from an investigation whose step moved under Action waits on
    ///   its card: the tracker never types a plan into a finished session.
    ///   A reply keeps one card across pane ids: when tmux restarts and omp resumes under
    ///   a new pane id, an already-handled reply stays handled. A card closed because its
    ///   pane exited may return. A pane's omp breadcrumb counts only when it was written
    ///   after the pty appeared or the pane's omp started with `--resume` or `--restore`.
    /// - A Waiting to Working or Asking transition records `done` on unresolved info cards
    ///   from that pane instance with reason `resumed in pane`.
    /// - A pane that stays Waiting checks its transcript again after it grows.
    ///   The new reply replaces the older card.
    /// - omp gone from a pane whose shell survives (title and `pane_current_command` no
    ///   longer omp): the session is audited once per transcript version with the
    ///   outcomes of `audit_ended_session`. A pane omp was never seen running in reads
    ///   its breadcrumb and can raise only `Unreported:`.
    /// - When a pane disappears, its asks and plans close `pane exited`. Its session is
    ///   audited once from the transcript it last showed while omp ran, with the outcomes
    ///   of `audit_ended_session`, except when one of its cards closed the pane. A pane
    ///   that vanishes alone, such as a closed window, also closes its queued and deferred
    ///   information cards. When several panes vanish in one tick, or the tmux server dies,
    ///   information cards stay queued. Unread reports survive a tmux server death. Finding
    ///   cards are never swept.
    /// - Plan proposals from the transcript add a card only while the review overlay is open.
    ///   The tracker completes it after the overlay closes or supersedes it when a newer proposal appears.
    ///
    /// Non-omp panes are ignored.
    pub fn tick(&mut self, db: &Db) -> TickReport {
        let Ok(panes) = tmux::list_panes() else {
            return TickReport { written: 0 };
        };
        let present = panes
            .iter()
            .map(|pane| pane.id.as_str())
            .collect::<HashSet<_>>();
        // One scan per tick names the panes that can have plan cards to finish.
        let unresolved_panes = db.unresolved_panes().ok();
        let mut written = 0;
        let mut failed_restored_panes = HashSet::new();
        let mut exited: Vec<(&tmux::Pane, Option<PathBuf>, bool)> = Vec::new();
        let mut live_transcripts = HashSet::new();
        self.watch_startup(&panes);
        self.recover_dead_startup(&present, db, &mut written);
        self.fire_startup_retries();
        for pane in &panes {
            let state = omp::classify(&pane.title);
            let previous = self.states.get(&pane.id).copied();
            if state == PaneState::Asking {
                self.refresh_ask_cache(pane);
            } else {
                self.pending_ask_cache.remove(&pane.id);
            }
            let proposal_changed = state != PaneState::Other && self.refresh_proposal_cache(pane);
            let ask = self
                .pending_ask_cache
                .get(&pane.id)
                .and_then(|cached| cached.call.as_ref().map(|call| (&cached.path, call)));
            if previous.is_none()
                && state != PaneState::Asking
                && self.pending_panes.contains(&pane.id)
                && !finish_asking(db, pane, None, &mut written)
            {
                failed_restored_panes.insert(pane.id.clone());
                continue;
            }
            let ask_changed = ask.is_some_and(|(_, call)| {
                self.pending_ask_ids.get(&pane.id) != Some(&call.tool_call_id)
            });
            if state == PaneState::Other {
                if previous == Some(PaneState::Asking)
                    && !finish_asking(db, pane, None, &mut written)
                {
                    continue;
                }
                if !finish_closed_plan_cards(db, unresolved_panes.as_ref(), pane, &mut written)
                    && self.pending_panes.contains(&pane.id)
                {
                    failed_restored_panes.insert(pane.id.clone());
                }
                self.pending_proposals.remove(&pane.id);
                self.proposal_cache.remove(&pane.id);
                if pane.command != "omp" {
                    let (path, seen_live) = match self.seen.get(&pane.id) {
                        Some((_, path)) => (Some(path.clone()), true),
                        None => (omp::transcript_path(pane), false),
                    };
                    exited.push((pane, path, seen_live));
                }
                self.states.remove(&pane.id);
                self.stalled_info.remove(&pane.id);
                self.held_info.remove(&pane.id);
                self.paused_info.remove(&pane.id);
                self.pending_ask_ids.remove(&pane.id);
                continue;
            }
            if pane.command == "omp"
                && let Some(path) = omp::transcript_path(pane)
            {
                if previous != Some(state)
                    || self.seen.get(&pane.id).is_none_or(|(_, seen)| *seen != path)
                {
                    self.seen.insert(pane.id.clone(), (pane.clone(), path.clone()));
                }
                live_transcripts.insert(path);
            }
            if pane.command == "omp"
                && state == PaneState::Waiting
                && recover_no_model_launch(db, pane, &mut self.relaunched, &mut written)
            {
                self.states.remove(&pane.id);
                continue;
            }
            // A plan review can open with no proposal the tracker can read, so a pane that
            // settles without one gets a short watch for a review it fails to turn into a card.
            if pane.command != "omp" || state != PaneState::Waiting {
                self.review_watch.remove(&pane.id);
            } else if previous != Some(PaneState::Waiting)
                && self.proposal_cache.get(&pane.id).is_none_or(|cached| cached.proposals.is_empty())
            {
                self.review_watch.entry(pane.id.clone()).or_insert(0);
            }
            if let Some(ticks) = self.review_watch.get_mut(&pane.id) {
                *ticks += 1;
                if *ticks >= 10 {
                    self.review_watch.remove(&pane.id);
                    report_unreadable_plan_review(db, pane, &mut written);
                }
            }
            if proposal_changed {
                self.pending_proposals.insert(pane.id.clone(), 0);
            }
            if let Some(tries) = self.pending_proposals.get_mut(&pane.id) {
                let handled = self
                    .proposal_cache
                    .get(&pane.id)
                    .and_then(|cached| Some((&cached.path, cached.proposals.last()?)))
                    .is_some_and(|(path, proposal)| add_plan_card(db, pane, path, proposal, &mut written));
                if handled {
                    self.pending_proposals.remove(&pane.id);
                } else {
                    *tries += 1;
                    if *tries >= 10 {
                        self.pending_proposals.remove(&pane.id);
                        report_unreadable_plan_review(db, pane, &mut written);
                    }
                }
            } else {
                finish_closed_plan_cards(db, unresolved_panes.as_ref(), pane, &mut written);
            }

            if previous.is_none()
                && state == PaneState::Asking
                && let Some((_, call)) = ask
                && !finish_asking(db, pane, Some(&call.tool_call_id), &mut written)
            {
                if self.pending_panes.contains(&pane.id) {
                    failed_restored_panes.insert(pane.id.clone());
                }
                continue;
            }
            if previous != Some(state) || ask_changed {
                let succeeded = match (previous, state) {
                    (_, PaneState::Asking) => {
                        if previous == Some(PaneState::Asking)
                            && !finish_asking(db, pane, None, &mut written)
                        {
                            false
                        } else {
                            let resumed = if previous == Some(PaneState::Waiting) {
                                finish_resumed_cards(db, pane, &mut written)
                            } else {
                                true
                            };
                            resumed && match ask {
                                Some((path, call)) => {
                                    add_ask_card(db, pane, path, call, &mut written)
                                }
                                None => false,
                            }
                        }
                    }
                    (Some(PaneState::Asking), _) => finish_asking(db, pane, None, &mut written),
                    (Some(PaneState::Waiting), PaneState::Working) => {
                        finish_resumed_cards(db, pane, &mut written)
                    }
                    (Some(PaneState::Working) | None, PaneState::Waiting) => {
                        add_info_card(
                            db,
                            pane,
                            &panes,
                            &mut self.stalled_info,
                            &mut self.held_info,
                            &mut self.paused_info,
                            &mut written,
                        )
                    }
                    _ => true,
                };
                if !succeeded {
                    if self.pending_panes.contains(&pane.id) {
                        failed_restored_panes.insert(pane.id.clone());
                    }
                    continue;
                }
            }
            if state == PaneState::Waiting && previous == Some(PaneState::Waiting) {
                add_info_card(
                    db,
                    pane,
                    &panes,
                    &mut self.stalled_info,
                    &mut self.held_info,
                    &mut self.paused_info,
                    &mut written,
                );
            }
            if state == PaneState::Asking && (previous != Some(state) || ask_changed) {
                if let Some((_, call)) = ask {
                    self.pending_ask_ids
                        .insert(pane.id.clone(), call.tool_call_id.clone());
                }
            } else if state != PaneState::Asking {
                self.pending_ask_ids.remove(&pane.id);
            }
            self.states.insert(pane.id.clone(), state);
        }
        self.pending_panes.retain(|pane| {
            !present.contains(pane.as_str()) || failed_restored_panes.contains(pane)
        });

        let gone = self
            .states
            .keys()
            .chain(self.pending_panes.iter())
            .chain(self.stalled_info.keys())
            .chain(self.held_info.keys())
            .chain(self.paused_info.keys())
            .chain(self.seen.keys())
            .filter(|pane| !present.contains(pane.as_str()))
            .cloned()
            .collect::<HashSet<_>>();
        // One pane gone while tmux still lists panes means its window was closed by hand.
        // An empty listing means the tmux server died. Unread reports must survive that.
        let individual = gone.len() == 1 && !panes.is_empty();
        for pane in gone {
            self.pending_ask_cache.remove(&pane);
            self.stalled_info.remove(&pane);
            self.held_info.remove(&pane);
            self.paused_info.remove(&pane);
            self.pending_proposals.remove(&pane);
            self.review_watch.remove(&pane);
            self.proposal_cache.remove(&pane);
            // Information cards are swept once per vanish. A retried audit skips the sweep,
            // which keeps the card its first run raised.
            let close_info = individual && !self.audit_pending.contains(&pane);
            if finish_gone(db, &pane, close_info, &mut written) {
                self.audit_pending.insert(pane.clone());
                self.states.remove(&pane);
                self.pending_ask_ids.remove(&pane);
                self.pending_panes.remove(&pane);
                if self.audit_gone_pane(db, &pane, &panes, &live_transcripts, &mut written) {
                    self.seen.remove(&pane);
                    self.audit_pending.remove(&pane);
                }
            }
        }
        for (pane, path, seen_live) in exited {
            let Some(path) = path else {
                self.seen.remove(&pane.id);
                continue;
            };
            if live_transcripts.contains(&path) {
                self.seen.remove(&pane.id);
                continue;
            }
            if let Some(length) = fs::metadata(&path).ok().map(|metadata| metadata.len()) {
                if self.audit_exited_pane(db, pane, &panes, path, length, seen_live, &mut written) {
                    self.seen.remove(&pane.id);
                }
            } else {
                self.seen.remove(&pane.id);
            }
        }
        TickReport { written }
    }
}


/// Startup launches: omp can die before it writes a session, which used to leave nothing behind.
impl Tracker {
    /// Remember every pane that runs omp with no session yet. A triage launch is `omp` with flags,
    /// so a bare `omp` stays the operator's own launch. A window a relaunch opened is claimed here,
    /// which is where its pid arrives for the log check in `recover_dead_startup`.
    fn watch_startup(&mut self, panes: &[tmux::Pane]) {
        let now = Instant::now();
        for pane in panes {
            if pane.command != "omp" {
                continue;
            }
            if omp::transcript_path(pane).is_some_and(|path| path.exists()) {
                if let Some(command) = self.startup_panes.remove(&pane.id) {
                    self.startup.remove(&command);
                }
                continue;
            }
            if let Some(command) = self
                .startup
                .iter()
                .find(|(_, entry)| entry.pending.as_deref() == Some(pane.id.as_str()))
                .map(|(command, _)| command.clone())
            {
                let entry = self.startup.get_mut(&command).expect("found just above");
                entry.pane = Some(pane.clone());
                entry.pending = None;
                entry.seen = now;
                self.startup_panes.insert(pane.id.clone(), command);
                continue;
            }
            if self.startup_panes.contains_key(&pane.id) {
                continue;
            }
            let Some(command) = launch_command(pane) else {
                continue;
            };
            self.startup.insert(
                command.clone(),
                Startup {
                    command: command.clone(),
                    cwd: pane.cwd.clone(),
                    session: pane.session.clone(),
                    tries: 0,
                    seen: now,
                    pane: Some(pane.clone()),
                    pending: None,
                    due: None,
                },
            );
            self.startup_panes.insert(pane.id.clone(), command);
        }
    }

    /// Settle watched launches whose window vanished before a session existed. Only omp's own
    /// SQLITE_BUSY log entry makes a launch safe to repeat, so a launch that failed for another
    /// reason keeps the old silent behaviour. Relaunches follow `STARTUP_BACKOFF`; one that dies
    /// again after the last backoff raises a card.
    fn recover_dead_startup(&mut self, present: &HashSet<&str>, db: &Db, written: &mut usize) {
        let now = Instant::now();
        let settled: Vec<String> = self
            .startup
            .iter()
            .filter(|(_, entry)| match (&entry.pane, &entry.pending) {
                (Some(pane), _) => !present.contains(pane.id.as_str()),
                (None, Some(pending)) => !present.contains(pending.as_str()),
                (None, None) => false,
            })
            .map(|(command, _)| command.clone())
            .collect();
        for command in settled {
            let Some(mut entry) = self.startup.remove(&command) else {
                continue;
            };
            if let Some(pending) = entry.pending.take() {
                eprintln!(
                    "triage: relaunched window {pending} for {} never appeared",
                    truncate_chars(command, 80)
                );
                continue;
            }
            let Some(pane) = entry.pane.take() else {
                continue;
            };
            self.startup_panes.remove(&pane.id);
            if omp::transcript_path(&pane).is_some_and(|path| path.exists()) {
                continue;
            }
            let young = now.saturating_duration_since(entry.seen) < STARTUP_WINDOW;
            if !young || self.relaunched.contains(&command) || !omp::startup_busy(pane.pid) {
                continue;
            }
            if usize::from(entry.tries) >= STARTUP_BACKOFF.len() {
                eprintln!(
                    "triage: {} died at startup {} times; raising a card",
                    pane.id, entry.tries
                );
                queue_startup_card(db, &pane, &entry, written);
                continue;
            }
            let delay = startup_delay(&command, entry.tries);
            entry.tries += 1;
            entry.seen = now;
            entry.due = Some(now + delay);
            eprintln!(
                "triage: {} died at startup with SQLITE_BUSY; relaunching in {} ms",
                pane.id,
                delay.as_millis()
            );
            self.startup.insert(command, entry);
        }
        self.startup.retain(|_, entry| {
            if entry.due.is_some() {
                return true;
            }
            let window = now.saturating_duration_since(entry.seen) < STARTUP_WINDOW;
            match (&entry.pane, &entry.pending) {
                (Some(pane), _) => window && present.contains(pane.id.as_str()),
                (None, Some(pending)) => window && present.contains(pending.as_str()),
                (None, None) => false,
            }
        });
    }

    /// Open the replacement window for every relaunch whose backoff has elapsed. The new pane is
    /// claimed by `watch_startup` on the next poll, which reads the pid its omp log is named by.
    fn fire_startup_retries(&mut self) {
        let now = Instant::now();
        let due: Vec<String> = self
            .startup
            .iter()
            .filter(|(_, entry)| entry.due.is_some_and(|due| due <= now))
            .map(|(command, _)| command.clone())
            .collect();
        for command in due {
            let Some(mut entry) = self.startup.remove(&command) else {
                continue;
            };
            entry.due = None;
            entry.seen = now;
            match tmux::new_window(&entry.session, &entry.cwd, &entry.command) {
                Ok(pane) => {
                    eprintln!("triage: relaunched {} as {pane}", truncate_chars(command.clone(), 80));
                    entry.pending = Some(pane);
                    self.startup.insert(command, entry);
                }
                Err(error) => eprintln!("triage: relaunch of {command} failed: {error}"),
            }
        }
    }
}

/// Card actions for a pane run one at a time. Lock order is pane, then card. The tracker takes
/// a pane lock before any card lock only to audit a gone pane.
fn pane_lock(db: &Db, pane: &str) -> std::sync::Arc<std::sync::Mutex<()>> {
    db.answer_lock(&format!("pane:{pane}"))
}

/// The lock a card action takes first. A session card locks by its engine's session id, and a
/// card with no session locks its pane.
fn target_lock(db: &Db, card: &Card) -> Option<std::sync::Arc<std::sync::Mutex<()>>> {
    if let Some(sid) = ompsdk::session_id(card) {
        return Some(db.answer_lock(&format!("ompsdk:{sid}")));
    }
    if let Some(sid) = dsh_track::session_id(card) {
        return Some(db.answer_lock(&format!("dsh:{sid}")));
    }
    card.source.pane.as_deref().map(|pane| pane_lock(db, pane))
}

/// Execute an answer for a queued card without exposing image-handoff state.
#[allow(dead_code)] // Retains the original five-argument caller contract.
pub fn answer(
    db: &Db,
    card: &Card,
    req: &AnswerReq,
    launch: &Launch,
    image: Option<&Upload>,
) -> Result<(), String> {
    let mut image_may_be_handed_off = false;
    answer_with_image_handoff(
        db,
        card,
        req,
        launch,
        image,
        &mut image_may_be_handed_off,
    )
}

/// Execute an answer for a queued card.
/// - ask: re-capture the pane, require `omp::classify(title) == Asking` and a parsed
///   dialog cursor; move with Down/Up to `option` (or to the last row for `text`,
///   then type the text), press Enter, re-capture and require the dialog gone.
///   Record the swipe with reason `typed`. Any mismatch returns Err and writes nothing.
/// - info: swipe done.
/// - A plan answer requires a queued card and an open review overlay. It sends Enter for approval. For a refine it confirms the overlay's `Refine plan` row when the review offers one, else it sends Escape; once the overlay closes it sends the note as literal text, and stores the choice in the swipe.
///
/// `launch` names the harness, tmux session, model and thinking level a launched session uses.
/// Sets the flag before an image may be handed off to a launch destination.
pub(crate) fn answer_with_image_handoff(
    db: &Db,
    card: &Card,
    req: &AnswerReq,
    launch: &Launch,
    image: Option<&Upload>,
    image_may_be_handed_off: &mut bool,
) -> Result<(), String> {
    if card.record_only {
        // Typed words are open work, which a gate decision cannot carry.
        if card.gate.is_some() && [&req.text, &req.note].into_iter().flatten().any(|words| !words.trim().is_empty()) {
            return answer_gated_with_words(db, card, req, launch);
        }
        return answer_record_only(db, card, req, launch);
    }
    let target_mutex = target_lock(db, card);
    let _target_guard = target_mutex.as_ref().map(|mutex| mutex.lock().unwrap());
    match card.kind {
        Kind::Ask => answer_ask(db, card, req, launch),
        Kind::Finding => answer_finding(db, card, req, launch, image, image_may_be_handed_off),
        Kind::Plan => answer_plan(db, card, req, launch),
        Kind::Info => {
            let answer_lock = db.answer_lock(&card.id);
            let _answer_guard = answer_lock.lock().unwrap();
            let swipe = db
                .card(&card.id)
                .map_err(|error| error.to_string())?
                .and_then(|(_, swipe)| swipe);
            if !queued_for_answer(swipe.as_ref()) {
                return Err("card is not queued".to_owned());
            }
            if record_swipe(
                db,
                &card.id,
                "done",
                req.option,
                req.text.clone(),
                req.note.clone(),
                None,
            ) {
                Ok(())
            } else {
                Err("could not record swipe".to_owned())
            }
        }
    }
}

/// How a new omp window starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start<'a> {
    /// omp goal mode with an objective that names the brief file.
    Goal,
    /// Read-only plan mode through a per-run config overlay; the plan comes back as a card.
    Plan,
    /// `--plan-yolo`. omp approves the plan itself and hands it to this execution model, which
    /// is the launch's choice, else the daemon's `--executor`, else omp's `smol` role. The
    /// effort names the execution model's own level: omp appends it to the selector.
    PlanInto(Option<&'a str>, Option<&'a str>),
}

/// The mode of a launch that names none, on omp and ompsdk.
pub const DEFAULT_MODE: &str = "plan-into";

impl<'a> Start<'a> {
    /// Read the `mode` of a launch route. A missing mode is `DEFAULT_MODE`, Plan into on every
    /// engine. A plan-into start that names no execution model takes the launch's `executor`.
    pub fn parse(
        mode: Option<&str>,
        launch: &'a Launch,
        executor: Option<&'a str>,
        executor_thinking: Option<&'a str>,
    ) -> Result<Self, String> {
        let mode = mode.unwrap_or(DEFAULT_MODE);
        let start = match mode {
            "goal" => Self::Goal,
            "plan" => Self::Plan,
            "plan-into" => {
                // dsh pins its own routes. An omp launch's executor never fills in for it.
                let fallback = (launch.engine != Engine::Dsh).then_some(launch.executor.as_deref()).flatten();
                return Ok(Self::PlanInto(executor.or(fallback), executor_thinking));
            }
            _ => return Err("unknown mode".to_owned()),
        };
        if executor.is_some() {
            return Err("executor needs mode plan-into".to_owned());
        }
        if executor_thinking.is_some() {
            return Err("executor thinking needs mode plan-into".to_owned());
        }
        Ok(start)
    }
}

/// What a launch asks the session to do. A task changes only the direction text its brief
/// carries. The mode, a `Start`, decides how the session starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Investigate,
    Fix,
    Act,
}

impl Task {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "investigate" => Some(Self::Investigate),
            "fix" => Some(Self::Fix),
            "act" => Some(Self::Act),
            _ => None,
        }
    }

    /// The name the sheet shows. It titles the brief and fills the reply card's Task field.
    pub fn label(self) -> &'static str {
        match self {
            Self::Investigate => "Investigate",
            Self::Fix => "Fix",
            Self::Act => "Act",
        }
    }

    fn direction(self) -> &'static str {
        match self {
            Self::Investigate => INVESTIGATE_DIRECTION,
            Self::Fix => FIX_DIRECTION,
            Self::Act => ACT_DIRECTION,
        }
    }
}

/// The swipe text, brief title word and finding-pane identity of a launch. A plan names its
/// mode first. It stays ASCII so the tmux pane tag reads back the same under any locale.
fn launch_label(start: Start, task: Task) -> String {
    match start {
        Start::Goal => task.label().to_owned(),
        Start::Plan => format!("Plan + {}", task.label()),
        Start::PlanInto(..) => format!("Plan into + {}", task.label()),
    }
}

/// The task a finding option's label implies. A label that opens with "Investigate" asks for
/// an answer, and one that also names a fix fixes it. Every other option carries out the action.
fn option_task(label: &str) -> Task {
    let label = label.trim_start().to_lowercase();
    if !label.starts_with("investigate") {
        Task::Act
    } else if label.contains("fix") {
        Task::Fix
    } else {
        Task::Investigate
    }
}

/// The start a finding answer names. The same body approves a plan card with an executor, so
/// only plan-into reads the executor fields.
fn answer_start<'a>(req: &'a AnswerReq, launch: &'a Launch) -> Result<Start<'a>, String> {
    Ok(match Start::parse(req.mode.as_deref(), launch, None, None)? {
        Start::PlanInto(executor, _) => Start::PlanInto(
            req.executor.as_deref().or(executor),
            req.executor_thinking.as_deref(),
        ),
        start => start,
    })
}

/// Launch an omp session for any card and resolve the card.
///
/// An ask or a plan stays queued for an hour with reason `investigating %N`, `planning %N`, or
/// `acting %N`, because its dialog or review is still open and waiting for its answer. Findings
/// and info cards finish with reason `launched %N`.
/// The session's final report comes back as an info card through the tracker. `start` says how
/// the session starts, and a plan-into start names the execution model its approved plan goes
/// to. `task` picks the direction the brief carries. `new_window` opens an omp window for the
/// brief instead of typing it into the card's waiting pane.
#[allow(clippy::too_many_arguments)]
pub fn dispatch(
    db: &Db,
    card: &Card,
    start: Start,
    task: Task,
    note: Option<&str>,
    launch: &Launch,
    image: Option<&Upload>,
    new_window: bool,
) -> Result<(), String> {
    let target_mutex = target_lock(db, card);
    let _target_guard = target_mutex.as_ref().map(|mutex| mutex.lock().unwrap());
    let answer_lock = db.answer_lock(&card.id);
    let _answer_guard = answer_lock.lock().unwrap();
    let swipe = db
        .card(&card.id)
        .map_err(|error| error.to_string())?
        .and_then(|(_, swipe)| swipe);
    if !queued_for_answer(swipe.as_ref()) {
        return Err("card is not queued".to_owned());
    }
    let path = write_brief(
        db,
        dispatch_brief(card, start, task, note),
    )?;
    let pane = crate::metrics::launched(launch, start, task, launch_brief(db, card, launch, &path, start, image, new_window, None, task == Task::Investigate))?;
    let label = launch_label(start, task);
    let recorded = if matches!(card.kind, Kind::Ask | Kind::Plan) {
        let doing = match start {
            Start::Plan | Start::PlanInto(..) => "planning",
            Start::Goal if task == Task::Investigate => "investigating",
            // A fix launch ships work, so it reads like Act in the deferred card's reason.
            Start::Goal => "acting",
        };
        db.swipe(&Swipe {
            card: card.id.clone(),
            action: "later".to_owned(),
            option: None,
            text: Some(label),
            note: note.map(str::to_owned),
            draft: None,
            until_ms: Some(events::now_ms() + 60 * 60 * 1000),
            reason: Some(format!("{doing} {pane}")),
            at_ms: events::now_ms(),
        })
        .is_ok()
    } else {
        record_swipe(
            db,
            &card.id,
            "done",
            None,
            Some(label),
            note.map(str::to_owned),
            Some(format!("launched {pane}")),
        )
    };
    if recorded {
        end_gate(card, launch);
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Send `text` to the card's own session as its next prompt. The text goes out unchanged. Triage
/// adds no brief file and no report format. An omp pane that is waiting takes it, and so do
/// ompsdk and dsh sessions. `model` moves the session to that model first.
pub fn next_prompt(db: &Db, card: &Card, launch: &Launch, text: &str, model: Option<&str>) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("prompt is empty".to_owned());
    }
    if blocked_command_prefix(text) {
        return Err("text starts with a blocked command prefix".to_owned());
    }
    let target_mutex = target_lock(db, card);
    let _target_guard = target_mutex.as_ref().map(|mutex| mutex.lock().unwrap());
    let answer_lock = db.answer_lock(&card.id);
    let _answer_guard = answer_lock.lock().unwrap();
    let swipe = db.card(&card.id).map_err(|error| error.to_string())?.and_then(|(_, swipe)| swipe);
    if !queued_for_answer(swipe.as_ref()) {
        return Err("card is not queued".to_owned());
    }
    if let Some(sid) = ompsdk::session_id(card) {
        return ompsdk_track::prompt(db, card, sid, launch, text, model);
    }
    if let Some(sid) = dsh_track::session_id(card) {
        return dsh_track::prompt(db, card, sid, launch, text, model);
    }
    let pane = card.source.pane.as_deref().ok_or_else(|| "card has no pane".to_owned())?;
    if let Some(model) = model {
        switch_pane_model(pane, model)?;
    }
    send(pane, text)?;
    if record_swipe(db, &card.id, "done", None, Some("Send next prompt".to_owned()), Some(text.to_owned()), Some(format!("prompted {pane}"))) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Why a session that is in a turn keeps its model.
pub(crate) const MID_TURN: &str = "the session is in a turn, and its model can change only between turns";
/// How long an omp pane gets to record a model switch.
const SWITCH_WAIT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 15 });

/// Move the omp session in `pane` to `model` by typing its `/switch` command. The probe on a live
/// pane showed one Enter runs a full selector and spells a partial one out, so the spelled command
/// gets a second Enter. The transcript's `model_change` entry is the only proof the switch took.
fn switch_pane_model(pane: &str, model: &str) -> Result<(), String> {
    let panes = tmux::list_panes().map_err(|error| error.to_string())?;
    let target = panes
        .iter()
        .find(|candidate| candidate.id == pane)
        .ok_or_else(|| "pane not found".to_owned())?;
    match omp::classify(&target.title) {
        PaneState::Other => Err("pane is not running omp".to_owned()),
        PaneState::Waiting => Ok(()),
        _ => Err(MID_TURN.to_owned()),
    }?;
    let screen = tmux::capture(pane, 60).map_err(|error| error.to_string())?;
    if !omp::editor_empty(&screen) {
        return Err("editor is not empty".to_owned());
    }
    let transcript = omp::transcript_path(target).ok_or_else(|| "pane has no transcript".to_owned())?;
    let from = std::fs::metadata(&transcript).map(|meta| meta.len()).unwrap_or(0);
    tmux::send_text(pane, &format!("/switch {model}")).map_err(|error| error.to_string())?;
    let started = Instant::now();
    let mut sent_again = false;
    loop {
        if omp::session_model(&transcript, from).map_err(|error| error.to_string())?.is_some() {
            return Ok(());
        }
        // The completion list may have taken the first Enter and spelled the selector out. Press Enter again once.
        if !sent_again && started.elapsed() > Duration::from_secs(1) {
            sent_again = true;
            let screen = tmux::capture(pane, 60).map_err(|error| error.to_string())?;
            if !omp::editor_empty(&screen) {
                tmux::send_keys(pane, &["Enter"]).map_err(|error| error.to_string())?;
            }
        }
        if started.elapsed() > SWITCH_WAIT {
            return Err(format!("omp did not switch to {model}"));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// The model the card's session runs on now, or None when triage cannot tell. An omp
/// session's transcript records each switch, and a dsh run's record holds its choice.
pub fn session_model(db: &Db, card: &Card) -> Option<String> {
    if let Some(sid) = ompsdk::session_id(card) {
        let path = ompsdk_track::transcript_of(sid)?;
        return omp::session_model(&path, 0).ok().flatten();
    }
    if let Some(sid) = dsh_track::session_id(card) {
        return dsh_track::model_of(db.path(), sid);
    }
    let pane = card.source.pane.as_deref()?;
    let panes = tmux::list_panes().ok()?;
    let target = panes.iter().find(|candidate| candidate.id == pane)?;
    let path = omp::transcript_path(target)?;
    omp::session_model(&path, 0).ok().flatten()
}

/// Acknowledge a card and close the tmux pane it came from, which exits the harness in it and
/// closes the window when the pane was its only one. The pane goes first, so a failed kill
/// leaves the card queued. Reason `closed %N`. A card with no pane, whose pane tmux no longer
/// finds, or whose pane no longer runs the card's session is acknowledged exactly like a plain
/// ack, because nothing of the card's is left to close.
pub fn close(db: &Db, card: &Card, note: Option<&str>) -> Result<(), String> {
    let target_mutex = target_lock(db, card);
    let _target_guard = target_mutex.as_ref().map(|mutex| mutex.lock().unwrap());
    let answer_lock = db.answer_lock(&card.id);
    let _answer_guard = answer_lock.lock().unwrap();
    let swipe = db
        .card(&card.id)
        .map_err(|error| error.to_string())?
        .and_then(|(_, swipe)| swipe);
    if !queued_for_answer(swipe.as_ref()) {
        return Err("card is not queued".to_owned());
    }
    if let Some(sid) = ompsdk::session_id(card) {
        return ompsdk_track::close(db, card, sid, note);
    }
    if let Some(sid) = dsh_track::session_id(card) {
        return dsh_track::close(db, card, sid, note);
    }
    let reason = match card.source.pane.as_deref() {
        Some(pane) if pane_runs_session(card, pane)? => match tmux::kill_pane(pane) {
            Ok(()) => Some(format!("closed {pane}")),
            Err(error) if tmux::pane_gone(&error) => None,
            Err(error) => return Err(error.to_string()),
        },
        _ => None,
    };
    if record_swipe(
        db,
        &card.id,
        "done",
        None,
        reason.is_some().then(|| "Close".to_owned()),
        note.map(str::to_owned),
        reason,
    ) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Whether tmux pane `id` still runs the omp session `card` came from. The pane's breadcrumb
/// must name a transcript among the card's refs, and the pane's foreground process must hold
/// that file open for writing. A pane id outlives its session. An omp started from the same
/// shell keeps the id, the tty and the cwd, and the breadcrumb still names the old session
/// while the new one starts. Only the open transcript tells the two apart.
fn pane_runs_session(card: &Card, id: &str) -> Result<bool, String> {
    let panes = tmux::list_panes().map_err(|error| error.to_string())?;
    Ok(panes.iter().find(|pane| pane.id == id).is_some_and(|pane| {
        pane.command == "omp"
            && omp::transcript_path(pane).is_some_and(|path| {
                card.refs.iter().any(|reference| Path::new(reference) == path) && pane.foreground_writes(&path)
            })
    }))
}

/// Opens the format file a report request names. The file says who is asking, because a
/// session that had no brief meets triage there for the first time.
const REPORT_FORMAT_INTRO: &str = "# Triage report format\n\nTriage is the inbox that tracks this session. It shows your last reply as a card. That card needs a final report in the shape below. A session that got no brief reads \"the brief\" and \"the card\" as what the user asked for in this session.\n\n";

/// Write the format file beside the database when its text is not current. The daemon calls
/// this at startup, because a session started outside triage reads the file with no request.
pub fn write_report_format(db: &Db) -> Result<PathBuf, String> {
    let path = db.path().with_file_name("report-format.md");
    // An in-memory database has no directory to write beside. It writes nothing.
    if db.path() == Path::new(":memory:") {
        return Ok(path);
    }
    let format = format!("{REPORT_FORMAT_INTRO}{ENVOY_STATUS_CONTRACT}{REPORT_STEP}");
    if fs::read_to_string(&path).ok().as_deref() != Some(format.as_str()) {
        fs::write(&path, format).map_err(|error| format!("report format: {error}"))?;
    }
    Ok(path)
}

/// The one line triage sends a session that owes a final report. The format sits in a file
/// beside the database, where the session reads it, which leaves a single line in the user's
/// pane instead of the rules. That line asks for nothing ahead of the report, because a
/// sentence ahead of the status line stops the reply from counting as a report.
fn report_request(db: &Db) -> Result<String, String> {
    let path = write_report_format(db)?;
    Ok(format!(
        "Triage, the inbox that tracks this session, needs a final report. Finish any open part of the task first, then reply with the report and put nothing ahead of it. Its first line is the `ENVOY_STATUS` line and its format is at {}.",
        path.display()
    ))
}

/// Type the request for the final report into the card's waiting pane and resolve the card.
pub fn request_report(db: &Db, card: &Card, launch: &Launch) -> Result<(), String> {
    if ompsdk::session_id(card).is_none() && dsh_track::session_id(card).is_none() && card.source.pane.is_none() {
        return Err("card has no pane".to_owned());
    }
    let target_mutex = target_lock(db, card);
    let _target_guard = target_mutex.as_ref().map(|mutex| mutex.lock().unwrap());
    let answer_lock = db.answer_lock(&card.id);
    let _answer_guard = answer_lock.lock().unwrap();
    let swipe = db.card(&card.id).map_err(|error| error.to_string())?.and_then(|(_, swipe)| swipe);
    if !card.report_due {
        return Err("final report was not requested for this card".to_owned());
    }
    if !queued_for_answer(swipe.as_ref()) {
        return Err("card is not queued".to_owned());
    }
    if let Some(sid) = ompsdk::session_id(card) {
        return ompsdk_track::request_report(db, card, sid, launch);
    }
    if let Some(sid) = dsh_track::session_id(card) {
        return dsh_track::request_report(db, card, sid, launch);
    }
    ask_for_report(db, card)?;
    let pane = card.source.pane.as_deref().unwrap_or_default();
    if record_swipe(db, &card.id, "done", None, Some("Request final report".to_owned()), None, Some(format!("report requested {pane}"))) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Hand an ompsdk or dsh card's session to a tmux window. Only a queued card takes it.
pub fn open_cli(db: &Db, card: &Card, launch: &Launch) -> Result<(), String> {
    let target_mutex = target_lock(db, card);
    let _target_guard = target_mutex.as_ref().map(|mutex| mutex.lock().unwrap());
    let answer_lock = db.answer_lock(&card.id);
    let _answer_guard = answer_lock.lock().unwrap();
    let swipe = db.card(&card.id).map_err(|error| error.to_string())?.and_then(|(_, swipe)| swipe);
    if !queued_for_answer(swipe.as_ref()) {
        return Err("card is not queued".to_owned());
    }
    if let Some(sid) = dsh_track::session_id(card) {
        return dsh_track::open_cli(db, card, sid, launch);
    }
    let sid = ompsdk::session_id(card).ok_or_else(|| "card has no ompsdk or dsh session".to_owned())?;
    ompsdk_track::open_cli(db, card, sid, launch)
}

/// Hand a live ompsdk CLI session to the pool. The poll resumes it once the CLI lets go of its lease.
pub fn hand_over(
    db: &Db,
    launch: &Launch,
    sid: &str,
    cwd: &str,
    title: &str,
    planning: bool,
    next: Option<String>,
) -> Result<(), String> {
    ompsdk_track::hand_over(db, launch, sid, cwd, title, planning, next)
}

/// Ask the card's session for the final report without changing the card. An omp pane must be
/// waiting. Anything else refuses and sends nothing.
fn ask_for_report(db: &Db, card: &Card) -> Result<(), String> {
    let request = report_request(db)?;
    let pane = card.source.pane.as_deref().ok_or_else(|| "card has no pane".to_owned())?;
    let panes = tmux::list_panes().map_err(|error| format!("report state: {error}"))?;
    if !panes.iter().any(|candidate| candidate.id == pane && omp::classify(&candidate.title) == PaneState::Waiting) {
        return Err("pane is not waiting".to_owned());
    }
    send(pane, &request)
}

/// Open a new window that resumes an ended session with `omp --restore`. A crashed or
/// killed run then continues with its todos and context instead of a fresh brief. The
/// window opens in the daemon's launch session at the pane's own cwd. The restored run's
/// next card supersedes this one. Reason `restored <pane>`.
pub fn restore(db: &Db, card: &Card, launch: &Launch) -> Result<(), String> {
    let answer_lock = db.answer_lock(&card.id);
    let _answer_guard = answer_lock.lock().unwrap();
    let swipe = db.card(&card.id).map_err(|error| error.to_string())?.and_then(|(_, swipe)| swipe);
    if !restorable(card) {
        return Err("card is not an ended-session card".to_owned());
    }
    if !queued_for_answer(swipe.as_ref()) {
        return Err("card is not queued".to_owned());
    }
    let transcript = card.refs.first().ok_or_else(|| "card has no transcript".to_owned())?;
    let id = session_id(transcript).ok_or_else(|| "no session id in transcript name".to_owned())?;
    let session = launch.session.as_deref().unwrap_or(DEFAULT_SESSION);
    let command = format!("omp --restore {}", shell_quote(&id));
    let pane = tmux::new_window(session, &workdir(&card.source.cwd)?, &command).map_err(|error| error.to_string())?;
    if record_swipe(db, &card.id, "done", None, Some("Restore run".to_owned()), None, Some(format!("restored {pane}"))) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// An `exited:` card (Unreported or Ended mid-turn, including a reloaded copy) whose
/// transcript names a session omp can restore.
fn restorable(card: &Card) -> bool {
    (card.id.starts_with("exited:") || card.id.starts_with("reload:exited:"))
        && card.kind == Kind::Info
        && card.refs.first().is_some_and(|path| session_id(path).is_some())
}

/// The session id omp names a transcript file by, after the timestamp:
/// `<iso timestamp>_<session id>.jsonl`.
fn session_id(path: &str) -> Option<String> {
    let name = path.rsplit('/').next()?.strip_suffix(".jsonl")?;
    let (_, id) = name.rsplit_once('_')?;
    uuid::Uuid::parse_str(id).ok().map(|_| id.to_owned())
}

/// Launch a session from free text. Returns the new omp pane id, or `ompsdk:<sid>` for an ompsdk session.
/// The session's asks and final report reach the inbox through the tracker like any other pane.
/// A plan launch starts in read-only plan mode and a plan-into launch hands its plan to the
/// execution model without review. Every other session
/// starts in goal mode with an objective that names the brief. `task` picks the direction the
/// brief carries.
pub fn start_session(
    db: &Db,
    prompt: &str,
    cwd: &str,
    launch: &Launch,
    start: Start,
    task: Task,
    image: Option<&Upload>,
) -> Result<String, String> {
    crate::metrics::launched(launch, start, task, launch_text(db, prompt, cwd, launch, start, image, || {
        session_brief(prompt, start, task)
    }))
}

/// Launch a session that dispatches free text the way a card is dispatched. The brief is about
/// `context`, `note` is the direction from the user, and `start` and `task` shape the brief the
/// way a card's dispatch does. `start` must be the start the mode parses to.
#[allow(clippy::too_many_arguments)]
pub fn dispatch_context(
    db: &Db,
    context: &str,
    task: Task,
    note: &str,
    cwd: &str,
    launch: &Launch,
    start: Start,
    image: Option<&Upload>,
) -> Result<String, String> {
    crate::metrics::launched(launch, start, task, launch_text(db, context, cwd, launch, start, image, || {
        context_brief(context, start, task, note)
    }))
}

/// Launch a brief written from free text in a new omp window or ompsdk session.
fn launch_text(
    db: &Db,
    text: &str,
    cwd: &str,
    launch: &Launch,
    start: Start,
    image: Option<&Upload>,
    brief: impl FnOnce() -> String,
) -> Result<String, String> {
    if text.trim().is_empty() {
        return Err("prompt is empty".to_owned());
    }
    if launch.engine == Engine::Ompsdk {
        launch_flags(launch.model.as_deref(), launch.thinking.as_deref())?;
        if let Start::PlanInto(executor, effort) = start {
            plan_into_choices(executor, effort)?;
        }
        let path = write_brief(db, brief())?;
        let title = text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default().trim();
        return ompsdk_track::launch_new(db, launch, cwd, &path, start, image, title);
    }
    // dsh runs a goal child on the execution group, or a read-only planner and then an executor.
    if launch.engine == Engine::Dsh {
        return launch_dsh(db, launch, cwd, start, image, false, || write_brief(db, brief()));
    }
    // Validate before writing the brief so a bad choice leaves nothing behind.
    launch_flags(launch.model.as_deref(), launch.thinking.as_deref())?;
    if let Start::PlanInto(executor, effort) = start {
        plan_into_choices(executor, effort)?;
    }
    let path = write_brief(db, brief())?;
    let command = omp_command(
        &path,
        launch.model.as_deref(),
        launch.thinking.as_deref(),
        start,
        image,
    )?;
    open_window(launch, cwd, &command)
}

/// The prompt a session gets for a brief. Every dispatch reads the brief, which holds the
/// direction and the report format.
fn dispatch_prompt(brief: &Path) -> String {
    format!("Read the brief at {} and carry it out.", brief.display())
}

/// How many characters of a brief's task an ompsdk prompt quotes.
const BRIEF_OPENING: usize = 1500;

/// The start of a brief's task, quoted after the prompt that names its file. A model gateway
/// that routes a turn by what the user's message asks for sees only that message, never the
/// file. Triage's own instructions describe no task and read as hard work whatever the task
/// is. The quote leaves them out.
fn brief_opening(brief: &Path) -> Result<String, String> {
    let mut text = fs::read_to_string(brief).map_err(|error| format!("could not read brief: {error}"))?;
    let end = ["\n## Instructions\n", ENVOY_STATUS_CONTRACT]
        .iter()
        .filter_map(|mark| text.find(mark))
        .min();
    text.truncate(end.unwrap_or(text.len()));
    // Fix goes first because its direction starts with Act's.
    for task in [Task::Fix, Task::Investigate, Task::Act] {
        text = text.replace(task.direction(), "");
    }
    Ok(format!(
        "\n\nThe brief's task:\n\n{}",
        truncate_chars(text.trim().to_owned(), BRIEF_OPENING)
    ))
}

fn mark_image_handoff(image: Option<&Upload>, handoff: &mut Option<&mut bool>) {
    if image.is_some()
        && let Some(handoff) = handoff.as_deref_mut()
    {
        *handoff = true;
    }
}

/// Start a dsh run and return the key its launch is recorded under, which the run's cards read
/// their trail back from. Every refusal comes before `brief` is written or a child starts. The
/// run lasts as long as its turns and gets a thread of its own. It posts a card when it ends.
fn launch_dsh(
    db: &Db,
    launch: &Launch,
    cwd: &str,
    start: Start,
    image: Option<&Upload>,
    read_only: bool,
    brief: impl FnOnce() -> Result<PathBuf, String>,
) -> Result<String, String> {
    let host = dsh_track::Host::of(db.path(), launch)?;
    let choices = dsh_launch_choices(launch, start)?;
    let brief = brief()?;
    let run = format!("dsh:{}", brief.file_stem().unwrap_or_default().to_string_lossy());
    let (cwd, key, image) = (PathBuf::from(cwd), run.clone(), image.map(|image| image.path.clone()));
    thread::spawn(move || dsh_track::launch(&host, &cwd, &brief, image.as_deref(), &key, &choices, read_only));
    Ok(run)
}

/// For omp, type into the source pane only when it waits for input. Otherwise open a new omp window in
/// the daemon's launch session and never take a window another launch left behind. A new
/// window starts in omp goal mode with an objective that names the brief, except a plan
/// dispatch, which starts in read-only plan mode, and a plan-into dispatch, which runs
/// `--plan-yolo` and hands the approved plan to the execution model. A waiting source pane
/// keeps its own modes and receives the brief as typed text, except that a plan-into dispatch
/// always opens a new window, because only launch flags turn plan-yolo on. A caller that asks
/// for `new_window` opens a window of its own instead.
#[allow(clippy::too_many_arguments)]
fn launch_brief(
    db: &Db,
    card: &Card,
    launch: &Launch,
    brief: &Path,
    start: Start,
    image: Option<&Upload>,
    new_window: bool,
    mut image_may_be_handed_off: Option<&mut bool>,
    read_only: bool,
) -> Result<String, String> {
    // A brief always starts a dsh session of its own, because no dsh child outlives its run.
    if launch.engine == Engine::Dsh {
        mark_image_handoff(image, &mut image_may_be_handed_off);
        return launch_dsh(db, launch, &workdir(&card.source.cwd)?, start, image, read_only, || Ok(brief.to_owned()));
    }
    // `new_window` opens a session of its own. A card's own ompsdk session is never resumed.
    if launch.engine == Engine::Ompsdk {
        mark_image_handoff(image, &mut image_may_be_handed_off);
        if new_window {
            return ompsdk_track::launch_new(db, launch, &workdir(&card.source.cwd)?, brief, start, image, &card.title);
        }
        return ompsdk_track::launch_brief(db, card, launch, brief, start, image);
    }
    let command = omp_command(
        brief,
        launch.model.as_deref(),
        launch.thinking.as_deref(),
        start,
        image,
    )?;
    let cwd = workdir(&card.source.cwd)?;
    mark_image_handoff(image, &mut image_may_be_handed_off);
    open_window(launch, &cwd, &command)
}

/// Open an omp window on `command`.
fn open_window(launch: &Launch, cwd: &str, command: &str) -> Result<String, String> {
    let session = launch.session.as_deref().unwrap_or(DEFAULT_SESSION);
    tmux::new_window(session, cwd, command).map_err(|error| error.to_string())
}

pub(crate) fn queued_for_answer(swipe: Option<&Swipe>) -> bool {
    swipe.is_none_or(|swipe| {
        swipe.action == "later" && swipe.until_ms.is_some_and(|until| until <= events::now_ms())
    })
}


/// The text and state the peek panel shows. A pane gives its redacted visible screen. An ompsdk or
/// dsh session has no screen. Its transcript stands in, and zero width tells the client to wrap it.
pub struct Peek {
    pub text: String,
    pub state: PaneState,
    pub width: u16,
    pub height: u16,
}

/// The sessions at work right now, which the In flight view lists. A session has no card
/// while it works, which leaves it out of the queue.
pub fn working(db: &Db, launch: &Launch) -> Vec<Source> {
    let mut sessions: Vec<Source> = tmux::list_panes()
        .unwrap_or_default()
        .iter()
        .filter(|pane| omp::classify(&pane.title) == PaneState::Working)
        .map(pane_source)
        .collect();
    sessions.extend(ompsdk_track::working(db, launch));
    sessions.extend(dsh_track::working(db));
    sessions
}

pub fn peek(db: &Db, launch: &Launch, pane: &str) -> Result<Peek, String> {
    if let Some(sid) = pane.strip_prefix("ompsdk:") {
        return ompsdk_track::peek(db, launch, sid);
    }
    if let Some(sid) = pane.strip_prefix("dsh:") {
        return dsh_track::peek(db, sid);
    }
    let panes = tmux::list_panes().map_err(|error| error.to_string())?;
    let target = panes
        .iter()
        .find(|candidate| candidate.id == pane)
        .ok_or_else(|| "pane not found".to_owned())?;
    let text = tmux::screen(pane).map_err(|error| error.to_string())?;
    Ok(Peek {
        text: omp::redact(&text),
        state: omp::classify(&target.title),
        width: target.width,
        height: target.height,
    })
}

/// Peek's send, into a tmux pane or into the session an `ompsdk:<sid>` or `dsh:<sid>` pane id names.
pub fn peek_send(db: &Db, launch: &Launch, pane: &str, text: &str) -> Result<(), String> {
    if blocked_command_prefix(text) {
        return Err("text starts with a blocked command prefix".to_owned());
    }
    if let Some(sid) = pane.strip_prefix("ompsdk:") {
        return ompsdk_track::send(db, sid, launch, text);
    }
    if let Some(sid) = pane.strip_prefix("dsh:") {
        return dsh_track::send(db, sid, launch, text);
    }
    send(pane, text)
}

/// Type `text` into an omp pane the way its user would. A running turn takes it by steering. Under an
/// open ask it goes into the composer, and omp gives the agent the message. Refuses a pane that runs
/// no omp, a composer that holds a draft, and text that starts with `/` (other than `/skill:`), `!`
/// or `$`.
pub fn send(pane: &str, text: &str) -> Result<(), String> {
    if blocked_command_prefix(text) {
        return Err("text starts with a blocked command prefix".to_owned());
    }
    let panes = tmux::list_panes().map_err(|error| error.to_string())?;
    let target = panes
        .iter()
        .find(|candidate| candidate.id == pane)
        .ok_or_else(|| "pane not found".to_owned())?;
    match omp::classify(&target.title) {
        // A shell would run the text.
        PaneState::Other => Err("pane is not running omp".to_owned()),
        PaneState::Asking => type_over_ask(pane, text),
        PaneState::Waiting | PaneState::Working => {
            let screen = tmux::capture(pane, 60).map_err(|error| error.to_string())?;
            if !omp::editor_empty(&screen) {
                return Err("editor is not empty".to_owned());
            }
            tmux::send_text(pane, text).map_err(|error| error.to_string())
        }
    }
}

/// Whether the harness would run `text` as a command. Commands start with `/` (except `/skill:`), `!` or `$`.
pub(crate) fn blocked_command_prefix(text: &str) -> bool {
    (text.starts_with('/') && !text.starts_with("/skill:")) || text.starts_with('!') || text.starts_with('$')
}

/// Whether question `index` of an ask offers custom text. Legacy asks always do.
fn ask_allows_other(call: &omp::AskCall, index: usize) -> bool {
    call.form
        .as_ref()
        .and_then(|form| form.controls.get(index))
        .is_none_or(omp::HtmlControl::allows_other)
}

/// The answers of a request in question order. A one-question card may answer at the top level.
fn answers_of(req: &AnswerReq) -> Vec<events::Answer> {
    if req.answers.is_empty() {
        return vec![events::Answer {
            option: req.option,
            text: req.text.clone(),
            options: Vec::new(),
        }];
    }
    req.answers.clone()
}

/// The user's answers in words, one line per question, read from the card that asked. An answer
/// the card does not offer is an error.
fn spoken(card: &Card, answers: &[events::Answer]) -> Result<String, String> {
    if answers.len() != card.questions.len().max(1) {
        return Err("ask answer needs one answer per question".to_owned());
    }
    let mut lines = Vec::with_capacity(answers.len());
    for (index, answer) in answers.iter().enumerate() {
        let (asked, options, allow_other, multi) = match card.questions.get(index) {
            Some(asked) => (&asked.question, &asked.options, asked.allow_other, asked.multi),
            None => (&card.title, &card.options, card.allow_other, false),
        };
        let text = answer.text.as_deref().map(str::trim).filter(|text| !text.is_empty());
        if text.is_some() && !allow_other {
            return Err("question does not accept Other".to_owned());
        }
        let label = |index: usize| options.get(index).map(|option| option.label.as_str()).ok_or("option is out of range");
        let value = if multi {
            if answer.option.is_some() {
                return Err("multi-select answers take options".to_owned());
            }
            let mut picked = answer.options.iter().map(|index| label(*index)).collect::<Result<Vec<_>, _>>()?;
            picked.extend(text);
            if picked.is_empty() { "nothing checked".to_owned() } else { picked.join(", ") }
        } else {
            match (text, answer.option) {
                (Some(text), _) => text.to_owned(),
                (None, Some(index)) => label(index)?.to_owned(),
                (None, None) => return Err("ask answer needs an option or text".to_owned()),
            }
        };
        lines.push(format!("\"{asked}\" was answered with: {value}"));
    }
    Ok(lines.join("\n"))
}

/// Answer an ask in the pane's composer instead of its dialog, for controls that keys cannot set.
fn answer_in_words(db: &Db, card: &Card, req: &AnswerReq, pane: &str) -> Result<(), String> {
    let text = spoken(card, &answers_of(req))?;
    type_over_ask(pane, &text)?;
    if record_swipe(db, &card.id, "done", None, Some(text), req.note.clone(), Some("typed".to_owned())) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Type `text` into the composer under an open ask. omp then closes the dialog and gives the agent
/// the message. Escape moves the focus from the dialog to the composer, after a first one that may
/// only close a dropdown or a note. Escape in the composer would stop the turn. A composer that holds
/// a draft is left alone.
fn type_over_ask(pane: &str, text: &str) -> Result<(), String> {
    for escapes in 0.. {
        let screen = tmux::screen(pane).map_err(|error| error.to_string())?;
        let shown = tmux::capture(pane, 60).map_err(|error| error.to_string())?;
        if !shown.contains("╭─ Ask") && !omp::ask_folded(&screen) {
            return Err("ask dialog not found".to_owned());
        }
        if !omp::ask_editor_empty(&screen) {
            return Err("editor is not empty".to_owned());
        }
        if omp::editor_focused(&screen, tmux::cursor_row(pane).map_err(|error| error.to_string())?) {
            break;
        }
        if escapes == 2 {
            return Err("dialog still open".to_owned());
        }
        tmux::send_keys(pane, &["Escape"]).map_err(|error| error.to_string())?;
        thread::sleep(DIALOG_SETTLE);
    }
    tmux::paste_text(pane, text).map_err(|error| error.to_string())?;
    thread::sleep(DIALOG_SETTLE);
    tmux::send_keys(pane, &["Enter"]).map_err(|error| error.to_string())?;
    thread::sleep(DIALOG_SETTLE);
    let shown = tmux::capture(pane, 60).map_err(|error| error.to_string())?;
    if shown.contains("╭─ Ask") || omp::ask_folded(&shown) {
        return Err("dialog still open".to_owned());
    }
    Ok(())
}

/// The step label and STAR of one HTML ask question. Its legend names the step, and its question
/// shows as the Task when the two differ. Its context is the Situation.
fn html_step(question: &omp::Question) -> (String, Star) {
    let header = question.header.as_deref().map(str::trim).filter(|header| !header.is_empty());
    let label = header.map_or_else(|| question.question.clone(), str::to_owned);
    let task = match question.question.eq_ignore_ascii_case(&label) {
        true => String::new(),
        false => question.question.clone(),
    };
    (
        label,
        Star {
            situation: omp::redact_credentials(&question.context),
            task,
            ..Star::default()
        },
    )
}

/// The title and STAR of an HTML ask card whose first question is `first`. A card of several
/// questions keeps the form's intro for its review step. A card of one shows its question's step.
fn html_card(first: &omp::Question, form: &omp::HtmlAskForm, several: bool) -> (String, Star) {
    let (label, step) = html_step(first);
    if !several {
        return (label, step);
    }
    (
        label,
        Star {
            situation: omp::redact_credentials(&form.intro),
            ..Star::default()
        },
    )
}

fn add_ask_card(
    db: &Db,
    pane: &tmux::Pane,
    path: &std::path::Path,
    call: &omp::AskCall,
    written: &mut usize,
) -> bool {
    let Some(question) = call.questions.first() else {
        return false;
    };
    let several = call.questions.len() > 1;
    let fill_questions = several || question.multi;
    let (title, star) = match &call.form {
        Some(form) => html_card(question, form, several),
        None => (
            question.question.clone(),
            Star {
                situation: omp::last_assistant_text(path)
                    .ok()
                    .flatten()
                    .map(|(_, text)| truncate_chars(omp::redact_credentials(&text), 1200))
                    .unwrap_or_default(),
                task: question.question.clone(),
                ..Star::default()
            },
        ),
    };
    let allow_other: Vec<bool> = (0..call.questions.len())
        .map(|index| ask_allows_other(call, index))
        .collect();
    let card = Card {
        id: format!("ask:{}:{}", pane.id, call.tool_call_id),
        kind: Kind::Ask,
        priority: 1,
        created_ms: events::now_ms(),
        source: pane_source(pane),
        title,
        star,
        options: card_options(question),
        allow_other: allow_other.iter().any(|allowed| *allowed),
        questions: match fill_questions {
            true => call
                .questions
                .iter()
                .zip(&allow_other)
                .map(|(question, allowed)| match call.form.is_some() {
                    true => {
                        let (label, star) = html_step(question);
                        CardQuestion {
                            label,
                            question: question.question.clone(),
                            options: card_options(question),
                            allow_other: *allowed,
                            star: Some(star),
                            multi: question.multi,
                        }
                    }
                    false => CardQuestion {
                        label: question
                            .header
                            .as_deref()
                            .map(str::trim)
                            .filter(|header| !header.is_empty())
                            .unwrap_or(&question.id)
                            .to_owned(),
                        question: question.question.clone(),
                        options: card_options(question),
                        allow_other: *allowed,
                        star: None,
                        multi: question.multi,
                    },
                })
                .collect(),
            false => Vec::new(),
        },
        body: None,
        refs: vec![path.display().to_string()],
        level: None,
        tool_call_id: Some(call.tool_call_id.clone()),
        record_only: false,
        gate: None,
        report_due: false,
        engine: None,
        status: Some(events::CardStatus::Waiting),
        checks: Vec::new(),
        files: Vec::new(),
    };
    match db.insert_card(&card) {
        Ok(inserted) => {
            *written += usize::from(inserted);
            true
        }
        Err(_) => false,
    }
}

fn card_options(question: &omp::Question) -> Vec<CardOption> {
    question
        .options
        .iter()
        .enumerate()
        .map(|(index, option)| CardOption {
            label: option.label.clone(),
            description: option.description.clone(),
            direction: None,
            needs: None,
            draft: None,
            recommended: question.recommended == Some(index) || question.checked.contains(&index),
        })
        .collect()
}

/// How long a reply without a status line waits for an active goal's continuation, counted
/// from the transcript's last change. omp's TUI starts that turn 800 ms after a settled one
/// unless a gate it keeps only in memory skips it.
const GOAL_CONTINUATION_GRACE: Duration = Duration::from_secs(30);

/// How long a card for a run that owes a final report and ended without one waits before it shows.
/// A session that resumes inside this window never shows the card.
const NO_REPORT_GRACE: Duration = Duration::from_secs(30);

/// How long a reply last seen with omp's wait or retry row stays held once the row is
/// gone. omp drops the row as a background job finishes before its result reaches the
/// transcript. Panes stayed waiting up to 20 s in that gap.
const WAIT_ROW_GRACE: Duration = Duration::from_secs(30);

/// Queue an info card after a pane that turned Waiting finishes its run.
/// The wait-row hold delays replies after a clean capture if an earlier one saw the row.
/// It applies only to the same transcript version and `WAIT_ROW_GRACE` window.
/// `paused` records the last sighting of the row. A delivered result or process exit means
/// the run continues. Replies without status lines also wait for goal or process continuations.
/// `held` stores that reply's transcript version. Later polls check the hold only.
fn add_info_card(
    db: &Db,
    pane: &tmux::Pane,
    panes: &[tmux::Pane],
    stalled: &mut HashMap<String, (PathBuf, u64)>,
    held: &mut HashMap<String, HeldReply>,
    paused: &mut HashMap<String, (PathBuf, u64, Instant)>,
    written: &mut usize,
) -> bool {
    let Some(path) = omp::transcript_path(pane) else {
        return false;
    };
    let Ok(metadata) = fs::metadata(&path) else {
        return false;
    };
    let length = metadata.len();
    if stalled
        .get(&pane.id)
        .is_some_and(|(stalled_path, stalled_length)| *stalled_path == path && *stalled_length == length)
    {
        return false;
    }
    let fresh = metadata
        .modified()
        .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age < GOAL_CONTINUATION_GRACE));
    if held.get(&pane.id).is_some_and(|reply| {
        reply.path == path && reply.length == length && ((reply.goal && fresh) || omp::service_wake_pending(&path))
    }) {
        return false;
    }
    held.remove(&pane.id);
    let Ok(screen) = tmux::screen(&pane.id) else {
        return false;
    };
    if omp::run_paused(&screen) {
        paused.insert(pane.id.clone(), (path, length, Instant::now()));
        return false;
    }
    // shortcut: an entry between the row vanishing and job result releases the hold early.
    // Key on reply id if one appears in card history.
    if paused.get(&pane.id).is_some_and(|(seen_path, seen_length, seen)| {
        *seen_path == path && *seen_length == length && seen.elapsed() < WAIT_ROW_GRACE
    }) {
        return false;
    }
    let end = match omp::turn_end(&path) {
        Ok(Some(omp::TurnEnd::Running)) => {
            stalled.insert(pane.id.clone(), (path, length));
            return false;
        }
        Ok(end) => end,
        Err(_) => return false,
    };
    if let Some(omp::TurnEnd::Reply { text, .. }) = &end {
        // omp starts the next turn itself. Only a final report may card before that turn.
        if omp::final_report(text).is_none() {
            let goal = fresh && omp::goal_active(&path).unwrap_or(false);
            if goal || omp::service_wake_pending(&path) {
                held.insert(pane.id.clone(), HeldReply { path, length, goal });
                return false;
            }
        }
    }
    // omp rewrites its working row on every spinner tick. One capture can miss a background-job
    // wait or retry. Two more captures must agree before a card goes out.
    if matches!(end, Some(omp::TurnEnd::Reply { .. } | omp::TurnEnd::Error { .. })) {
        for _ in 0..2 {
            let Ok(screen) = tmux::screen(&pane.id) else {
                return false;
            };
            if omp::run_paused(&screen) {
                paused.insert(pane.id.clone(), (path.clone(), length, Instant::now()));
                return false;
            }
        }
    }
    let succeeded = match end {
        None => true,
        Some(end) => queue_turn_card(db, pane, panes, &path, end, true, written),
    };
    if succeeded {
        stalled.insert(pane.id.clone(), (path, length));
    }
    succeeded
}

/// The shell command behind a pane running a triage-style omp launch: the pane's foreground argv,
/// quoted, when it is `omp` with at least one flag. `None` for a bare `omp`, which is the
/// operator's own launch, and for an argv that cannot be read.
fn launch_command(pane: &tmux::Pane) -> Option<String> {
    let argv = pane.foreground_argv()?;
    if argv.first().map(String::as_str) != Some("omp") || argv.len() < 2 {
        return None;
    }
    Some(argv.iter().map(|arg| shell_quote(arg)).collect::<Vec<_>>().join(" "))
}

/// The wait before relaunch number `tries` (zero-based) of `command`: that attempt's fixed step
/// plus jitter spread by the command, so several launches retrying together do not open their
/// windows in lockstep.
fn startup_delay(command: &str, tries: u8) -> Duration {
    use std::hash::{Hash, Hasher};
    let base = STARTUP_BACKOFF.get(usize::from(tries)).copied().unwrap_or(8);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    command.hash(&mut hasher);
    tries.hash(&mut hasher);
    Duration::from_millis(base * 1000 + hasher.finish() % (STARTUP_JITTER_MS + 1))
}

/// One error card for a launch that kept dying at startup: id `startup:<pane>:<ms>`, the command
/// in the body so it can be started by hand, and level error.
fn queue_startup_card(db: &Db, pane: &tmux::Pane, entry: &Startup, written: &mut usize) -> bool {
    let card = Card {
        id: format!("startup:{}:{}", pane.id, events::now_ms()),
        kind: Kind::Info,
        priority: 2,
        created_ms: events::now_ms(),
        source: pane_source(pane),
        title: "Launch kept dying at startup: database is locked".to_owned(),
        star: Star::default(),
        options: vec![CardOption {
            label: "Acknowledge".to_owned(),
            description: None,
            direction: None,
            needs: None,
            draft: None,
            recommended: false,
        }],
        allow_other: false,
        questions: Vec::new(),
        body: Some(format!(
            "omp exited before it wrote a session {} times in a row, each time with SQLITE_BUSY on ~/.omp/agent/agent.db. The host was too busy to serve the database. Start the command by hand when the load drops:\n\n{}",
            usize::from(entry.tries) + 1, entry.command
        )),
        refs: Vec::new(),
        level: Some("error".to_owned()),
        tool_call_id: None,
        record_only: false,
        gate: None,
        report_due: false,
        engine: None,
        status: Some(events::CardStatus::Notice),
        checks: Vec::new(),
        files: Vec::new(),
    };
    match db.insert_card(&card) {
        Ok(inserted) => {
            *written += usize::from(inserted);
            true
        }
        Err(_) => false,
    }
}

/// A triage-launched omp that came up without a model (see `omp::no_model`) wrote no session, so
/// it has nothing to lose. Relaunch its argv once in the same session and cwd, then kill the dead
/// pane. A second no-model start of the same command raises an error card and leaves its pane
/// alone. Returns true when it acted.
fn recover_no_model_launch(db: &Db, pane: &tmux::Pane, relaunched: &mut HashSet<String>, written: &mut usize) -> bool {
    if omp::transcript_path(pane).is_some_and(|path| path.exists()) {
        return false;
    }
    let Ok(screen) = tmux::screen(&pane.id) else {
        return false;
    };
    if !omp::no_model(&screen) {
        return false;
    }
    let Some(command) = launch_command(pane) else {
        return false;
    };
    if relaunched.insert(command.clone()) {
        return match tmux::new_window(&pane.session, &pane.cwd, &command) {
            Ok(new_pane) => {
                eprintln!("triage: {} started without a model; relaunched as {new_pane}", pane.id);
                let _ = tmux::kill_pane(&pane.id);
                true
            }
            Err(error) => {
                eprintln!("triage: relaunch of {} failed: {error}", pane.id);
                relaunched.remove(&command);
                false
            }
        };
    }
    let card = Card {
        id: format!("nomodel:{}:{}", pane.id, pane.pty_born_ms().unwrap_or_default()),
        kind: Kind::Info,
        priority: 2,
        created_ms: events::now_ms(),
        source: pane_source(pane),
        title: "Launch failed twice: No model selected".to_owned(),
        star: Star::default(),
        options: vec![CardOption {
            label: "Acknowledge".to_owned(),
            description: None,
            direction: None,
            needs: None,
            draft: None,
            recommended: false,
        }],
        allow_other: false,
        questions: Vec::new(),
        body: Some(format!(
            "omp came up without a model twice, so it could not load its model configuration. The cause seen so far is host load locking ~/.omp/agent/agent.db. Start the command by hand when the load drops:\n\n{command}"
        )),
        refs: Vec::new(),
        level: Some("error".to_owned()),
        tool_call_id: None,
        record_only: false,
        gate: None,
        report_due: false,
        engine: None,
        status: Some(events::CardStatus::Notice),
        checks: Vec::new(),
        files: Vec::new(),
    };
    match db.insert_card(&card) {
        Ok(inserted) => {
            *written += usize::from(inserted);
            true
        }
        Err(_) => false,
    }
}

/// Queue the card a live pane gets when its run ends as `end`: a reply card, a
/// `Stopped with error` card, or nothing for an interrupt or a run still going. `hold` holds a
/// card that owes a report for `NO_REPORT_GRACE`, which a session that resumes inside the window
/// clears without a card. The session's exit does not hold.
fn queue_turn_card(
    db: &Db,
    pane: &tmux::Pane,
    panes: &[tmux::Pane],
    path: &Path,
    end: omp::TurnEnd,
    hold: bool,
    written: &mut usize,
) -> bool {
    let (trail, investigation) = pane_trail(db, pane);
    let mut checks: Vec<String> = Vec::new();
    let (entry_id, turn) = match end {
        omp::TurnEnd::Aborted | omp::TurnEnd::Running => return true,
        omp::TurnEnd::Error { entry_id, message } => {
            let message = omp::redact_credentials(&message);
            let headline = headline_of(&message);
            let title = if headline.is_empty() {
                "Stopped with error".to_owned()
            } else {
                format!("Stopped with error: {headline}")
            };
            let body = (!message.trim().is_empty()).then_some(message);
            let turn = Turn {
                title,
                body,
                level: "error",
                action: String::new(),
                report_due: false,
                status: events::CardStatus::Incomplete,
                files: Vec::new(),
            };
            (entry_id, turn)
        }
        omp::TurnEnd::Reply { entry_id, text, report, earlier, owed } => {
            let answered = match handled(db, &earlier, "done") {
                None => return false,
                Some(answered) => answered,
            };
            // A reply that only points back to a report with a verdict has nothing new to post.
            if report.is_none() && !earlier.is_empty() && answered {
                return true;
            }
            let report = report.filter(|_| !answered);
            let pending: Vec<String> = if owed { Vec::new() } else { omp::verification_items(&text).into_iter().map(str::to_owned).collect() };
            let mut turn = reply_turn(text, report, investigation, owed);
            if omp::goal_active(path).unwrap_or(false) {
                turn.report_due = false;
            }
            checks = pending;
            (entry_id, turn)
        }
    };
    let mut card = turn_card(
        format!("done:{}:{entry_id}", pane.id),
        pane_source(pane),
        vec![path.display().to_string()],
        trail,
        turn,
    );
    if card.status == Some(events::CardStatus::CompletePendingVerification) {
        card.checks = checks;
    }
    if !hold {
        release_grace(db, &card.id, written);
    }
    let known = match reply_has_card(db, panes, "done", &entry_id, &card.id, written) {
        None => return false,
        Some(known) => known,
    };
    // The card is stored before its predecessors close. A failed insert then leaves them queued.
    if !known {
        match db.insert_card(&card) {
            Ok(inserted) => {
                *written += usize::from(inserted);
                if inserted && hold && card.status == Some(events::CardStatus::NoFinalReport) {
                    hold_for_grace(db, &card.id);
                }
            }
            Err(_) => return false,
        }
    }
    supersede_info_cards(db, &card.id, &card.refs[0], Some(pane), written)
}

/// The card title from `source`. A STAR report gives its `R:` result and any other reply its
/// first non-blank line. The title carries no STAR label.
fn headline_of(source: &str) -> String {
    // A STAR report titles its card with the result, which is the outcome Nick reads first in
    // the inbox. Any other reply titles it with its first line. The label never reaches a title.
    let result = source.lines().map(str::trim).find(|line| line.starts_with("R: "));
    let line = result
        .or_else(|| source.lines().map(str::trim).find(|line| !line.is_empty()))
        .unwrap_or_default();
    let line = ["S: ", "T: ", "A: ", "R: "]
        .iter()
        .find_map(|label| line.strip_prefix(label))
        .unwrap_or(line);
    headline(line)
}

/// The longest card headline, in characters.
const HEADLINE: usize = 120;

/// `line` as a card headline, which is plain text of at most `HEADLINE` characters.
fn headline(line: &str) -> String {
    fit_headline(&plain_inline(line))
}

/// The label of the Markdown link or image that `text` starts with, and the text after it.
fn link_label(text: &str) -> Option<(&str, &str)> {
    let (label, rest) = text.strip_prefix('!').unwrap_or(text).strip_prefix('[')?.split_once(']')?;
    let (dest, after) = rest.strip_prefix('(')?.split_once(')')?;
    (!label.contains('[') && !dest.contains(char::is_whitespace)).then_some((label, after))
}

/// A report line as plain title text. A Markdown link or image keeps its label, bold loses its
/// marks and a heading loses its `#` marks. A code span stays as written because both clients
/// show it as code.
fn plain_inline(line: &str) -> String {
    let line = line.trim();
    let text = line.trim_start_matches('#');
    let line = match line.len() - text.len() {
        1..=6 if text.starts_with(char::is_whitespace) => text.trim_start(),
        _ => line,
    };
    let mut plain = String::with_capacity(line.len());
    let (mut rest, mut code) = (line, false);
    while let Some(ch) = rest.chars().next() {
        if !code && let Some((label, after)) = link_label(rest) {
            plain.push_str(label);
            rest = after;
            continue;
        }
        code ^= ch == '`';
        plain.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    // Bold marks leave in pairs only. A lone `**` in a glob or a power stays.
    if plain.split('`').step_by(2).map(|part| part.matches("**").count()).sum::<usize>() % 2 == 1 {
        return plain;
    }
    plain
        .split('`')
        .enumerate()
        .map(|(index, part)| if index % 2 == 0 { part.replace("**", "") } else { part.to_owned() })
        .collect::<Vec<_>>()
        .join("`")
}

/// `line` cut to `HEADLINE` characters. A longer line ends at its last whole sentence that
/// fits, else at its last whole word with an ellipsis.
fn fit_headline(line: &str) -> String {
    let Some((limit, _)) = line.char_indices().nth(HEADLINE) else {
        return line.to_owned();
    };
    let (mut code, mut quote) = (false, false);
    let (mut sentence, mut word) = (0, 0);
    for (at, ch) in line[..limit].char_indices() {
        let after = &line[at + ch.len_utf8()..];
        match ch {
            '`' => code = !code,
            '"' => quote = !quote,
            _ if ch.is_whitespace() => word = at,
            // A sentence ends outside code and quotes, holds more than one word, and the text
            // after it does not go on in lower case, as it does after "e.g.".
            '.' | '!' | '?'
                if !code
                    && !quote
                    && line[..at].contains(char::is_whitespace)
                    && after.starts_with(char::is_whitespace)
                    && !after.trim_start().starts_with(char::is_lowercase) =>
            {
                sentence = at + 1;
            }
            _ => {}
        }
    }
    if sentence > 0 {
        return line[..sentence].to_owned();
    }
    // A line with no space is cut one character short, which leaves room for the ellipsis.
    let cut = if word > 0 { word } else { line[..limit].char_indices().next_back().map_or(0, |(at, _)| at) };
    format!("{}…", line[..cut].trim_end_matches(|ch: char| ch.is_whitespace() || matches!(ch, ',' | ';' | ':')))
}

/// What a finished turn puts on its info card, before the launch trail joins it.
struct Turn {
    title: String,
    body: Option<String>,
    level: &'static str,
    action: String,
    report_due: bool,
    status: events::CardStatus,
    files: Vec<String>,
}

/// The info card for a finished turn. Its launch trail becomes the star. Its one option is
/// Acknowledge.
fn turn_card(id: String, source: Source, refs: Vec<String>, trail: Star, turn: Turn) -> Card {
    let files = crate::files::resolve(&turn.files, &source.cwd);
    Card {
        id,
        kind: Kind::Info,
        priority: 3,
        created_ms: events::now_ms(),
        source,
        title: turn.title,
        star: Star { action: turn.action, ..trail },
        options: vec![CardOption {
            label: "Acknowledge".to_owned(),
            description: None,
            direction: None,
            needs: None,
            draft: None,
            recommended: false,
        }],
        allow_other: false,
        questions: Vec::new(),
        body: turn.body,
        refs,
        level: Some(turn.level.to_owned()),
        tool_call_id: None,
        record_only: false,
        gate: None,
        report_due: turn.report_due,
        engine: None,
        status: Some(turn.status),
        checks: Vec::new(),
        files,
    }
}

/// The card parts for a reply. `report` is the latest status-line report earlier in the run,
/// which a closing reply follows. `owed` means the session still owes a report.
fn reply_turn(
    text: String,
    report: Option<String>,
    investigation: bool,
    owed: bool,
) -> Turn {
    let text = omp::redact_credentials(&text);
    let report = report.map(|report| omp::redact_credentials(&report));
    // A status-line report written before a background wait still names the
    // run's outcome; the closing reply follows it in the body.
    let carried = report.filter(|_| omp::final_report(&text).is_none());
    let source = carried.as_deref().unwrap_or(&text);
    let reported = omp::final_report(source);
    let missing_report = reported.as_ref().is_some_and(|(_, report)| report.is_empty());
    // A reply without a status line still ends a turn that waits for the user,
    // so it earns the same card titled with its first non-empty line.
    let headline = match reported {
        None => headline_of(source),
        Some((_, "")) => "Missing final report".to_owned(),
        Some((_, report)) => headline_of(report),
    };
    let body = match reported {
        None => source.to_owned(),
        Some((_, _)) if missing_report => "Status received without a final report.".to_owned(),
        Some((_, report)) => report.to_owned(),
    };
    let (mut body, mut action) = match omp::recommended_action(&body) {
        Some((rest, step)) => (rest, step),
        None => (body, String::new()),
    };
    if carried.is_some() {
        match omp::recommended_action(&text) {
            Some((closing, closing_action)) => {
                body.push_str("\n\n---\n\n");
                body.push_str(&closing);
                if !closing_action.is_empty() {
                    if !action.is_empty() {
                        action.push_str("\n\n");
                    }
                    action.push_str(&closing_action);
                }
            }
            None => {
                body.push_str("\n\n---\n\n");
                body.push_str(&text);
            }
        }
    }
    // An item on a `Remaining:` line is still open, whatever the `Recommended action:` line says.
    let remaining = !omp::remaining_items(&body).is_empty();
    let pending_verification = !remaining
        && !omp::verification_items(&body).is_empty()
        && (investigation || action.is_empty());
    let mut files = omp::review_files(&body);
    files.extend(crate::files::lone_paths(&body));
    // The status above the title says whether a step is open, so `Remaining: none` and
    // `Pending verification: none` lines in the body could only contradict it. A
    // `Review file: none` line names nothing to open.
    let body = omp::without_none_items(&body);
    let open_complete_step = matches!(reported, Some((omp::FinalStatus::Complete, _)))
        && (remaining || (!investigation && !action.is_empty()));
    // An agent-done report with no open action and no remaining item means every reachable
    // step is done.
    let closed_report = matches!(reported, Some((omp::FinalStatus::AgentDone, _)))
        && action.is_empty()
        && !remaining
        && (omp::recommended_action(source).is_some()
            || (carried.is_some() && omp::recommended_action(&text).is_some()));
    let title = match reported {
        None => headline,
        Some((_, _)) if missing_report => headline,
        Some((omp::FinalStatus::Complete, _)) if open_complete_step => format!("Agent done: {headline}"),
        Some((omp::FinalStatus::Complete, _)) => format!("Done: {headline}"),
        Some((omp::FinalStatus::AgentDone, _)) if closed_report => format!("Done: {headline}"),
        Some((omp::FinalStatus::AgentDone, _)) => format!("Agent done: {headline}"),
        Some((omp::FinalStatus::Incomplete, _)) => format!("Incomplete: {headline}"),
    };
    let level = match reported {
        None => "info",
        Some((omp::FinalStatus::Complete, _)) if open_complete_step => "warn",
        Some((omp::FinalStatus::Complete, _)) if !missing_report => "info",
        Some((omp::FinalStatus::AgentDone, _)) if closed_report && !missing_report => "info",
        Some(_) => "warn",
    };
    // The same reading fills the status line above the title. A report then states its outcome
    // even when its title carries no prefix.
    let status = match reported {
        None if owed => events::CardStatus::NoFinalReport,
        None => events::CardStatus::Reply,
        Some((_, _)) if missing_report => events::CardStatus::NoFinalReport,
        Some((omp::FinalStatus::Complete, _)) if open_complete_step => events::CardStatus::StepOpen,
        Some((omp::FinalStatus::Complete, _)) if pending_verification => {
            events::CardStatus::CompletePendingVerification
        }
        Some((omp::FinalStatus::Complete, _)) => events::CardStatus::Complete,
        Some((omp::FinalStatus::AgentDone, _)) if pending_verification => {
            events::CardStatus::CompletePendingVerification
        }
        Some((omp::FinalStatus::AgentDone, _)) if closed_report => events::CardStatus::Complete,
        Some((omp::FinalStatus::AgentDone, _)) => events::CardStatus::StepOpen,
        Some((omp::FinalStatus::Incomplete, _)) => events::CardStatus::Incomplete,
    };
    Turn { title, body: Some(body), level, action, report_due: reported.is_none() || missing_report, status, files }
}

/// Where a launched session's work came from. The situation is the title of the card whose
/// answer last sent a brief into this pane, and the task is that answer with its note. A
/// report the user answers again keeps the first card's title, so a chain of follow-ups stays on
/// one topic. Only launches since the pane's pty appeared count, because tmux reuses pane ids
/// after a server restart.
fn pane_trail(db: &Db, pane: &tmux::Pane) -> (Star, bool) {
    pane.pty_born_ms().map_or((Star::default(), false), |born| trail(db, &pane.id, born))
}

/// The launch trail of `key`, a pane id or an `ompsdk:<sid>` key, from launches at or after `since` ms.
pub(super) fn trail(db: &Db, key: &str, since: i64) -> (Star, bool) {
    let Some((origin, swipe)) = db.pane_launch_since(key, since).ok().flatten() else {
        return (Star::default(), false);
    };
    let choice = swipe.text.or_else(|| {
        swipe
            .option
            .and_then(|index| origin.options.get(index))
            .map(|option| option.label.clone())
    });
    // A read-only launch asked the session for an answer, so its report's recommended
    // step is the one thing still waiting on the user. Any other launch sent the
    // session to carry the work out, so its report owes nothing.
    // A plan launch names its mode before its task, as `launch_label` writes it.
    let investigation = choice.as_deref().is_some_and(|label| {
        let task = label
            .strip_prefix("Plan into + ")
            .or_else(|| label.strip_prefix("Plan + "))
            .unwrap_or(label);
        option_task(task) == Task::Investigate
    });
    let note = swipe
        .note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty())
        .map(|note| format!("Note: {note}"));
    let situation = if origin.kind == Kind::Info && !origin.star.situation.is_empty() {
        origin.star.situation
    } else {
        origin.title
    };
    (
        Star {
            situation,
            task: choice.into_iter().chain(note).collect::<Vec<_>>().join(" · "),
            ..Star::default()
        },
        investigation,
    )
}

/// The prefix and entry of a reply card id: `done:%3:a1` and `done:%12:a1` name one
/// reply under two pane ids, which `reply_has_card` judges instead of a supersede.
fn reply_key(id: &str) -> Option<(&str, &str)> {
    let (prefix, rest) = id.split_once(':')?;
    let (_, entry) = rest.rsplit_once(':')?;
    Some((prefix, entry))
}

/// Swipe `done`, reason `superseded`, every queued info card other than `keep` whose
/// first ref is `transcript`, and every queued info card of `pane` with no ref
/// (queued before info cards carried their transcript). Pane ids restart at `%0` with
/// each tmux server and cards outlive their pane, so the transcript, not the pane id,
/// names the session a card came from. A card of the same reply under another pane id
/// is left to `reply_has_card`. A card an earlier pane with this id raised before the
/// pane's pty appeared closes as `pane exited`. With no `pane` (an ompsdk session), only transcript
/// matches count. False means a failed read or write.
fn supersede_info_cards(
    db: &Db,
    keep: &str,
    transcript: &str,
    pane: Option<&tmux::Pane>,
    written: &mut usize,
) -> bool {
    let Ok(open) = db.unresolved_cards() else {
        return false;
    };
    let now = events::now_ms();
    let mut succeeded = true;
    let born = pane.and_then(tmux::Pane::pty_born_ms);
    for older in open.iter().filter(|older| {
        older.kind == Kind::Info
            && older.id != keep
            && reply_key(&older.id).is_none_or(|key| Some(key) != reply_key(keep))
            && match older.refs.first() {
                Some(first) => first == transcript,
                None => pane.is_some_and(|pane| older.source.pane.as_deref() == Some(pane.id.as_str())),
            }
    }) {
        let answer_lock = db.answer_lock(&older.id);
        let _answer_guard = answer_lock.lock().unwrap();
        let Ok(Some((_, swipe))) = db.card(&older.id) else {
            succeeded = false;
            continue;
        };
        let grace_hold = swipe.as_ref().is_some_and(|swipe| {
            swipe.action == "later"
                && swipe.reason.as_deref() == Some("grace")
                && swipe.until_ms.is_some_and(|until| until > now)
        });
        if !queued_for_answer(swipe.as_ref()) && !grace_hold {
            continue;
        }
        let same_pane = pane.is_some_and(|pane| older.source.pane.as_deref() == Some(pane.id.as_str()));
        let reason = if same_pane && born.is_some_and(|born| older.created_ms < born) {
            "pane exited"
        } else {
            "superseded"
        };
        if record_swipe(db, &older.id, "done", None, None, None, Some(reason.to_owned())) {
            *written += 1;
        } else {
            succeeded = false;
        }
    }
    succeeded
}

/// What a session whose omp process is gone still owes the inbox. A dispatched session
/// with no report since its latest brief raises `Unreported:`. When `seen_live` (the
/// tracker read this transcript while omp ran in the pane), a final reply or error queues
/// the card a live pane would get, and a run cut off mid-turn raises `Ended mid-turn:`.
/// An interrupt, a session with no reply, or a transcript known only from its breadcrumb
/// adds nothing more. Card-id dedup keeps repeat audits harmless. False means retry.
fn audit_ended_session(
    db: &Db,
    pane: &tmux::Pane,
    panes: &[tmux::Pane],
    path: &Path,
    seen_live: bool,
    written: &mut usize,
) -> bool {
    if ompsdk_track::tracks_transcript(db, path) {
        return true;
    }
    let audit = match omp::dispatch_audit(path) {
        Ok(audit) => audit,
        // A deleted transcript has nothing left to audit.
        Err(error) => return error.kind() == std::io::ErrorKind::NotFound,
    };
    if audit.dispatched && !audit.reported {
        if matches!(omp::turn_end(path), Ok(Some(omp::TurnEnd::Aborted))) {
            return true;
        }
        return queue_ended_card(db, pane, panes, path, "Unreported", audit.entry_id, audit.last_text, written);
    }
    if !seen_live {
        return true;
    }
    match omp::turn_end(path) {
        Err(_) => false,
        Ok(None | Some(omp::TurnEnd::Aborted)) => true,
        Ok(Some(omp::TurnEnd::Running)) => {
            queue_ended_card(db, pane, panes, path, "Ended mid-turn", audit.entry_id, audit.last_text, written)
        }
        Ok(Some(end)) => queue_turn_card(db, pane, panes, path, end, false, written),
    }
}

/// One warning card for an ended session: id `exited:<pane>:<entry or ->`, title
/// `<prefix>: <first non-blank report line, cut to 80>` or `<prefix>: no reply recorded`,
/// the stripped report as body, and the transcript as ref. It supersedes the reply card
/// that holds the same text.
#[allow(clippy::too_many_arguments)]
fn queue_ended_card(
    db: &Db,
    pane: &tmux::Pane,
    panes: &[tmux::Pane],
    path: &Path,
    prefix: &str,
    entry: Option<String>,
    text: Option<String>,
    written: &mut usize,
) -> bool {
    let entry = entry.unwrap_or_else(|| "-".to_owned());
    let (text, action) = match text.map(|text| omp::redact_credentials(&text)) {
        Some(text) => match omp::recommended_action(&text) {
            Some((body, action)) => (Some(body), action),
            None => (Some(text), String::new()),
        },
        None => (None, String::new()),
    };
    let headline = text
        .as_deref()
        .and_then(|text| text.lines().find(|line| !line.trim().is_empty()))
        .map(headline)
        .unwrap_or_else(|| "no reply recorded".to_owned());
    let body = text.unwrap_or_else(|| "The session ended without an assistant reply.".to_owned());
    let card = Card {
        id: format!("exited:{}:{entry}", pane.id),
        kind: Kind::Info,
        priority: 3,
        created_ms: events::now_ms(),
        source: pane_source(pane),
        title: format!("{prefix}: {headline}"),
        star: Star { action, ..Star::default() },
        options: vec![CardOption {
            label: "Acknowledge".to_owned(),
            description: None,
            direction: None,
            needs: None,
            draft: None,
            recommended: false,
        }],
        allow_other: false,
        questions: Vec::new(),
        body: Some(body),
        refs: vec![path.display().to_string()],
        level: Some("warn".to_owned()),
        tool_call_id: None,
        record_only: false,
        gate: None,
        report_due: false,
        engine: None,
        status: Some(events::CardStatus::NoFinalReport),
        checks: Vec::new(),
        files: Vec::new(),
    };
    let known = if entry == "-" {
        false
    } else {
        match reply_has_card(db, panes, "exited", &entry, &card.id, written) {
            None => return false,
            Some(known) => known,
        }
    };
    // The card is stored before its predecessors close. A failed insert then leaves them queued.
    if !known {
        match db.insert_card(&card) {
            Ok(inserted) => *written += usize::from(inserted),
            Err(_) => return false,
        }
    }
    supersede_info_cards(db, &card.id, &card.refs[0], Some(pane), written)
}

/// The newest plan file in the session's `local/` directory.
fn newest_plan_file(transcript: &Path) -> Option<PathBuf> {
    fs::read_dir(transcript.with_extension("").join("local"))
        .ok()?
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with("-plan.md"))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .max()
        .map(|(_, path)| path)
}

/// A plan review is on screen, but the tracker could not turn it into a card. An omp update
/// has probably changed the screen or the transcript, so say so in the inbox. The plan stays
/// available in its pane, and the card names the plan file.
fn report_unreadable_plan_review(db: &Db, pane: &tmux::Pane, written: &mut usize) {
    let Ok(screen) = tmux::screen(&pane.id) else {
        return;
    };
    if !omp::looks_like_plan_review(&screen) {
        return;
    }
    eprintln!("triage: plan review on {} did not become a card", pane.id);
    let transcript = omp::transcript_path(pane);
    let plan = transcript.as_deref().and_then(newest_plan_file);
    let card = Card {
        id: format!("plan-unreadable:{}:{}", pane.id, events::now_ms()),
        kind: Kind::Info,
        priority: 2,
        created_ms: events::now_ms(),
        source: pane_source(pane),
        title: "Triage could not read the plan review in this pane".to_owned(),
        star: Star::default(),
        options: vec![CardOption {
            label: "Acknowledge".to_owned(),
            description: None,
            direction: None,
            needs: None,
            draft: None,
            recommended: false,
        }],
        allow_other: false,
        questions: Vec::new(),
        body: Some(format!(
            "omp shows a plan review that triage could not turn into a plan card. An omp update \
             probably changed the review screen or the transcript. Answer the review in the pane.{}",
            plan.as_ref()
                .map(|path| format!("\n\nPlan file: {}", path.display()))
                .unwrap_or_default()
        )),
        refs: plan.iter().chain(&transcript).map(|path| path.display().to_string()).collect(),
        level: Some("warn".to_owned()),
        tool_call_id: None,
        record_only: false,
        gate: None,
        report_due: false,
        engine: None,
        status: Some(events::CardStatus::Notice),
        checks: Vec::new(),
        files: Vec::new(),
    };
    if let Ok(inserted) = db.insert_card(&card) {
        *written += usize::from(inserted);
    }
}

fn add_plan_card(
    db: &Db,
    pane: &tmux::Pane,
    path: &Path,
    proposal: &omp::Propose,
    written: &mut usize,
) -> bool {
    let screen = match tmux::screen(&pane.id) {
        Ok(screen) => screen,
        Err(_) => return false,
    };
    if !omp::plan_review_open(&screen) {
        return false;
    }
    let body = match fs::read_to_string(&proposal.plan_path) {
        Ok(body) => omp::redact(&body),
        Err(_) => return false,
    };
    let source = pane_source(pane);
    let title = if proposal.title.trim().is_empty() {
        source.label.clone()
    } else {
        proposal.title.clone()
    };
    let card = Card {
        id: format!("plan:{}:{}", pane.id, proposal.tool_call_id),
        kind: Kind::Plan,
        priority: 1,
        created_ms: events::now_ms(),
        source,
        title: format!("Plan ready: {title}"),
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
        body: Some(body),
        refs: vec![path.display().to_string()],
        level: None,
        tool_call_id: None,
        record_only: false,
        gate: None,
        report_due: false,
        engine: None,
        status: Some(events::CardStatus::PlanReady),
        checks: Vec::new(),
        files: Vec::new(),
    };
    match db.insert_card(&card) {
        Ok(inserted) => *written += usize::from(inserted),
        Err(_) => return false,
    }
    let Ok(cards) = db.unresolved_cards_for_pane(&pane.id) else {
        return false;
    };
    finish_cards(
        db,
        cards
            .into_iter()
            .filter(|older| older.kind == Kind::Plan && older.id != card.id)
            .collect(),
        "superseded",
        written,
    )
}

fn finish_closed_plan_cards(
    db: &Db,
    unresolved_panes: Option<&HashSet<String>>,
    pane: &tmux::Pane,
    written: &mut usize,
) -> bool {
    if unresolved_panes.is_some_and(|panes| !panes.contains(&pane.id)) {
        return true;
    }
    let Ok(cards) = db.unresolved_cards_for_pane(&pane.id) else {
        return false;
    };
    let cards = cards
        .into_iter()
        .filter(|card| card.kind == Kind::Plan)
        .collect::<Vec<_>>();
    if cards.is_empty() {
        return true;
    }
    let screen = match tmux::screen(&pane.id) {
        Ok(screen) => screen,
        Err(_) => return false,
    };
    if omp::plan_review_open(&screen) {
        return true;
    }
    finish_cards(db, cards, "answered in pane", written)
}

/// Swipe each card `done` with `reason` unless it was already handled. Cards still queued
/// or deferred count; a card another writer resolved meanwhile is left alone. Returns false
/// when a read or write failed, so the caller retries on its next tick.
fn finish_cards(db: &Db, cards: Vec<Card>, reason: &str, written: &mut usize) -> bool {
    let mut succeeded = true;
    for card in cards {
        let answer_lock = db.answer_lock(&card.id);
        let _answer_guard = answer_lock.lock().unwrap();
        let Ok(Some((_, swipe))) = db.card(&card.id) else {
            succeeded = false;
            continue;
        };
        if swipe
            .as_ref()
            .is_some_and(|swipe| swipe.action != "later")
        {
            continue;
        }
        let reason = if reason == "resumed in pane"
            && swipe.as_ref().is_some_and(|swipe| {
                swipe.action == "later"
                    && swipe.reason.as_deref() == Some("grace")
                    && swipe.until_ms.is_some_and(|until| until > events::now_ms())
            }) {
            "resumed before shown"
        } else {
            reason
        };
        if record_swipe(
            db,
            &card.id,
            "done",
            None,
            None,
            None,
            Some(reason.to_owned()),
        ) {
            *written += 1;
        } else {
            succeeded = false;
        }
    }
    succeeded
}

fn finish_asking(
    db: &Db,
    pane: &tmux::Pane,
    except_call_id: Option<&str>,
    written: &mut usize,
) -> bool {
    finish_asking_after_recheck(db, pane, except_call_id, written, || {})
}

fn finish_asking_after_recheck(
    db: &Db,
    pane: &tmux::Pane,
    except_call_id: Option<&str>,
    written: &mut usize,
    mut after_recheck: impl FnMut(),
) -> bool {
    let Ok(cards) = db.unresolved_cards_for_pane(&pane.id) else {
        return false;
    };
    let transcript = omp::transcript_path(pane);
    let mut succeeded = true;
    for card in cards.into_iter().filter(|card| {
        card.kind == Kind::Ask
            && except_call_id.is_none_or(|id| card.tool_call_id.as_deref() != Some(id))
    }) {
        let answer_lock = db.answer_lock(&card.id);
        let _answer_guard = answer_lock.lock().unwrap();
        let Ok(Some((_, swipe))) = db.card(&card.id) else {
            succeeded = false;
            continue;
        };
        if swipe
            .as_ref()
            .is_some_and(|swipe| swipe.action != "later")
        {
            continue;
        }
        after_recheck();
        let selected = card.tool_call_id.as_deref().and_then(|id| {
            let path = transcript.as_ref()?;
            omp::ask_result(path, id).ok().flatten()
        });
        let (option, text) = match selected.filter(|options| !options.is_empty()) {
            Some(options) => {
                let option = options.first().and_then(|label| {
                    card.options
                        .iter()
                        .position(|option| option.label.as_str() == label.as_str())
                });
                (option, Some(options.join(", ")))
            }
            None => (None, None),
        };
        if record_swipe(
            db,
            &card.id,
            "done",
            option,
            text,
            None,
            Some("answered in pane".to_owned()),
        ) {
            *written += 1;
        } else {
            succeeded = false;
        }
    }
    succeeded
}

/// Mark unresolved info cards from this pane instance as done when its session resumes.
/// Return false when database access fails so the caller can retry.
fn finish_resumed_cards(db: &Db, pane: &tmux::Pane, written: &mut usize) -> bool {
    let Ok(cards) = db.unresolved_cards() else {
        return false;
    };
    let cards = cards
        .into_iter()
        .filter(|card| card.kind == Kind::Info && raised_by_live_pane(card, std::slice::from_ref(pane)))
        .collect();
    finish_cards(db, cards, "resumed in pane", written)
}

/// Ask and plan cards of a gone pane close `pane exited`, because their answers need the
/// live pane. With `close_info`, its queued and deferred information cards close too.
fn finish_gone(db: &Db, pane: &str, close_info: bool, written: &mut usize) -> bool {
    let Ok(mut cards) = db.cards_for_exited_pane(pane) else {
        return false;
    };
    if close_info {
        let Ok(open) = db.unresolved_cards_for_pane(pane) else {
            return false;
        };
        cards.extend(open.into_iter().filter(|card| matches!(card.kind, Kind::Info)));
    }
    finish_cards(db, cards, "pane exited", written)
}

/// Whether a listed pane still holds the card's reply: same pane id, and the card
/// was raised no earlier than that pane's pty appeared.
fn raised_by_live_pane(card: &Card, panes: &[tmux::Pane]) -> bool {
    panes.iter().any(|pane| {
        Some(pane.id.as_str()) == card.source.pane.as_deref()
            && pane
                .pty_born_ms()
                .is_none_or(|born| card.created_ms >= born)
    })
}

/// Whether the reply named by `prefix` and `entry` already has a card, looking
/// past the pane id a tmux restart renumbers. Every earlier card of the reply is
/// judged by its latest swipe: unswiped on a live pane means the reply is on
/// screen, `pane exited` does not count, and any other swipe is the user's verdict
/// or the system's supersede, so the reply was dealt with. A dead pane's queued
/// card is closed as `pane exited` on the way. `None` means a store error or a
/// failed swipe, and the caller keeps its retry.
pub(super) fn reply_has_card(
    db: &Db,
    panes: &[tmux::Pane],
    prefix: &str,
    entry: &str,
    card_id: &str,
    written: &mut usize,
) -> Option<bool> {
    let priors = db.reply_cards(prefix, entry).ok()?;
    let mut has_card = false;
    for (prior, swipe) in priors {
        if prior.id == card_id {
            continue;
        }
        match swipe.as_ref().map(|swipe| (swipe.action.as_str(), swipe.reason.as_deref())) {
            None => {
                if raised_by_live_pane(&prior, panes) {
                    has_card = true;
                } else {
                    let answer_lock = db.answer_lock(&prior.id);
                    let _answer_guard = answer_lock.lock().unwrap();
                    let Ok(Some((_, swipe))) = db.card(&prior.id) else {
                        return None;
                    };
                    if swipe.is_none() {
                        if !record_swipe(
                            db,
                            &prior.id,
                            "done",
                            None,
                            None,
                            None,
                            Some("pane exited".to_owned()),
                        ) {
                            return None;
                        }
                        *written += 1;
                    } else {
                        // A verdict landed while this pass waited for the lock; it counts.
                        has_card = true;
                    }
                }
            }
            Some((_, Some("pane exited"))) => {}
            // A grace hold is the system's, not a verdict. The card still awaits its answer.
            Some(("later", Some("grace"))) => {}
            Some(_) => has_card = true,
        }
    }
    Some(has_card)
}

/// Whether a report's earlier reply already has a verdict from the user. Such a report must not
/// be carried into a new card. A card whose latest swipe is `later` or is a system move such as
/// `superseded`, `pane exited`, `resumed in pane` or `resumed before shown` has no verdict.
/// `None` means a store error, and the caller retries.
fn handled(db: &Db, entries: &[String], prefix: &str) -> Option<bool> {
    let mut any = false;
    for entry in entries {
        for (_, swipe) in db.reply_cards(prefix, entry).ok()? {
            if let Some(swipe) = swipe {
                let system = matches!(
                    swipe.reason.as_deref(),
                    Some("superseded" | "pane exited" | "resumed in pane" | "resumed before shown")
                );
                if swipe.action != "later" && !system {
                    any = true;
                }
            }
        }
    }
    Some(any)
}

fn answer_ask(db: &Db, card: &Card, req: &AnswerReq, launch: &Launch) -> Result<(), String> {
    let answer_lock = db.answer_lock(&card.id);
    let _answer_guard = answer_lock.lock().unwrap();
    let swipe = db
        .card(&card.id)
        .map_err(|error| error.to_string())?
        .and_then(|(_, swipe)| swipe);
    if !queued_for_answer(swipe.as_ref()) {
        return Err("card is not queued".to_owned());
    }
    if let Some(sid) = ompsdk::session_id(card) {
        return ompsdk_track::answer_ask(db, card, sid, req, launch);
    }
    if let Some(sid) = dsh_track::session_id(card) {
        return dsh_track::answer_ask(db, card, sid, req);
    }
    let pane = card
        .source
        .pane
        .as_deref()
        .ok_or_else(|| "ask card has no pane".to_owned())?;
    let panes = tmux::list_panes().map_err(|error| error.to_string())?;
    let target = panes
        .iter()
        .find(|candidate| candidate.id == pane)
        .ok_or_else(|| "pane not found".to_owned())?;
    if omp::classify(&target.title) != PaneState::Asking {
        return Err("pane is not asking".to_owned());
    }
    let path = omp::transcript_path(target)
        .ok_or_else(|| "ask transcript not found".to_owned())?;
    let active_call = omp::pending_ask(&path)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "ask dialog not found".to_owned())?;
    if card.tool_call_id.as_deref() != Some(active_call.tool_call_id.as_str()) {
        return Err("ask card no longer matches active dialog".to_owned());
    }
    let form = active_call.form.as_ref();
    let words = |control: &omp::HtmlControl| matches!(control, omp::HtmlControl::Words { .. });
    if active_call.questions.iter().any(|question| question.multi)
        || form.is_some_and(|form| form.controls.iter().any(words))
        || omp::ask_folded(&tmux::screen(pane).map_err(|error| error.to_string())?)
    {
        return answer_in_words(db, card, req, pane);
    }
    if let Some(form) = form {
        return answer_html_form(db, card, req, pane, form);
    }
    if !card.questions.is_empty() {
        return answer_questions(db, card, req, pane);
    }
    let screen = tmux::capture(pane, 60).map_err(|error| error.to_string())?;
    let cursor = omp::dialog_cursor(&screen)
        .ok_or_else(|| "ask dialog not found".to_owned())?
        .0;
    let row = answer_row(card.options.len(), req.option, req.text.as_deref())?;
    type_row(pane, cursor, row, req.text.as_deref())?;
    thread::sleep(DIALOG_SETTLE);
    if tmux::capture(pane, 60)
        .map_err(|error| error.to_string())?
        .contains("╭─ Ask")
    {
        return Err("dialog still open".to_owned());
    }
    if record_swipe(
        db,
        &card.id,
        "done",
        (row < card.options.len()).then_some(row),
        req.text.clone(),
        req.note.clone(),
        Some("typed".to_owned()),
    ) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Time omp's dialog needs to redraw after a key press before a capture reads it.
const DIALOG_SETTLE: Duration = Duration::from_millis(400);

/// Map one answer to the dialog row to press: an option index, or the Other row
/// (one past the last option) for custom text. Text must be nonempty after
/// trimming, because omp drops a whitespace-only custom answer.
fn answer_row(options: usize, option: Option<usize>, text: Option<&str>) -> Result<usize, String> {
    let other = options;
    match (option, text) {
        (Some(index), Some(text)) => {
            if index != other || text.trim().is_empty() {
                return Err("text requires the Other option and nonempty text".to_owned());
            }
            Ok(index)
        }
        (Some(index), None) if index < other => Ok(index),
        (Some(_), None) => Err("option is out of range or selects Other".to_owned()),
        (None, Some(text)) if !text.trim().is_empty() => Ok(other),
        (None, Some(_)) => Err("Other requires nonempty text".to_owned()),
        (None, None) => Err("ask answer needs an option or text".to_owned()),
    }
}

/// Move the dialog cursor from `cursor` to `row`, press Enter, and for custom
/// text settle, then type it (which submits the prompt with its own Enter).
fn type_row(pane: &str, cursor: usize, row: usize, text: Option<&str>) -> Result<(), String> {
    let (key, moves) = toward(cursor, row);
    for _ in 0..moves {
        tmux::send_keys(pane, &[key]).map_err(|error| error.to_string())?;
    }
    tmux::send_keys(pane, &["Enter"]).map_err(|error| error.to_string())?;
    if let Some(text) = text {
        thread::sleep(DIALOG_SETTLE);
        tmux::send_text(pane, text).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The arrow key that moves a cursor from row `from` to row `to`, and how often to press it.
fn toward(from: usize, to: usize) -> (&'static str, usize) {
    (if from < to { "Down" } else { "Up" }, from.abs_diff(to))
}

/// One key press, or text pasted into the focused field, while answering an HTML ask.
#[derive(Debug, Clone, Copy)]
enum FormStep<'a> {
    Key(&'static str),
    Paste(&'a str),
}

/// Keys that answer one HTML control. `row` is its validated option row; `row == options` is the
/// custom-text row and `text` is that text. Every key starts from the control's first stop.
fn html_steps<'a>(
    control: &omp::HtmlControl,
    options: usize,
    row: usize,
    text: Option<&'a str>,
) -> Result<Vec<FormStep<'a>>, String> {
    use FormStep::{Key, Paste};
    let custom = row == options;
    let mut steps = Vec::new();
    match *control {
        omp::HtmlControl::Radio { other: false, .. } if custom => {
            return Err("question does not accept Other".to_owned());
        }
        omp::HtmlControl::Radio { leave_unselected: true, .. } if row == 0 => steps.push(Key("Tab")),
        omp::HtmlControl::Radio { enabled, leave_unselected, start, .. } => {
            let target = if custom { enabled } else { row - usize::from(leave_unselected) };
            let (key, moves) = toward(start, target);
            steps.extend(std::iter::repeat_n(Key(key), moves));
            if custom {
                steps.extend([Key("C-u"), Key("C-k"), Paste(text.unwrap_or_default())]);
            }
            steps.push(Key("Enter"));
        }
        omp::HtmlControl::Select { .. } if custom => {
            return Err("select does not accept Other".to_owned());
        }
        omp::HtmlControl::Select { leave_unselected: true, .. } if row == 0 => steps.push(Key("Enter")),
        omp::HtmlControl::Select { enabled, leave_unselected } => {
            steps.push(Key("Space"));
            steps.extend(std::iter::repeat_n(Key("Up"), enabled));
            steps.extend(std::iter::repeat_n(Key("Down"), row - usize::from(leave_unselected)));
            steps.extend([Key("Enter"), Key("Enter")]);
        }
        omp::HtmlControl::Checkbox if custom => {
            return Err("checkbox does not accept Other".to_owned());
        }
        omp::HtmlControl::Checkbox => {
            if row == 1 {
                steps.push(Key("Space"));
            }
            steps.push(Key("Enter"));
        }
        omp::HtmlControl::Text { multiline, initial_lines } if custom => {
            if multiline {
                steps.extend(std::iter::repeat_n(Key("C-u"), 2 * initial_lines));
                steps.push(Key("C-a"));
                steps.extend(std::iter::repeat_n(Key("C-k"), 2 * initial_lines));
            } else {
                steps.extend([Key("C-u"), Key("C-k")]);
            }
            steps.extend([Paste(text.unwrap_or_default()), Key("Enter")]);
        }
        omp::HtmlControl::Text { .. } => steps.push(Key("Enter")),
        omp::HtmlControl::Words { .. } => {
            return Err("question is answered in words".to_owned());
        }
    }
    Ok(steps)
}

/// Answer an HTML ask (`ask.arguments.html`) field by field. Validate every answer before the first
/// key. Then Down releases the composer guard, one BTab per field returns to the first field, each
/// field's keys run with a settle, and Enter submits. A dialog still open leaves the card queued.
fn answer_html_form(
    db: &Db,
    card: &Card,
    req: &AnswerReq,
    pane: &str,
    form: &omp::HtmlAskForm,
) -> Result<(), String> {
    let counts = if card.questions.is_empty() {
        vec![card.options.len()]
    } else {
        card.questions.iter().map(|question| question.options.len()).collect()
    };
    let answers = answers_of(req);
    if counts.len() != form.controls.len() || answers.len() != form.controls.len() {
        return Err("ask answer needs one answer per question".to_owned());
    }
    let mut rows = Vec::with_capacity(answers.len());
    let mut fields = Vec::with_capacity(answers.len());
    for ((control, count), answer) in form.controls.iter().zip(&counts).zip(&answers) {
        let row = answer_row(*count, answer.option, answer.text.as_deref())?;
        fields.push(html_steps(control, *count, row, answer.text.as_deref())?);
        rows.push(row);
    }
    let screen = tmux::capture(pane, 60).map_err(|error| error.to_string())?;
    if !screen.contains("╭─ Ask") {
        return Err("ask dialog not found".to_owned());
    }
    tmux::send_keys(pane, &["Down"]).map_err(|error| error.to_string())?;
    for _ in &form.controls {
        tmux::send_keys(pane, &["BTab"]).map_err(|error| error.to_string())?;
    }
    thread::sleep(DIALOG_SETTLE);
    for steps in fields {
        for step in steps {
            let sent = match step {
                FormStep::Key(key) => tmux::send_keys(pane, &[key]),
                FormStep::Paste(text) => tmux::paste_text(pane, text),
            };
            sent.map_err(|error| error.to_string())?;
        }
        thread::sleep(DIALOG_SETTLE);
    }
    tmux::send_keys(pane, &["Enter"]).map_err(|error| error.to_string())?;
    thread::sleep(DIALOG_SETTLE);
    if tmux::capture(pane, 60)
        .map_err(|error| error.to_string())?
        .contains("╭─ Ask")
    {
        return Err("dialog still open".to_owned());
    }
    let (option, text) = if card.questions.is_empty() {
        ((rows[0] < counts[0]).then_some(rows[0]), req.text.clone())
    } else {
        let summary = card
            .questions
            .iter()
            .zip(&answers)
            .map(|(question, answer)| {
                let shown = answer
                    .option
                    .and_then(|index| question.options.get(index))
                    .map(|option| option.label.clone())
                    .or_else(|| answer.text.clone())
                    .unwrap_or_default();
                format!("{}: {}", question.label, shown)
            })
            .collect::<Vec<_>>()
            .join("; ");
        (None, Some(summary))
    };
    if record_swipe(
        db,
        &card.id,
        "done",
        option,
        text,
        req.note.clone(),
        Some("typed".to_owned()),
    ) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Answer a multi-question ask card in its pane: walk to the review tab, enter
/// every question from its first tab, confirm the review, and submit. Any
/// mismatch sends no Enter on the review and leaves the card queued.
fn answer_questions(db: &Db, card: &Card, req: &AnswerReq, pane: &str) -> Result<(), String> {
    if req.answers.len() != card.questions.len() {
        return Err("ask answer needs one answer per question".to_owned());
    }
    let rows: Vec<usize> = card
        .questions
        .iter()
        .zip(&req.answers)
        .map(|(question, answer)| answer_row(question.options.len(), answer.option, answer.text.as_deref()))
        .collect::<Result<_, _>>()?;
    let screen = tmux::capture(pane, 60).map_err(|error| error.to_string())?;
    if omp::dialog_cursor(&screen).is_none() && omp::review_answers(&screen).is_none() {
        return Err("ask dialog not found".to_owned());
    }
    // A prompt editor holding text swallows every key until Up or Down; release
    // that guard before walking tabs. A moved cursor is harmless: every step
    // captures the screen again.
    tmux::send_keys(pane, &["Up"]).map_err(|error| error.to_string())?;
    thread::sleep(DIALOG_SETTLE);
    if !tmux::capture(pane, 60)
        .map_err(|error| error.to_string())?
        .contains("╭─ Ask")
    {
        return Err("ask dialog not found".to_owned());
    }
    let mut review = None;
    for _ in 0..card.questions.len() {
        tmux::send_keys(pane, &["BTab"]).map_err(|error| error.to_string())?;
        thread::sleep(DIALOG_SETTLE);
        let screen = tmux::capture(pane, 60).map_err(|error| error.to_string())?;
        if let Some(rows) = omp::review_answers(&screen) {
            review = Some(rows);
            break;
        }
        if !screen.contains("╭─ Ask") {
            return Err("ask dialog not found".to_owned());
        }
    }
    review.ok_or_else(|| "ask review tab not found".to_owned())?;
    tmux::send_keys(pane, &["Tab"]).map_err(|error| error.to_string())?;
    for (index, (question, answer)) in
        card.questions.iter().zip(&req.answers).enumerate()
    {
        thread::sleep(DIALOG_SETTLE);
        let screen = tmux::capture(pane, 60).map_err(|error| error.to_string())?;
        let cursor = omp::dialog_cursor(&screen)
            .filter(|(_, total)| *total == question.options.len() + 1)
            .map(|(cursor, _)| cursor)
            .ok_or_else(|| format!("ask dialog does not show question {}", index + 1))?;
        type_row(pane, cursor, rows[index], answer.text.as_deref())?;
    }
    thread::sleep(DIALOG_SETTLE);
    let screen = tmux::capture(pane, 60).map_err(|error| error.to_string())?;
    if !omp::review_answers(&screen)
        .is_some_and(|shown| review_shows(&shown, card, &req.answers))
    {
        return Err("ask review does not match the answers".to_owned());
    }
    tmux::send_keys(pane, &["Enter"]).map_err(|error| error.to_string())?;
    thread::sleep(DIALOG_SETTLE);
    if tmux::capture(pane, 60)
        .map_err(|error| error.to_string())?
        .contains("╭─ Ask")
    {
        return Err("dialog still open".to_owned());
    }
    let text = card
        .questions
        .iter()
        .zip(&req.answers)
        .map(|(question, answer)| {
            let answer = answer
                .option
                .and_then(|index| question.options.get(index))
                .map(|option| option.label.clone())
                .or_else(|| answer.text.clone())
                .unwrap_or_default();
            format!("{}: {}", question.label, answer)
        })
        .collect::<Vec<_>>()
        .join("; ");
    if record_swipe(
        db,
        &card.id,
        "done",
        None,
        Some(text),
        req.note.clone(),
        Some("typed".to_owned()),
    ) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// True when the review rows the pane shows match one answer per question:
/// `label: value` rows where value is the option label (with or without
/// `(Recommended)`) or `“text”` with whitespace collapsed; a row truncated
/// with `…` matches when the visible part prefixes an accepted value.
fn review_shows(rows: &[String], card: &Card, answers: &[events::Answer]) -> bool {
    rows.len() == card.questions.len()
        && card
            .questions
            .iter()
            .zip(answers)
            .zip(rows)
            .all(|((question, answer), row)| {
                let value = row
                    .strip_prefix(&format!("{}: ", question.label))
                    .or_else(|| row.split_once(": ").map(|(_, rest)| rest));
                let Some(value) = value else {
                    return false;
                };
                let mut accepted = answer
                    .option
                    .and_then(|index| question.options.get(index))
                    .map(|option| vec![option.label.clone(), format!("{} (Recommended)", option.label)])
                    .unwrap_or_default();
                if let Some(text) = answer.text.as_deref().filter(|text| !text.trim().is_empty()) {
                    accepted.push(format!(
                        "“{}”",
                        text.split_whitespace().collect::<Vec<_>>().join(" ")
                    ));
                }
                accepted.iter().any(|form| {
                    value == form
                        || value.strip_suffix('…').is_some_and(|prefix| {
                            !prefix.is_empty() && form.starts_with(prefix)
                        })
                })
            })
}

fn answer_plan(db: &Db, card: &Card, req: &AnswerReq, launch: &Launch) -> Result<(), String> {
    let answer_lock = db.answer_lock(&card.id);
    let _answer_guard = answer_lock.lock().unwrap();
    let swipe = db
        .card(&card.id)
        .map_err(|error| error.to_string())?
        .and_then(|(_, swipe)| swipe);
    if !queued_for_answer(swipe.as_ref()) {
        return Err("card is not queued".to_owned());
    }
    let dsh = dsh_track::session_id(card);
    let engine = if dsh.is_some() {
        Engine::Dsh
    } else if ompsdk::session_id(card).is_some() {
        Engine::Ompsdk
    } else {
        Engine::Omp
    };
    // omp's Plan Review slider lists roles only, so its execution model keeps the role's level.
    if engine == Engine::Omp && req.executor_thinking.is_some() {
        return Err("an omp plan review keeps the role's own thinking level".to_owned());
    }
    let executor = model_selector(req.executor.as_deref())?;
    // An effort belongs to the executor model, which must be named with it. dsh has a default one.
    let executor_effort = executor_effort(req.executor_thinking.as_deref())?;
    if executor_effort.is_some() && executor.is_none() && dsh.is_none() {
        return Err("execution effort needs an execution model".to_owned());
    }
    let refinement = req
        .text
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .or_else(|| req.note.as_deref().filter(|text| !text.trim().is_empty()))
        .map(str::trim);
    let (option, refinement) = match req.option {
        Some(0) if req.text.as_deref().is_none_or(str::is_empty) => (Some(0), None),
        Some(0) => return Err("Approve does not accept text".to_owned()),
        Some(1) if executor.is_none() => (Some(1), Some(refinement.ok_or_else(|| "Refine requires nonempty text".to_owned())?)),
        Some(1) => return Err("execution model requires Approve".to_owned()),
        None if executor.is_none() => (None, Some(refinement.ok_or_else(|| "Refine requires nonempty text".to_owned())?)),
        None => return Err("execution model requires Approve".to_owned()),
        Some(_) => return Err("unknown plan option".to_owned()),
    };
    if let Some(sid) = dsh {
        return dsh_track::answer_plan(db, card, sid, req, refinement, executor, executor_effort, launch);
    }
    if let Some(sid) = ompsdk::session_id(card) {
        // Approve runs the plan on the daemon's executor unless the answer names a model, and
        // on omp's smol role when the daemon names none.
        let executor = executor.or_else(|| {
            if option != Some(0) {
                return None;
            }
            launch.omp_executor().or_else(|| ompsdk::has_role("smol").then_some("@smol"))
        });
        // An approval that names no effort runs the execution model at its own default level.
        let default_effort = executor.and_then(|executor| default_executor_effort(Some(executor)));
        return ompsdk_track::answer_plan(
            db,
            card,
            sid,
            req,
            ompsdk_track::PlanChoice {
                option,
                refinement,
                executor,
                executor_effort: executor_effort.or(default_effort.as_deref()),
            },
            launch,
        );
    }
    let pane = card
        .source
        .pane
        .as_deref()
        .ok_or_else(|| "plan card has no pane".to_owned())?;
    let mut screen = tmux::screen(pane).map_err(|error| error.to_string())?;
    if !omp::plan_review_open(&screen) {
        return Err("plan review is not open".to_owned());
    }

    let recorded = if option == Some(0) {
        // An answer that names no role moves the slider to the daemon's executor when the
        // review offers that role, and to the smol role when it offers that one.
        let executor = executor.or_else(|| {
            let (roles, _) = omp::plan_execution_models(&screen)?;
            let offered = |selector: &&str| {
                selector.strip_prefix('@').is_some_and(|role| roles.iter().any(|candidate| candidate == role))
            };
            launch.omp_executor().filter(offered).or_else(|| Some("@smol").filter(offered))
        });
        let role = if let Some(executor) = executor {
            let role = executor
                .strip_prefix('@')
                .filter(|role| !role.is_empty())
                .ok_or_else(|| "plan executor must be an omp @role".to_owned())?;
            let (roles, selected) = omp::plan_execution_models(&screen)
                .ok_or_else(|| "plan review has no execution model selector".to_owned())?;
            let target = roles
                .iter()
                .position(|candidate| candidate == role)
                .ok_or_else(|| format!("plan review does not offer {executor}"))?;
            if target != selected {
                let key = if target < selected { "Left" } else { "Right" };
                for _ in 0..target.abs_diff(selected) {
                    tmux::send_keys(pane, &[key]).map_err(|error| error.to_string())?;
                }
                thread::sleep(DIALOG_SETTLE);
                screen = tmux::screen(pane).map_err(|error| error.to_string())?;
                let (shown_roles, shown) = omp::plan_execution_models(&screen)
                    .filter(|_| omp::plan_review_open(&screen))
                    .ok_or_else(|| "plan review has no execution model selector".to_owned())?;
                if shown_roles.get(shown).map(String::as_str) != Some(role) {
                    return Err(format!("plan execution model is not {executor}"));
                }
            }
            Some(executor.to_owned())
        } else {
            None
        };
        tmux::send_keys(pane, &["Enter"]).map_err(|error| error.to_string())?;
        record_swipe(db, &card.id, "done", option, role, req.note.clone(), Some("typed".to_owned()))
    } else {
        refine_plan(pane, refinement.unwrap())?;
        record_swipe(
            db,
            &card.id,
            "done",
            option,
            refinement.map(str::to_owned),
            req.note.clone(),
            Some("typed".to_owned()),
        )
    };
    if recorded {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// Move Plan Review's `❯` onto `label` and confirm it. Every move is read back, because omp
/// skips a disabled row, so counting presses cannot land on the row. Confirms only when the
/// marked row is `label`, so a Refine can never submit another choice such as Approve.
fn confirm_plan_option(pane: &str, label: &str) -> Result<(), String> {
    for _ in 0..10 {
        let screen = tmux::screen(pane).map_err(|error| error.to_string())?;
        if !omp::plan_review_open(&screen) {
            return Err("plan review is not open".to_owned());
        }
        let (rows, selected) = omp::plan_review_options(&screen)
            .ok_or_else(|| "plan review has no options".to_owned())?;
        let target = rows
            .iter()
            .position(|row| row == label)
            .ok_or_else(|| format!("plan review does not offer {label}"))?;
        if target == selected {
            tmux::send_keys(pane, &["Enter"]).map_err(|error| error.to_string())?;
            return Ok(());
        }
        let key = if target > selected { "Down" } else { "Up" };
        tmux::send_keys(pane, &[key]).map_err(|error| error.to_string())?;
        thread::sleep(DIALOG_SETTLE);
    }
    Err(format!("plan review did not select {label}"))
}

/// Refine a plan. omp's Plan Review lists `Refine plan` only once the review carries comments.
/// Without that row, Escape closes the review, and the feedback goes to the planner's prompt once
/// the overlay has closed. Nothing else is sent while the overlay is still open.
fn refine_plan(pane: &str, refinement: &str) -> Result<(), String> {
    let screen = tmux::screen(pane).map_err(|error| error.to_string())?;
    let offers_refine = omp::plan_review_options(&screen)
        .is_some_and(|(rows, _)| rows.iter().any(|row| row == "Refine plan"));
    if offers_refine {
        confirm_plan_option(pane, "Refine plan")?;
    } else {
        tmux::send_keys(pane, &["Escape"]).map_err(|error| error.to_string())?;
    }
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(100));
        let screen = tmux::screen(pane).map_err(|error| error.to_string())?;
        if omp::plan_review_open(&screen) || !omp::plan_mode_on(&screen) {
            continue;
        }
        return tmux::send_text(pane, refinement).map_err(|error| error.to_string());
    }
    let screen = tmux::screen(pane).map_err(|error| error.to_string())?;
    if omp::plan_review_open(&screen) {
        return Err("plan review did not close".to_owned());
    }
    Err("plan review approved the plan instead of refining".to_owned())
}

/// Completes a card's Dagu gate with one decision. Dagu refuses a repeat with other input, so a
/// completed gate keeps its first answer.
fn complete_gate(launch: &Launch, gate: &events::Gate, decision: &str) -> Result<(), String> {
    let home = launch
        .dagu_home
        .as_deref()
        .ok_or_else(|| "Dagu gate needs --dagu-home".to_owned())?;
    let output = std::process::Command::new(home.join("bin/dagu"))
        .arg("human-task")
        .arg("complete")
        .arg("--dagu-home")
        .arg(home)
        .arg("--config")
        .arg(home.join("config.yaml"))
        .arg("--run-id")
        .arg(&gate.run)
        .arg("--step")
        .arg(&gate.step)
        .arg("--input")
        .arg(format!("decision={decision}"))
        .arg(&gate.dag)
        .output()
        .map_err(|error| format!("Dagu gate: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&output.stderr).into_owned() + &String::from_utf8_lossy(&output.stdout);
    let last = text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("exit failed");
    Err(format!("Dagu gate: {}", last.trim()))
}

/// Dismisses the gate of a card that was handled without a decision. A failure goes to stderr.
pub(crate) fn end_gate(card: &Card, launch: &Launch) {
    let Some(gate) = card.gate.as_ref() else {
        return;
    };
    if let Err(error) = complete_gate(launch, gate, "dismiss") {
        eprintln!("triage: {error}");
    }
}

/// Starts a session from the words typed on a gated card. Dispatch dismisses the gate.
fn answer_gated_with_words(db: &Db, card: &Card, req: &AnswerReq, launch: &Launch) -> Result<(), String> {
    let chosen = match req.option {
        Some(index) => {
            let option = card.options.get(index).ok_or_else(|| "finding option is out of range".to_owned())?;
            Some(format!("Chosen option: {}", option.label))
        }
        None => None,
    };
    let note = [chosen.as_deref(), req.text.as_deref(), req.note.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let task = match req.task.as_deref() {
        None => Task::Act,
        Some(value) => Task::parse(value).ok_or_else(|| "unknown task".to_owned())?,
    };
    dispatch(db, card, answer_start(req, launch)?, task, Some(&note), launch, None, true)
}

/// A record-only finding launches nothing. Its answer is the swipe alone, an option, the text
/// verbatim, or both. An option that carries a draft may come with the user's edit of it.
fn answer_record_only(db: &Db, card: &Card, req: &AnswerReq, launch: &Launch) -> Result<(), String> {
    let text = req.text.clone().filter(|text| !text.trim().is_empty());
    let draft = req.draft.clone().filter(|draft| !draft.trim().is_empty());
    if req.option.is_none() && text.is_none() {
        return Err("record-only answer needs an option or text".to_owned());
    }
    let option = req.option.and_then(|index| card.options.get(index));
    if let Some(option) = option {
        let note = req.note.as_deref().is_some_and(|note| !note.trim().is_empty());
        match option.needs {
            Some(events::Needs::Text) if text.is_none() => return Err(format!("{} needs Your text", option.label)),
            Some(events::Needs::TextOrNote) if text.is_none() && !note => {
                return Err(format!("{} needs Your text or the note", option.label));
            }
            _ => {}
        }
    }
    if req.option.is_some_and(|index| index >= card.options.len()) {
        return Err("finding option is out of range".to_owned());
    }
    // The edit takes the place of one option's draft. Only that option may carry it.
    if draft.is_some() && option.is_none_or(|option| option.draft.is_none()) {
        return Err("an edited draft needs the option whose draft it edits".to_owned());
    }
    let answer_lock = db.answer_lock(&card.id);
    let _answer_guard = answer_lock.lock().unwrap();
    let swipe = db
        .card(&card.id)
        .map_err(|error| error.to_string())?
        .and_then(|(_, swipe)| swipe);
    if !queued_for_answer(swipe.as_ref()) {
        return Err("card is not queued".to_owned());
    }
    if let (Some(gate), Some(index)) = (card.gate.as_ref(), req.option) {
        let decision = gate.decisions.get(index).ok_or_else(|| "finding option is out of range".to_owned())?;
        complete_gate(launch, gate, decision)?;
    }
    db.swipe(&Swipe {
        card: card.id.clone(),
        action: "done".to_owned(),
        option: req.option,
        text,
        note: req.note.clone(),
        draft,
        until_ms: None,
        reason: Some("recorded".to_owned()),
        at_ms: events::now_ms(),
    })
    .map_err(|_| "could not record swipe".to_owned())
}

fn answer_finding(
    db: &Db,
    card: &Card,
    req: &AnswerReq,
    launch: &Launch,
    image: Option<&Upload>,
    image_may_be_handed_off: &mut bool,
) -> Result<(), String> {
    let answer_lock = db.answer_lock(&card.id);
    let _answer_guard = answer_lock.lock().unwrap();
    let swipe = db
        .card(&card.id)
        .map_err(|error| error.to_string())?
        .and_then(|(_, swipe)| swipe);
    if !queued_for_answer(swipe.as_ref()) {
        return Err("card is not queued".to_owned());
    }
    if !card.questions.is_empty() {
        return answer_finding_questions(db, card, req, launch, image, image_may_be_handed_off, swipe.as_ref());
    }
    let index = req
        .option
        .ok_or_else(|| "finding answer needs an option".to_owned())?;
    let option = card
        .options
        .get(index)
        .ok_or_else(|| "finding option is out of range".to_owned())?;
    let start = answer_start(req, launch)?;
    let task = match req.task.as_deref() {
        None => option_task(&option.label),
        Some(value) => Task::parse(value).ok_or_else(|| "unknown task".to_owned())?,
    };
    let label = launch_label(start, task);
    let pane = finding_pane_for_answer(
        db,
        card,
        launch,
        image,
        image_may_be_handed_off,
        swipe.as_ref(),
        start,
        (index, req.note.as_deref(), &label),
        task,
        || finding_brief(card, option, req.note.as_deref(), start, task),
    )?;
    // A request that names no mode or task keeps the option label as the reply card's Task.
    let named = req.mode.is_some() || req.task.is_some();
    if record_swipe(
        db,
        &card.id,
        "done",
        Some(index),
        named.then(|| label.clone()),
        req.note.clone(),
        Some(format!("launched {pane}")),
    ) {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// The pane a finding answer runs in: the pane already tagged with this answer, else a launch
/// an earlier attempt left pending, else a new session. A new session is recorded as pending
/// before it is tagged, so a retry after a failed tag finds it.
#[allow(clippy::too_many_arguments)]
fn finding_pane_for_answer(
    db: &Db,
    card: &Card,
    launch: &Launch,
    image: Option<&Upload>,
    image_may_be_handed_off: &mut bool,
    swipe: Option<&Swipe>,
    start: Start,
    (option, note, label): (usize, Option<&str>, &str),
    task: Task,
    brief: impl FnOnce() -> String,
) -> Result<String, String> {
    // ompsdk sessions have no tmux pane to find or tag.
    let no_pane = launch.engine != Engine::Omp;
    let tagged_pane = if no_pane {
        None
    } else {
        tmux::finding_pane(&card.id, option, note, label).map_err(|error| error.to_string())?
    };
    let pending_pane = if tagged_pane.is_none() {
        recover_pending_finding_pane(db, swipe, option, note, label)?
    } else {
        None
    };
    let (pane, needs_tag) = if let Some(pane) = tagged_pane {
        (pane, false)
    } else if let Some(pane) = pending_pane {
        (pane, true)
    } else {
        let path = write_brief(db, brief())?;
        let pane = crate::metrics::launched(launch, start, task, launch_brief(
            db,
            card,
            launch,
            &path,
            start,
            image,
            false,
            Some(image_may_be_handed_off),
            task == Task::Investigate,
        ))?;
        let pending = record_pending_finding_pane(db, &card.id, option, note, &pane, label);
        if !no_pane {
            tmux::tag_finding_pane(&pane, &card.id, option, note, label)
                .map_err(|error| error.to_string())?;
        }
        pending?;
        (pane, false)
    };
    if needs_tag && !no_pane {
        tmux::tag_finding_pane(&pane, &card.id, option, note, label)
            .map_err(|error| error.to_string())?;
    }
    Ok(pane)
}

/// Answer a finding with native questions. One session takes every decision in its brief.
/// When every decision is Skip or Keep, the finding is recorded done without a launch.
fn answer_finding_questions(
    db: &Db,
    card: &Card,
    req: &AnswerReq,
    launch: &Launch,
    image: Option<&Upload>,
    image_may_be_handed_off: &mut bool,
    swipe: Option<&Swipe>,
) -> Result<(), String> {
    if req.option.is_some() || req.text.is_some() {
        return Err("finding questions take answers, not a top-level option or text".to_owned());
    }
    if req.answers.len() != card.questions.len() {
        return Err("finding answer needs one answer per question".to_owned());
    }
    let start = answer_start(req, launch)?;
    let task = match req.task.as_deref().map(Task::parse) {
        None => Task::Act,
        Some(None) => return Err("unknown task".to_owned()),
        Some(Some(Task::Investigate)) => {
            return Err("finding questions take every task except investigate".to_owned());
        }
        Some(Some(task)) => task,
    };
    let decisions = card
        .questions
        .iter()
        .zip(&req.answers)
        .map(|(question, answer)| {
            finding_decision(question, answer).map(|decision| (question, decision))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let summary = decisions
        .iter()
        .enumerate()
        .map(|(index, (question, decision))| {
            format!("{}. {}: {}", index + 1, question.label, decision.label())
        })
        .collect::<Vec<_>>()
        .join("; ");
    let recorded = if decisions.iter().all(|(_, decision)| decision.takes_no_action()) {
        record_swipe(
            db,
            &card.id,
            "done",
            None,
            Some(summary),
            req.note.clone(),
            Some("answered".to_owned()),
        )
    } else {
        // The identity names every answer and the note, so a retry must repeat both exactly.
        let identity = format!("{summary}\n{}", req.note.as_deref().unwrap_or_default());
        let label = launch_label(start, task);
        // One past the last option, so no real option matches the tag.
        let pane = finding_pane_for_answer(
            db,
            card,
            launch,
            image,
            image_may_be_handed_off,
            swipe,
            start,
            (card.options.len(), Some(identity.as_str()), &label),
        task,
            || finding_answers_brief(card, &decisions, req.note.as_deref(), start, task),
        )?;
        record_swipe(
            db,
            &card.id,
            "done",
            None,
            Some(format!("{label}: {summary}")),
            req.note.clone(),
            Some(format!("launched {pane}")),
        )
    };
    if recorded {
        Ok(())
    } else {
        Err("could not record swipe".to_owned())
    }
}

/// What one answer chose: one of the question's options, or the custom text for Other.
enum FindingDecision<'a> {
    Authored(&'a CardOption),
    Other(&'a str),
}

impl FindingDecision<'_> {
    /// The decision as the summary names it.
    fn label(&self) -> String {
        match self {
            Self::Authored(option) => option.label.clone(),
            Self::Other(text) => format!("Other: {text}"),
        }
    }

    /// Skip and Keep leave the finding untouched.
    fn takes_no_action(&self) -> bool {
        match self {
            Self::Authored(option) => {
                option.label.eq_ignore_ascii_case("skip") || option.label.eq_ignore_ascii_case("keep")
            }
            Self::Other(_) => false,
        }
    }
}

/// Check one answer against its question and resolve it to the decision it names.
fn finding_decision<'a>(
    question: &'a CardQuestion,
    answer: &'a events::Answer,
) -> Result<FindingDecision<'a>, String> {
    let row = answer_row(question.options.len(), answer.option, answer.text.as_deref())?;
    if let Some(option) = question.options.get(row) {
        return Ok(FindingDecision::Authored(option));
    }
    if !question.allow_other {
        return Err(format!("{} does not take custom text", question.label));
    }
    Ok(FindingDecision::Other(answer.text.as_deref().unwrap_or_default().trim()))
}

const FINDING_ANSWER_RULES: &str = "Honor every decision independently. Do as recommended executes that finding's action. Other is Nick's direction for that finding. Investigate first is read-only for that finding: confirm its claims and report evidence, changing nothing for it. Skip and Keep take no action. Do not ask these questions again. Finish investigations before accepted changes, then report the outcome and evidence for every finding.";

/// The brief for a finding answered question by question: each question's full text with its
/// decision, then the rules for all of them, then the usual sections.
fn finding_answers_brief(
    card: &Card,
    decisions: &[(&CardQuestion, FindingDecision<'_>)],
    note: Option<&str>,
    start: Start,
    task: Task,
) -> String {
    let mut brief = format!(
        "# {}\n\n## Situation\n{}\n\n## Task\n{}\n\n## Action\n{}\n\n## Result\n{}\n\n## Finding decisions\n",
        card.title,
        card.star.situation,
        card.star.task,
        card.star.action,
        card.star.result,
    );
    for (number, (question, decision)) in decisions.iter().enumerate() {
        let (chosen, direction) = match decision {
            FindingDecision::Authored(option) => (option.label.as_str(), ""),
            FindingDecision::Other(text) => ("Other", *text),
        };
        brief.push_str(&format!(
            "\n### {}. {}\n{}\nDecision: {chosen}\nDirection: {direction}\n",
            number + 1,
            question.label,
            question.question,
        ));
    }
    brief.push_str(&format!(
        "\n## Direction from the user (overrides the action and any skill)\n{}\n\n## References\n",
        direction_of(note, task)
    ));
    push_refs(&mut brief, card);
    brief.push_str(&format!("\n## Rules for these decisions\n{FINDING_ANSWER_RULES}\n"));
    push_instructions(&mut brief, start);
    brief
}

fn recover_pending_finding_pane(
    db: &Db,
    swipe: Option<&Swipe>,
    option: usize,
    note: Option<&str>,
    label: &str,
) -> Result<Option<String>, String> {
    let Some(swipe) = swipe.filter(|swipe| swipe.action == "later") else {
        return Ok(None);
    };
    let Some(pane) = swipe
        .reason
        .as_deref()
        .and_then(|reason| reason.strip_prefix("launching "))
    else {
        return Ok(None);
    };
    let listed = if let Some(sid) = pane.strip_prefix("ompsdk:") {
        ompsdk_track::tracked(db, sid)
    } else {
        let panes = tmux::list_panes().map_err(|error| error.to_string())?;
        panes.iter().any(|candidate| candidate.id == pane)
    };
    if !listed {
        return Ok(None);
    }
    if swipe.option != Some(option)
        || swipe.note.as_deref() != note
        || swipe.text.as_deref() != Some(label)
    {
        return Err("finding pane was launched with a different answer".to_owned());
    }
    Ok(Some(pane.to_owned()))
}

fn record_pending_finding_pane(
    db: &Db,
    card: &str,
    option: usize,
    note: Option<&str>,
    pane: &str,
    label: &str,
) -> Result<(), String> {
    let now = events::now_ms();
    db.swipe(&Swipe {
        card: card.to_owned(),
        action: "later".to_owned(),
        option: Some(option),
        text: Some(label.to_owned()),
        note: note.map(|note| note.to_owned()),
        draft: None,
        until_ms: Some(now),
        reason: Some(format!("launching {pane}")),
        at_ms: now,
    })
    .map_err(|error| error.to_string())
}

fn pane_source(pane: &tmux::Pane) -> Source {
    let window = pane
        .target
        .rsplit_once('.')
        .map_or(pane.target.as_str(), |(window, _)| window);
    // Title is "π <state glyph> <session title>"; keep only the session title.
    let title = pane
        .title
        .strip_prefix("π ")
        .and_then(|rest| rest.split_once(' ').map(|(_, t)| t))
        .unwrap_or(&pane.title);
    Source {
        uri: format!("tmux://pane/{}", pane.id),
        label: format!("{window} {title}"),
        cwd: pane.cwd.clone(),
        pane: Some(pane.id.clone()),
        target: Some(pane.target.clone()),
    }
}

fn record_swipe(
    db: &Db,
    card: &str,
    action: &str,
    option: Option<usize>,
    text: Option<String>,
    note: Option<String>,
    reason: Option<String>,
) -> bool {
    db.swipe(&Swipe {
        card: card.to_owned(),
        action: action.to_owned(),
        option,
        text,
        note,
        draft: None,
        until_ms: None,
        reason,
        at_ms: events::now_ms(),
    })
    .is_ok()
}
/// Hold a card that owes a report. Its session stays hidden while it resumes inside
/// `NO_REPORT_GRACE`. A failed write leaves the card visible at once, the safe fallback.
fn hold_for_grace(db: &Db, card: &str) {
    let at_ms = events::now_ms();
    let _ = db.swipe(&Swipe {
        card: card.to_owned(),
        action: "later".to_owned(),
        option: None,
        text: None,
        note: None,
        draft: None,
        until_ms: Some(at_ms + NO_REPORT_GRACE.as_millis() as i64),
        reason: Some("grace".to_owned()),
        at_ms,
    });
}

/// End a grace hold on `card` now. The card then shows without waiting out the window. The write
/// counts in `written` so the stream broadcasts it.
fn release_grace(db: &Db, card: &str, written: &mut usize) {
    let Ok(Some((_, Some(swipe)))) = db.card(card) else {
        return;
    };
    if swipe.action != "later" || swipe.reason.as_deref() != Some("grace") || swipe.until_ms.is_none_or(|until| until <= events::now_ms()) {
        return;
    }
    let at_ms = events::now_ms();
    let released = db.swipe(&Swipe {
        card: card.to_owned(),
        action: "later".to_owned(),
        option: None,
        text: None,
        note: None,
        draft: None,
        until_ms: Some(at_ms),
        reason: Some("grace".to_owned()),
        at_ms,
    });
    if released.is_ok() {
        *written += 1;
    }
}

#[cfg(test)]
mod grace_tests {
    use super::*;

    #[test]
    fn a_grace_hold_hides_a_card_until_its_window_ends() {
        let dir = std::env::temp_dir().join(format!("triage-grace-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("triage.sqlite")).unwrap();
        let card = Card {
            id: "done:%9:held".to_owned(),
            kind: Kind::Info,
            priority: 1,
            created_ms: events::now_ms(),
            source: events::Source { uri: "urn:test:grace".to_owned(), label: "grace".to_owned(), ..events::Source::default() },
            title: "Held".to_owned(),
            star: events::Star::default(),
            options: vec![events::CardOption { label: "Acknowledge".to_owned(), ..events::CardOption::default() }],
            allow_other: false,
            questions: Vec::new(),
            body: Some("The index is available.".to_owned()),
            refs: Vec::new(),
            level: Some("info".to_owned()),
            tool_call_id: None,
            record_only: false,
            gate: None,
            report_due: true,
            engine: None,
            status: Some(events::CardStatus::NoFinalReport),
            checks: Vec::new(),
            files: Vec::new(),
        };
        db.insert_card(&card).unwrap();
        hold_for_grace(&db, &card.id);
        let now = events::now_ms();
        assert!(!db.queue(now).unwrap().iter().any(|c| c.id == card.id), "a held card stays out of the queue");
        assert!(db.queue(now + NO_REPORT_GRACE.as_millis() as i64 + 1_000).unwrap().iter().any(|c| c.id == card.id), "the card shows once the window ends");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
fn truncate_chars(mut text: String, limit: usize) -> String {
    if let Some((index, _)) = text.char_indices().nth(limit) {
        text.truncate(index);
        text.push('…');
    }
    text
}
fn brief_heading(brief: &Path, limit: usize) -> Result<String, String> {
    let text = fs::read_to_string(brief).map_err(|error| format!("could not read brief: {error}"))?;
    let heading = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    Ok(truncate_chars(heading.to_owned(), limit))
}

fn push_refs(brief: &mut String, card: &Card) {
    if card.refs.is_empty() && card.files.is_empty() {
        brief.push_str("- None\n");
    } else {
        for reference in &card.refs {
            brief.push_str("- ");
            brief.push_str(reference);
            brief.push('\n');
        }
        for path in &card.files {
            brief.push_str("- ");
            brief.push_str(path);
            brief.push('\n');
        }
    }
}

/// The closing sections of a card or context brief: the mode's instruction, the status
/// contract and the report shape, plus the plan handoff for a plan.
fn push_instructions(brief: &mut String, start: Start) {
    brief.push_str("\n## Instructions\n");
    brief.push_str(match start {
        Start::Goal => GOAL_INSTRUCTION,
        Start::Plan => PLAN_INSTRUCTION,
        Start::PlanInto(..) => PLAN_INTO_INSTRUCTION,
    });
    brief.push_str("\n\n");
    brief.push_str(ENVOY_STATUS_CONTRACT);
    brief.push_str(REPORT_STEP);
    brief.push_str(&plan_handoff(start));
}

fn finding_brief(
    card: &Card,
    option: &CardOption,
    note: Option<&str>,
    start: Start,
    task: Task,
) -> String {
    let mut brief = format!(
        "# {}\n\n## Situation\n{}\n\n## Task\n{}\n\n## Action\n{}\n\n## Result\n{}\n\n## Chosen option\n{}\n\n## Direction\n{}\n\n## Direction from the user (overrides the action and any skill)\n{}\n\n## References\n",
        card.title,
        card.star.situation,
        card.star.task,
        card.star.action,
        card.star.result,
        option.label,
        option.direction.as_deref().unwrap_or_default(),
        direction_of(note, task),
    );
    push_refs(&mut brief, card);
    push_instructions(&mut brief, start);
    brief
}
/// The shape of the report, which follows a status contract in every brief. It is laid out
/// as short paragraphs and lists because the user reads it too, in a plan's copy of it and in
/// the format file a report request names.
const REPORT_STEP: &str = r#"Before you report, finish every step your instructions allow, such as the checks, commit, push or deploy the task calls for, and never hand back a step they allow.

Then report in caveman style, short words and nothing spare, as STAR. Each line starts with its label and holds one sentence:

```
S: the situation the card described
T: the task the brief set
A: what you did, naming every file, skill and system you changed
R: the outcome and the evidence for it, finished work only
```

After `R:`, write one `Remaining:` line for each action item still open, then one `Pending verification:` line for each check that waits on a later event.

- Each line is a plain sentence with no dash that states the action or check and then what holds it: the blocker, the person who must act, or the event it waits on.
- An item is open on `Remaining:` when the requested outcome still needs it, such as a blocked push or a step only the user can take.
- Name the real blocker on every `Remaining:` line for an item the brief asked for, and never name Nick's approval as that blocker. An item the plan left out names the plan's reason.
- A check goes on `Pending verification:` when the work is finished and the check cannot run until a later event. It does not keep the step open, and the same check never goes on a `Remaining:` line.
- Never put an open item or a pending check on an `R:` line.
- Advice for future work, optional improvements, standing rules and finished steps are neither open items nor pending checks.
- A step the requested outcome does not need is not an open item, even when only Nick could approve it, such as an extra check that would sign him out. Name it in the summary only.
- Write `Remaining: none` when no item is open, as every `complete` report does, and `Pending verification: none` when no check waits.

When the work hands back a file for the user to look over, such as a draft, a batch or a document they asked for, write one `Review file:` line for each after those lines, holding only the file's absolute path. Triage shows each one on the card. Leave out source files you changed and every work log, and write no `Review file:` line when there is no such file.

Then write one line that starts `Recommended action:`.

- A non-investigation `complete` report writes `Recommended action: none`.
- An investigation may name one evidence-backed next action.
- An `agent-done` or `incomplete` report may name one remaining item that a session can carry out once Nick approves it, such as a change a standing rule reserves for his approval.
- Write `Recommended action: none` when no qualifying action waits.
- Never recommend unfinished requested work, another slice of the same task, an optional improvement, or a guessed approval blocker. Resume and finish anything your instructions allow.
- The recommended action is never a remaining item that only the user can do or that waits on a later event, never a pending verification check, and never advice for future work, a standing rule or a finished step.

After that line, leave one blank line and end the reply with the summary you would write if this brief asked for no report format. Write it in full for a person to read, including how you checked the work. Keep the STAR, `Remaining`, `Pending verification`, `Review file` and `Recommended action` labels out of the summary, because triage reads those labels anywhere in the reply.

Never ask for, suggest or invite a send anywhere in the reply, and never tell the user how to open or send a draft, because the draft Nick asked for is the finished work. A direction from the user overrides the action above and any skill's default flow. Leave out how you checked, except in the summary.

A later question in this session gets a plain answer with no report. Later work ends with a report in the same shape. Any reply that hands back such a file ends with its `Review file:` line, a plain answer included.
"#;
/// Opens the report section of every brief.
const ENVOY_STATUS_CONTRACT: &str = r#"## Final report

Keep working until every part of the brief is finished or blocked. A part is blocked only when something outside this session stops it, such as an approval Nick owns, access the session lacks or an event that has not happened yet. A check of finished work that can only run after a later event is not a blocked part. A command that timed out or failed is unfinished work. Run it again and fix what it finds. When finished, end with a final reply whose first line is `ENVOY_STATUS: complete`, `ENVOY_STATUS: agent-done` or `ENVOY_STATUS: incomplete`.

- `complete` means the whole requested outcome shipped through the project's normal pipeline, pushed or deployed as the task calls for, and the full test suite passed. Such a report stays `complete` when its only open check waits on a later event, such as the next scheduled run. That check goes on a `Pending verification:` line, never on a `Remaining:` line.
- The full test gate, meaning every test suite and check the project requires, is part of the work, which a report never hands back. Run it to the end on the final tree and fix every failure it reports, including one your change did not cause. Then run it again until it passes. When a run times out or is cut short, start it again with a longer time limit or none and wait for it to finish. It stays open only when something outside this session blocks it, such as access the session lacks or a failure in files another live session is editing.
- Work that is done but has a blocked step left, such as a push or deploy the session cannot make or an approval Nick owns, reports `agent-done` and names that step and what blocks it.
- `incomplete` means the run could not use the method its brief named. A pending check never makes a report `incomplete`.

"#;
/// The Investigate task. It keeps the run read-only and tells the session how an answer
/// reports under the Final report section, which every brief carries.
const INVESTIGATE_DIRECTION: &str = "Investigate and answer. This run is an investigation: test its premise first, confirm each claim against the transcripts, files, mail, live systems and logs it names, and say plainly where the evidence contradicts it. Any action above is a proposal nobody approved, so do not carry it out. Change nothing unless the user asks for a change here, and then make only that change. A run that changed nothing has no test gate, commit, push or deploy: `complete` means the answer is reported with its evidence, and `incomplete` means the question could not be answered and the reply names what blocked it.";
/// The Act task, in Nick's words.
const ACT_DIRECTION: &str = "Do everything reasonably and think hard. Think ponytail: the smallest change that fully solves the task, with smart, efficient, effective and clean decisions.";
/// The Fix task: the Act direction, then Nick's root-cause rule.
const FIX_DIRECTION: &str = "Do everything reasonably and think hard. Think ponytail: the smallest change that fully solves the task, with smart, efficient, effective and clean decisions.\n\nInvestigate and fix the root cause permanently and generically, not just this one problem. Make sure you don't break anything and that this type of problem does not occur again.";
const GOAL_INSTRUCTION: &str = "Take the whole action this brief calls for, end to end in this run. Complete every part and every environment the request covers. Do not stop at the first working slice. Investigate first when the right change is not obvious, then carry it out in the live systems, files and logs it names: make the fix, run the checks, and ship it through the project's normal pipeline. When an in-scope edit may need harness approval, make the normal call and let the harness answer. Do not predict a denial. The direction above narrows or overrides this. Report what you changed and the evidence it works.";

/// The direction a brief carries: the task's text, then the user's note when there is one.
fn direction_of(note: Option<&str>, task: Task) -> String {
    match note.map(str::trim).filter(|note| !note.is_empty()) {
        Some(note) => format!("{}\n\n{note}", task.direction()),
        None => task.direction().to_owned(),
    }
}
const PLAN_INSTRUCTION: &str = "Start in plan mode. Explore read-only, draft a decision-complete plan, and propose it. The plan arrives in the triage inbox for approval. After approval, carry out the work end to end.";
const PLAN_INTO_INSTRUCTION: &str = "Start in plan mode. Explore read-only, draft a decision-complete plan, and propose it. The harness approves the plan on its own. The session then carries out the work end to end on the execution model, and nobody else picks the work up.";
/// omp's default "Approve and execute" starts a fresh session, and Plan into switches to the
/// execution model. The plan carries the report section. The model that carries the work out
/// may be the model that planned it.
const PLAN_REPORT_STEP: &str = "## Plan handoff\n\nApproval starts the work at once. The model that carries the plan out may see only the plan, and it may be you. Open the plan with a section headed \"Brief\" that repeats the brief's task word for word, and give every item it asks for a step. The brief is the approval for everything it asks, purchases included, so no step waits on a second decision. Put an item you will not plan under a heading \"Not planned\" with the reason in one sentence. End the plan with a section headed \"Final report\" that repeats the Final report section above word for word. An approved plan is work to do, never a result to report.";

/// A question from a Plan into planner would stop the run until someone answered it, because
/// nobody reviews that plan.
const PLAN_INTO_STEP: &str = "Because this plan runs without review, do not ask the user anything. Take the recommended default for each open choice and record it under the plan's assumptions.";

/// The plan handoff a plan brief ends with. A Plan into planner also hears that it settles
/// open choices itself.
fn plan_handoff(start: Start) -> String {
    match start {
        Start::Goal => String::new(),
        Start::Plan => format!("\n{PLAN_REPORT_STEP}\n"),
        Start::PlanInto(..) => format!("\n{PLAN_REPORT_STEP}\n\n{PLAN_INTO_STEP}\n"),
    }
}

/// The absolute directory a launch starts in. Empty means the home directory and a leading `~`
/// stands for it, as in the `~/` that Emacs keeps in `default-directory`. A directory that was
/// moved or deleted gives its nearest existing parent, because the omp SDK accepts a missing one
/// and every shell command in the session then fails.
pub fn workdir(cwd: &str) -> Result<String, String> {
    let cwd = cwd.trim();
    let home = || PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".to_owned()));
    let path = match cwd.strip_prefix('~') {
        _ if cwd.is_empty() => home(),
        Some(rest) if rest.is_empty() || rest.starts_with('/') => home().join(rest.trim_start_matches('/')),
        _ if cwd.starts_with('/') => PathBuf::from(cwd),
        _ => return Err(format!("working directory must be absolute: {cwd}")),
    };
    if !path.is_absolute() {
        return Err(format!("working directory must be absolute: {cwd}"));
    }
    let path: PathBuf = path.components().collect();
    let existing = path.ancestors().find(|dir| dir.is_dir()).unwrap_or(&path);
    Ok(existing.display().to_string())
}
fn session_brief(prompt: &str, start: Start, task: Task) -> String {
    let mut brief = format!(
        "{}\n\n{}\n\n{ENVOY_STATUS_CONTRACT}{REPORT_STEP}",
        prompt.trim(),
        task.direction(),
    );
    brief.push_str(&plan_handoff(start));
    brief
}

/// The body a dispatch brief carries. A card without one lists each question with its own text.
fn brief_body(card: &Card) -> String {
    if let Some(body) = &card.body {
        return body.clone();
    }
    card.questions
        .iter()
        .enumerate()
        .map(|(number, question)| {
            let star = question.star.clone().unwrap_or_default();
            let task = match star.task.is_empty() {
                true => question.question.clone(),
                false => star.task,
            };
            [format!("### {}. {}", number + 1, question.label), star.situation, task]
                .into_iter()
                .filter(|part| !part.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}
/// The options a record-only card offers, as brief lines. The session sees what the card asks.
fn options_section(card: &Card) -> String {
    if card.options.is_empty() {
        return String::new();
    }
    let mut out = String::from("## Options\n");
    for (i, option) in card.options.iter().enumerate() {
        out.push_str(&format!("\n{}. {}", i + 1, option.label));
        if option.recommended {
            out.push_str(" (recommended)");
        }
        if let Some(description) = &option.description {
            out.push_str(&format!("\n   {}", description));
        }
    }
    out.push('\n');
    out
}


fn dispatch_brief(
    card: &Card,
    start: Start,
    task: Task,
    note: Option<&str>,
) -> String {
    let mut brief = format!(
        "# {}: {}\n\n## Card\n- Kind: {}\n- Source: {} ({})\n- Priority: {}\n\n## Situation\n{}\n\n## Task\n{}\n\n## Action\n{}\n\n## Result\n{}\n\n## Body\n{}\n\n## Direction from the user (overrides the action and any skill)\n{}\n\n## References\n",
        launch_label(start, task),
        card.title,
        card.card_event_type(),
        card.source.label,
        card.source.uri,
        card.priority,
        card.star.situation,
        card.star.task,
        card.star.action,
        card.star.result,
        brief_body(card),
        direction_of(note, task),
    );
    push_refs(&mut brief, card);
    if card.record_only {
        brief.push_str(&options_section(card));
    }
    push_instructions(&mut brief, start);
    brief
}

/// The brief of a context dispatch, laid out like a card's Dispatch brief with the context in
/// place of the card.
fn context_brief(
    context: &str,
    start: Start,
    task: Task,
    note: &str,
) -> String {
    let context = context.trim();
    let mut brief = format!(
        "# {}: {}\n\n## Context\n{}\n\n## Direction from the user (overrides the action and any skill)\n{}\n",
        launch_label(start, task),
        context.lines().next().unwrap_or_default().trim(),
        context,
        direction_of(Some(note), task),
    );
    push_instructions(&mut brief, start);
    brief
}

fn write_brief(db: &Db, brief: String) -> Result<PathBuf, String> {
    let directory = db.path().with_file_name("briefs");
    if let Some(parent) = directory.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(&directory).map_err(|error| error.to_string())?;
            if !metadata.file_type().is_dir() {
                return Err(error.to_string());
            }
        }
        Err(error) => return Err(error.to_string()),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }
    let path = directory.join(format!("triage-brief-{}.md", uuid::Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(|error| error.to_string())?;
    file.write_all(brief.as_bytes())
        .map_err(|error| error.to_string())?;
    fs::canonicalize(path).map_err(|error| error.to_string())
}

fn write_plan_overlay(brief: &Path) -> Result<PathBuf, String> {
    let directory = brief
        .parent()
        .ok_or_else(|| "brief has no parent directory".to_owned())?;
    let path = directory.join(format!("plan-mode-{}.yml", uuid::Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(|error| error.to_string())?;
    file.write_all(b"plan:\n  defaultOnStartup: true\n")
        .map_err(|error| error.to_string())?;
    fs::canonicalize(path).map_err(|error| error.to_string())
}

/// Thinking levels `omp --thinking` accepts.
pub const THINKING_LEVELS: &[&str] = &["auto", "off", "minimal", "low", "medium", "high", "xhigh", "max"];

/// tmux session new windows open in when neither the request nor `serve --session` names one.
pub const DEFAULT_SESSION: &str = "triage";

/// The harness a launched session runs in. It is omp in a tmux window or ompsdk through its
/// daemon, or dsh through one `dsh` child per phase.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum Engine {
    #[default]
    Omp,
    /// An omp session the ompsdk daemon runs, driven over ACP.
    Ompsdk,
    /// A dsh session, one `dsh --profile acp` child per phase, driven over stdio ACP.
    Dsh,
}

impl Engine {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "omp" => Some(Self::Omp),
            "ompsdk" => Some(Self::Ompsdk),
            "dsh" => Some(Self::Dsh),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Omp => "omp",
            Self::Ompsdk => "ompsdk",
            Self::Dsh => "dsh",
        }
    }
    /// The selector space an engine's models belong to. omp and ompsdk share one. dsh names its own.
    pub fn selector_space(self) -> &'static str {
        match self {
            Self::Omp | Self::Ompsdk => "omp",
            Self::Dsh => "dsh",
        }
    }
    /// True when two engines use the same model selector space.
    pub fn shares_selectors(self, other: Self) -> bool {
        self.selector_space() == other.selector_space()
    }
}

/// Where and how triage launches sessions, from `triage serve` flags. Unset omp fields fall
/// back to `DEFAULT_SESSION`, to omp's own configured model and thinking level, and to omp's
/// `smol` role for the execution model.
#[derive(Debug, Clone, Default)]
pub struct Launch {
    pub session: Option<String>,
    pub model: Option<String>,
    pub engine: Engine,
    pub thinking: Option<String>,
    /// Execution model a plan-into start hands its approved plan to when the launch names none.
    /// An approved plan card runs on it too when its answer names none.
    pub executor: Option<String>,
    pub ompsdk_socket: Option<PathBuf>,
    /// The dsh launcher the dsh engine runs for each phase.
    pub dsh_bin: Option<PathBuf>,
    /// Directory holding `models.patch.json`, the route overlay each dsh phase starts with.
    /// Set by `--dsh-route-dir`.
    pub dsh_route_dir: Option<PathBuf>,
    /// Dagu home that holds bin/dagu and config.yaml. Set by `--dagu-home`. A gated card cannot be answered without it.
    pub dagu_home: Option<PathBuf>,
}

impl Launch {
    /// The daemon's `--executor` as an omp selector. A dsh daemon names its own routes there,
    /// which an omp session cannot run.
    pub(crate) fn omp_executor(&self) -> Option<&str> {
        self.executor.as_deref().filter(|_| self.engine.shares_selectors(Engine::Omp))
    }
}

/// Trim an omp model selector and refuse shell characters. A blank selector means unset.
pub fn model_selector(model: Option<&str>) -> Result<Option<&str>, String> {
    let model = model.map(str::trim).filter(|model| !model.is_empty());
    if let Some(model) = model
        && !model.chars().all(|c| c.is_ascii_alphanumeric() || "._:/@-".contains(c))
    {
        return Err(format!("invalid model {model}"));
    }
    Ok(model)
}

/// Validate the launch choices and render the `--model`, `--plan` and `--thinking` flags.
/// omp moves a session onto its `plan` role model whenever plan mode turns on, so the chosen
/// model fills that role too and a plan session stays on it, at the launch's thinking level. An
/// unset model or thinking level leaves the choice to omp's configuration. `@plan` is that role
/// already and omp refuses a plan role that names itself, so it takes no `--plan`.
pub fn launch_flags(model: Option<&str>, thinking: Option<&str>) -> Result<String, String> {
    let model = model_selector(model)?;
    let thinking = thinking_level(thinking)?;
    Ok(format!(
        "{}{}",
        model
            .map(|model| match model.split(':').next() {
                Some("@plan") => format!("--model={model} "),
                _ => format!("--model={model} --plan={} ", plan_selector(model, thinking)),
            })
            .unwrap_or_default(),
        thinking
            .map(|thinking| format!("--thinking={thinking} "))
            .unwrap_or_default(),
    ))
}

/// Whether a selector already ends in one of omp's thinking levels.
fn names_level(selector: &str) -> bool {
    selector
        .rsplit_once(':')
        .is_some_and(|(_, level)| THINKING_LEVELS.contains(&level))
}

/// The plan model selector: the launch model, plus the launch thinking level when the selector
/// names none of its own. `--thinking` covers the session, while plan mode takes the level the
/// plan model carries, so the level is named here too.
fn plan_selector(model: &str, thinking: Option<&str>) -> String {
    match thinking {
        Some(level) if !names_level(model) => format!("{model}:{level}"),
        _ => model.to_owned(),
    }
}

/// Trim a thinking level and check it against `THINKING_LEVELS`. A blank level means unset.
fn thinking_level(thinking: Option<&str>) -> Result<Option<&str>, String> {
    let thinking = thinking.map(str::trim).filter(|t| !t.is_empty());
    if let Some(thinking) = thinking
        && !THINKING_LEVELS.contains(&thinking)
    {
        return Err(format!("unknown thinking level {thinking}"));
    }
    Ok(thinking)
}

/// Trim the execution model's thinking level, which the launch appends to the execution model selector.
pub fn executor_effort(effort: Option<&str>) -> Result<Option<&str>, String> {
    let Some(effort) = effort.map(str::trim).filter(|effort| !effort.is_empty()) else {
        return Ok(None);
    };
    if THINKING_LEVELS.contains(&effort) {
        return Ok(Some(effort));
    }
    Err(format!("unknown execution thinking level {effort}"))
}

/// Check an omp plan-into launch's execution model and effort. omp uses its default smol role
/// when the model is unset.
pub(crate) fn plan_into_choices(
    executor: Option<&str>,
    effort: Option<&str>,
) -> Result<(), String> {
    model_selector(executor)?;
    executor_effort(effort).map(|_| ())
}

/// Check a dsh launch's selectors against its catalog and resolve them into the model and
/// effort each phase runs. A client or a daemon flag may name only the phases the mode runs.
/// Exposed for `triage serve`.
pub fn dsh_launch_choices(launch: &Launch, start: Start<'_>) -> Result<dsh_track::Choices, String> {
    let route_dir = launch
        .dsh_route_dir
        .as_deref()
        .ok_or_else(|| "dsh needs --dsh-route-dir for its Magpie routes".to_owned())?;
    let rows = dsh_track::catalog(route_dir)?;
    let (mode, executor, executor_thinking) = match start {
        Start::Goal => ("goal", None, None),
        Start::PlanInto(executor, effort) => ("plan-into", executor, effort),
        Start::Plan => ("plan", None, None),
    };
    dsh_track::choices(&rows, mode, launch.model.as_deref(), launch.thinking.as_deref(), executor, executor_thinking)
}

/// The thinking level an execution model runs at when the launch names no effort. A selector
/// that names its own level keeps it and gets `None`. A role takes the level its `modelRoles`
/// entry names, and every other model runs at high. An unset model is omp's smol role.
fn default_executor_effort(executor: Option<&str>) -> Option<String> {
    let executor = executor
        .map(str::trim)
        .filter(|executor| !executor.is_empty())
        .unwrap_or("@smol");
    if names_level(executor) {
        return None;
    }
    let configured = executor
        .strip_prefix('@')
        .and_then(|role| ompsdk::role_selector(role).ok());
    let level = configured
        .as_deref()
        .and_then(|selector| ompsdk::split_level(selector).1);
    Some(level.unwrap_or("high").to_owned())
}

/// omp's execution model selector with its thinking level. An unset model is omp's smol role,
/// and an unset effort is [`default_executor_effort`]. A selector that names its own level
/// keeps it, because omp takes the last `:<level>` suffix.
fn omp_execution_model(executor: Option<&str>, effort: Option<&str>) -> Result<String, String> {
    let executor = model_selector(executor)?.unwrap_or("@smol");
    let effort = effort
        .map(str::to_owned)
        .or_else(|| default_executor_effort(Some(executor)));
    let selector = match effort {
        Some(effort) if !names_level(executor) => format!("{executor}:{effort}"),
        _ => executor.to_owned(),
    };
    model_selector(Some(&selector))?;
    Ok(selector)
}

/// Build the omp launch line for a brief. Goal mode starts omp with an objective made of the
/// brief's first line and the brief's path, so the session keeps working toward the brief
/// between turns until it reports done, and the line stays far below the 16 KiB tmux takes
/// in one command whatever the brief's size. omp records the objective as the session's
/// first user message, and `omp::dispatch_audit` recognises a triage dispatch by the path.
/// Plan mode feeds the brief file as the positional prompt behind a per-run config overlay
/// that turns read-only plan mode on. Plan into feeds the brief the same way behind
/// `--plan-yolo`, so omp approves the first plan on its own and switches the session to the
/// execution model.
fn omp_command(
    brief: &Path,
    model: Option<&str>,
    thinking: Option<&str>,
    start: Start,
    image: Option<&Upload>,
) -> Result<String, String> {
    let flags = launch_flags(model, thinking)?;
    // A goal's objective is text, so the image rides it as an `@` mention; plan messages
    // carry it as one more `@` file beside the brief.
    let mention = image
        .map(|image| format!(" Attached image: @{}.", image.path.display()))
        .unwrap_or_default();
    let file = image
        .map(|image| format!(" @{}", shell_quote(&image.path.to_string_lossy())))
        .unwrap_or_default();
    match start {
        Start::Goal => {
            let text = fs::read_to_string(brief)
                .map_err(|error| format!("could not read brief: {error}"))?;
            let heading = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
            let objective = format!(
                "{}\n\nCarry out the triage brief saved at {}. Read the whole file before you start and again before you mark the goal complete; it holds the full task and the report format.{mention}",
                truncate_chars(heading.to_owned(), 120),
                brief.display()
            );
            Ok(format!("omp {flags}--goal {}", shell_quote(&objective)))
        }
        Start::Plan => {
            let overlay = write_plan_overlay(brief)?;
            let heading = brief_heading(brief, 120)?;
            let title_arg = format!("{} ", shell_quote(&heading));
            Ok(format!(
                "omp --config {} {flags}{title_arg}@{}{file}",
                shell_quote(&overlay.to_string_lossy()),
                shell_quote(&brief.to_string_lossy())
            ))
        }
        Start::PlanInto(executor, effort) => {
            let into = omp_execution_model(executor, executor_effort(effort)?)?;
            let heading = brief_heading(brief, 120)?;
            let title_arg = format!("{} ", shell_quote(&heading));
            Ok(format!(
                "omp {flags}--plan-yolo --plan-yolo-into={into} {title_arg}@{}{file}",
                shell_quote(&brief.to_string_lossy())
            ))
        }
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests;
