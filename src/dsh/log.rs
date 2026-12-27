//! dsh's session logs, read as omp transcripts. Peek and Context then show a dsh session with the
//! readers they use for an omp one.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Whether `path` names a dsh session log. dsh compresses each log unless its profile says not to.
pub fn is_log(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("session.v") && (name.ends_with(".jsonl.zstd") || name.ends_with(".jsonl")))
}

/// The log of session `sid`. dsh keeps one directory per session under a directory per cwd.
pub fn log_of(sid: &str) -> Option<PathBuf> {
    let home = std::env::var_os("DSH_HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
    let home = home.or_else(|| Some(Path::new(&std::env::var_os("HOME")?).join(".dsh")))?;
    log_in(&home.join("sessions"), sid)
}

fn log_in(sessions: &Path, sid: &str) -> Option<PathBuf> {
    // A client names the session, and a path in that name would leave the directory.
    if sid.is_empty() || !sid.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_')) {
        return None;
    }
    fs::read_dir(sessions).ok()?.flatten().find_map(|project| {
        fs::read_dir(project.path().join(sid)).ok()?.flatten().map(|file| file.path()).find(|path| is_log(path))
    })
}

/// A log's text. dsh appends to a running session's log, and its last frame may still be open.
/// What was read before that frame counts.
pub fn text(path: &Path) -> io::Result<Vec<u8>> {
    if path.extension().is_none_or(|kind| kind != "zstd") {
        return fs::read(path);
    }
    let output = Command::new("zstd").arg("-dcq").arg(path).stdin(Stdio::null()).stderr(Stdio::null()).output()?;
    if output.stdout.is_empty() && !output.status.success() {
        return Err(io::Error::other("zstd could not read the session log"));
    }
    Ok(output.stdout)
}

/// The logs of the subagents that the session in `log` started, with their labels.
pub fn subagents(log: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let Some(sessions) = log.ancestors().nth(3) else {
        return Ok(Vec::new());
    };
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for entry in text(log)?.split(|byte| *byte == b'\n').filter_map(|line| serde_json::from_slice::<Value>(line).ok()) {
        if entry["type"] != "subagent/catalog" {
            continue;
        }
        let Some(path) = entry["data"]["childId"].as_str().and_then(|child| log_in(sessions, child)) else {
            continue;
        };
        if !found.iter().any(|(_, known)| *known == path) {
            let label = entry["data"]["label"].as_str().filter(|label| !label.is_empty());
            found.push((format!("{} {}", found.len() + 1, label.unwrap_or("subagent")), path));
        }
    }
    Ok(found)
}

/// Turns a log's events into omp transcript entries, one event at a time and in order. A tool
/// result names its call only by id, and a failed turn names no model, so earlier events supply both.
#[derive(Default)]
pub struct Reader {
    tools: HashMap<String, String>,
    model: (Value, Value),
    step_began: i64,
}

impl Reader {
    /// The omp entry `event` stands for, or None for an event omp has no entry for.
    pub fn entry(&mut self, event: &Value) -> Option<Value> {
        let data = &event["data"];
        let at = event["time"].as_i64().unwrap_or_default();
        let mut message = match event["type"].as_str()? {
            "step/start" => {
                self.step_began = at;
                return None;
            }
            "user/message" => match data["source"]["kind"].as_str() {
                Some("user" | "triage-final-report") => json!({"role": "user", "content": data["content"]}),
                Some("compact-checkpoint") => {
                    let summary = texts(&data["content"]);
                    return Some(json!({"type": "compaction", "shortSummary": summary, "summary": summary}));
                }
                // dsh also adds messages of its own, such as the time and the skill list.
                _ => return None,
            },
            "command/run" => {
                let command = format!("/{} {}", data["name"].as_str()?, data["args"].as_str().unwrap_or_default());
                json!({"role": "user", "content": [{"type": "text", "text": command}]})
            }
            "assistant/message" => {
                let source = &data["message"]["source"];
                self.model = (source["provider"].clone(), source["model"].clone());
                let blocks = data["message"]["content"].as_array().into_iter().flatten();
                let content: Vec<Value> = blocks.filter_map(|block| self.block(block)).collect();
                let usage = &data["usage"];
                json!({
                    "role": "assistant",
                    "content": content,
                    "provider": self.model.0,
                    "model": self.model.1,
                    "completedAt": at,
                    "duration": if self.step_began > 0 { at - self.step_began } else { 0 },
                    "usage": {
                        "input": usage["inputTokens"],
                        "output": usage["outputTokens"],
                        "cacheRead": usage["cacheReadTokens"],
                        "cacheWrite": usage["cacheWriteTokens"],
                    },
                })
            }
            "tool/result" => {
                let result = &data["message"];
                let id = result["toolCallId"].as_str().unwrap_or_default();
                json!({
                    "role": "toolResult",
                    "toolCallId": id,
                    "toolName": self.tools.get(id),
                    "isError": result["isError"],
                    "content": result["content"],
                })
            }
            "turn/end" => {
                let reason = &data["reason"];
                let kind = reason["kind"].as_str()?;
                if kind == "completed" {
                    return None;
                }
                let error = reason["error"]["message"].as_str();
                json!({
                    "role": "assistant",
                    "content": [],
                    "provider": self.model.0,
                    "model": self.model.1,
                    "stopReason": if kind == "error" { "error" } else { "aborted" },
                    "errorMessage": error.map_or_else(|| format!("The turn ended early ({kind})."), str::to_owned),
                })
            }
            _ => return None,
        };
        message["timestamp"] = json!(at);
        Some(json!({"type": "message", "message": message}))
    }

