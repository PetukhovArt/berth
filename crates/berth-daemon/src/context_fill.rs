use crate::registry::Daemon;
use berth_core::{AgentId, Backend, ContextFill, PrewarmInfo, SessionRef};
use serde::Deserialize;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

const DEFAULT_WINDOW: u64 = 200_000;
const LONG_WINDOW: u64 = 1_000_000;
const LONG_MARK: &str = "[1m]";
const FIRST_READ_TAIL: u64 = 4 * 1024 * 1024;

/// How one agent CLI records the size of its prompt: the line parser and
/// where its transcript lives.
pub struct ContextFormat {
    parse: fn(&[u8]) -> Option<Reading>,
    locate: fn(&Source) -> Option<PathBuf>,
}

pub(crate) const CLAUDE_FORMAT: ContextFormat = ContextFormat {
    parse: claude_reading,
    locate: claude_transcript,
};

pub(crate) const CODEX_FORMAT: ContextFormat = ContextFormat {
    parse: codex_reading,
    locate: codex_transcript,
};

pub(crate) struct Source {
    pub agent: AgentId,
    pub format: &'static ContextFormat,
    pub session_id: String,
    pub cwd: PathBuf,
    pub hinted: Option<PathBuf>,
    pub launch_model: Option<String>,
}

static CLAUDE_WINDOWS_SEEN_BY_CHATS: LazyLock<Mutex<HashMap<String, u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn learn_claude_window(model: &str, window: u64) {
    if model.is_empty() || window == 0 {
        return;
    }
    CLAUDE_WINDOWS_SEEN_BY_CHATS
        .lock()
        .unwrap()
        .insert(model.to_string(), window);
}

fn learned_claude_window(model: &str) -> Option<u64> {
    CLAUDE_WINDOWS_SEEN_BY_CHATS
        .lock()
        .unwrap()
        .get(model)
        .copied()
}

pub(crate) fn claude_window(model: Option<&str>, launch_model: Option<&str>, used: u64) -> u64 {
    if let Some(window) = model
        .and_then(learned_claude_window)
        .filter(|window| *window >= used)
    {
        return window;
    }
    let long = [model, launch_model]
        .into_iter()
        .flatten()
        .any(|m| m.contains(LONG_MARK));
    if long || used > DEFAULT_WINDOW {
        LONG_WINDOW
    } else {
        DEFAULT_WINDOW
    }
}

pub(crate) fn claude_prompt_tokens(usage: &serde_json::Value) -> u64 {
    ClaudeUsage::deserialize(usage)
        .map(|u| u.prompt_tokens())
        .unwrap_or(0)
}

pub(crate) fn terminal_sources(
    daemon: &Daemon,
    pids: &[(SessionRef, u32, Option<PrewarmInfo>)],
) -> Vec<Source> {
    pids.iter()
        .filter_map(|(sref, _, _)| match sref {
            SessionRef::Agent(id) => Some(id),
            SessionRef::Terminal(_) => None,
        })
        .filter_map(|id| {
            let agent = daemon.store.get_agent(id).ok().flatten()?;
            if agent.backend != Backend::Terminal {
                return None;
            }
            let format = crate::agent::history(agent.kind)?.context?;
            let cwd = daemon
                .store
                .get_worktree(&agent.worktree_id)
                .ok()
                .flatten()?
                .path;
            Some(Source {
                agent: id.clone(),
                format,
                session_id: agent.session_id.clone()?,
                cwd,
                hinted: daemon.transcript_path(id),
                launch_model: agent.model.clone(),
            })
        })
        .collect()
}

#[derive(Default)]
pub(crate) struct ContextReader {
    by_agent: HashMap<AgentId, Cursor>,
}

