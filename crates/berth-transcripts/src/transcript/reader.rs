use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use berth_core::AgentKind;
use serde::Serialize;
use serde_json::Value;

use super::message::{
    antigravity_messages, claude_messages, codex_messages, grok_messages, record_of, Harness, Role,
    TranscriptMessage,
};
use super::turn_files::line_model;
use super::{subagents, tool_exit};

const TRANSCRIPT_BYTES: u64 = 256 * 1024;
const TRANSCRIPT_MAX_BYTES: u64 = 16 * 1024 * 1024;
const TRANSCRIPT_DEFAULT: usize = 200;
const TRANSCRIPT_MAX: usize = 1000;
const REACH_MAX_BYTES: u64 = 64 * 1024 * 1024;
const REACH_CONTEXT: usize = 20;

#[derive(Debug)]
pub struct ReadFailed {
    pub path: PathBuf,
}

pub(super) fn records(buffer: &[u8], base: u64) -> impl Iterator<Item = (u64, Value)> + '_ {
    let mut next = base;
    buffer.split(|byte| *byte == b'\n').filter_map(move |line| {
        let at = next;
        next += line.len() as u64 + 1;
        if line.is_empty() {
            return None;
        }
        serde_json::from_slice::<Value>(line)
            .ok()
            .map(|value| (at, value))
    })
}

pub(super) struct Window {
    pub(super) buffer: Vec<u8>,
    pub(super) base: u64,
    from_start: bool,
    to_end: bool,
}

pub(super) fn read_tail(path: &Path, budget: u64) -> Option<Window> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(budget);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buffer = Vec::new();
    file.take(budget).read_to_end(&mut buffer).ok()?;
    let mut base = start;
    if start > 0 {
        let cut = buffer
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(buffer.len(), |at| at + 1);
        buffer.drain(..cut);
        base += cut as u64;
    }
    Some(Window {
        buffer,
        base,
        from_start: start == 0,
        to_end: true,
    })
}

fn read_range(path: &Path, start: u64, end: u64) -> Option<Window> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = start.min(len);
    let mut end = end.min(len).max(start);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buffer = Vec::new();
    file.by_ref()
        .take(end - start)
        .read_to_end(&mut buffer)
        .ok()?;
    if end < len && buffer.last() != Some(&b'\n') {
        let mut extra = Vec::new();
        let mut chunk = [0u8; 8192];
        let max_extra = 1024 * 1024usize;
        while extra.len() < max_extra {
            let n = file.read(&mut chunk).ok()?;
            if n == 0 {
                end = len;
                break;
            }
            if let Some(pos) = chunk[..n].iter().position(|&b| b == b'\n') {
                extra.extend_from_slice(&chunk[..=pos]);
                end = (end + (pos as u64) + 1).min(len);
                break;
            }
            extra.extend_from_slice(&chunk[..n]);
            end = (end + n as u64).min(len);
        }
        buffer.extend_from_slice(&extra);
    }
    let mut base = start;
    if start > 0 {
        let cut = buffer
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(buffer.len(), |at| at + 1);
        buffer.drain(..cut);
        base += cut as u64;
    }
    Some(Window {
        buffer,
        base,
        from_start: start == 0,
        to_end: end >= len,
    })
}

fn parse_window(harness: Harness, window: &Window, in_subagent: bool) -> Vec<TranscriptMessage> {
    let mut messages: Vec<TranscriptMessage> = Vec::new();
    let mut model: Option<String> = None;
    let mut calls: HashMap<String, usize> = HashMap::new();
    let mut tasks: HashMap<String, usize> = HashMap::new();
    for (record, line) in records(&window.buffer, window.base) {
        if let Some(next) = line_model(harness, &line) {
            model = Some(next);
        }
        let from = messages.len();
        match harness {
            Harness::Claude => claude_messages(&line, record, in_subagent, &mut messages),
            Harness::Codex => codex_messages(&line, record, &mut messages),
            Harness::Grok => grok_messages(&line, record, &mut messages),
            Harness::Antigravity => antigravity_messages(&line, record, &mut messages),
        }
        for message in &mut messages[from..] {
            if message.role == Role::Assistant {
                message.model.clone_from(&model);
            }
        }
        let tools = (from..messages.len()).filter(|&index| messages[index].tool.is_some());
        for (index, id) in tools.zip(tool_exit::call_ids(harness, &line, in_subagent)) {
            if !id.is_empty() {
                calls.insert(id, index);
            }
        }
        for (id, code) in tool_exit::results(harness, &line) {
            if let Some(&index) = calls.get(&id) {
                messages[index].exit = Some(code);
            }
        }
        for settled in subagents::settled(harness, &line) {
            let by_call = settled.call_id.as_ref().and_then(|id| calls.get(id));
            let by_task = settled.agent_id.as_ref().and_then(|id| tasks.get(id));
            let Some(&index) = by_call.or(by_task) else {
                continue;
            };
            if let Some(id) = settled.agent_id {
                tasks.insert(id, index);
            }
            if let Some(subagent) = messages[index].subagent.as_mut() {
                subagent.settle(settled.report);
            } else {
                if let Some(id) = &settled.background_task_id {
                    tasks.insert(id.clone(), index);
                }
                messages[index].background_task_id = settled.background_task_id;
            }
        }
    }
    messages
}