    fn block(&mut self, block: &Value) -> Option<Value> {
        match block["type"].as_str()? {
            "text" => Some(block.clone()),
            "tool-call" => {
                let name = block["name"].as_str().unwrap_or_default();
                let id = block["id"].as_str().unwrap_or_default();
                self.tools.insert(id.to_owned(), name.to_owned());
                // dsh keeps the arguments as the JSON text the model wrote.
                let written = block["arguments"].as_str().unwrap_or_default();
                let arguments = serde_json::from_str(written).unwrap_or_else(|_| json!(written));
                Some(json!({"type": "toolCall", "id": id, "name": name, "arguments": arguments}))
            }
            _ => None,
        }
    }
}

fn texts(content: &Value) -> String {
    let blocks = content.as_array().into_iter().flatten();
    blocks.filter_map(|block| block["text"].as_str()).collect::<Vec<_>>().join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_reads_as_the_omp_messages_it_stands_for() {
        let mut reader = Reader::default();
        let mut read = |kind: &str, at: i64, data: Value| reader.entry(&json!({"type": kind, "time": at, "data": data}));
        let said = |text: &str| json!([{"type": "text", "text": text}]);

        let asked = read("user/message", 1_000, json!({"source": {"kind": "user"}, "content": said("Fix it.")})).unwrap();
        assert_eq!(asked["message"]["role"], "user");
        assert_eq!(asked["message"]["timestamp"], 1_000);
        assert!(read("user/message", 1_001, json!({"source": {"kind": "time-context"}, "content": said("Noon.")})).is_none());

        assert!(read("step/start", 2_000, json!({})).is_none());
        let reply = read("assistant/message", 5_000, json!({
            "message": {
                "source": {"provider": "magpie", "model": "group/deepseek-v4.1-flash"},
                "content": [
                    {"type": "reasoning", "text": "thinking"},
                    {"type": "text", "text": "Reading."},
                    {"type": "tool-call", "id": "c1", "name": "read", "arguments": "{\"path\":\"a.rs\"}"},
                ],
            },
            "usage": {"inputTokens": 10, "outputTokens": 20, "cacheReadTokens": 300},
        })).unwrap()["message"].clone();
        assert_eq!(reply["content"][0]["text"], "Reading.");
        assert_eq!(reply["content"][1]["arguments"]["path"], "a.rs");
        assert_eq!(reply["duration"], 3_000);
        assert_eq!(reply["usage"]["cacheRead"], 300);

        let result = read("tool/result", 6_000, json!({"message": {"toolCallId": "c1", "isError": true, "content": said("no such file")}}));
        let result = result.unwrap()["message"].clone();
        assert_eq!((&result["toolName"], &result["isError"]), (&json!("read"), &json!(true)));

        assert!(read("turn/end", 7_000, json!({"reason": {"kind": "completed"}})).is_none());
        let failed = read("turn/end", 8_000, json!({"reason": {"kind": "error", "error": {"message": "no route"}}})).unwrap();
        assert_eq!(failed["message"]["errorMessage"], "no route");
        assert_eq!(failed["message"]["model"], "group/deepseek-v4.1-flash");
    }

    #[test]
    fn peek_shows_the_end_of_a_compressed_log() {
        let root = std::env::temp_dir().join(format!("triage-dsh-log-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let said = |kind: &str, data: Value| json!({"type": kind, "time": 1_000, "data": data}).to_string();
        let plain = root.join("session.v4.jsonl");
        let rows = [
            said("user/message", json!({"source": {"kind": "user"}, "content": [{"type": "text", "text": "Fix the gate."}]})),
            said("assistant/message", json!({"message": {"content": [
                {"type": "reasoning", "text": "hidden thought"},
                {"type": "text", "text": "The gate is fixed."},
            ]}})),
        ];
        fs::write(&plain, rows.join("\n")).unwrap();
        assert!(Command::new("zstd").args(["-q", "--rm"]).arg(&plain).arg("-o").arg(root.join("session.v4.jsonl.zstd")).status().unwrap().success());
        let screen = crate::omp::session_screen(&root.join("session.v4.jsonl.zstd")).unwrap();
        assert!(screen.contains("Fix the gate.") && screen.contains("The gate is fixed."), "{screen}");
        assert!(!screen.contains("hidden thought"), "{screen}");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_session_name_cannot_leave_the_sessions_directory() {
        let root = std::env::temp_dir().join(format!("triage-dsh-log-{}", uuid::Uuid::new_v4()));
        let sessions = root.join("sessions");
        for dir in [sessions.join("--work--/sid-1"), root.join("sid-2")] {
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("session.v4.jsonl"), "{}\n").unwrap();
        }
        assert_eq!(log_in(&sessions, "sid-1"), Some(sessions.join("--work--/sid-1/session.v4.jsonl")));
        assert_eq!(log_in(&sessions, "../../sid-2"), None);
        assert_eq!(log_in(&sessions, ""), None);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn subagents_are_the_logs_the_parent_catalogs() {
        let root = std::env::temp_dir().join(format!("triage-dsh-log-{}", uuid::Uuid::new_v4()));
        let project = root.join("sessions/--work--");
        for sid in ["parent", "child"] {
            fs::create_dir_all(project.join(sid)).unwrap();
        }
        fs::write(project.join("child/session.v4.jsonl"), "{}\n").unwrap();
        let row = |child: &str| json!({"type": "subagent/catalog", "data": {"childId": child, "label": "Look around"}}).to_string();
        let log = project.join("parent/session.v4.jsonl");
        fs::write(&log, [row("child"), row("child"), row("gone")].join("\n")).unwrap();
        assert_eq!(subagents(&log).unwrap(), [("1 Look around".to_owned(), project.join("child/session.v4.jsonl"))]);
        fs::remove_dir_all(&root).unwrap();
    }
}
