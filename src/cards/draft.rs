//! One private Plan into session. No inbox state, retries or transcript resumes.

use super::{Launch, Start, launch_flags, omp_execution_model, ompsdk_track};
use crate::{
    omp,
    ompsdk::{self, Client, Turn},
};
use serde::Serialize;
use serde_json::Value;
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{fs::DirBuilderExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use uuid::Uuid;

const GUARD: &[u8] = include_bytes!("../draft_guard.js");
const POLICY: &str = "draft pool requires omp acp --tools write --no-extensions --trusted-extension <absolute draft_guard.js> --no-skills --no-context-files --no-rules --no-title";
const BEFORE_GUARD: &[&str] = &["--tools", "write", "--no-extensions", "--trusted-extension"];
const AFTER_GUARD: &[&str] = &[
    "--no-skills",
    "--no-context-files",
    "--no-rules",
    "--no-title",
];
const INSTRUCTIONS: &str = "Produce a draft only. Write the plan to local://PLAN.md, then submit its title with the propose tool. Include the brief's constraints and requested output format in your plan. After approval, the executor must return only the requested draft text. Do not perform the actions described in the brief.\n\nBrief:\n";
const LIMIT: Duration = Duration::from_secs(600);

#[derive(clap::Args)]
pub(crate) struct Args {
    /// Planner model or configured role.
    #[arg(long, default_value = "@plan")]
    model: String,
    #[arg(long, default_value = "xhigh")]
    thinking: String,
    /// Model or role that writes the draft after plan approval.
    #[arg(long, default_value = "@execution")]
    executor: String,
}

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("triage-draft-{}", Uuid::new_v4()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|_| "cannot create private draft directory")?;
        Ok(Self(path))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn socket() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })))
        .join("triage-draft/sock")
}

pub(crate) fn run(args: Args) -> Result<(), String> {
    let flags = launch_flags(Some(&args.model), Some(&args.thinking))?;
    let executor = omp_execution_model(Some(&args.executor), None)?;
    let mut prompt = String::from(INSTRUCTIONS);
    let limit = 8 * 1024 * 1024;
    let size = io::stdin()
        .take(limit + 1)
        .read_to_string(&mut prompt)
        .map_err(|_| "invalid draft brief")?;
    if size as u64 > limit || prompt[INSTRUCTIONS.len()..].trim().is_empty() {
        return Err("invalid draft brief".into());
    }
    let workspace = Workspace::new()?;
    let stream = match UnixStream::connect(socket()) {
        Ok(stream) => Some(stream),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            None
        }
        Err(_) => return Err("cannot connect to draft pool".into()),
    };
    let result = match stream.map(|stream| daemon(stream, args, &executor, &workspace.0, &prompt)) {
        Some(Ok(Some(result))) => result,
        Some(Err(error)) => return Err(error),
        // The socket is absent, or the daemon failed to start ACP before receiving a prompt.
        None | Some(Ok(None)) => print_mode(&workspace.0, &flags, &executor, &prompt)?,
    };
    if result.usage.calls > 0 {
        eprintln!(
            "TRIAGE-DRAFT-USAGE {}",
            serde_json::to_string(&result.usage).map_err(|_| "invalid usage")?
        );
    }
    let text = result.text.ok_or_else(|| {
        result
            .failure
            .unwrap_or_else(|| "no completed executor draft".into())
    })?;
    io::stdout()
        .lock()
        .write_all(text.as_bytes())
        .map_err(|_| "cannot write draft".into())
}

fn daemon(
    stream: UnixStream,
    args: Args,
    executor: &str,
    cwd: &Path,
    prompt: &str,
) -> Result<Option<Outcome>, String> {
    let client = match Client::draft(stream) {
        Ok(client) => client,
        Err(error) if child_unavailable(&error) => return Ok(None),
        Err(_) => return Err("could not initialize draft pool".into()),
    };
    let sid = match client.new_session(cwd.to_str().ok_or("invalid draft directory")?) {
        Ok(sid) => sid,
        Err(error) if child_unavailable(&error) => return Ok(None),
        Err(_) => return Err("could not start draft session".into()),
    };
    if Uuid::parse_str(&sid).is_err() {
        return Err("invalid draft session id".into());
    }
    let run = (|| {
        verify_child(client.draft_child(&sid)?)?;
        let start = Start::PlanInto(Some(executor), None);
        let launch = Launch {
            model: Some(args.model),
            thinking: Some(args.thinking),
            ..Launch::default()
        };
        let expected = ompsdk::resolve_model(executor, None, &client.options(&sid))
            .map_err(|_| "unknown draft executor")?
            .model;
        ompsdk_track::begin(&client, &sid, &launch, start, prompt, None)?;
        let waited = wait_for_executor(&client, &sid, executor);
        Ok::<_, String>((expected, waited))
    })();
    let closed = client.close(&sid).is_ok();
    // EOF closes the attached session if the close call failed, before its transcript is read.
    drop(client);
    let Some(path) = ompsdk_track::transcript_of(&sid) else {
        return run.and(Err("draft transcript unavailable".into()));
    };
    let outcome = run.and_then(|(expected, waited)| {
        let mut outcome = read_outcome(&path, &expected, waited.is_ok() && closed)?;
        outcome.failure = waited.err();
        Ok(outcome)
    });
    let _ = fs::remove_dir_all(path.with_extension(""));
    fs::remove_file(&path).map_err(|_| "cannot remove draft transcript")?;
    let _ = path.parent().map(fs::remove_dir);
    outcome.map(Some)
}

