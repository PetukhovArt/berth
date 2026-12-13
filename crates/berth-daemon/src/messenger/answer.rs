use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use berth_core::acp::AcpItem;
use berth_core::{Agent, AgentKind, Backend};
use serde_json::Value;

use crate::agent;
use crate::registry::Daemon;

const TAIL_BYTES: u64 = 512 * 1024;
const SUMMARY_CHARS: usize = 700;
const CODE_NOTE: &str = "(code on screen)";
const ANSWER_POLL: Duration = Duration::from_millis(300);
const ANSWER_WAIT: Duration = Duration::from_secs(10);

impl Daemon {
    pub(crate) fn last_answer(&self, agent: &Agent) -> Option<String> {
        let text = if agent.backend == Backend::Chat {
            self.acp_transcript(&agent.id, 0)
                .ok()?
                .into_iter()
                .rev()
                .find_map(|at| match at.item {
                    AcpItem::Assistant { text } => Some(text),
                    _ => None,
                })
        } else {
            let last_answer = agent::history(agent.kind)?.last_answer?;
            last_answer(self, agent)
        }?;
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }

    pub(crate) fn terminal_role_answer(&self, agent: &Agent, prompt: &str) -> Option<String> {
        let session = agent.session_id.as_deref()?;
        let path = match agent.kind {
            AgentKind::Claude => self.claude_transcript(agent)?,
            AgentKind::Codex => codex_transcript(session)?,
            AgentKind::Antigravity => {
                let hint = self.transcript_path(&agent.id);
                crate::agent::antigravity::session::transcript(hint.as_deref(), session)?
            }
            _ => return None,
        };
        terminal_answer_after(&tail(&path)?, agent.kind, prompt)
    }

    /// The answer of the turn that just ended: Claude appends it to the transcript after its Stop
    /// hook, so the transcript is re-read until it lands rather than taking the previous one.
    pub(crate) async fn turn_answer(&self, agent: &Agent) -> Option<String> {
        let deadline = Instant::now() + ANSWER_WAIT;
        loop {
            let answer = self.last_answer(agent);
            if answer.is_some() || Instant::now() >= deadline {
                return answer;
            }
            tokio::time::sleep(ANSWER_POLL).await;
        }
    }

    fn claude_transcript(&self, agent: &Agent) -> Option<PathBuf> {
        if let Some(path) = self.transcript_path(&agent.id) {
            return Some(path);
        }
        let session = agent.session_id.as_deref()?;
        let cwd = self.store.get_worktree(&agent.worktree_id).ok()??.path;
        crate::orphans::transcript_path(&cwd, session)
            .or_else(|| crate::orphans::find_transcript(session))
    }
}

pub(crate) fn claude(daemon: &Daemon, agent: &Agent) -> Option<String> {
    claude_answer(&tail(&daemon.claude_transcript(agent)?)?)
}

pub(crate) fn codex(_daemon: &Daemon, agent: &Agent) -> Option<String> {
    codex_answer(&tail(&codex_transcript(agent.session_id.as_deref()?)?)?)
}

pub(crate) fn tail(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    Some(match (start > 0, text.find('\n')) {
        (true, Some(cut)) => text[cut + 1..].to_owned(),
        _ => text,
    })
}

pub(crate) fn joined_text(blocks: &Value) -> String {
    match blocks {
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .filter(|block| matches!(block["type"].as_str(), Some("text" | "output_text") | None))
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn claude_prompt(line: &Value) -> bool {
    line["type"].as_str() == Some("user")
        && line["isMeta"].as_bool() != Some(true)
        && match &line["message"]["content"] {
            Value::String(_) => true,
            Value::Array(blocks) => blocks.iter().any(|b| b["type"].as_str() == Some("text")),
            _ => false,
        }
}

/// The last assistant text after the latest prompt; none while the turn has not written one yet.
fn claude_answer(lines: &str) -> Option<String> {
    lines
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["isSidechain"].as_bool() != Some(true))
        .take_while(|line| !claude_prompt(line))
        .filter(|line| line["type"].as_str() == Some("assistant"))
        .map(|line| joined_text(&line["message"]["content"]))
        .find(|text| !text.trim().is_empty())
}

fn codex_answer(lines: &str) -> Option<String> {
    lines
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| {
            line["type"].as_str() == Some("response_item")
                && line["payload"]["type"].as_str() == Some("message")
                && line["payload"]["role"].as_str() == Some("assistant")
        })
        .map(|line| joined_text(&line["payload"]["content"]))
        .find(|text| !text.trim().is_empty())
}