struct Cursor {
    session_id: String,
    path: PathBuf,
    offset: u64,
    last: Option<Reading>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reading {
    used: u64,
    window_from_transcript: Option<u64>,
    model: Option<String>,
}

impl ContextReader {
    pub(crate) fn sweep(&mut self, sources: &[Source]) -> HashMap<AgentId, ContextFill> {
        let mut out = HashMap::new();
        for source in sources {
            if self
                .by_agent
                .get(&source.agent)
                .is_some_and(|c| c.session_id != source.session_id)
            {
                self.by_agent.remove(&source.agent);
            }
            if !self.by_agent.contains_key(&source.agent) {
                let Some(path) = resolve(source) else {
                    continue;
                };
                self.by_agent.insert(
                    source.agent.clone(),
                    Cursor {
                        session_id: source.session_id.clone(),
                        path,
                        offset: 0,
                        last: None,
                    },
                );
            }
            let cursor = self.by_agent.get_mut(&source.agent).expect("just inserted");
            advance(cursor, source.format.parse);
            if let Some(reading) = &cursor.last {
                let size = reading.window_from_transcript.unwrap_or_else(|| {
                    claude_window(
                        reading.model.as_deref(),
                        source.launch_model.as_deref(),
                        reading.used,
                    )
                });
                out.insert(
                    source.agent.clone(),
                    ContextFill {
                        used: reading.used,
                        size,
                    },
                );
            }
        }
        self.by_agent
            .retain(|id, _| sources.iter().any(|s| &s.agent == id));
        out
    }
}

fn resolve(source: &Source) -> Option<PathBuf> {
    (source.format.locate)(source)
}

fn codex_transcript(source: &Source) -> Option<PathBuf> {
    crate::messenger::answer::codex_transcript(&source.session_id)
}

fn claude_transcript(source: &Source) -> Option<PathBuf> {
    source
        .hinted
        .clone()
        .filter(|p| {
            p.file_stem()
                .is_some_and(|s| s == source.session_id.as_str())
        })
        .filter(|p| p.exists())
        .or_else(|| crate::orphans::transcript_path(&source.cwd, &source.session_id))
        .or_else(|| crate::orphans::find_transcript(&source.session_id))
}

fn advance(cursor: &mut Cursor, parse: fn(&[u8]) -> Option<Reading>) {
    let Ok(mut file) = std::fs::File::open(&cursor.path) else {
        return;
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return;
    };
    if len < cursor.offset {
        cursor.offset = 0;
        cursor.last = None;
    }
    if len == cursor.offset {
        return;
    }
    let start = if cursor.offset == 0 {
        len.saturating_sub(FIRST_READ_TAIL)
    } else {
        cursor.offset
    };
    if file.seek(SeekFrom::Start(start)).is_err() {
        return;
    }
    let mut chunk = Vec::new();
    if file.read_to_end(&mut chunk).is_err() {
        return;
    }
    let (reading, consumed) = last_reading(&chunk, start > cursor.offset, parse);
    if reading.is_some() {
        cursor.last = reading;
    }
    cursor.offset = start + consumed as u64;
}

fn last_reading(
    chunk: &[u8],
    starts_mid_line: bool,
    parse: fn(&[u8]) -> Option<Reading>,
) -> (Option<Reading>, usize) {
    let skip = if starts_mid_line {
        chunk
            .iter()
            .position(|b| *b == b'\n')
            .map_or(chunk.len(), |at| at + 1)
    } else {
        0
    };
    let body = &chunk[skip..];
    let Some(last) = body.iter().rposition(|b| *b == b'\n') else {
        return (None, skip);
    };
    let reading = body[..last].split(|b| *b == b'\n').rev().find_map(parse);
    (reading, skip + last + 1)
}

fn claude_reading(line: &[u8]) -> Option<Reading> {
    let entry: ClaudeLine = serde_json::from_slice(line).ok()?;
    if entry.r#type != "assistant" || entry.is_sidechain {
        return None;
    }
    let message = entry.message?;
    let model = message.model?;
    if model == "<synthetic>" {
        return None;
    }
    let used = message.usage?.prompt_tokens();
    (used > 0).then_some(Reading {
        used,
        window_from_transcript: None,
        model: Some(model),
    })
}

fn codex_reading(line: &[u8]) -> Option<Reading> {
    let entry: CodexLine = serde_json::from_slice(line).ok()?;
    let payload = entry.payload?;
    if entry.r#type != "event_msg" || payload.r#type != "token_count" {
        return None;
    }
    let info = payload.info?;
    let used = info.last_token_usage.total_tokens;
    let window = info.model_context_window.filter(|size| *size > 0)?;
    (used > 0).then_some(Reading {
        used,
        window_from_transcript: Some(window),
        model: None,
    })
}

#[derive(Deserialize)]
struct ClaudeLine {
    #[serde(default)]
    r#type: String,
    #[serde(default, rename = "isSidechain")]
    is_sidechain: bool,
    message: Option<ClaudeMessage>,
}

#[derive(Deserialize)]
struct ClaudeMessage {
    model: Option<String>,
    usage: Option<ClaudeUsage>,
}

#[derive(Deserialize)]
struct ClaudeUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
    cache_creation: Option<CacheCreation>,
}

#[derive(Deserialize)]
struct CacheCreation {
    #[serde(default)]
    ephemeral_5m_input_tokens: u64,
    #[serde(default)]
    ephemeral_1h_input_tokens: u64,
}

impl ClaudeUsage {
    fn prompt_tokens(&self) -> u64 {
        let cache_written = self
            .cache_creation
            .as_ref()
            .map_or(0, |c| {
                c.ephemeral_5m_input_tokens + c.ephemeral_1h_input_tokens
            })
            .max(self.cache_creation_input_tokens);
        self.input_tokens + self.cache_read_input_tokens + cache_written
    }
}

