use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::message::Harness;
use super::reader::{read_tail, records};
use super::text::{
    antigravity_user_text, content_text, grok_user_text, owned, prompt_of, shown_user_text,
    single_line, valid_id,
};

const HEAD_LINES: usize = 50;
const HEAD_BYTES: u64 = 512 * 1024;
const TAIL_BYTES: u64 = 64 * 1024;
const TITLE_CHARS: usize = 120;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Last {
    #[default]
    Unknown,
    Running,
    Finished,
}

#[derive(Clone, Debug, Default)]
pub struct Head {
    id: Option<String>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub custom: Option<String>,
    pub ai: Option<String>,
    pub summary: Option<String>,
    pub prompt: Option<String>,
    pub automated: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Tail {
    pub last: Last,
    pub custom: Option<String>,
    pub ai: Option<String>,
    pub branch: Option<String>,
    pub messages: Option<u32>,
    pub counted: u32,
}

fn claude_head(head: &mut Head, line: &Value) {
    let kind = line["type"].as_str().unwrap_or_default();
    match kind {
        "custom-title" => head.custom = owned(&line["customTitle"]).or(head.custom.take()),
        "ai-title" => head.ai = owned(&line["aiTitle"]).or(head.ai.take()),
        "summary" => head.summary = head.summary.take().or_else(|| owned(&line["summary"])),
        _ => {}
    }
    head.id = head.id.take().or_else(|| owned(&line["sessionId"]));
    head.cwd = head.cwd.take().or_else(|| owned(&line["cwd"]));
    head.branch = head.branch.take().or_else(|| owned(&line["gitBranch"]));
    if line["entrypoint"]
        .as_str()
        .is_some_and(|entry| entry.starts_with("sdk"))
    {
        head.automated = true;
    }
    if kind == "user" && head.prompt.is_none() && line["isMeta"].as_bool() != Some(true) {
        head.prompt = content_text(&line["message"]["content"]).and_then(|text| prompt_of(&text));
    }
}

pub fn renamed_title(harness: Harness, line: &Value) -> Option<String> {
    match harness {
        Harness::Claude if line["type"].as_str() == Some("custom-title") => {
            owned(&line["customTitle"])
        }
        Harness::Codex
            if line["type"].as_str() == Some("event_msg")
                && line["payload"]["type"].as_str() == Some("thread_name_updated") =>
        {
            owned(&line["payload"]["thread_name"])
        }
        _ => None,
    }
}

pub fn title_line(title: &str) -> String {
    single_line(title, TITLE_CHARS)
}

fn claude_tail(tail: &mut Tail, line: &Value) {
    if let Some(branch) = owned(&line["gitBranch"]) {
        tail.branch = Some(branch);
    }
    if let Some(title) = renamed_title(Harness::Claude, line) {
        tail.custom = Some(title);
    }
    match line["type"].as_str().unwrap_or_default() {
        "ai-title" => tail.ai = owned(&line["aiTitle"]).or(tail.ai.take()),
        "system" => match line["subtype"].as_str() {
            Some("turn_duration") => {
                tail.last = Last::Finished;
                if let Some(count) = line["messageCount"].as_u64() {
                    tail.messages = Some(u32::try_from(count).unwrap_or(u32::MAX));
                }
            }
            Some("stop_hook_summary") => tail.last = Last::Finished,
            _ => {}
        },
        "assistant" => {
            tail.counted += 1;
            let blocks = line["message"]["content"].as_array();
            let has = |wanted: &str| {
                blocks.is_some_and(|blocks| {
                    blocks
                        .iter()
                        .any(|block| block["type"].as_str() == Some(wanted))
                })
            };
            if has("tool_use") {
                tail.last = Last::Running;
            } else if has("text") {
                tail.last = Last::Finished;
            }
        }
        "user" if line["isMeta"].as_bool() != Some(true) => {
            tail.counted += 1;
            let content = &line["message"]["content"];
            let result = content.as_array().is_some_and(|blocks| {
                blocks
                    .iter()
                    .any(|block| block["type"].as_str() == Some("tool_result"))
            });
            if result {
                tail.last = Last::Running;
                return;
            }
            let text = content_text(content).unwrap_or_default();
            let text = text.trim_start();
            if text.starts_with("[Request interrupted")
                || text.starts_with("<local-command-stdout>")
            {
                tail.last = Last::Finished;
            } else if !text.starts_with("<command-name>")
                && !text.starts_with("<local-command-caveat>")
            {
                tail.last = Last::Running;
            }
        }
        _ => {}
    }
}

fn codex_head(head: &mut Head, line: &Value) {
    let payload = &line["payload"];
    match (line["type"].as_str(), payload["type"].as_str()) {
        (Some("session_meta"), _) => {
            head.id = head.id.take().or_else(|| owned(&payload["id"]));
            head.cwd = head.cwd.take().or_else(|| owned(&payload["cwd"]));
            head.branch = head
                .branch
                .take()
                .or_else(|| owned(&payload["git"]["branch"]));
            let originator = payload["originator"].as_str().unwrap_or_default();
            if originator.contains("exec") || payload["source"].as_str() == Some("exec") {
                head.automated = true;
            }
        }
        (Some("turn_context"), _) => head.cwd = head.cwd.take().or_else(|| owned(&payload["cwd"])),
        (Some("event_msg"), Some("user_message")) if head.prompt.is_none() => {
            head.prompt = owned(&payload["message"]).and_then(|text| shown_user_text(&text));
        }
        (Some("response_item"), Some("message"))
            if head.prompt.is_none() && payload["role"].as_str() == Some("user") =>
        {
            head.prompt = content_text(&payload["content"]).and_then(|text| shown_user_text(&text));
        }
        _ => {}
    }
}

fn codex_tail(tail: &mut Tail, line: &Value) {
    if let Some(title) = renamed_title(Harness::Codex, line) {
        tail.custom = Some(title);
    }
    let payload = &line["payload"];
    match (line["type"].as_str(), payload["type"].as_str()) {
        (Some("event_msg"), Some("task_complete" | "turn_aborted")) => tail.last = Last::Finished,
        (Some("event_msg"), Some("task_started")) => tail.last = Last::Running,
        (Some("event_msg"), Some("user_message")) => {
            tail.counted += 1;
            tail.last = Last::Running;
        }
        (Some("event_msg"), Some("agent_message")) => {
            tail.counted += 1;
            tail.last = Last::Finished;
        }
        (
            Some("response_item"),
            Some(
                "function_call"
                | "custom_tool_call"
                | "local_shell_call"
                | "web_search_call"
                | "function_call_output"
                | "custom_tool_call_output",
            ),
        ) => tail.last = Last::Running,
        _ => {}
    }
}

fn grok_summary(transcript: &Path) -> Value {
    std::fs::read(transcript.with_file_name("summary.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null)
}

fn grok_title(summary: &Value) -> Option<String> {
    owned(&summary["session_summary"]).or_else(|| owned(&summary["generated_title"]))
}

fn grok_head(head: &mut Head, line: &Value) {
    if line["type"].as_str() == Some("user") && head.prompt.is_none() {
        head.prompt = grok_user_text(line);
    }
}

fn grok_tail(tail: &mut Tail, line: &Value) {
    match line["type"].as_str().unwrap_or_default() {
        "assistant" => {
            tail.counted += 1;
            let calls = line["tool_calls"].as_array().is_some_and(|c| !c.is_empty());
            if calls {
                tail.last = Last::Running;
            } else if content_text(&line["content"]).is_some_and(|text| !text.trim().is_empty()) {
                tail.last = Last::Finished;
            }
        }
        "user" if line["prompt_index"].is_u64() => {
            tail.counted += 1;
            tail.last = Last::Running;
        }
        "tool_result" => tail.last = Last::Running,
        _ => {}
    }
}

fn antigravity_id(path: &Path) -> String {
    path.ancestors()
        .nth(3)
        .and_then(Path::file_name)
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn file_uri_to_path(uri: &str) -> Option<String> {
    let raw = uri.strip_prefix("file:///")?;
    let mut bytes = Vec::with_capacity(raw.len());
    let mut rest = raw.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        if first == b'%' && tail.len() >= 2 {
            if let Ok(hex) = std::str::from_utf8(&tail[..2]) {
                if let Ok(byte) = u8::from_str_radix(hex, 16) {
                    bytes.push(byte);
                    rest = &tail[2..];
                    continue;
                }
            }
        }
        bytes.push(first);
        rest = tail;
    }
    let decoded = String::from_utf8(bytes).ok()?;
    let b = decoded.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        Some(decoded)
    } else {
        Some(format!("/{decoded}"))
    }
}

struct AntigravitySummary {
    cwd: Option<String>,
    title: Option<String>,
    subagent: bool,
}

fn antigravity_summary(path: &Path) -> Option<AntigravitySummary> {
    let id = antigravity_id(path);
    if id.is_empty() {
        return None;
    }
    let db = path.ancestors().nth(5)?.join("conversation_summaries.db");
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(50));
    let (title, uris, parent): (String, String, String) = conn
        .query_row(
            "SELECT title, workspace_uris, parent_conversation_id \
             FROM conversation_summaries WHERE conversation_id = ?1",
            [&id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .ok()?;
    let cwd = serde_json::from_str::<Vec<String>>(&uris)
        .ok()
        .and_then(|list| list.into_iter().find_map(|uri| file_uri_to_path(&uri)));
    let title = (!title.trim().is_empty()).then(|| title.trim().to_owned());
    Some(AntigravitySummary {
        cwd,
        title,
        subagent: !parent.trim().is_empty(),
    })
}

fn antigravity_head(head: &mut Head, line: &Value) {
    if line["type"].as_str() == Some("USER_INPUT") && head.prompt.is_none() {
        head.prompt = antigravity_user_text(line);
    }
}

fn antigravity_tail(tail: &mut Tail, line: &Value) {
    match line["type"].as_str().unwrap_or_default() {
        "PLANNER_RESPONSE" => {
            tail.counted += 1;
            let calls = line["tool_calls"].as_array().is_some_and(|c| !c.is_empty());
            if calls {
                tail.last = Last::Running;
            } else if content_text(&line["content"]).is_some_and(|text| !text.trim().is_empty()) {
                tail.last = Last::Finished;
            }
        }
        "USER_INPUT" => {
            tail.counted += 1;
            tail.last = Last::Running;
        }
        "GENERIC" => tail.last = Last::Running,
        _ => {}
    }
}

fn read_head(path: &Path, harness: Harness) -> Head {
    let mut head = Head::default();
    let Ok(file) = File::open(path) else {
        return head;
    };
    let mut reader = BufReader::new(file.take(HEAD_BYTES));
    let mut line = Vec::new();
    // Claude's title records can follow many short lines. Its byte limit
    // also bounds the project-wide discovery used by the resume picker.
    let max_lines = if harness == Harness::Claude {
        usize::MAX
    } else {
        HEAD_LINES
    };
    for _ in 0..max_lines {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(value) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        match harness {
            Harness::Claude => claude_head(&mut head, &value),
            Harness::Codex => codex_head(&mut head, &value),
            Harness::Grok => grok_head(&mut head, &value),
            Harness::Antigravity => antigravity_head(&mut head, &value),
        }
    }
    if harness == Harness::Grok {
        let summary = grok_summary(path);
        head.cwd = owned(&summary["info"]["cwd"]);
        head.branch = owned(&summary["head_branch"]);
        head.ai = grok_title(&summary);
        head.automated = summary["session_kind"].as_str() == Some("headless");
    } else if harness == Harness::Antigravity {
        if let Some(summary) = antigravity_summary(path) {
            head.cwd = summary.cwd;
            head.ai = summary.title;
            head.automated = summary.subagent;
        }
    }
    head
}

pub fn read_tail_facts(path: &Path, harness: Harness) -> Tail {
    let mut tail = Tail::default();
    let Some(window) = read_tail(path, TAIL_BYTES) else {
        return tail;
    };
    for (_, line) in records(&window.buffer, window.base) {
        match harness {
            Harness::Claude => claude_tail(&mut tail, &line),
            Harness::Codex => codex_tail(&mut tail, &line),
            Harness::Grok => grok_tail(&mut tail, &line),
            Harness::Antigravity => antigravity_tail(&mut tail, &line),
        }
    }
    if harness == Harness::Grok {
        let summary = grok_summary(path);
        tail.branch = owned(&summary["head_branch"]);
        tail.ai = grok_title(&summary);
    } else if harness == Harness::Antigravity {
        if let Some(summary) = antigravity_summary(path) {
            tail.ai = summary.title;
        }
    }
    tail
}

pub fn id_of(harness: Harness, path: &Path, head: &Head) -> String {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    match harness {
        Harness::Claude => stem,
        Harness::Codex => head
            .id
            .clone()
            .filter(|id| valid_id(id))
            .unwrap_or_else(|| {
                let start = stem.len().saturating_sub(36);
                stem.get(start..).unwrap_or(&stem).to_owned()
            }),
        Harness::Grok => path
            .parent()
            .and_then(Path::file_name)
            .map(|dir| dir.to_string_lossy().into_owned())
            .unwrap_or_default(),
        Harness::Antigravity => antigravity_id(path),
    }
}

fn localize_cwd(head: &mut Head, transcript: &Path) {
    let local = head
        .cwd
        .as_deref()
        .and_then(|cwd| berth_core::claude_store::local_cwd(cwd, transcript));
    if let Some(local) = local {
        head.cwd = Some(local.to_string_lossy().into_owned());
    }
}

pub fn head_of(harness: Harness, path: &Path) -> Head {
    let mut head = read_head(path, harness);
    if harness == Harness::Claude {
        localize_cwd(&mut head, path);
    }
    head
}

fn resolved_title(head: &Head, tail: &Tail) -> Option<String> {
    [
        &tail.custom,
        &head.custom,
        &tail.ai,
        &head.ai,
        &head.summary,
        &head.prompt,
    ]
    .into_iter()
    .find_map(Option::as_deref)
    .map(title_line)
}

pub fn title_of(head: &Head, tail: &Tail, id: &str) -> String {
    resolved_title(head, tail).unwrap_or_else(|| id.chars().take(8).collect())
}

pub struct SessionFacts {
    pub(crate) tail_rename: Option<String>,
    pub id: String,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
}

pub fn berth_cwd_in(db: &Path, session_id: &str) -> Option<String> {
    if session_id.trim().is_empty() {
        return None;
    }
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(50));
    let queries = [
        "SELECT w.path FROM agents a \
         JOIN worktrees w ON w.id = a.worktree_id \
         WHERE a.claude_session_id = ?1 \
         ORDER BY a.archived ASC, a.status_changed_at DESC \
         LIMIT 1",
        "SELECT w.path FROM terminals t \
         JOIN worktrees w ON w.id = t.worktree_id \
         WHERE t.session_id = ?1 \
         LIMIT 1",
        "SELECT COALESCE(\
            (SELECT w.path FROM worktrees w WHERE w.project_id = o.project_id AND w.path = o.worktree_path LIMIT 1), \
            (SELECT w.path FROM worktrees w WHERE w.project_id = o.project_id AND w.is_main = 1 LIMIT 1), \
            o.worktree_path\
         ) FROM orphaned_sessions o \
         WHERE o.session_id = ?1 \
         LIMIT 1",
    ];
    for sql in queries {
        if let Ok(path) = conn.query_row(sql, [session_id], |row| row.get::<_, String>(0)) {
            let trimmed = path.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

pub fn berth_cwd_for_session(session_id: &str) -> Option<String> {
    berth_cwd_in(&berth_core::paths::db_path(), session_id)
}

pub fn session_facts(harness: Harness, path: &Path) -> SessionFacts {
    let head = head_of(harness, path);
    let id = id_of(harness, path, &head);
    let tail = if harness == Harness::Claude {
        read_tail_facts(path, harness)
    } else {
        Tail::default()
    };
    let title = resolved_title(&head, &tail);
    let cwd = head.cwd.or_else(|| berth_cwd_for_session(&id));
    SessionFacts {
        tail_rename: tail.custom.as_deref().map(title_line),
        id,
        title,
        cwd,
        branch: head.branch,
    }
}