fn child_unavailable(error: &str) -> bool {
    error.starts_with("ompsdk: cannot start omp acp")
        || error.starts_with("ompsdk: omp acp failed to start")
        || error.starts_with("ompsdk: omp acp exited")
}

fn wait_for_executor(client: &Client, sid: &str, executor: &str) -> Result<(), String> {
    let deadline = Instant::now() + LIMIT;
    let mut approved = false;
    while client.connected() && Instant::now() < deadline {
        let open = client.elicitations(sid);
        if let Some(review) = open.first() {
            if approved || open.len() != 1 || !ompsdk_track::is_plan_review(&review.schema) {
                return Err("unexpected draft question".into());
            }
            ompsdk_track::approve(client, sid, review, Some(executor), None)?;
            approved = true;
        }
        if let Turn::Ended(reason) = client.turn(sid) {
            return match (approved, reason.as_str()) {
                (true, "end_turn") => Ok(()),
                (false, "end_turn") => Err("draft ended before plan approval".into()),
                _ => Err(format!("draft stopped: {reason}")),
            };
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err("draft interrupted".into())
}

// The daemon reads pools.toml only at startup. Inspect the child that owns this session.
fn verify_child(pid: u64) -> Result<(), String> {
    let cmd = fs::read(format!("/proc/{pid}/cmdline")).map_err(|_| POLICY)?;
    let argv = std::str::from_utf8(&cmd)
        .map_err(|_| POLICY)?
        .trim_end_matches('\0')
        .split('\0')
        .collect::<Vec<_>>();
    let guard = guard_path(&argv).ok_or(POLICY)?;
    if !Path::new(guard).is_absolute() || fs::read(guard).map_err(|_| POLICY)? != GUARD {
        return Err(POLICY.into());
    }
    Ok(())
}

fn guard_path<'a>(argv: &[&'a str]) -> Option<&'a str> {
    let (program, args) = argv.split_first()?;
    if Path::new(program).file_name()? != "omp" {
        return None;
    }
    let args = args.strip_prefix(&["acp"])?.strip_prefix(BEFORE_GUARD)?;
    let (guard, args) = args.split_first()?;
    (args == AFTER_GUARD).then_some(guard)
}

fn print_mode(cwd: &Path, flags: &str, executor: &str, prompt: &str) -> Result<Outcome, String> {
    let guard = cwd.join("draft_guard.js");
    fs::write(&guard, GUARD).map_err(|_| "cannot install draft guard")?;
    let sid = Uuid::new_v4().to_string();
    let mut command = Command::new("omp");
    command
        .current_dir(cwd)
        .args(BEFORE_GUARD)
        .arg(&guard)
        .args(AFTER_GUARD)
        .args(flags.split_ascii_whitespace())
        .arg("--plan-yolo")
        .arg(format!("--plan-yolo-into={executor}"))
        .arg("--print")
        .arg("--session-id")
        .arg(&sid)
        .arg("--session-dir")
        .arg(cwd)
        .arg("--max-time")
        .arg(LIMIT.as_secs().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let parent = std::process::id();
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() as u32 != parent {
                    return Err(io::Error::from(io::ErrorKind::Interrupted));
                }
                Ok(())
            });
        }
    }
    let expected = executor_id(executor)?;
    let mut child = command.spawn().map_err(|_| "restricted omp unavailable")?;
    let written = child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(prompt.as_bytes())
        .is_ok();
    let finished = child.wait().is_ok_and(|s| s.success());
    let suffix = format!("_{sid}.jsonl");
    let path = fs::read_dir(cwd)
        .map_err(|_| "draft transcript unavailable")?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.ends_with(&suffix))
        })
        .ok_or("draft transcript unavailable")?;
    read_outcome(&path, &expected, written && finished)
}

