//! Read-only watch for omp sessions whose last turn stalled. A stall is a turn that ended on a
//! model error, or one that ended with open todos, where nothing touched the transcript since.
//! It never cuts, parks or writes to a session. Each finding is one info card with a restore line.

use crate::db::Db;
use crate::events::{Card, CardOption, CardStatus, Kind, Source, Star};
use crate::omp::{self, TurnEnd};
use crate::ompsdk;
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// A session needs this much idle time before its stall counts.
const IDLE_MS: i64 = 6 * 60 * 60 * 1000;
/// Older transcripts are history.
const WINDOW_MS: i64 = 3 * 24 * 60 * 60 * 1000;
/// The transcript scan shares the audit wrapper's 300 s step with the socket scan.
const BUDGET: Duration = Duration::from_secs(40);

pub(super) fn stalled_sessions(db: &Db, now_ms: i64, dry: bool) -> Result<usize, String> {
    let home = std::env::var_os("HOME").ok_or("no home for the stalled-session scan")?;
    scan_sessions(db, &PathBuf::from(home).join(".omp/agent/sessions"), now_ms, dry)
}

fn scan_sessions(db: &Db, root: &Path, now_ms: i64, dry: bool) -> Result<usize, String> {
    let deadline = Instant::now() + BUDGET;
    let dirs = match fs::read_dir(root) {
        Ok(dirs) => dirs,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(format!("sessions: {error}")),
    };
    let mut written = 0;
    for dir in dirs.flatten().filter(|dir| dir.file_type().is_ok_and(|kind| kind.is_dir())) {
        let Ok(files) = fs::read_dir(dir.path()) else { continue };
        for file in files.flatten() {
            if Instant::now() > deadline {
                eprintln!("triage: stalled-session scan stopped at its {} s budget", BUDGET.as_secs());
                return Ok(written);
            }
            let path = file.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(sid) = sid_of(&path) else { continue };
            let Ok(modified) = fs::metadata(&path).and_then(|meta| meta.modified()) else { continue };
            let Ok(age) = SystemTime::now().duration_since(modified) else { continue };
            let age_ms = i64::try_from(age.as_millis()).unwrap_or(i64::MAX);
            if !(IDLE_MS..=WINDOW_MS).contains(&age_ms) {
                continue;
            }
            let Some(header) = header(&path)? else { continue };
            if header.subagent {
                continue;
            }
            let Some(end) = omp::turn_end(&path).map_err(|error| format!("{}: {error}", path.display()))? else {
                continue;
            };
            let (entry_id, headline, detail) = match end {
                TurnEnd::Error { entry_id, message } => {
                    if activity_after_last_assistant(&path)? {
                        continue;
                    }
                    let detail = if message.is_empty() { "The model returned an error with no message.".to_owned() } else { format!("Last error: {message}") };
                    (entry_id, "Session stopped on a model error", detail)
                }
                TurnEnd::Reply { entry_id, .. } => {
                    if activity_after_last_assistant(&path)? {
                        continue;
                    }
                    let open = omp::open_todos(&path).map_err(|error| format!("{}: {error}", path.display()))?;
                    if open.is_empty() {
                        continue;
                    }
                    let items = open.iter().map(|item| format!("- {item}")).collect::<Vec<_>>().join("\n");
                    (entry_id, "Session ended with open todos", format!("Open items:\n{items}"))
                }
                TurnEnd::Aborted | TurnEnd::Running => continue,
            };
            let card = stalled_card(&sid, &header.cwd, &entry_id, headline, &detail, &path, now_ms);
            eprintln!("stalled: {sid} {}: {headline}", if dry { "would card" } else { "carded" });
            if !dry {
                written += usize::from(db.insert_card(&card).map_err(|error| error.to_string())?);
            }
        }
    }
    Ok(written)
}

fn stalled_card(sid: &str, cwd: &str, entry_id: &str, headline: &str, detail: &str, transcript: &Path, now_ms: i64) -> Card {
    let label = cwd.rsplit('/').find(|part| !part.is_empty()).unwrap_or(sid);
    let body = format!("{detail}\n\nResume with: omp --restore {sid}");
    Card {
        id: format!("done:ompsdk:{sid}:{entry_id}"),
        kind: Kind::Info,
        priority: 3,
        created_ms: now_ms,
        source: Source {
            uri: format!("{}{sid}", ompsdk::SESSION_URI_PREFIX),
            label: label.to_owned(),
            cwd: cwd.to_owned(),
            pane: None,
            target: None,
        },
        title: format!("Stalled session: {headline}"),
        star: Star {
            situation: format!("omp session {sid} has had no activity for at least six hours and its last turn did not finish."),
            task: "Resume the session, or decide the work is done.".to_owned(),
            action: format!("omp --restore {sid}"),
            result: detail.to_owned(),
        },
        options: vec![CardOption { label: "Acknowledge".to_owned(), ..CardOption::default() }],
        allow_other: false,
        questions: Vec::new(),
        body: Some(body),
        refs: vec![transcript.display().to_string()],
        level: Some("warn".to_owned()),
        tool_call_id: None,
        report_due: false,
        engine: Some("ompsdk".to_owned()),
        status: Some(CardStatus::Incomplete),
        record_only: false,
        gate: None,
        checks: Vec::new(),
        files: Vec::new(),
    }
}