fn reach_budget(path: &Path, reach: Option<&str>) -> u64 {
    let len = fs::metadata(path).map_or(0, |meta| meta.len());
    reach
        .and_then(record_of)
        .filter(|record| *record < len)
        .map_or(TRANSCRIPT_BYTES, |record| {
            (len - record + TRANSCRIPT_BYTES).clamp(TRANSCRIPT_BYTES, REACH_MAX_BYTES)
        })
}

fn read_messages(
    harness: Harness,
    path: &Path,
    tail: Option<u32>,
    reach: Option<&str>,
    in_subagent: bool,
) -> Result<Vec<TranscriptMessage>, ReadFailed> {
    let wanted = tail
        .map_or(TRANSCRIPT_DEFAULT, |tail| tail as usize)
        .clamp(1, TRANSCRIPT_MAX);
    let mut budget = reach_budget(path, reach);
    loop {
        let window = read_tail(path, budget).ok_or_else(|| ReadFailed {
            path: path.to_path_buf(),
        })?;
        let mut messages = parse_window(harness, &window, in_subagent);
        if messages.len() >= wanted || window.from_start || budget >= TRANSCRIPT_MAX_BYTES {
            let mut skip = messages.len().saturating_sub(wanted);
            if let Some(found) =
                reach.and_then(|key| messages.iter().position(|message| message.key == key))
            {
                skip = skip.min(found.saturating_sub(REACH_CONTEXT));
            }
            messages.drain(..skip);
            return Ok(messages);
        }
        budget *= 4;
    }
}

pub fn read_transcript_file(
    harness: Harness,
    path: &Path,
    tail: Option<u32>,
    reach: Option<&str>,
) -> Result<Vec<TranscriptMessage>, ReadFailed> {
    read_messages(harness, path, tail, reach, false)
}

pub fn read_subagent_transcript_file(
    harness: Harness,
    parent: &Path,
    call_id: &str,
    tail: Option<u32>,
) -> Result<Option<Vec<TranscriptMessage>>, ReadFailed> {
    let Some(path) = subagents::transcript_of(parent, call_id) else {
        return Ok(None);
    };
    read_messages(harness, &path, tail, None, true).map(Some)
}

pub const SLICE_DEFAULT_LIMIT: u32 = 50;
pub const SLICE_MAX_LIMIT: u32 = 200;
pub const SLICE_DEFAULT_MAX_BYTES: usize = 48 * 1024;
pub const SLICE_MIN_MAX_BYTES: usize = 1024;
pub const SLICE_MAX_MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, Default, Clone, Copy)]
pub struct SliceQuery<'a> {
    pub limit: Option<u32>,
    pub reach: Option<&'a str>,
    pub before: Option<&'a str>,
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct TranscriptSlice {
    pub messages: Vec<TranscriptMessage>,
    pub truncated: bool,
    pub has_earlier: bool,
    pub has_later: bool,
}

#[derive(Debug)]
pub enum SliceError {
    UnsupportedKind(AgentKind),
    ReadFailed(ReadFailed),
    KeyNotFound(String),
}

impl fmt::Display for SliceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SliceError::UnsupportedKind(kind) => {
                write!(
                    f,
                    "transcript files are not supported for kind `{}`",
                    kind.as_str()
                )
            }
            SliceError::ReadFailed(err) => {
                write!(f, "failed to read transcript `{}`", err.path.display())
            }
            SliceError::KeyNotFound(key) => {
                write!(f, "message key `{key}` not found in transcript")
            }
        }
    }
}