fn executor_id(selector: &str) -> Result<String, String> {
    let (base, _) = ompsdk::split_level(selector);
    match base.strip_prefix('@') {
        Some(role) => Ok(ompsdk::split_level(&ompsdk::role_selector(role)?)
            .0
            .to_owned()),
        None if base.contains('/') => Ok(base.to_owned()),
        None => Err("draft executor must be a model role or provider/model".into()),
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    calls: u64,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    cost: f64,
}

#[derive(Default)]
struct Outcome {
    text: Option<String>,
    usage: Usage,
    failure: Option<String>,
}

fn read_outcome(path: &Path, executor: &str, clean: bool) -> Result<Outcome, String> {
    let file = fs::File::open(path).map_err(|_| "cannot read draft transcript")?;
    outcome(BufReader::new(file), executor, clean).map_err(|_| "invalid draft transcript".into())
}

fn outcome(reader: impl BufRead, executor: &str, clean: bool) -> io::Result<Outcome> {
    let mut result = Outcome::default();
    let mut handed_off = false;
    for line in reader.lines() {
        let entry: Value = serde_json::from_str(&line?)?;
        if entry["type"] != "message" {
            continue;
        }
        let msg = &entry["message"];
        if msg["role"] == "toolResult" && msg["isError"] != true && has_plan(&msg["details"]) {
            handed_off = true;
        }
        if msg["role"] != "assistant" {
            continue;
        }
        let u = &msg["usage"];
        result.usage.calls += 1;
        result.usage.input += u["input"].as_u64().unwrap_or_default();
        result.usage.output += u["output"].as_u64().unwrap_or_default();
        result.usage.cache_read += u["cacheRead"].as_u64().unwrap_or_default();
        result.usage.cache_write += u["cacheWrite"].as_u64().unwrap_or_default();
        result.usage.cost += u["cost"]["total"].as_f64().unwrap_or_default();
        result.text = None;
        if clean
            && handed_off
            && msg["stopReason"] == "stop"
            && executor
                .split_once('/')
                .is_some_and(|(p, m)| msg["provider"] == p && msg["model"] == m)
        {
            result.text = omp::text_blocks(msg).filter(|s| !s.trim().is_empty());
        }
    }
    Ok(result)
}

fn has_plan(value: &Value) -> bool {
    match value {
        Value::Object(m) => {
            (value["planFilePath"] == "local://PLAN.md" && value["planExists"] == true)
                || m.values().any(has_plan)
        }
        Value::Array(a) => a.iter().any(has_plan),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reply(model: &str, stop: &str, text: &str) -> Value {
        json!({"type":"message", "message":{"role":"assistant", "provider":"vendor", "model":model,
            "stopReason":stop, "content":[{"type":"text","text":text}],
            "usage":{"input":5,"output":7,"cacheRead":2,"cacheWrite":1,"cost":{"total":0.03125}}}})
    }

    fn approved() -> Value {
        json!({"type":"message","message":{"role":"toolResult","isError":false,"toolName":"propose",
            "details":{"planExists":true,"planFilePath":"local://PLAN.md"}}})
    }

    fn read(rows: &[Value], clean: bool) -> Outcome {
        let data = rows
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        outcome(data.as_bytes(), "vendor/executor", clean).unwrap()
    }

    #[test]
    fn returns_only_executor_text_but_counts_both_models() {
        let rows = [
            reply("planner", "toolUse", "notes"),
            approved(),
            reply("executor", "stop", "draft"),
        ];
        let run = read(&rows, true);
        assert_eq!(run.text.as_deref(), Some("draft"));
        let u = run.usage;
        assert_eq!(
            (
                u.calls,
                u.input,
                u.output,
                u.cache_read,
                u.cache_write,
                u.cost
            ),
            (2, 10, 14, 4, 2, 0.0625)
        );
        let failed = read(&rows, false);
        assert!(failed.text.is_none());
        assert_eq!(failed.usage.input, 10);
    }

    #[test]
    fn approval_must_precede_a_clean_executor_stop() {
        let draft = reply("executor", "stop", "draft");
        let mut refused = approved();
        refused["message"]["isError"] = json!(true);
        for rows in [
            vec![draft.clone()],
            vec![draft.clone(), approved()],
            vec![refused, draft.clone()],
            vec![approved(), reply("planner", "stop", "plan")],
            vec![approved(), draft, reply("executor", "error", "partial")],
        ] {
            assert!(read(&rows, true).text.is_none());
        }
    }

    #[test]
    fn refuses_a_child_with_optional_guard_or_broader_tools() {
        let mut argv = vec![
            "/bin/omp",
            "acp",
            "--tools",
            "write",
            "--no-extensions",
            "--trusted-extension",
            "/guard.js",
            "--no-skills",
            "--no-context-files",
            "--no-rules",
            "--no-title",
        ];
        assert_eq!(guard_path(&argv), Some("/guard.js"));
        argv[5] = "-e";
        assert_eq!(guard_path(&argv), None);
        argv[5] = "--trusted-extension";
        argv.extend_from_slice(&["--tools", "bash"]);
        assert_eq!(guard_path(&argv), None);
    }
}
