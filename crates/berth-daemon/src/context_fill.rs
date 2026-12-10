use crate::agent::antigravity::session as antigravity;
use crate::agent::claude::window as claude;
use crate::agent::gemini::session as gemini;
use crate::registry::Daemon;
use berth_core::{env, AgentId, Backend, ContextFill, PrewarmInfo, SessionRef};
use serde::Deserialize;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

const FIRST_READ_TAIL: u64 = 4 * 1024 * 1024;

/// How one agent CLI records the size of its prompt: the line parser and
/// where its transcript lives.
pub struct ContextFormat {
    parse: fn(&[u8]) -> Option<Reading>,
    locate: fn(&Source) -> Option<PathBuf>,
    window: fn(&Reading, &Source) -> Option<Windows>,
}

pub(crate) const CLAUDE_FORMAT: ContextFormat = ContextFormat {
    parse: claude_reading,
    locate: claude_transcript,
    window: claude::resolve,
};

pub(crate) const CODEX_FORMAT: ContextFormat = ContextFormat {
    parse: codex_reading,
    locate: codex_transcript,
    window: transcript_window,
};

pub(crate) const GEMINI_FORMAT: ContextFormat = ContextFormat {
    parse: gemini::reading,
    locate: gemini::locate,
    window: gemini::window,
};