struct Header {
    subagent: bool,
    cwd: String,
}

/// The session record's shape. A subagent transcript names its parent session.
fn header(path: &Path) -> Result<Option<Header>, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    for line in BufReader::new(file).lines() {
        let line = line.map_err(|error| error.to_string())?;
        let Ok(row) = serde_json::from_str::<Value>(&line) else { continue };
        if row.get("type").and_then(Value::as_str) != Some("session") {
            continue;
        }
        return Ok(Some(Header {
            subagent: row.get("parentSession").is_some(),
            cwd: row.get("cwd").and_then(Value::as_str).unwrap_or_default().to_owned(),
        }));
    }
    Ok(None)
}

/// Whether a message follows the last assistant message, which means the run moved on.
fn activity_after_last_assistant(path: &Path) -> Result<bool, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut seen_assistant = false;
    let mut after = false;
    for line in BufReader::new(file).lines() {
        let line = line.map_err(|error| error.to_string())?;
        let Ok(row) = serde_json::from_str::<Value>(&line) else { continue };
        if row.get("type").and_then(Value::as_str) != Some("message") {
            continue;
        }
        match row.pointer("/message/role").and_then(Value::as_str) {
            Some("assistant") => {
                seen_assistant = true;
                after = false;
            }
            Some(_) if seen_assistant => after = true,
            _ => {}
        }
    }
    Ok(after)
}