fn terminal_answer_after(lines: &str, kind: AgentKind, prompt: &str) -> Option<String> {
    let mut latest = None;
    for line in lines
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        let (is_prompt, reply, mut text) = match kind {
            AgentKind::Claude if line["isSidechain"].as_bool() != Some(true) => (
                claude_prompt(&line),
                line["type"].as_str() == Some("assistant"),
                joined_text(&line["message"]["content"]),
            ),
            AgentKind::Codex
                if line["type"] == "response_item" && line["payload"]["type"] == "message" =>
            {
                let content = &line["payload"]["content"];
                let text = if let Some(items) = content.as_array() {
                    items
                        .iter()
                        .filter(|item| {
                            item["type"] == "input_text" || item["type"] == "output_text"
                        })
                        .filter_map(|item| item["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    joined_text(content)
                };
                (
                    line["payload"]["role"] == "user",
                    line["payload"]["role"] == "assistant",
                    text,
                )
            }
            AgentKind::Antigravity => (
                line["type"] == "USER_INPUT",
                line["type"] == "PLANNER_RESPONSE" && line["status"] == "DONE",
                line["content"].as_str().unwrap_or_default().into(),
            ),
            _ => continue,
        };
        if is_prompt {
            if kind == AgentKind::Antigravity {
                if let Some(inner) = text
                    .trim()
                    .strip_prefix("<USER_REQUEST>")
                    .and_then(|s| s.strip_suffix("</USER_REQUEST>"))
                {
                    text = inner.to_owned();
                }
            }
            return (text.trim() == prompt.trim()).then_some(latest).flatten();
        }
        if reply && latest.is_none() && !text.trim().is_empty() {
            latest = Some(text);
        }
    }
    None
}

fn newest_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    dirs.reverse();
    dirs
}

pub(crate) fn codex_transcript(session_id: &str) -> Option<PathBuf> {
    if session_id.is_empty() || session_id.contains(['/', '\\', ':']) {
        return None;
    }
    let suffix = format!("{session_id}.jsonl");
    let root = crate::hooks::installer::codex_home().join("sessions");
    for year in newest_dirs(&root) {
        for month in newest_dirs(&year) {
            for day in newest_dirs(&month) {
                let found = std::fs::read_dir(&day)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path())
                    .find(|path| {
                        path.file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.ends_with(&suffix))
                    });
                if found.is_some() {
                    return found;
                }
            }
        }
    }
    None
}

fn without_code_blocks(text: &str) -> String {
    let mut out = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            if !fenced {
                out.push(CODE_NOTE.to_owned());
            }
            fenced = !fenced;
            continue;
        }
        if !fenced {
            out.push(line.to_owned());
        }
    }
    out.join("\n")
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let head: String = text.chars().take(max).collect();
    let sentence = head
        .rfind(['.', '!', '?', '\n'])
        .filter(|end| *end > head.len() / 2)
        .map(|end| end + 1);
    let word = head.rfind(char::is_whitespace);
    let end = sentence.or(word).unwrap_or(head.len());
    format!("{}…", head[..end].trim_end())
}

pub(crate) fn summary(answer: &str) -> String {
    let text = without_code_blocks(answer);
    let mut lines: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() && lines.last().is_some_and(|last| last.trim().is_empty()) {
            continue;
        }
        lines.push(line);
    }
    cut(lines.join("\n").trim(), SUMMARY_CHARS)
}

#[cfg(test)]
mod tests {
    use super::{claude_answer, terminal_answer_after, AgentKind};

    #[test]
    fn a_claude_turn_with_no_answer_yet_does_not_give_the_previous_one() {
        let old = [
            r#"{"type":"user","message":{"content":"first"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Old answer."}]}}"#,
            r#"{"type":"user","message":{"content":"second"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash"}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"ok"}]}}"#,
        ]
        .join("\n");
        assert_eq!(claude_answer(&old), None);
        let new = old
            + "\n"
            + r#"{"type":"assistant","message":{"content":[{"type":"text","text":"New answer."}]}}"#;
        assert_eq!(claude_answer(&new).as_deref(), Some("New answer."));
    }

    #[test]
    fn terminal_report_uses_the_matching_attempt_not_an_adjacent_turn() {
        let fixtures = [
            (
                AgentKind::Claude,
                [
                    r#"{"type":"user","message":{"content":"attempt-1"}}"#,
                    r#"{"type":"assistant","message":{"content":"result-1"}}"#,
                    r#"{"type":"user","message":{"content":"attempt-2"}}"#,
                ],
            ),
            (
                AgentKind::Codex,
                [
                    r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"attempt-1"}]}}"#,
                    r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"result-1"}]}}"#,
                    r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"attempt-2"}]}}"#,
                ],
            ),
            (
                AgentKind::Antigravity,
                [
                    r#"{"type":"USER_INPUT","content":"<USER_REQUEST>\nattempt-1\n</USER_REQUEST>"}"#,
                    r#"{"type":"PLANNER_RESPONSE","status":"DONE","content":"result-1"}"#,
                    r#"{"type":"USER_INPUT","content":"<USER_REQUEST>\nattempt-2\n</USER_REQUEST>"}"#,
                ],
            ),
        ];
        for (kind, lines) in fixtures {
            assert_eq!(
                terminal_answer_after(&lines[..2].join("\n"), kind, "attempt-1").as_deref(),
                Some("result-1")
            );
            assert!(terminal_answer_after(&lines.join("\n"), kind, "attempt-1").is_none());
            assert!(terminal_answer_after(&lines.join("\n"), kind, "attempt-2").is_none());
        }
    }
}