pub(crate) const ANTIGRAVITY_FORMAT: ContextFormat = ContextFormat {
    parse: antigravity::reading,
    locate: antigravity::locate,
    window: antigravity::window,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Windows {
    pub size: u64,
    pub model: Option<u64>,
    pub compact_at: Option<u64>,
}

fn transcript_window(reading: &Reading, _: &Source) -> Option<Windows> {
    reading.window_from_transcript.map(|size| Windows {
        size,
        model: None,
        compact_at: None,
    })
}

pub(crate) struct Source {
    pub agent: AgentId,
    pub format: &'static ContextFormat,
    pub session_id: String,
    pub cwd: PathBuf,
    pub hinted: Option<PathBuf>,
    pub launch_model: Option<String>,
    pub launch_args: Vec<String>,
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
            let launch = crate::agent::Launch {
                session: None,
                model: agent.model.as_deref(),
                effort: agent.effort.as_deref(),
                prompt: None,
                system_prompt: None,
            };
            let launch_args = crate::agent::terminal(agent.kind)
                .map(|t| t.command(&launch, env::var(env::AGENT_CMD).as_deref()).1)
                .unwrap_or_default();
            let worktree = daemon
                .store
                .get_worktree(&agent.worktree_id)
                .ok()
                .flatten()?;
            let cwd = crate::workspace_worktree::launch_dir(&daemon.store, &worktree);
            Some(Source {
                agent: id.clone(),
                format,
                session_id: agent.session_id.clone()?,
                cwd,
                hinted: daemon.transcript_path(id),
                launch_model: agent.model.clone(),
                launch_args,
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
    pub used: u64,
    pub window_from_transcript: Option<u64>,
    pub model: Option<String>,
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
                if let Some(windows) = (source.format.window)(reading, source) {
                    out.insert(
                        source.agent.clone(),
                        ContextFill {
                            used: reading.used,
                            size: windows.size,
                            window: windows.model,
                            compact_at: windows.compact_at,
                        },
                    );
                }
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
    use crate::agent::claude::window::{claude_window, learn_claude_window, windows, Inputs};
    use std::path::Path;

    struct Launched<'a> {
        model: &'a str,
        env: &'a [(&'a str, &'a str)],
        args: &'a [&'a str],
        cwd: &'a Path,
        user_dir: &'a Path,
    }

    fn effective(launched: Launched) -> Windows {
        let env = |name: &str| {
            launched
                .env
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        };
        let args: Vec<String> = launched.args.iter().map(|a| a.to_string()).collect();
        windows(&Inputs {
            transcript_model: Some(launched.model),
            launch_model: None,
            used: 162_399,
            env: &env,
            args: &args,
            cwd: launched.cwd,
            user_dir: Some(launched.user_dir),
            managed: &[],
        })
    }

    fn settings(dir: &Path, json: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("settings.json"), json).unwrap();
    }

    #[test]
    fn a_terminal_claude_measures_against_its_auto_compact_window() {
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let (user_dir, cwd) = (home.path().join(".claude"), project.path());
        let opus = |env: &'static [(&'static str, &'static str)]| {
            effective(Launched {
                model: "claude-opus-5-5",
                env,
                args: &[],
                cwd,
                user_dir: &user_dir,
            })
        };

        assert_eq!(
            opus(&[]),
            Windows {
                size: 400_000,
                model: Some(1_000_000),
                compact_at: Some(367_000)
            },
            "a native 1M model with nothing set compacts at auto, 400K"
        );
        assert_eq!(
            opus(&[("CLAUDE_CODE_DISABLE_1M_CONTEXT", "1")]).size,
            200_000
        );

        settings(&user_dir, r#"{"autoCompactWindow": 350000}"#);
        assert_eq!(
            opus(&[]),
            Windows {
                size: 350_000,
                model: Some(1_000_000),
                compact_at: Some(317_000)
            }
        );
        assert_eq!(
            opus(&[("CLAUDE_CODE_AUTO_COMPACT_WINDOW", "500k")]).size,
            500_000
        );
        assert_eq!(
            opus(&[("CLAUDE_CODE_AUTO_COMPACT_WINDOW", "50000")]).size,
            350_000,
            "a value under 100K is ignored"
        );
        assert_eq!(
            effective(Launched {
                model: "claude-opus-5-5",
                env: &[],
                args: &["--autocompact", "600000"],
                cwd,
                user_dir: &user_dir,
            })
            .size,
            600_000
        );

        settings(
            &user_dir,
            r#"{"autoCompactWindow": 350000, "modelSettings": {"claude-opus-5-5": {"autoCompactWindow": 450000}}}"#,
        );
        assert_eq!(opus(&[]).size, 450_000, "modelSettings beats top level");

        settings(&cwd.join(".claude"), r#"{"autoCompactWindow": 300000}"#);
        std::fs::write(
            cwd.join(".claude").join("settings.local.json"),
            r#"{"autoCompactWindow": 250000}"#,
        )
        .unwrap();
        assert_eq!(opus(&[]).size, 250_000, "project local beats user");

        settings(&user_dir, r#"{"autoCompactEnabled": false}"#);
        std::fs::remove_dir_all(cwd.join(".claude")).unwrap();
        assert_eq!(
            opus(&[]),
            Windows {
                size: 1_000_000,
                model: Some(1_000_000),
                compact_at: None
            }
        );
    }

    #[test]
    fn a_model_without_a_native_long_window_keeps_200k_unless_marked() {
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let user_dir = home.path().join(".claude");
        let size = |model: &str| {
            effective(Launched {
                model,
                env: &[],
                args: &[],
                cwd: project.path(),
                user_dir: &user_dir,
            })
            .size
        };
        assert_eq!(size("claude-opus-4-6[1m]"), 1_000_000);
        assert_eq!(size("claude-sonnet-4-5-20250929"), 200_000);
        assert_eq!(size("claude-opus-4-7"), 400_000);
        assert_eq!(size("claude-haiku-5-5"), 400_000);
    }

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
            1_000_000
        );
        assert_eq!(
            claude_window(Some("claude-sonnet-4-5"), Some("sonnet"), 106_452),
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
            launch_args: Vec::new(),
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
                size: 400_000,
                window: Some(1_000_000),
                compact_at: Some(367_000)
            })
        );
        std::fs::write(&path, format!("{}\n{}\n", call(10), call(7))).unwrap();
        assert_eq!(
            fill(),
            Some(ContextFill {
                used: 7,
                size: 400_000,
                window: Some(1_000_000),
                compact_at: Some(367_000)
            })
        );

        let (reading, consumed) = last_reading(b"tail of a cut line\n{}\n", true, claude_reading);
        assert_eq!((reading, consumed), (None, 22));
    }
}