/// The session id in `<stamp>_<sid>.jsonl`.
fn sid_of(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let sid = stem.rsplit_once('_')?.1;
    (!sid.is_empty()).then(|| sid.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static CALLS: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "triage-stalled-{}-{}",
                std::process::id(),
                CALLS.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(path.join("sessions/-home-magicuser")).unwrap();
            Scratch(path)
        }

        fn root(&self) -> PathBuf {
            self.0.join("sessions")
        }

        fn db(&self) -> Db {
            Db::open(&self.0.join("triage.db")).unwrap()
        }

        /// Write a seven-hour-old transcript named for `sid` and headed as a main session.
        fn transcript(&self, sid: &str, lines: &[&str]) -> PathBuf {
            self.transcript_with_header(sid, r#"{"type":"session","version":3,"id":"x","cwd":"/home/magicuser"}"#, lines)
        }

        fn transcript_with_header(&self, sid: &str, header: &str, lines: &[&str]) -> PathBuf {
            let path = self.root().join("-home-magicuser").join(format!("2026-12-19T00-00-00-000Z_{sid}.jsonl"));
            let mut file = fs::File::create(&path).unwrap();
            writeln!(file, "{header}").unwrap();
            for line in lines {
                writeln!(file, "{line}").unwrap();
            }
            drop(file);
            let old = SystemTime::now() - Duration::from_secs(7 * 60 * 60);
            fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const USER: &str = r#"{"type":"message","id":"u1","message":{"role":"user","content":[{"type":"text","text":"go"}]}}"#;
    const ERROR: &str = r#"{"type":"message","id":"e1","message":{"role":"assistant","stopReason":"error","errorMessage":"Bad request","content":[]}}"#;
    const ABORTED: &str = r#"{"type":"message","id":"x1","message":{"role":"assistant","stopReason":"aborted","errorMessage":"Interrupted by user","content":[]}}"#;
    const REPLY: &str = r#"{"type":"message","id":"a1","message":{"role":"assistant","stopReason":"stop","content":[{"type":"text","text":"Done for now."}]}}"#;
    const TODOS_OPEN: &str = r#"{"type":"custom","customType":"todo_hud_state","data":{"fingerprint":"[{\"name\":\"Build\",\"tasks\":[{\"content\":\"Ship\",\"status\":\"pending\"}]}]"}}"#;
    const TODOS_DONE: &str = r#"{"type":"custom","customType":"todo_hud_state","data":{"fingerprint":"[{\"name\":\"Build\",\"tasks\":[{\"content\":\"Ship\",\"status\":\"completed\"}]}]"}}"#;
    const TODOS_DROPPED: &str = r#"{"type":"custom","customType":"todo_hud_state","data":{"fingerprint":"[{\"name\":\"Ship\",\"tasks\":[{\"content\":\"Push\",\"status\":\"abandoned\"},{\"content\":\"Report\",\"status\":\"completed\"}]}]"}}"#;
    const TODOS_DROPPED_AND_OPEN: &str = r#"{"type":"custom","customType":"todo_hud_state","data":{"fingerprint":"[{\"name\":\"Ship\",\"tasks\":[{\"content\":\"Push\",\"status\":\"abandoned\"},{\"content\":\"Report\",\"status\":\"pending\"}]}]"}}"#;

    #[test]
    fn an_error_with_no_later_activity_cards_once() {
        let scratch = Scratch::new();
        let db = scratch.db();
        scratch.transcript("01aaaa", &[USER, ERROR]);
        assert_eq!(scan_sessions(&db, &scratch.root(), 1, false).unwrap(), 1);
        assert_eq!(scan_sessions(&db, &scratch.root(), 2, false).unwrap(), 0);
        let cards = db.unresolved_cards().unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].id, "done:ompsdk:01aaaa:e1");
        assert!(cards[0].body.as_deref().unwrap().contains("omp --restore 01aaaa"));
    }

    #[test]
    fn a_dry_run_writes_nothing() {
        let scratch = Scratch::new();
        let db = scratch.db();
        scratch.transcript("01bbbb", &[USER, ERROR]);
        assert_eq!(scan_sessions(&db, &scratch.root(), 1, true).unwrap(), 0);
        assert!(db.unresolved_cards().unwrap().is_empty());
    }

    #[test]
    fn a_later_message_keeps_the_session_out() {
        let scratch = Scratch::new();
        let db = scratch.db();
        scratch.transcript("01cccc", &[USER, ERROR, USER]);
        assert_eq!(scan_sessions(&db, &scratch.root(), 1, false).unwrap(), 0);
    }

    #[test]
    fn an_aborted_turn_is_idle_not_stalled() {
        let scratch = Scratch::new();
        let db = scratch.db();
        scratch.transcript("01dddd", &[USER, ABORTED]);
        assert_eq!(scan_sessions(&db, &scratch.root(), 1, false).unwrap(), 0);
    }

    #[test]
    fn open_todos_card_and_done_todos_do_not() {
        let scratch = Scratch::new();
        let db = scratch.db();
        scratch.transcript("01eeee", &[USER, REPLY, TODOS_DONE]);
        assert_eq!(scan_sessions(&db, &scratch.root(), 1, false).unwrap(), 0);
        scratch.transcript("01ffff", &[USER, REPLY, TODOS_OPEN]);
        assert_eq!(scan_sessions(&db, &scratch.root(), 2, false).unwrap(), 1);
        assert_eq!(db.unresolved_cards().unwrap()[0].id, "done:ompsdk:01ffff:a1");
    }

    #[test]
    fn a_dropped_todo_is_closed_and_only_open_ones_are_listed() {
        let scratch = Scratch::new();
        let db = scratch.db();
        scratch.transcript("01jjjj", &[USER, REPLY, TODOS_DROPPED]);
        scratch.transcript("01kkkk", &[USER, REPLY, TODOS_DROPPED_AND_OPEN]);
        assert_eq!(scan_sessions(&db, &scratch.root(), 1, false).unwrap(), 1);
        let cards = db.unresolved_cards().unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].id, "done:ompsdk:01kkkk:a1");
        let body = cards[0].body.as_deref().unwrap();
        assert!(body.contains("pending: Report (Ship)") && !body.contains("abandoned"));
    }

    #[test]
    fn a_subagent_transcript_is_skipped() {
        let scratch = Scratch::new();
        let db = scratch.db();
        scratch.transcript_with_header(
            "01gggg",
            r#"{"type":"session","version":3,"id":"x","cwd":"/home/magicuser","parentSession":"01hhhh"}"#,
            &[USER, ERROR],
        );
        assert_eq!(scan_sessions(&db, &scratch.root(), 1, false).unwrap(), 0);
    }

    #[test]
    fn a_recent_session_is_skipped() {
        let scratch = Scratch::new();
        let db = scratch.db();
        let path = scratch.transcript("01iiii", &[USER, ERROR]);
        fs::File::options().write(true).open(path).unwrap().set_modified(SystemTime::now()).unwrap();
        assert_eq!(scan_sessions(&db, &scratch.root(), 1, false).unwrap(), 0);
    }
}