impl std::error::Error for SliceError {}

fn serialized_len(message: &TranscriptMessage) -> usize {
    serde_json::to_vec(message).map_or(message.text.len() + 128, |bytes| bytes.len())
}

fn clip_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = 0;
    for (idx, ch) in text.char_indices() {
        if idx + ch.len_utf8() > max_bytes {
            break;
        }
        end = idx + ch.len_utf8();
    }
    let mut out = text[..end].to_owned();
    out.push('…');
    out
}

fn enforce_byte_budget(
    messages: &mut Vec<TranscriptMessage>,
    reach: Option<&str>,
    max_bytes: usize,
    has_earlier: &mut bool,
    has_later: &mut bool,
) -> bool {
    if messages.is_empty() {
        return false;
    }
    let mut sizes: Vec<usize> = messages.iter().map(serialized_len).collect();
    let mut total: usize = sizes.iter().sum();
    let mut truncated = false;
    let mut target_idx = reach.and_then(|key| messages.iter().position(|m| m.key == key));

    while total > max_bytes && messages.len() > 1 {
        truncated = true;
        let drop_front = match target_idx {
            Some(idx) => {
                let dist_front = idx;
                let dist_back = messages.len() - 1 - idx;
                dist_front > 0 && dist_front >= dist_back
            }
            None => true,
        };
        if drop_front {
            messages.remove(0);
            let removed = sizes.remove(0);
            total = total.saturating_sub(removed);
            *has_earlier = true;
            if let Some(idx) = target_idx.as_mut() {
                *idx -= 1;
            }
        } else {
            messages.pop();
            let removed = sizes.pop().unwrap_or(0);
            total = total.saturating_sub(removed);
            *has_later = true;
        }
    }

    if messages.len() == 1 && total > max_bytes {
        truncated = true;
        let text_len = messages[0].text.len();
        let overhead = total.saturating_sub(text_len);
        let text_budget = max_bytes.saturating_sub(overhead + 4);
        messages[0].text = clip_utf8_bytes(&messages[0].text, text_budget);
    }

    truncated
}

