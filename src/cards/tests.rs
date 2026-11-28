use super::*;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const CHILD_TEST: &str = "TRIAGE_CARDS_CHILD_TEST";
const CHILD_ROOT: &str = "TRIAGE_CARDS_CHILD_ROOT";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("triage-cards-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        Self(fs::canonicalize(path).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn child_root(name: &str) -> Option<PathBuf> {
    (std::env::var(CHILD_TEST).ok().as_deref() == Some(name))
        .then(|| PathBuf::from(std::env::var_os(CHILD_ROOT).unwrap()))
}

fn run_child(name: &str, root: &Path, home: Option<&Path>, path: Option<&Path>) {
    let temporary = root.join("tmp");
    fs::create_dir_all(&temporary).unwrap();

    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .arg("--exact")
        .arg(format!("cards::tests::{name}"))
        .env(CHILD_TEST, name)
        .env(CHILD_ROOT, root)
        .env("TMPDIR", temporary)
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_CACHE_HOME")
        .env_remove("XDG_STATE_HOME");
    if let Some(home) = home {
        command
            .env("HOME", home)
            .env("XDG_DATA_HOME", root.join("xdg-data"))
            .env("XDG_CONFIG_HOME", root.join("xdg-config"))
            .env("XDG_CACHE_HOME", root.join("xdg-cache"))
            .env("XDG_STATE_HOME", root.join("xdg-state"));
    } else {
        command.env_remove("HOME");
    }
    if let Some(path) = path {
        command.env("PATH", path);
    }
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "child test {name} failed or ran no test\nstdout: {}\nstderr: {}",
        stdout,
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
fn fake_tmux(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let directory = root.join("bin");
    fs::create_dir_all(&directory).unwrap();
    let executable = directory.join("tmux");
    fs::write(
            &executable,
            r##"#!/bin/sh
all="$*"
if [ "${#all}" -gt 16000 ]; then
    echo 'command too long' >&2
    exit 1
fi
printf '%s\n' "$*" >> "$HOME/tmux.log"
case "$1" in
list-panes)
    if [ -f "$HOME/tmux-missing-pane" ]; then exit 0; fi
    pane='%12'
    tty='/dev/pts/12'
    title='π ! asking'
    command='omp'
    if [ -f "$HOME/tmux-new-pane" ]; then
        IFS= read -r pane < "$HOME/tmux-new-pane"
        tty='/dev/pts/9042'
        title='π > session'
    fi
    if [ -f "$HOME/tmux-working" ]; then title='π ⠋ session'; fi
    if [ -f "$HOME/tmux-waiting" ]; then title='π > session'; fi
    if [ -f "$HOME/tmux-title-gone" ]; then title='host: tmp'; fi
    if [ -f "$HOME/tmux-dead" ]; then
        title='host: tmp'
        command='zsh'
    fi
    if [ -f "$HOME/tmux-tty" ]; then
        IFS= read -r tty < "$HOME/tmux-tty"
    fi
    tag_file="$HOME/tmux-tag-$pane"
    tag=''
    if [ -f "$tag_file" ]; then IFS= read -r tag < "$tag_file"; fi
    if [ ! -f "$HOME/tmux-pane-12-gone" ]; then
        printf '%s\t%s\t%s\t%s\tsession:1.0\t%s\tsession\t80\t24\t0\t%s\n' "$pane" "$title" "$command" "$tty" "$HOME" "$tag"
    fi
    if [ -f "$HOME/tmux-second-pane" ]; then
        tag13=''
        if [ -f "$HOME/tmux-tag-%13" ]; then IFS= read -r tag13 < "$HOME/tmux-tag-%13"; fi
        tty13='/dev/pts/9013'
        if [ -f "$HOME/tmux-tty-13" ]; then
            IFS= read -r tty13 < "$HOME/tmux-tty-13"
        fi
        printf '%%13\tπ > live\tomp\t%s\tsession:2.0\t%s\tsession\t80\t24\t0\t%s\n' "$tty13" "$HOME" "$tag13"
    fi
    ;;
capture-pane)
    if [ -d "$HOME/tmux-capture-seq" ]; then
        count=0
        if [ -f "$HOME/tmux-captures.log" ]; then count=$(/bin/wc -l < "$HOME/tmux-captures.log"); fi
        printf 'x\n' >> "$HOME/tmux-captures.log"
        if [ -f "$HOME/tmux-capture-seq/$count" ]; then /bin/cat "$HOME/tmux-capture-seq/$count"; else /bin/cat "$HOME/tmux-capture-seq/rest"; fi
        exit 0
    fi
    if [ -d "$HOME/tmux-screens" ]; then
        count=0
        if [ -f "$HOME/tmux-keys.log" ]; then count=$(/bin/wc -l < "$HOME/tmux-keys.log"); fi
        if [ -f "$HOME/tmux-screens/$count" ]; then /bin/cat "$HOME/tmux-screens/$count"; fi
        exit 0
    fi
    capture_answered=0
    if [ -f "$HOME/tmux-answered" ]; then capture_answered=1; fi
    if [ -f "$HOME/tmux-block-capture" ] && [ "$capture_answered" = 0 ]; then
        printf '%s\n' "$$" >> "$HOME/tmux-capture-entered"
        while [ ! -f "$HOME/tmux-release-capture" ] && [ -d "$HOME" ]; do /bin/sleep 0.01; done
    fi
    if [ -f "$HOME/tmux-plan-review" ]; then
        sel=0
        if [ -f "$HOME/tmux-plan-selected" ]; then IFS= read -r sel < "$HOME/tmux-plan-selected"; fi
        printf '╭─ Plan Review ─╮\n'
        printf '├────────────────╮\n'
        printf '│ Plan mode - next step │\n'
        role=1
        if [ -f "$HOME/tmux-plan-role" ]; then IFS= read -r role < "$HOME/tmux-plan-role"; fi
        case "$role" in
        0) track='◀ smol ▶ default ┆ slow' ;;
        2) track='smol ┆ default ◀ slow ▶' ;;
        *) track='smol ◀ default ▶ slow' ;;
        esac
        printf '│ continue with  ◂  %s  ▸ │\n' "$track"
        printf '│   ↳ Example Model │\n'
        index=0
        for option in 'Approve and execute' 'Approve and compact context' 'Approve and keep context (~8k / 1m)' 'Refine plan' 'Save and quit'; do
            if [ "$index" = "$sel" ]; then
                printf '│ ❯ %s │\n' "$option"
            else
                printf '│   %s │\n' "$option"
            fi
            index=$((index + 1))
        done
        printf '├────────────────╮\n'
        printf '│ ↑/↓ select · ⏎ confirm · ←/→ model · ⎋ cancel │\n'
        printf '╰────────────────╯\n'
    elif [ -f "$HOME/tmux-plan-mode" ]; then
        printf '⬢ Example Model · ◉ high · 🗺 Plan\n'
        printf 'π > session\n'
        printf '───\n───\n'
    elif [ -f "$HOME/tmux-idle-screen" ]; then
        printf '──────\n  ←←  \n──────\n'
    elif [ "$capture_answered" = 1 ]; then
        printf 'complete\n'
    elif [ -f "$HOME/tmux-other-only" ]; then
        printf '╭─ Ask ─╮\n│ ❯ ○ Other\n╰─\n'
    else
        printf '╭─ Ask ─╮\n│ ❯ ○ Red\n╰─\n'
    fi
    ;;
send-keys)
    printf '%s\n' "$*" >> "$HOME/tmux-keys.log"
    selected=0
    if [ -f "$HOME/tmux-plan-selected" ]; then IFS= read -r selected < "$HOME/tmux-plan-selected"; fi
    case " $* " in
    *" Down "*) if [ "$selected" -lt 4 ]; then selected=$((selected + 1)); fi ;;
    *" Up "*) if [ "$selected" -gt 0 ]; then selected=$((selected - 1)); fi ;;
    esac
    printf '%s\n' "$selected" > "$HOME/tmux-plan-selected"
    role=1
    if [ -f "$HOME/tmux-plan-role" ]; then IFS= read -r role < "$HOME/tmux-plan-role"; fi
    case " $* " in
    *" Left "*) if [ "$role" -gt 0 ]; then role=$((role - 1)); fi ;;
    *" Right "*) if [ "$role" -lt 2 ]; then role=$((role + 1)); fi ;;
    esac
    printf '%s\n' "$role" > "$HOME/tmux-plan-role"
    case " $* " in *" Enter "*)
        : > "$HOME/tmux-answered"
        if [ -f "$HOME/tmux-plan-review" ]; then
            /bin/rm -f "$HOME/tmux-plan-review" "$HOME/tmux-plan-selected"
            if [ "$selected" = 3 ]; then
                : > "$HOME/tmux-plan-refined"
                : > "$HOME/tmux-plan-mode"
            else
                : > "$HOME/tmux-plan-approved"
                /bin/rm -f "$HOME/tmux-plan-mode"
            fi
        fi
        ;;
    esac
    case " $* " in *" M-P "*) if [ ! -f "$HOME/tmux-plan-toggle-fails" ]; then : > "$HOME/tmux-plan-mode"; fi ;; esac
    ;;
new-window)
    count=0
    if [ -f "$HOME/tmux-new-window-count" ]; then IFS= read -r count < "$HOME/tmux-new-window-count"; fi
    count=$((count + 1))
    printf '%s\n' "$count" > "$HOME/tmux-new-window-count"
    printf '%%42\n' > "$HOME/tmux-new-pane"
    printf '%%42\n'
    ;;
set-option)
    if [ "$5" = '@triage_dsh_into' ]; then printf '%s\n' "$6" > "$HOME/tmux-into-$4"; exit 0; fi
    if [ -f "$HOME/tmux-fail-first-tag" ] && [ ! -f "$HOME/tmux-tag-failed" ]; then
        : > "$HOME/tmux-tag-failed"
        exit 1
    fi
    printf '%s\n' "$6" > "$HOME/tmux-tag-$4"
    ;;
kill-pane)
    if [ -f "$HOME/tmux-fail-kill" ]; then exit 1; fi
    if [ -f "$HOME/tmux-gone-pane" ]; then printf 'can'\''t find pane: %s\n' "$3" >&2; exit 1; fi
    ;;
display)
    if [ "$5" = '#{@triage_dsh_into}' ] && [ -f "$HOME/tmux-into-$4" ]; then /bin/cat "$HOME/tmux-into-$4"; fi
    ;;
*) exit 0 ;;
esac
"##,
        )
        .unwrap();
    let mut permissions = fs::metadata(&executable).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&executable, permissions).unwrap();
    directory
}

fn ask_call(call_id: &str, labels: &[&str]) -> String {
    let options = labels
        .iter()
        .map(|label| serde_json::json!({"label": label}))
        .collect::<Vec<_>>();
    serde_json::json!({
        "type": "message",
        "id": format!("assistant-{call_id}"),
        "message": {
            "role": "assistant",
            "content": [{
                "type": "toolCall",
                "id": call_id,
                "name": "ask",
                "arguments": {"questions": [{
                    "id": "choice",
                    "question": "Choose one",
                    "options": options
                }]}
            }]
        }
    })
    .to_string()
}

fn tool_result(call_id: &str, label: &str) -> String {
    serde_json::json!({
        "type": "message",
        "message": {
            "role": "toolResult",
            "toolCallId": call_id,
            "details": {"selectedOptions": [label]}
        }
    })
    .to_string()
}

fn map_transcript(root: &Path, tty: &str, transcript: &Path) {
    let sessions = root.join(".omp/agent/terminal-sessions");
    fs::create_dir_all(&sessions).unwrap();
    let name = Path::new(tty).file_name().unwrap();
    fs::write(
        sessions.join(format!("pts-{}", name.to_string_lossy())),
        format!("session\n{}\n", transcript.display()),
    )
    .unwrap();
}

fn write_transcript(root: &Path, tty: &str, transcript: &Path, lines: &[String]) {
    map_transcript(root, tty, transcript);
    fs::write(transcript, format!("{}\n", lines.join("\n"))).unwrap();
}

fn ensure_directory_length(path: &Path, minimum: usize) -> u64 {
    let mut entry = 0;
    loop {
        let length = fs::metadata(path).unwrap().len();
        if length >= minimum as u64 {
            return length;
        }
        fs::write(path.join(format!("entry-{entry}")), b"").unwrap();
        entry += 1;
    }
}

fn padded_json_line(line: &str, length: u64) -> Vec<u8> {
    let length = usize::try_from(length).unwrap();
    let mut bytes = line.as_bytes().to_vec();
    assert!(bytes.len() < length);
    bytes.resize(length - 1, b' ');
    bytes.push(b'\n');
    bytes
}

fn replace_directory_with_line(path: &Path, line: &str, length: u64) {
    fs::remove_dir_all(path).unwrap();
    fs::write(path, padded_json_line(line, length)).unwrap();
    assert_eq!(fs::metadata(path).unwrap().len(), length);
}

fn ask_card(pane: &str, call_id: &str) -> Card {
    Card {
        id: format!("ask:{pane}:{call_id}"),
        kind: Kind::Ask,
        priority: 2,
        created_ms: events::now_ms(),
        source: Source {
            uri: format!("pane:{pane}"),
            label: pane.to_owned(),
            pane: Some(pane.to_owned()),
            target: Some("session:1.0".to_owned()),
            ..Source::default()
        },
        title: "Question".to_owned(),
        star: Star::default(),
        options: ["Red", "Blue"]
            .into_iter()
            .map(|label| CardOption {
                label: label.to_owned(),
                ..CardOption::default()
            })
            .collect(),
        answerable: true,
        allow_other: true,
        questions: Vec::new(),
        body: None,
        refs: Vec::new(),
        level: None,
        tool_call_id: Some(call_id.to_owned()),
        report_due: false,
        engine: None,
        status: None,
    }
}

fn finding_card(root: &Path) -> Card {
    Card {
        id: format!("finding-{}", uuid::Uuid::new_v4()),
        kind: Kind::Finding,
        priority: 1,
        created_ms: events::now_ms(),
        source: Source {
            cwd: root.display().to_string(),
            ..Source::default()
        },
        title: "Finding".to_owned(),
        star: Star::default(),
        options: ["Apply", "Defer"]
            .into_iter()
            .map(|label| CardOption {
                label: label.to_owned(),
                ..CardOption::default()
            })
            .collect(),
        answerable: true,
        allow_other: false,
        questions: Vec::new(),
        body: None,
        refs: Vec::new(),
        level: None,
        tool_call_id: None,
        report_due: false,
        engine: None,
        status: None,
    }
}

fn plan_card(pane: &tmux::Pane, index: usize) -> Card {
    Card {
        id: format!("plan:{}:proposal-{index}", pane.id),
        kind: Kind::Plan,
        priority: 1,
        created_ms: events::now_ms(),
        source: pane_source(pane),
        title: format!("Plan ready: proposal-{index}"),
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
        answerable: true,
        allow_other: true,
        questions: Vec::new(),
        body: Some("Plan body".to_owned()),
        refs: Vec::new(),
        level: None,
        tool_call_id: None,
        report_due: false,
        engine: None,
        status: None,
    }
}

fn pane(root: &Path, id: &str, tty: &str, title: &str) -> tmux::Pane {
    tmux::Pane {
        id: id.to_owned(),
        title: title.to_owned(),
        command: "omp".to_owned(),
        tty: tty.to_owned(),
        target: "session:1.0".to_owned(),
        session: "session".to_owned(),
        triage_card_tag: None,
        cwd: root.display().to_string(),
        width: 80,
        height: 24,
        pid: 0,
    }
}

fn info_card(id: &str, pane: &str) -> Card {
    Card {
        id: id.to_owned(),
        kind: Kind::Info,
        priority: 1,
        created_ms: events::now_ms(),
        source: Source {
            uri: format!("pane:{pane}"),
            label: pane.to_owned(),
            pane: Some(pane.to_owned()),
            ..Source::default()
        },
        title: "Earlier result".to_owned(),
        star: Star::default(),
        options: Vec::new(),
        answerable: true,
        allow_other: false,
        questions: Vec::new(),
        body: Some("Earlier report".to_owned()),
        refs: Vec::new(),
        level: Some("info".to_owned()),
        tool_call_id: None,
        report_due: false,
        engine: None,
        status: None,
    }
}

fn future_later(card: &str) -> Swipe {
    Swipe {
        card: card.to_owned(),
        action: "later".to_owned(),
        option: None,
        text: None,
        note: None,
        until_ms: Some(events::now_ms() + 86_400_000),
        reason: Some("deferred".to_owned()),
        at_ms: events::now_ms(),
    }
}

fn current_swipe(db: &Db, id: &str) -> Swipe {
    db.card(id).unwrap().unwrap().1.unwrap()
}

fn answer_req(option: usize, note: Option<&str>) -> AnswerReq {
    AnswerReq {
        option: Some(option),
        note: note.map(str::to_owned),
        ..AnswerReq::default()
    }
}

fn in_session(name: &str) -> Launch {
    Launch {
        session: Some(name.to_owned()),
        ..Launch::default()
    }
}

fn new_window_count(root: &Path) -> usize {
    fs::read_to_string(root.join("tmux.log"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.starts_with("new-window "))
        .count()
}

fn tag_call_count(root: &Path) -> usize {
    fs::read_to_string(root.join("tmux.log"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.starts_with("set-option "))
        .count()
}

fn wait_for_file(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {}",
            path.display()
        );
        thread::sleep(Duration::from_millis(1));
    }
}

fn wait_for_lock_waiter<T>(lock: &Arc<Mutex<()>>, count: usize, completed: &mpsc::Receiver<T>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Arc::strong_count(lock) < count {
        assert!(
            completed.try_recv().is_err(),
            "worker completed before reaching the card lock"
        );
        assert!(
            Instant::now() < deadline,
            "timed out waiting for card lock waiter"
        );
        thread::yield_now();
    }
}

fn install_swipe_failure(path: &Path, name: &str, action: &str) -> Connection {
    let connection = Connection::open(path).unwrap();
    connection
        .execute_batch(&format!(
            r#"CREATE TRIGGER {name} BEFORE INSERT ON events
                   WHEN NEW.type = 'swipe' AND NEW.data LIKE '%"action":"{action}"%'
                   BEGIN SELECT RAISE(ABORT, 'forced swipe failure'); END;"#
        ))
        .unwrap();
    connection
}

/// A finding with three questions. Stock disallows custom text.
#[cfg(unix)]
fn question_finding_card(root: &Path) -> Card {
    let option = |label: &str| CardOption {
        label: label.to_owned(),
        ..CardOption::default()
    };
    let question = |label: &str, options: Vec<CardOption>, allow_other: bool| CardQuestion {
        label: label.to_owned(),
        question: format!("{label}?"),
        options,
        allow_other,
        star: None,
    };
    Card {
        questions: vec![
            question(
                "Supplier",
                vec![option("Do as recommended"), option("Skip")],
                true,
            ),
            question(
                "Stock",
                vec![option("Investigate first"), option("Keep")],
                false,
            ),
            question("Note", vec![option("skip")], true),
        ],
        ..finding_card(root)
    }
}

#[cfg(unix)]
fn picked(option: usize) -> events::Answer {
    events::Answer {
        option: Some(option),
        ..events::Answer::default()
    }
}

#[cfg(unix)]
fn typed(text: &str) -> events::Answer {
    events::Answer {
        text: Some(text.to_owned()),
        ..events::Answer::default()
    }
}

#[cfg(unix)]
fn question_req(answers: Vec<events::Answer>, note: Option<&str>) -> AnswerReq {
    AnswerReq {
        answers,
        note: note.map(str::to_owned),
        ..AnswerReq::default()
    }
}

#[test]
fn finding_brief_includes_agent_done_status_contract() {
    let card = finding_card(Path::new("/tmp"));
    let option = CardOption {
        label: "Do as recommended".to_owned(),
        ..CardOption::default()
    };
    let brief = finding_brief(&card, &option, None, Start::Goal, Task::Act);
    assert!(
        brief.contains("ENVOY_STATUS: complete")
            && brief.contains("ENVOY_STATUS: agent-done")
            && brief.contains("and names that step")
            && brief.contains("## Action\n")
            && brief.contains(GOAL_INSTRUCTION)
    );
    assert!(brief.contains(&format!("{ENVOY_STATUS_CONTRACT}{REPORT_STEP}")));
}

/// The line a report request sends and the format file it names, from a database of its own.
fn report_request_and_format() -> (String, String) {
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let request = report_request(&db).unwrap();
    let format = fs::read_to_string(scratch.path().join("report-format.md")).unwrap();
    (request, format)
}

// Regression: on 2026-11-14 a draft brief whose direction said "NEVER ask me to send draft" still
// closed with "Recommended action: none, sending is yours, open it with M-x notmuch-search RET
// tag:draft and press E". The report contract allowed that line, and Nick could not read the
// report that justified it. Every brief now forbids a send invitation and shapes the report as
// STAR, with the result naming the card title.
#[test]
fn briefs_forbid_asking_for_a_send_and_shape_the_report_as_star() {
    let (_, format) = report_request_and_format();
    for text in [REPORT_STEP, format.as_str()] {
        for step in [
            "S: the situation",
            "T: the task",
            "A: what you did",
            "R: the outcome",
            "`Remaining:`",
            "`Recommended action:`",
        ] {
            assert!(text.contains(step), "{step} missing from {text}");
        }
    }
    assert!(
        REPORT_STEP.contains("Never ask for, suggest or invite a send"),
        "{REPORT_STEP}"
    );
    assert!(
        REPORT_STEP.contains("overrides the action above and any skill"),
        "{REPORT_STEP}"
    );
    let card = finding_card(Path::new("/tmp"));
    let brief = dispatch_brief(
        &card,
        Start::Goal,
        Task::Act,
        Some("just draft and stop"),
        None,
    );
    assert!(brief.contains(REPORT_STEP), "{brief}");
    assert!(
        brief.contains(&format!("## Direction from the user (overrides the action and any skill)\n{ACT_DIRECTION}\n\njust draft and stop\n")),
        "{brief}"
    );
    assert_eq!(
        headline_of(
            "S: Rishav waits on a reply\nT: draft it\nA: one draft\nR: Draft verified in Drafts, nothing sent\n"
        ),
        "Draft verified in Drafts, nothing sent"
    );
    assert_eq!(
        headline_of("Plain reply with no labels.\n"),
        "Plain reply with no labels."
    );
}

#[test]
fn briefs_require_the_whole_outcome_and_keep_recommendations_exceptional() {
    let card = finding_card(Path::new("/tmp"));
    let act = dispatch_brief(&card, Start::Goal, Task::Act, None, None);
    let investigation = dispatch_brief(&card, Start::Goal, Task::Investigate, None, None);
    let session = session_brief("Build every requested part.", Start::Goal, Task::Fix, None);
    let recommendation_rules = [
        "A non-investigation `complete` report writes `Recommended action: none`.",
        "An investigation may name one evidence-backed next action.",
        "Write `Recommended action: none` when no qualifying action waits.",
        "Never recommend unfinished requested work, another slice of the same task, an optional improvement, or a guessed approval blocker.",
        "Resume and finish anything your instructions allow.",
    ];
    for brief in [&act, &investigation, &session] {
        for rule in recommendation_rules {
            assert!(brief.contains(rule), "missing {rule:?} from {brief}");
        }
    }
    for brief in [&act, &session] {
        assert!(
            brief.contains("Keep working until every part of the brief is finished or blocked.")
        );
        assert!(brief.contains("`complete` means the whole requested outcome shipped"));
        assert!(
            brief.contains("is part of the work, which a report never hands back"),
            "{brief}"
        );
        assert!(
            brief.contains("A command that timed out or failed is unfinished work."),
            "{brief}"
        );
        assert!(
            !brief.contains("full test gate, or Nick-owned approval"),
            "{brief}"
        );
    }
    assert!(act.contains("Complete every part and every environment the request covers."));
    assert!(act.contains("make the normal call and let the harness answer."));
    assert!(investigation.contains(INVESTIGATE_DIRECTION));
    assert!(investigation.contains(ENVOY_STATUS_CONTRACT));
    assert!(!investigation.contains("Proposed action"));
    let (request, format) = report_request_and_format();
    for rule in recommendation_rules {
        assert!(
            format.contains(rule),
            "missing {rule:?} from the request's format"
        );
    }
    assert!(
        request.contains("Finish any open part of the task first"),
        "{request}"
    );
    assert!(!REPORT_STEP.contains("names the one change your instructions did not allow"));
    assert!(!format.contains("the one step that still needs user approval"));
    assert!(
        format.contains("is part of the work, which a report never hands back"),
        "{format}"
    );
}

// Nick's rule: a task changes only the direction text its brief carries and the title word that
// names it. Every other line of the brief stays the same for every task.
#[test]
fn tasks_change_only_the_direction_and_title() {
    let card = finding_card(Path::new("/tmp"));
    let option = CardOption {
        label: "Apply".to_owned(),
        ..CardOption::default()
    };
    for start in [Start::Goal, Start::Plan, Start::PlanInto(None, None)] {
        let act = [
            dispatch_brief(&card, start, Task::Act, None, None),
            finding_brief(&card, &option, None, start, Task::Act),
            context_brief("Org: Child\n", start, Task::Act, "", None),
            session_brief("Build it.", start, Task::Act, None),
        ];
        for task in [Task::Investigate, Task::Fix, Task::Verify, Task::Simplify] {
            let briefs = [
                dispatch_brief(&card, start, task, None, None),
                finding_brief(&card, &option, None, start, task),
                context_brief("Org: Child\n", start, task, "", None),
                session_brief("Build it.", start, task, None),
            ];
            for (brief, expected) in briefs.iter().zip(&act) {
                let title = format!("# {}: ", launch_label(start, task));
                let act_title = format!("# {}: ", launch_label(start, Task::Act));
                let brief = brief
                    .replace(task.direction(), ACT_DIRECTION)
                    .replacen(&title, &act_title, 1);
                assert_eq!(&brief, expected, "{start:?} {task:?}");
            }
        }
    }
}

// A typed note follows the task's direction text. A blank note leaves that text alone.
#[test]
fn a_note_follows_the_task_direction() {
    let card = finding_card(Path::new("/tmp"));
    let typed = dispatch_brief(&card, Start::Goal, Task::Act, Some("just the docs"), None);
    assert!(
        typed.contains(&format!(
            "## Direction from the user (overrides the action and any skill)\n{ACT_DIRECTION}\n\njust the docs\n"
        )),
        "{typed}"
    );
    let blank = dispatch_brief(&card, Start::Goal, Task::Act, Some("  \n"), None);
    assert!(
        blank.contains(&format!("{ACT_DIRECTION}\n\n\n## References\n")),
        "{blank}"
    );
}

#[test]
fn an_option_label_names_the_task_it_implies() {
    assert_eq!(option_task("Investigate first"), Task::Investigate);
    assert_eq!(option_task("investigate and fix"), Task::Fix);
    assert_eq!(option_task("Investigate + fix"), Task::Fix);
    assert_eq!(option_task("Fix it"), Task::Act);
    assert_eq!(option_task("Skip"), Task::Act);
}

// Regression: on 2026-10-31 the user picked "Investigate first" on a transcript-audit finding
// and the launched session shipped the finding's skill edit, because the brief carried the
// action, no investigate instruction, and a status contract that only counted shipped work.
#[test]
fn investigate_first_option_briefs_a_read_only_answer() {
    let card = finding_card(Path::new("/tmp"));
    let option = CardOption {
        label: "Investigate first".to_owned(),
        ..CardOption::default()
    };
    let brief = finding_brief(&card, &option, None, Start::Goal, Task::Investigate);
    assert!(brief.contains("## Action\n"));
    assert!(!brief.contains("Proposed action"));
    assert!(brief.contains(&format!(
        "## Direction from the user (overrides the action and any skill)\n{INVESTIGATE_DIRECTION}\n"
    )));
    assert!(brief.contains(ENVOY_STATUS_CONTRACT));
    assert!(brief.contains("`Recommended action:`"));
    assert!(brief.contains(&format!("{ENVOY_STATUS_CONTRACT}{REPORT_STEP}")));
}

#[test]
fn a_context_brief_reads_like_a_card_dispatch() {
    let context = "Org: Child\n\n### Task\n\n** TODO Child\n";
    let look = context_brief(context, Start::Goal, Task::Investigate, "", None);
    assert!(
        look.starts_with("# Investigate: Org: Child\n\n## Context\nOrg: Child\n"),
        "{look}"
    );
    assert!(look.contains(&format!(
        "{GOAL_INSTRUCTION}\n\n{ENVOY_STATUS_CONTRACT}{REPORT_STEP}"
    )));
    assert!(look.contains(&format!(
        "## Direction from the user (overrides the action and any skill)\n{INVESTIGATE_DIRECTION}\n"
    )));

    let fix = context_brief(
        context,
        Start::Goal,
        Task::Fix,
        " \n",
        Some("/work".to_owned()),
    );
    assert!(fix.contains(&format!(
        "## Direction from the user (overrides the action and any skill)\n{FIX_DIRECTION}\n\n## Working directory\n`/work`"
    )), "{fix}");
    assert!(fix.contains(GOAL_INSTRUCTION) && fix.contains(ENVOY_STATUS_CONTRACT));

    let typed = context_brief(context, Start::Plan, Task::Act, "Only the docs", None);
    assert!(typed.starts_with("# Plan + Act: Org: Child\n"), "{typed}");
    assert!(
        typed.contains(&format!("{ACT_DIRECTION}\n\nOnly the docs\n"))
            && typed.contains(PLAN_REPORT_STEP),
        "{typed}"
    );
}
#[test]
fn finding_brief_plan_mode_includes_review_contract() {
    let card = finding_card(Path::new("/tmp"));
    let option = CardOption {
        label: "Do as recommended".to_owned(),
        ..CardOption::default()
    };
    let brief = finding_brief(&card, &option, None, Start::Plan, Task::Act);
    assert!(brief.contains("## Action\n"));
    assert!(brief.contains(PLAN_INSTRUCTION));
    assert!(brief.ends_with(&format!(
        "{ENVOY_STATUS_CONTRACT}{REPORT_STEP}\n{PLAN_REPORT_STEP}\n"
    )));
}
#[cfg(unix)]
#[test]
fn finding_answer_plan_mode_writes_reviewable_brief_and_config_overlay() {
    if let Some(root) =
        child_root("finding_answer_plan_mode_writes_reviewable_brief_and_config_overlay")
    {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let card = finding_card(&root);
        db.insert_card(&card).unwrap();
        let result = answer(
            &db,
            &card,
            &AnswerReq {
                option: Some(0),
                mode: Some("plan".to_owned()),
                ..AnswerReq::default()
            },
            &in_session("session"),
            None,
        );
        let brief_path = fs::read_dir(root.join("briefs"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("triage-brief-")
            })
            .unwrap();
        let overlay_path = fs::read_dir(root.join("briefs"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("plan-mode-")
            })
            .unwrap();
        let brief = fs::read_to_string(&brief_path).unwrap();
        let launch = fs::read_to_string(root.join("tmux.log"))
            .unwrap()
            .lines()
            .find(|line| line.starts_with("new-window "))
            .unwrap()
            .to_owned();
        assert!(result.is_ok());
        assert!(brief.starts_with(&format!("# {}", card.title)));
        assert!(brief.contains(PLAN_INSTRUCTION));
        assert!(brief.contains(PLAN_REPORT_STEP));
        let heading = format!("# {}", card.title);
        assert!(launch.contains(&format!(
            "--config '{}' '{}' @'{}'",
            overlay_path.display(),
            heading,
            brief_path.display()
        )));
        assert_eq!(new_window_count(&root), 1);
        return;
    }
    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "finding_answer_plan_mode_writes_reviewable_brief_and_config_overlay",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

// On 2026-10-31 a plan session approved with "Approve and execute" finished without a
// status line, so triage queued no card. The fresh session saw only the plan, and nothing
// had told the planner to copy the brief's status contract into it.
#[test]
fn plan_briefs_make_the_plan_repeat_the_status_contract_for_a_fresh_session() {
    let card = info_card("done:%12:plan", "%12");
    let dispatched = dispatch_brief(&card, Start::Plan, Task::Act, None, None);
    let composed = session_brief("Prepare a plan.", Start::Plan, Task::Act, None);
    assert!(
        dispatched.ends_with(&format!(
            "{ENVOY_STATUS_CONTRACT}{REPORT_STEP}\n{PLAN_REPORT_STEP}\n"
        )),
        "{dispatched}"
    );
    assert!(
        composed.ends_with(&format!(
            "{ENVOY_STATUS_CONTRACT}{REPORT_STEP}\n{PLAN_REPORT_STEP}\n"
        )),
        "{composed}"
    );
    assert!(!dispatch_brief(&card, Start::Goal, Task::Act, None, None).contains(PLAN_REPORT_STEP));
    assert!(
        !session_brief("Reply with pong.", Start::Goal, Task::Fix, None).contains(PLAN_REPORT_STEP)
    );
    assert!(
        dispatch_brief(&card, Start::Goal, Task::Act, None, None)
            .ends_with(&format!("{ENVOY_STATUS_CONTRACT}{REPORT_STEP}"))
    );
    assert!(
        session_brief("Reply with pong.", Start::Goal, Task::Fix, None)
            .ends_with(&format!("{ENVOY_STATUS_CONTRACT}{REPORT_STEP}"))
    );
}

#[test]
fn finding_briefs_use_private_unique_paths_for_long_ids_and_database_paths() {
    if let Some(root) =
        child_root("finding_briefs_use_private_unique_paths_for_long_ids_and_database_paths")
    {
        let configured = root.join("configured");
        fs::create_dir_all(&configured).unwrap();
        let configured_db = Db::open(&configured.join("triage.db")).unwrap();
        let short_id = format!("finding-{}", uuid::Uuid::new_v4());
        let short_card = Card {
            id: short_id.clone(),
            ..finding_card(&root)
        };
        let option = CardOption {
            label: "Apply".to_owned(),
            ..CardOption::default()
        };
        let first = write_brief(
            &configured_db,
            finding_brief(&short_card, &option, None, Start::Goal, Task::Act),
        );
        let second = write_brief(
            &configured_db,
            finding_brief(&short_card, &option, None, Start::Goal, Task::Act),
        );
        let expected_directory = configured.join("briefs");
        let first_path = first.as_ref().ok();
        let second_path = second.as_ref().ok();
        let unique = first_path
            .zip(second_path)
            .is_some_and(|(first, second)| first != second);
        let parent_matches = first_path
            .and_then(|path| path.parent())
            .is_some_and(|parent| parent == expected_directory.as_path());
        #[cfg(unix)]
        let modes_match = first_path.is_some_and(|path| {
            use std::os::unix::fs::PermissionsExt;
            fs::metadata(&expected_directory)
                .is_ok_and(|metadata| metadata.permissions().mode() & 0o777 == 0o700)
                && fs::metadata(path)
                    .is_ok_and(|metadata| metadata.permissions().mode() & 0o777 == 0o600)
        });
        #[cfg(not(unix))]
        let modes_match = true;

        let long_card = Card {
            id: format!("finding-{}", "x".repeat(300)),
            ..finding_card(&root)
        };
        let long_brief = write_brief(
            &configured_db,
            finding_brief(&long_card, &option, None, Start::Goal, Task::Act),
        );
        let long_id_uses_bounded_path = long_brief
            .as_ref()
            .is_ok_and(|path| path.parent() == Some(expected_directory.as_path()));

        let relative = root.join("relative");
        fs::create_dir_all(&relative).unwrap();
        std::env::set_current_dir(&relative).unwrap();
        let relative_db = Db::open(Path::new("triage.db")).unwrap();
        let relative_brief = write_brief(
            &relative_db,
            finding_brief(&short_card, &option, None, Start::Goal, Task::Act),
        );
        let expected_relative_parent = fs::canonicalize(&relative).unwrap().join("briefs");
        let relative_db_path_is_canonical = relative_brief.as_ref().is_ok_and(|path| {
            path.is_absolute() && path.parent() == Some(expected_relative_parent.as_path())
        });

        #[cfg(unix)]
        let symlink_target_untouched = {
            use std::os::unix::fs::symlink;
            let symlink_root = root.join("symlink-case");
            fs::create_dir_all(&symlink_root).unwrap();
            let symlink_db = Db::open(&symlink_root.join("triage.db")).unwrap();
            let sentinel = root.join("sentinel");
            fs::write(&sentinel, "unchanged").unwrap();
            let symlink_card = Card {
                id: format!("finding-{}", uuid::Uuid::new_v4()),
                ..finding_card(&root)
            };
            let legacy_path =
                std::env::temp_dir().join(format!("triage-brief-{}.md", symlink_card.id));
            symlink(&sentinel, &legacy_path).unwrap();
            symlink_db.insert_card(&symlink_card).unwrap();
            let result = answer(
                &symlink_db,
                &symlink_card,
                &answer_req(0, None),
                &in_session("session"),
                None,
            );
            let link_remains = fs::symlink_metadata(&legacy_path)
                .is_ok_and(|metadata| metadata.file_type().is_symlink());
            let sentinel_untouched =
                fs::read_to_string(&sentinel).is_ok_and(|contents| contents == "unchanged");
            let _ = fs::remove_file(legacy_path);
            let swipe = symlink_db
                .card(&symlink_card.id)
                .unwrap()
                .and_then(|(_, swipe)| swipe);
            let launched =
                swipe.is_some_and(|swipe| swipe.reason.as_deref() == Some("launched %42"));
            result.is_ok() && link_remains && sentinel_untouched && launched
        };
        #[cfg(not(unix))]
        let symlink_target_untouched = true;

        assert!(
            symlink_target_untouched,
            "finding answer must preserve an existing temp-path symlink target"
        );
        assert!(
            long_id_uses_bounded_path,
            "card IDs must not become filename components"
        );
        assert!(
            parent_matches,
            "briefs must be stored beside the configured database"
        );
        assert!(
            relative_db_path_is_canonical,
            "relative database brief paths must be canonical"
        );
        assert!(unique, "each finding brief must have a fresh path");
        assert!(modes_match, "brief directory and file must be private");
        assert!(first.is_ok() && second.is_ok() && long_brief.is_ok() && relative_brief.is_ok());
        return;
    }

    let scratch = Scratch::new();
    #[cfg(unix)]
    {
        let bin = fake_tmux(scratch.path());
        run_child(
            "finding_briefs_use_private_unique_paths_for_long_ids_and_database_paths",
            scratch.path(),
            Some(scratch.path()),
            Some(&bin),
        );
    }
    #[cfg(not(unix))]
    run_child(
        "finding_briefs_use_private_unique_paths_for_long_ids_and_database_paths",
        scratch.path(),
        None,
        None,
    );
}

#[cfg(unix)]
#[test]
fn startup_reconciles_live_waiting_and_missing_future_asks_on_first_poll() {
    if let Some(root) =
        child_root("startup_reconciles_live_waiting_and_missing_future_asks_on_first_poll")
    {
        let live_id = "ask:%12:live-call";
        let missing_id = "ask:%14:missing-call";
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[tool_result("live-call", "Red")],
        );
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let live = ask_card("%12", "live-call");
        let missing = ask_card("%14", "missing-call");
        db.insert_card(&live).unwrap();
        db.insert_card(&missing).unwrap();
        db.swipe(&future_later(&live.id)).unwrap();
        db.swipe(&future_later(&missing.id)).unwrap();

        let mut tracker = Tracker::from_db(&db).unwrap();
        let written = tracker.tick(&db).written;
        let live_swipe = current_swipe(&db, live_id);
        let missing_swipe = current_swipe(&db, missing_id);
        let reconciled = written == 2
            && live_swipe.reason.as_deref() == Some("answered in pane")
            && live_swipe.option == Some(0)
            && missing_swipe.reason.as_deref() == Some("pane exited")
            && db.queue(events::now_ms()).unwrap().is_empty();
        assert!(reconciled);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "startup_reconciles_live_waiting_and_missing_future_asks_on_first_poll",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn pane_resolution_completes_future_deferred_ask() {
    if let Some(root) = child_root("pane_resolution_completes_future_deferred_ask") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[tool_result("deferred-call", "Red")],
        );
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let ask = ask_card("%12", "deferred-call");
        db.insert_card(&ask).unwrap();
        db.swipe(&future_later(&ask.id)).unwrap();
        let mut tracker = Tracker::default();
        tracker.states.insert("%12".to_owned(), PaneState::Asking);

        let written = tracker.tick(&db).written;
        let swipe = current_swipe(&db, &ask.id);
        let deferred_ask_completed = written == 1
            && swipe.action == "done"
            && swipe.reason.as_deref() == Some("answered in pane")
            && swipe.option == Some(0);
        assert!(deferred_ask_completed);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "pane_resolution_completes_future_deferred_ask",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn startup_retires_queued_ask_when_active_call_changed() {
    if let Some(root) = child_root("startup_retires_queued_ask_when_active_call_changed") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[ask_call("new-call", &["Red", "Blue"])],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let old = ask_card("%12", "old-call");
        db.insert_card(&old).unwrap();
        db.swipe(&future_later(&old.id)).unwrap();
        let mut tracker = Tracker::from_db(&db).unwrap();

        let written = tracker.tick(&db).written;
        let old_retired = current_swipe(&db, &old.id).reason.as_deref() == Some("answered in pane");
        let active = ask_card("%12", "new-call");
        let active_queued = db
            .queue(events::now_ms())
            .unwrap()
            .iter()
            .any(|card| card.id == active.id);
        assert!(written == 2 && old_retired && active_queued);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "startup_retires_queued_ask_when_active_call_changed",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn steady_asking_replaces_call_id_and_reuses_unchanged_transcript_parse() {
    if let Some(root) =
        child_root("steady_asking_replaces_call_id_and_reuses_unchanged_transcript_parse")
    {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[ask_call("call-one", &["Red", "Blue"])],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();

        let first_poll = tracker.tick(&db).written;
        let old = ask_card("%12", "call-one");
        let initial_queued = db
            .queue(events::now_ms())
            .unwrap()
            .iter()
            .any(|card| card.id == old.id);
        let unchanged_poll = tracker.tick(&db).written;
        let parses_unchanged_once = unchanged_poll == 0 && tracker.pending_ask_reads == 1;

        let mut text = fs::read_to_string(&transcript).unwrap();
        text.push_str(&ask_call("call-two", &["Green", "Blue"]));
        text.push('\n');
        fs::write(&transcript, text).unwrap();
        let replacement_written = tracker.tick(&db).written;
        let old_swipe = db.card(&old.id).unwrap().unwrap().1;
        let old_retired = old_swipe
            .as_ref()
            .is_some_and(|swipe| swipe.reason.as_deref() == Some("answered in pane"));
        let active = ask_card("%12", "call-two");
        let active_queued = db
            .queue(events::now_ms())
            .unwrap()
            .iter()
            .any(|card| card.id == active.id);
        let replaced_call = replacement_written == 2 && old_retired && active_queued;
        assert!(first_poll == 1 && initial_queued && parses_unchanged_once && replaced_call);
        assert_eq!(tracker.pending_ask_reads, 2);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "steady_asking_replaces_call_id_and_reuses_unchanged_transcript_parse",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn stale_ask_answer_rejects_replaced_call_before_tracker_tick() {
    if let Some(root) = child_root("stale_ask_answer_rejects_replaced_call_before_tracker_tick") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[ask_call("new-call", &["Red", "Blue"])],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let stale = ask_card("%12", "old-call");
        db.insert_card(&stale).unwrap();

        let result = answer(&db, &stale, &answer_req(0, None), &Launch::default(), None);
        let stale_card_is_untouched = db.card(&stale.id).unwrap().unwrap().1.is_none();
        let no_key_sent = !root.join("tmux-keys.log").exists();
        let rejected_stale_call =
            matches!(result, Err(error) if error == "ask card no longer matches active dialog");
        assert!(rejected_stale_call && stale_card_is_untouched && no_key_sent);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "stale_ask_answer_rejects_replaced_call_before_tracker_tick",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn multi_select_ask_is_rejected_without_tmux_input() {
    if let Some(root) = child_root("multi_select_ask_is_rejected_without_tmux_input") {
        let transcript = root.join("transcript.jsonl");
        let multi_call = serde_json::json!({
            "type": "message",
            "id": "assistant-multi-call",
            "message": {
                "role": "assistant",
                "content": [{
                    "type": "toolCall",
                    "id": "multi-call",
                    "name": "ask",
                    "arguments": {"questions": [{
                        "id": "choice",
                        "question": "Choose all that apply",
                        "multi": true,
                        "options": [{"label": "Red"}, {"label": "Blue"}]
                    }]}
                }]
            }
        })
        .to_string();
        write_transcript(&root, "/dev/pts/12", &transcript, &[multi_call]);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let written = tracker.tick(&db).written;
        let card = db.queue(events::now_ms()).unwrap().into_iter().next();
        let unanswerable = card.as_ref().is_some_and(|card| !card.answerable);
        let answer_result = card
            .as_ref()
            .map(|card| answer(&db, card, &answer_req(0, None), &Launch::default(), None));
        let rejected = answer_result.as_ref().is_some_and(|result| {
            result.as_ref().err().map(String::as_str) == Some("ask card is not answerable")
        });
        let no_key_sent = !root.join("tmux-keys.log").exists();
        assert!(written == 1 && unanswerable && rejected && no_key_sent);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "multi_select_ask_is_rejected_without_tmux_input",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

const HTML_RADIO_FORM: &str = "<form><fieldset id='finding-001'><legend>Rotate the deploy key</legend><p>Task: Decide whether to rotate it now.</p><label><input type='radio' name='finding-001' value='do' checked> Do as recommended</label><label><input type='radio' name='finding-001' value='investigate'> Investigate first</label></fieldset></form>";
const HTML_TWO_FIELD_FORM: &str = "<form><fieldset><legend>Rotate the deploy key</legend><label><input type='radio' name='finding-001' value='do' checked> Do as recommended</label><label><input type='radio' name='finding-001' value='investigate'> Investigate first</label></fieldset><fieldset><legend>Reason</legend><label>Reason <input type='text' name='reason' value=''></label></fieldset></form>";
const HTML_SELECT_FORM: &str = "<form><fieldset><legend>Pick a tier</legend><label>Tier <select name='tier'><option>Basic</option><option>Pro</option></select></label></fieldset></form>";
const HTML_CHECKBOX_FORM: &str = "<form><fieldset><legend>Pick features</legend><label><input type='checkbox' name='f' value='a'> A</label><label><input type='checkbox' name='f' value='b'> B</label></fieldset></form>";
const HTML_FINDINGS_FORM: &str = "<form><p>Two README edits wait.</p><fieldset><legend>Finding 1: Rename the key</legend><p>Target: README.md</p><pre>OLD: deploy_key_host1\nNEW: deploy_key</pre><label><input type='radio' name='f1' value='approve' checked> Approve</label><label><input type='radio' name='f1' value='reject'> Reject</label></fieldset><fieldset><legend>Finding 2: Add a deploy note</legend><p>Target: docs/deploy.md</p><label><input type='radio' name='f2' value='approve' checked> Approve</label><label><input type='radio' name='f2' value='reject'> Reject</label></fieldset></form>";

fn html_ask_call(html: &str) -> String {
    json!({
        "type": "message",
        "id": "assistant-html-call",
        "message": {
            "role": "assistant",
            "content": [{
                "type": "toolCall",
                "id": "html-call",
                "name": "ask",
                "arguments": {"html": html}
            }]
        }
    })
    .to_string()
}

fn write_html_screens(root: &Path, screens: &[(&str, &str)]) {
    let directory = root.join("tmux-screens");
    fs::create_dir_all(&directory).unwrap();
    for (name, screen) in screens {
        fs::write(directory.join(name), screen).unwrap();
    }
}

fn queue_html_ask(root: &Path, html: &str) -> (Db, usize, Card) {
    let transcript = root.join("transcript.jsonl");
    write_transcript(root, "/dev/pts/12", &transcript, &[html_ask_call(html)]);
    let db = Db::open(&root.join("triage.db")).unwrap();
    let mut tracker = Tracker::default();
    let written = tracker.tick(&db).written;
    let card = db
        .queue(events::now_ms())
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    (db, written, card)
}

#[cfg(unix)]
#[test]
fn html_radio_other_types_custom_text_then_submits_once() {
    if let Some(root) = child_root("html_radio_other_types_custom_text_then_submits_once") {
        write_html_screens(
            &root,
            &[("0", include_str!("../../tests/fixtures/ask_dialog.txt"))],
        );
        let (db, written, card) = queue_html_ask(&root, HTML_RADIO_FORM);
        let request = AnswerReq {
            text: Some("Rotate it Tuesday".to_owned()),
            ..AnswerReq::default()
        };
        let result = answer(&db, &card, &request, &Launch::default(), None);
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();
        let swipe = db.card(&card.id).unwrap().unwrap().1;
        let expected = concat!(
            "send-keys -t %12 Down\n",
            "send-keys -t %12 BTab\n",
            "send-keys -t %12 Down\n",
            "send-keys -t %12 Down\n",
            "send-keys -t %12 C-u\n",
            "send-keys -t %12 C-k\n",
            "send-keys -t %12 -l -- \x1b[200~Rotate it Tuesday\x1b[201~\n",
            "send-keys -t %12 Enter\n",
            "send-keys -t %12 Enter\n",
        );
        let typed = result.is_ok()
            && written == 1
            && keys == expected
            && swipe.as_ref().is_some_and(|swipe| {
                swipe.action == "done"
                    && swipe.option.is_none()
                    && swipe.reason.as_deref() == Some("typed")
                    && swipe.text.as_deref() == Some("Rotate it Tuesday")
            });
        assert!(typed, "result: {result:?}\nswipe: {swipe:?}\nkeys:\n{keys}");
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "html_radio_other_types_custom_text_then_submits_once",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn html_two_fields_answer_in_form_order_then_submit_once() {
    if let Some(root) = child_root("html_two_fields_answer_in_form_order_then_submit_once") {
        write_html_screens(
            &root,
            &[("0", include_str!("../../tests/fixtures/ask_dialog.txt"))],
        );
        let (db, written, card) = queue_html_ask(&root, HTML_TWO_FIELD_FORM);
        let request = AnswerReq {
            answers: vec![
                events::Answer {
                    option: Some(1),
                    ..events::Answer::default()
                },
                events::Answer {
                    text: Some("Old key, rotated Tuesday".to_owned()),
                    ..events::Answer::default()
                },
            ],
            ..AnswerReq::default()
        };
        let result = answer(&db, &card, &request, &Launch::default(), None);
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();
        let swipe = db.card(&card.id).unwrap().unwrap().1;
        let expected = concat!(
            "send-keys -t %12 Down\n",
            "send-keys -t %12 BTab\n",
            "send-keys -t %12 BTab\n",
            "send-keys -t %12 Down\n",
            "send-keys -t %12 Enter\n",
            "send-keys -t %12 C-u\n",
            "send-keys -t %12 C-k\n",
            "send-keys -t %12 -l -- \x1b[200~Old key, rotated Tuesday\x1b[201~\n",
            "send-keys -t %12 Enter\n",
            "send-keys -t %12 Enter\n",
        );
        let typed_both = result.is_ok()
            && written == 1
            && keys == expected
            && swipe.as_ref().is_some_and(|swipe| {
                swipe.action == "done"
                    && swipe.option.is_none()
                    && swipe.reason.as_deref() == Some("typed")
                    && swipe.text.as_deref()
                        == Some("Rotate the deploy key: Investigate first; Reason: Old key, rotated Tuesday")
            });
        assert!(
            typed_both,
            "result: {result:?}\nswipe: {swipe:?}\nkeys:\n{keys}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "html_two_fields_answer_in_form_order_then_submit_once",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn html_select_rejects_custom_text_before_any_key() {
    if let Some(root) = child_root("html_select_rejects_custom_text_before_any_key") {
        let (db, written, card) = queue_html_ask(&root, HTML_SELECT_FORM);
        let request = AnswerReq {
            text: Some("Enterprise".to_owned()),
            ..AnswerReq::default()
        };
        let result = answer(&db, &card, &request, &Launch::default(), None);
        let rejected =
            result.as_ref().err().map(String::as_str) == Some("select does not accept Other");
        let no_key_sent = !root.join("tmux-keys.log").exists();
        let unanswered = db.card(&card.id).unwrap().unwrap().1.is_none();
        assert!(
            written == 1 && rejected && no_key_sent && unanswered,
            "result: {result:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "html_select_rejects_custom_text_before_any_key",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn html_checkbox_group_is_unanswerable_without_tmux_input() {
    if let Some(root) = child_root("html_checkbox_group_is_unanswerable_without_tmux_input") {
        let (db, written, card) = queue_html_ask(&root, HTML_CHECKBOX_FORM);
        let unanswerable = !card.answerable;
        let result = answer(&db, &card, &answer_req(0, None), &Launch::default(), None);
        let rejected =
            result.as_ref().err().map(String::as_str) == Some("ask card is not answerable");
        let no_key_sent = !root.join("tmux-keys.log").exists();
        assert!(
            written == 1 && unanswerable && rejected && no_key_sent,
            "result: {result:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "html_checkbox_group_is_unanswerable_without_tmux_input",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn html_ask_questions_show_their_own_context() {
    if let Some(root) = child_root("html_ask_questions_show_their_own_context") {
        let (_db, written, card) = queue_html_ask(&root, HTML_FINDINGS_FORM);
        let steps: Vec<(String, String, String)> = card
            .questions
            .iter()
            .map(|question| {
                let star = question.star.clone().unwrap_or_default();
                (question.label.clone(), star.situation, star.task)
            })
            .collect();
        let spoken = dispatch_brief(&card, Start::Goal, Task::Investigate, None, None);
        let own_context = written == 1
            && card.title == "Finding 1: Rename the key"
            && card.star.situation == "Two README edits wait."
            && steps
                == [
                    (
                        "Finding 1: Rename the key".to_owned(),
                        "Two README edits wait.\n\nTarget: README.md\n\n```\nOLD: deploy_key_host1\nNEW: deploy_key\n```".to_owned(),
                        String::new(),
                    ),
                    (
                        "Finding 2: Add a deploy note".to_owned(),
                        String::new(),
                        "Target: docs/deploy.md".to_owned(),
                    ),
                ]
            && spoken.contains("### 2. Finding 2: Add a deploy note\n\nTarget: docs/deploy.md");
        assert!(own_context, "steps: {steps:?}\ncard: {card:?}\nbrief:\n{spoken}");
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "html_ask_questions_show_their_own_context",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn html_ask_stays_queued_when_native_dialog_stays_open() {
    if let Some(root) = child_root("html_ask_stays_queued_when_native_dialog_stays_open") {
        let dialog = include_str!("../../tests/fixtures/ask_dialog.txt");
        write_html_screens(&root, &[("0", dialog), ("5", dialog)]);
        let (db, _, card) = queue_html_ask(&root, HTML_RADIO_FORM);
        let result = answer(&db, &card, &answer_req(1, None), &Launch::default(), None);
        let swipe = db.card(&card.id).unwrap().unwrap().1;
        let kept_queued = result.as_ref().err().map(String::as_str) == Some("dialog still open")
            && swipe.is_none();
        assert!(kept_queued, "result: {result:?}\nswipe: {swipe:?}");
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "html_ask_stays_queued_when_native_dialog_stays_open",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

fn landing_ask_call() -> String {
    serde_json::json!({
            "type": "message",
            "id": "assistant-landing-call",
            "message": {
                "role": "assistant",
                "content": [{
                    "type": "toolCall",
                    "id": "landing-call",
                    "name": "ask",
                    "arguments": {"questions": [
                        {"id": "f1", "question": "F1 — which tone should the hero headline use?",
                         "options": [{"label": "Formal"}, {"label": "Playful"}], "recommended": 0},
                        {"id": "f2", "question": "F2 — which billing period shows first?",
                         "options": [{"label": "Monthly"}, {"label": "Yearly"}], "recommended": 0},
                        {"id": "color", "question": "Which color should the button be?",
                         "options": [{"label": "Red"}, {"label": "Green"}, {"label": "Blue"}], "recommended": 1}
                    ]}
                }]
            }
        })
        .to_string()
}

fn write_landing_screens(root: &Path, review: &str) {
    let screens = root.join("tmux-screens");
    fs::create_dir_all(&screens).unwrap();
    let q1 = include_str!("../../tests/fixtures/ask_dialog_multi.txt");
    for (name, screen) in [
        ("0", q1),
        ("1", q1),
        (
            "2",
            include_str!("../../tests/fixtures/ask_dialog_multi_review_empty.txt"),
        ),
        ("3", q1),
        (
            "4",
            include_str!("../../tests/fixtures/ask_dialog_multi_q2.txt"),
        ),
        (
            "6",
            include_str!("../../tests/fixtures/ask_dialog_multi_q3.txt"),
        ),
        ("11", review),
    ] {
        fs::write(screens.join(name), screen).unwrap();
    }
}

fn landing_answers() -> Vec<events::Answer> {
    vec![
        events::Answer {
            option: Some(0),
            ..events::Answer::default()
        },
        events::Answer {
            option: Some(1),
            ..events::Answer::default()
        },
        events::Answer {
            text: Some("Violet  with   spaces".to_owned()),
            ..events::Answer::default()
        },
    ]
}

#[cfg(unix)]
#[test]
fn multi_question_ask_types_each_answer_and_submits_after_review() {
    if let Some(root) = child_root("multi_question_ask_types_each_answer_and_submits_after_review")
    {
        let transcript = root.join("transcript.jsonl");
        write_transcript(&root, "/dev/pts/12", &transcript, &[landing_ask_call()]);
        write_landing_screens(
            &root,
            include_str!("../../tests/fixtures/ask_dialog_multi_review.txt"),
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let written = tracker.tick(&db).written;
        let card = db
            .queue(events::now_ms())
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        let request = AnswerReq {
            answers: landing_answers(),
            ..AnswerReq::default()
        };
        let result = answer(&db, &card, &request, &Launch::default(), None);
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();
        let swipe = db.card(&card.id).unwrap().unwrap().1;
        let expected = concat!(
            "send-keys -t %12 Up\n",
            "send-keys -t %12 BTab\n",
            "send-keys -t %12 Tab\n",
            "send-keys -t %12 Enter\n",
            "send-keys -t %12 Down\n",
            "send-keys -t %12 Enter\n",
            "send-keys -t %12 Down\n",
            "send-keys -t %12 Down\n",
            "send-keys -t %12 Enter\n",
            "send-keys -t %12 -l -- Violet  with   spaces\n",
            "send-keys -t %12 Enter\n",
            "send-keys -t %12 Enter\n",
        );
        let typed_all_answers = result.is_ok()
            && written == 1
            && keys == expected
            && swipe.as_ref().is_some_and(|swipe| {
                swipe.action == "done"
                    && swipe.option.is_none()
                    && swipe.reason.as_deref() == Some("typed")
                    && swipe.text.as_deref()
                        == Some("f1: Formal; f2: Yearly; color: Violet  with   spaces")
            });
        assert!(
            typed_all_answers,
            "result: {result:?}\nswipe: {swipe:?}\nkeys:\n{keys}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "multi_question_ask_types_each_answer_and_submits_after_review",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn multi_question_ask_leaves_dialog_open_when_review_differs() {
    if let Some(root) = child_root("multi_question_ask_leaves_dialog_open_when_review_differs") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(&root, "/dev/pts/12", &transcript, &[landing_ask_call()]);
        let review = include_str!("../../tests/fixtures/ask_dialog_multi_review.txt")
            .replace("f2: Yearly", "f2: Monthly");
        write_landing_screens(&root, &review);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        tracker.tick(&db);
        let card = db
            .queue(events::now_ms())
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        let request = AnswerReq {
            answers: landing_answers(),
            ..AnswerReq::default()
        };
        let result = answer(&db, &card, &request, &Launch::default(), None);
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap();
        let no_swipe = db.card(&card.id).unwrap().unwrap().1.is_none();
        let expected = concat!(
            "send-keys -t %12 Up\n",
            "send-keys -t %12 BTab\n",
            "send-keys -t %12 Tab\n",
            "send-keys -t %12 Enter\n",
            "send-keys -t %12 Down\n",
            "send-keys -t %12 Enter\n",
            "send-keys -t %12 Down\n",
            "send-keys -t %12 Down\n",
            "send-keys -t %12 Enter\n",
            "send-keys -t %12 -l -- Violet  with   spaces\n",
            "send-keys -t %12 Enter\n",
        );
        let rejected = result.as_ref().err().map(String::as_str)
            == Some("ask review does not match the answers");
        assert!(rejected && keys == expected && no_swipe, "keys:\n{keys}");
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "multi_question_ask_leaves_dialog_open_when_review_differs",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn first_seen_waiting_pane_still_reports_final_status() {
    if let Some(root) = child_root("first_seen_waiting_pane_still_reports_final_status") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        let report = serde_json::json!({
            "type": "message",
            "id": "assistant-report",
            "message": {
                "role": "assistant",
                "stopReason": "stop",
                "content": [{"type": "text", "text": "ENVOY_STATUS: complete\n\nFound the cause."}]
            }
        })
        .to_string();
        write_transcript(&root, "/dev/pts/12", &transcript, &[report]);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let first = tracker.tick(&db).written;
        let queued = db.queue(events::now_ms()).unwrap();
        let card = queued
            .iter()
            .find(|card| card.id == "done:%12:assistant-report");
        let second = tracker.tick(&db).written;
        let still_one = db
            .queue(events::now_ms())
            .unwrap()
            .iter()
            .filter(|card| card.id == "done:%12:assistant-report")
            .count();
        assert!(
            first == 1
                && card.is_some()
                && second == 0
                && still_one == 1
                && card.is_some_and(|card| card.title == "Done: Found the cause.")
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "first_seen_waiting_pane_still_reports_final_status",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

// Regression: until 2026-11-02 only peek text and plan bodies went through a redactor, so a
// reply that quoted a credential reached the inbox as written. Cards keep paths and hashes
// readable, so only the unambiguous shapes are masked.
#[cfg(unix)]
#[test]
fn reply_card_redacts_secrets_in_title_and_body() {
    if let Some(root) = child_root("reply_card_redacts_secrets_in_title_and_body") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        // Built from parts so the source holds nothing shaped like a credential.
        let access_key = format!("AKIA{}", "IOSFODNN7EXAMPLE");
        let token = format!("eyJ{}", "x".repeat(40));
        let hash = "0123456789abcdef".repeat(3);
        let path = "/home/example/Documents/projects/demo/worklog.md";
        let text = format!(
            "ENVOY_STATUS: complete\n\nRotated {access_key}.\n\nThe old header was Bearer {token}, the hash was {hash} and the log is {path}."
        );
        let report = serde_json::json!({
            "type": "message",
            "id": "assistant-report",
            "message": {
                "role": "assistant",
                "stopReason": "stop",
                "content": [{"type": "text", "text": text}]
            }
        })
        .to_string();
        write_transcript(&root, "/dev/pts/12", &transcript, &[report]);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        tracker.tick(&db);
        let queued = db.queue(events::now_ms()).unwrap();
        let card = queued
            .iter()
            .find(|card| card.id == "done:%12:assistant-report")
            .expect("reply card");
        let body = card.body.as_deref().unwrap_or_default();
        assert_eq!(card.title, "Done: Rotated ….");
        assert!(
            !body.contains(&access_key) && !body.contains(&token),
            "{body}"
        );
        assert!(body.contains("Bearer …,"), "{body}");
        assert!(body.contains(&hash) && body.contains(path), "{body}");
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "reply_card_redacts_secrets_in_title_and_body",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

// Regression: on 2026-11-01 the report card of a dispatched investigation
// named neither the finding the user had answered nor the answer.
#[cfg(unix)]
#[test]
fn dispatched_report_card_names_the_card_and_answer_that_launched_it() {
    if let Some(root) =
        child_root("dispatched_report_card_names_the_card_and_answer_that_launched_it")
    {
        let (_pty, tty) = new_pty();
        fs::write(root.join("tmux-tty"), format!("{tty}\n")).unwrap();
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            &tty,
            &transcript,
            &[assistant_text_line(
                "assistant-report",
                "ENVOY_STATUS: complete\n\nGrant is excess.",
            )],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut finding = finding_card(&root);
        finding.title = "The delivery team has an unexpected CI grant".to_owned();
        finding.options[0].label = "Investigate first".to_owned();
        db.insert_card(&finding).unwrap();
        db.swipe(&Swipe {
            card: finding.id.clone(),
            action: "done".to_owned(),
            option: Some(0),
            text: None,
            note: Some("so what should i do?".to_owned()),
            until_ms: None,
            reason: Some("launched %12".to_owned()),
            at_ms: events::now_ms(),
        })
        .unwrap();
        Tracker::default().tick(&db);
        let card = db
            .queue(events::now_ms())
            .unwrap()
            .into_iter()
            .find(|card| card.id == "done:%12:assistant-report");
        assert!(card.is_some_and(|card| {
            card.star.situation == "The delivery team has an unexpected CI grant"
                && card.star.task == "Investigate first · Note: so what should i do?"
        }));
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "dispatched_report_card_names_the_card_and_answer_that_launched_it",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn report_trail_follows_this_panes_latest_launch_and_keeps_the_first_topic() {
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let (_pty, tty) = new_pty();
    let live = pane(scratch.path(), "%12", &tty, "π > session");
    let born = live.pty_born_ms().unwrap();
    let launch = |card: &str,
                  reason: &str,
                  at_ms: i64,
                  option: Option<usize>,
                  text: Option<&str>,
                  note: Option<&str>| {
        db.swipe(&Swipe {
            card: card.to_owned(),
            action: "done".to_owned(),
            option,
            text: text.map(str::to_owned),
            note: note.map(str::to_owned),
            until_ms: None,
            reason: Some(reason.to_owned()),
            at_ms,
        })
        .unwrap();
    };
    let trail = || {
        let (star, _) = pane_trail(&db, &live);
        (star.situation, star.task)
    };
    let investigation = || pane_trail(&db, &live).1;

    let mut earlier = finding_card(scratch.path());
    earlier.title = "An earlier tmux server's card".to_owned();
    db.insert_card(&earlier).unwrap();
    launch(
        &earlier.id,
        "launched %12",
        born - 60_000,
        Some(0),
        None,
        None,
    );
    assert_eq!(trail(), (String::new(), String::new()));

    let mut finding = finding_card(scratch.path());
    finding.title = "The delivery team has an unexpected CI grant".to_owned();
    db.insert_card(&finding).unwrap();
    launch(
        &finding.id,
        "launched %12",
        born + 1,
        Some(1),
        None,
        Some("so what should i do?"),
    );
    launch(&earlier.id, "launched %120", born + 2, Some(0), None, None);
    let topic = finding.title.clone();
    assert_eq!(
        trail(),
        (
            topic.clone(),
            "Defer · Note: so what should i do?".to_owned()
        )
    );

    let mut report = info_card("done:%12:r1", "%12");
    report.star = pane_trail(&db, &live).0;
    db.insert_card(&report).unwrap();
    launch(
        &report.id,
        "launched %12",
        born + 3,
        None,
        Some("Investigate"),
        None,
    );
    assert_eq!(trail(), (topic.clone(), "Investigate".to_owned()));
    assert!(
        investigation(),
        "an Investigate dispatch leaves its step awaiting approval"
    );

    let ask = ask_card("%12", "ask-call");
    db.insert_card(&ask).unwrap();
    launch(&ask.id, "acting %12", born + 4, None, Some("Act"), None);
    assert_eq!(trail(), (ask.title.clone(), "Act".to_owned()));
    assert!(!investigation(), "an Act launch owes no next step");

    let fix = finding_card(scratch.path());
    db.insert_card(&fix).unwrap();
    launch(&fix.id, "acting %12", born + 5, None, Some("Fix"), None);
    assert_eq!(trail(), (fix.title.clone(), "Fix".to_owned()));
    assert!(!investigation(), "a Fix launch owes no next step");
    // Only a label that opens with Investigate is an investigation. Plan + Investigate and an
    // old Investigate + fix label are not.
    launch(
        &fix.id,
        "acting %12",
        born + 6,
        None,
        Some("Plan + Investigate"),
        None,
    );
    assert!(
        !investigation(),
        "a Plan + Investigate launch owes no next step"
    );
    launch(
        &fix.id,
        "acting %12",
        born + 7,
        None,
        Some("Investigate + fix"),
        None,
    );
    assert_eq!(trail(), (fix.title.clone(), "Investigate + fix".to_owned()));
    assert!(
        !investigation(),
        "an old Investigate + fix launch owes no next step"
    );
}

// On 2026-11-01 the %46 card reported an access-audit investigation whose answer ended
// "Proposed action not carried out", and the card offered only Acknowledge, so the
// user could not approve the next step from the inbox. The report's
// `Recommended action:` line must now move onto the card as its action.
#[cfg(unix)]
#[test]
fn investigation_report_card_carries_its_recommended_action() {
    if let Some(root) = child_root("investigation_report_card_carries_its_recommended_action") {
        let (_pty, tty) = new_pty();
        fs::write(root.join("tmux-tty"), format!("{tty}\n")).unwrap();
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        // The user's draft sits in omp's editor, so triage leaves the pane alone and the
        // step stays on the card.
        fs::create_dir_all(root.join("tmux-screens")).unwrap();
        fs::write(root.join("tmux-screens/0"), "──────\n  hold on  \n──────\n").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            &tty,
            &transcript,
            &[assistant_text_line(
                "assistant-report",
                "ENVOY_STATUS: complete\n\nBoth users lack the grant.\n\n**Recommended action:** Add both as read collaborators.\n\nTime used: 9 seconds.",
            )],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let finding = finding_card(&root);
        db.insert_card(&finding).unwrap();
        db.swipe(&Swipe {
            card: finding.id.clone(),
            action: "done".to_owned(),
            option: None,
            text: Some("Investigate".to_owned()),
            note: None,
            until_ms: None,
            reason: Some("launched %12".to_owned()),
            at_ms: events::now_ms(),
        })
        .unwrap();
        let mut tracker = Tracker::default();
        let written = tracker.tick(&db).written;
        let card = db
            .queue(events::now_ms())
            .unwrap()
            .into_iter()
            .find(|card| card.id == "done:%12:assistant-report");
        assert!(
            written == 1
                && card.is_some_and(|card| {
                    card.star.action == "Add both as read collaborators."
                        && card.body.as_deref()
                            == Some("Both users lack the grant.\n\nTime used: 9 seconds.")
                })
        );
        assert!(!root.join("tmux-keys.log").exists(), "the pane got keys");
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "investigation_report_card_carries_its_recommended_action",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

// A finished investigation leaves its recommended step on its card. Triage never types a
// plan into the session that just reported: the card offers Plan next step and Do next step,
// and each one opens the choice in a session of its own.
#[cfg(unix)]
#[test]
fn investigation_step_waits_on_its_card_instead_of_a_plan_brief() {
    if let Some(root) = child_root("investigation_step_waits_on_its_card_instead_of_a_plan_brief") {
        let (_pty, tty) = new_pty();
        fs::write(root.join("tmux-tty"), format!("{tty}\n")).unwrap();
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        fs::write(root.join("tmux-idle-screen"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            &tty,
            &transcript,
            &[assistant_text_line(
                "assistant-report",
                "ENVOY_STATUS: complete\n\nBoth users lack the grant.\n\n**Recommended action:** Add both as read collaborators.\n\nTime used: 9 seconds.",
            )],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let finding = finding_card(&root);
        db.insert_card(&finding).unwrap();
        db.swipe(&Swipe {
            card: finding.id.clone(),
            action: "done".to_owned(),
            option: None,
            text: Some("Investigate".to_owned()),
            note: None,
            until_ms: None,
            reason: Some("launched %12".to_owned()),
            at_ms: events::now_ms(),
        })
        .unwrap();
        assert_eq!(Tracker::default().tick(&db).written, 1);
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();
        assert!(
            keys.is_empty(),
            "the tracker typed into the finished session: {keys}"
        );
        let (card, swipe) = db.card("done:%12:assistant-report").unwrap().unwrap();
        assert!(
            swipe.is_none(),
            "the step was answered without the user: {swipe:?}"
        );
        assert_eq!(card.star.action, "Add both as read collaborators.");
        assert_eq!(new_window_count(&root), 0);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "investigation_step_waits_on_its_card_instead_of_a_plan_brief",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[test]
fn act_complete_report_with_a_step_opens_instead_of_closing() {
    if let Some(root) = child_root("act_complete_report_with_a_step_opens_instead_of_closing") {
        let (_pty, tty) = new_pty();
        assert_eq!(
            reply_turn(
                "ENVOY_STATUS: complete\n\nShipped.\n\nRecommended action: Run the investigation follow-up.".to_owned(),
                None,
                true,
                true,
            )
            .action,
            "Run the investigation follow-up."
        );
        fs::write(root.join("tmux-tty"), format!("{tty}\n")).unwrap();
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        fs::create_dir_all(root.join("tmux-screens")).unwrap();
        fs::write(root.join("tmux-screens/0"), "──────\n  hold on  \n──────\n").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            &tty,
            &transcript,
            &[assistant_text_line(
                "assistant-report",
                "ENVOY_STATUS: complete\n\nSkill updated.\n\nRecommended action: next cold-email task, read the field data first.",
            )],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let finding = finding_card(&root);
        db.insert_card(&finding).unwrap();
        db.swipe(&Swipe {
            card: finding.id.clone(),
            action: "done".to_owned(),
            option: None,
            text: Some("Act".to_owned()),
            note: None,
            until_ms: None,
            reason: Some("launched %12".to_owned()),
            at_ms: events::now_ms(),
        })
        .unwrap();
        let written = Tracker::default().tick(&db).written;
        let card = db
            .queue(events::now_ms())
            .unwrap()
            .into_iter()
            .find(|card| card.id == "done:%12:assistant-report");
        let card = card.unwrap();
        assert_eq!(written, 1);
        assert_eq!(
            card.star.action,
            "next cold-email task, read the field data first."
        );
        assert_eq!(card.body.as_deref(), Some("Skill updated."));
        assert_eq!(card.status, Some(events::CardStatus::StepOpen));
        assert_eq!(card.level.as_deref(), Some("warn"));
        assert!(card.title.starts_with("Agent done:"), "{}", card.title);
        assert!(!root.join("tmux-keys.log").exists(), "the pane got keys");
        let none = reply_turn(
            "ENVOY_STATUS: complete\n\nShipped.\n\nRecommended action: none.".to_owned(),
            None,
            false,
            true,
        );
        assert_eq!(none.status, events::CardStatus::Complete);
        assert!(none.action.is_empty());
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "act_complete_report_with_a_step_opens_instead_of_closing",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}
#[cfg(unix)]
#[test]
fn agent_done_report_names_the_open_step() {
    if let Some(root) = child_root("agent_done_report_names_the_open_step") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        let report = serde_json::json!({
                "type": "message",
                "id": "assistant-report",
                "message": {
                    "role": "assistant",
                    "stopReason": "stop",
                    "content": [{"type": "text", "text": "ENVOY_STATUS: agent-done\n\nPush still open, suite red.\n\nRecommended action: Push the release and rerun the suite."}]
                }
            })
            .to_string();
        write_transcript(&root, "/dev/pts/12", &transcript, &[report]);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let written = tracker.tick(&db).written;
        let queue = db.queue(events::now_ms()).unwrap();
        let card = queue
            .iter()
            .find(|card| card.id == "done:%12:assistant-report");
        assert!(
            written == 1
                && card.is_some_and(|card| {
                    card.title == "Agent done: Push still open, suite red."
                        && card.level.as_deref() == Some("warn")
                        && card.star.action == "Push the release and rerun the suite."
                        && card.body.as_deref() == Some("Push still open, suite red.")
                }),
            "queue: {queue:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "agent_done_report_names_the_open_step",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn agent_done_report_that_closes_with_none_earns_a_done_card() {
    if let Some(root) = child_root("agent_done_report_that_closes_with_none_earns_a_done_card") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        let report = serde_json::json!({
                "type": "message",
                "id": "assistant-report",
                "message": {
                    "role": "assistant",
                    "stopReason": "stop",
                    "content": [{"type": "text", "text": "ENVOY_STATUS: agent-done\n\nBlock key shipped and pushed.\n\nRecommended action: none."}]
                }
            })
            .to_string();
        write_transcript(&root, "/dev/pts/12", &transcript, &[report]);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let written = tracker.tick(&db).written;
        let queue = db.queue(events::now_ms()).unwrap();
        let card = queue
            .iter()
            .find(|card| card.id == "done:%12:assistant-report");
        assert!(
            written == 1
                && card.is_some_and(|card| {
                    card.title == "Done: Block key shipped and pushed."
                        && card.level.as_deref() == Some("info")
                        && card.star.action.is_empty()
                        && card.body.as_deref() == Some("Block key shipped and pushed.")
                }),
            "queue: {queue:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "agent_done_report_that_closes_with_none_earns_a_done_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[test]
fn agent_done_report_closed_by_none_reads_done() {
    let turn = reply_turn(
        "ENVOY_STATUS: agent-done\n\nBlock key shipped and pushed.\n\nRecommended action: none."
            .to_owned(),
        None,
        false,
        true,
    );
    assert_eq!(turn.title, "Done: Block key shipped and pushed.");
    assert_eq!(turn.level, "info");
    assert!(turn.action.is_empty(), "action: {}", turn.action);
    assert_eq!(turn.body.as_deref(), Some("Block key shipped and pushed."));
}

#[test]
fn agent_done_report_with_an_open_step_keeps_the_warning() {
    let turn = reply_turn(
        "ENVOY_STATUS: agent-done\n\nPush still open.\n\nRecommended action: Push the release."
            .to_owned(),
        None,
        false,
        true,
    );
    assert_eq!(turn.title, "Agent done: Push still open.");
    assert_eq!(turn.level, "warn");
    assert_eq!(turn.action, "Push the release.");
}
// A report with an open item stays open even when it says `Recommended action: none`.
#[test]
fn a_report_with_a_remaining_item_keeps_its_card_open() {
    let report = |status: &str, remaining: &str| {
        format!(
            "ENVOY_STATUS: {status}\nS: The hook refused the push.\nT: Ship the fix.\nA: Fixed it in 4f1c2aa.\nR: Suite passes on 4f1c2aa.\nRemaining: {remaining}\nRecommended action: none"
        )
    };
    let open = "Push 4f1c2aa, which waits on Nick removing an untracked file.";

    let turn = reply_turn(report("agent-done", open), None, false, true);
    assert_eq!(turn.status, events::CardStatus::StepOpen);
    assert_eq!(turn.title, "Agent done: Suite passes on 4f1c2aa.");
    assert_eq!(turn.level, "warn");
    assert!(turn.action.is_empty(), "action: {}", turn.action);
    assert!(
        turn.body
            .as_deref()
            .is_some_and(|body| body.ends_with(&format!("Remaining: {open}")))
    );

    let turn = reply_turn(report("complete", open), None, false, true);
    assert_eq!(turn.status, events::CardStatus::StepOpen);
    assert_eq!(turn.title, "Agent done: Suite passes on 4f1c2aa.");

    let turn = reply_turn(report("agent-done", "none"), None, false, true);
    assert_eq!(turn.status, events::CardStatus::Complete);
    assert_eq!(turn.title, "Done: Suite passes on 4f1c2aa.");
    assert_eq!(
        reply_turn(report("complete", "none"), None, false, true).status,
        events::CardStatus::Complete
    );

    assert_eq!(
        reply_turn(report("complete", open), None, true, true).status,
        events::CardStatus::StepOpen
    );
    let fix = report("complete", "none").replace(
        "Recommended action: none",
        "Recommended action: Remove the cron entry.",
    );
    let turn = reply_turn(fix, None, true, true);
    assert_eq!(turn.status, events::CardStatus::Complete);
    assert_eq!(turn.action, "Remove the cron entry.");
    assert_eq!(
        reply_turn(report("incomplete", open), None, false, true).status,
        events::CardStatus::Incomplete
    );
}

// Nick asked on 2026-11-22 to read the full summary under the STAR report. A summary after a
// blank line stays in the card body while the card keeps its outcome and title.
#[test]
fn a_star_report_followed_by_its_summary_keeps_both_on_a_complete_card() {
    let summary = "I moved the summary under the report.\n\nThe gate passed on the final tree.";
    let turn = reply_turn(
        format!(
            "ENVOY_STATUS: complete\nS: Reports were hard to read.\nT: Add the summary.\nA: Changed REPORT_STEP.\nR: Cards show both.\nRemaining: none\nRecommended action: none\n\n{summary}"
        ),
        None,
        false,
        true,
    );
    assert_eq!(turn.status, events::CardStatus::Complete);
    assert_eq!(turn.title, "Done: Cards show both.");
    assert!(turn.action.is_empty(), "action: {}", turn.action);
    let body = turn.body.unwrap();
    assert!(
        body.starts_with("S: Reports were hard to read.") && body.ends_with(summary),
        "{body}"
    );
}

#[test]
fn agent_done_report_without_a_recommended_action_keeps_the_warning() {
    let turn = reply_turn(
        "ENVOY_STATUS: agent-done\n\nSuite gate still red.".to_owned(),
        None,
        false,
        true,
    );
    assert_eq!(turn.title, "Agent done: Suite gate still red.");
    assert_eq!(turn.level, "warn");
}

#[test]
fn carried_agent_done_report_takes_the_closing_step() {
    let turn = reply_turn(
        "Closing note.\n\nRecommended action: Publish the release.".to_owned(),
        Some(
            "ENVOY_STATUS: agent-done\n\nWaited on the suite.\n\nRecommended action: none."
                .to_owned(),
        ),
        false,
        true,
    );
    assert_eq!(turn.title, "Agent done: Waited on the suite.");
    assert_eq!(turn.level, "warn");
    assert_eq!(turn.action, "Publish the release.");
}

#[test]
fn every_reply_states_its_outcome_for_the_card_status() {
    let status = |text: &str, report: Option<&str>| {
        reply_turn(text.to_owned(), report.map(str::to_owned), false, true).status
    };
    let complete = "ENVOY_STATUS: complete\n\nShipped.";
    let step_open =
        "ENVOY_STATUS: agent-done\n\nPush still open.\n\nRecommended action: Push the release.";
    let closed = "ENVOY_STATUS: agent-done\n\nShipped.\n\nRecommended action: none.";
    let incomplete = "ENVOY_STATUS: incomplete\n\nBlocked on the account.";
    let no_body = "ENVOY_STATUS: complete";
    let no_line = "Nothing is left to run: the fix is applied, verified and pushed.";

    assert_eq!(status(complete, None), events::CardStatus::Complete);
    assert_eq!(status(step_open, None), events::CardStatus::StepOpen);
    assert_eq!(status(closed, None), events::CardStatus::Complete);
    assert_eq!(status(incomplete, None), events::CardStatus::Incomplete);
    assert_eq!(status(no_body, None), events::CardStatus::NoFinalReport);
    assert_eq!(
        status(no_line, None),
        events::CardStatus::NoFinalReport,
        "a reply with no status line is not a final report"
    );
    assert_eq!(
        status("Closing note.", Some(complete)),
        events::CardStatus::Complete,
        "a closing reply carries the report written before it"
    );
}

// A session that has reported answers a later typed message with a plain reply. Its card
// reads Reply and still offers Request final report.
#[test]
fn a_reply_from_a_session_that_owes_no_report_reads_reply() {
    let plain = |owed| reply_turn("It runs on every push.".to_owned(), None, false, owed);
    assert_eq!(plain(true).status, events::CardStatus::NoFinalReport);
    let reply = plain(false);
    assert_eq!(reply.status, events::CardStatus::Reply);
    assert_eq!(reply.title, "It runs on every push.");
    assert_eq!(reply.level, "info");
    assert!(reply.report_due, "the card can still request a report");
    // A status line with no report under it is a broken report, whoever owes what.
    let broken = reply_turn("ENVOY_STATUS: complete".to_owned(), None, false, false);
    assert_eq!(broken.status, events::CardStatus::NoFinalReport);
    // A report reads as its outcome whether or not one was owed.
    let report = reply_turn(
        "ENVOY_STATUS: complete\n\nShipped.".to_owned(),
        None,
        false,
        false,
    );
    assert_eq!(report.status, events::CardStatus::Complete);
}

#[cfg(unix)]
#[test]
fn launched_reply_without_status_line_offers_report_request() {
    if let Some(root) = child_root("launched_reply_without_status_line_offers_report_request") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        fs::write(root.join("tmux-keys.log"), b" ").unwrap();
        fs::create_dir_all(root.join("tmux-screens")).unwrap();
        fs::write(root.join("tmux-screens/0"), "──────\n  ←←  \n──────\n").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_text_line(
                "assistant-report",
                "All done. Listing live.",
            )],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut finding = finding_card(&root);
        finding.title = "The delivery team has an unexpected CI grant".to_owned();
        db.insert_card(&finding).unwrap();
        db.swipe(&Swipe {
            card: finding.id.clone(),
            action: "done".to_owned(),
            option: Some(0),
            text: None,
            note: None,
            until_ms: None,
            reason: Some("launched %12".to_owned()),
            at_ms: events::now_ms(),
        })
        .unwrap();
        Tracker::default().tick(&db);
        let card = db.card("done:%12:assistant-report").unwrap().unwrap().0;
        assert!(
            card.report_due && card.star.situation == finding.title,
            "card: {card:?}"
        );
        assert_eq!(request_report(&db, &card, &Launch::default()), Ok(()));
        let swipe = db.card(&card.id).unwrap().unwrap().1.unwrap();
        assert_eq!(swipe.text.as_deref(), Some("Request final report"));
        assert_eq!(swipe.reason.as_deref(), Some("report requested %12"));
        // The pane gets one line that names the format file. The rules stay in the file.
        let format = root.join("report-format.md");
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap();
        assert!(
            keys.contains(&format!("its format is at {}.", format.display())),
            "{keys}"
        );
        assert!(!keys.contains("Recommended action"), "{keys}");
        let rules = fs::read_to_string(&format).unwrap();
        assert!(
            rules.contains(ENVOY_STATUS_CONTRACT) && rules.ends_with(REPORT_STEP),
            "{rules}"
        );
        return;
    }
    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "launched_reply_without_status_line_offers_report_request",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}
#[cfg(unix)]
#[test]
fn a_report_without_a_status_line_asks_its_session_once() {
    if let Some(root) = child_root("a_report_without_a_status_line_asks_its_session_once") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        fs::write(root.join("tmux-keys.log"), b" ").unwrap();
        fs::create_dir_all(root.join("tmux-screens")).unwrap();
        fs::write(root.join("tmux-screens/0"), "──────\n  ←←  \n──────\n").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_text_line(
                "assistant-report",
                "All done. Listing live.",
            )],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut finding = finding_card(&root);
        finding.title = "The delivery team has an unexpected CI grant".to_owned();
        db.insert_card(&finding).unwrap();
        db.swipe(&Swipe {
            card: finding.id.clone(),
            action: "done".to_owned(),
            option: Some(0),
            text: None,
            note: None,
            until_ms: None,
            reason: Some("launched %12".to_owned()),
            at_ms: events::now_ms(),
        })
        .unwrap();
        let mut tracker = Tracker::default();
        tracker.tick(&db);
        let card = db.card("done:%12:assistant-report").unwrap().unwrap().0;
        assert_eq!(
            card.status,
            Some(events::CardStatus::NoFinalReport),
            "a reply with no status line is not a final report: {card:?}"
        );
        let asks = || {
            fs::read_to_string(root.join("tmux-keys.log"))
                .unwrap()
                .matches("needs a final report")
                .count()
        };
        assert_eq!(asks(), 0, "the card alone asks nothing");
        tracker.chase_missing_reports(&db, &Launch::default());
        assert_eq!(asks(), 1, "the session is asked for the report it owes");
        assert!(
            db.card(&card.id).unwrap().unwrap().1.is_none(),
            "the card stays queued for the answer"
        );
        tracker.chase_missing_reports(&db, &Launch::default());
        assert_eq!(asks(), 1, "a session is asked once");
        return;
    }
    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "a_report_without_a_status_line_asks_its_session_once",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

// Regression: on 2026-11-16 a session Nick started by hand reported its work and then answered
// the questions he typed. Triage typed the whole report request into the pane after four of
// those answers. A session that has reported owes nothing more for a message the user types.
#[cfg(unix)]
#[test]
fn a_typed_question_after_the_report_is_not_asked_for_another() {
    if let Some(root) = child_root("a_typed_question_after_the_report_is_not_asked_for_another") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        fs::write(root.join("tmux-keys.log"), b" ").unwrap();
        fs::create_dir_all(root.join("tmux-screens")).unwrap();
        fs::write(root.join("tmux-screens/0"), "──────\n  ←←  \n──────\n").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_line("u1", "set up the tui"),
                assistant_text_line(
                    "assistant-report",
                    "ENVOY_STATUS: complete\nR: The TUI runs.\nRemaining: none\nRecommended action: none",
                ),
                user_line("u2", "how use it"),
                assistant_text_line("assistant-answer", "Run it from the repo root."),
            ],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        tracker.tick(&db);
        let card = db.card("done:%12:assistant-answer").unwrap().unwrap().0;
        assert_eq!(card.status, Some(events::CardStatus::Reply), "{card:?}");
        assert!(
            card.report_due,
            "the user can still ask for a report by hand: {card:?}"
        );
        tracker.chase_missing_reports(&db, &Launch::default());
        assert_eq!(
            fs::read_to_string(root.join("tmux-keys.log")).unwrap(),
            " ",
            "triage types nothing into the pane"
        );
        return;
    }
    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "a_typed_question_after_the_report_is_not_asked_for_another",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn unlaunched_reply_also_offers_report_request() {
    if let Some(root) = child_root("unlaunched_reply_also_offers_report_request") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_text_line("assistant-report", "A plain reply.")],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        Tracker::default().tick(&db);
        let card = db.card("done:%12:assistant-report").unwrap().unwrap().0;
        assert!(card.report_due);
        return;
    }
    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "unlaunched_reply_also_offers_report_request",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}
#[cfg(unix)]
#[test]
fn error_reply_does_not_offer_report_request() {
    if let Some(root) = child_root("error_reply_does_not_offer_report_request") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_entry(
                "assistant-error",
                "error",
                None,
                Some("provider failed"),
            )],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let finding = finding_card(&root);
        db.insert_card(&finding).unwrap();
        db.swipe(&Swipe {
            card: finding.id.clone(),
            action: "done".to_owned(),
            option: Some(0),
            text: None,
            note: None,
            until_ms: None,
            reason: Some("launched %12".to_owned()),
            at_ms: events::now_ms(),
        })
        .unwrap();
        Tracker::default().tick(&db);
        assert!(
            !db.card("done:%12:assistant-error")
                .unwrap()
                .unwrap()
                .0
                .report_due
        );
        return;
    }
    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "error_reply_does_not_offer_report_request",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn waiting_pane_without_status_line_queues_an_info_card() {
    if let Some(root) = child_root("waiting_pane_without_status_line_queues_an_info_card") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        let reply = serde_json::json!({
            "type": "message",
            "id": "assistant-report",
            "message": {
                "role": "assistant",
                "stopReason": "stop",
                "content": [{"type": "text", "text": "All done. Listing live.\n\nDetails."}]
            }
        })
        .to_string();
        write_transcript(&root, "/dev/pts/12", &transcript, &[reply]);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let first = tracker.tick(&db).written;
        let queue = db.queue(events::now_ms()).unwrap();
        let card = queue
            .iter()
            .find(|card| card.id == "done:%12:assistant-report");
        let second = tracker.tick(&db).written;
        let still_one = db
            .queue(events::now_ms())
            .unwrap()
            .iter()
            .filter(|card| card.id == "done:%12:assistant-report")
            .count();
        assert!(
            first == 1
                && second == 0
                && still_one == 1
                && card.is_some_and(|card| {
                    card.title == "All done. Listing live."
                        && card.body.as_deref() == Some("All done. Listing live.\n\nDetails.")
                        && card.level.as_deref() == Some("info")
                        && card
                            .options
                            .iter()
                            .any(|option| option.label == "Acknowledge")
                }),
            "queue: {queue:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "waiting_pane_without_status_line_queues_an_info_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

fn assistant_entry(id: &str, stop: &str, text: Option<&str>, error: Option<&str>) -> String {
    let content = text
        .map(|text| vec![serde_json::json!({"type": "text", "text": text})])
        .unwrap_or_default();
    let mut message =
        serde_json::json!({"role": "assistant", "stopReason": stop, "content": content});
    if let Some(error) = error {
        message["errorMessage"] = error.into();
    }
    serde_json::json!({"type": "message", "id": id, "message": message}).to_string()
}

fn user_line(id: &str, text: &str) -> String {
    serde_json::json!({
        "type": "message",
        "id": id,
        "message": {"role": "user", "content": [{"type": "text", "text": text}]}
    })
    .to_string()
}

fn swipe_reason(db: &Db, id: &str) -> Option<String> {
    db.card(id)
        .unwrap()
        .and_then(|(_, swipe)| swipe)
        .and_then(|swipe| swipe.reason)
}

#[cfg(unix)]
#[test]
fn vanished_pane_closes_its_info_card() {
    if let Some(root) = child_root("vanished_pane_closes_its_info_card") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_line("u1", "Ship it."),
                assistant_entry(
                    "a1",
                    "stop",
                    Some("ENVOY_STATUS: complete\n\nShipped."),
                    None,
                ),
            ],
        );
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        fs::write(root.join("tmux-second-pane"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        tracker.tick(&db);
        fs::write(root.join("tmux-pane-12-gone"), b"").unwrap();
        tracker.tick(&db);
        let queue = db.queue(events::now_ms()).unwrap();
        let reason = swipe_reason(&db, "done:%12:a1");
        assert!(
            queue.is_empty() && reason.as_deref() == Some("pane exited"),
            "queue: {queue:?} reason: {reason:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "vanished_pane_closes_its_info_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn tmux_server_gone_keeps_a_lone_pane_info_card() {
    if let Some(root) = child_root("tmux_server_gone_keeps_a_lone_pane_info_card") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_line("u1", "Ship it."),
                assistant_entry(
                    "a1",
                    "stop",
                    Some("ENVOY_STATUS: complete\n\nShipped."),
                    None,
                ),
            ],
        );
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        tracker.tick(&db);
        fs::write(root.join("tmux-missing-pane"), b"").unwrap();
        tracker.tick(&db);
        let queue = done_cards(&db);
        let swipe = db.card("done:%12:a1").unwrap().and_then(|(_, swipe)| swipe);
        assert!(
            queue
                .iter()
                .map(|card| card.id.as_str())
                .eq(["done:%12:a1"])
                && swipe.is_none(),
            "queue: {queue:?} swipe: {swipe:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "tmux_server_gone_keeps_a_lone_pane_info_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn mass_vanish_keeps_info_cards() {
    if let Some(root) = child_root("mass_vanish_keeps_info_cards") {
        write_transcript(
            &root,
            "/dev/pts/12",
            &root.join("transcript.jsonl"),
            &[assistant_text_line("a1", "Pane twelve is done.")],
        );
        write_transcript(
            &root,
            "/dev/pts/9013",
            &root.join("transcript-13.jsonl"),
            &[assistant_text_line("a2", "Pane thirteen is done.")],
        );
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        fs::write(root.join("tmux-second-pane"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        tracker.tick(&db);
        fs::write(root.join("tmux-missing-pane"), b"").unwrap();
        tracker.tick(&db);
        let queue = db.queue(events::now_ms()).unwrap();
        let ids = queue
            .iter()
            .map(|card| card.id.as_str())
            .collect::<Vec<_>>();
        let swipes = [
            swipe_reason(&db, "done:%12:a1"),
            swipe_reason(&db, "done:%13:a2"),
        ];
        assert!(
            ids.len() == 2
                && ids.contains(&"done:%12:a1")
                && ids.contains(&"done:%13:a2")
                && swipes.iter().all(Option::is_none),
            "queue: {ids:?} swipes: {swipes:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "mass_vanish_keeps_info_cards",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn vanished_pane_queues_a_final_reply_it_never_saw_waiting() {
    if let Some(root) = child_root("vanished_pane_queues_a_final_reply_it_never_saw_waiting") {
        let transcript = root.join("transcript.jsonl");
        let prompt = user_line("u1", "Check the rows.");
        let narration = assistant_entry("t1", "toolUse", Some("Checking."), None);
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[prompt.clone(), narration.clone()],
        );
        fs::write(root.join("tmux-working"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        tracker.tick(&db);
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                prompt,
                narration,
                assistant_entry("a2", "stop", Some("All done."), None),
            ],
        );
        fs::write(root.join("tmux-missing-pane"), b"").unwrap();
        tracker.tick(&db);
        let repeat = tracker.tick(&db).written;
        let queue = db.queue(events::now_ms()).unwrap();
        assert!(
            repeat == 0
                && queue.len() == 1
                && queue[0].id == "done:%12:a2"
                && queue[0].title == "All done."
                && queue[0].refs == [transcript.display().to_string()],
            "queue: {queue:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "vanished_pane_queues_a_final_reply_it_never_saw_waiting",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn vanished_pane_that_died_mid_turn_raises_one_warning_card() {
    if let Some(root) = child_root("vanished_pane_that_died_mid_turn_raises_one_warning_card") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_line("u1", "Dump the rows."),
                assistant_entry(
                    "t1",
                    "toolUse",
                    Some("Dumping rows now.\n\nRecommended action: Restore the session."),
                    None,
                ),
            ],
        );
        fs::write(root.join("tmux-working"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        tracker.tick(&db);
        fs::write(root.join("tmux-missing-pane"), b"").unwrap();
        tracker.tick(&db);
        let repeat = tracker.tick(&db).written;
        let queue = db.queue(events::now_ms()).unwrap();
        assert!(
            repeat == 0
                && queue.len() == 1
                && queue[0].id == "exited:%12:t1"
                && queue[0].title == "Ended mid-turn: Dumping rows now."
                && queue[0].level.as_deref() == Some("warn")
                && queue[0].body.as_deref() == Some("Dumping rows now.")
                && queue[0].star.action == "Restore the session."
                && queue[0].refs == [transcript.display().to_string()],
            "queue: {queue:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "vanished_pane_that_died_mid_turn_raises_one_warning_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn vanished_dispatched_pane_without_report_replaces_its_reply_card() {
    if let Some(root) =
        child_root("vanished_dispatched_pane_without_report_replaces_its_reply_card")
    {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_brief_line(),
                assistant_text_line("a1", "Weekly audit is live, details follow."),
            ],
        );
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        tracker.tick(&db);
        fs::write(root.join("tmux-missing-pane"), b"").unwrap();
        tracker.tick(&db);
        let repeat = tracker.tick(&db).written;
        let queue = db.queue(events::now_ms()).unwrap();
        let replaced = swipe_reason(&db, "done:%12:a1");
        assert!(
            repeat == 0
                && queue.len() == 1
                && queue[0].id == "exited:%12:a1"
                && queue[0].title == "Unreported: Weekly audit is live, details follow."
                && queue[0].level.as_deref() == Some("warn")
                && replaced.as_deref() == Some("superseded"),
            "queue: {queue:?} replaced: {replaced:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "vanished_dispatched_pane_without_report_replaces_its_reply_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn pane_closed_from_its_card_is_not_audited() {
    if let Some(root) = child_root("pane_closed_from_its_card_is_not_audited") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_brief_line(),
                assistant_text_line("a1", "Weekly audit is live, details follow."),
            ],
        );
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        tracker.tick(&db);
        let (card, _) = db.card("done:%12:a1").unwrap().unwrap();
        let closed = close(&db, &card, None, &Launch::default());
        fs::write(root.join("tmux-missing-pane"), b"").unwrap();
        tracker.tick(&db);
        let queue = db.queue(events::now_ms()).unwrap();
        let exited = db.card("exited:%12:a1").unwrap();
        assert!(
            closed.is_ok() && queue.is_empty() && exited.is_none(),
            "closed: {closed:?} queue: {queue:?} exited: {exited:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "pane_closed_from_its_card_is_not_audited",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn info_cards_supersede_by_transcript_not_pane_id() {
    if let Some(root) = child_root("info_cards_supersede_by_transcript_not_pane_id") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_line("u1", "Go."),
                assistant_entry("a1", "stop", Some("Finished."), None),
            ],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut other_session = info_card("done:%12:old", "%12");
        other_session.refs = vec!["/elsewhere/other.jsonl".to_owned()];
        let mut same_session = info_card("done:%7:a0", "%7");
        same_session.refs = vec![transcript.display().to_string()];
        db.insert_card(&other_session).unwrap();
        db.insert_card(&same_session).unwrap();
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let mut tracker = Tracker::default();
        tracker.tick(&db);
        let queue = done_cards(&db);
        let mut ids = queue
            .iter()
            .map(|card| card.id.as_str())
            .collect::<Vec<_>>();
        ids.sort_unstable();
        let replaced = swipe_reason(&db, "done:%7:a0");
        assert!(
            ids == ["done:%12:a1", "done:%12:old"] && replaced.as_deref() == Some("superseded"),
            "queue: {ids:?} replaced: {replaced:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "info_cards_supersede_by_transcript_not_pane_id",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

fn done_cards(db: &Db) -> Vec<Card> {
    db.queue(events::now_ms())
        .unwrap()
        .into_iter()
        .filter(|card| card.id.starts_with("done:"))
        .collect()
}

#[cfg(unix)]
#[test]
fn interrupted_turn_queues_no_info_card() {
    if let Some(root) = child_root("interrupted_turn_queues_no_info_card") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                assistant_entry("t1", "toolUse", Some("Dumping rows now."), None),
                assistant_entry("a2", "aborted", None, Some("Interrupted by user")),
            ],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let written = tracker.tick(&db).written + tracker.tick(&db).written;
        let queue = done_cards(&db);
        assert!(
            written == 0
                && queue.is_empty()
                && tracker.states.get("%12") == Some(&PaneState::Waiting),
            "queue: {queue:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "interrupted_turn_queues_no_info_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn info_card_waits_for_final_reply_on_disk() {
    if let Some(root) = child_root("info_card_waits_for_final_reply_on_disk") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        let narration = assistant_entry("t1", "toolUse", Some("Dumping rows now."), None);
        write_transcript(&root, "/dev/pts/12", &transcript, &[narration.clone()]);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let mid_turn = tracker.tick(&db).written;
        let mid_turn_queue = done_cards(&db);
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                narration,
                assistant_entry("a2", "stop", Some("All done."), None),
            ],
        );
        let stopped = tracker.tick(&db).written;
        let queue = done_cards(&db);
        assert!(
            mid_turn == 0
                && mid_turn_queue.is_empty()
                && stopped == 1
                && queue.len() == 1
                && queue[0].id == "done:%12:a2"
                && queue[0].title == "All done.",
            "queue: {queue:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "info_card_waits_for_final_reply_on_disk",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn background_wait_defers_info_card() {
    if let Some(root) = child_root("background_wait_defers_info_card") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let screens = root.join("tmux-screens");
        fs::create_dir_all(&screens).unwrap();
        fs::write(
            screens.join("0"),
            include_str!("../../tests/fixtures/async_wait.txt"),
        )
        .unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_entry("a1", "stop", Some("started"), None)],
        );
        let append = |line: String| {
            let mut lines = fs::read_to_string(&transcript).unwrap();
            lines.push_str(&line);
            lines.push('\n');
            fs::write(&transcript, lines).unwrap();
        };
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        assert_eq!(tracker.tick(&db).written, 0, "wait row shown");
        // omp drops the row as the job finishes, before the job's result reaches the transcript.
        fs::remove_file(screens.join("0")).unwrap();
        assert_eq!(
            tracker.tick(&db).written,
            0,
            "row gone, transcript unchanged"
        );
        append(
            serde_json::json!({
                "type": "custom_message",
                "id": "c1",
                "customType": "async-result",
                "content": "bg_1 finished"
            })
            .to_string(),
        );
        assert_eq!(tracker.tick(&db).written, 0, "job result delivered");
        append(assistant_entry(
            "a2",
            "stop",
            Some("Background job finished."),
            None,
        ));
        assert_eq!(tracker.tick(&db).written, 1, "closing reply");
        assert_eq!(
            done_cards(&db)
                .iter()
                .map(|card| card.id.as_str())
                .collect::<Vec<_>>(),
            ["done:%12:a2"]
        );
        assert!(db.card("done:%12:a1").unwrap().is_none());
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "background_wait_defers_info_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn error_stop_queues_error_card() {
    if let Some(root) = child_root("error_stop_queues_error_card") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        let message = "The server had an error while processing your request.";
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                assistant_entry("t1", "toolUse", Some("Dumping rows now."), None),
                assistant_entry("e2", "error", None, Some(message)),
            ],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let written = tracker.tick(&db).written;
        let queue = done_cards(&db);
        assert!(
            written == 1
                && queue.len() == 1
                && queue[0].id == "done:%12:e2"
                && queue[0].title == format!("Stopped with error: {message}")
                && queue[0].body.as_deref() == Some(message)
                && queue[0].level.as_deref() == Some("error"),
            "queue: {queue:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "error_stop_queues_error_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn report_survives_background_wake() {
    if let Some(root) = child_root("report_survives_background_wake") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        let user = serde_json::json!({
            "type": "message",
            "id": "u1",
            "message": {"role": "user", "content": [{"type": "text", "text": "Ship it."}]}
        })
        .to_string();
        let wake = serde_json::json!({
            "type": "custom_message",
            "id": "c1",
            "customType": "async-result",
            "content": "bg_1 finished"
        })
        .to_string();
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user,
                assistant_entry(
                    "a1",
                    "stop",
                    Some(
                        "ENVOY_STATUS: complete\n\nShipped.\n\nRecommended action: Publish the release.",
                    ),
                    None,
                ),
                wake,
                assistant_entry(
                    "a2",
                    "stop",
                    Some("Background job finished.\n\nRecommended action: Restart the worker."),
                    None,
                ),
            ],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let written = tracker.tick(&db).written;
        let queue = done_cards(&db);
        assert!(
            written == 1 && queue.len() == 1 && queue[0].id == "done:%12:a2",
            "queue: {queue:?}"
        );
        assert_eq!(queue[0].title, "Agent done: Shipped.");
        assert_eq!(
            queue[0].body.as_deref(),
            Some("Shipped.\n\n---\n\nBackground job finished.")
        );
        assert_eq!(
            queue[0].star.action,
            "Publish the release.\n\nRestart the worker."
        );
        assert_eq!(queue[0].level.as_deref(), Some("warn"));
        assert_eq!(queue[0].status, Some(events::CardStatus::StepOpen));
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "report_survives_background_wake",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn wake_pending_defers_info_card() {
    if let Some(root) = child_root("wake_pending_defers_info_card") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        let user = serde_json::json!({
            "type": "message",
            "id": "u1",
            "message": {"role": "user", "content": [{"type": "text", "text": "Ship it."}]}
        })
        .to_string();
        let wake = serde_json::json!({
            "type": "custom_message",
            "id": "c1",
            "customType": "async-result",
            "content": "bg_5 finished"
        })
        .to_string();
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user,
                assistant_entry("a1", "stop", Some("Ending turn to await bg_5."), None),
                wake,
            ],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let written = tracker.tick(&db).written;
        let queue = done_cards(&db);
        assert!(
            written == 0 && queue.is_empty(),
            "first tick: written {written}, queue: {queue:?}"
        );
        let mut lines = fs::read_to_string(&transcript).unwrap();
        lines.push_str(&assistant_entry(
            "a2",
            "stop",
            Some("Background job finished."),
            None,
        ));
        lines.push('\n');
        fs::write(&transcript, lines).unwrap();
        let written = tracker.tick(&db).written;
        let queue = done_cards(&db);
        assert!(
            written == 1
                && queue.len() == 1
                && queue[0].id == "done:%12:a2"
                && queue[0].title == "Background job finished."
                && queue[0].body.as_deref() == Some("Background job finished.")
                && queue[0].level.as_deref() == Some("info"),
            "second tick: queue: {queue:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "wake_pending_defers_info_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}
#[cfg(unix)]
#[test]
fn live_service_holds_reply_card() {
    if let Some(root) = child_root("live_service_holds_reply_card") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let session = "01a1b6cd-0000-7000-8000-000000000001";
        let transcript = root.join(format!("2026-11-07T16-18-24-308Z_{session}.jsonl"));
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_line("u1", "Retry the build."),
                assistant_entry(
                    "a1",
                    "stop",
                    Some("Build still running; the service reports when it finishes."),
                    None,
                ),
            ],
        );
        let service = root.join(".omp/run/daemons/0000000000000000/daemons/build");
        fs::create_dir_all(&service).unwrap();
        fs::write(service.join("spec.json"), r#"{"name":"build"}"#).unwrap();
        let meta = |state: &str, exited_at: Option<u64>, pending: bool| {
            let mut daemon = serde_json::json!({"name":"build","state":state,"owner":session,"pid":if state == "running" { serde_json::json!(std::process::id()) } else { serde_json::Value::Null },"startedAt":events::now_ms()});
            if let Some(exited_at) = exited_at {
                daemon["exitedAt"] = exited_at.into();
            }
            serde_json::json!({"daemon":daemon,"completionEvents":true,"pendingCompletions":if pending { serde_json::json!([{"name":"build"}]) } else { serde_json::json!([]) }}).to_string()
        };
        fs::write(service.join("meta.json"), meta("running", None, false)).unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        assert_eq!(tracker.tick(&db).written, 0);
        assert!(done_cards(&db).is_empty());

        fs::write(
            service.join("meta.json"),
            meta("exited", Some(events::now_ms() as u64), true),
        )
        .unwrap();
        assert_eq!(tracker.tick(&db).written, 0);
        assert!(done_cards(&db).is_empty());

        let mut lines = fs::read_to_string(&transcript).unwrap();
        lines.push_str(&serde_json::json!({"type":"custom_message","id":"c1","customType":"launch-completion","content":"Supervised process build exited with exit code 0."}).to_string());
        lines.push('\n');
        fs::write(&transcript, lines).unwrap();
        fs::write(
            service.join("meta.json"),
            meta("exited", Some(events::now_ms() as u64), false),
        )
        .unwrap();
        assert_eq!(tracker.tick(&db).written, 0);
        assert!(done_cards(&db).is_empty());

        let mut lines = fs::read_to_string(&transcript).unwrap();
        lines.push_str(&assistant_entry(
            "a2",
            "stop",
            Some("Build finished green."),
            None,
        ));
        lines.push('\n');
        fs::write(&transcript, lines).unwrap();
        assert_eq!(tracker.tick(&db).written, 1);
        assert_eq!(
            done_cards(&db)
                .iter()
                .map(|card| card.id.as_str())
                .collect::<Vec<_>>(),
            ["done:%12:a2"]
        );
        return;
    }
    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "live_service_holds_reply_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn active_goal_holds_reply_card_until_grace_ends() {
    if let Some(root) = child_root("active_goal_holds_reply_card_until_grace_ends") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(&root, "/dev/pts/12", &transcript, &[
            serde_json::json!({"type":"mode_change","id":"m1","mode":"goal","data":{"goal":{"id":"g1","status":"active"}}}).to_string(),
            user_line("u1", "Retry the gate."),
            assistant_entry("a1", "stop", Some("Gate attempt 1 still in flight."), None),
        ]);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        assert_eq!(tracker.tick(&db).written, 0);
        assert!(done_cards(&db).is_empty());
        let old = std::time::SystemTime::now()
            .checked_sub(Duration::from_secs(60))
            .unwrap();
        fs::File::options()
            .write(true)
            .open(&transcript)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert_eq!(tracker.tick(&db).written, 1);
        assert_eq!(
            done_cards(&db)
                .iter()
                .map(|card| card.id.as_str())
                .collect::<Vec<_>>(),
            ["done:%12:a1"]
        );
        assert!(!done_cards(&db)[0].report_due);
        return;
    }
    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "active_goal_holds_reply_card_until_grace_ends",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn final_report_cards_despite_pending_turn() {
    if let Some(root) = child_root("final_report_cards_despite_pending_turn") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let session = "01a1b6cd-0000-7000-8000-000000000001";
        let transcript = root.join(format!("2026-11-07T16-18-24-308Z_{session}.jsonl"));
        let service = root.join(".omp/run/daemons/0000000000000000/daemons/build");
        fs::create_dir_all(&service).unwrap();
        fs::write(service.join("spec.json"), r#"{"name":"build"}"#).unwrap();
        fs::write(service.join("meta.json"), serde_json::json!({"daemon":{"name":"build","state":"running","owner":session,"pid":std::process::id(),"startedAt":events::now_ms()},"completionEvents":true,"pendingCompletions":[]}).to_string()).unwrap();
        write_transcript(&root, "/dev/pts/12", &transcript, &[
            serde_json::json!({"type":"mode_change","id":"m1","mode":"goal","data":{"goal":{"id":"g1","status":"active"}}}).to_string(),
            user_line("u1", "Ship it."),
            assistant_entry("a1", "stop", Some("ENVOY_STATUS: complete\n\nShipped; watcher still running."), None),
        ]);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        assert_eq!(tracker.tick(&db).written, 1);
        let queue = done_cards(&db);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].id, "done:%12:a1");
        assert_eq!(queue[0].title, "Done: Shipped; watcher still running.");
        return;
    }
    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "final_report_cards_despite_pending_turn",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn torn_wait_row_holds_card() {
    if let Some(root) = child_root("torn_wait_row_holds_card") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let screens = root.join("tmux-capture-seq");
        fs::create_dir_all(&screens).unwrap();
        fs::write(screens.join("0"), "  ⎋ Waiting fo\n\n───\n\n───\n status\n").unwrap();
        fs::write(
            screens.join("rest"),
            include_str!("../../tests/fixtures/async_wait.txt"),
        )
        .unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_entry(
                "a1",
                "stop",
                Some("Ending turn to await bg_5."),
                None,
            )],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        assert_eq!(tracker.tick(&db).written, 0);
        assert!(done_cards(&db).is_empty());
        fs::write(screens.join("rest"), "───\n\n───\n status\n").unwrap();
        assert_eq!(
            tracker.tick(&db).written,
            0,
            "row gone, transcript unchanged"
        );
        assert!(done_cards(&db).is_empty());
        // A run that settles without a wake reports after the grace expires.
        tracker.paused_info.get_mut("%12").unwrap().2 =
            Instant::now().checked_sub(WAIT_ROW_GRACE).unwrap();
        assert_eq!(tracker.tick(&db).written, 1);
        assert_eq!(
            done_cards(&db)
                .iter()
                .map(|card| card.id.as_str())
                .collect::<Vec<_>>(),
            ["done:%12:a1"]
        );
        return;
    }
    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "torn_wait_row_holds_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn invalid_status_word_still_queues_a_card() {
    if let Some(root) = child_root("invalid_status_word_still_queues_a_card") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        let reply = serde_json::json!({
            "type": "message",
            "id": "assistant-report",
            "message": {
                "role": "assistant",
                "stopReason": "stop",
                "content": [{"type": "text", "text": "**ENVOY_STATUS: done**\n\nWhat shipped"}]
            }
        })
        .to_string();
        write_transcript(&root, "/dev/pts/12", &transcript, &[reply]);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let written = tracker.tick(&db).written;
        let card = db
            .queue(events::now_ms())
            .unwrap()
            .into_iter()
            .find(|card| card.id == "done:%12:assistant-report");
        assert!(
            written == 1
                && card
                    .as_ref()
                    .is_some_and(|card| card.title == "**ENVOY_STATUS: done**"
                        && card.level.as_deref() == Some("info")),
            "queue: {card:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "invalid_status_word_still_queues_a_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn plain_reply_supersedes_older_queued_info_card() {
    if let Some(root) = child_root("plain_reply_supersedes_older_queued_info_card") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        let reply = serde_json::json!({
            "type": "message",
            "id": "assistant-report",
            "message": {
                "role": "assistant",
                "stopReason": "stop",
                "content": [{"type": "text", "text": "All done. Listing live.\n\nDetails."}]
            }
        })
        .to_string();
        write_transcript(&root, "/dev/pts/12", &transcript, &[reply]);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let older = info_card("done:%12:older", "%12");
        db.insert_card(&older).unwrap();
        let mut tracker = Tracker::default();
        let written = tracker.tick(&db).written;
        let reason = current_swipe(&db, &older.id).reason;
        let queued = db
            .queue(events::now_ms())
            .unwrap()
            .iter()
            .filter(|card| card.id == "done:%12:assistant-report")
            .count();
        assert!(written == 2 && queued == 1 && reason.as_deref() == Some("superseded"));
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "plain_reply_supersedes_older_queued_info_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn manual_resume_closes_queued_report_cards() {
    if let Some(root) = child_root("manual_resume_closes_queued_report_cards") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_line("u1", "Ship it."),
                assistant_entry(
                    "a1",
                    "stop",
                    Some("ENVOY_STATUS: complete\n\nShipped."),
                    None,
                ),
            ],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let written = tracker.tick(&db).written;
        let queue = done_cards(&db);
        assert!(
            written == 1 && queue.len() == 1 && queue[0].id == "done:%12:a1",
            "first tick: written {written}, queue {queue:?}"
        );

        fs::remove_file(root.join("tmux-waiting")).unwrap();
        fs::write(root.join("tmux-working"), b"").unwrap();
        let written = tracker.tick(&db).written;
        let swipe = current_swipe(&db, "done:%12:a1");
        let queue = done_cards(&db);
        assert!(
            written == 1
                && queue.is_empty()
                && swipe.action == "done"
                && swipe.reason.as_deref() == Some("resumed in pane"),
            "second tick: written {written}, queue {queue:?}, swipe {swipe:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "manual_resume_closes_queued_report_cards",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn manual_resume_through_a_question_closes_report_cards() {
    if let Some(root) = child_root("manual_resume_through_a_question_closes_report_cards") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_line("u1", "Ship it."),
                assistant_entry(
                    "a1",
                    "stop",
                    Some("ENVOY_STATUS: complete\n\nShipped."),
                    None,
                ),
            ],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        assert_eq!(tracker.tick(&db).written, 1);

        fs::remove_file(root.join("tmux-waiting")).unwrap();
        let mut lines = fs::read_to_string(&transcript).unwrap();
        lines.push_str(&format!("{}\n", ask_call("call-2", &["Red", "Blue"])));
        fs::write(&transcript, lines).unwrap();
        let written = tracker.tick(&db).written;
        let report_swipe = current_swipe(&db, "done:%12:a1");
        let queue = db.queue(events::now_ms()).unwrap();
        assert!(
            written == 2
                && report_swipe.reason.as_deref() == Some("resumed in pane")
                && queue.iter().any(|card| card.id == "ask:%12:call-2"),
            "second tick: written {written}, queue {queue:?}, report swipe {report_swipe:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "manual_resume_through_a_question_closes_report_cards",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn resume_between_polls_supersedes_report_card() {
    if let Some(root) = child_root("resume_between_polls_supersedes_report_card") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_line("u1", "Ship it."),
                assistant_entry(
                    "a1",
                    "stop",
                    Some("ENVOY_STATUS: complete\n\nShipped."),
                    None,
                ),
            ],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        assert_eq!(tracker.tick(&db).written, 1);

        let mut lines = fs::read_to_string(&transcript).unwrap();
        lines.push_str(&format!(
            "{}\n{}\n",
            user_line("u2", "Continue."),
            assistant_entry("a2", "stop", Some("All settled."), None)
        ));
        fs::write(&transcript, lines).unwrap();
        let written = tracker.tick(&db).written;
        let old_swipe = current_swipe(&db, "done:%12:a1");
        let queue = done_cards(&db);
        assert!(
            written == 2
                && old_swipe.reason.as_deref() == Some("superseded")
                && queue.len() == 1
                && queue[0].id == "done:%12:a2",
            "second tick: written {written}, queue {queue:?}, old swipe {old_swipe:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "resume_between_polls_supersedes_report_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn resume_keeps_cards_of_dead_pane_ids_and_other_panes() {
    if let Some(root) = child_root("resume_keeps_cards_of_dead_pane_ids_and_other_panes") {
        fs::write(root.join("tmux-working"), b"").unwrap();
        fs::write(root.join("tmux-second-pane"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let current = info_card("done:%12:a1", "%12");
        let dead = info_card("done:%3:old", "%3");
        let other = info_card("done:%13:other", "%13");
        db.insert_card(&current).unwrap();
        db.insert_card(&dead).unwrap();
        db.insert_card(&other).unwrap();
        let mut tracker = Tracker::default();
        tracker.states.insert("%12".to_owned(), PaneState::Waiting);

        let written = tracker.tick(&db).written;
        let current_swipe = current_swipe(&db, &current.id);
        let cards = db.queue(events::now_ms()).unwrap();
        assert!(
            written == 1
                && current_swipe.reason.as_deref() == Some("resumed in pane")
                && cards.iter().any(|card| card.id == dead.id)
                && cards.iter().any(|card| card.id == other.id),
            "written {written}, queue {cards:?}, current swipe {current_swipe:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "resume_keeps_cards_of_dead_pane_ids_and_other_panes",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}
#[test]
fn failed_ask_parse_retries_after_same_length_transcript_recovery() {
    if let Some(root) = child_root("failed_ask_parse_retries_after_same_length_transcript_recovery")
    {
        let transcript = root.join("transcript.jsonl");
        let valid = ask_call("recovered-call", &["Red", "Blue"]);
        fs::create_dir(&transcript).unwrap();
        map_transcript(&root, "/dev/pts/12", &transcript);
        ensure_directory_length(&transcript, valid.len() + 1);
        let pane = pane(&root, "%12", "/dev/pts/12", "π ! asking");
        let mut tracker = Tracker::default();

        tracker.refresh_ask_cache(&pane);
        assert!(!tracker.pending_ask_cache.contains_key(&pane.id));
        let failed_length = fs::metadata(&transcript).unwrap().len();
        replace_directory_with_line(&transcript, &valid, failed_length);
        assert_eq!(fs::metadata(&transcript).unwrap().len(), failed_length);
        tracker.refresh_ask_cache(&pane);
        let recovered = tracker
            .pending_ask_cache
            .get(&pane.id)
            .and_then(|cached| cached.call.as_ref())
            .map(|call| call.tool_call_id.as_str());
        assert_eq!(recovered, Some("recovered-call"));
        assert_eq!(tracker.pending_ask_reads, 2);
        return;
    }

    let scratch = Scratch::new();
    run_child(
        "failed_ask_parse_retries_after_same_length_transcript_recovery",
        scratch.path(),
        Some(scratch.path()),
        None,
    );
}

#[cfg(unix)]
#[test]
fn restored_ask_retries_after_transcript_read_failure() {
    if let Some(root) = child_root("restored_ask_retries_after_transcript_read_failure") {
        let transcript = root.join("transcript.jsonl");
        let result = tool_result("restored-call", "Red");
        fs::create_dir(&transcript).unwrap();
        map_transcript(&root, "/dev/pts/12", &transcript);
        ensure_directory_length(&transcript, result.len() + 1);
        let db = Db::open(&root.join("triage.db")).unwrap();
        let ask = ask_card("%12", "restored-call");
        db.insert_card(&ask).unwrap();
        let mut tracker = Tracker::from_db(&db).unwrap();

        let first_poll = tracker.tick(&db).written;
        let remained_queued = db.card(&ask.id).unwrap().unwrap().1.is_none();
        let length = fs::metadata(&transcript).unwrap().len();
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        replace_directory_with_line(&transcript, &result, length);
        let recovery_poll = tracker.tick(&db).written;
        let swipe = db.card(&ask.id).unwrap().unwrap().1;
        let restored_ask_completed = first_poll == 0
            && remained_queued
            && recovery_poll == 1
            && swipe.as_ref().is_some_and(|swipe| {
                swipe.reason.as_deref() == Some("answered in pane") && swipe.option == Some(0)
            });
        assert!(restored_ask_completed);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "restored_ask_retries_after_transcript_read_failure",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn concurrent_ask_answers_send_one_key_sequence() {
    if let Some(root) = child_root("concurrent_ask_answers_send_one_key_sequence") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[ask_call("active-call", &["Red", "Blue"])],
        );
        fs::write(root.join("tmux-block-capture"), b"").unwrap();
        let db = Arc::new(Db::open(&root.join("triage.db")).unwrap());
        let card = ask_card("%12", "active-call");
        db.insert_card(&card).unwrap();
        // The pane lock is the outer lock now: the second answer queues on it, not on the card lock.
        let lock = pane_lock(&db, "%12");
        let baseline = Arc::strong_count(&lock);
        let (sender, receiver) = mpsc::channel();

        let first_db = Arc::clone(&db);
        let first_card = card.clone();
        let first_sender = sender.clone();
        let first = thread::spawn(move || {
            first_sender
                .send((
                    "first",
                    answer(
                        &first_db,
                        &first_card,
                        &answer_req(0, None),
                        &Launch::default(),
                        None,
                    ),
                ))
                .unwrap();
        });
        wait_for_file(&root.join("tmux-capture-entered"));

        let second_db = Arc::clone(&db);
        let second_card = card.clone();
        let second = thread::spawn(move || {
            sender
                .send((
                    "second",
                    answer(
                        &second_db,
                        &second_card,
                        &answer_req(0, None),
                        &Launch::default(),
                        None,
                    ),
                ))
                .unwrap();
        });
        wait_for_lock_waiter(&lock, baseline + 2, &receiver);
        fs::write(root.join("tmux-release-capture"), b"").unwrap();

        let first_result = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        let second_result = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        first.join().unwrap();
        second.join().unwrap();
        let (first_result, second_result) = if first_result.0 == "first" {
            (first_result.1, second_result.1)
        } else {
            (second_result.1, first_result.1)
        };
        let presses = fs::read_to_string(root.join("tmux-keys.log")).unwrap();
        let enter_count = presses
            .lines()
            .filter(|line| line.ends_with(" Enter"))
            .count();
        let competing_answer_rejected =
            second_result.as_ref().err().map(String::as_str) == Some("card is not queued");
        let one_key_sequence = enter_count == 1
            && first_result.is_ok()
            && competing_answer_rejected
            && current_swipe(&db, &card.id).reason.as_deref() == Some("typed");
        assert!(one_key_sequence);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "concurrent_ask_answers_send_one_key_sequence",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn other_answer_uses_full_card_option_count_for_navigation() {
    if let Some(root) = child_root("other_answer_uses_full_card_option_count_for_navigation") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[ask_call("active-call", &["Red", "Blue", "Green"])],
        );
        fs::write(root.join("tmux-other-only"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut card = ask_card("%12", "active-call");
        card.options.push(CardOption {
            label: "Green".to_owned(),
            ..CardOption::default()
        });
        db.insert_card(&card).unwrap();

        let request = AnswerReq {
            text: Some("Violet".to_owned()),
            ..AnswerReq::default()
        };
        answer(&db, &card, &request, &Launch::default(), None).unwrap();
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap();
        let down = keys.lines().filter(|line| line.ends_with(" Down")).count();
        let swipe = current_swipe(&db, &card.id);
        let other_selected_as_free_text = down == 3
            && swipe.action == "done"
            && swipe.option.is_none()
            && swipe.text.as_deref() == Some("Violet");
        assert!(other_selected_as_free_text);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "other_answer_uses_full_card_option_count_for_navigation",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}
#[test]
fn status_only_report_warns_and_preserves_info_ack() {
    if let Some(root) = child_root("status_only_report_warns_and_preserves_info_ack") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[serde_json::json!({
                "type": "message",
                "id": "assistant-entry",
                "message": {
                    "role": "assistant",
                    "stopReason": "stop",
                    "content": [{"type": "text", "text": "ENVOY_STATUS: complete"}]
                }
            })
            .to_string()],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let old = info_card("done:%12:older", "%12");
        db.insert_card(&old).unwrap();
        let ack = answer(
            &db,
            &old,
            &answer_req(0, Some("preserved API note")),
            &Launch::default(),
            None,
        );
        let pane = pane(&root, "%12", "/dev/pts/12", "π > session");
        let mut written = 0;
        let inserted = add_info_card(
            &db,
            &pane,
            std::slice::from_ref(&pane),
            &mut HashMap::new(),
            &mut HashMap::new(),
            &mut HashMap::new(),
            &mut written,
        );
        let old_swipe = current_swipe(&db, &old.id);
        let warning = db.card("done:%12:assistant-entry").unwrap().unwrap();
        let warning_is_present = warning.0.title == "Missing final report"
            && warning.0.body.as_deref() == Some("Status received without a final report.")
            && warning.0.level.as_deref() == Some("warn")
            && warning.0.report_due
            && warning.1.is_none();
        let warning_contract = ack.is_ok()
            && inserted
            && written == 1
            && old_swipe.note.as_deref() == Some("preserved API note")
            && warning_is_present;
        assert!(warning_contract);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "status_only_report_warns_and_preserves_info_ack",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn dispatch_launches_once_and_defers_asks_but_completes_info() {
    if let Some(root) = child_root("dispatch_launches_once_and_defers_asks_but_completes_info") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let info = info_card("done:%12:report", "%12");
        let ask = ask_card("%12", "ask-call");
        db.insert_card(&info).unwrap();
        db.insert_card(&ask).unwrap();
        let info_result = dispatch(
            &db,
            &info,
            Start::Goal,
            Task::Investigate,
            Some("check the journal"),
            &in_session("session"),
            None,
            false,
        );
        let info_swipe = current_swipe(&db, &info.id);
        let repeat = dispatch(
            &db,
            &info,
            Start::Goal,
            Task::Investigate,
            None,
            &in_session("session"),
            None,
            false,
        );
        let ask_result = dispatch(
            &db,
            &ask,
            Start::Goal,
            Task::Investigate,
            None,
            &in_session("session"),
            None,
            false,
        );
        let ask_swipe = current_swipe(&db, &ask.id);
        let brief_dir = root.join("briefs");
        let briefs: Vec<String> = fs::read_dir(&brief_dir)
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect();
        let info_brief = briefs
            .iter()
            .find(|brief| brief.contains("card.info"))
            .unwrap();
        let contract = info_result.is_ok()
            && info_swipe.action == "done"
            && info_swipe.reason.as_deref() == Some("launched %42")
            && info_swipe.text.as_deref() == Some("Investigate")
            && info_swipe.note.as_deref() == Some("check the journal")
            && repeat.is_err()
            && ask_result.is_ok()
            && ask_swipe.action == "later"
            && ask_swipe.reason.as_deref() == Some("investigating %42")
            && ask_swipe
                .until_ms
                .is_some_and(|until| until > events::now_ms())
            && info_brief.contains("# Investigate: ")
            && info_brief.contains("check the journal")
            && info_brief.contains(ENVOY_STATUS_CONTRACT)
            && info_brief.contains(INVESTIGATE_DIRECTION)
            && info_brief.contains("## Action\n")
            && info_brief.contains("`Recommended action:`")
            && new_window_count(&root) == 2;
        assert!(contract);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "dispatch_launches_once_and_defers_asks_but_completes_info",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn dispatch_reuses_waiting_source_pane_instead_of_new_window() {
    if let Some(root) = child_root("dispatch_reuses_waiting_source_pane_instead_of_new_window") {
        fs::write(root.join("tmux-waiting"), "").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let info = info_card("done:%12:report", "%12");
        db.insert_card(&info).unwrap();
        let result = dispatch(
            &db,
            &info,
            Start::Goal,
            Task::Investigate,
            None,
            &in_session("session"),
            None,
            false,
        );
        let swipe = current_swipe(&db, &info.id);
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();
        assert!(
            result.is_ok()
                && swipe.reason.as_deref() == Some("launched %12")
                && keys.contains("Read the brief at ")
                && new_window_count(&root) == 0
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "dispatch_reuses_waiting_source_pane_instead_of_new_window",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

// The next-step buttons ask for a session of their own, so a finished session that still
// waits is left alone instead of being flipped into plan mode.
#[cfg(unix)]
#[test]
fn new_window_dispatch_opens_a_window_instead_of_the_waiting_pane() {
    if let Some(root) = child_root("new_window_dispatch_opens_a_window_instead_of_the_waiting_pane")
    {
        fs::write(root.join("tmux-waiting"), "").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let info = info_card("done:%12:report", "%12");
        db.insert_card(&info).unwrap();
        let result = dispatch(
            &db,
            &info,
            Start::Plan,
            Task::Act,
            None,
            &in_session("session"),
            None,
            true,
        );
        let swipe = current_swipe(&db, &info.id);
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();
        let log = fs::read_to_string(root.join("tmux.log")).unwrap_or_default();
        assert!(
            result.is_ok()
                && swipe.reason.as_deref() == Some("launched %42")
                && keys.is_empty()
                && new_window_count(&root) == 1
                && log.contains("--config ")
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "new_window_dispatch_opens_a_window_instead_of_the_waiting_pane",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

// A pane with an open Plan Review reads as waiting, where a typed brief would run as the
// overlay's keys. The dispatch opens a window instead. The plan card stays deferred because its
// review is still waiting for an answer.
#[cfg(unix)]
#[test]
fn plan_card_dispatch_opens_a_window_and_keeps_the_review_card() {
    if let Some(root) = child_root("plan_card_dispatch_opens_a_window_and_keeps_the_review_card") {
        fs::write(root.join("tmux-waiting"), "").unwrap();
        fs::write(root.join("tmux-plan-review"), "").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let plan = plan_card(&pane(&root, "%12", "/dev/pts/12", "π > session"), 1);
        db.insert_card(&plan).unwrap();
        let result = dispatch(
            &db,
            &plan,
            Start::Goal,
            Task::Investigate,
            None,
            &in_session("session"),
            None,
            false,
        );
        let swipe = current_swipe(&db, &plan.id);
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();
        assert!(
            result.is_ok()
                && keys.is_empty()
                && new_window_count(&root) == 1
                && swipe.action == "later"
                && swipe.reason.as_deref() == Some("investigating %42")
                && swipe.until_ms.is_some_and(|until| until > events::now_ms()),
            "result: {result:?}, keys: {keys:?}, swipe: {swipe:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "plan_card_dispatch_opens_a_window_and_keeps_the_review_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

// A dsh plan starts an omp planner. The planner's pane is tagged with the dsh model and effort
// that run the approved plan, plus whether the daemon approves the plan without review.
#[cfg(unix)]
#[test]
fn dsh_plan_opens_an_omp_planner_tagged_with_the_dsh_choice() {
    if let Some(root) = child_root("dsh_plan_opens_an_omp_planner_tagged_with_the_dsh_choice") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let base = Launch {
            engine: Engine::Dsh,
            model: Some("deepseek-v4-pro".to_owned()),
            thinking: Some("high".to_owned()),
            session: Some("session".to_owned()),
            ..Launch::default()
        };
        for (start, auto) in [(Start::Plan, false), (Start::PlanInto(None, None), true)] {
            let pane = start_session(
                &db,
                "Fix the login redirect",
                root.to_str().unwrap(),
                &base.dsh_planner(auto),
                start,
                Task::Fix,
                None,
            );
            assert_eq!(pane, Ok("%42".to_owned()));
            let log = fs::read_to_string(root.join("tmux.log")).unwrap_or_default();
            let window = log
                .lines()
                .rfind(|line| line.starts_with("new-window "))
                .unwrap_or_default();
            assert!(
                window.contains("omp --config '")
                    && window.contains(
                        "--model=@plan --thinking=xhigh 'Fix the login redirect' @'"
                    )
                    && !window.contains("--plan-yolo"),
                "{window}"
            );
            assert_eq!(
                fs::read_to_string(root.join("tmux-into-%42"))
                    .unwrap()
                    .trim(),
                format!(r#"["deepseek-v4-pro","high",{auto}]"#)
            );
            let brief = window.rsplit("@'").next().unwrap().trim_end_matches('\'');
            let brief = fs::read_to_string(brief).unwrap();
            assert!(!brief.contains("working_directory"));
            assert_eq!(brief.contains(PLAN_INTO_STEP), auto);
        }
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "dsh_plan_opens_an_omp_planner_tagged_with_the_dsh_choice",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn approving_a_dsh_plan_hands_the_plan_file_to_a_dsh_session() {
    if let Some(root) = child_root("approving_a_dsh_plan_hands_the_plan_file_to_a_dsh_session") {
        fs::write(root.join("tmux-plan-review"), b"").unwrap();
        fs::write(
            root.join("tmux-into-%12"),
            br#"["deepseek-v4-pro","high",false]"#,
        )
        .unwrap();
        let plan_path = root.join("dsh-plan.md");
        fs::write(&plan_path, "# Fix the redirect\n\n1. Edit the redirect.\n").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let planner = pane(&root, "%12", "/dev/pts/12", "π > session");
        let mut plan = plan_card(&planner, 0);
        plan.engine = Some("dsh".to_owned());
        plan.refs = vec![plan_path.display().to_string()];
        db.insert_card(&plan).unwrap();
        let bridge = FakeBridge::start(&root);
        let launch = bridge.launch();
        let result = answer(&db, &plan, &answer_req(0, None), &launch, None);
        assert!(result.is_ok(), "{result:?}");
        let launches = bridge.posts("/v1/launch");
        assert_eq!(launches.len(), 1);
        assert_eq!(launches[0]["mode"], "goal");
        assert_eq!(launches[0]["model"], "deepseek-v4-pro");
        assert_eq!(launches[0]["effort"], "high");
        assert!(launches[0].get("executor").is_none(), "{}", launches[0]);
        let prompt = launches[0]["prompt"].as_str().unwrap();
        let brief_path = prompt
            .split("Read the brief at ")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .trim_end_matches(['.', '\'', '"', '`']);
        let brief = fs::read_to_string(brief_path).unwrap();
        assert!(
            brief.contains("Carry out this approved plan")
                && brief.contains("1. Edit the redirect."),
            "{brief}"
        );
        let swipe = current_swipe(&db, &plan.id);
        assert_eq!(swipe.action, "done");
        assert_eq!(swipe.option, Some(0));
        assert_eq!(swipe.reason.as_deref(), Some("launched dsh:session-new"));
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();
        let log = fs::read_to_string(root.join("tmux.log")).unwrap_or_default();
        assert!(!keys.contains("Enter"), "{keys}");
        assert!(log.contains("kill-pane -t %12"), "{log}");
        assert!(db.pane_closed_since("%12", 0).unwrap());

        // The approval's own model and effort replace the tag's.
        let mut second = plan_card(&planner, 1);
        second.engine = Some("dsh".to_owned());
        second.refs = vec![plan_path.display().to_string()];
        db.insert_card(&second).unwrap();
        let overridden = AnswerReq {
            option: Some(0),
            executor: Some("deepseek-flash".to_owned()),
            executor_thinking: Some("max".to_owned()),
            ..AnswerReq::default()
        };
        assert_eq!(answer(&db, &second, &overridden, &launch, None), Ok(()));
        let launches = bridge.posts("/v1/launch");
        assert_eq!(launches.len(), 2);
        assert_eq!(launches[1]["model"], "deepseek-flash");
        assert_eq!(launches[1]["effort"], "max");
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "approving_a_dsh_plan_hands_the_plan_file_to_a_dsh_session",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

// For dsh Plan into the daemon approves the planner's plan itself. A Plan planner's card waits
// for review. A hand-off that fails leaves its card queued and clears the flag, which keeps
// the next poll from retrying it.
#[cfg(unix)]
#[test]
fn the_daemon_approves_a_dsh_plan_into_plan_without_review() {
    if let Some(root) = child_root("the_daemon_approves_a_dsh_plan_into_plan_without_review") {
        fs::write(root.join("tmux-plan-review"), b"").unwrap();
        let plan_path = root.join("dsh-plan.md");
        fs::write(&plan_path, "# Fix the redirect\n\n1. Edit the redirect.\n").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut plans = Vec::new();
        for (id, tty, auto, plan_file) in [
            ("%12", "/dev/pts/12", true, plan_path.clone()),
            ("%13", "/dev/pts/9013", false, plan_path.clone()),
            ("%14", "/dev/pts/9014", true, root.join("missing-plan.md")),
        ] {
            fs::write(
                root.join(format!("tmux-into-{id}")),
                format!(r#"["deepseek-v4-pro","high",{auto}]"#),
            )
            .unwrap();
            let mut plan = plan_card(&pane(&root, id, tty, "π > session"), 0);
            plan.engine = Some("dsh".to_owned());
            plan.refs = vec![plan_file.display().to_string()];
            db.insert_card(&plan).unwrap();
            plans.push(plan);
        }
        let bridge = FakeBridge::start(&root);
        let launch = bridge.launch();
        assert_eq!(approve_plans_into_dsh(&db, &launch), 1);
        let launches = bridge.posts("/v1/launch");
        assert_eq!(launches.len(), 1);
        assert_eq!(launches[0]["model"], "deepseek-v4-pro");
        assert_eq!(launches[0]["effort"], "high");
        assert_eq!(
            current_swipe(&db, &plans[0].id).reason.as_deref(),
            Some("launched dsh:session-new")
        );
        let log = fs::read_to_string(root.join("tmux.log")).unwrap_or_default();
        assert!(log.contains("kill-pane -t %12"), "{log}");
        assert!(
            !log.contains("kill-pane -t %13") && !log.contains("kill-pane -t %14"),
            "{log}"
        );
        assert!(db.card(&plans[1].id).unwrap().unwrap().1.is_none());
        assert!(db.card(&plans[2].id).unwrap().unwrap().1.is_none());
        assert_eq!(
            fs::read_to_string(root.join("tmux-into-%14"))
                .unwrap()
                .trim(),
            r#"["deepseek-v4-pro","high",false]"#
        );
        assert_eq!(approve_plans_into_dsh(&db, &launch), 0);
        assert_eq!(bridge.posts("/v1/launch").len(), 1);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "the_daemon_approves_a_dsh_plan_into_plan_without_review",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn finding_answer_opens_new_window_and_leaves_idle_dispatched_window_alone() {
    if let Some(root) =
        child_root("finding_answer_opens_new_window_and_leaves_idle_dispatched_window_alone")
    {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        fs::write(root.join("tmux-idle-screen"), b"").unwrap();
        fs::write(root.join("tmux-tag-%12"), b"finding:old").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_text_line("a1", "ENVOY_STATUS: complete\n\nDone.")],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let card = finding_card(&root);
        db.insert_card(&card).unwrap();
        let result = answer(&db, &card, &answer_req(0, None), &Launch::default(), None);
        let swipe = current_swipe(&db, &card.id);
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();
        let log = fs::read_to_string(root.join("tmux.log")).unwrap_or_default();
        let launch = log
            .lines()
            .find(|line| line.starts_with("new-window "))
            .map(str::to_owned);
        assert!(
            result.is_ok()
                && swipe.reason.as_deref() == Some("launched %42")
                && !keys.contains("Read the brief at ")
                && new_window_count(&root) == 1
                && launch
                    .as_deref()
                    .is_some_and(|line| line.contains(" -t triage: ")
                        && line.contains(" --goal ")
                        && !line.contains("@'"))
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "finding_answer_opens_new_window_and_leaves_idle_dispatched_window_alone",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn finding_answer_with_a_long_brief_launches_within_tmux_limit() {
    if let Some(root) = child_root("finding_answer_with_a_long_brief_launches_within_tmux_limit") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut card = finding_card(&root);
        card.star.situation = "situation ".repeat(3_000);
        db.insert_card(&card).unwrap();
        let result = answer(&db, &card, &answer_req(0, None), &Launch::default(), None);
        let log = fs::read_to_string(root.join("tmux.log")).unwrap_or_default();
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(new_window_count(&root), 1);
        assert!(log.contains("Carry out the triage brief saved at "));
        assert!(
            !log.contains("situation situation"),
            "the brief body reached tmux"
        );
        assert_eq!(
            current_swipe(&db, &card.id).reason.as_deref(),
            Some("launched %42")
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "finding_answer_with_a_long_brief_launches_within_tmux_limit",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn dispatch_uses_launch_settings_and_defaults_to_triage_session() {
    if let Some(root) = child_root("dispatch_uses_launch_settings_and_defaults_to_triage_session") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let card = info_card("done:%12:none", "%12");
        db.insert_card(&card).unwrap();
        let result = dispatch(
            &db,
            &card,
            Start::Goal,
            Task::Investigate,
            None,
            &Launch::default(),
            None,
            false,
        );
        let configured = info_card("done:%12:set", "%12");
        db.insert_card(&configured).unwrap();
        let configured_result = dispatch(
            &db,
            &configured,
            Start::Goal,
            Task::Investigate,
            None,
            &Launch {
                session: Some("work".to_owned()),
                model: Some("provider/example-model".to_owned()),
                thinking: Some("high".to_owned()),
                ..Launch::default()
            },
            None,
            false,
        );
        let log = fs::read_to_string(root.join("tmux.log")).unwrap_or_default();
        let launches: Vec<&str> = log
            .lines()
            .filter(|line| line.starts_with("new-window "))
            .collect();
        assert!(
                result.is_ok()
                    && configured_result.is_ok()
                    && launches.len() == 2
                    && launches[0].contains(" -t triage: ")
                    && launches[0].contains(" omp --goal '# Investigate: ")
                    && !launches[0].contains("@'")
                    && launches[1].contains(" -t work: ")
                    && launches[1].contains(" omp --model=provider/example-model --plan=provider/example-model:high --thinking=high --goal '# Investigate: ")
                    && !log.contains("list-clients")
            );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "dispatch_uses_launch_settings_and_defaults_to_triage_session",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn dispatch_act_mode_brief_authorizes_action_and_records_act_swipe() {
    if let Some(root) =
        child_root("dispatch_act_mode_brief_authorizes_action_and_records_act_swipe")
    {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let act_card = info_card("done:%12:act", "%12");
        let look_card = info_card("done:%12:look", "%12");
        let fix_card = info_card("done:%12:fix", "%12");
        db.insert_card(&act_card).unwrap();
        db.insert_card(&look_card).unwrap();
        db.insert_card(&fix_card).unwrap();
        let act = dispatch(
            &db,
            &act_card,
            Start::Goal,
            Task::Act,
            Some("ship it"),
            &in_session("session"),
            None,
            false,
        );
        let look = dispatch(
            &db,
            &look_card,
            Start::Goal,
            Task::Investigate,
            None,
            &in_session("session"),
            None,
            false,
        );
        let fix = dispatch(
            &db,
            &fix_card,
            Start::Goal,
            Task::Fix,
            None,
            &in_session("session"),
            None,
            false,
        );
        let swipe = current_swipe(&db, &act_card.id);
        let fix_swipe = current_swipe(&db, &fix_card.id);
        let briefs: Vec<String> = fs::read_dir(root.join("briefs"))
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect();
        let act_brief = briefs
            .iter()
            .find(|brief| brief.contains("# Act: "))
            .unwrap();
        let look_brief = briefs
            .iter()
            .find(|brief| brief.contains("# Investigate: "))
            .unwrap();
        let fix_brief = briefs
            .iter()
            .find(|brief| brief.contains("# Fix: "))
            .unwrap();
        assert!(
            act.is_ok()
                && look.is_ok()
                && fix.is_ok()
                && fix_brief.contains(GOAL_INSTRUCTION)
                && fix_brief.contains(FIX_DIRECTION)
                && fix_swipe.text.as_deref() == Some("Fix")
                && act_brief.contains(GOAL_INSTRUCTION)
                && act_brief.contains("ship it")
                && act_brief.contains("ENVOY_STATUS: complete")
                && act_brief.contains("ENVOY_STATUS: agent-done")
                && act_brief.contains("and names that step")
                && !look_brief.contains(ACT_DIRECTION)
                && swipe.action == "done"
                && swipe.text.as_deref() == Some("Act")
                && swipe.reason.as_deref() == Some("launched %42")
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "dispatch_act_mode_brief_authorizes_action_and_records_act_swipe",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[test]
fn task_parse_accepts_known_tasks_only() {
    for (value, task) in [
        ("investigate", Task::Investigate),
        ("fix", Task::Fix),
        ("act", Task::Act),
        ("verify", Task::Verify),
        ("simplify", Task::Simplify),
    ] {
        assert_eq!(Task::parse(value), Some(task), "{value}");
    }
    for value in ["investigate-fix", "Act", "plan", ""] {
        assert_eq!(Task::parse(value), None, "{value}");
    }
}

#[cfg(unix)]
#[test]
fn dispatch_plan_mode_writes_reviewable_brief_and_config_overlay() {
    if let Some(root) = child_root("dispatch_plan_mode_writes_reviewable_brief_and_config_overlay")
    {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut card = info_card("done:%12:plan", "%12");
        card.source.cwd = root.display().to_string();
        db.insert_card(&card).unwrap();

        let result = dispatch(
            &db,
            &card,
            Start::Plan,
            Task::Act,
            Some("plan it"),
            &in_session("session"),
            None,
            false,
        );
        let mut brief_path = None;
        let mut overlay_path = None;
        for entry in fs::read_dir(root.join("briefs")).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy();
            if name.starts_with("triage-brief-") {
                brief_path = Some(path);
            } else if name.starts_with("plan-mode-") {
                overlay_path = Some(path);
            }
        }
        let brief_path = brief_path.unwrap();
        let overlay_path = overlay_path.unwrap();
        let brief = fs::read_to_string(&brief_path).unwrap();
        let overlay = fs::read_to_string(&overlay_path).unwrap();
        let launch = fs::read_to_string(root.join("tmux.log"))
            .unwrap()
            .lines()
            .find(|line| line.starts_with("new-window "))
            .unwrap()
            .to_owned();
        let swipe = current_swipe(&db, &card.id);

        assert!(result.is_ok());
        assert!(brief.starts_with("# Plan + Act: Earlier result"));
        assert!(brief.contains(PLAN_INSTRUCTION));
        assert!(brief.contains(ENVOY_STATUS_CONTRACT));
        assert!(brief.contains("plan it"));
        assert_eq!(overlay, "plan:\n  defaultOnStartup: true\n");
        assert!(
            launch.contains(&format!(
                "--config '{}' '# Plan + Act: Earlier result' @'{}'",
                overlay_path.display(),
                brief_path.display()
            )),
            "{launch}"
        );
        assert_eq!(swipe.reason.as_deref(), Some("launched %42"));
        assert_eq!(new_window_count(&root), 1);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "dispatch_plan_mode_writes_reviewable_brief_and_config_overlay",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn plan_into_dispatch_opens_a_new_window_even_when_the_source_pane_waits() {
    if let Some(root) =
        child_root("plan_into_dispatch_opens_a_new_window_even_when_the_source_pane_waits")
    {
        let db = Db::open(&root.join("triage.db")).unwrap();
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let mut card = info_card("done:%12:plan-into", "%12");
        card.source.cwd = root.display().to_string();
        db.insert_card(&card).unwrap();

        let mut launch = in_session("session");
        launch.model = Some("provider/planner".to_owned());
        let result = dispatch(
            &db,
            &card,
            Start::PlanInto(Some("provider/executor"), None),
            Task::Act,
            Some("plan it"),
            &launch,
            None,
            false,
        );
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();
        let brief = fs::read_dir(root.join("briefs"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("triage-brief-")
            })
            .unwrap();
        let brief_text = fs::read_to_string(&brief).unwrap();
        let overlays = fs::read_dir(root.join("briefs"))
            .unwrap()
            .filter(|entry| {
                entry.as_ref().is_ok_and(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("plan-mode-")
                })
            })
            .count();
        let launch_line = fs::read_to_string(root.join("tmux.log"))
            .unwrap()
            .lines()
            .find(|line| line.starts_with("new-window "))
            .unwrap()
            .to_owned();
        let swipe = current_swipe(&db, &card.id);

        assert!(result.is_ok());
        assert!(!keys.contains("Read the brief at "), "{keys}");
        assert!(
                launch_line.contains(&format!(
                    "--model=provider/planner --plan=provider/planner --plan-yolo --plan-yolo-into=provider/executor '# Plan into + Act: Earlier result' @'{}'",
                    brief.display()
                )),
                "{launch_line}"
            );
        assert_eq!(new_window_count(&root), 1);
        assert_eq!(overlays, 0);
        assert!(
            brief_text.starts_with("# Plan into + Act: Earlier result"),
            "{brief_text}"
        );
        assert!(brief_text.contains(PLAN_INTO_INSTRUCTION));
        assert!(brief_text.contains(ENVOY_STATUS_CONTRACT));
        assert!(brief_text.contains("plan it"));
        assert!(brief_text.ends_with(&plan_handoff(Start::PlanInto(None, None))));
        assert!(brief_text.contains(PLAN_INTO_STEP));
        assert_eq!(swipe.text.as_deref(), Some("Plan into + Act"));
        assert_eq!(swipe.reason.as_deref(), Some("launched %42"));
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "plan_into_dispatch_opens_a_new_window_even_when_the_source_pane_waits",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn plan_dispatch_toggles_waiting_pane_only_when_needed_and_rejects_toggle_failure() {
    if let Some(root) =
        child_root("plan_dispatch_toggles_waiting_pane_only_when_needed_and_rejects_toggle_failure")
    {
        let db = Db::open(&root.join("triage.db")).unwrap();
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let off = info_card("done:%12:off", "%12");
        db.insert_card(&off).unwrap();
        let off_result = dispatch(
            &db,
            &off,
            Start::Plan,
            Task::Act,
            None,
            &in_session("session"),
            None,
            false,
        );

        let on = info_card("done:%12:on", "%12");
        db.insert_card(&on).unwrap();
        let on_result = dispatch(
            &db,
            &on,
            Start::Plan,
            Task::Act,
            None,
            &in_session("session"),
            None,
            false,
        );
        let toggles_after_on = fs::read_to_string(root.join("tmux-keys.log"))
            .unwrap()
            .lines()
            .filter(|line| line.contains(" M-P"))
            .count();

        fs::remove_file(root.join("tmux-plan-mode")).unwrap();
        fs::write(root.join("tmux-plan-toggle-fails"), b"").unwrap();
        let failed = info_card("done:%12:failed", "%12");
        db.insert_card(&failed).unwrap();
        let failure = dispatch(
            &db,
            &failed,
            Start::Plan,
            Task::Act,
            None,
            &in_session("session"),
            None,
            false,
        );
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap();
        let toggle_count = keys.lines().filter(|line| line.contains(" M-P")).count();
        let brief_count = keys.lines().filter(|line| line.contains("-l --")).count();

        assert!(off_result.is_ok() && on_result.is_ok());
        assert_eq!(toggles_after_on, 1);
        assert_eq!(toggle_count, 2);
        assert_eq!(brief_count, 2);
        assert_eq!(
            failure.as_ref().err().map(String::as_str),
            Some("plan mode did not turn on")
        );
        assert!(db.card(&failed.id).unwrap().unwrap().1.is_none());
        assert_eq!(new_window_count(&root), 0);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "plan_dispatch_toggles_waiting_pane_only_when_needed_and_rejects_toggle_failure",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn plan_answers_approve_refine_and_reject_invalid_refinements() {
    if let Some(root) = child_root("plan_answers_approve_refine_and_reject_invalid_refinements") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let pane = pane(&root, "%12", "/dev/pts/12", "π > session");
        fs::write(root.join("tmux-plan-review"), b"").unwrap();
        fs::write(root.join("tmux-plan-mode"), b"").unwrap();
        let approve = plan_card(&pane, 0);
        let empty = plan_card(&pane, 1);
        let unknown = plan_card(&pane, 2);
        let refine = plan_card(&pane, 3);
        let other = plan_card(&pane, 4);
        let refine_with_executor = plan_card(&pane, 5);
        for card in [
            &approve,
            &empty,
            &unknown,
            &refine,
            &other,
            &refine_with_executor,
        ] {
            db.insert_card(card).unwrap();
        }

        let empty_result = answer(
            &db,
            &empty,
            &AnswerReq {
                option: Some(1),
                text: Some("  ".to_owned()),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let unknown_result = answer(
            &db,
            &unknown,
            &AnswerReq {
                option: Some(2),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let executor_refine_result = answer(
            &db,
            &refine_with_executor,
            &AnswerReq {
                option: Some(1),
                text: Some("Use @smol".to_owned()),
                executor: Some("@smol".to_owned()),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let approve_result = answer(
            &db,
            &approve,
            &answer_req(0, None),
            &Launch::default(),
            None,
        );
        let reopen = || {
            fs::write(root.join("tmux-plan-review"), b"").unwrap();
            fs::write(root.join("tmux-plan-mode"), b"").unwrap();
            let _ = fs::remove_file(root.join("tmux-plan-selected"));
        };
        reopen();
        let refine_result = answer(
            &db,
            &refine,
            &AnswerReq {
                option: Some(1),
                text: Some("Add a rollback step".to_owned()),
                note: Some("Reviewed".to_owned()),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        reopen();
        let other_result = answer(
            &db,
            &other,
            &AnswerReq {
                text: Some("Keep the current owner".to_owned()),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let approve_swipe = current_swipe(&db, &approve.id);
        let refine_swipe = current_swipe(&db, &refine.id);
        let other_swipe = current_swipe(&db, &other.id);
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap();
        let refine_pick = keys
            .find("send-keys -t %12 Down\nsend-keys -t %12 Down\nsend-keys -t %12 Down\nsend-keys -t %12 Enter")
            .unwrap();
        let text = keys
            .find("send-keys -t %12 -l -- Add a rollback step")
            .unwrap();
        let next_enter = text + keys[text..].find("send-keys -t %12 Enter").unwrap();

        assert_eq!(
            empty_result.as_ref().err().map(String::as_str),
            Some("Refine requires nonempty text")
        );
        assert_eq!(
            unknown_result.as_ref().err().map(String::as_str),
            Some("unknown plan option")
        );
        assert_eq!(
            executor_refine_result.as_ref().err().map(String::as_str),
            Some("execution model requires Approve")
        );
        assert!(approve_result.is_ok() && refine_result.is_ok() && other_result.is_ok());
        assert!(db.card(&empty.id).unwrap().unwrap().1.is_none());
        assert!(db.card(&unknown.id).unwrap().unwrap().1.is_none());
        assert_eq!(approve_swipe.option, Some(0));
        assert_eq!(approve_swipe.text.as_deref(), Some("@smol"));
        assert_eq!(approve_swipe.reason.as_deref(), Some("typed"));
        assert_eq!(refine_swipe.option, Some(1));
        assert_eq!(refine_swipe.text.as_deref(), Some("Add a rollback step"));
        assert_eq!(refine_swipe.note.as_deref(), Some("Reviewed"));
        assert_eq!(other_swipe.option, None);
        assert!(!keys.contains("Escape"), "{keys}");
        assert_eq!(
            keys.lines()
                .filter(|line| *line == "send-keys -t %12 Down")
                .count(),
            6
        );
        assert!(refine_pick < text && text < next_enter, "{keys}");
        assert!(root.join("tmux-plan-refined").exists());
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "plan_answers_approve_refine_and_reject_invalid_refinements",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn plan_refine_refuses_a_review_that_approved_instead_of_refining() {
    if let Some(root) = child_root("plan_refine_refuses_a_review_that_approved_instead_of_refining")
    {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let pane = pane(&root, "%12", "/dev/pts/12", "π > session");
        let screens = root.join("tmux-capture-seq");
        fs::create_dir_all(&screens).unwrap();
        let review = "╭─ Plan Review ─╮\n\
                      ├────────────────╮\n\
                      │ Plan mode - next step │\n\
                      │ continue with  ◂  smol  ◀ default ▶  slow  ▸ │\n\
                      │   ↳ Example Model │\n\
                      │   Approve and execute │\n\
                      │   Approve and compact context │\n\
                      │   Approve and keep context (~8k / 1m) │\n\
                      │ ❯ Refine plan │\n\
                      │   Save and quit │\n\
                      ├────────────────╮\n\
                      │ ↑/↓ select · ⏎ confirm · ←/→ model · ⎋ cancel │\n\
                      ╰────────────────╯\n";
        fs::write(screens.join("0"), review).unwrap();
        fs::write(screens.join("1"), review).unwrap();
        fs::write(screens.join("2"), review).unwrap();
        fs::write(screens.join("rest"), "complete\n").unwrap();
        let card = plan_card(&pane, 0);
        db.insert_card(&card).unwrap();

        let result = answer(
            &db,
            &card,
            &AnswerReq {
                option: Some(1),
                text: Some("Add a rollback step".to_owned()),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();

        assert_eq!(
            result.as_ref().err().map(String::as_str),
            Some("plan review approved the plan instead of refining")
        );
        assert!(db.card(&card.id).unwrap().unwrap().1.is_none());
        assert_eq!(
            keys.lines()
                .filter(|line| *line == "send-keys -t %12 Enter")
                .count(),
            1
        );
        assert!(!keys.contains("Down"), "{keys}");
        assert!(!keys.contains("Add a rollback step"), "{keys}");
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "plan_refine_refuses_a_review_that_approved_instead_of_refining",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn plan_refine_without_a_refine_row_escapes_then_types_the_note() {
    if let Some(root) = child_root("plan_refine_without_a_refine_row_escapes_then_types_the_note") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let pane = pane(&root, "%12", "/dev/pts/12", "π > session");
        let screens = root.join("tmux-capture-seq");
        fs::create_dir_all(&screens).unwrap();
        // omp 19.1 lists Refine plan only once the review carries comments.
        let review = "╭─ Plan Review ─╮\n\
                      ├────────────────╮\n\
                      │   Approve and execute │\n\
                      │ ❯ Approve and keep context (~8k / 1m) │\n\
                      │   Save │\n\
                      ├────────────────╮\n\
                      │ ↑/↓ select · ⎋ cancel │\n\
                      ╰────────────────╯\n";
        fs::write(screens.join("0"), review).unwrap();
        fs::write(screens.join("1"), review).unwrap();
        fs::write(
            screens.join("rest"),
            "⬢ Opus 5.5 · ◕ xhigh · 🗺 Plan · 🗑 scratch\n",
        )
        .unwrap();
        let card = plan_card(&pane, 0);
        db.insert_card(&card).unwrap();

        let result = answer(
            &db,
            &card,
            &AnswerReq {
                option: Some(1),
                text: Some("Add a rollback step".to_owned()),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();

        assert!(result.is_ok(), "{result:?}\n{keys}");
        let escape = keys
            .find("Escape")
            .unwrap_or_else(|| panic!("no Escape sent: {keys}"));
        let note = keys
            .find("Add a rollback step")
            .unwrap_or_else(|| panic!("note not sent: {keys}"));
        assert!(escape < note, "{keys}");
        assert!(!keys.contains("Down") && !keys.contains("Up"), "{keys}");
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "plan_refine_without_a_refine_row_escapes_then_types_the_note",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn plan_approval_selects_execution_model_before_enter() {
    if let Some(root) = child_root("plan_approval_selects_execution_model_before_enter") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let pane = pane(&root, "%12", "/dev/pts/12", "π > session");
        let screens = root.join("tmux-screens");
        fs::create_dir_all(&screens).unwrap();
        let review = |selected: &str| {
            let track = match selected {
                "smol" => "◀ smol ▶ default ┆ slow",
                "default" => "smol ◀ default ▶ slow",
                "slow" => "smol ┆ default ◀ slow ▶",
                _ => unreachable!(),
            };
            format!(
                "╭─ Plan Review ─╮\n│ continue with ◂ {track} ▸\n│ ↑/↓ select · ⏎ confirm · ←/→ model\n"
            )
        };
        for (index, selected) in [
            "default", "slow", "default", "default", "default", "smol",
        ]
        .iter()
        .enumerate()
        {
            fs::write(screens.join(index.to_string()), review(selected)).unwrap();
        }
        // A review that offers no smol role keeps the role it shows.
        fs::write(
            screens.join("6"),
            "╭─ Plan Review ─╮\n│ continue with ◂ default ◀ slow ▶ ▸\n│ ↑/↓ select · ⏎ confirm · ←/→ model\n",
        )
        .unwrap();
        let selected = plan_card(&pane, 0);
        let blank = plan_card(&pane, 4);
        let effort = plan_card(&pane, 5);
        let unavailable = plan_card(&pane, 1);
        let default = plan_card(&pane, 2);
        let mismatch = plan_card(&pane, 3);
        let smolless = plan_card(&pane, 6);
        db.insert_card(&blank).unwrap();
        for card in [&selected, &unavailable, &default, &mismatch, &effort, &smolless] {
            db.insert_card(card).unwrap();
        }

        let selected_result = answer(
            &db,
            &selected,
            &AnswerReq {
                option: Some(0),
                executor: Some("@slow".to_owned()),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let unavailable_result = answer(
            &db,
            &unavailable,
            &AnswerReq {
                option: Some(0),
                executor: Some("@missing".to_owned()),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let default_result = answer(
            &db,
            &default,
            &AnswerReq {
                option: Some(0),
                executor: Some("@default".to_owned()),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let mismatch_result = answer(
            &db,
            &mismatch,
            &AnswerReq {
                option: Some(0),
                executor: Some("@slow".to_owned()),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let blank_result = answer(
            &db,
            &blank,
            &AnswerReq {
                option: Some(0),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let effort_result = answer(
            &db,
            &effort,
            &AnswerReq {
                option: Some(0),
                executor: Some("@slow".to_owned()),
                executor_thinking: Some("low".to_owned()),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let smolless_result = answer(
            &db,
            &smolless,
            &AnswerReq {
                option: Some(0),
                ..AnswerReq::default()
            },
            &Launch::default(),
            None,
        );
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap();
        let keys: Vec<_> = keys.lines().collect();

        assert!(selected_result.is_ok() && default_result.is_ok() && blank_result.is_ok() && smolless_result.is_ok());
        assert_eq!(
            unavailable_result.as_ref().err().map(String::as_str),
            Some("plan review does not offer @missing")
        );
        assert_eq!(
            mismatch_result.as_ref().err().map(String::as_str),
            Some("plan execution model is not @slow")
        );
        assert_eq!(
            effort_result.as_ref().err().map(String::as_str),
            Some("an omp plan review keeps the role's own thinking level")
        );
        assert_eq!(
            keys,
            [
                "send-keys -t %12 Right",
                "send-keys -t %12 Enter",
                "send-keys -t %12 Enter",
                "send-keys -t %12 Right",
                "send-keys -t %12 Left",
                "send-keys -t %12 Enter",
                "send-keys -t %12 Enter",
            ]
        );
        assert_eq!(
            current_swipe(&db, &selected.id).text.as_deref(),
            Some("@slow")
        );
        assert_eq!(
            current_swipe(&db, &default.id).text.as_deref(),
            Some("@default")
        );
        assert_eq!(current_swipe(&db, &blank.id).text.as_deref(), Some("@smol"));
        assert!(current_swipe(&db, &smolless.id).text.is_none());
        assert!(db.card(&unavailable.id).unwrap().unwrap().1.is_none());
        assert!(db.card(&mismatch.id).unwrap().unwrap().1.is_none());
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "plan_approval_selects_execution_model_before_enter",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn close_kills_source_pane_and_failed_kill_keeps_card_queued() {
    if let Some(root) = child_root("close_kills_source_pane_and_failed_kill_keeps_card_queued") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let kept = info_card("done:%12:kept", "%12");
        let closed = info_card("done:%12:closed", "%12");
        db.insert_card(&kept).unwrap();
        db.insert_card(&closed).unwrap();
        fs::write(root.join("tmux-fail-kill"), "").unwrap();
        let failed = close(&db, &kept, None, &Launch::default());
        let kept_queued = db.card(&kept.id).unwrap().unwrap().1.is_none();
        fs::remove_file(root.join("tmux-fail-kill")).unwrap();
        let result = close(&db, &closed, Some("thanks"), &Launch::default());
        let swipe = current_swipe(&db, &closed.id);
        let repeat = close(&db, &closed, None, &Launch::default());
        let log = fs::read_to_string(root.join("tmux.log")).unwrap();
        assert!(failed.is_err() && kept_queued && result.is_ok() && repeat.is_err());
        assert_eq!(swipe.action, "done");
        assert_eq!(swipe.reason.as_deref(), Some("closed %12"));
        assert_eq!(swipe.note.as_deref(), Some("thanks"));
        assert_eq!(
            log.lines()
                .filter(|line| *line == "kill-pane -t %12")
                .count(),
            2
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "close_kills_source_pane_and_failed_kill_keeps_card_queued",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn tick_reads_unresolved_cards_once_for_all_panes() {
    unsafe extern "C" fn count_card_scans(
        _: std::ffi::c_uint,
        context: *mut std::ffi::c_void,
        _: *mut std::ffi::c_void,
        sql: *mut std::ffi::c_void,
    ) -> std::ffi::c_int {
        let sql = unsafe { std::ffi::CStr::from_ptr(sql.cast()) }.to_bytes();
        if sql
            .windows(b"latest_rowid".len())
            .any(|window| window == b"latest_rowid")
        {
            unsafe { *context.cast::<usize>() += 1 };
        }
        0
    }

    if let Some(root) = child_root("tick_reads_unresolved_cards_once_for_all_panes") {
        // Pane %12 is a dead shell and %13 a waiting omp pane, neither with cards.
        fs::write(root.join("tmux-dead"), b"").unwrap();
        fs::write(root.join("tmux-second-pane"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let mut scans = 0usize;
        let conn = db.conn.lock().unwrap();
        let traced = unsafe {
            rusqlite::ffi::sqlite3_trace_v2(
                conn.handle(),
                rusqlite::ffi::SQLITE_TRACE_STMT,
                Some(count_card_scans),
                (&mut scans as *mut usize).cast(),
            )
        };
        drop(conn);
        tracker.tick(&db);
        let conn = db.conn.lock().unwrap();
        let untraced = unsafe {
            rusqlite::ffi::sqlite3_trace_v2(conn.handle(), 0, None, std::ptr::null_mut())
        };
        drop(conn);
        assert_eq!(
            (traced, untraced),
            (rusqlite::ffi::SQLITE_OK, rusqlite::ffi::SQLITE_OK)
        );
        assert_eq!(
            scans, 1,
            "a tick scans unresolved cards once, not once per pane"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "tick_reads_unresolved_cards_once_for_all_panes",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn pane_actions_wait_for_the_action_in_flight() {
    if let Some(root) = child_root("pane_actions_wait_for_the_action_in_flight") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let acknowledged = info_card("done:%12:ack", "%12");
        let dispatched = info_card("done:%12:dispatch", "%12");
        let closed = info_card("done:%12:close", "%12");
        for card in [&acknowledged, &dispatched, &closed] {
            db.insert_card(card).unwrap();
        }
        let launch = in_session("session");
        let lock = pane_lock(&db, "%12");
        let guard = lock.lock().unwrap();
        thread::scope(|scope| {
            let actions = [
                scope.spawn(|| answer(&db, &acknowledged, &AnswerReq::default(), &launch, None)),
                scope.spawn(|| {
                    dispatch(
                        &db,
                        &dispatched,
                        Start::Goal,
                        Task::Investigate,
                        None,
                        &launch,
                        None,
                        false,
                    )
                }),
                scope.spawn(|| close(&db, &closed, None, &launch)),
            ];
            thread::sleep(Duration::from_millis(300));
            let acknowledged_early = db.card(&acknowledged.id).unwrap().unwrap().1.is_some();
            let tmux_early = root.join("tmux.log").exists();
            drop(guard);
            let results = actions.map(|action| action.join().unwrap());
            assert!(
                !acknowledged_early && !tmux_early,
                "an action reached pane %12 while another held it"
            );
            assert_eq!(results, [Ok(()), Ok(()), Ok(())]);
        });
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "pane_actions_wait_for_the_action_in_flight",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn close_acknowledges_when_pane_is_already_gone() {
    if let Some(root) = child_root("close_acknowledges_when_pane_is_already_gone") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let gone = info_card("done:%12:gone", "%12");
        let mut paneless = info_card("done:%12:paneless", "%12");
        paneless.source.pane = None;
        db.insert_card(&gone).unwrap();
        db.insert_card(&paneless).unwrap();
        fs::write(root.join("tmux-gone-pane"), "").unwrap();
        let gone_result = close(&db, &gone, Some("noted"), &Launch::default());
        let paneless_result = close(&db, &paneless, None, &Launch::default());
        let gone_swipe = current_swipe(&db, &gone.id);
        let paneless_swipe = current_swipe(&db, &paneless.id);
        let queue = db.queue(events::now_ms()).unwrap();
        assert!(gone_result.is_ok() && paneless_result.is_ok() && queue.is_empty());
        assert_eq!(gone_swipe.action, "done");
        assert_eq!(gone_swipe.option, None);
        assert_eq!(gone_swipe.text, None);
        assert_eq!(gone_swipe.reason, None);
        assert_eq!(gone_swipe.note.as_deref(), Some("noted"));
        assert_eq!(paneless_swipe.action, "done");
        assert_eq!(paneless_swipe.reason, None);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "close_acknowledges_when_pane_is_already_gone",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn start_session_rejects_blank_prompt_and_launches_brief() {
    if let Some(root) = child_root("start_session_rejects_blank_prompt_and_launches_brief") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let blank = start_session(
            &db,
            "  \n",
            "/tmp",
            &in_session("session"),
            Start::Goal,
            Task::Fix,
            None,
        );
        let launched = start_session(
            &db,
            "Reply with pong.",
            "/tmp",
            &in_session("session"),
            Start::Goal,
            Task::Fix,
            None,
        );
        let brief = fs::read_dir(root.join("briefs"))
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .next()
            .unwrap();
        let contract = blank.is_err()
            && launched.as_deref() == Ok("%42")
            && brief.starts_with("Reply with pong.\n")
            && brief.contains(FIX_DIRECTION)
            && brief.contains("Investigate and fix the root cause permanently and generically")
            && brief.contains("ENVOY_STATUS: complete")
            && brief.contains("ENVOY_STATUS: agent-done")
            && brief.contains("and names that step")
            && new_window_count(&root) == 1;
        assert!(contract);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "start_session_rejects_blank_prompt_and_launches_brief",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn start_session_plan_mode_uses_overlay_config_before_the_prompt_brief() {
    if let Some(root) =
        child_root("start_session_plan_mode_uses_overlay_config_before_the_prompt_brief")
    {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let result = start_session(
            &db,
            "Prepare a plan.",
            "/tmp",
            &in_session("session"),
            Start::Plan,
            Task::Act,
            None,
        );
        let mut brief_path = None;
        let mut overlay_path = None;
        for entry in fs::read_dir(root.join("briefs")).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy();
            if name.starts_with("triage-brief-") {
                brief_path = Some(path);
            } else if name.starts_with("plan-mode-") {
                overlay_path = Some(path);
            }
        }
        let brief_path = brief_path.unwrap();
        let overlay_path = overlay_path.unwrap();
        let brief = fs::read_to_string(&brief_path).unwrap();
        let launch = fs::read_to_string(root.join("tmux.log"))
            .unwrap()
            .lines()
            .find(|line| line.starts_with("new-window "))
            .unwrap()
            .to_owned();

        assert_eq!(result.as_deref(), Ok("%42"));
        assert!(brief.starts_with("Prepare a plan.\n"));
        assert_eq!(
            fs::read_to_string(&overlay_path).unwrap(),
            "plan:\n  defaultOnStartup: true\n"
        );
        assert!(
            launch.contains(&format!(
                "--config '{}' 'Prepare a plan.' @'{}'",
                overlay_path.display(),
                brief_path.display()
            )),
            "{launch}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "start_session_plan_mode_uses_overlay_config_before_the_prompt_brief",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[test]
fn chosen_model_and_thinking_reach_launch_and_bad_values_are_refused() {
    let chosen = launch_flags(Some("provider/example-model"), Some("high")).unwrap();
    assert_eq!(
        chosen,
        "--model=provider/example-model --plan=provider/example-model:high --thinking=high "
    );
    assert_eq!(launch_flags(Some(" "), Some("")).unwrap(), "");
    assert!(launch_flags(None, Some("turbo")).is_err());
    assert!(launch_flags(Some("x; rm -rf ~"), None).is_err());
}

#[test]
fn the_plan_model_takes_the_launch_thinking_level() {
    // A selector that names its own level keeps it, and no launch level leaves omp's plan model
    // alone, so plan mode never drops to a bare or surprising effort.
    assert_eq!(
        launch_flags(Some("@opus"), Some("xhigh")).unwrap(),
        "--model=@opus --plan=@opus:xhigh --thinking=xhigh "
    );
    assert_eq!(
        launch_flags(Some("@opus:max"), Some("xhigh")).unwrap(),
        "--model=@opus:max --plan=@opus:max --thinking=xhigh "
    );
    assert_eq!(
        launch_flags(Some("@opus"), None).unwrap(),
        "--model=@opus --plan=@opus "
    );
    assert_eq!(
        launch_flags(Some("@plan"), Some("xhigh")).unwrap(),
        "--model=@plan --thinking=xhigh "
    );
}

#[test]
fn plan_into_command_hands_the_plan_to_the_execution_model() {
    let directory =
        std::env::temp_dir().join(format!("triage-plan-command-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&directory).unwrap();
    let brief = directory.join("brief.md");
    fs::write(&brief, "# Ship the fix\n\nDo the work.\n").unwrap();
    let chosen = omp_command(
        &brief,
        Some("provider/planner"),
        Some("high"),
        Start::PlanInto(Some("provider/executor"), None),
        None,
    )
    .unwrap();
    assert_eq!(
        chosen,
        format!(
            "omp --model=provider/planner --plan=provider/planner:high --thinking=high --plan-yolo --plan-yolo-into=provider/executor '# Ship the fix' @'{}'",
            brief.display()
        )
    );
    let blank = omp_command(&brief, None, None, Start::PlanInto(Some(" "), None), None).unwrap();
    assert_eq!(
        blank,
        format!("omp --plan-yolo '# Ship the fix' @'{}'", brief.display())
    );
    let default_with_effort = omp_command(
        &brief,
        None,
        None,
        Start::PlanInto(None, Some("medium")),
        None,
    )
    .unwrap();
    assert_eq!(
        default_with_effort,
        format!(
            "omp --plan-yolo --plan-yolo-into=@smol:medium '# Ship the fix' @'{}'",
            brief.display()
        )
    );
    assert!(
        omp_command(
            &brief,
            None,
            None,
            Start::PlanInto(Some("x; rm -rf ~"), None),
            None
        )
        .is_err()
    );
    let leveled = omp_command(
        &brief,
        None,
        None,
        Start::PlanInto(Some("@smol"), Some("low")),
        None,
    )
    .unwrap();
    assert_eq!(
        leveled,
        format!(
            "omp --plan-yolo --plan-yolo-into=@smol:low '# Ship the fix' @'{}'",
            brief.display()
        )
    );
    let named = omp_command(
        &brief,
        None,
        None,
        Start::PlanInto(Some("provider/executor:max"), Some("low")),
        None,
    )
    .unwrap();
    assert_eq!(
        named,
        format!(
            "omp --plan-yolo --plan-yolo-into=provider/executor:max '# Ship the fix' @'{}'",
            brief.display()
        )
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn plan_command_prefixes_brief_heading() {
    let directory =
        std::env::temp_dir().join(format!("triage-plan-heading-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&directory).unwrap();
    let brief = directory.join("brief.md");
    fs::write(&brief, "\n# Act: Ship it\n\nDo the work.\n").unwrap();

    let command = omp_command(&brief, None, None, Start::Plan, None).unwrap();

    assert!(command.contains("'# Act: Ship it' @'"), "{command}");
    assert!(
        command.ends_with(&format!("@'{}'", brief.display())),
        "{command}"
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn execution_effort_belongs_to_each_engine() {
    assert_eq!(executor_effort(Engine::Dsh, Some(" max ")), Ok(Some("max")));
    // dsh reports each model's own effort ids, so a model may offer medium or xhigh.
    assert_eq!(
        executor_effort(Engine::Dsh, Some("medium")),
        Ok(Some("medium"))
    );
    assert_eq!(
        executor_effort(Engine::Dsh, Some("turbo")),
        Err("unknown execution effort turbo".to_owned())
    );
    assert_eq!(
        executor_effort(Engine::Omp, Some("medium")),
        Ok(Some("medium"))
    );
    assert_eq!(
        executor_effort(Engine::Omp, Some("turbo")),
        Err("unknown execution thinking level turbo".to_owned())
    );
    assert_eq!(executor_effort(Engine::Omp, None), Ok(None));
    assert_eq!(executor_effort(Engine::Dsh, Some("  ")), Ok(None));
    assert_eq!(plan_into_choices(None, Some("medium")), Ok(()));
    assert_eq!(plan_into_choices(Some("@opus"), None), Ok(()));
}

#[test]
fn start_parse_refuses_an_execution_effort_outside_plan_into() {
    assert_eq!(
        Start::parse(Some("plan"), Engine::Omp, None, Some("low")),
        Err("executor thinking needs mode plan-into".to_owned())
    );
    assert!(matches!(
        Start::parse(
            Some("plan-into"),
            Engine::Omp,
            Some("deepseek-flash"),
            Some("low")
        ),
        Ok(Start::PlanInto(Some("deepseek-flash"), Some("low")))
    ));
}
#[test]
fn a_launch_without_a_mode_starts_in_its_engines_default_mode() {
    assert_eq!(
        Start::parse(None, Engine::Ompsdk, None, None),
        Ok(Start::PlanInto(None, None))
    );
    assert_eq!(
        Start::parse(None, Engine::Ompsdk, Some("@smol"), Some("low")),
        Ok(Start::PlanInto(Some("@smol"), Some("low")))
    );
    assert_eq!(Start::parse(None, Engine::Omp, None, None), Ok(Start::Goal));
    assert_eq!(Start::parse(None, Engine::Dsh, None, None), Ok(Start::Goal));
    assert_eq!(
        Start::parse(Some("goal"), Engine::Ompsdk, None, None),
        Ok(Start::Goal)
    );
}

#[test]
fn goal_command_names_the_brief_in_its_objective() {
    let directory =
        std::env::temp_dir().join(format!("triage-goal-command-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&directory).unwrap();
    let brief = directory.join("brief.md");
    fs::write(&brief, "\n# Act: Ship it\n\nDo the work.\n").unwrap();
    let chosen = omp_command(
        &brief,
        Some("provider/example-model"),
        Some("high"),
        Start::Goal,
        None,
    )
    .unwrap();
    assert_eq!(
        chosen,
        format!(
            "omp --model=provider/example-model --plan=provider/example-model:high --thinking=high --goal '# Act: Ship it\n\nCarry out the triage brief saved at {}. Read the whole file before you start and again before you mark the goal complete; it holds the full task and the report format.'",
            brief.display()
        )
    );
    let blank = omp_command(&brief, Some(" "), Some(""), Start::Goal, None).unwrap();
    assert!(blank.starts_with("omp --goal '# Act: Ship it"), "{blank}");
    assert!(!blank.contains('@'));
    assert!(omp_command(&brief, None, Some("turbo"), Start::Goal, None).is_err());
    assert!(omp_command(&brief, Some("x; rm -rf ~"), None, Start::Goal, None).is_err());
    assert!(omp_command(&directory.join("missing.md"), None, None, Start::Goal, None).is_err());

    let heading = format!("# Act: {}", "Ship it ".repeat(50));
    fs::write(&brief, format!("{heading}\n\n{}\n", "BODY ".repeat(20_000))).unwrap();
    let long = omp_command(&brief, None, None, Start::Goal, None).unwrap();
    assert!(long.len() < 1024, "{} bytes", long.len());
    assert!(
        long.contains(&format!("saved at {}.", brief.display())),
        "{long}"
    );
    assert!(long.contains('…') && !long.contains("BODY"), "{long}");
    fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn an_image_rides_the_omp_command() {
    let directory =
        std::env::temp_dir().join(format!("triage-image-command-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&directory).unwrap();
    let brief = directory.join("brief.md");
    fs::write(&brief, "# Act: Ship it\n\nDo the work.\n").unwrap();
    let image_path = directory.join("shot.png");
    fs::write(&image_path, b"png").unwrap();
    let image = crate::uploads::Upload {
        path: image_path.clone(),
        base64: "iVBORw0KGgo=".to_owned(),
        media_type: "image/png".to_owned(),
        name: "shot.png".to_owned(),
    };
    let goal = omp_command(&brief, None, None, Start::Goal, Some(&image)).unwrap();
    assert!(
        goal.contains(&format!("Attached image: @{}.", image_path.display())),
        "{goal}"
    );
    let plan = omp_command(&brief, None, None, Start::Plan, Some(&image)).unwrap();
    assert!(
        plan.ends_with(&format!("@'{}'", image_path.display())),
        "{plan}"
    );
    let into = omp_command(
        &brief,
        None,
        None,
        Start::PlanInto(None, None),
        Some(&image),
    )
    .unwrap();
    assert!(
        into.ends_with(&format!("@'{}'", image_path.display())),
        "{into}"
    );
    let no_image = omp_command(&brief, None, None, Start::Goal, None).unwrap();
    assert!(
        !no_image.contains(&image_path.display().to_string()),
        "{no_image}"
    );
    fs::remove_dir_all(&directory).unwrap();
}

#[cfg(unix)]
#[test]
fn dispatch_with_an_image_types_it_into_a_waiting_pane() {
    if let Some(root) = child_root("dispatch_with_an_image_types_it_into_a_waiting_pane") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let card = info_card("done:%12:report", "%12");
        db.insert_card(&card).unwrap();
        let image_path = root.join("shot.png");
        fs::write(&image_path, b"png").unwrap();
        let image = crate::uploads::Upload {
            path: fs::canonicalize(&image_path).unwrap(),
            base64: "iVBORw0KGgo=".to_owned(),
            media_type: "image/png".to_owned(),
            name: "shot.png".to_owned(),
        };
        dispatch(
            &db,
            &card,
            Start::Goal,
            Task::Act,
            None,
            &in_session("session"),
            Some(&image),
            false,
        )
        .unwrap();
        let keys = fs::read_to_string(root.join("tmux-keys.log")).unwrap_or_default();
        assert!(
            keys.contains(&format!("@{}", image.path.display())),
            "the image reference reached the pane: {keys}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "dispatch_with_an_image_types_it_into_a_waiting_pane",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

/// omp writes the `--goal` objective as the session's first user message. An exited
/// goal session that never reported must still be recognised as a triage dispatch, or
/// its Unreported warning card is silently lost.
#[test]
fn exited_goal_session_without_report_is_audited_as_a_dispatch() {
    let root = std::env::temp_dir().join(format!("triage-goal-audit-{}", uuid::Uuid::new_v4()));
    let briefs = root.join("triage").join("briefs");
    fs::create_dir_all(&briefs).unwrap();
    let brief = briefs.join("triage-brief-goal.md");
    fs::write(&brief, "# Act: It's done\n\nDo the work.\n").unwrap();
    let command = omp_command(&brief, None, None, Start::Goal, None).unwrap();
    let quoted = command
        .strip_prefix("omp --goal '")
        .unwrap()
        .strip_suffix('\'')
        .unwrap();
    let objective = quoted.replace("'\\''", "'");
    let user = serde_json::json!({"type": "message", "id": "u1", "message": {"role": "user", "content": [{"type": "text", "text": objective}]}});
    let reply = serde_json::json!({"type": "message", "id": "a1", "message": {"role": "assistant", "content": [{"type": "text", "text": "Work done, details inside."}]}});
    let transcript = root.join("transcript.jsonl");
    fs::write(&transcript, format!("{user}\n{reply}\n")).unwrap();
    let audit = omp::dispatch_audit(&transcript).unwrap();
    assert!(objective.starts_with("# Act: It's done"), "{objective}");
    assert!(audit.dispatched && !audit.reported, "{objective}");
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn tracker_ask_completion_preserves_api_note() {
    if let Some(root) = child_root("tracker_ask_completion_preserves_api_note") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[ask_call("ask-call", &["Red", "Blue"])],
        );
        fs::write(root.join("tmux-block-capture"), b"").unwrap();
        let db = Arc::new(Db::open(&root.join("triage.db")).unwrap());
        let ask = ask_card("%12", "ask-call");
        db.insert_card(&ask).unwrap();
        let pane = pane(&root, "%12", "/dev/pts/12", "π ! asking");
        let (answer_sender, answer_receiver) = mpsc::channel();
        let answer_db = Arc::clone(&db);
        let answer_card = ask.clone();
        let answering = thread::spawn(move || {
            answer_sender
                .send(answer(
                    &answer_db,
                    &answer_card,
                    &answer_req(0, Some("preserved API note")),
                    &Launch::default(),
                    None,
                ))
                .unwrap();
        });
        wait_for_file(&root.join("tmux-capture-entered"));

        let (started_sender, started_receiver) = mpsc::channel();
        let (reached_sender, reached_receiver) = mpsc::channel();
        let (release_sender, release_receiver) = mpsc::channel();
        let (tracker_sender, tracker_receiver) = mpsc::channel();
        let tracker_db = Arc::clone(&db);
        let tracker_pane = pane.clone();
        let tracking = thread::spawn(move || {
            started_sender.send(()).unwrap();
            let mut written = 0;
            let succeeded =
                finish_asking_after_recheck(&tracker_db, &tracker_pane, None, &mut written, || {
                    reached_sender.send(()).unwrap();
                    release_receiver.recv().unwrap();
                });
            tracker_sender.send((succeeded, written)).unwrap();
        });
        started_receiver
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        let _ = reached_receiver.recv_timeout(Duration::from_secs(1));
        fs::write(root.join("tmux-release-capture"), b"").unwrap();

        let answer_result = answer_receiver
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        answering.join().unwrap();
        let _ = release_sender.send(());
        let tracker_result = tracker_receiver
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        tracking.join().unwrap();
        let swipe = current_swipe(&db, &ask.id);
        let api_note_preserved = answer_result.is_ok()
            && swipe.note.as_deref() == Some("preserved API note")
            && swipe.reason.as_deref() == Some("typed")
            && tracker_result == (true, 0);
        assert!(api_note_preserved);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "tracker_ask_completion_preserves_api_note",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn tracker_creates_plan_card_and_reconciles_closed_and_superseded_proposals() {
    if let Some(root) =
        child_root("tracker_creates_plan_card_and_reconciles_closed_and_superseded_proposals")
    {
        let transcript = root.join("session.jsonl");
        let lines = include_str!("../../tests/fixtures/transcript_propose.jsonl")
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let local = root.join("session").join("local");
        fs::create_dir_all(&local).unwrap();
        let token = "x".repeat(40);
        fs::write(
            local.join("planverify-proof-plan.md"),
            format!("Deploy in order. Bearer {token}"),
        )
        .unwrap();
        write_transcript(&root, "/dev/pts/12", &transcript, &lines);
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        fs::write(root.join("tmux-plan-review"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();

        let first_tick = tracker.tick(&db);
        let first = db
            .card("plan:%12:toolu_bdrk_01F9sZDXkT5zNBmzjiCthZTN")
            .unwrap()
            .unwrap()
            .0;
        assert_eq!(first_tick.written, 1);
        assert_eq!(first.title, "Plan ready: planverify-proof");
        assert_eq!(first.status, Some(events::CardStatus::PlanReady));
        assert_eq!(first.source.pane.as_deref(), Some("%12"));
        assert_eq!(first.options[0].label, "Approve");
        assert!(first.options[0].recommended);
        assert_eq!(first.options[1].label, "Refine");
        assert!(first.allow_other && first.answerable);
        assert!(first.body.as_deref().unwrap().contains("Bearer …"));
        assert!(!first.body.as_deref().unwrap().contains(token.as_str()));

        assert_eq!(tracker.tick(&db).written, 0);
        assert_eq!(tracker.proposal_reads, 1);
        let second_call = serde_json::json!({
                "type": "message",
                "message": {
                    "role": "assistant",
                    "content": [{"type": "toolCall", "id": "plan-call-2", "name": "write", "arguments": {"path": "xd://propose", "content": "second plan"}}]
                }
            })
            .to_string();
        let second_result = serde_json::json!({
                "type": "message",
                "message": {
                    "role": "toolResult",
                    "toolCallId": "plan-call-2",
                    "details": {"xdev": {"inner": {"title": "second-plan", "planFilePath": "local://second-plan.md"}}}
                }
            })
            .to_string();
        fs::write(local.join("second-plan.md"), "Second plan.").unwrap();
        let mut newer_lines = lines;
        newer_lines.push(second_call);
        newer_lines.push(second_result);
        write_transcript(&root, "/dev/pts/12", &transcript, &newer_lines);

        let newer_tick = tracker.tick(&db);
        let newer = db.card("plan:%12:plan-call-2").unwrap().unwrap().0;
        assert_eq!(newer_tick.written, 2);
        assert_eq!(newer.title, "Plan ready: second-plan");
        assert_eq!(
            current_swipe(&db, &first.id).reason.as_deref(),
            Some("superseded")
        );
        assert!(db.card(&newer.id).unwrap().unwrap().1.is_none());

        fs::remove_file(root.join("tmux-plan-review")).unwrap();
        fs::write(root.join("tmux-idle-screen"), b"").unwrap();
        let closed_tick = tracker.tick(&db);
        let closed = current_swipe(&db, &newer.id);
        assert_eq!(closed_tick.written, 1);
        assert_eq!(closed.reason.as_deref(), Some("answered in pane"));
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "tracker_creates_plan_card_and_reconciles_closed_and_superseded_proposals",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn tracker_marks_a_plan_for_dsh_only_when_its_planner_is_tagged() {
    if let Some(root) = child_root("tracker_marks_a_plan_for_dsh_only_when_its_planner_is_tagged") {
        let transcript = root.join("session.jsonl");
        let lines = include_str!("../../tests/fixtures/transcript_propose.jsonl")
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let local = root.join("session").join("local");
        fs::create_dir_all(&local).unwrap();
        fs::write(local.join("planverify-proof-plan.md"), "Deploy in order.").unwrap();
        fs::write(local.join("second-plan.md"), "Second plan.").unwrap();
        write_transcript(&root, "/dev/pts/12", &transcript, &lines);
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        fs::write(root.join("tmux-plan-review"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();

        tracker.tick(&db);
        let plain = db
            .card("plan:%12:toolu_bdrk_01F9sZDXkT5zNBmzjiCthZTN")
            .unwrap()
            .unwrap()
            .0;
        assert_eq!(plain.engine, None);
        assert!(plain.refs.is_empty());
        assert_eq!(plain.options[0].description, None);

        // The planner was launched for dsh, so its next proposal is a dsh plan.
        fs::write(
            root.join("tmux-into-%12"),
            br#"["deepseek-v4-pro",null,false]"#,
        )
        .unwrap();
        let second_call = serde_json::json!({
                "type": "message",
                "message": {
                    "role": "assistant",
                    "content": [{"type": "toolCall", "id": "plan-call-2", "name": "write", "arguments": {"path": "xd://propose", "content": "second plan"}}]
                }
            })
            .to_string();
        let second_result = serde_json::json!({
                "type": "message",
                "message": {
                    "role": "toolResult",
                    "toolCallId": "plan-call-2",
                    "details": {"xdev": {"inner": {"title": "second-plan", "planFilePath": "local://second-plan.md"}}}
                }
            })
            .to_string();
        let mut newer_lines = lines;
        newer_lines.push(second_call);
        newer_lines.push(second_result);
        write_transcript(&root, "/dev/pts/12", &transcript, &newer_lines);

        tracker.tick(&db);
        let dsh_plan = db.card("plan:%12:plan-call-2").unwrap().unwrap().0;
        assert_eq!(dsh_plan.engine.as_deref(), Some("dsh"));
        assert_eq!(dsh_plan.refs.len(), 1);
        assert!(
            dsh_plan.refs[0].ends_with("second-plan.md"),
            "{:?}",
            dsh_plan.refs
        );
        assert_eq!(
            dsh_plan.options[0].description.as_deref(),
            Some("A dsh session carries out the plan.")
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "tracker_marks_a_plan_for_dsh_only_when_its_planner_is_tagged",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn tracker_reports_a_plan_review_it_cannot_turn_into_a_card() {
    if let Some(root) = child_root("tracker_reports_a_plan_review_it_cannot_turn_into_a_card") {
        let transcript = root.join("session.jsonl");
        // omp proposed through a result shape the tracker does not know, so no proposal parses.
        let lines = vec![serde_json::json!({
            "type": "message",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "Plan ready."}]}
        })
        .to_string()];
        let local = root.join("session").join("local");
        fs::create_dir_all(&local).unwrap();
        fs::write(local.join("lost-plan.md"), "Lost plan.").unwrap();
        write_transcript(&root, "/dev/pts/12", &transcript, &lines);
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();
        let unreadable = |db: &Db| {
            db.queue(events::now_ms())
                .unwrap()
                .into_iter()
                .filter(|card| card.id.starts_with("plan-unreadable:%12:"))
                .collect::<Vec<_>>()
        };

        // An idle pane that shows no review raises nothing.
        fs::write(root.join("tmux-idle-screen"), b"").unwrap();
        for _ in 0..12 {
            tracker.tick(&db);
        }
        assert!(unreadable(&db).is_empty());

        // The pane works, then settles again with a review on screen.
        fs::remove_file(root.join("tmux-idle-screen")).unwrap();
        fs::write(root.join("tmux-plan-review"), b"").unwrap();
        fs::remove_file(root.join("tmux-waiting")).unwrap();
        fs::write(root.join("tmux-working"), b"").unwrap();
        tracker.tick(&db);
        fs::remove_file(root.join("tmux-working")).unwrap();
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        for _ in 0..12 {
            tracker.tick(&db);
        }
        let cards = unreadable(&db);
        assert_eq!(cards.len(), 1, "{cards:?}");
        assert_eq!(cards[0].kind, Kind::Info);
        assert!(
            cards[0].refs[0].ends_with("lost-plan.md"),
            "{:?}",
            cards[0].refs
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "tracker_reports_a_plan_review_it_cannot_turn_into_a_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn tracker_creates_plan_card_when_review_draws_after_proposal() {
    if let Some(root) = child_root("tracker_creates_plan_card_when_review_draws_after_proposal") {
        let transcript = root.join("session.jsonl");
        let lines = include_str!("../../tests/fixtures/transcript_propose.jsonl")
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let local = root.join("session").join("local");
        fs::create_dir_all(&local).unwrap();
        fs::write(local.join("planverify-proof-plan.md"), "Deploy in order.").unwrap();
        write_transcript(&root, "/dev/pts/12", &transcript, &lines);
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        fs::write(root.join("tmux-idle-screen"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();

        let before = tracker.tick(&db);
        assert_eq!(before.written, 0);
        assert!(
            db.card("plan:%12:toolu_bdrk_01F9sZDXkT5zNBmzjiCthZTN")
                .unwrap()
                .is_none()
        );

        fs::remove_file(root.join("tmux-idle-screen")).unwrap();
        fs::write(root.join("tmux-plan-review"), b"").unwrap();
        let after = tracker.tick(&db);
        assert_eq!(after.written, 1);
        assert!(
            db.card("plan:%12:toolu_bdrk_01F9sZDXkT5zNBmzjiCthZTN")
                .unwrap()
                .unwrap()
                .1
                .is_none()
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "tracker_creates_plan_card_when_review_draws_after_proposal",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}
#[cfg(unix)]
#[test]
fn tracker_plan_card_ids_use_proposal_tool_call_id_across_transcripts() {
    let name = "tracker_plan_card_ids_use_proposal_tool_call_id_across_transcripts";
    if let Some(root) = child_root(name) {
        let first_transcript = root.join("first.jsonl");
        let second_transcript = root.join("second.jsonl");
        let first_local = root.join("first/local");
        let second_local = root.join("second/local");
        fs::create_dir_all(&first_local).unwrap();
        fs::create_dir_all(&second_local).unwrap();
        fs::write(first_local.join("first-plan.md"), "First plan.").unwrap();
        fs::write(second_local.join("second-plan.md"), "Second plan.").unwrap();
        let proposal_lines = |call_id: &str, title: &str, path: &str| {
            vec![
                serde_json::json!({
                    "type": "message",
                    "message": {
                        "role": "assistant",
                        "content": [{
                            "type": "toolCall",
                            "id": call_id,
                            "name": "write",
                            "arguments": {"path": "xd://propose", "content": title}
                        }]
                    }
                })
                .to_string(),
                serde_json::json!({
                    "type": "message",
                    "message": {
                        "role": "toolResult",
                        "toolCallId": call_id,
                        "details": {"xdev": {"inner": {
                            "title": title,
                            "planFilePath": format!("local://{path}")
                        }}}
                    }
                })
                .to_string(),
            ]
        };
        write_transcript(
            &root,
            "/dev/pts/12",
            &first_transcript,
            &proposal_lines("proposal-first", "first-plan", "first-plan.md"),
        );
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        fs::write(root.join("tmux-plan-review"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();

        assert_eq!(tracker.tick(&db).written, 1);
        let first_id = "plan:%12:proposal-first";
        assert_eq!(
            db.card(first_id).unwrap().unwrap().0.title,
            "Plan ready: first-plan"
        );

        write_transcript(
            &root,
            "/dev/pts/12",
            &second_transcript,
            &proposal_lines("proposal-second", "second-plan", "second-plan.md"),
        );
        assert_eq!(tracker.tick(&db).written, 2);
        let second_id = "plan:%12:proposal-second";
        let (second, swipe) = db.card(second_id).unwrap().unwrap();
        assert_eq!(second.title, "Plan ready: second-plan");
        assert!(swipe.is_none());
        assert_eq!(
            current_swipe(&db, first_id).reason.as_deref(),
            Some("superseded")
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "tracker_plan_card_ids_use_proposal_tool_call_id_across_transcripts",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn tracker_closes_deferred_plan_when_source_pane_disappears() {
    if let Some(root) = child_root("tracker_closes_deferred_plan_when_source_pane_disappears") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let pane = pane(&root, "%12", "/dev/pts/12", "π > session");
        let card = plan_card(&pane, 5);
        db.insert_card(&card).unwrap();
        db.swipe(&future_later(&card.id)).unwrap();
        fs::write(root.join("tmux-missing-pane"), b"").unwrap();
        let mut tracker = Tracker::default();
        tracker.states.insert(pane.id.clone(), PaneState::Waiting);

        let tick = tracker.tick(&db);
        let swipe = current_swipe(&db, &card.id);
        assert_eq!(tick.written, 1);
        assert_eq!(swipe.action, "done");
        assert_eq!(swipe.reason.as_deref(), Some("pane exited"));
        assert!(!tracker.states.contains_key(&pane.id));
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "tracker_closes_deferred_plan_when_source_pane_disappears",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn finding_retry_reuses_tagged_pane_after_done_swipe_failure() {
    if let Some(root) = child_root("finding_retry_reuses_tagged_pane_after_done_swipe_failure") {
        let db_path = root.join("triage.db");
        let db = Db::open(&db_path).unwrap();
        let card = finding_card(&root);
        db.insert_card(&card).unwrap();
        let failure = install_swipe_failure(&db_path, "fail_done_swipe", "done");
        let request = answer_req(0, Some("review"));

        let first_result = answer(&db, &card, &request, &in_session("session"), None);
        let pending = current_swipe(&db, &card.id);
        let first_launch_count = new_window_count(&root);
        failure
            .execute_batch("DROP TRIGGER fail_done_swipe;")
            .unwrap();

        let retry_result = answer(&db, &card, &request, &in_session("session"), None);
        let completed = current_swipe(&db, &card.id);
        let retry_reused_pane = first_result.is_err()
            && pending.action == "later"
            && pending.reason.as_deref() == Some("launching %42")
            && first_launch_count == 1
            && retry_result.is_ok()
            && completed.action == "done"
            && completed.reason.as_deref() == Some("launched %42")
            && new_window_count(&root) == 1;
        assert!(retry_reused_pane);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "finding_retry_reuses_tagged_pane_after_done_swipe_failure",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn finding_retry_reuses_pending_pane_after_tag_failure_and_rejects_changed_choice() {
    if let Some(root) =
        child_root("finding_retry_reuses_pending_pane_after_tag_failure_and_rejects_changed_choice")
    {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let card = finding_card(&root);
        db.insert_card(&card).unwrap();
        fs::write(root.join("tmux-fail-first-tag"), b"").unwrap();
        let original = answer_req(0, Some("review"));

        let first_result = answer(&db, &card, &original, &in_session("session"), None);
        let pending_reason = current_swipe(&db, &card.id).reason;
        let changed_option = answer(
            &db,
            &card,
            &answer_req(1, Some("review")),
            &in_session("session"),
            None,
        );
        let changed_note = answer(
            &db,
            &card,
            &answer_req(0, Some("changed")),
            &in_session("session"),
            None,
        );
        let changed_mode = answer(
            &db,
            &card,
            &AnswerReq {
                option: Some(0),
                note: Some("review".to_owned()),
                mode: Some("goal".to_owned()),
                task: Some("investigate".to_owned()),
                ..AnswerReq::default()
            },
            &in_session("session"),
            None,
        );
        let launches_before_retry = new_window_count(&root);
        let retry_result = answer(&db, &card, &original, &in_session("session"), None);
        let completed = current_swipe(&db, &card.id);
        let different_choice = |result: &Result<(), String>| {
            result.as_ref().err().map(String::as_str)
                == Some("finding pane was launched with a different answer")
        };
        let retry_contract = first_result.is_err()
            && pending_reason.as_deref() == Some("launching %42")
            && different_choice(&changed_option)
            && different_choice(&changed_note)
            && different_choice(&changed_mode)
            && launches_before_retry == 1
            && retry_result.is_ok()
            && completed.action == "done"
            && completed.option == Some(0)
            && completed.note.as_deref() == Some("review")
            && completed.reason.as_deref() == Some("launched %42")
            && tag_call_count(&root) == 2
            && new_window_count(&root) == 1;
        assert!(retry_contract);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "finding_retry_reuses_pending_pane_after_tag_failure_and_rejects_changed_choice",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn finding_questions_skip_and_keep_record_done_without_a_launch() {
    if let Some(root) = child_root("finding_questions_skip_and_keep_record_done_without_a_launch") {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let card = question_finding_card(&root);
        db.insert_card(&card).unwrap();
        let request = question_req(vec![picked(1), picked(1), picked(0)], Some("review"));
        let result = answer(&db, &card, &request, &in_session("session"), None);
        let swipe = current_swipe(&db, &card.id);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(swipe.action, "done");
        assert_eq!(swipe.option, None);
        assert_eq!(
            swipe.text.as_deref(),
            Some("1. Supplier: Skip; 2. Stock: Keep; 3. Note: skip")
        );
        assert_eq!(swipe.note.as_deref(), Some("review"));
        assert_eq!(swipe.reason.as_deref(), Some("answered"));
        assert_eq!(new_window_count(&root), 0);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "finding_questions_skip_and_keep_record_done_without_a_launch",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn finding_question_answers_are_validated_before_anything_is_recorded() {
    if let Some(root) =
        child_root("finding_question_answers_are_validated_before_anything_is_recorded")
    {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let card = question_finding_card(&root);
        db.insert_card(&card).unwrap();
        let rejected = [
            (
                AnswerReq {
                    option: Some(0),
                    answers: vec![picked(0), picked(0), picked(0)],
                    ..AnswerReq::default()
                },
                "finding questions take answers, not a top-level option or text",
            ),
            (
                question_req(vec![picked(0)], None),
                "finding answer needs one answer per question",
            ),
            (
                question_req(vec![picked(2), picked(0), picked(0)], None),
                "option is out of range or selects Other",
            ),
            (
                question_req(vec![picked(0), typed("custom"), picked(0)], None),
                "Stock does not take custom text",
            ),
            (
                question_req(vec![picked(0), picked(0), typed("   ")], None),
                "Other requires nonempty text",
            ),
            (
                AnswerReq {
                    task: Some("investigate".to_owned()),
                    ..question_req(vec![picked(0), picked(0), picked(0)], None)
                },
                "finding questions take every task except investigate",
            ),
        ];
        for (request, message) in rejected {
            assert_eq!(
                answer(&db, &card, &request, &in_session("session"), None).unwrap_err(),
                message
            );
        }
        assert!(
            db.card(&card.id).unwrap().unwrap().1.is_none(),
            "a rejected answer leaves the card queued"
        );
        assert_eq!(new_window_count(&root), 0);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "finding_question_answers_are_validated_before_anything_is_recorded",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn finding_questions_with_actions_launch_one_brief_with_every_decision_and_the_image() {
    if let Some(root) = child_root(
        "finding_questions_with_actions_launch_one_brief_with_every_decision_and_the_image",
    ) {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let card = question_finding_card(&root);
        db.insert_card(&card).unwrap();
        let image_path = root.join("shot.png");
        fs::write(&image_path, b"png").unwrap();
        let image = crate::uploads::Upload {
            path: fs::canonicalize(&image_path).unwrap(),
            base64: "iVBORw0KGgo=".to_owned(),
            media_type: "image/png".to_owned(),
            name: "shot.png".to_owned(),
        };
        let request = question_req(
            vec![picked(0), picked(0), typed("Keep the audit log")],
            Some("review all"),
        );
        let result = answer(&db, &card, &request, &in_session("session"), Some(&image));
        let swipe = current_swipe(&db, &card.id);
        let briefs: Vec<PathBuf> = fs::read_dir(root.join("briefs"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(swipe.action, "done");
        assert_eq!(swipe.option, None);
        assert_eq!(
            swipe.text.as_deref(),
            Some(
                "Act: 1. Supplier: Do as recommended; 2. Stock: Investigate first; 3. Note: Other: Keep the audit log"
            )
        );
        assert_eq!(swipe.note.as_deref(), Some("review all"));
        assert_eq!(swipe.reason.as_deref(), Some("launched %42"));
        assert_eq!(new_window_count(&root), 1);
        let log = fs::read_to_string(root.join("tmux.log")).unwrap_or_default();
        assert!(
            log.contains(&format!("Attached image: @{}", image.path.display())),
            "{log}"
        );
        assert_eq!(briefs.len(), 1);
        let brief = fs::read_to_string(&briefs[0]).unwrap();
        assert!(
            brief
                .contains("### 1. Supplier\nSupplier?\nDecision: Do as recommended\nDirection: \n"),
            "{brief}"
        );
        assert!(
            brief.contains("### 2. Stock\nStock?\nDecision: Investigate first\nDirection: \n"),
            "{brief}"
        );
        assert!(
            brief.contains("### 3. Note\nNote?\nDecision: Other\nDirection: Keep the audit log\n"),
            "{brief}"
        );
        assert!(
            brief.contains(FINDING_ANSWER_RULES) && brief.contains(GOAL_INSTRUCTION),
            "{brief}"
        );
        assert!(brief.contains(&format!("## Direction from the user (overrides the action and any skill)\n{ACT_DIRECTION}\n\nreview all\n")), "{brief}");
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "finding_questions_with_actions_launch_one_brief_with_every_decision_and_the_image",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn finding_question_retry_reuses_the_launch_only_for_the_same_answers() {
    if let Some(root) =
        child_root("finding_question_retry_reuses_the_launch_only_for_the_same_answers")
    {
        fs::write(root.join("tmux-fail-first-tag"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let card = question_finding_card(&root);
        db.insert_card(&card).unwrap();
        let launch = in_session("session");
        let original = question_req(
            vec![picked(0), picked(0), typed("Keep the audit log")],
            Some("review all"),
        );
        let other_decision = question_req(
            vec![picked(0), picked(1), typed("Keep the audit log")],
            Some("review all"),
        );
        let other_note = question_req(
            vec![picked(0), picked(0), typed("Keep the audit log")],
            Some("changed"),
        );
        let first = answer(&db, &card, &original, &launch, None);
        let pending = current_swipe(&db, &card.id);
        let changed_decision = answer(&db, &card, &other_decision, &launch, None);
        let changed_note = answer(&db, &card, &other_note, &launch, None);
        let launches_before_retry = new_window_count(&root);
        let retry = answer(&db, &card, &original, &launch, None);
        let completed = current_swipe(&db, &card.id);
        assert!(first.is_err(), "{first:?}");
        assert_eq!(pending.reason.as_deref(), Some("launching %42"));
        assert_eq!(
            changed_decision.unwrap_err(),
            "finding pane was launched with a different answer"
        );
        assert_eq!(
            changed_note.unwrap_err(),
            "finding pane was launched with a different answer"
        );
        assert_eq!(launches_before_retry, 1);
        assert!(retry.is_ok(), "{retry:?}");
        assert_eq!(completed.action, "done");
        assert_eq!(completed.option, None);
        assert_eq!(completed.reason.as_deref(), Some("launched %42"));
        assert_eq!(new_window_count(&root), 1);
        assert_eq!(tag_call_count(&root), 2);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "finding_question_retry_reuses_the_launch_only_for_the_same_answers",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn finding_retry_tags_pane_when_pending_swipe_write_fails() {
    if let Some(root) = child_root("finding_retry_tags_pane_when_pending_swipe_write_fails") {
        let db_path = root.join("triage.db");
        let db = Db::open(&db_path).unwrap();
        let card = finding_card(&root);
        db.insert_card(&card).unwrap();
        let failure = install_swipe_failure(&db_path, "fail_pending_swipe", "later");
        let request = answer_req(0, Some("review"));

        let first_result = answer(&db, &card, &request, &in_session("session"), None);
        let no_pending_swipe = db.card(&card.id).unwrap().unwrap().1.is_none();
        let tagged_before_retry = root.join("tmux-tag-%42").exists();
        let first_launch_count = new_window_count(&root);
        failure
            .execute_batch("DROP TRIGGER fail_pending_swipe;")
            .unwrap();

        let retry_result = answer(&db, &card, &request, &in_session("session"), None);
        let completed = db.card(&card.id).unwrap().unwrap().1;
        let retry_reused_tagged_pane = first_result.is_err()
            && no_pending_swipe
            && tagged_before_retry
            && first_launch_count == 1
            && retry_result.is_ok()
            && completed.as_ref().is_some_and(|swipe| {
                swipe.action == "done" && swipe.reason.as_deref() == Some("launched %42")
            })
            && new_window_count(&root) == 1;
        assert!(retry_reused_tagged_pane);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "finding_retry_tags_pane_when_pending_swipe_write_fails",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

fn user_brief_line() -> String {
    serde_json::json!({
            "type": "message",
            "id": "u1",
            "message": {
                "role": "user",
                "content": [{"type": "text", "text":
                    "<file name=\"/home/x/.local/share/triage/briefs/triage-brief-x.md\">\ncarry it out"}]
            }
        })
        .to_string()
}

fn assistant_text_line(id: &str, text: &str) -> String {
    serde_json::json!({
        "type": "message",
        "id": id,
        "message": {
            "role": "assistant",
            "stopReason": "stop",
            "content": [{"type": "text", "text": text}]
        }
    })
    .to_string()
}

#[cfg(unix)]
#[test]
fn interrupted_dispatched_pane_does_not_raise_unreported() {
    if let Some(root) = child_root("interrupted_dispatched_pane_does_not_raise_unreported") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_brief_line(),
                assistant_entry("a1", "aborted", None, None),
            ],
        );
        fs::write(root.join("tmux-dead"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let written = Tracker::default().tick(&db).written;
        assert_eq!(written, 0);
        assert!(db.queue(events::now_ms()).unwrap().is_empty());
        return;
    }
    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "interrupted_dispatched_pane_does_not_raise_unreported",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}
#[cfg(unix)]
#[test]
fn stopped_dispatched_pane_still_raises_unreported() {
    if let Some(root) = child_root("stopped_dispatched_pane_still_raises_unreported") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_brief_line(),
                assistant_entry("a1", "stop", Some("Still incomplete."), None),
            ],
        );
        fs::write(root.join("tmux-dead"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        Tracker::default().tick(&db);
        assert!(
            db.queue(events::now_ms())
                .unwrap()
                .iter()
                .any(|card| card.title == "Unreported: Still incomplete.")
        );
        return;
    }
    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "stopped_dispatched_pane_still_raises_unreported",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[test]
fn dead_dispatched_pane_without_report_raises_one_warning_card() {
    if let Some(root) = child_root("dead_dispatched_pane_without_report_raises_one_warning_card") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_brief_line(),
                assistant_text_line("a1", "Weekly audit is live, details follow."),
            ],
        );
        fs::write(root.join("tmux-dead"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();

        let first = tracker.tick(&db).written;
        let second = tracker.tick(&db).written;
        let queue = db.queue(events::now_ms()).unwrap();
        let card = queue.first();
        let raised = first == 1
            && second == 0
            && card.is_some_and(|card| {
                card.id == "exited:%12:a1"
                    && card.title == "Unreported: Weekly audit is live, details follow."
                    && card.level.as_deref() == Some("warn")
                    && card.body.as_deref() == Some("Weekly audit is live, details follow.")
                    && card.refs == [transcript.display().to_string()]
            });
        assert!(raised, "queue: {queue:?}");
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "dead_dispatched_pane_without_report_raises_one_warning_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn dead_dispatched_pane_with_report_makes_no_card() {
    if let Some(root) = child_root("dead_dispatched_pane_with_report_makes_no_card") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_brief_line(),
                assistant_text_line("a1", "ENVOY_STATUS: complete\n\nAll done."),
            ],
        );
        fs::write(root.join("tmux-dead"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();

        let written = tracker.tick(&db).written;
        assert!(written == 0 && db.queue(events::now_ms()).unwrap().is_empty());
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "dead_dispatched_pane_with_report_makes_no_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn dead_interactive_pane_makes_no_card() {
    if let Some(root) = child_root("dead_interactive_pane_makes_no_card") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_text_line("a1", "Just chatting with the user.")],
        );
        fs::write(root.join("tmux-dead"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();

        let written = tracker.tick(&db).written;
        assert!(written == 0 && db.queue(events::now_ms()).unwrap().is_empty());
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "dead_interactive_pane_makes_no_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn omp_title_flicker_makes_no_exit_card() {
    if let Some(root) = child_root("omp_title_flicker_makes_no_exit_card") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_brief_line(),
                assistant_text_line("a1", "Still working, title blinked."),
            ],
        );
        fs::write(root.join("tmux-title-gone"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();

        let written = tracker.tick(&db).written;
        assert!(written == 0 && db.queue(events::now_ms()).unwrap().is_empty());
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "omp_title_flicker_makes_no_exit_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn dead_pane_whose_session_runs_elsewhere_makes_no_card() {
    if let Some(root) = child_root("dead_pane_whose_session_runs_elsewhere_makes_no_card") {
        let transcript = root.join("transcript.jsonl");
        // Both ttys are fake and far above any real pty, so a pty the kernel hands another test
        // can never share one of these breadcrumbs.
        fs::write(root.join("tmux-tty"), b"/dev/pts/9012\n").unwrap();
        write_transcript(
            &root,
            "/dev/pts/9012",
            &transcript,
            &[
                user_brief_line(),
                assistant_text_line("a1", "Resumed in another pane, still going."),
            ],
        );
        fs::write(root.join("tmux-tty-13"), b"/dev/pts/9013\n").unwrap();
        map_transcript(&root, "/dev/pts/9013", &transcript);
        fs::write(root.join("tmux-dead"), b"").unwrap();
        fs::write(root.join("tmux-second-pane"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();

        let written = tracker.tick(&db).written;
        let queued = db.queue(events::now_ms()).unwrap();
        let exited = queued
            .iter()
            .filter(|card| card.id.starts_with("exited:"))
            .count();
        // The live pane that resumed the session now earns a plain-reply
        // card; the dead pane itself still raises no exit card.
        assert!(written == 1 && queued.iter().any(|card| card.id == "done:%13:a1") && exited == 0);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "dead_pane_whose_session_runs_elsewhere_makes_no_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
fn new_pty() -> (fs::File, String) {
    use std::os::fd::RawFd;
    use std::os::unix::io::AsRawFd;

    let master = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/ptmx")
        .unwrap();
    let mut number: RawFd = 0;
    let result = unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCGPTN, &mut number) };
    assert_eq!(result, 0, "TIOCGPTN failed");
    (master, format!("/dev/pts/{number}"))
}

#[cfg(unix)]
fn age_crumb(root: &Path, tty: &str) {
    let sessions = root.join(".omp/agent/terminal-sessions");
    let name = Path::new(tty).file_name().unwrap();
    let crumb = sessions.join(format!("pts-{}", name.to_string_lossy()));
    let old = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(60))
        .unwrap();
    fs::File::options()
        .write(true)
        .open(&crumb)
        .unwrap()
        .set_modified(old)
        .unwrap();
}

#[cfg(unix)]
#[test]
fn restored_pane_skips_reply_handled_under_old_pane_id() {
    if let Some(root) = child_root("restored_pane_skips_reply_handled_under_old_pane_id") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_text_line(
                "a1",
                "Weekly audit is live, details follow.",
            )],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let old = info_card("done:%7:a1", "%7");
        db.insert_card(&old).unwrap();
        assert!(record_swipe(
            &db,
            &old.id,
            "done",
            Some(0),
            None,
            None,
            None
        ));
        let mut tracker = Tracker::default();

        let written = tracker.tick(&db).written;
        assert!(
            written == 0 && db.card("done:%12:a1").unwrap().is_none(),
            "queue: {:?}",
            done_cards(&db)
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "restored_pane_skips_reply_handled_under_old_pane_id",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn restored_pane_requeues_reply_closed_only_by_pane_exit() {
    if let Some(root) = child_root("restored_pane_requeues_reply_closed_only_by_pane_exit") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_text_line(
                "a1",
                "Weekly audit is live, details follow.",
            )],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let old = info_card("done:%7:a1", "%7");
        db.insert_card(&old).unwrap();
        assert!(record_swipe(
            &db,
            &old.id,
            "done",
            None,
            None,
            None,
            Some("pane exited".to_owned())
        ));
        let mut tracker = Tracker::default();

        let written = tracker.tick(&db).written;
        assert!(
            written == 1
                && db
                    .card("done:%12:a1")
                    .unwrap()
                    .is_some_and(|(_, swipe)| swipe.is_none()),
            "queue: {:?}",
            done_cards(&db)
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "restored_pane_requeues_reply_closed_only_by_pane_exit",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn restored_pane_takes_over_reply_queued_for_gone_pane() {
    if let Some(root) = child_root("restored_pane_takes_over_reply_queued_for_gone_pane") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_text_line(
                "a1",
                "Weekly audit is live, details follow.",
            )],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let old = info_card("done:%7:a1", "%7");
        db.insert_card(&old).unwrap();
        let mut tracker = Tracker::default();

        let written = tracker.tick(&db).written;
        let old_swipe = current_swipe(&db, &old.id);
        let queue = done_cards(&db);
        assert!(
            written == 2
                && old_swipe.reason.as_deref() == Some("pane exited")
                && queue.len() == 1
                && queue[0].id == "done:%12:a1",
            "queue: {queue:?}, old swipe: {old_swipe:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "restored_pane_takes_over_reply_queued_for_gone_pane",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn reply_queued_for_live_pane_is_not_queued_twice() {
    if let Some(root) = child_root("reply_queued_for_live_pane_is_not_queued_twice") {
        let (_pty, tty13) = new_pty();
        fs::write(root.join("tmux-tty-13"), format!("{tty13}\n")).unwrap();
        let transcript13 = root.join("transcript-13.jsonl");
        write_transcript(
            &root,
            &tty13,
            &transcript13,
            &[assistant_text_line(
                "a1",
                "Queued on the live pane already.",
            )],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let prior = info_card("done:%13:a1", "%13");
        db.insert_card(&prior).unwrap();
        fs::write(root.join("tmux-second-pane"), b"").unwrap();
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_text_line(
                "a1",
                "Queued on the live pane already.",
            )],
        );
        let mut tracker = Tracker::default();

        let written = tracker.tick(&db).written;
        let queued = done_cards(&db);
        assert!(
            written == 0
                && db.card("done:%12:a1").unwrap().is_none()
                && queued.iter().any(|card| card.id == "done:%13:a1")
                && db
                    .card("done:%13:a1")
                    .unwrap()
                    .is_some_and(|(_, swipe)| swipe.is_none()),
            "queue: {queued:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "reply_queued_for_live_pane_is_not_queued_twice",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn reused_pane_id_closes_old_pane_card_as_exited() {
    if let Some(root) = child_root("reused_pane_id_closes_old_pane_card_as_exited") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let (_pty, tty12) = new_pty();
        fs::write(root.join("tmux-tty"), format!("{tty12}\n")).unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            &tty12,
            &transcript,
            &[assistant_text_line("a1", "The new pane's own reply.")],
        );
        // The second pane's tty is fake and far above any real pty, so a pty the first pane
        // gets from the kernel can never share its breadcrumb.
        fs::write(root.join("tmux-second-pane"), b"").unwrap();
        fs::write(root.join("tmux-tty-13"), b"/dev/pts/9013\n").unwrap();
        let transcript13 = root.join("transcript-13.jsonl");
        write_transcript(
            &root,
            "/dev/pts/9013",
            &transcript13,
            &[assistant_text_line("e1", "Second pane reply.")],
        );
        let db = Db::open(&root.join("triage.db")).unwrap();
        let stale = Card {
            created_ms: 1,
            ..info_card("done:%12:e1", "%12")
        };
        db.insert_card(&stale).unwrap();
        let mut tracker = Tracker::default();

        let written = tracker.tick(&db).written;
        let stale_swipe = current_swipe(&db, &stale.id);
        let queued = done_cards(&db);
        assert!(
            written == 3
                && stale_swipe.reason.as_deref() == Some("pane exited")
                && queued.iter().any(|card| card.id == "done:%12:a1")
                && queued.iter().any(|card| card.id == "done:%13:e1"),
            "queue: {queued:?}, stale swipe: {stale_swipe:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "reused_pane_id_closes_old_pane_card_as_exited",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn card_of_old_pane_with_reused_id_moves_to_reply_pane() {
    if let Some(root) = child_root("card_of_old_pane_with_reused_id_moves_to_reply_pane") {
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[assistant_text_line("e1", "Pane twelve's reply.")],
        );
        let (_pty, tty13) = new_pty();
        fs::write(root.join("tmux-second-pane"), b"").unwrap();
        fs::write(root.join("tmux-tty-13"), format!("{tty13}\n")).unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let prior = Card {
            created_ms: 1,
            ..info_card("done:%13:e1", "%13")
        };
        db.insert_card(&prior).unwrap();
        let mut tracker = Tracker::default();

        let written = tracker.tick(&db).written;
        let prior_swipe = current_swipe(&db, &prior.id);
        let queued = done_cards(&db);
        assert!(
            written == 2
                && prior_swipe.reason.as_deref() == Some("pane exited")
                && queued.len() == 1
                && queued[0].id == "done:%12:e1",
            "queue: {queued:?}, prior swipe: {prior_swipe:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "card_of_old_pane_with_reused_id_moves_to_reply_pane",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn handled_exit_card_is_not_raised_again_under_new_pane_id() {
    if let Some(root) = child_root("handled_exit_card_is_not_raised_again_under_new_pane_id") {
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            "/dev/pts/12",
            &transcript,
            &[
                user_brief_line(),
                assistant_text_line("a1", "Unreported work."),
            ],
        );
        fs::write(root.join("tmux-dead"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let old = info_card("exited:%7:a1", "%7");
        db.insert_card(&old).unwrap();
        assert!(record_swipe(
            &db,
            &old.id,
            "done",
            Some(0),
            None,
            None,
            None
        ));
        let mut tracker = Tracker::default();

        let written = tracker.tick(&db).written;
        assert!(
            written == 0
                && db.card("exited:%12:a1").unwrap().is_none()
                && db.queue(events::now_ms()).unwrap().is_empty(),
            "queue: {:?}",
            db.queue(events::now_ms()).unwrap()
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "handled_exit_card_is_not_raised_again_under_new_pane_id",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn stale_breadcrumb_makes_no_card_until_omp_rewrites_it() {
    if let Some(root) = child_root("stale_breadcrumb_makes_no_card_until_omp_rewrites_it") {
        let (_pty, tty12) = new_pty();
        fs::write(root.join("tmux-tty"), format!("{tty12}\n")).unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            &tty12,
            &transcript,
            &[assistant_text_line(
                "a1",
                "Fresh reply on a reused pts number.",
            )],
        );
        age_crumb(&root, &tty12);
        fs::write(root.join("tmux-waiting"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();

        let first = tracker.tick(&db).written;
        let first_cards = done_cards(&db);
        map_transcript(&root, &tty12, &transcript);
        let second = tracker.tick(&db).written;
        let queued = done_cards(&db);
        assert!(
            first == 0
                && first_cards.is_empty()
                && second == 1
                && queued.len() == 1
                && queued[0].id == "done:%12:a1",
            "first: {first}, queue: {queued:?}"
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "stale_breadcrumb_makes_no_card_until_omp_rewrites_it",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn stale_breadcrumb_on_shell_pane_raises_no_exit_card() {
    if let Some(root) = child_root("stale_breadcrumb_on_shell_pane_raises_no_exit_card") {
        let (_pty, tty12) = new_pty();
        fs::write(root.join("tmux-tty"), format!("{tty12}\n")).unwrap();
        let transcript = root.join("transcript.jsonl");
        write_transcript(
            &root,
            &tty12,
            &transcript,
            &[
                user_brief_line(),
                assistant_text_line("a1", "Unreported work."),
            ],
        );
        age_crumb(&root, &tty12);
        fs::write(root.join("tmux-dead"), b"").unwrap();
        let db = Db::open(&root.join("triage.db")).unwrap();
        let mut tracker = Tracker::default();

        let written = tracker.tick(&db).written;
        assert!(
            written == 0 && db.queue(events::now_ms()).unwrap().is_empty(),
            "queue: {:?}",
            db.queue(events::now_ms()).unwrap()
        );
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "stale_breadcrumb_on_shell_pane_raises_no_exit_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[test]
fn session_id_is_read_from_the_transcript_name() {
    assert_eq!(
        session_id(
            "/home/u/.omp/agent/sessions/-tmp/2026-11-08T22-33-32-271Z_01a1bd4b-9f6f-74e6-bf2d-8d1618a31655.jsonl"
        )
        .as_deref(),
        Some("01a1bd4b-9f6f-74e6-bf2d-8d1618a31655")
    );
    assert_eq!(session_id("/tmp/notes.txt"), None);
    assert_eq!(
        session_id("/tmp/2026-11-08T22-33-32-271Z_not-a-uuid.jsonl"),
        None
    );
}

#[cfg(unix)]
#[test]
fn restore_opens_a_window_running_omp_restore_and_resolves_the_card() {
    if let Some(root) =
        child_root("restore_opens_a_window_running_omp_restore_and_resolves_the_card")
    {
        let db = Db::open(&root.join("triage.db")).unwrap();
        let transcript =
            root.join("2026-11-08T22-33-32-271Z_01a1bd4b-9f6f-74e6-bf2d-8d1618a31655.jsonl");
        fs::write(&transcript, b"").unwrap();
        let mut card = info_card("exited:%12:t1", "%12");
        card.refs = vec![transcript.display().to_string()];
        card.source.cwd = root.display().to_string();
        db.insert_card(&card).unwrap();
        let result = restore(&db, &card, &in_session("session"));
        let swipe = current_swipe(&db, &card.id);
        let log = fs::read_to_string(root.join("tmux.log")).unwrap_or_default();
        let launch = log
            .lines()
            .find(|line| line.starts_with("new-window "))
            .map(str::to_owned);

        let refused = info_card("done:%12:a1", "%12");
        db.insert_card(&refused).unwrap();
        let refusal = restore(&db, &refused, &in_session("session"));
        let mut broken = info_card("exited:%12:broken", "%12");
        broken.refs = vec![root.join("transcript.jsonl").display().to_string()];
        db.insert_card(&broken).unwrap();
        let no_id = restore(&db, &broken, &in_session("session"));

        assert!(
            result.is_ok()
                && swipe.text.as_deref() == Some("Restore run")
                && swipe.reason.as_deref() == Some("restored %42")
                && launch
                    .as_deref()
                    .is_some_and(|line| line.contains(" -t session: ")
                        && line.contains(&format!("-c {}", root.display()))
                        && line.contains("omp --restore '01a1bd4b-9f6f-74e6-bf2d-8d1618a31655'")),
            "result: {result:?}, swipe: {swipe:?}, launch: {launch:?}"
        );
        assert!(refusal.is_err() && db.card(&refused.id).unwrap().unwrap().1.is_none());
        assert!(no_id.is_err());
        assert_eq!(new_window_count(&root), 1);
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "restore_opens_a_window_running_omp_restore_and_resolves_the_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

const BRIDGE_SECRET: &str = "test-bridge-secret";
const NOW: i64 = 1_800_000_000_000;
const SID: &str = "session-7f3a9c10";

#[derive(Default)]
struct BridgeData {
    pid: u32,
    launch_id: String,
    syncing: bool,
    sessions: Vec<Value>,
    pending: Vec<Value>,
    states: HashMap<String, Value>,
    events: HashMap<String, Vec<Value>>,
    requests: usize,
    reads: Vec<String>,
    posts: Vec<(String, Value)>,
    // refuse_workspace answers a launch that names a workspace the way a host older
    // than workspaces does.
    refuse_workspace: bool,
    // plan_decisions says the host decides a plan the model wrote as text, the way a
    // host that carries the route does.
    plan_decisions: bool,
    // slow_launch_started is the session the host starts before its launch answer
    // fails. The next launch lists it and then answers the error, which is what a
    // loaded host does: the session exists, the caller gave up.
    slow_launch_started: Option<Value>,
    // launch_error is the error the next launch answers, when it answers one.
    launch_error: Option<String>,
    // prompt_refusal is the answer the next prompt gets instead of being queued, in the
    // bridge's words, with the status it comes with.
    prompt_refusal: Option<(u16, String)>,
    // list_fails answers GET /v1/sessions with the failure a stalled projection sweep
    // produces, while every other route keeps working.
    list_fails: bool,
    // archive_delay holds the archive answer back, the way a loaded dsh finishes an archive after
    // the caller has given up. The archive is recorded only when it answers.
    archive_delay: Duration,
    // archive_error answers POST /v1/archive with this error.
    archive_error: Option<String>,
    // state_error answers GET /v1/state with this error, the way a host too busy to list its
    // sessions does.
    state_error: Option<String>,
    // name_answer is the text POST /v1/ask answers with, the name a host's title model
    // reads out of a brief. None answers no route, the way a host without the ask leaves it.
    name_answer: Option<String>,
}

impl BridgeData {
    fn route(&mut self, method: Method, uri: Uri, body: &[u8]) -> (StatusCode, Value) {
        self.requests += 1;
        let path = uri.path().to_owned();
        let sid = query_value(&uri, "sessionId");
        if method == Method::GET {
            self.reads.push(uri.to_string());
        }
        match (method.as_str(), path.as_str()) {
            ("GET", "/v1/sessions") if self.list_fails => (
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"error": "session/list: timeout"}),
            ),
            ("GET", "/v1/sessions") => (
                StatusCode::OK,
                json!({"pid": self.pid, "items": self.sessions, "planDecisions": self.plan_decisions}),
            ),
            ("GET", "/v1/pending") if self.syncing => {
                (StatusCode::SERVICE_UNAVAILABLE, json!({"error": "syncing"}))
            }
            ("GET", "/v1/pending") => (
                StatusCode::OK,
                json!({"pid": self.pid, "items": self.pending}),
            ),
            ("GET", "/v1/state") if self.state_error.is_some() => {
                (StatusCode::BAD_GATEWAY, json!({"error": self.state_error}))
            }
            ("GET", "/v1/state") if !self.listed(&sid) => {
                (StatusCode::NOT_FOUND, json!({"error": "session not found"}))
            }
            ("GET", "/v1/state") => {
                let state = self
                    .states
                    .get(&sid)
                    .cloned()
                    .unwrap_or_else(|| json!({"running": false, "pendingInput": []}));
                (StatusCode::OK, state)
            }
            ("GET", "/v1/events") => {
                let items = self.events.get(&sid).cloned().unwrap_or_default();
                (StatusCode::OK, json!({"items": items}))
            }
            ("GET", "/v1/models") if self.name_answer.is_some() => (
                StatusCode::OK,
                json!({"default": "FallbacksChain/Auto", "models": [
                    {"provider": "FallbacksChain", "model": "Auto", "selector": "FallbacksChain/Auto", "name": "Auto opencode-go: DeepSeek V4.1 Flash", "efforts": ["low", "high", "max"]},
                    {"provider": "deepseek-official", "model": "deepseek-flash", "selector": "deepseek-official/deepseek-flash", "name": "deepseek-flash", "efforts": ["off", "low", "high", "max"]},
                ]}),
            ),
            ("POST", _) => {
                let value: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                if path == "/v1/archive" {
                    if let Some(error) = self.archive_error.clone() {
                        self.posts.push((path, value));
                        return (StatusCode::BAD_GATEWAY, json!({"error": error}));
                    }
                }
                if path == "/v1/launch" && self.refuse_workspace && !value["workspace"].is_null() {
                    self.posts.push((path.clone(), value));
                    return (
                        StatusCode::BAD_REQUEST,
                        json!({"error": "cwd must be an absolute path"}),
                    );
                }
                if path == "/v1/launch" {
                    let started = self.slow_launch_started.take();
                    let sid = value["sessionId"].as_str().map(str::to_owned).or_else(|| {
                        started
                            .as_ref()
                            .and_then(|started| started["sessionId"].as_str())
                            .map(str::to_owned)
                    });
                    if let Some(started) = started {
                        self.sessions.push(started);
                    }
                    if let Some(error) = self.launch_error.take() {
                        self.posts.push((path, value));
                        return (
                            StatusCode::BAD_GATEWAY,
                            json!({"error": error, "sessionId": sid}),
                        );
                    }
                }
                if path == "/v1/ask" {
                    let reply = match self.name_answer.clone() {
                        Some(text) => {
                            json!({"sessionId": "session-name", "text": text, "reason": "completed"})
                        }
                        None => json!({"error": "no route"}),
                    };
                    self.posts.push((path, value));
                    return (StatusCode::OK, reply);
                }
                if path == "/v1/prompt"
                    && let Some((status, error)) = self.prompt_refusal.take()
                {
                    self.posts.push((path, value));
                    return (
                        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
                        json!({"error": error}),
                    );
                }
                let reply = if path == "/v1/launch" {
                    let launched = value["sessionId"]
                        .as_str()
                        .unwrap_or(&self.launch_id)
                        .to_owned();
                    json!({"sessionId": launched})
                } else {
                    json!({"ok": true})
                };
                self.posts.push((path, value));
                (StatusCode::OK, reply)
            }
            _ => (StatusCode::NOT_FOUND, json!({"error": "no route"})),
        }
    }

    fn listed(&self, sid: &str) -> bool {
        self.sessions
            .iter()
            .any(|item| item["sessionId"].as_str() == Some(sid))
    }
}

fn query_value(uri: &Uri, key: &str) -> String {
    uri.query()
        .unwrap_or_default()
        .split('&')
        .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
        .unwrap_or_default()
        .to_owned()
}

async fn bridge_route(
    State(store): State<Arc<Mutex<BridgeData>>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let bearer = format!("Bearer {BRIDGE_SECRET}");
    if headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        != Some(bearer.as_str())
    {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({"error": "unauthorized"})),
        )
            .into_response();
    }
    // Holds the archive back outside the store lock, so the route still answers other calls.
    let delay = store.lock().unwrap().archive_delay;
    if uri.path() == "/v1/archive" && !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
    let (status, reply) = store.lock().unwrap().route(method, uri, &body);
    (status, axum::Json(reply)).into_response()
}

struct FakeBridge {
    store: Arc<Mutex<BridgeData>>,
    api: String,
    host: PathBuf,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl FakeBridge {
    fn start(root: &Path) -> Self {
        let store = Arc::new(Mutex::new(BridgeData {
            pid: 4242,
            launch_id: "session-new".to_owned(),
            ..BridgeData::default()
        }));
        let (address_tx, address_rx) = mpsc::channel();
        let (stop, stop_rx) = tokio::sync::oneshot::channel();
        let served = Arc::clone(&store);
        let thread = thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async move {
                    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                    address_tx.send(listener.local_addr().unwrap()).unwrap();
                    let router = axum::Router::new()
                        .fallback(bridge_route)
                        .with_state(served);
                    axum::serve(listener, router)
                        .with_graceful_shutdown(async move {
                            let _ = stop_rx.await;
                        })
                        .await
                        .unwrap();
                });
        });
        let api = format!("http://{}", address_rx.recv().unwrap());
        let host = root.join("dsh-host.json");
        write_host(&host, &api, BRIDGE_SECRET);
        Self {
            store,
            api,
            host,
            stop: Some(stop),
            thread: Some(thread),
        }
    }

    fn host(&self) -> &Path {
        &self.host
    }

    fn launch(&self) -> Launch {
        Launch {
            engine: Engine::Dsh,
            dsh_host: Some(self.host.clone()),
            ..Launch::default()
        }
    }

    fn edit(&self, edit: impl FnOnce(&mut BridgeData)) {
        edit(&mut self.store.lock().unwrap());
    }

    fn posts(&self, path: &str) -> Vec<Value> {
        self.store
            .lock()
            .unwrap()
            .posts
            .iter()
            .filter(|(route, _)| route == path)
            .map(|(_, body)| body.clone())
            .collect()
    }

    fn reads(&self, prefix: &str) -> usize {
        self.store
            .lock()
            .unwrap()
            .reads
            .iter()
            .filter(|read| read.starts_with(prefix))
            .count()
    }

    fn requests(&self) -> usize {
        self.store.lock().unwrap().requests
    }
}

impl Drop for FakeBridge {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn write_host(path: &Path, api: &str, secret: &str) {
    fs::write(
        path,
        json!({"api": api, "secret": secret, "pid": 4242}).to_string(),
    )
    .unwrap();
}

fn dsh_db(scratch: &Scratch) -> Db {
    Db::open(&scratch.path().join("triage.db")).unwrap()
}

fn dsh_tick(tracker: &mut Tracker, db: &Db, host: Option<&Path>, now: i64) -> usize {
    tracker.dsh_tick_at(db, host, now).written
}

fn session(cursor: i64) -> Value {
    json!({
        "sessionId": SID,
        "title": "Gate fix",
        "cwd": "/work/project",
        "running": false,
        "blank": false,
        "parentSessionId": null,
        "updatedAtMs": NOW - 60_000,
        "cursor": cursor,
        "goalPhase": null,
        "planActive": false,
    })
}

/// A session whose plan mode is still on. Its turn writes a plan and stops.
fn plan_session(cursor: i64) -> Value {
    let mut session = session(cursor);
    session["planActive"] = json!(true);
    session
}

fn reply_event(seq: i64, text: &str) -> Value {
    json!({"seq": seq, "type": "assistant/message", "text": text})
}

fn turn_end(seq: i64, reason: &str) -> Value {
    json!({"seq": seq, "type": "turn/end", "reason": reason})
}

fn question(id: &str, header: &str, text: &str, labels: &[&str], multi_select: bool) -> Value {
    let options: Vec<Value> = labels.iter().map(|label| json!({"label": label})).collect();
    json!({"id": id, "header": header, "question": text, "options": options, "multiSelect": multi_select})
}

fn ask(event: &str, questions: Vec<Value>) -> Value {
    json!({
        "sessionId": SID,
        "eventId": event,
        "callId": format!("call-{event}"),
        "kind": "question",
        "questions": questions,
    })
}

fn plan_review(event: &str, call: &str, detail: &str) -> Value {
    json!({
        "sessionId": SID,
        "eventId": event,
        "callId": call,
        "kind": "plan-review",
        "detail": detail,
        "questions": [question("plan-review", "Plan", "Approve this plan?", &["Approve", "Keep planning"], false)],
    })
}

fn dsh_card(db: &Db, id: &str, kind: Kind) -> Card {
    dsh_card_at(db, id, kind, events::now_ms())
}

fn dsh_card_at(db: &Db, id: &str, kind: Kind, created_ms: i64) -> Card {
    let card = Card {
        id: id.to_owned(),
        kind,
        priority: 1,
        created_ms,
        source: Source {
            uri: format!("dsh://session/{SID}"),
            label: "dsh Gate fix".to_owned(),
            cwd: "/work/project".to_owned(),
            pane: None,
            target: None,
        },
        title: "Gate fix is done".to_owned(),
        star: Star::default(),
        options: vec![CardOption {
            label: "Acknowledge".to_owned(),
            ..CardOption::default()
        }],
        answerable: true,
        allow_other: false,
        questions: Vec::new(),
        body: Some("Report".to_owned()),
        refs: vec![format!("dsh://session/{SID}")],
        level: Some("info".to_owned()),
        tool_call_id: None,
        report_due: true,
        engine: Some("dsh".to_owned()),
        status: (kind == Kind::Info).then_some(events::CardStatus::NoFinalReport),
    };
    db.insert_card(&card).unwrap();
    card
}

#[test]
fn completed_dsh_turn_queues_one_report_card_and_polls_on_a_cadence() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(2, "Writing the file."),
                reply_event(3, "ENVOY_STATUS: complete\nGoal ok\n\nRecommended action: Run the autorules sweep."),
                turn_end(4, "completed"),
            ],
        );
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 1);
    let (card, swipe) = db.card(&format!("done:dsh:{SID}:4")).unwrap().unwrap();
    assert!(swipe.is_none());
    assert_eq!(card.engine.as_deref(), Some("dsh"));
    assert_eq!(card.source.uri, format!("dsh://session/{SID}"));
    assert_eq!(card.source.label, "dsh Gate fix");
    assert!(card.title.starts_with("Agent done:"), "{card:?}");
    assert_eq!(card.star.action, "Run the autorules sweep.");
    assert_eq!(card.status, Some(events::CardStatus::StepOpen));
    assert_eq!(card.level.as_deref(), Some("warn"));
    assert_eq!(card.body.as_deref(), Some("Goal ok"));
    assert_eq!(bridge.reads("/v1/events"), 1);
    let requests = bridge.requests();
    assert_eq!(
        dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW + 1_000),
        0
    );
    assert_eq!(bridge.requests(), requests);
    assert_eq!(
        dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW + 3_000),
        0
    );
    assert_eq!(bridge.reads("/v1/events"), 1);
    assert_eq!(done_cards(&db).len(), 1);
}

#[test]
fn unlaunched_dsh_reply_also_offers_report_request() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(3, "A plain DSH reply."),
                turn_end(4, "completed"),
            ],
        );
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        1
    );
    let card = db.card(&format!("done:dsh:{SID}:4")).unwrap().unwrap().0;
    assert!(card.report_due, "{card:?}");
}

#[test]
fn dsh_report_with_a_remaining_item_keeps_its_card_open() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.events.insert(SID.to_owned(), vec![
            reply_event(2, "ENVOY_STATUS: agent-done\nS: Hook refused the push.\nT: Ship the fix.\nA: Fixed it in 4f1c2aa.\nR: Suite passes on 4f1c2aa.\nRemaining: Push 4f1c2aa, held by the hook.\nRecommended action: none"),
            turn_end(4, "completed"),
        ]);
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        1
    );
    let card = db.card(&format!("done:dsh:{SID}:4")).unwrap().unwrap().0;
    assert_eq!(card.status, Some(events::CardStatus::StepOpen));
    assert_eq!(card.title, "Agent done: Suite passes on 4f1c2aa.");
    assert_eq!(card.level.as_deref(), Some("warn"));
    assert!(card.star.action.is_empty());
    assert!(
        card.body
            .as_deref()
            .is_some_and(|body| body.ends_with("Remaining: Push 4f1c2aa, held by the hook."))
    );
}

#[test]
fn dsh_status_selection_uses_the_shared_final_report_parser() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(
                    2,
                    "Preamble.\nENVOY_STATUS: complete\nThis is not the final result.",
                ),
                reply_event(3, "**ENVOY_STATUS: complete**\n\nR: The shipped result."),
                turn_end(4, "completed"),
            ],
        );
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        1
    );
    let card = db.card(&format!("done:dsh:{SID}:4")).unwrap().unwrap().0;
    assert_eq!(card.status, Some(events::CardStatus::Complete));
    assert_eq!(card.title, "Done: The shipped result.");
}

#[test]
fn dsh_goal_closing_carries_the_previous_turns_report() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let mut completed = session(6);
    completed["goalPhase"] = json!("complete");
    bridge.edit(|data| {
        data.sessions = vec![completed];
        data.events.insert(SID.to_owned(), vec![
            reply_event(2, "ENVOY_STATUS: complete\n\nS: Design ready.\nT: Draft the email.\nA: Wrote the draft.\nR: Draft is ready."),
            turn_end(3, "completed"),
            json!({"seq": 4, "type": "tool/result", "name": "update_goal"}),
            reply_event(5, "Goal marked complete."),
            turn_end(6, "completed"),
        ]);
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        1
    );
    let card = db.card(&format!("done:dsh:{SID}:6")).unwrap().unwrap().0;
    assert_eq!(card.status, Some(events::CardStatus::Complete));
    assert_eq!(card.title, "Done: Draft is ready.");
    assert!(card.body.as_deref().is_some_and(
        |body| body.contains("R: Draft is ready.") && body.contains("Goal marked complete.")
    ));
    assert!(!card.report_due);
}

#[test]
fn dsh_goal_closing_does_not_cross_another_closing_turn() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let mut completed = session(7);
    completed["goalPhase"] = json!("complete");
    bridge.edit(|data| {
        data.sessions = vec![completed];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(2, "ENVOY_STATUS: complete\n\nR: Old goal result."),
                json!({"seq": 3, "type": "tool/result", "name": "update_goal"}),
                turn_end(4, "completed"),
                reply_event(5, "New goal closing message."),
                json!({"seq": 6, "type": "tool/result", "name": "update_goal"}),
                turn_end(7, "completed"),
            ],
        );
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        1
    );
    let card = db.card(&format!("done:dsh:{SID}:7")).unwrap().unwrap().0;
    assert_eq!(card.status, Some(events::CardStatus::NoFinalReport));
    assert_eq!(card.body.as_deref(), Some("New goal closing message."));
}

#[test]
fn completed_dsh_goal_reports_when_running_flag_is_stale() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let mut completed = session(4);
    completed["running"] = json!(true);
    completed["goalPhase"] = json!("complete");
    bridge.edit(|data| {
        data.sessions = vec![completed];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(3, "ENVOY_STATUS: complete\nGoal finished."),
                turn_end(4, "completed"),
            ],
        );
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 1);
    assert!(
        db.card(&format!("done:dsh:{SID}:4"))
            .unwrap()
            .unwrap()
            .1
            .is_none()
    );
    assert_eq!(
        dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW + 3_000),
        0
    );
}

#[test]
fn completed_dsh_goal_waits_for_its_closing_turn_while_running() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let mut completed = session(5);
    completed["running"] = json!(true);
    completed["goalPhase"] = json!("complete");
    bridge.edit(|data| {
        data.sessions = vec![completed];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(3, "Earlier round."),
                turn_end(4, "completed"),
                json!({"seq": 5, "type": "tool/result", "name": "update_goal"}),
            ],
        );
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 0);
    assert!(done_cards(&db).is_empty());
    bridge.edit(|data| {
        let mut finished = session(7);
        finished["running"] = json!(true);
        finished["goalPhase"] = json!("complete");
        data.sessions = vec![finished];
        data.events.get_mut(SID).unwrap().extend(vec![
            reply_event(6, "ENVOY_STATUS: complete\nClosing report."),
            turn_end(7, "completed"),
        ]);
    });
    assert_eq!(
        dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW + 3_000),
        1
    );
    assert!(
        db.card(&format!("done:dsh:{SID}:7"))
            .unwrap()
            .unwrap()
            .1
            .is_none()
    );
}

#[test]
fn dsh_agent_done_report_closed_with_none_earns_a_done_card() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(2, "Writing the file."),
                reply_event(3, "ENVOY_STATUS: agent-done\nBlock key shipped and pushed.\n\nRecommended action: none."),
                turn_end(4, "completed"),
            ],
        );
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 1);
    let (card, swipe) = db.card(&format!("done:dsh:{SID}:4")).unwrap().unwrap();
    assert!(swipe.is_none());
    assert_eq!(card.title, "Done: Block key shipped and pushed.");
    assert_eq!(card.status, Some(events::CardStatus::Complete));
    assert_eq!(card.level.as_deref(), Some("info"));
    assert!(card.star.action.is_empty(), "action: {}", card.star.action);
}

#[test]
fn closing_a_dsh_report_does_not_raise_the_archived_turn_again() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(2, "Writing the file."),
                reply_event(
                    3,
                    "ENVOY_STATUS: complete\nGoal ok\n\nRecommended action: none.",
                ),
                turn_end(4, "completed"),
            ],
        );
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 1);
    let (card, _) = db
        .card(&format!("done:dsh:{SID}:4"))
        .unwrap()
        .expect("report card");
    // Acknowledge & close archives the session. dsh finishes the archive by injecting a
    // notice, starting a turn, and blocking it, so the transcript gains a turn end with no
    // reply of its own.
    close(&db, &card, None, &bridge.launch()).expect("close");
    bridge.edit(|data| {
        data.sessions = vec![session(5)];
        data.events
            .entry(SID.to_owned())
            .or_default()
            .push(turn_end(5, "blocked"));
    });
    assert_eq!(
        dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW + 3_000),
        0
    );
    assert!(
        done_cards(&db).is_empty(),
        "the closed report came back: {:?}",
        done_cards(&db)
    );
    assert!(db.card(&format!("done:dsh:{SID}:5")).unwrap().is_none());
    // A daemon restart forgets the poll memo, so the archived turn is read again from scratch.
    assert_eq!(
        dsh_tick(
            &mut Tracker::default(),
            &db,
            Some(bridge.host()),
            NOW + 6_000
        ),
        0
    );
    assert!(
        done_cards(&db).is_empty(),
        "a restart brought the closed report back: {:?}",
        done_cards(&db)
    );
}

#[test]
fn plan_mode_turn_reports_the_plan_ready() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let plan = "# Keep autorules sessions out\n\n## Goal\n\nNo cards.";
    bridge.edit(|data| {
        data.sessions = vec![plan_session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(2, "Reading the tracker."),
                reply_event(4, plan),
                turn_end(5, "completed"),
            ],
        );
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 1);
    let (card, swipe) = db.card(&format!("done:dsh:{SID}:5")).unwrap().unwrap();
    assert!(swipe.is_none());
    assert_eq!(card.kind, Kind::Info);
    assert_eq!(card.title, "Plan ready: Keep autorules sessions out");
    assert_eq!(card.body.as_deref(), Some(plan));
    assert!(card.star.action.is_empty(), "{card:?}");
    assert!(!card.report_due, "{card:?}");
    assert_eq!(done_cards(&db).len(), 1);
}

#[test]
fn plan_mode_turn_with_a_status_line_does_not_read_done() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![plan_session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(
                    3,
                    "ENVOY_STATUS: complete\nPlanned the split. No code changed.",
                ),
                turn_end(4, "completed"),
            ],
        );
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        1
    );
    let (card, _) = db.card(&format!("done:dsh:{SID}:4")).unwrap().unwrap();
    assert_eq!(card.status, Some(events::CardStatus::PlanReady));
    assert_eq!(
        card.title,
        "Plan ready: Planned the split. No code changed."
    );
    assert!(!card.title.starts_with("Done:"), "{card:?}");
}

#[test]
fn plan_mode_turn_without_a_heading_takes_the_reply_line() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![plan_session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(3, "A plan without a title\n- step one"),
                turn_end(4, "completed"),
            ],
        );
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        1
    );
    let (card, _) = db.card(&format!("done:dsh:{SID}:4")).unwrap().unwrap();
    assert_eq!(card.title, "Plan ready: A plan without a title");
    assert_eq!(
        card.body.as_deref(),
        Some("A plan without a title\n- step one")
    );
}

#[test]
fn plan_mode_error_turn_keeps_its_stop_card() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![plan_session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![
                json!({"seq": 4, "type": "turn/end", "reason": "error", "error": "400: bad request"}),
            ],
        );
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        1
    );
    let (card, _) = db.card(&format!("done:dsh:{SID}:4")).unwrap().unwrap();
    assert!(card.title.starts_with("Stopped with error"), "{card:?}");
    assert_eq!(card.level.as_deref(), Some("warn"));
}

/// A turn that ended in plan mode on a host that decides plans: the card the session waits on.
fn plan_decided_card(bridge: &FakeBridge, db: &Db) -> Card {
    bridge.edit(|data| data.plan_decisions = true);
    assert_eq!(
        dsh_tick(&mut Tracker::default(), db, Some(bridge.host()), NOW),
        1
    );
    db.card(&format!("plan-ready:dsh:{SID}:4"))
        .unwrap()
        .expect("plan card")
        .0
}

#[test]
fn a_host_that_decides_plans_turns_a_plan_mode_turn_into_a_plan_card() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let plan = "# Keep autorules sessions out\n\n## Goal\n\nNo cards.";
    bridge.edit(|data| {
        data.sessions = vec![plan_session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(2, "Reading the tracker."),
                reply_event(3, plan),
                turn_end(4, "completed"),
            ],
        );
    });
    let card = plan_decided_card(&bridge, &db);
    assert_eq!(card.kind, Kind::Plan);
    assert_eq!(card.title, "Plan ready: Keep autorules sessions out");
    assert_eq!(card.body.as_deref(), Some(plan));
    let labels: Vec<&str> = card
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(labels, ["Approve", "Refine"]);
    assert!(card.options[0].recommended && card.answerable && card.allow_other);
    assert!(card.tool_call_id.is_none() && !card.report_due, "{card:?}");
    assert_eq!(card.engine.as_deref(), Some("dsh"));
    assert_eq!(done_cards(&db).len(), 0, "a plan is not a finished report");
}

#[test]
fn the_plan_card_approve_takes_the_execution_model_and_leaves_plan_mode() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![plan_session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(3, "# Ship it\n\nDo it."),
                turn_end(4, "completed"),
            ],
        );
    });
    let card = plan_decided_card(&bridge, &db);
    answer(
        &db,
        &card,
        &AnswerReq {
            option: Some(0),
            executor: Some("deepseek-v4-pro".to_owned()),
            executor_thinking: Some("max".to_owned()),
            ..AnswerReq::default()
        },
        &bridge.launch(),
        None,
    )
    .unwrap();
    assert_eq!(
        bridge.posts("/v1/plan"),
        vec![json!({
            "sessionId": SID,
            "decision": "approve",
            "feedback": null,
            "executor": "deepseek-v4-pro",
            "effort": "max",
        })]
    );
    assert_eq!(swipe_reason(&db, &card.id).as_deref(), Some("sent to dsh"));
}

#[test]
fn the_plan_card_refine_sends_its_feedback_back_to_planning() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![plan_session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(3, "# Ship it\n\nDo it."),
                turn_end(4, "completed"),
            ],
        );
    });
    let card = plan_decided_card(&bridge, &db);
    answer(
        &db,
        &card,
        &AnswerReq {
            option: Some(1),
            text: Some("Add a rollback step.".to_owned()),
            ..AnswerReq::default()
        },
        &bridge.launch(),
        None,
    )
    .unwrap();
    assert_eq!(
        bridge.posts("/v1/plan"),
        vec![json!({
            "sessionId": SID,
            "decision": "refine",
            "feedback": "Add a rollback step.",
            "executor": null,
            "effort": null,
        })]
    );
}

#[test]
fn a_later_turn_of_the_session_supersedes_its_plan_card() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![plan_session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![reply_event(3, "# Ship it"), turn_end(4, "completed")],
        );
    });
    let card = plan_decided_card(&bridge, &db);
    bridge.edit(|data| {
        data.sessions = vec![session(8)];
        data.events.get_mut(SID).unwrap().extend(vec![
            reply_event(7, "ENVOY_STATUS: complete\nShipped."),
            turn_end(8, "completed"),
        ]);
    });
    dsh_tick(
        &mut Tracker::default(),
        &db,
        Some(bridge.host()),
        NOW + 3_000,
    );
    assert_eq!(swipe_reason(&db, &card.id).as_deref(), Some("superseded"));
    assert!(
        db.card(&format!("done:dsh:{SID}:8"))
            .unwrap()
            .unwrap()
            .1
            .is_none()
    );
}

#[test]
fn a_plan_card_closes_when_its_session_leaves_the_host() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![plan_session(4)];
        data.events.insert(
            SID.to_owned(),
            vec![reply_event(3, "# Ship it"), turn_end(4, "completed")],
        );
    });
    let card = plan_decided_card(&bridge, &db);
    bridge.edit(|data| data.sessions.clear());
    dsh_tick(
        &mut Tracker::default(),
        &db,
        Some(bridge.host()),
        NOW + 3_000,
    );
    assert_eq!(
        swipe_reason(&db, &card.id).as_deref(),
        Some("session closed")
    );
}

#[test]
fn aborted_dsh_turn_queues_no_report_card() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(3)];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(2, "Stopped by the user."),
                turn_end(3, "aborted"),
            ],
        );
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        0
    );
    assert!(done_cards(&db).is_empty());
}

#[test]
fn active_dsh_goal_holds_its_report_until_the_grace_ends() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let mut goal = session(3);
    goal["goalPhase"] = json!("active");
    let origin = dsh_card(&db, "origin:active-goal", Kind::Info);
    db.swipe(&Swipe {
        card: origin.id,
        action: "done".to_owned(),
        option: None,
        text: Some("Act".to_owned()),
        note: None,
        until_ms: None,
        reason: Some(format!("launched dsh:{SID}")),
        at_ms: NOW,
    })
    .unwrap();
    bridge.edit(|data| {
        data.sessions = vec![goal];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(2, "Gate attempt 1 still in flight."),
                turn_end(3, "completed"),
            ],
        );
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 0);
    assert_eq!(
        dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW + 10_000),
        0
    );
    assert!(done_cards(&db).is_empty());
    assert_eq!(
        dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW + 31_000),
        1
    );
    let ids: Vec<String> = done_cards(&db).into_iter().map(|card| card.id).collect();
    assert_eq!(ids, vec![format!("done:dsh:{SID}:3")]);
    let card = db.card(&ids[0]).unwrap().unwrap().0;
    assert!(!card.report_due);
}

/// A tracker that leaves the named workspaces under `root` out of the inbox.
fn ignored_tracker(root: &Path, names: &[&str]) -> Tracker {
    let mut tracker = Tracker::default();
    tracker.set_dsh_ignore(crate::dsh::Ignore::new(
        root.to_path_buf(),
        names.iter().map(|name| (*name).to_owned()).collect(),
    ));
    tracker
}

/// A session in the dsh workspace `name` under `root`.
fn workspace_session(cursor: i64, root: &Path, name: &str) -> Value {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    let mut session = session(cursor);
    session["cwd"] = json!(dir.display().to_string());
    session
}

#[test]
fn report_from_an_ignored_workspace_queues_no_card() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let root = scratch.path().join("workspaces");
    let finished = workspace_session(4, &root, "autorules");
    bridge.edit(|data| {
        data.sessions = vec![finished];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(3, "AUTORULES-VERDICT keep"),
                turn_end(4, "completed"),
            ],
        );
    });
    let mut tracker = ignored_tracker(&root, &["autorules"]);
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 0);
    assert!(done_cards(&db).is_empty());
    assert_eq!(
        bridge.reads("/v1/events"),
        0,
        "an ignored session is never read"
    );
}

#[test]
fn report_from_another_workspace_still_queues_a_card() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let root = scratch.path().join("workspaces");
    let finished = workspace_session(4, &root, "triage");
    bridge.edit(|data| {
        data.sessions = vec![finished];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(3, "ENVOY_STATUS: complete"),
                turn_end(4, "completed"),
            ],
        );
    });
    let mut tracker = ignored_tracker(&root, &["autorules"]);
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 1);
    let ids: Vec<String> = done_cards(&db).into_iter().map(|card| card.id).collect();
    assert_eq!(ids, vec![format!("done:dsh:{SID}:4")]);
}

#[test]
fn question_in_an_ignored_workspace_queues_no_ask_card() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let root = scratch.path().join("workspaces");
    let asking = workspace_session(0, &root, "autorules");
    bridge.edit(|data| {
        data.sessions = vec![asking];
        data.pending = vec![ask(
            "ev-1",
            vec![question("q1", "Color", "Which color?", &["Red"], false)],
        )];
    });
    let mut tracker = ignored_tracker(&root, &["autorules"]);
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 0);
    assert!(db.card(&format!("ask:dsh:{SID}:ev-1")).unwrap().is_none());
}

#[test]
fn empty_ignore_list_tracks_every_workspace() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let root = scratch.path().join("workspaces");
    let finished = workspace_session(4, &root, "autorules");
    bridge.edit(|data| {
        data.sessions = vec![finished];
        data.events.insert(
            SID.to_owned(),
            vec![
                reply_event(3, "AUTORULES-VERDICT keep"),
                turn_end(4, "completed"),
            ],
        );
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 1);
}

#[test]
fn dsh_question_queues_an_ask_card_with_its_options() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(0)];
        data.pending = vec![ask(
            "ev-1",
            vec![question(
                "q1",
                "Color",
                "Which color?",
                &["Red", "Blue"],
                false,
            )],
        )];
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        1
    );
    let card = db.card(&format!("ask:dsh:{SID}:ev-1")).unwrap().unwrap().0;
    assert_eq!(card.kind, Kind::Ask);
    assert_eq!(card.title, "Which color?");
    let labels: Vec<&str> = card
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(labels, ["Red", "Blue"]);
    assert!(card.answerable && card.allow_other, "{card:?}");
    assert_eq!(card.tool_call_id.as_deref(), Some("ev-1"));
    assert_eq!(card.engine.as_deref(), Some("dsh"));
    assert_eq!(card.status, Some(events::CardStatus::Waiting));
    assert!(card.questions.is_empty());
}

#[test]
fn dsh_multi_question_ask_lists_each_question_by_its_header() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(0)];
        data.pending = vec![ask(
            "ev-2",
            vec![
                question("q1", "Color", "Which color?", &["Red"], false),
                question("q2", "Size", "Which size?", &["S", "L"], false),
            ],
        )];
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        1
    );
    let card = db.card(&format!("ask:dsh:{SID}:ev-2")).unwrap().unwrap().0;
    let labels: Vec<&str> = card
        .questions
        .iter()
        .map(|asked| asked.label.as_str())
        .collect();
    assert_eq!(labels, ["Color", "Size"]);
    assert_eq!(card.questions[1].question, "Which size?");
    let sizes: Vec<&str> = card.questions[1]
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(sizes, ["S", "L"]);
}

#[test]
fn dsh_multi_select_question_is_not_answerable_from_the_card() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(0)];
        data.pending = vec![ask(
            "ev-3",
            vec![question("q1", "Tags", "Which tags?", &["a", "b"], true)],
        )];
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        1
    );
    let card = db.card(&format!("ask:dsh:{SID}:ev-3")).unwrap().unwrap().0;
    assert!(!card.answerable);
}

#[test]
fn dsh_question_answered_in_the_web_ui_resolves_its_card() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(0)];
        data.pending = vec![ask(
            "ev-1",
            vec![question(
                "q1",
                "Color",
                "Which color?",
                &["Red", "Blue"],
                false,
            )],
        )];
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 1);
    bridge.edit(|data| data.pending.clear());
    dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW + 3_000);
    assert_eq!(
        swipe_reason(&db, &format!("ask:dsh:{SID}:ev-1")).as_deref(),
        Some("answered in dsh")
    );
}

#[test]
fn dsh_host_restart_resolves_open_questions_as_restarted() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(0)];
        data.pending = vec![ask(
            "ev-1",
            vec![question(
                "q1",
                "Color",
                "Which color?",
                &["Red", "Blue"],
                false,
            )],
        )];
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 1);
    bridge.edit(|data| {
        data.pid = 4343;
        data.pending.clear();
    });
    dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW + 3_000);
    assert_eq!(
        swipe_reason(&db, &format!("ask:dsh:{SID}:ev-1")).as_deref(),
        Some("dsh host restarted")
    );
}

#[test]
fn dsh_bridge_syncing_resolves_no_open_card() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(0)];
        data.pending = vec![ask(
            "ev-1",
            vec![question(
                "q1",
                "Color",
                "Which color?",
                &["Red", "Blue"],
                false,
            )],
        )];
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 1);
    bridge.edit(|data| {
        data.syncing = true;
        data.pending.clear();
    });
    assert_eq!(
        dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW + 3_000),
        0
    );
    assert!(
        db.card(&format!("ask:dsh:{SID}:ev-1"))
            .unwrap()
            .unwrap()
            .1
            .is_none()
    );
}

#[test]
fn dsh_plan_review_queues_a_plan_card_with_its_detail_redacted() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let key = format!("{}{}", "AKIA", "1234567890ABCDEF");
    let detail = format!("# Ship the importer\n\nUpload with key {key} and retry.");
    bridge.edit(|data| {
        data.sessions = vec![session(0)];
        data.pending = vec![plan_review("ev-p1", "call-p1", &detail)];
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        1
    );
    let card = db
        .card(&format!("plan:dsh:{SID}:call-p1"))
        .unwrap()
        .unwrap()
        .0;
    assert_eq!(card.kind, Kind::Plan);
    assert_eq!(card.title, "Plan ready: Ship the importer");
    let labels: Vec<&str> = card
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(labels, ["Approve", "Refine"]);
    assert!(card.options[0].recommended && card.answerable && card.allow_other);
    assert_eq!(card.tool_call_id.as_deref(), Some("ev-p1"));
    let body = card.body.unwrap_or_default();
    assert!(
        body.contains("Upload with key") && !body.contains(&key),
        "{body}"
    );
}

#[test]
fn newer_dsh_plan_review_supersedes_the_older_card() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(0)];
        data.pending = vec![plan_review("ev-p1", "call-p1", "# Ship the importer")];
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 1);
    bridge.edit(|data| {
        data.pending = vec![plan_review("ev-p2", "call-p2", "# Ship the importer v2")]
    });
    dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW + 3_000);
    assert_eq!(
        swipe_reason(&db, &format!("plan:dsh:{SID}:call-p1")).as_deref(),
        Some("superseded")
    );
    assert!(
        db.card(&format!("plan:dsh:{SID}:call-p2"))
            .unwrap()
            .unwrap()
            .1
            .is_none()
    );
}

#[test]
fn dsh_answer_ask_posts_the_picked_label_or_typed_text() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(0)];
        data.pending = vec![
            ask(
                "ev-1",
                vec![question(
                    "q1",
                    "Color",
                    "Which color?",
                    &["Red", "Blue"],
                    false,
                )],
            ),
            ask(
                "ev-2",
                vec![question(
                    "q1",
                    "Color",
                    "Which color?",
                    &["Red", "Blue"],
                    false,
                )],
            ),
        ];
    });
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(bridge.host()), NOW),
        2
    );
    let picked = db.card(&format!("ask:dsh:{SID}:ev-1")).unwrap().unwrap().0;
    let typed = db.card(&format!("ask:dsh:{SID}:ev-2")).unwrap().unwrap().0;
    let launch = bridge.launch();
    answer(
        &db,
        &picked,
        &AnswerReq {
            option: Some(1),
            ..AnswerReq::default()
        },
        &launch,
        None,
    )
    .unwrap();
    answer(
        &db,
        &typed,
        &AnswerReq {
            text: Some("Green".to_owned()),
            ..AnswerReq::default()
        },
        &launch,
        None,
    )
    .unwrap();
    assert_eq!(
        bridge.posts("/v1/answer"),
        vec![
            json!({"eventId": "ev-1", "value": {"answers": [{"id": "q1", "selected": ["Blue"]}]}, "executor": null, "effort": null}),
            json!({"eventId": "ev-2", "value": {"answers": [{"id": "q1", "selected": [], "custom": "Green"}]}, "executor": null, "effort": null}),
        ]
    );
    assert_eq!(
        swipe_reason(&db, &picked.id).as_deref(),
        Some("sent to dsh")
    );
}

#[test]
fn dsh_plan_approve_takes_the_execution_model_and_refine_sends_feedback() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(0)];
        data.pending = vec![plan_review("ev-p1", "call-p1", "# Ship the importer")];
    });
    let mut tracker = Tracker::default();
    assert_eq!(dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW), 1);
    let first = db
        .card(&format!("plan:dsh:{SID}:call-p1"))
        .unwrap()
        .unwrap()
        .0;
    let launch = bridge.launch();
    let refused = answer(
        &db,
        &first,
        &AnswerReq {
            option: Some(0),
            executor: Some("@smol".to_owned()),
            ..AnswerReq::default()
        },
        &launch,
        None,
    );
    assert_eq!(refused, Err("unknown dsh model @smol".to_owned()));
    assert!(bridge.posts("/v1/answer").is_empty());
    assert!(db.card(&first.id).unwrap().unwrap().1.is_none());
    answer(
        &db,
        &first,
        &AnswerReq {
            option: Some(0),
            executor: Some("deepseek-v4-pro".to_owned()),
            executor_thinking: Some("off".to_owned()),
            ..AnswerReq::default()
        },
        &launch,
        None,
    )
    .unwrap();
    assert_eq!(
        bridge.posts("/v1/answer"),
        vec![
            json!({"eventId": "ev-p1", "value": {"answers": [{"id": "plan-review", "selected": ["Approve"]}]}, "executor": "deepseek-v4-pro", "effort": "off"})
        ]
    );
    bridge.edit(|data| {
        data.pending = vec![plan_review("ev-p2", "call-p2", "# Ship the importer v2")]
    });
    assert_eq!(
        dsh_tick(&mut tracker, &db, Some(bridge.host()), NOW + 3_000),
        1
    );
    let second = db
        .card(&format!("plan:dsh:{SID}:call-p2"))
        .unwrap()
        .unwrap()
        .0;
    answer(
        &db,
        &second,
        &AnswerReq {
            option: Some(1),
            text: Some("Add a rollback step.".to_owned()),
            ..AnswerReq::default()
        },
        &launch,
        None,
    )
    .unwrap();
    assert_eq!(
        bridge.posts("/v1/answer")[1],
        json!({"eventId": "ev-p2", "value": {"answers": [{"id": "plan-review", "selected": ["Keep planning"], "custom": "Add a rollback step."}]}, "executor": null, "effort": null})
    );
}

#[test]
fn dsh_goal_launch_names_the_session_itself() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    // A goal launch gives dsh no user message to name from, so triage names it from the
    // brief. A host with no naming route leaves the brief's own task line, cut on a word
    // boundary, never the mid-word cut the bridge would make of 60.
    let title =
        "Launch kept dying at startup: the database was locked and the retry logged nothing";
    let pane = start_session(
        &db,
        title,
        "/work/project",
        &bridge.launch(),
        Start::Goal,
        Task::Fix,
        None,
    );
    assert_eq!(pane, Ok("dsh:session-new".to_owned()));
    let launches = bridge.posts("/v1/launch");
    assert_eq!(launches.len(), 1);
    assert_eq!(
        launches[0]["title"],
        "Launch kept dying at startup: the database was locked and"
    );
    assert!(
        launches[0]["prompt"]
            .as_str()
            .is_some_and(|prompt| prompt.starts_with(&format!("{title}: Read the brief at "))),
        "{}",
        launches[0]
    );
}

#[test]
fn dsh_goal_launch_pins_the_name_read_out_of_the_brief() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| data.name_answer = Some("Fix session titles\n".to_owned()));
    let title = "DIRECTION FROM THE USER: this kind of session title is bad";
    let pane = start_session(
        &db,
        title,
        "/work/project",
        &bridge.launch(),
        Start::Goal,
        Task::Fix,
        None,
    );
    assert_eq!(pane, Ok("dsh:session-new".to_owned()));
    // The name comes from the model that read the brief, on the fast route, in the
    // workspace triage ignores.
    let asks = bridge.posts("/v1/ask");
    assert_eq!(asks.len(), 1, "{asks:?}");
    assert_eq!(asks[0]["workspace"], "autorules");
    assert_eq!(asks[0]["model"], "deepseek-official/deepseek-flash");
    assert_eq!(asks[0]["effort"], "off");
    assert!(
        asks[0]["prompt"].as_str().is_some_and(|prompt| prompt
            .contains("Give the task in this brief a name")
            && prompt.contains("this kind of session title is bad")),
        "{}",
        asks[0]
    );
    // The ask leaves a session behind, so triage archives the one that answered.
    assert!(
        bridge
            .posts("/v1/archive")
            .iter()
            .any(|body| body["sessionId"] == "session-name")
    );
    assert_eq!(bridge.posts("/v1/launch")[0]["title"], "Fix session titles");
}

#[test]
fn dsh_goal_launch_cuts_its_title_on_a_word_boundary() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let words = "naming a session from a title that runs well past the sidebar width and then some";
    let pane = start_session(
        &db,
        words,
        "/work/project",
        &bridge.launch(),
        Start::Goal,
        Task::Fix,
        None,
    );
    assert_eq!(pane, Ok("dsh:session-new".to_owned()));
    let title = bridge.posts("/v1/launch")[0]["title"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(title.chars().count() <= 60, "{title}");
    assert!(words.starts_with(&title), "{title}");
    assert!(!title.ends_with('…'), "{title}");
    // The next word would have crossed the cap, so the cut sits between words.
    assert!(words[title.len()..].starts_with(' '), "{title}");

    // A CJK title is capped by bytes as well, because dsh's title limit counts them.
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let cjk = "会话标题".repeat(40);
    let pane = start_session(
        &db,
        &cjk,
        "/work/project",
        &bridge.launch(),
        Start::Goal,
        Task::Fix,
        None,
    );
    assert_eq!(pane, Ok("dsh:session-new".to_owned()));
    let title = bridge.posts("/v1/launch")[0]["title"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(title.len() <= 80, "{title}");
    assert!(cjk.starts_with(&title), "{title}");
}

#[test]
fn dsh_goal_launch_without_a_model_leaves_the_host_default() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let pane = start_session(
        &db,
        "Ship it",
        "/work/project",
        &bridge.launch(),
        Start::Goal,
        Task::Fix,
        None,
    );
    assert_eq!(pane, Ok("dsh:session-new".to_owned()));
    let launches = bridge.posts("/v1/launch");
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0]["mode"], "goal");
    // No model sent: the bridge takes the host's catalog default, so a model
    // name that went stale in triage never reaches a selection.
    assert!(launches[0]["model"].is_null(), "{}", launches[0]);
    assert!(launches[0]["effort"].is_null());
    assert!(launches[0]["executor"].is_null());
}

#[test]
fn dsh_launch_adopts_the_session_a_timed_out_launch_started() {
    let scratch = Scratch::new();
    let bridge = FakeBridge::start(scratch.path());
    let client = dsh::connect(Some(bridge.host()), dsh::TICK_TIMEOUT).unwrap();
    let mut started = session(1);
    started["sessionId"] = json!("session-slow");
    started["title"] = json!("Ship it");
    bridge.edit(|data| data.sessions.push(started));
    // The host created the session, then took too long to answer. Reporting that as a
    // failure made a retry start the same brief a second time, so the launch adopts it.
    // The launch began a minute before now; the host created the session after that.
    let started_at = NOW - 120_000;
    assert_eq!(
        dsh_track::adopt_started(
            &client,
            started_at,
            None,
            Path::new("/work/project"),
            "dsh bridge unreachable: timeout: global".to_owned(),
        ),
        Ok("dsh:session-slow".to_owned())
    );
    // The bridge's own error answer is final: it archived the session it created, so
    // adopting one would report a launch that never started.
    let reads = bridge.reads("/v1/sessions");
    assert_eq!(
        dsh_track::adopt_started(
            &client,
            started_at,
            None,
            Path::new("/work/project"),
            "workspace is invalid".to_owned()
        ),
        Err("workspace is invalid".to_owned())
    );
    assert_eq!(bridge.reads("/v1/sessions"), reads);
}

#[test]
fn dsh_launch_adopts_a_goal_launch_by_its_title() {
    let scratch = Scratch::new();
    let bridge = FakeBridge::start(scratch.path());
    let client = dsh::connect(Some(bridge.host()), dsh::TICK_TIMEOUT).unwrap();
    // A goal launch is the one kind that keeps a title, so a new session in another
    // directory cannot be mistaken for it while its own session is not listed yet.
    let mut elsewhere = session(1);
    elsewhere["sessionId"] = json!("session-other");
    elsewhere["title"] = json!("Something else");
    elsewhere["cwd"] = json!("/work/other");
    elsewhere["updatedAtMs"] = json!(NOW);
    let mut started = session(2);
    started["sessionId"] = json!("session-goal");
    started["title"] = json!("Ship it");
    started["updatedAtMs"] = json!(NOW);
    bridge.edit(|data| data.sessions.extend([elsewhere, started]));
    assert_eq!(
        dsh_track::adopt_started(
            &client,
            NOW - 1_000,
            Some("Ship it"),
            Path::new("/work/project"),
            "dsh bridge unreachable: timeout: global".to_owned(),
        ),
        Ok("dsh:session-goal".to_owned())
    );
}

#[test]
fn dsh_launch_leaves_two_fresh_sessions_alone() {
    let scratch = Scratch::new();
    let bridge = FakeBridge::start(scratch.path());
    let client = dsh::connect(Some(bridge.host()), dsh::TICK_TIMEOUT).unwrap();
    let mut first = session(1);
    first["sessionId"] = json!("session-one");
    first["updatedAtMs"] = json!(NOW);
    let mut second = session(2);
    second["sessionId"] = json!("session-two");
    second["updatedAtMs"] = json!(NOW);
    bridge.edit(|data| data.sessions.extend([first, second]));
    // Two sessions appeared where the launch asked for one, so neither is certainly this
    // launch's session. The error stays, and the retry is the caller's decision.
    assert_eq!(
        dsh_track::adopt_started(
            &client,
            NOW - 1_000,
            None,
            Path::new("/work/project"),
            "dsh bridge unreachable: timeout: global".to_owned(),
        ),
        Err("dsh bridge unreachable: timeout: global".to_owned())
    );
}

#[test]
fn dsh_launch_ignores_a_new_session_elsewhere() {
    let scratch = Scratch::new();
    let bridge = FakeBridge::start(scratch.path());
    let client = dsh::connect(Some(bridge.host()), dsh::TICK_TIMEOUT).unwrap();
    let mut elsewhere = session(1);
    elsewhere["sessionId"] = json!("session-other");
    elsewhere["cwd"] = json!("/work/other");
    elsewhere["updatedAtMs"] = json!(NOW);
    let mut started = session(2);
    started["sessionId"] = json!("session-here");
    started["updatedAtMs"] = json!(NOW);
    bridge.edit(|data| data.sessions.extend([elsewhere, started]));
    assert_eq!(
        dsh_track::adopt_started(
            &client,
            NOW - 1_000,
            None,
            Path::new("/work/project"),
            "dsh bridge unreachable: timeout: global".to_owned(),
        ),
        Ok("dsh:session-here".to_owned())
    );
}

#[test]
fn dsh_launch_never_lists_the_host_sessions() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    assert_eq!(
        start_session(
            &db,
            "Ship it",
            "/work/project",
            &bridge.launch(),
            Start::Goal,
            Task::Fix,
            None
        ),
        Ok("dsh:session-new".to_owned())
    );
    // `session/list` projects every session and is the slowest call the host has. A launch
    // must not pay for it.
    assert_eq!(bridge.reads("/v1/sessions"), 0);
}

#[test]
fn dsh_launch_does_not_adopt_a_session_older_than_the_launch() {
    let scratch = Scratch::new();
    let bridge = FakeBridge::start(scratch.path());
    let client = dsh::connect(Some(bridge.host()), dsh::TICK_TIMEOUT).unwrap();
    // The stale session carries the same title and comes first, so only its age tells the
    // two apart.
    let mut stale = session(1);
    stale["sessionId"] = json!("session-stale");
    stale["title"] = json!("Ship it");
    let mut fresh = session(2);
    fresh["sessionId"] = json!("session-fresh");
    fresh["title"] = json!("Ship it");
    fresh["updatedAtMs"] = json!(NOW);
    bridge.edit(|data| data.sessions.extend([stale, fresh]));
    assert_eq!(
        dsh_track::adopt_started(
            &client,
            NOW - 1_000,
            Some("Ship it"),
            Path::new("/work/project"),
            "dsh bridge unreachable: timeout: global".to_owned(),
        ),
        Ok("dsh:session-fresh".to_owned())
    );
}

#[test]
fn a_failed_session_list_retries_on_the_next_poll() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| data.list_fails = true);
    let mut tracker = Tracker::default();
    tracker.dsh_tick_at(&db, Some(bridge.host()), NOW);
    let reads = bridge.reads("/v1/sessions");
    assert!(reads >= 1, "the list was never read");
    // The bridge answered `pending`, so the host is up: a stalled list earns a retry on the
    // next poll, not the thirty-second backoff a dead host gets.
    tracker.dsh_tick_at(&db, Some(bridge.host()), NOW + 4_000);
    assert!(bridge.reads("/v1/sessions") > reads);
}

#[test]
fn dsh_launch_reports_an_error_that_started_no_session() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.launch_error = Some("workspace is invalid".to_owned());
    });
    assert_eq!(
        start_session(
            &db,
            "Ship it",
            "/work/project",
            &bridge.launch(),
            Start::Goal,
            Task::Fix,
            None
        ),
        Err("workspace is invalid".to_owned())
    );
    assert_eq!(bridge.posts("/v1/launch").len(), 1);
}

#[test]
fn dsh_launch_archives_the_session_a_refused_launch_created() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        let mut started = session(1);
        started["sessionId"] = json!("session-failed");
        started["title"] = json!("Ship it");
        data.slow_launch_started = Some(started);
        data.launch_error = Some("session/model-unavailable: Select an available model".to_owned());
    });
    // The bridge names the session it created before the launch failed. Keeping it would
    // leave a duplicate behind the retry, so the failed launch archives it.
    assert_eq!(
        start_session(
            &db,
            "Ship it",
            "/work/project",
            &bridge.launch(),
            Start::Goal,
            Task::Fix,
            None
        ),
        Err("session/model-unavailable: Select an available model".to_owned())
    );
    let archived = bridge.posts("/v1/archive");
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0]["sessionId"], "session-failed");
}

#[test]
fn dsh_launch_without_a_host_file_says_dsh_is_not_running() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let launch = Launch {
        engine: Engine::Dsh,
        ..Launch::default()
    };
    assert_eq!(
        start_session(
            &db,
            "Ship it",
            "/work/project",
            &launch,
            Start::Goal,
            Task::Fix,
            None
        ),
        Err("dsh is not running".to_owned())
    );
}

#[test]
fn dsh_act_on_an_idle_session_prompts_it_with_the_brief() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| data.sessions = vec![session(4)]);
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    dispatch(
        &db,
        &card,
        Start::Goal,
        Task::Act,
        None,
        &bridge.launch(),
        None,
        false,
    )
    .unwrap();
    let prompts = bridge.posts("/v1/prompt");
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0]["sessionId"], SID);
    assert!(
        prompts[0]["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("Read the brief at ")),
        "{prompts:?}"
    );
    assert!(bridge.posts("/v1/launch").is_empty());
    assert_eq!(
        swipe_reason(&db, &card.id),
        Some(format!("launched dsh:{SID}"))
    );
}

// The report card's next-step buttons ask for `new_window`, which names a tmux window. A dsh
// card has no window. Its step continues the session that reported it.
#[test]
fn dsh_next_step_dispatch_continues_the_cards_session() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| data.sessions = vec![session(4)]);
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    dispatch(
        &db,
        &card,
        Start::Goal,
        Task::Act,
        None,
        &bridge.launch(),
        None,
        true,
    )
    .unwrap();
    let prompts = bridge.posts("/v1/prompt");
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0]["sessionId"], SID);
    assert!(
        bridge.posts("/v1/launch").is_empty(),
        "{:?}",
        bridge.posts("/v1/launch")
    );
    assert_eq!(
        swipe_reason(&db, &card.id),
        Some(format!("launched dsh:{SID}"))
    );

    let card = dsh_card(&db, &format!("done:dsh:{SID}:5"), Kind::Info);
    let error = dispatch(
        &db,
        &card,
        Start::Plan,
        Task::Act,
        None,
        &bridge.launch(),
        None,
        true,
    )
    .unwrap_err();
    // A dsh plan runs in an omp planner. The server routes it there before this dispatch.
    assert_eq!(error, "a dsh session starts in goal mode");
    assert_eq!(bridge.posts("/v1/launch").len(), 0);
    assert_eq!(swipe_reason(&db, &card.id), None);
}

#[test]
fn dsh_dispatch_carries_the_image() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| data.sessions = vec![session(4)]);
    let image = crate::uploads::Upload {
        path: scratch.path().join("shot.png"),
        base64: "iVBORw0KGgo=".to_owned(),
        media_type: "image/png".to_owned(),
        name: "shot.png".to_owned(),
    };
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    dispatch(
        &db,
        &card,
        Start::Goal,
        Task::Act,
        None,
        &bridge.launch(),
        Some(&image),
        false,
    )
    .unwrap();
    let prompts = bridge.posts("/v1/prompt");
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0]["image"]["mediaType"], "image/png");
    assert_eq!(prompts[0]["image"]["data"], "iVBORw0KGgo=");
    assert_eq!(prompts[0]["image"]["name"], "shot.png");

    bridge.edit(|data| {
        data.states
            .insert(SID.to_owned(), json!({"running": true, "pendingInput": []}));
    });
    let card = dsh_card(&db, &format!("done:dsh:{SID}:5"), Kind::Info);
    dispatch(
        &db,
        &card,
        Start::Goal,
        Task::Act,
        None,
        &bridge.launch(),
        Some(&image),
        false,
    )
    .unwrap();
    let prompts = bridge.posts("/v1/prompt");
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[1]["sessionId"], SID);
    assert_eq!(prompts[1]["image"]["mediaType"], "image/png");
    assert_eq!(prompts[1]["image"]["data"], "iVBORw0KGgo=");
    assert!(bridge.posts("/v1/launch").is_empty());
}

#[test]
fn dsh_dispatch_to_a_running_session_queues_the_brief_in_it() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.states
            .insert(SID.to_owned(), json!({"running": true, "pendingInput": []}));
    });
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    dispatch(
        &db,
        &card,
        Start::Goal,
        Task::Act,
        None,
        &bridge.launch(),
        None,
        false,
    )
    .unwrap();
    // dsh queues a prompt for the session's next turn, so a running session keeps the work
    // the card came from instead of opening a second session on the same brief.
    let prompts = bridge.posts("/v1/prompt");
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0]["sessionId"], SID);
    assert!(
        prompts[0]["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("Read the brief at ")),
        "{prompts:?}"
    );
    assert!(bridge.posts("/v1/launch").is_empty());
    assert_eq!(
        swipe_reason(&db, &card.id),
        Some(format!("launched dsh:{SID}"))
    );
}

#[test]
fn dsh_dispatch_to_a_session_waiting_for_an_answer_queues_the_brief_in_it() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.states.insert(
            SID.to_owned(),
            json!({"running": true, "pendingInput": ["question"]}),
        );
    });
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    dispatch(
        &db,
        &card,
        Start::Goal,
        Task::Investigate,
        None,
        &bridge.launch(),
        None,
        false,
    )
    .unwrap();
    let prompts = bridge.posts("/v1/prompt");
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0]["sessionId"], SID);
    assert!(bridge.posts("/v1/launch").is_empty());
}

#[test]
fn dsh_dispatch_starts_a_new_session_when_the_card_session_is_gone() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    dispatch(
        &db,
        &card,
        Start::Goal,
        Task::Act,
        None,
        &bridge.launch(),
        None,
        false,
    )
    .unwrap();
    assert!(bridge.posts("/v1/prompt").is_empty());
    let launches = bridge.posts("/v1/launch");
    assert_eq!(launches.len(), 1);
    assert!(launches[0].get("sessionId").is_none(), "{launches:?}");
    assert_eq!(launches[0]["mode"], "goal");
}

#[test]
fn dsh_dispatch_starts_a_new_session_when_the_prompt_is_refused() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.prompt_refusal = Some((409, "session is busy".to_owned()));
    });
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    dispatch(
        &db,
        &card,
        Start::Goal,
        Task::Act,
        None,
        &bridge.launch(),
        None,
        false,
    )
    .unwrap();
    // A refused prompt was never queued, so the brief still starts.
    let launches = bridge.posts("/v1/launch");
    assert_eq!(launches.len(), 1);
    assert!(launches[0].get("sessionId").is_none(), "{launches:?}");
    assert_eq!(launches[0]["mode"], "goal");
}

#[test]
fn dsh_dispatch_reports_a_prompt_error_that_is_not_a_refusal() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.prompt_refusal = Some((502, "dsh bridge unreachable: timeout".to_owned()));
    });
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    let error = dispatch(
        &db,
        &card,
        Start::Goal,
        Task::Act,
        None,
        &bridge.launch(),
        None,
        false,
    )
    .unwrap_err();
    assert_eq!(error, "dsh bridge unreachable: timeout");
    // A prompt that may have been queued must not start a second session on the same brief.
    assert!(bridge.posts("/v1/launch").is_empty());
    assert_eq!(swipe_reason(&db, &card.id), None);
}

#[test]
fn dsh_busy_report_request_retries_after_backoff() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.states
            .insert(SID.to_owned(), json!({"running": true, "pendingInput": []}));
    });
    let card = dsh_card_at(&db, &format!("done:dsh:{SID}:4"), Kind::Info, NOW);
    let mut tracker = Tracker::default();
    let launch = bridge.launch();
    tracker.chase_missing_reports_at(&db, &launch, NOW);
    assert!(bridge.posts("/v1/prompt").is_empty());
    tracker.chase_missing_reports_at(&db, &launch, NOW + 29_999);
    assert!(bridge.posts("/v1/prompt").is_empty());
    bridge.edit(|data| {
        data.states.insert(
            SID.to_owned(),
            json!({"running": false, "pendingInput": []}),
        );
    });
    tracker.chase_missing_reports_at(&db, &launch, NOW + 30_000);
    assert_eq!(bridge.posts("/v1/prompt").len(), 1, "card: {card:?}");
    tracker.chase_missing_reports_at(&db, &launch, NOW + 60_000);
    assert_eq!(bridge.posts("/v1/prompt").len(), 1);
}

#[test]
fn dsh_ambiguous_prompt_error_is_not_retried() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.prompt_refusal = Some((502, "dsh bridge unreachable: timeout".to_owned()));
    });
    let _card = dsh_card_at(&db, &format!("done:dsh:{SID}:4"), Kind::Info, NOW);
    let mut tracker = Tracker::default();
    let launch = bridge.launch();
    tracker.chase_missing_reports_at(&db, &launch, NOW);
    assert_eq!(bridge.posts("/v1/prompt").len(), 1);
    tracker.chase_missing_reports_at(&db, &launch, NOW + 30_000);
    assert_eq!(bridge.posts("/v1/prompt").len(), 1);
}

#[test]
fn one_ask_per_session_window() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| data.sessions = vec![session(4)]);
    let _first = dsh_card_at(&db, &format!("done:dsh:{SID}:4"), Kind::Info, NOW);
    let _second = dsh_card_at(&db, &format!("done:dsh:{SID}:5"), Kind::Info, NOW);
    let mut tracker = Tracker::default();
    tracker.chase_missing_reports_at(&db, &bridge.launch(), NOW);
    assert_eq!(bridge.posts("/v1/prompt").len(), 1);
}

/// Ends one dsh turn on `text` and returns the card the poll writes for it.
fn dsh_reply(
    bridge: &FakeBridge,
    tracker: &mut Tracker,
    db: &Db,
    cursor: i64,
    now: i64,
    text: &str,
) -> Card {
    bridge.edit(|data| {
        data.sessions = vec![session(cursor)];
        data.events
            .entry(SID.to_owned())
            .or_default()
            .extend([reply_event(cursor - 1, text), turn_end(cursor, "completed")]);
    });
    dsh_tick(tracker, db, Some(bridge.host()), now);
    db.card(&format!("done:dsh:{SID}:{cursor}"))
        .unwrap()
        .unwrap()
        .0
}

// The stored cards say what a dsh session still owes, because the bridge lists no user messages.
#[test]
fn a_dsh_session_owes_one_report_for_each_brief() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let mut tracker = Tracker::default();
    let report = dsh_reply(
        &bridge,
        &mut tracker,
        &db,
        4,
        NOW,
        "ENVOY_STATUS: complete\nR: Gate fixed.\nRemaining: none\nRecommended action: none",
    );
    assert_eq!(
        report.status,
        Some(events::CardStatus::Complete),
        "{report:?}"
    );
    let answer = dsh_reply(
        &bridge,
        &mut tracker,
        &db,
        6,
        NOW + 3_000,
        "It runs from the repo root.",
    );
    assert_eq!(answer.status, Some(events::CardStatus::Reply), "{answer:?}");
    assert!(
        answer.report_due,
        "the user can still ask for a report by hand: {answer:?}"
    );
    tracker.chase_missing_reports(&db, &bridge.launch());
    assert!(
        bridge.posts("/v1/prompt").is_empty(),
        "a reply after the report is not asked for another"
    );
    // A brief sent into the same session owes a report of its own.
    db.swipe(&Swipe {
        card: answer.id.clone(),
        action: "done".to_owned(),
        option: Some(0),
        text: None,
        note: None,
        until_ms: None,
        reason: Some(format!("launched dsh:{SID}")),
        at_ms: events::now_ms(),
    })
    .unwrap();
    let unreported = dsh_reply(
        &bridge,
        &mut tracker,
        &db,
        8,
        NOW + 6_000,
        "The second fix is in.",
    );
    assert_eq!(
        unreported.status,
        Some(events::CardStatus::NoFinalReport),
        "{unreported:?}"
    );
    tracker.chase_missing_reports(&db, &bridge.launch());
    assert_eq!(
        bridge.posts("/v1/prompt").len(),
        1,
        "the new brief is asked for its report"
    );
}

#[test]
fn dsh_dispatch_reports_a_failed_state_read_and_starts_no_session() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.state_error = Some("session/list: timeout".to_owned());
    });
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    let error = dispatch(
        &db,
        &card,
        Start::Goal,
        Task::Act,
        None,
        &bridge.launch(),
        None,
        false,
    )
    .unwrap_err();
    assert_eq!(error, "session/list: timeout");
    // The session may still be there. The brief must not start a second one.
    assert!(bridge.posts("/v1/launch").is_empty());
    assert!(bridge.posts("/v1/prompt").is_empty());
    assert_eq!(swipe_reason(&db, &card.id), None);
}

#[test]
fn dsh_plan_on_a_running_session_is_refused_because_dsh_starts_in_goal_mode() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.states
            .insert(SID.to_owned(), json!({"running": true, "pendingInput": []}));
    });
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    let error = dispatch(
        &db,
        &card,
        Start::Plan,
        Task::Act,
        None,
        &bridge.launch(),
        None,
        false,
    )
    .unwrap_err();
    assert_eq!(error, "a dsh session starts in goal mode");
    assert!(bridge.posts("/v1/launch").is_empty());
    assert!(bridge.posts("/v1/prompt").is_empty());
}

#[test]
fn dsh_close_archives_the_session_and_resolves_its_other_cards() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| data.sessions = vec![session(4)]);
    let done = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    let ask_card = dsh_card(&db, &format!("ask:dsh:{SID}:ev-1"), Kind::Ask);
    close(&db, &done, Some("thanks"), &bridge.launch()).unwrap();
    assert_eq!(bridge.posts("/v1/archive"), vec![json!({"sessionId": SID})]);
    assert!(bridge.posts("/v1/cancel").is_empty());
    assert_eq!(
        swipe_reason(&db, &done.id),
        Some(format!("closed dsh:{SID}"))
    );
    assert_eq!(
        swipe_reason(&db, &ask_card.id),
        Some(format!("closed dsh:{SID}"))
    );
}

#[test]
fn dsh_close_resolves_the_card_while_a_slow_archive_finishes() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.archive_delay = Duration::from_secs(4);
    });
    let done = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    let started = Instant::now();
    close(&db, &done, None, &bridge.launch()).expect("close");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "close waited for the whole archive: {:?}",
        started.elapsed()
    );
    assert!(
        bridge.posts("/v1/archive").is_empty(),
        "the archive answered inside the grace"
    );
    assert_eq!(
        swipe_reason(&db, &done.id),
        Some(format!("closed dsh:{SID}"))
    );
    // dsh still finishes the archive after the card closed.
    let deadline = Instant::now() + Duration::from_secs(15);
    while bridge.posts("/v1/archive").is_empty() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(bridge.posts("/v1/archive"), vec![json!({"sessionId": SID})]);
}

#[test]
fn dsh_close_keeps_the_card_queued_when_the_archive_fails_fast() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.archive_error = Some("session/archive: refused".to_owned());
    });
    let done = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    assert!(
        close(&db, &done, None, &bridge.launch()).is_err(),
        "a refused archive must fail the close"
    );
    assert_eq!(bridge.posts("/v1/archive").len(), 1);
    assert_eq!(
        swipe_reason(&db, &done.id),
        None,
        "a refused archive must not record the close"
    );
}

#[test]
fn dsh_report_request_is_refused_while_the_session_runs() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(4)];
        data.states
            .insert(SID.to_owned(), json!({"running": true, "pendingInput": []}));
    });
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    assert_eq!(
        request_report(&db, &card, &bridge.launch()),
        Err("session is busy".to_owned())
    );
    assert!(bridge.posts("/v1/prompt").is_empty());
    assert!(db.card(&card.id).unwrap().unwrap().1.is_none());
}

#[test]
fn dsh_report_request_prompts_an_idle_session_for_its_final_report() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| data.sessions = vec![session(4)]);
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    assert_eq!(request_report(&db, &card, &bridge.launch()), Ok(()));
    let prompts = bridge.posts("/v1/prompt");
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0]["sessionId"], SID);
    assert_eq!(prompts[0]["text"], report_request(&db).unwrap());
    assert_eq!(
        swipe_reason(&db, &card.id),
        Some(format!("report requested dsh:{SID}"))
    );
}

#[test]
fn answer_finding_reuses_the_dsh_session_it_already_launched() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| data.sessions = vec![session(4)]);
    let finding = Card {
        id: "finding:dsh-gate".to_owned(),
        kind: Kind::Finding,
        priority: 2,
        created_ms: events::now_ms(),
        source: Source::default(),
        title: "Gate is red".to_owned(),
        star: Star::default(),
        options: vec![CardOption {
            label: "Act on it".to_owned(),
            ..CardOption::default()
        }],
        answerable: true,
        allow_other: false,
        questions: Vec::new(),
        body: None,
        refs: Vec::new(),
        level: None,
        tool_call_id: None,
        report_due: false,
        engine: None,
        status: None,
    };
    db.insert_card(&finding).unwrap();
    db.swipe(&Swipe {
        card: finding.id.clone(),
        action: "later".to_owned(),
        option: Some(0),
        text: Some("Act".to_owned()),
        note: None,
        until_ms: Some(events::now_ms()),
        reason: Some(format!("launching dsh:{SID}")),
        at_ms: events::now_ms(),
    })
    .unwrap();
    answer(
        &db,
        &finding,
        &AnswerReq {
            option: Some(0),
            mode: Some("goal".to_owned()),
            task: Some("act".to_owned()),
            ..AnswerReq::default()
        },
        &bridge.launch(),
        None,
    )
    .unwrap();
    assert!(bridge.posts("/v1/launch").is_empty());
    assert!(bridge.posts("/v1/prompt").is_empty());
    let swipe = current_swipe(&db, &finding.id);
    assert_eq!(swipe.action, "done");
    assert_eq!(swipe.reason, Some(format!("launched dsh:{SID}")));
}

#[test]
fn dsh_bridge_with_a_wrong_secret_creates_no_cards() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(0)];
        data.pending = vec![ask(
            "ev-1",
            vec![question("q1", "Color", "Which color?", &["Red"], false)],
        )];
    });
    let wrong = scratch.path().join("wrong-host.json");
    write_host(&wrong, &bridge.api, "not-the-secret");
    assert_eq!(
        dsh_tick(&mut Tracker::default(), &db, Some(wrong.as_path()), NOW),
        0
    );
    assert_eq!(bridge.requests(), 0);
    assert!(db.card(&format!("ask:dsh:{SID}:ev-1")).unwrap().is_none());
}

#[test]
fn dsh_tick_without_a_host_file_reads_nothing() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| {
        data.sessions = vec![session(0)];
        data.pending = vec![ask(
            "ev-1",
            vec![question("q1", "Color", "Which color?", &["Red"], false)],
        )];
    });
    assert_eq!(dsh_tick(&mut Tracker::default(), &db, None, NOW), 0);
    assert_eq!(bridge.requests(), 0);
    assert!(db.card(&format!("ask:dsh:{SID}:ev-1")).unwrap().is_none());
}

#[test]
fn startup_delay_grows_with_each_attempt_within_its_jitter() {
    let command = "omp --model=@kimi --goal 'Reply DONE'";
    for (tries, base) in [(0u8, 1000u64), (1, 2000), (2, 4000), (3, 8000), (4, 8000)] {
        let delay = startup_delay(command, tries).as_millis() as u64;
        assert!(
            (base..base + STARTUP_JITTER_MS + 1).contains(&delay),
            "attempt {tries}: {delay} ms"
        );
    }
    assert_ne!(
        startup_delay(command, 0),
        startup_delay("omp --model=@sol --goal 'Reply DONE'", 0),
        "the jitter spreads launches"
    );
}

/// A watched launch: the pane `%12` runs `command` and has not written a session.
fn watched_launch(root: &Path, command: &str, tries: u8, seen: Instant) -> (Tracker, Db) {
    let db = Db::open(&root.join("triage.db")).unwrap();
    let mut tracker = Tracker::default();
    tracker.startup.insert(
        command.to_owned(),
        Startup {
            command: command.to_owned(),
            cwd: root.display().to_string(),
            session: "session".to_owned(),
            tries,
            seen,
            pane: Some(pane(root, "%12", "/dev/pts/12", "host: tmp")),
            pending: None,
            due: None,
        },
    );
    tracker
        .startup_panes
        .insert("%12".to_owned(), command.to_owned());
    (tracker, db)
}

/// omp's log for the watched pane's pid, holding the crash that makes a relaunch safe.
fn write_busy_log(root: &Path, body: &str) {
    fs::create_dir_all(root.join(".omp/logs")).unwrap();
    fs::write(root.join(".omp/logs/omp.2026-11-09.0.log"), body).unwrap();
}

#[cfg(unix)]
#[test]
fn startup_death_relaunches_after_its_backoff() {
    if let Some(root) = child_root("startup_death_relaunches_after_its_backoff") {
        let command = "omp --model=@kimi --goal 'Reply DONE'";
        fs::write(root.join("tmux-pane-12-gone"), b"").unwrap();
        write_busy_log(
            &root,
            r#"{"level":"error","message":"Fatal error","err":{"message":"database is locked","code":"SQLITE_BUSY"}}"#,
        );
        let (mut tracker, db) = watched_launch(&root, command, 0, Instant::now());

        let first = tracker.tick(&db).written;
        let scheduled = tracker
            .startup
            .get(command)
            .is_some_and(|entry| entry.due.is_some() && entry.tries == 1);
        assert_eq!(first, 0);
        assert!(scheduled, "the startup death waits out its backoff");
        assert!(
            !root.join("tmux-new-window-count").exists(),
            "no window before the backoff"
        );

        thread::sleep(Duration::from_millis(1600));
        tracker.tick(&db);
        let windows = fs::read_to_string(root.join("tmux-new-window-count")).unwrap_or_default();
        assert_eq!(windows.trim(), "1", "one relaunch after the backoff");
        let log = fs::read_to_string(root.join("tmux.log")).unwrap();
        assert!(log.contains("new-window") && log.contains(command), "{log}");
        let relaunched = tracker.startup.get(command);
        assert!(relaunched.is_some_and(|entry| entry.pending.as_deref() == Some("%42")));
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "startup_death_relaunches_after_its_backoff",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn startup_death_without_a_busy_log_is_forgotten() {
    if let Some(root) = child_root("startup_death_without_a_busy_log_is_forgotten") {
        let command = "omp --model=@kimi --goal 'Reply DONE'";
        fs::write(root.join("tmux-pane-12-gone"), b"").unwrap();
        write_busy_log(
            &root,
            r#"{"level":"error","err":{"message":"No model selected."}}"#,
        );
        let (mut tracker, db) = watched_launch(&root, command, 0, Instant::now());

        assert_eq!(tracker.tick(&db).written, 0);
        assert!(
            tracker.startup.get(command).is_none(),
            "another crash is not repeated"
        );
        assert!(!root.join("tmux-new-window-count").exists());
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "startup_death_without_a_busy_log_is_forgotten",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn startup_retries_stop_with_a_card() {
    if let Some(root) = child_root("startup_retries_stop_with_a_card") {
        let command = "omp --model=@kimi --goal 'Reply DONE'";
        fs::write(root.join("tmux-pane-12-gone"), b"").unwrap();
        write_busy_log(
            &root,
            r#"{"level":"error","message":"Fatal error","err":{"message":"database is locked","code":"SQLITE_BUSY"}}"#,
        );
        let (mut tracker, db) = watched_launch(&root, command, 4, Instant::now());

        let written = tracker.tick(&db).written;
        let queue = db.queue(events::now_ms()).unwrap();
        assert_eq!(written, 1);
        assert_eq!(queue.len(), 1);
        assert!(queue[0].id.starts_with("startup:%12:"), "{}", queue[0].id);
        assert_eq!(queue[0].level.as_deref(), Some("error"));
        assert!(
            queue[0]
                .body
                .as_deref()
                .is_some_and(|body| body.contains(command))
        );
        assert!(tracker.startup.get(command).is_none(), "no fifth attempt");
        assert!(!root.join("tmux-new-window-count").exists());
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "startup_retries_stop_with_a_card",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

#[cfg(unix)]
#[test]
fn startup_launch_that_wrote_a_session_is_not_repeated() {
    if let Some(root) = child_root("startup_launch_that_wrote_a_session_is_not_repeated") {
        let command = "omp --model=@kimi --goal 'Reply DONE'";
        fs::write(root.join("tmux-pane-12-gone"), b"").unwrap();
        write_busy_log(
            &root,
            r#"{"level":"error","message":"Fatal error","err":{"message":"database is locked","code":"SQLITE_BUSY"}}"#,
        );
        let transcript = root.join("transcript.jsonl");
        map_transcript(&root, "/dev/pts/12", &transcript);
        fs::write(&transcript, "").unwrap();
        let (mut tracker, db) = watched_launch(&root, command, 0, Instant::now());

        assert_eq!(tracker.tick(&db).written, 0);
        assert!(
            tracker.startup.get(command).is_none(),
            "a session owns the exit"
        );
        assert!(!root.join("tmux-new-window-count").exists());
        return;
    }

    let scratch = Scratch::new();
    let bin = fake_tmux(scratch.path());
    run_child(
        "startup_launch_that_wrote_a_session_is_not_repeated",
        scratch.path(),
        Some(scratch.path()),
        Some(&bin),
    );
}

fn brief_from_prompt(prompt: &Value) -> String {
    let prompt = prompt.as_str().expect("a launch prompt");
    let path = prompt
        .split_once("Read the brief at ")
        .map(|(_, rest)| rest)
        .and_then(|rest| rest.strip_suffix(" and carry it out."))
        .unwrap_or_else(|| panic!("unexpected launch prompt {prompt}"));
    fs::read_to_string(path).unwrap()
}

#[test]
fn dsh_launch_adopts_a_session_in_its_workspace_directory() {
    let root = PathBuf::from("/dsh/workspaces");
    let launch = Launch {
        dsh_workspace: Some("triage".to_owned()),
        dsh_workspaces: Some(root.clone()),
        ..Launch::default()
    };
    // dsh creates a workspace session in the workspace's own directory, not the project's,
    // so adoption has to look where the bridge put it.
    assert_eq!(
        dsh_track::launch_dir(&launch, "/work/project"),
        root.join("triage")
    );
    let plain = Launch {
        ..Launch::default()
    };
    assert_eq!(
        dsh_track::launch_dir(&plain, "/work/project"),
        PathBuf::from("/work/project")
    );
}

#[test]
fn dsh_workspace_launch_posts_the_workspace_and_briefs_the_project_directory() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let launch = Launch {
        dsh_workspace: Some("triage".to_owned()),
        ..bridge.launch()
    };
    let pane = start_session(
        &db,
        "Ship it",
        "/work/project",
        &launch,
        Start::Goal,
        Task::Fix,
        None,
    );
    assert_eq!(pane, Ok("dsh:session-new".to_owned()));
    let launches = bridge.posts("/v1/launch");
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0]["workspace"], "triage");
    assert!(launches[0].get("cwd").is_none(), "{launches:?}");
    let brief = brief_from_prompt(&launches[0]["prompt"]);
    assert!(brief.starts_with("Work from `/work/project`."), "{brief}");
    assert!(brief.contains("`working_directory` tool"), "{brief}");
    assert!(brief.contains(ENVOY_STATUS_CONTRACT), "{brief}");
}

#[test]
fn dsh_workspace_launch_falls_back_to_the_project_directory_on_an_older_host() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    bridge.edit(|data| data.refuse_workspace = true);
    let launch = Launch {
        dsh_workspace: Some("triage".to_owned()),
        ..bridge.launch()
    };
    let pane = start_session(
        &db,
        "Ship it",
        "/work/project",
        &launch,
        Start::Goal,
        Task::Fix,
        None,
    );
    assert_eq!(pane, Ok("dsh:session-new".to_owned()));
    let launches = bridge.posts("/v1/launch");
    assert_eq!(launches.len(), 2);
    assert_eq!(launches[0]["workspace"], "triage");
    assert!(launches[1]["workspace"].is_null(), "{launches:?}");
    assert_eq!(launches[1]["cwd"], "/work/project");
}

#[test]
fn dsh_workspace_dispatch_brief_names_the_working_directory() {
    let scratch = Scratch::new();
    let db = dsh_db(&scratch);
    let bridge = FakeBridge::start(scratch.path());
    let launch = Launch {
        dsh_workspace: Some("triage".to_owned()),
        ..bridge.launch()
    };
    let card = dsh_card(&db, &format!("done:dsh:{SID}:4"), Kind::Info);
    dispatch(
        &db,
        &card,
        Start::Goal,
        Task::Act,
        None,
        &launch,
        None,
        false,
    )
    .unwrap();
    let launches = bridge.posts("/v1/launch");
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0]["workspace"], "triage");
    let brief = brief_from_prompt(&launches[0]["prompt"]);
    assert!(
        brief.contains("## Working directory\n`/work/project`"),
        "{brief}"
    );
    assert!(brief.contains("## References"), "{brief}");
    assert!(
        brief.find("## Working directory") < brief.find("## References"),
        "{brief}"
    );
}

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};

// ompsdk engine. A fake ompsdk daemon on a unix socket answers the calls triage makes.

static OMPSDK_TESTS: Mutex<()> = Mutex::new(());

fn ompsdk_lock() -> std::sync::MutexGuard<'static, ()> {
    OMPSDK_TESTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

/// What the fake daemon shares across its connections.
#[derive(Default)]
struct FakeState {
    log: Mutex<Vec<Value>>,
    dropped: std::sync::atomic::AtomicBool,
    /// The sessions the fake holds, as `_ompsdk/status` lists them.
    held: Mutex<HashSet<String>>,
    /// The question a turn waits on. A resume replays it, as the daemon does.
    asking: Mutex<Option<Value>>,
    /// Calls that fail once, each with the error message to give.
    failing: Mutex<Vec<(String, String)>>,
    streams: Mutex<Vec<UnixStream>>,
}

/// A fake daemon. It logs every line it reads and answers each call as the daemon does. Each
/// connection gets its own thread. Triage can then reconnect after the daemon drops one.
struct FakeOmpsdk {
    socket: PathBuf,
    state: Arc<FakeState>,
}

impl FakeOmpsdk {
    fn start(root: &Path) -> Self {
        let socket = root.join("ompsdk.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let state = Arc::new(FakeState::default());
        let served = Arc::clone(&state);
        thread::spawn(move || {
            for (connection, stream) in listener.incoming().enumerate() {
                let Ok(stream) = stream else { break };
                let served = Arc::clone(&served);
                thread::spawn(move || fake_ompsdk_serve(stream, connection + 1, &served));
            }
        });
        Self { socket, state }
    }

    /// Whether the fake dropped its first connection, as the `away` scenario does.
    fn dropped(&self) -> bool {
        self.state.dropped.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn sent(&self) -> Vec<Value> {
        self.state.log.lock().unwrap().clone()
    }

    fn find(&self, matches: impl Fn(&Value) -> bool) -> Option<Value> {
        self.sent().into_iter().find(|message| matches(message))
    }

    fn count(&self, method: &str) -> usize {
        self.sent()
            .iter()
            .filter(|message| message["method"] == method)
            .count()
    }

    /// Drop every client. The fake keeps its sessions, as the daemon does while triage restarts.
    fn drop_clients(&self) {
        for stream in self.state.streams.lock().unwrap().drain(..) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Restart the pool. Its sessions and their turns are gone, and every client is dropped.
    fn restart(&self) {
        self.state.held.lock().unwrap().clear();
        *self.state.asking.lock().unwrap() = None;
        self.drop_clients();
    }

    /// Fail the next `method` call with `message`.
    fn fail_once(&self, method: &str, message: &str) {
        self.state
            .failing
            .lock()
            .unwrap()
            .push((method.to_owned(), message.to_owned()));
    }
}

fn fake_ompsdk_serve(stream: UnixStream, connection: usize, state: &FakeState) {
    let writer = stream.try_clone().unwrap();
    state
        .streams
        .lock()
        .unwrap()
        .push(stream.try_clone().unwrap());
    let send = |value: Value| {
        let mut line = value.to_string();
        line.push('\n');
        let _ = (&writer).write_all(line.as_bytes());
    };
    // The prompt id and the elicitation id that the turn waits on.
    let mut waiting: Option<(Value, String)> = None;
    // Whether the next model change fails once, and whether a turn runs with no reply.
    let (mut flaky, mut holding) = (false, false);
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        let message: Value = serde_json::from_str(&line).unwrap();
        state.log.lock().unwrap().push(message.clone());
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            let mut asking = state.asking.lock().unwrap();
            if asking.as_ref().is_some_and(|open| open["id"] == id) {
                *asking = None;
            }
            // An answer to an elicitation releases the turn that asked it.
            match waiting.take() {
                Some((prompt, key)) if id.as_str() == Some(key.as_str()) => {
                    send(
                        json!({"jsonrpc": "2.0", "id": prompt, "result": {"stopReason": "end_turn"}}),
                    );
                }
                other => waiting = other,
            }
            continue;
        };
        let failed = {
            let mut failing = state.failing.lock().unwrap();
            failing
                .iter()
                .position(|(name, _)| name == method)
                .map(|index| failing.remove(index).1)
        };
        if let Some(error) = failed {
            send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": error}}));
            continue;
        }
        let sid = message["params"]["sessionId"]
            .as_str()
            .unwrap_or(OMPSDK_SID)
            .to_owned();
        let result = match method {
            "_ompsdk/status" => {
                let sessions: Vec<Value> = state
                    .held
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|id| json!({"id": id}))
                    .collect();
                json!({"pools": [{"name": "triage", "sessions": sessions}]})
            }
            "session/prompt" => {
                let text = message["params"]["prompt"][0]["text"]
                    .as_str()
                    .unwrap_or_default();
                if fake_scenario(text) == "away" && connection == 1 {
                    // The daemon loses the client mid-turn, and the turn ends while the client is away.
                    state
                        .dropped
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                    let _ = writer.shutdown(std::net::Shutdown::Both);
                    return;
                }
                match fake_scenario(text) {
                    // The turn runs on and never answers.
                    "hold" => {
                        holding = true;
                        continue;
                    }
                    // The first model change fails, as it does when the pool is too busy to answer.
                    "planflaky" => flaky = true,
                    _ => {}
                }
                let asked = match fake_scenario(text) {
                    "ask" => Some(("ask-1", "Which colour?", ask_schema())),
                    "form" => Some(("form-1", "Fill in the form", form_schema())),
                    "confirm" => Some((
                        "confirm-1",
                        "Keep it?",
                        json!({"type": "object", "properties": {"value": {"type": "boolean"}}}),
                    )),
                    "plan" | "planflaky" => Some((
                        "plan-1",
                        "Approve plan and start implementation?",
                        plan_schema(),
                    )),
                    // The agent proposed twice, and omp left the first review open.
                    "plantwice" => {
                        send(json!({"jsonrpc": "2.0", "id": "plan-1", "method": "elicitation/create",
                            "params": {"mode": "form", "sessionId": OMPSDK_SID, "message": "Approve plan and start implementation?", "requestedSchema": plan_schema()}}));
                        Some((
                            "plan-2",
                            "Approve plan and start implementation?",
                            plan_schema(),
                        ))
                    }
                    _ => None,
                };
                match asked {
                    Some((key, question, schema)) => {
                        let request = json!({"jsonrpc": "2.0", "id": key, "method": "elicitation/create",
                            "params": {"mode": "form", "sessionId": OMPSDK_SID, "message": question, "requestedSchema": schema}});
                        *state.asking.lock().unwrap() = Some(request.clone());
                        send(request);
                        waiting = Some((id, key.to_owned()));
                        continue;
                    }
                    None => json!({"stopReason": "end_turn"}),
                }
            }
            // Mirror omp ACP's relative-cwd error response.
            "session/new"
                if !message["params"]["cwd"]
                    .as_str()
                    .is_some_and(|cwd| cwd.starts_with('/')) =>
            {
                let details = format!(
                    "ACP cwd must be absolute: {}",
                    message["params"]["cwd"].as_str().unwrap_or_default()
                );
                send(
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": "Internal error", "data": {"details": details}}}),
                );
                continue;
            }
            "session/new" => {
                state.held.lock().unwrap().insert(OMPSDK_SID.to_owned());
                json!({"sessionId": OMPSDK_SID, "configOptions": fake_options()})
            }
            "session/resume" if state.dropped.load(std::sync::atomic::Ordering::SeqCst) => {
                // The turn end reaches the new connection before the reply that still reports a run.
                send(
                    json!({"jsonrpc": "2.0", "method": "_ompsdk/turn_end", "params": {"sessionId": OMPSDK_SID, "stopReason": "end_turn"}}),
                );
                json!({"configOptions": fake_options(), "_meta": {"ompsdk": {"running": true, "held": true}}})
            }
            "session/resume" => {
                let held = !state.held.lock().unwrap().insert(sid);
                // A session the fake still holds replays the question its turn waits on.
                let asking = state.asking.lock().unwrap().clone().filter(|_| held);
                // A turn that waits on an elicitation is still running, as the daemon reports it.
                let running = waiting.is_some() || holding || asking.is_some();
                send(json!({"jsonrpc": "2.0", "id": id, "result":
                    {"configOptions": fake_options(), "_meta": {"ompsdk": {"running": running, "held": held}}}}));
                if let Some(request) = asking {
                    send(request);
                }
                continue;
            }
            "session/close" => {
                state.held.lock().unwrap().remove(&sid);
                json!({})
            }
            "session/set_config_option" if flaky && message["params"]["configId"] == "model" => {
                flaky = false;
                send(
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": "session/set_config_option timed out"}}),
                );
                continue;
            }
            "session/set_config_option" => json!({"configOptions": fake_options()}),
            "_session/steering" => json!({"outcome": "promptRequired", "queue": 0}),
            _ => json!({}),
        };
        send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }
}

const OMPSDK_SID: &str = "sid-1";

fn fake_options() -> Value {
    json!([
        {"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "default",
         "options": [{"value": "default", "name": "Default"}, {"value": "plan", "name": "Plan"}]},
        {"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "openai/gpt-x",
         "options": [{"value": "openai/gpt-x", "name": "GPT X"}, {"value": "anthropic/claude-smol", "name": "Smol"}]},
        {"id": "thinking", "name": "Thinking", "category": "thought_level", "type": "select", "currentValue": "off",
         "options": [{"value": "off", "name": "Off"}, {"value": "low", "name": "Low"}, {"value": "medium", "name": "Medium"}, {"value": "high", "name": "High"}]}
    ])
}

fn ask_schema() -> Value {
    json!({"type": "object", "properties": {
        "q0": {"type": "string", "title": "Which colour?", "oneOf": [{"const": "red", "title": "Red"}, {"const": "blue", "title": "Blue"}]},
        "q0__other": {"type": "string", "title": "Other"}
    }, "required": ["q0"]})
}

fn plan_schema() -> Value {
    json!({"type": "object", "properties": {"value": {"type": "string", "enum": ["Approve and execute", "Refine plan"]}}, "required": ["value"]})
}

/// A two-question form elicitation, titled and defaulted the way `acp-agent.ts` writes them.
fn form_schema() -> Value {
    json!({"type": "object", "properties": {
        "apply": {"type": "string", "title": "Apply the headline change?", "default": "yes",
                  "oneOf": [{"const": "yes", "title": "Yes, apply it"}, {"const": "no", "title": "No"}]},
        "live": {"type": "string", "title": "It also updates the live page.", "default": "update",
                 "oneOf": [{"const": "update", "title": "Update it now"}, {"const": "leave", "title": "Leave it"}]},
    }, "required": ["apply", "live"]})
}

/// The HTML omp asked with, which the session transcript carries for the same questions.
const OMPSDK_FORM_HTML: &str = "<form><p>Two profile edits wait.</p><fieldset><legend>Apply the headline change?</legend><pre>OLD: Old\nNEW: New</pre><label><input type='radio' name='apply' value='yes' checked> Yes, apply it</label><label><input type='radio' name='apply' value='no'> No</label></fieldset><fieldset><legend>Live profile</legend><p>It also updates the live page.</p><label><input type='radio' name='live' value='update' checked> Update it now</label><label><input type='radio' name='live' value='leave'> Leave it</label></fieldset></form>";

/// The scenario a prompt names: the word after `SCENARIO`, which a brief heading or brief file name carries.
fn fake_scenario(text: &str) -> &str {
    let Some((_, rest)) = text.split_once("SCENARIO") else {
        return "plain";
    };
    let rest = rest.trim_start_matches([' ', '-']);
    &rest[..rest
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(rest.len())]
}

fn ompsdk_brief(root: &Path, name: &str, heading: &str) -> PathBuf {
    let path = root.join(name);
    fs::write(&path, format!("{heading}\n\nReply with the report.\n")).unwrap();
    path
}

fn ompsdk_launch(fake: &FakeOmpsdk) -> Launch {
    Launch {
        engine: Engine::Ompsdk,
        ompsdk_socket: Some(fake.socket.clone()),
        ..Launch::default()
    }
}

/// Poll the ompsdk tracker until `done` holds. A reply reaches the connection a moment after its call.
fn ompsdk_poll_until(
    memo: &mut ompsdk_track::Memo,
    db: &Db,
    launch: &Launch,
    done: impl Fn(&Db) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(db) {
        assert!(
            Instant::now() < deadline,
            "ompsdk poll never reached the expected state"
        );
        memo.tick(db, launch);
        thread::sleep(Duration::from_millis(20));
    }
}

/// Wait until the fake logs a message that `found` picks.
fn wait_for(fake: &FakeOmpsdk, found: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(message) = fake.find(&found) {
            return message;
        }
        assert!(
            Instant::now() < deadline,
            "the fake daemon never logged the expected message"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn ompsdk_launch_sets_mode_model_and_thinking_then_prompts() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = Launch {
        model: Some("openai/gpt-x".to_owned()),
        thinking: Some("high".to_owned()),
        ..ompsdk_launch(&fake)
    };
    let brief = ompsdk_brief(scratch.path(), "brief.md", "Plan the change");
    let pane = ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Plan,
        None,
        "Plan it",
    )
    .unwrap();
    assert_eq!(pane, "ompsdk:sid-1");
    let set = |config: &str, value: &str| {
        fake.find(|m| {
            m["method"] == "session/set_config_option"
                && m["params"]["configId"] == config
                && m["params"]["value"] == value
        })
        .is_some()
    };
    assert!(set("mode", "plan"));
    assert!(set("model", "openai/gpt-x"));
    assert!(set("thinking", "high"));
    let prompt = wait_for(&fake, |m| m["method"] == "session/prompt");
    let text = prompt["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(text.contains(&brief.display().to_string()), "{text}");
    // The gateway picks the model from this message, so it carries the task itself.
    assert!(text.contains("Plan the change"), "{text}");
}

#[test]
fn a_brief_opening_quotes_the_task_without_triage_instructions() {
    let scratch = Scratch::new();
    let path = scratch.path().join("brief.md");
    fs::write(&path, session_brief("Rename the key", Start::Plan, Task::Fix, None)).unwrap();
    assert_eq!(brief_opening(&path).unwrap(), "\n\nThe brief's task:\n\nRename the key");

    // A dispatch keeps the user's note, which follows the task's direction in the brief.
    let brief = context_brief("Checkout charges twice", Start::Plan, Task::Fix, "A client sees this.", None);
    fs::write(&path, brief).unwrap();
    let opening = brief_opening(&path).unwrap();
    assert!(opening.contains("Checkout charges twice") && opening.ends_with("A client sees this."), "{opening}");
    assert!(!opening.contains(FIX_DIRECTION) && !opening.contains("## Instructions"), "{opening}");
}

#[test]
fn launch_directory_expands_home_and_refuses_relative_paths() {
    let home = std::env::var("HOME").unwrap();
    assert_eq!(workdir("").unwrap(), home);
    assert_eq!(workdir("~").unwrap(), home);
    assert_eq!(workdir("~/").unwrap(), home);
    assert_eq!(workdir("~/a/b/").unwrap(), format!("{home}/a/b"));
    assert_eq!(workdir("/abs/x/").unwrap(), "/abs/x");
    assert_eq!(
        workdir("notes").unwrap_err(),
        "working directory must be absolute: notes"
    );
    assert_eq!(
        workdir("~other/x").unwrap_err(),
        "working directory must be absolute: ~other/x"
    );
}

// A worktree directory may not exist when an autorules card is dispatched later.
#[test]
fn launch_directory_does_not_require_the_directory_to_exist() {
    assert_eq!(
        workdir("/path/that/does/not/exist").unwrap(),
        "/path/that/does/not/exist"
    );
}

#[test]
fn launch_directory_rejects_tilde_for_another_user() {
    assert_eq!(
        workdir("~someone/project").unwrap_err(),
        "working directory must be absolute: ~someone/project"
    );
}

#[test]
fn ompsdk_launch_error_carries_the_agent_details() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let brief = ompsdk_brief(scratch.path(), "brief.md", "Fix it");
    let error = ompsdk_track::launch_new(
        &db,
        &ompsdk_launch(&fake),
        "~/",
        &brief,
        Start::Goal,
        None,
        "Fix it",
    )
    .unwrap_err();
    assert_eq!(error, "Internal error: ACP cwd must be absolute: ~/");
}

#[test]
fn ompsdk_ask_question_becomes_a_card_and_answers_back() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "brief.md", "SCENARIO ask");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Ask it",
    )
    .unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| {
        db.card("ask:ompsdk:sid-1:ask-1").unwrap().is_some()
    });
    let (card, swipe) = db.card("ask:ompsdk:sid-1:ask-1").unwrap().unwrap();
    assert_eq!(card.kind, Kind::Ask);
    assert!(card.answerable);
    assert_eq!(card.source.uri, "ompsdk://session/sid-1");
    assert_eq!(card.engine.as_deref(), Some("ompsdk"));
    let labels: Vec<&str> = card
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(labels, ["Red", "Blue"]);
    assert!(!card.options[0].recommended);
    assert!(swipe.is_none());
    let answer = AnswerReq {
        option: Some(1),
        ..AnswerReq::default()
    };
    ompsdk_track::answer_ask(&db, &card, "sid-1", &answer, &launch).unwrap();
    let accepted = wait_for(&fake, |m| m["id"] == "ask-1" && m.get("result").is_some());
    assert_eq!(
        accepted["result"],
        json!({"action": "accept", "content": {"q0": "blue"}})
    );
    let (_, swipe) = db.card("ask:ompsdk:sid-1:ask-1").unwrap().unwrap();
    assert_eq!(swipe.unwrap().reason.as_deref(), Some("sent to ompsdk"));
}

#[test]
fn ompsdk_form_ask_shows_each_question_with_its_own_context() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    run_child(
        "ompsdk_form_ask_child",
        scratch.path(),
        Some(&scratch.path().join("home")),
        None,
    );
}

// omp reads the transcript from $HOME, so this runs in a child process with its own HOME.
#[test]
fn ompsdk_form_ask_child() {
    let Some(root) = child_root("ompsdk_form_ask_child") else {
        return;
    };
    write_ompsdk_transcript(
        &root.join("home"),
        &[json!({"type": "message", "id": "call-form", "message": {
            "role": "assistant", "stopReason": "toolUse",
            "content": [{"type": "toolCall", "id": "call-form", "name": "ask",
                         "arguments": {"html": OMPSDK_FORM_HTML}}]}})],
    );
    let db = Db::open(&root.join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(&root);
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(&root, "brief.md", "SCENARIO form");
    ompsdk_track::launch_new(&db, &launch, "/work/project", &brief, Start::Goal, None, "Ask it").unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| {
        db.card("ask:ompsdk:sid-1:form-1").unwrap().is_some()
    });
    let (card, _) = db.card("ask:ompsdk:sid-1:form-1").unwrap().unwrap();
    let steps: Vec<(String, String, String)> = card
        .questions
        .iter()
        .map(|question| {
            let star = question.star.clone().unwrap_or_default();
            (question.label.clone(), star.situation, star.task)
        })
        .collect();
    let labels: Vec<&str> = card.questions[0].options.iter().map(|option| option.label.as_str()).collect();
    let shown = card.title == "Apply the headline change?"
        && card.star.situation == "Two profile edits wait."
        && steps
            == [
                (
                    "Apply the headline change?".to_owned(),
                    "Two profile edits wait.\n\n```\nOLD: Old\nNEW: New\n```".to_owned(),
                    String::new(),
                ),
                (
                    "Live profile".to_owned(),
                    String::new(),
                    "It also updates the live page.".to_owned(),
                ),
            ]
        && labels == ["Yes, apply it", "No"]
        && card.questions[0].options[0].recommended
        && !card.questions[0].options[1].recommended;
    assert!(shown, "steps: {steps:?}\ncard: {card:?}");
    let answer = AnswerReq {
        answers: vec![
            events::Answer {
                option: Some(1),
                text: None,
            },
            events::Answer {
                option: Some(1),
                text: None,
            },
        ],
        ..AnswerReq::default()
    };
    ompsdk_track::answer_ask(&db, &card, "sid-1", &answer, &launch).unwrap();
    let accepted = wait_for(&fake, |m| m["id"] == "form-1" && m.get("result").is_some());
    assert_eq!(
        accepted["result"],
        json!({"action": "accept", "content": {"apply": "no", "live": "leave"}})
    );
}

#[test]
fn ompsdk_confirm_is_declined_without_a_card() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "brief.md", "SCENARIO confirm");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Confirm it",
    )
    .unwrap();
    let declined = wait_for(&fake, |m| {
        m["id"] == "confirm-1" && m["result"]["action"] == "decline"
    });
    assert_eq!(declined["result"], json!({"action": "decline"}));
    let mut memo = ompsdk_track::Memo::default();
    memo.tick(&db, &launch);
    memo.tick(&db, &launch);
    assert!(db.card("ask:ompsdk:sid-1:confirm-1").unwrap().is_none());
}

#[test]
fn ompsdk_plan_approval_sets_the_executor_before_accepting() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "SCENARIO-plan.md", "Plan the change");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Plan,
        None,
        "Plan it",
    )
    .unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| {
        db.card("plan:ompsdk:sid-1:plan-1").unwrap().is_some()
    });
    let (card, _) = db.card("plan:ompsdk:sid-1:plan-1").unwrap().unwrap();
    assert_eq!(card.kind, Kind::Plan);
    ompsdk_track::answer_plan(
        &db,
        &card,
        "sid-1",
        &AnswerReq::default(),
        dsh_track::PlanChoice {
            option: Some(0),
            refinement: None,
            executor: Some("anthropic/claude-smol"),
            executor_effort: Some("medium"),
        },
        &launch,
    )
    .unwrap();
    wait_for(&fake, |m| m["id"] == "plan-1" && m.get("result").is_some());
    let log = fake.sent();
    let accept = log
        .iter()
        .position(|m| m["id"] == "plan-1" && m.get("result").is_some())
        .unwrap();
    let before_accept = |config: &str, value: &str| {
        log.iter()
            .position(|m| {
                m["method"] == "session/set_config_option"
                    && m["params"]["configId"] == config
                    && m["params"]["value"] == value
            })
            .is_some_and(|at| at < accept)
    };
    assert!(before_accept("model", "anthropic/claude-smol"));
    assert!(before_accept("thinking", "medium"));
    assert_eq!(
        log[accept]["result"]["content"]["value"],
        "Approve and execute"
    );
}

#[test]
fn ompsdk_plan_into_approves_the_first_plan_without_a_card() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "SCENARIO-plan.md", "Plan the change");
    let start = Start::PlanInto(Some("anthropic/claude-smol"), Some("low"));
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        start,
        None,
        "Plan into",
    )
    .unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |_| {
        fake.find(|m| {
            m["id"] == "plan-1" && m["result"]["content"]["value"] == "Approve and execute"
        })
        .is_some()
    });
    assert!(db.card("plan:ompsdk:sid-1:plan-1").unwrap().is_none());
    assert!(
        fake.find(|m| m["method"] == "session/set_config_option"
            && m["params"]["value"] == "anthropic/claude-smol")
            .is_some()
    );
}

#[test]
fn ompsdk_brief_into_a_session_that_ran_plans_on_the_launch_model() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = Launch {
        model: Some("openai/gpt-x".to_owned()),
        thinking: Some("high".to_owned()),
        ..ompsdk_launch(&fake)
    };
    let brief = ompsdk_brief(scratch.path(), "SCENARIO-plan.md", "Plan the change");
    let start = Start::PlanInto(Some("anthropic/claude-smol"), None);
    ompsdk_track::launch_new(&db, &launch, "/work/project", &brief, start, None, "Plan into").unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |_| {
        fake.find(|m| m["id"] == "plan-1" && m["result"]["content"]["value"] == "Approve and execute")
            .is_some()
    });
    // Approval left the session on its executor. This brief must restore its planner before planning.
    let before = fake.sent().len();
    let card = ompsdk_card(&db, "done:ompsdk:sid-1:e1", Kind::Info);
    let next = ompsdk_brief(scratch.path(), "next.md", "Plan the next change");
    assert_eq!(
        ompsdk_track::launch_brief(&db, &card, &launch, &next, start, None).unwrap(),
        "ompsdk:sid-1"
    );
    wait_until("the next brief's prompt", || fake.count("session/prompt") == 2);
    let turn = fake.sent()[before..].to_vec();
    let at = |config: &str, value: &str| {
        turn.iter().position(|m| {
            m["method"] == "session/set_config_option"
                && m["params"]["configId"] == config
                && m["params"]["value"] == value
        })
    };
    let prompt = turn
        .iter()
        .position(|m| m["method"] == "session/prompt")
        .expect("the next brief was never prompted");
    for (config, value) in [("mode", "plan"), ("model", "openai/gpt-x"), ("thinking", "high")] {
        assert!(
            at(config, value).is_some_and(|set| set < prompt),
            "the next brief's turn never set {config} to {value} before its prompt"
        );
    }
}

#[test]
fn ompsdk_plan_into_retries_a_failed_approval_without_a_card() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "SCENARIO-planflaky.md", "Plan the change");
    let start = Start::PlanInto(Some("anthropic/claude-smol"), None);
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        start,
        None,
        "Plan into",
    )
    .unwrap();
    let mut memo = ompsdk_track::Memo::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut now = events::now_ms();
    while fake
        .find(|m| m["id"] == "plan-1" && m["result"]["content"]["value"] == "Approve and execute")
        .is_none()
    {
        assert!(Instant::now() < deadline, "the plan was never approved");
        assert!(
            db.card("plan:ompsdk:sid-1:plan-1").unwrap().is_none(),
            "a failed auto-approval wrote a plan card"
        );
        ompsdk_track::tick(&mut memo, &db, &launch, now);
        now += 31_000;
        thread::sleep(Duration::from_millis(20));
    }
    let model_sets = fake
        .sent()
        .iter()
        .filter(|m| {
            m["method"] == "session/set_config_option" && m["params"]["configId"] == "model"
        })
        .count();
    assert_eq!(model_sets, 2);
    assert!(db.card("plan:ompsdk:sid-1:plan-1").unwrap().is_none());
}

#[test]
fn ompsdk_plan_into_keeps_trying_behind_its_card_and_closes_it() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "SCENARIO-plan.md", "Plan the change");
    let start = Start::PlanInto(Some("anthropic/claude-smol"), None);
    ompsdk_track::launch_new(&db, &launch, "/work/project", &brief, start, None, "Plan into").unwrap();
    // The launch set the planner's model. Each approval try then fails until the card is out.
    wait_for(&fake, |m| m["method"] == "session/prompt");
    for _ in 0..8 {
        fake.fail_once("session/set_config_option", "unknown model");
    }
    let mut memo = ompsdk_track::Memo::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut now = events::now_ms();
    let card = "plan:ompsdk:sid-1:plan-1";
    let approved = || {
        fake.find(|m| m["id"] == "plan-1" && m["result"]["content"]["value"] == "Approve and execute")
            .is_some()
    };
    while db.card(card).unwrap().is_none() {
        assert!(Instant::now() < deadline, "the failing approval never wrote its card");
        assert!(!approved(), "the plan was approved while every try failed");
        ompsdk_track::tick(&mut memo, &db, &launch, now);
        now += 800_000;
        thread::sleep(Duration::from_millis(20));
    }
    while db.card(card).unwrap().unwrap().1.is_none() {
        assert!(Instant::now() < deadline, "the card stayed open after the approval worked");
        ompsdk_track::tick(&mut memo, &db, &launch, now);
        now += 800_000;
        thread::sleep(Duration::from_millis(20));
    }
    assert!(approved());
}

#[test]
fn ompsdk_earlier_plan_review_gets_no_card_and_is_accepted_with_the_one_answered() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "SCENARIO-plantwice.md", "Plan the change");
    ompsdk_track::launch_new(&db, &launch, "/work/project", &brief, Start::Plan, None, "Plan it").unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| {
        db.card("plan:ompsdk:sid-1:plan-2").unwrap().is_some()
    });
    memo.tick(&db, &launch);
    assert!(db.card("plan:ompsdk:sid-1:plan-1").unwrap().is_none());
    let (card, _) = db.card("plan:ompsdk:sid-1:plan-2").unwrap().unwrap();
    ompsdk_track::answer_plan(
        &db,
        &card,
        "sid-1",
        &AnswerReq::default(),
        dsh_track::PlanChoice { option: Some(0), refinement: None, executor: None, executor_effort: None },
        &launch,
    )
    .unwrap();
    wait_for(&fake, |m| m["id"] == "plan-2" && m.get("result").is_some());
    let log = fake.sent();
    let accepted = |key: &str| {
        log.iter()
            .position(|m| m["id"] == key && m["result"]["content"]["value"] == "Approve and execute")
    };
    assert!(accepted("plan-1").is_some_and(|earlier| Some(earlier) < accepted("plan-2")));
}

// The smol role comes from omp's config under $HOME. This runs in a child with its own HOME.

#[test]
fn ompsdk_plan_approval_without_a_model_runs_on_the_smol_role() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let home = scratch.path().join("home");
    run_child("ompsdk_default_executor_child", scratch.path(), Some(home.as_path()), None);
}

#[test]
fn ompsdk_default_executor_child() {
    let Some(root) = child_root("ompsdk_default_executor_child") else {
        return;
    };
    let agent = root.join("home/.omp/agent");
    fs::create_dir_all(&agent).unwrap();
    fs::write(agent.join("config.yml"), "modelRoles:\n  smol: anthropic/claude-smol:low\n").unwrap();
    let db = Db::open(&root.join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(&root);
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(&root, "SCENARIO-plan.md", "Plan the change");
    ompsdk_track::launch_new(&db, &launch, "/work/project", &brief, Start::Plan, None, "Plan it").unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| {
        db.card("plan:ompsdk:sid-1:plan-1").unwrap().is_some()
    });
    let (card, _) = db.card("plan:ompsdk:sid-1:plan-1").unwrap().unwrap();
    let approve = AnswerReq { option: Some(0), ..AnswerReq::default() };
    answer(&db, &card, &approve, &launch, None).unwrap();
    wait_for(&fake, |m| m["id"] == "plan-1" && m.get("result").is_some());
    let set = |config: &str, value: &str| {
        fake.find(|m| {
            m["method"] == "session/set_config_option"
                && m["params"]["configId"] == config
                && m["params"]["value"] == value
        })
        .is_some()
    };
    assert!(set("model", "anthropic/claude-smol"));
    assert!(set("thinking", "low"));
}

#[test]
fn ompsdk_long_running_turn_is_never_resumed() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "brief.md", "SCENARIO hold");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Hold it",
    )
    .unwrap();
    wait_for(&fake, |m| m["method"] == "session/prompt");
    let mut memo = ompsdk_track::Memo::default();
    let mut now = events::now_ms();
    // One poll a second for two minutes, far past the polls a finished turn's transcript gets.
    for _ in 0..120 {
        ompsdk_track::tick(&mut memo, &db, &launch, now);
        now += 1_000;
        thread::sleep(Duration::from_millis(2));
    }
    let resumes = fake
        .sent()
        .iter()
        .filter(|m| m["method"] == "session/resume")
        .count();
    let prompts = fake
        .sent()
        .iter()
        .filter(|m| m["method"] == "session/prompt")
        .count();
    // Only the first poll on a fresh connection resumes held sessions.
    assert!(resumes <= 1, "a running turn was resumed {resumes} times");
    assert_eq!(prompts, 1, "a running turn was prompted again");
}

/// Write the transcript the fake session's turn leaves in `home`, where omp keeps it.
fn write_ompsdk_transcript(home: &Path, lines: &[Value]) {
    let dir = home.join(".omp/agent/sessions/-work-project");
    fs::create_dir_all(&dir).unwrap();
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(dir.join("2026-01-01T00-00-00Z_sid-1.jsonl"), text).unwrap();
}

fn ompsdk_entry(id: &str, text: &str) -> Value {
    json!({"type": "message", "id": id, "message": {"role": "assistant", "stopReason": "stop", "content": [{"type": "text", "text": text}]}})
}

// omp reads the transcript from $HOME, so these run in a child process with its own HOME.

#[test]
fn ompsdk_status_reply_reports_and_closes_the_session() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    run_child(
        "ompsdk_status_reply_child",
        scratch.path(),
        Some(&scratch.path().join("home")),
        None,
    );
}

#[test]
fn ompsdk_status_reply_child() {
    let Some(root) = child_root("ompsdk_status_reply_child") else {
        return;
    };
    write_ompsdk_transcript(
        &root.join("home"),
        &[ompsdk_entry("e1", "ENVOY_STATUS: complete\n\nDone.")],
    );
    let db = Db::open(&root.join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(&root);
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(&root, "brief.md", "SCENARIO plain");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Finish it",
    )
    .unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| {
        db.card("done:ompsdk:sid-1:e1").unwrap().is_some()
    });
    let (card, _) = db.card("done:ompsdk:sid-1:e1").unwrap().unwrap();
    assert_eq!(card.kind, Kind::Info);
    assert_eq!(card.engine.as_deref(), Some("ompsdk"));
    // The poll after the card closes the session.
    ompsdk_poll_until(&mut memo, &db, &launch, |_| {
        fake.count("session/close") == 1
    });
}

#[test]
fn ompsdk_reply_without_status_continues_five_times_then_reports() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    run_child(
        "ompsdk_continuation_child",
        scratch.path(),
        Some(&scratch.path().join("home")),
        None,
    );
}

#[test]
fn ompsdk_continuation_child() {
    let Some(root) = child_root("ompsdk_continuation_child") else {
        return;
    };
    write_ompsdk_transcript(
        &root.join("home"),
        &[ompsdk_entry("e1", "Done, with no status line.")],
    );
    let db = Db::open(&root.join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(&root);
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(&root, "brief.md", "SCENARIO plain");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Continue it",
    )
    .unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| {
        db.card("done:ompsdk:sid-1:e1").unwrap().is_some()
    });
    let continuations = fake
        .sent()
        .iter()
        .filter(|m| {
            m["method"] == "session/prompt"
                && m["params"]["prompt"][0]["text"]
                    .as_str()
                    .is_some_and(|text| text.starts_with("Continue the triage brief at"))
        })
        .count();
    assert_eq!(continuations, 5);
}

/// Tick the ompsdk poll on a clock that moves `step_ms` a poll, until `done` holds.
fn ompsdk_tick_until(
    memo: &mut ompsdk_track::Memo,
    db: &Db,
    launch: &Launch,
    step_ms: i64,
    done: impl Fn() -> bool,
) {
    let mut now = events::now_ms();
    for _ in 0..300 {
        if done() {
            return;
        }
        ompsdk_track::tick(memo, db, launch, now);
        now += step_ms;
        thread::sleep(Duration::from_millis(20));
    }
    panic!("ompsdk poll never reached the expected state");
}

/// The cut prompts the fake daemon got.
fn cut_prompts(fake: &FakeOmpsdk) -> Vec<String> {
    fake.sent()
        .iter()
        .filter(|m| m["method"] == "session/prompt")
        .filter_map(|m| m["params"]["prompt"][0]["text"].as_str().map(str::to_owned))
        .filter(|text| text.starts_with("Continue where you stopped."))
        .collect()
}

/// The fake session's entry in `ompsdk-sessions.json`.
fn ompsdk_tracked(root: &Path) -> Value {
    let state: Value =
        serde_json::from_str(&fs::read_to_string(root.join("ompsdk-sessions.json")).unwrap())
            .unwrap();
    state["sessions"][0].clone()
}

/// The card that tells the user a session stopped.
fn stopped_card(db: &Db) -> Option<Card> {
    db.unresolved_cards()
        .unwrap()
        .into_iter()
        .find(|card| card.id.starts_with("done:ompsdk:sid-1:stopped"))
}

#[test]
fn ompsdk_turn_cut_again_and_again_waits_longer_then_stops_with_a_card() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    run_child(
        "ompsdk_cut_loop_child",
        scratch.path(),
        Some(&scratch.path().join("home")),
        None,
    );
}

#[test]
fn ompsdk_cut_loop_child() {
    let Some(root) = child_root("ompsdk_cut_loop_child") else {
        return;
    };
    // A turn the daemon canceled leaves an aborted assistant entry. The fake ends every turn that way.
    let aborted = json!({"type": "message", "id": "e1", "message": {"role": "assistant", "stopReason": "aborted", "content": []}});
    write_ompsdk_transcript(&root.join("home"), &[aborted]);
    let db = Db::open(&root.join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(&root);
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(&root, "brief.md", "SCENARIO plain");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Restart it",
    )
    .unwrap();
    let mut memo = ompsdk_track::Memo::default();
    // Five minutes a poll is less than the work that clears the count of cuts in a row.
    ompsdk_tick_until(&mut memo, &db, &launch, 300_000, || {
        fake.count("session/close") == 1
    });
    assert_eq!(cut_prompts(&fake).len(), 5);
    assert!(
        stopped_card(&db).is_some(),
        "no card told the user the session stopped"
    );
    let entry = ompsdk_tracked(&root);
    assert_eq!(entry["parked"], true, "{entry}");
    assert_eq!(entry["loaded"], false, "{entry}");
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// An ompsdk card for the fake's session, queued and unanswered.
fn ompsdk_card(db: &Db, id: &str, kind: Kind) -> Card {
    let card = Card {
        id: id.to_owned(),
        kind,
        priority: 1,
        created_ms: events::now_ms(),
        source: Source {
            uri: format!("ompsdk://session/{OMPSDK_SID}"),
            label: "ompsdk Gate fix".to_owned(),
            cwd: "/work/project".to_owned(),
            pane: None,
            target: None,
        },
        title: "Open it".to_owned(),
        star: Star::default(),
        options: Vec::new(),
        answerable: false,
        allow_other: false,
        questions: Vec::new(),
        body: None,
        refs: Vec::new(),
        level: Some("info".to_owned()),
        tool_call_id: None,
        report_due: false,
        engine: Some("ompsdk".to_owned()),
        status: None,
    };
    db.insert_card(&card).unwrap();
    card
}

/// A bin directory with fake tmux and omp, which can report a lease for sid-1.
#[cfg(unix)]
fn ompsdk_cli_bin(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let bin = fake_tmux(root);
    let omp = bin.join("omp");
    fs::write(
        &omp,
        "#!/bin/sh\nif [ -f \"$HOME/lease-held\" ]; then echo '{\"held\": [\"sid-1\"]}'; else echo '{\"held\": false}'; fi\n",
    )
    .unwrap();
    fs::set_permissions(&omp, fs::Permissions::from_mode(0o700)).unwrap();
    bin
}

// The daemon ends the turn while triage is away. The end reaches the new connection and the
// session settles once. No second prompt or cut follows.

#[test]
fn ompsdk_turn_ended_while_away_is_settled_once_on_resume() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let home = scratch.path().join("home");
    run_child(
        "ompsdk_away_child",
        scratch.path(),
        Some(home.as_path()),
        None,
    );
}

#[test]
fn ompsdk_away_child() {
    let Some(root) = child_root("ompsdk_away_child") else {
        return;
    };
    write_ompsdk_transcript(
        &root.join("home"),
        &[ompsdk_entry("e1", "ENVOY_STATUS: complete\n\nDone.")],
    );
    let db = Db::open(&root.join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(&root);
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(&root, "brief.md", "SCENARIO away");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Away",
    )
    .unwrap();
    wait_until("the daemon to drop the client", || fake.dropped());
    // The reader notices the closed socket a moment after the daemon drops it.
    thread::sleep(Duration::from_millis(100));
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| {
        db.card("done:ompsdk:sid-1:e1").unwrap().is_some()
    });
    ompsdk_poll_until(&mut memo, &db, &launch, |_| {
        fake.count("session/close") == 1
    });
    let sent = fake.sent();
    let count = |method: &str| sent.iter().filter(|m| m["method"] == method).count();
    assert_eq!(
        count("session/resume"),
        1,
        "the session resumed more than once"
    );
    assert_eq!(count("session/prompt"), 1, "the turn was driven again");
    assert_eq!(
        count("session/close"),
        1,
        "the session closed more than once"
    );
    let (card, _) = db.card("done:ompsdk:sid-1:e1").unwrap().unwrap();
    assert_eq!(card.engine.as_deref(), Some("ompsdk"));
}

// Open in CLI hands the session to a tmux window. The fake tmux logs the window's command.

#[test]
fn ompsdk_open_cli_resumes_a_running_turn_with_the_cut_prompt() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let bin = ompsdk_cli_bin(scratch.path());
    let home = scratch.path().join("home");
    run_child(
        "ompsdk_open_cli_running_child",
        scratch.path(),
        Some(home.as_path()),
        Some(bin.as_path()),
    );
}

#[test]
fn ompsdk_open_cli_running_child() {
    let Some(root) = child_root("ompsdk_open_cli_running_child") else {
        return;
    };
    write_ompsdk_transcript(&root.join("home"), &[ompsdk_entry("e1", "Still going.")]);
    let db = Db::open(&root.join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(&root);
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(&root, "brief.md", "SCENARIO ask");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Open it",
    )
    .unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| {
        db.card("ask:ompsdk:sid-1:ask-1").unwrap().is_some()
    });
    ompsdk_card(&db, "info:ompsdk:sid-1:e1", Kind::Info);
    let (ask, _) = db.card("ask:ompsdk:sid-1:ask-1").unwrap().unwrap();
    ompsdk_track::open_cli(&db, &ask, "sid-1", &launch).unwrap();

    let log = fs::read_to_string(root.join("home/tmux.log")).unwrap();
    let window = log
        .lines()
        .find(|line| line.starts_with("new-window "))
        .unwrap();
    assert!(window.contains("omp --resume='"), "{window}");
    assert!(
        window.contains("2026-01-01T00-00-00Z_sid-1.jsonl"),
        "{window}"
    );
    assert!(window.contains("'Continue where you stopped.'"), "{window}");
    assert_eq!(
        fake.sent()
            .iter()
            .filter(|m| m["method"] == "session/close")
            .count(),
        1
    );
    let state: Value =
        serde_json::from_str(&fs::read_to_string(root.join("ompsdk-sessions.json")).unwrap())
            .unwrap();
    assert_eq!(state["sessions"], json!([]), "the entry is dropped");
    let (_, swipe) = db.card("ask:ompsdk:sid-1:ask-1").unwrap().unwrap();
    let swipe = swipe.unwrap();
    assert_eq!(swipe.action, "done");
    assert_eq!(swipe.text.as_deref(), Some("Open in CLI"));
    assert_eq!(swipe.reason.as_deref(), Some("opened in cli %42"));
    let (_, other) = db.card("info:ompsdk:sid-1:e1").unwrap().unwrap();
    assert_eq!(other.unwrap().reason.as_deref(), Some("opened in cli %42"));
}

#[test]
fn ompsdk_open_cli_hands_an_idle_session_over_without_a_cut_prompt() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let bin = ompsdk_cli_bin(scratch.path());
    let home = scratch.path().join("home");
    run_child(
        "ompsdk_open_cli_idle_child",
        scratch.path(),
        Some(home.as_path()),
        Some(bin.as_path()),
    );
}

#[test]
fn ompsdk_open_cli_idle_child() {
    let Some(root) = child_root("ompsdk_open_cli_idle_child") else {
        return;
    };
    write_ompsdk_transcript(&root.join("home"), &[ompsdk_entry("e1", "Done.")]);
    let db = Db::open(&root.join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(&root);
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(&root, "brief.md", "SCENARIO plain");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Open it",
    )
    .unwrap();
    wait_until("the turn to end", || {
        matches!(
            crate::ompsdk::client(&fake.socket).unwrap().turn("sid-1"),
            crate::ompsdk::Turn::Ended(_)
        )
    });
    let card = ompsdk_card(&db, "ask:ompsdk:sid-1:ask-1", Kind::Ask);
    ompsdk_track::open_cli(&db, &card, "sid-1", &launch).unwrap();

    let log = fs::read_to_string(root.join("home/tmux.log")).unwrap();
    let window = log
        .lines()
        .find(|line| line.starts_with("new-window "))
        .unwrap();
    assert!(window.contains("omp --resume='"), "{window}");
    assert!(!window.contains("Continue where you stopped."), "{window}");
    let (_, swipe) = db.card(&card.id).unwrap().unwrap();
    assert_eq!(swipe.unwrap().text.as_deref(), Some("Open in CLI"));
}
/// Copy a card as the reload route does, assigning a fresh id and creation time.
#[cfg(unix)]
fn reload_ompsdk_card(db: &Db, card: &Card) -> Card {
    let mut copy = card.clone();
    copy.id = format!("reload:{}:copy", card.id);
    copy.created_ms = events::now_ms();
    db.insert_card(&copy).unwrap();
    copy
}

#[test]
fn ompsdk_reloaded_card_opens_in_cli_after_close_forgets_its_entry() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let bin = ompsdk_cli_bin(scratch.path());
    run_child("ompsdk_reloaded_cli_child", scratch.path(), Some(&scratch.path().join("home")), Some(&bin));
}

#[test]
fn ompsdk_reloaded_cli_child() {
    let Some(root) = child_root("ompsdk_reloaded_cli_child") else { return };
    write_ompsdk_transcript(&root.join("home"), &[ompsdk_entry("e1", "ENVOY_STATUS: complete\n\nDone.")]);
    let db = Db::open(&root.join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(&root);
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(&root, "brief.md", "SCENARIO plain");
    ompsdk_track::launch_new(&db, &launch, "/work/project", &brief, Start::Goal, None, "Reload it").unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| db.card("done:ompsdk:sid-1:e1").unwrap().is_some());
    let (card, _) = db.card("done:ompsdk:sid-1:e1").unwrap().unwrap();
    ompsdk_poll_until(&mut memo, &db, &launch, |_| {
        let state: Value = serde_json::from_str(&fs::read_to_string(root.join("ompsdk-sessions.json")).unwrap()).unwrap();
        state["sessions"][0]["loaded"] == false && state["sessions"][0]["closing"] == false
    });
    super::close(&db, &card, None, &launch).unwrap();
    assert!(!ompsdk_track::tracked(&db, "sid-1"));
    let copy = reload_ompsdk_card(&db, &card);
    ompsdk_track::open_cli(&db, &copy, "sid-1", &launch).unwrap();
    let log = fs::read_to_string(root.join("home/tmux.log")).unwrap();
    assert!(log.contains("omp --resume='"), "{log}");
    let swipe = db.card(&copy.id).unwrap().unwrap().1.unwrap();
    assert_eq!(swipe.text.as_deref(), Some("Open in CLI"));
}

#[test]
fn ompsdk_reloaded_card_dispatch_retracks_unheld_session_and_blocks_held_lease() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let bin = ompsdk_cli_bin(scratch.path());
    run_child("ompsdk_reloaded_dispatch_child", scratch.path(), Some(&scratch.path().join("home")), Some(&bin));
}

#[test]
fn ompsdk_reloaded_dispatch_child() {
    let Some(root) = child_root("ompsdk_reloaded_dispatch_child") else { return };
    let home = root.join("home");
    write_ompsdk_transcript(&home, &[ompsdk_entry("e1", "ENVOY_STATUS: complete\n\nDone.")]);
    let db = Db::open(&root.join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(&root);
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(&root, "brief.md", "SCENARIO plain");
    ompsdk_track::launch_new(&db, &launch, "/work/project", &brief, Start::Goal, None, "Reload it").unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| db.card("done:ompsdk:sid-1:e1").unwrap().is_some());
    let (card, _) = db.card("done:ompsdk:sid-1:e1").unwrap().unwrap();
    ompsdk_poll_until(&mut memo, &db, &launch, |_| {
        let state: Value = serde_json::from_str(&fs::read_to_string(root.join("ompsdk-sessions.json")).unwrap()).unwrap();
        state["sessions"][0]["loaded"] == false && state["sessions"][0]["closing"] == false
    });
    super::close(&db, &card, None, &launch).unwrap();
    let copy = reload_ompsdk_card(&db, &card);
    let next = ompsdk_brief(&root, "next.md", "SCENARIO plain");
    fs::write(home.join("lease-held"), "").unwrap();
    assert_eq!(ompsdk_track::launch_brief(&db, &copy, &launch, &next, Start::Goal, None).unwrap_err(), "session is held by another omp");
    assert_eq!(fake.count("session/resume"), 0);
    fs::remove_file(home.join("lease-held")).unwrap();
    write_ompsdk_transcript(&home, &[
        ompsdk_entry("e1", "ENVOY_STATUS: complete\n\nDone."),
        ompsdk_entry("e2", "ENVOY_STATUS: complete\n\nNext step done."),
    ]);
    assert_eq!(ompsdk_track::launch_brief(&db, &copy, &launch, &next, Start::Goal, None).unwrap(), "ompsdk:sid-1");
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| db.card("done:ompsdk:sid-1:e2").unwrap().is_some());
}

#[test]
fn lease_report_holds_only_the_session_it_names() {
    let sid = "01a20a9f-4921-77b7-aa76-719bc592d7a5";
    assert!(!ompsdk_track::held_by(
        &json!({"held": [], "unknown": []}),
        sid
    ));
    assert!(!ompsdk_track::held_by(
        &json!({"held": ["01a20a9f-46c9-77e0-bb2e-3f4e43d6bcc1"]}),
        sid
    ));
    assert!(ompsdk_track::held_by(&json!({"held": [sid]}), sid));
}

#[test]
fn form_fields_read_as_answerable_questions() {
    let schema = json!({"properties": {
        "choice": {"oneOf": [{"const": "Continue"}, {"const": "Stop"}]},
        "choice__other": {"type": "string"},
    }});
    let asked = ompsdk_track::questions(&schema);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].key, "choice");
    assert!(!asked[0].multi);
    assert_eq!(asked[0].other.as_deref(), Some("choice__other"));
    let labels: Vec<&str> = asked[0]
        .options
        .iter()
        .map(|option| option.0.as_str())
        .collect();
    assert_eq!(labels, ["Continue", "Stop"]);
}

#[test]
fn ompsdk_request_report_prompts_an_idle_session() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "brief.md", "SCENARIO plain");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Report it",
    )
    .unwrap();
    wait_until("the turn to end", || {
        matches!(
            crate::ompsdk::client(&fake.socket)
                .unwrap()
                .turn(OMPSDK_SID),
            crate::ompsdk::Turn::Ended(_)
        )
    });
    let card = Card {
        report_due: true,
        ..ompsdk_card(&db, "done:ompsdk:sid-1:e1", Kind::Info)
    };
    assert_eq!(request_report(&db, &card, &launch), Ok(()));
    wait_for(&fake, |m| {
        m["method"] == "session/prompt"
            && m["params"]["prompt"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("report-format.md"))
    });
    let (_, swipe) = db.card(&card.id).unwrap().unwrap();
    assert_eq!(swipe.unwrap().text.as_deref(), Some("Request final report"));
}

#[test]
fn ompsdk_request_report_refuses_a_session_waiting_on_an_answer() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "brief.md", "SCENARIO ask");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Ask it",
    )
    .unwrap();
    wait_until("the question to arrive", || {
        !crate::ompsdk::client(&fake.socket)
            .unwrap()
            .elicitations(OMPSDK_SID)
            .is_empty()
    });
    let card = Card {
        report_due: true,
        ..ompsdk_card(&db, "done:ompsdk:sid-1:e0", Kind::Info)
    };
    assert_eq!(
        request_report(&db, &card, &launch),
        Err("session is busy".to_owned())
    );
}

// A pool restart cuts every turn. The poll brings the session back and sends the cut prompt.

#[test]
fn ompsdk_pool_restart_revives_a_running_session() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "brief.md", "SCENARIO hold");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Hold it",
    )
    .unwrap();
    wait_for(&fake, |m| m["method"] == "session/prompt");
    let mut memo = ompsdk_track::Memo::default();
    memo.tick(&db, &launch);
    fake.restart();
    thread::sleep(Duration::from_millis(100));
    ompsdk_tick_until(&mut memo, &db, &launch, 1_000, || {
        ompsdk_tracked(scratch.path())["cuts"] == 1
    });
    let prompts = cut_prompts(&fake);
    assert_eq!(prompts.len(), 1);
    assert!(
        prompts[0].contains(&brief.display().to_string()),
        "{}",
        prompts[0]
    );
    assert_eq!(fake.count("session/resume"), 1);
    let entry = ompsdk_tracked(scratch.path());
    assert_eq!(entry["cut"], false, "{entry}");
    assert_eq!(entry["loaded"], true, "{entry}");
}

#[test]
fn ompsdk_pool_restart_parks_a_waiting_session_until_its_question_is_answered() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "brief.md", "SCENARIO ask");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Ask it",
    )
    .unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| {
        db.card("ask:ompsdk:sid-1:ask-1").unwrap().is_some()
    });
    fake.restart();
    thread::sleep(Duration::from_millis(100));
    for _ in 0..10 {
        memo.tick(&db, &launch);
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        fake.count("session/resume"),
        0,
        "a session that waits on the user was reopened"
    );
    let (card, swipe) = db.card("ask:ompsdk:sid-1:ask-1").unwrap().unwrap();
    assert!(swipe.is_none(), "the restart finished the question card");
    assert_eq!(ompsdk_tracked(scratch.path())["parked"], true);

    let answer = AnswerReq {
        option: Some(1),
        ..AnswerReq::default()
    };
    ompsdk_track::answer_ask(&db, &card, "sid-1", &answer, &launch).unwrap();
    let (_, swipe) = db.card("ask:ompsdk:sid-1:ask-1").unwrap().unwrap();
    assert_eq!(swipe.unwrap().reason.as_deref(), Some("queued for ompsdk"));
    ompsdk_tick_until(&mut memo, &db, &launch, 1_000, || {
        !cut_prompts(&fake).is_empty()
    });
    let prompt = &cut_prompts(&fake)[0];
    assert!(
        prompt.contains("\"Which colour?\" was answered with: Blue"),
        "{prompt}"
    );
    assert_eq!(fake.count("session/resume"), 1);
}

#[test]
fn ompsdk_pool_restart_puts_a_planning_session_back_in_plan_mode() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "SCENARIO-hold.md", "Plan the change");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Plan,
        None,
        "Plan it",
    )
    .unwrap();
    wait_for(&fake, |m| m["method"] == "session/prompt");
    let mut memo = ompsdk_track::Memo::default();
    memo.tick(&db, &launch);
    fake.restart();
    thread::sleep(Duration::from_millis(100));
    ompsdk_tick_until(&mut memo, &db, &launch, 1_000, || {
        !cut_prompts(&fake).is_empty()
    });
    let sent = fake.sent();
    let last = |found: &dyn Fn(&Value) -> bool| sent.iter().rposition(found).unwrap();
    let resume = last(&|m| m["method"] == "session/resume");
    let mode = last(&|m| {
        m["method"] == "session/set_config_option"
            && m["params"]["configId"] == "mode"
            && m["params"]["value"] == "plan"
    });
    let prompt = last(&|m| m["method"] == "session/prompt");
    assert!(
        resume < mode && mode < prompt,
        "resume {resume}, plan mode {mode}, prompt {prompt}"
    );
}

// Triage restarts while a question is open. The daemon keeps the session and its question. An
// answer given before the poll bound the session again waits, then goes to the replayed question.

#[test]
fn ompsdk_answer_given_before_the_poll_bound_the_session_reaches_its_question() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "brief.md", "SCENARIO ask");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Ask it",
    )
    .unwrap();
    let mut memo = ompsdk_track::Memo::default();
    ompsdk_poll_until(&mut memo, &db, &launch, |db| {
        db.card("ask:ompsdk:sid-1:ask-1").unwrap().is_some()
    });
    fake.drop_clients();
    thread::sleep(Duration::from_millis(100));
    let (card, _) = db.card("ask:ompsdk:sid-1:ask-1").unwrap().unwrap();
    let answer = AnswerReq {
        option: Some(1),
        ..AnswerReq::default()
    };
    ompsdk_track::answer_ask(&db, &card, "sid-1", &answer, &launch).unwrap();
    let (_, swipe) = db.card("ask:ompsdk:sid-1:ask-1").unwrap().unwrap();
    assert_eq!(swipe.unwrap().reason.as_deref(), Some("queued for ompsdk"));
    let accepted = || fake.find(|m| m["id"] == "ask-1" && m.get("result").is_some());
    ompsdk_tick_until(&mut memo, &db, &launch, 1_000, || accepted().is_some());
    assert_eq!(
        accepted().unwrap()["result"],
        json!({"action": "accept", "content": {"q0": "blue"}})
    );
    assert!(
        cut_prompts(&fake).is_empty(),
        "a turn that still ran got the cut prompt"
    );
}

#[test]
fn ompsdk_close_returns_at_once_and_the_poll_releases_the_session_after_a_wait() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "brief.md", "SCENARIO hold");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Hold it",
    )
    .unwrap();
    wait_for(&fake, |m| m["method"] == "session/prompt");
    let card = ompsdk_card(&db, "info:ompsdk:sid-1:e1", Kind::Info);
    fake.fail_once(
        "session/close",
        "ompsdk: restarted: session/close unanswered 600 s",
    );
    close(&db, &card, None, &launch).unwrap();
    assert_eq!(
        fake.count("session/close"),
        0,
        "the close waited on the daemon"
    );
    let (_, swipe) = db.card(&card.id).unwrap().unwrap();
    assert_eq!(swipe.unwrap().text.as_deref(), Some("Close"));

    let mut memo = ompsdk_track::Memo::default();
    let mut now = events::now_ms();
    // The second poll sends the close, which fails. The polls after it fall inside its wait.
    for _ in 0..20 {
        ompsdk_track::tick(&mut memo, &db, &launch, now);
        now += 100;
    }
    assert_eq!(
        fake.count("session/close"),
        1,
        "a failed close went out again before its wait passed"
    );
    now += 10_000;
    for _ in 0..3 {
        ompsdk_track::tick(&mut memo, &db, &launch, now);
        now += 100;
    }
    assert_eq!(fake.count("session/close"), 2);
    let state: Value = serde_json::from_str(
        &fs::read_to_string(scratch.path().join("ompsdk-sessions.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(state["sessions"], json!([]), "the entry is dropped");
}

// A restart cuts every session at once. The poll reopens them one a poll, never all together.

#[test]
fn ompsdk_poll_reopens_one_cut_session_a_poll() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let entries: Vec<Value> = ["a", "b", "c"]
        .iter()
        .map(|sid| json!({"sid": sid, "cwd": "/work/project", "loaded": true}))
        .collect();
    fs::write(
        scratch.path().join("ompsdk-sessions.json"),
        json!({"sessions": entries}).to_string(),
    )
    .unwrap();
    let mut memo = ompsdk_track::Memo::default();
    let mut now = events::now_ms();
    // The first poll learns that the daemon holds none of them.
    ompsdk_track::tick(&mut memo, &db, &launch, now);
    assert_eq!(fake.count("session/resume"), 0);
    for expected in 1..=3 {
        now += 1_000;
        ompsdk_track::tick(&mut memo, &db, &launch, now);
        assert_eq!(fake.count("session/resume"), expected);
    }
}

#[test]
fn ompsdk_launch_tries_again_after_the_pool_restarts_under_it() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let brief = ompsdk_brief(scratch.path(), "brief.md", "SCENARIO hold");
    fake.fail_once(
        "session/new",
        "ompsdk: restarted: session/new unanswered 600 s",
    );
    let pane = ompsdk_track::launch_new(
        &db,
        &ompsdk_launch(&fake),
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Hold it",
    );
    assert_eq!(pane.as_deref(), Ok("ompsdk:sid-1"));
    assert_eq!(fake.count("session/new"), 2);
}

#[test]
fn ompsdk_session_that_cannot_reopen_stops_with_a_card() {
    let _lock = ompsdk_lock();
    let scratch = Scratch::new();
    let db = Db::open(&scratch.path().join("triage.db")).unwrap();
    let fake = FakeOmpsdk::start(scratch.path());
    let launch = ompsdk_launch(&fake);
    let brief = ompsdk_brief(scratch.path(), "brief.md", "SCENARIO hold");
    ompsdk_track::launch_new(
        &db,
        &launch,
        "/work/project",
        &brief,
        Start::Goal,
        None,
        "Hold it",
    )
    .unwrap();
    wait_for(&fake, |m| m["method"] == "session/prompt");
    let mut memo = ompsdk_track::Memo::default();
    memo.tick(&db, &launch);
    fake.restart();
    thread::sleep(Duration::from_millis(100));
    fake.fail_once("session/resume", "ACP session not found: sid-1");
    ompsdk_tick_until(&mut memo, &db, &launch, 1_000, || {
        stopped_card(&db).is_some()
    });
    assert_eq!(
        fake.count("session/resume"),
        1,
        "a resume omp refused went out again"
    );
    assert!(cut_prompts(&fake).is_empty());
    assert_eq!(ompsdk_tracked(scratch.path())["parked"], true);
}

#[test]
fn ompsdk_waits_double_up_to_the_longest_with_at_most_a_quarter_added() {
    for (tries, wait) in [(1, 1_000), (2, 2_000), (4, 8_000), (40, 60_000)] {
        let waited = ompsdk_track::wait_ms((1_000, 60_000), tries);
        assert!(
            (wait..=wait + wait / 4).contains(&waited),
            "try {tries} waited {waited}"
        );
    }
}