#[derive(Deserialize)]
struct CodexLine {
    #[serde(default)]
    r#type: String,
    payload: Option<CodexPayload>,
}

#[derive(Deserialize)]
struct CodexPayload {
    #[serde(default)]
    r#type: String,
    info: Option<CodexInfo>,
}

#[derive(Deserialize)]
struct CodexInfo {
    last_token_usage: CodexUsage,
    model_context_window: Option<u64>,
}

#[derive(Deserialize)]
struct CodexUsage {
    #[serde(default)]
    total_tokens: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_fill_is_the_prompt_of_the_last_main_call() {
        let lines = [
            r#"{"type":"assistant","isSidechain":false,"message":{"model":"claude-opus-5-5","usage":{"input_tokens":2,"cache_creation_input_tokens":2161,"cache_read_input_tokens":104289,"output_tokens":590,"cache_creation":{"ephemeral_1h_input_tokens":2161,"ephemeral_5m_input_tokens":0}}}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude-haiku-5-5","usage":{"input_tokens":9,"cache_read_input_tokens":9}}}"#,
            r#"{"type":"assistant","message":{"model":"<synthetic>","usage":{"input_tokens":0}}}"#,
            r#"{"type":"user","message":{"role":"user"}}"#,
        ];
        let chunk = format!("{}\n{{\"type\":\"assist", lines.join("\n"));
        let (reading, consumed) = last_reading(chunk.as_bytes(), false, claude_reading);
        let reading = reading.expect("a reading");
        assert_eq!(reading.used, 2 + 2161 + 104_289);
        assert_eq!(reading.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(consumed, lines.join("\n").len() + 1, "a partial line stays");
        assert_eq!(
            claude_window(Some("claude-opus-5-5"), Some("opus"), 106_452),
            200_000
        );
        assert_eq!(
            claude_window(Some("claude-opus-5-5"), Some("opus[1m]"), 10),
            1_000_000
        );
        assert_eq!(claude_window(None, None, 250_000), 1_000_000);
    }

    #[test]
    fn a_window_a_chat_learned_for_a_model_is_the_terminal_guess_for_it() {
        let model = "claude-test-window-7";
        assert_eq!(claude_window(Some(model), Some("opus"), 10), 200_000);
        learn_claude_window(model, 1_000_000);
        assert_eq!(claude_window(Some(model), Some("opus"), 10), 1_000_000);
        assert_eq!(
            claude_window(Some("claude-test-window-8"), None, 10),
            200_000
        );
    }

    #[test]
    fn codex_fill_is_the_last_token_count_event() {
        let chunk = concat!(
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":90000},"last_token_usage":{"input_tokens":18418,"cached_input_tokens":0,"output_tokens":11,"reasoning_output_tokens":0,"total_tokens":18429},"model_context_window":258400}}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{}}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"message","role":"assistant"}}"#,
            "\n",
        );
        let (reading, _) = last_reading(chunk.as_bytes(), false, codex_reading);
        assert_eq!(
            reading,
            Some(Reading {
                used: 18_429,
                window_from_transcript: Some(258_400),
                model: None
            })
        );
    }

    #[test]
    fn the_reader_follows_appends_and_skips_a_cut_first_line() {
        let dir = tempfile::tempdir().unwrap();
        let sid = "55555555-5555-5555-5555-555555555555";
        let path = dir.path().join(format!("{sid}.jsonl"));
        let call = |n: u64| {
            format!(
                r#"{{"type":"assistant","message":{{"model":"claude-sonnet-5-5","usage":{{"input_tokens":{n}}}}}}}"#
            )
        };
        std::fs::write(&path, format!("{}\n", call(10))).unwrap();
        let source = Source {
            agent: AgentId("a1".into()),
            format: &CLAUDE_FORMAT,
            session_id: sid.into(),
            cwd: PathBuf::from("/nowhere"),
            hinted: Some(path.clone()),
            launch_model: None,
        };
        let mut reader = ContextReader::default();
        let mut fill = || {
            reader
                .sweep(std::slice::from_ref(&source))
                .get(&source.agent)
                .copied()
        };
        assert_eq!(
            fill(),
            Some(ContextFill {
                used: 10,
                size: 200_000
            })
        );
        std::fs::write(&path, format!("{}\n{}\n", call(10), call(7))).unwrap();
        assert_eq!(
            fill(),
            Some(ContextFill {
                used: 7,
                size: 200_000
            })
        );

        let (reading, consumed) = last_reading(b"tail of a cut line\n{}\n", true, claude_reading);
        assert_eq!((reading, consumed), (None, 22));
    }
}