pub fn read_transcript_slice(
    kind: AgentKind,
    path: &Path,
    query: SliceQuery<'_>,
) -> Result<TranscriptSlice, SliceError> {
    let harness = Harness::of(kind).ok_or(SliceError::UnsupportedKind(kind))?;
    let limit = query
        .limit
        .unwrap_or(SLICE_DEFAULT_LIMIT)
        .clamp(1, SLICE_MAX_LIMIT) as usize;
    let max_bytes = query
        .max_bytes
        .unwrap_or(SLICE_DEFAULT_MAX_BYTES)
        .clamp(SLICE_MIN_MAX_BYTES, SLICE_MAX_MAX_BYTES);
    let len = fs::metadata(path)
        .map_err(|_| {
            SliceError::ReadFailed(ReadFailed {
                path: path.to_path_buf(),
            })
        })?
        .len();

    let (mut messages, mut has_earlier, mut has_later) = if let Some(before_key) = query.before {
        let anchor = record_of(before_key).filter(|&r| r < len);
        let mut budget = TRANSCRIPT_BYTES;
        loop {
            let (start, end) = match anchor {
                Some(pos) => (
                    pos.saturating_sub(budget),
                    pos.saturating_add(budget.max(64 * 1024)).min(len),
                ),
                None => (len.saturating_sub(budget), len),
            };
            let window = read_range(path, start, end).ok_or_else(|| {
                SliceError::ReadFailed(ReadFailed {
                    path: path.to_path_buf(),
                })
            })?;
            let mut msgs = parse_window(harness, &window, false);
            if let Some(idx) = msgs.iter().position(|m| m.key == before_key) {
                if idx > limit || window.from_start || budget >= TRANSCRIPT_MAX_BYTES {
                    msgs.truncate(idx);
                    let earlier = if msgs.len() > limit {
                        let skip = msgs.len() - limit;
                        msgs.drain(..skip);
                        true
                    } else {
                        !window.from_start
                    };
                    break (msgs, earlier, true);
                }
            } else if window.from_start && window.to_end || budget >= REACH_MAX_BYTES {
                return Err(SliceError::KeyNotFound(before_key.to_owned()));
            }
            budget = (budget * 4).min(REACH_MAX_BYTES);
        }
    } else if let Some(reach_key) = query.reach {
        let anchor = record_of(reach_key).filter(|&r| r < len);
        let mut budget = TRANSCRIPT_BYTES * 2;
        loop {
            let half = budget / 2;
            let (start, end) = match anchor {
                Some(pos) => (pos.saturating_sub(half), pos.saturating_add(half).min(len)),
                None => (len.saturating_sub(budget), len),
            };
            let window = read_range(path, start, end).ok_or_else(|| {
                SliceError::ReadFailed(ReadFailed {
                    path: path.to_path_buf(),
                })
            })?;
            let mut msgs = parse_window(harness, &window, false);
            if let Some(idx) = msgs.iter().position(|m| m.key == reach_key) {
                let half_limit = limit / 2;
                let want_before = if window.to_end {
                    limit.saturating_sub(msgs.len() - idx)
                } else {
                    half_limit
                };
                let want_after = if window.from_start {
                    limit.saturating_sub(idx + 1)
                } else {
                    limit - 1 - half_limit
                };
                let enough_before = idx >= want_before || window.from_start;
                let enough_after = (msgs.len() - 1 - idx) >= want_after || window.to_end;
                if (enough_before && enough_after) || budget >= TRANSCRIPT_MAX_BYTES {
                    let mut win_start = idx.saturating_sub(half_limit);
                    let win_end = (win_start + limit).min(msgs.len());
                    if win_end - win_start < limit && win_start > 0 {
                        win_start = win_end.saturating_sub(limit);
                    }
                    let earlier = win_start > 0 || !window.from_start;
                    let later = win_end < msgs.len() || !window.to_end;
                    msgs.truncate(win_end);
                    msgs.drain(..win_start);
                    break (msgs, earlier, later);
                }
            } else if window.from_start && window.to_end || budget >= REACH_MAX_BYTES {
                return Err(SliceError::KeyNotFound(reach_key.to_owned()));
            }
            budget = (budget * 4).min(REACH_MAX_BYTES);
        }
    } else {
        let mut budget = TRANSCRIPT_BYTES;
        loop {
            let window = read_tail(path, budget).ok_or_else(|| {
                SliceError::ReadFailed(ReadFailed {
                    path: path.to_path_buf(),
                })
            })?;
            let mut msgs = parse_window(harness, &window, false);
            if msgs.len() > limit || window.from_start || budget >= TRANSCRIPT_MAX_BYTES {
                let earlier = if msgs.len() > limit {
                    let skip = msgs.len() - limit;
                    msgs.drain(..skip);
                    true
                } else {
                    !window.from_start
                };
                break (msgs, earlier, false);
            }
            budget *= 4;
        }
    };

    let truncated = enforce_byte_budget(
        &mut messages,
        query.reach,
        max_bytes,
        &mut has_earlier,
        &mut has_later,
    );

    Ok(TranscriptSlice {
        messages,
        truncated,
        has_earlier,
        has_later,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn background_task_lasts_until_its_notification() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let launch = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"c1","name":"Bash","input":{"command":"build"}}]}}
{"type":"user","toolUseResult":{"backgroundTaskId":"b123"},"message":{"content":[{"type":"tool_result","tool_use_id":"c1"}]}}"#;
        writeln!(file, "{launch}").unwrap();
        let running = read_transcript_file(Harness::Claude, file.path(), None, None).unwrap();
        assert_eq!(running[0].background_task_id.as_deref(), Some("b123"));
        let done = r#"{"type":"user","message":{"content":"<task-notification><task-id>b123</task-id><status>completed</status></task-notification>"}}"#;
        writeln!(file, "{done}").unwrap();
        let finished = read_transcript_file(Harness::Claude, file.path(), None, None).unwrap();
        assert!(finished[0].background_task_id.is_none());
        assert_eq!(finished[0].text, running[0].text);
    }

    fn write_claude_fixture(count: usize, body_pad: usize) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let pad = "x".repeat(body_pad);
        for i in 0..count {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            let line = if role == "user" {
                format!(
                    r#"{{"type":"user","uuid":"u{i}","timestamp":"2026-11-01T10:00:{i:02}Z","message":{{"role":"user","content":"msg-{i} {pad}"}}}}"#
                )
            } else {
                format!(
                    r#"{{"type":"assistant","uuid":"a{i}","timestamp":"2026-11-01T10:00:{i:02}Z","message":{{"role":"assistant","content":[{{"type":"text","text":"msg-{i} {pad}"}}]}}}}"#
                )
            };
            writeln!(file, "{line}").unwrap();
        }
        file.flush().unwrap();
        file
    }

    #[test]
    fn slice_supports_tail_reach_before_and_byte_budget() {
        let file = write_claude_fixture(10, 10);
        let tail = read_transcript_slice(
            AgentKind::Claude,
            file.path(),
            SliceQuery {
                limit: Some(3),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(tail.messages.len(), 3);
        assert!(tail.has_earlier);
        assert!(!tail.has_later);
        assert!(!tail.truncated);
        assert!(tail.messages[0].text.starts_with("msg-7"));
        assert!(tail.messages[2].text.starts_with("msg-9"));

        let target_key = tail.messages[0].key.clone();
        let before = read_transcript_slice(
            AgentKind::Claude,
            file.path(),
            SliceQuery {
                limit: Some(3),
                before: Some(&target_key),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(before.messages.len(), 3);
        assert!(before.has_earlier);
        assert!(before.has_later);
        assert!(before.messages[0].text.starts_with("msg-4"));
        assert!(before.messages[2].text.starts_with("msg-6"));

        let reach_key = before.messages[1].key.clone();
        let reached = read_transcript_slice(
            AgentKind::Claude,
            file.path(),
            SliceQuery {
                limit: Some(3),
                reach: Some(&reach_key),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(reached.messages.len(), 3);
        assert!(reached.has_earlier);
        assert!(reached.has_later);
        assert!(reached.messages.iter().any(|m| m.key == reach_key));

        let missing = read_transcript_slice(
            AgentKind::Claude,
            file.path(),
            SliceQuery {
                reach: Some("999999:0"),
                ..Default::default()
            },
        );
        assert!(matches!(missing, Err(SliceError::KeyNotFound(_))));
    }

    #[test]
    fn slice_clips_single_oversized_message_to_max_bytes() {
        let file = write_claude_fixture(2, 4000);
        let slice = read_transcript_slice(
            AgentKind::Claude,
            file.path(),
            SliceQuery {
                limit: Some(2),
                max_bytes: Some(1024),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(slice.messages.len(), 1);
        assert!(slice.truncated);
        assert!(slice.has_earlier);
        assert!(slice.messages[0].text.ends_with('…'));
        assert!(serialized_len(&slice.messages[0]) <= 1024);
    }

    #[test]
    fn slice_before_handles_oversized_anchor_line_and_reach_at_start_fills_limit() {
        let file = write_claude_fixture(6, 70_000);
        let tail = read_transcript_slice(
            AgentKind::Claude,
            file.path(),
            SliceQuery {
                limit: Some(6),
                max_bytes: Some(SLICE_MAX_MAX_BYTES),
                ..Default::default()
            },
        )
        .unwrap();
        let last_key = tail.messages.last().unwrap().key.clone();
        let before = read_transcript_slice(
            AgentKind::Claude,
            file.path(),
            SliceQuery {
                limit: Some(2),
                before: Some(&last_key),
                max_bytes: Some(SLICE_MAX_MAX_BYTES),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(before.messages.len(), 2);
        assert!(before.messages[1].text.starts_with("msg-4"));

        let small = write_claude_fixture(10, 10);
        let first_all = read_transcript_slice(
            AgentKind::Claude,
            small.path(),
            SliceQuery {
                limit: Some(10),
                ..Default::default()
            },
        )
        .unwrap();
        let first_key = first_all.messages[0].key.clone();
        let reached = read_transcript_slice(
            AgentKind::Claude,
            small.path(),
            SliceQuery {
                limit: Some(4),
                reach: Some(&first_key),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(reached.messages.len(), 4);
        assert!(!reached.has_earlier);
        assert!(reached.has_later);
    }

    #[test]
    fn slice_rejects_unsupported_agent_kind() {
        let file = write_claude_fixture(1, 5);
        let err = read_transcript_slice(AgentKind::Acp, file.path(), SliceQuery::default());
        assert!(matches!(
            err,
            Err(SliceError::UnsupportedKind(AgentKind::Acp))
        ));
    }
}
