//! Claude token spend, read out of the CLI's own transcripts.
//!
//! The daemon never sees usage data any other way: hook payloads carry no
//! token fields, and nothing else on the machine records what a turn cost
//! (`stats-cache.json` has a `costUSD` and it is 0 on a subscription plan).
//! So this tails each live Claude session's `~/.claude/projects/<slug>/
//! <session-id>.jsonl`, summing `message.usage` over the assistant lines,
//! reading only the bytes appended since the last pass.
//!
//! `usage.iterations[]` repeats the same numbers a second time,
//! and the flat `cache_creation_input_tokens` repeats what the nested
//! `cache_creation` object splits into tiers. Only the top-level fields
//! below are read.
//!
//! The same pass picks up the title a user gives the conversation with
//! Claude's `/rename` (a `custom-title` line), since it already reads every
//! appended byte.

mod capture;
pub(crate) use capture::capture;

use crate::{agent, registry::Daemon};
use berth_core::model_access::usage::UsageBuckets;
use berth_core::{AgentId, AgentKind, ModelTokens, TokenUsage};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// What the tailer needs to find and attribute one conversation.
pub(crate) struct AgentTranscript {
    pub agent: AgentId,
    pub kind: AgentKind,
    /// Where the session runs (its worktree's path).
    pub cwd: PathBuf,
    /// CLI session id; None until the first hook lands.
    pub session_id: Option<String>,
    pub hinted: Option<PathBuf>,
    pub projects: Option<PathBuf>,
}

pub(crate) fn transcript_of(daemon: &Daemon, id: &AgentId) -> Option<AgentTranscript> {
    let agent = daemon.store.get_agent(id).ok().flatten()?;
    let kind = agent.kind.of_chat_row(agent.acp_provider.as_deref());
    if !agent::transcripts(kind) {
        return None;
    }
    let cwd = daemon
        .store
        .get_worktree(&agent.worktree_id)
        .ok()
        .flatten()
        .map(|w| crate::workspace_worktree::launch_dir(&daemon.store, &w))?;
    Some(AgentTranscript {
        agent: id.clone(),
        kind,
        cwd,
        session_id: agent.session_id.clone(),
        hinted: daemon.transcript_path(id),
        projects: crate::orphans::projects_dir(agent.acp_provider.as_deref()),
    })
}

/// Stateful, single-owner tailer. One instance, owned by the daemon's
/// sampler loop — the byte offsets only mean anything in sequence.
#[derive(Default)]
pub(crate) struct UsageTailer {
    /// Keyed by agent, never by path: a Resume gives a new session id and
    /// so a new path, and that is a *different* conversation whose total
    /// starts at zero. Keying by path would both leak an entry per
    /// conversation for the daemon's life and carry the old total over.
    by_agent: HashMap<AgentId, Cursor>,
}

/// Where one conversation has been read to, and what it came to.
#[derive(Default)]
struct Cursor {
    session_id: String,
    projects: Option<PathBuf>,
    path: PathBuf,
    offset: u64,
    total: TokenUsage,
    counted_messages: HashSet<Box<str>>,
    /// The last `/rename` title seen. Claude re-appends the same line all
    /// the time and a new cursor re-reads old ones, so this is the name the
    /// conversation holds, not news of a rename: the store tells the two
    /// apart (`Store::adopt_cli_title`).
    title: Option<String>,
}

#[derive(Default)]
pub(crate) struct Sweep {
    pub tokens: HashMap<AgentId, TokenUsage>,
    pub sessions: HashMap<AgentId, String>,
    /// The `/rename` title each measured conversation holds, if any.
    pub titles: Vec<(AgentId, String)>,
}

impl UsageTailer {
    /// One pass, reading only the bytes appended since the last one.
    /// Blocking; call via spawn_blocking.
    ///
    /// An agent absent from `tokens` was **not measured** — a Codex
    /// session, one with no session id yet, or one whose transcript
    /// could not be located. Never read that as zero. An agent measured
    /// with nothing spent is present with an empty `by_model`.
    pub(crate) fn sweep(&mut self, agents: &[AgentTranscript]) -> Sweep {
        let mut out = Sweep::default();
        for agent in agents {
            if !agent::transcripts(agent.kind) {
                continue;
            }
            let Some(session_id) = agent.session_id.as_deref() else {
                continue;
            };
            // A resume replaced the conversation: drop what the old one
            // came to rather than keep adding to it.
            let stale = self
                .by_agent
                .get(&agent.agent)
                .is_some_and(|c| c.session_id != session_id || c.projects != agent.projects);
            if stale {
                self.by_agent.remove(&agent.agent);
            }
            if !self.by_agent.contains_key(&agent.agent) {
                // Resolution is the expensive step, so it happens once per
                // conversation and the answer lives in the cursor.
                let Some(path) = resolve(agent, session_id) else {
                    continue;
                };
                self.by_agent.insert(
                    agent.agent.clone(),
                    Cursor {
                        session_id: session_id.to_string(),
                        projects: agent.projects.clone(),
                        path,
                        ..Cursor::default()
                    },
                );
            }
            let cursor = self.by_agent.get_mut(&agent.agent).expect("just inserted");
            if !advance(cursor) {
                continue;
            }
            out.tokens.insert(agent.agent.clone(), cursor.total.clone());
            out.sessions
                .insert(agent.agent.clone(), cursor.session_id.clone());
            if let Some(title) = &cursor.title {
                out.titles.push((agent.agent.clone(), title.clone()));
            }
        }
        // Agents that went away take their cursors with them.
        self.by_agent
            .retain(|id, _| agents.iter().any(|a| &a.agent == id));
        out
    }
}

/// Cheapest and most authoritative first. The hint has to name this
/// session's id to be used: it is the *last* path the hooks reported, and
/// a resume moves on before the next hook lands.
fn resolve(agent: &AgentTranscript, session_id: &str) -> Option<PathBuf> {
    let root = agent.projects.as_deref()?;
    approved_path(agent, session_id).or_else(|| {
        let path = crate::orphans::find_transcript_under(root, session_id)?;
        inside(root, &path, session_id)
    })
}

fn approved_path(agent: &AgentTranscript, session_id: &str) -> Option<PathBuf> {
    if !valid_id(session_id) {
        return None;
    }
    let root = agent.projects.as_deref()?;
    if let Some(hint) = agent.hinted.as_deref() {
        if let Some(path) = inside(root, hint, session_id) {
            return Some(path);
        }
    }
    let slug = crate::orphans::slug(&berth_core::paths::canonical_or_raw(&agent.cwd));
    inside(
        root,
        &root.join(slug).join(format!("{session_id}.jsonl")),
        session_id,
    )
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn inside(root: &Path, path: &Path, session: &str) -> Option<PathBuf> {
    let canonical = root.canonicalize().ok()?;
    let parent = path.parent()?.parent()?;
    if parent != root && parent != canonical && parent != berth_core::paths::canonical_or_raw(root)
    {
        return None;
    }
    let root = canonical;
    let path = path.canonicalize().ok()?;
    (path.parent()?.parent()? == root
        && path.file_name()? == std::ffi::OsStr::new(&format!("{session}.jsonl"))
        && path.is_file())
    .then_some(path)
}

/// Read whatever was appended and fold it into the running total. Returns
/// whether the file could be read at all — a false is "not measured", which
/// is not the same as a total of zero.
fn advance(cursor: &mut Cursor) -> bool {
    let Ok(mut file) = std::fs::File::open(&cursor.path) else {
        // Claude creates the transcript at session start, so this means the
        // path is wrong, not that nothing was spent.
        return false;
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return false;
    };
    if len < cursor.offset {
        // A transcript is append-only, so a shrink means a different file
        // now sits at that path (a `/clear`, a compaction rewrite).
        cursor.offset = 0;
        cursor.total = TokenUsage::default();
        cursor.counted_messages = HashSet::new();
    }
    if len == cursor.offset {
        return true;
    }
    if file.seek(SeekFrom::Start(cursor.offset)).is_err() {
        return false;
    }
    let mut chunk = Vec::new();
    if file.read_to_end(&mut chunk).is_err() {
        return false;
    }
    let consumed = tally(cursor, &chunk);
    cursor.offset += consumed as u64;
    true
}

fn tally(cursor: &mut Cursor, chunk: &[u8]) -> usize {
    let Some(last) = chunk.iter().rposition(|b| *b == b'\n') else {
        return 0;
    };
    let consumed = last + 1;
    for line in chunk[..consumed].split(|b| *b == b'\n') {
        // A malformed line is skipped, not fatal: the fail-soft posture the
        // other transcript reader already takes.
        let Ok(entry) = serde_json::from_slice::<Entry>(line) else {
            continue;
        };
        if entry.r#type == "custom-title" {
            if let Some(t) = entry.custom_title.filter(|t| !t.trim().is_empty()) {
                cursor.title = Some(t);
            }
            continue;
        }
        let Some(Measurement { id, model, usage }) = entry.measurement() else {
            continue;
        };
        let Some(tokens) = usage.into_tokens() else {
            continue;
        };
        if let Some(id) = id {
            if tokens != ModelTokens::default() && !cursor.counted_messages.insert(id) {
                continue;
            }
        }
        cursor.total.add(&model, &tokens);
    }
    consumed
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    timestamp: Option<String>,
    session_id: Option<String>,
    agent_id: Option<String>,
    is_sidechain: Option<bool>,
    #[serde(default)]
    r#type: String,
    message: Option<Message>,
    custom_title: Option<String>,
}

struct Measurement {
    id: Option<Box<str>>,
    model: String,
    usage: Usage,
}

impl Entry {
    fn measurement(self) -> Option<Measurement> {
        if self.r#type != "assistant" {
            return None;
        }
        let message = self.message?;
        let model = message.model.filter(|m| m != "<synthetic>")?;
        Some(Measurement {
            id: message.id.filter(|id| !id.trim().is_empty()),
            model,
            usage: message.usage?,
        })
    }
}

#[derive(Deserialize)]
struct Message {
    id: Option<Box<str>>,
    model: Option<String>,
    usage: Option<Usage>,
}

fn present_count<'de, D: serde::Deserializer<'de>>(field: D) -> Result<Option<u64>, D::Error> {
    u64::deserialize(field).map(Some)
}

#[derive(Deserialize)]
struct Usage {
    #[serde(default, deserialize_with = "present_count")]
    input_tokens: Option<u64>,
    #[serde(default, deserialize_with = "present_count")]
    output_tokens: Option<u64>,
    #[serde(default, deserialize_with = "present_count")]
    cache_read_input_tokens: Option<u64>,
    /// Present on older lines only, and superseded by `cache_creation`
    /// when both are there — the two report the same total.
    #[serde(default, deserialize_with = "present_count")]
    cache_creation_input_tokens: Option<u64>,
    cache_creation: Option<CacheCreation>,
    output_tokens_details: Option<OutputDetails>,
}

#[derive(Deserialize)]
struct CacheCreation {
    #[serde(default, deserialize_with = "present_count")]
    ephemeral_5m_input_tokens: Option<u64>,
    #[serde(default, deserialize_with = "present_count")]
    ephemeral_1h_input_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct OutputDetails {
    thinking_tokens: Option<u64>,
}

impl Usage {
    fn buckets(self) -> UsageBuckets {
        let (cache_write_5m, cache_write_1h) = match self.cache_creation {
            Some(c) => (c.ephemeral_5m_input_tokens, c.ephemeral_1h_input_tokens),
            None => (self.cache_creation_input_tokens, None),
        };
        UsageBuckets {
            input: self.input_tokens,
            output: self.output_tokens,
            cache_read: self.cache_read_input_tokens,
            cache_write_5m,
            cache_write_1h,
            reasoning: self.output_tokens_details.and_then(|d| d.thinking_tokens),
        }
    }

    fn into_tokens(self) -> Option<ModelTokens> {
        let legacy = self.cache_creation.is_none();
        let b = self.buckets();
        let counts = [
            b.input,
            b.output,
            b.cache_read,
            b.cache_write_5m,
            if legacy { Some(0) } else { b.cache_write_1h },
        ];
        if counts.contains(&None) && counts.iter().flatten().all(|&count| count == 0) {
            return None;
        }
        Some(ModelTokens {
            model: String::new(),
            input: b.input.unwrap_or_default(),
            output: b.output.unwrap_or_default(),
            cache_read: b.cache_read.unwrap_or_default(),
            cache_write_5m: b.cache_write_5m.unwrap_or_default(),
            cache_write_1h: b.cache_write_1h.unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn assistant(model: &str, input: u64, output: u64, cache: &str) -> String {
        format!(
            r#"{{"type":"assistant","message":{{"model":"{model}","usage":{{"input_tokens":{input},"output_tokens":{output},"cache_read_input_tokens":7,{cache}}}}}}}"#
        )
    }

    const NESTED: &str = r#""cache_creation_input_tokens":300,"cache_creation":{"ephemeral_5m_input_tokens":100,"ephemeral_1h_input_tokens":200}"#;
    const LEGACY: &str = r#""cache_creation_input_tokens":50"#;

    fn tokens_of<'a>(usage: &'a TokenUsage, model: &str) -> &'a ModelTokens {
        usage
            .by_model
            .iter()
            .find(|m| m.model == model)
            .unwrap_or_else(|| panic!("no entry for {model} in {:?}", usage.by_model))
    }

    /// The field names Claude Code writes, and the partial-line rule that
    /// makes tailing an actively-appended file correct.
    #[test]
    fn tallies_assistant_usage_and_stops_before_a_partial_line() {
        let mut chunk = String::new();
        chunk.push_str(&assistant("claude-opus-5", 10, 20, NESTED));
        chunk.push('\n');
        chunk.push_str(&assistant("claude-opus-5", 1, 2, LEGACY));
        chunk.push('\n');
        chunk.push_str(&assistant("<synthetic>", 999, 999, LEGACY));
        chunk.push('\n');
        chunk.push_str(r#"{"type":"user","message":{"role":"user"}}"#);
        chunk.push('\n');
        chunk.push_str("{not json at all");
        chunk.push('\n');
        let complete = chunk.len();
        // Half an appended line, as a live transcript routinely ends.
        chunk.push_str(&assistant("claude-opus-5", 500, 500, LEGACY)[..20]);

        let mut cursor = Cursor::default();
        let consumed = tally(&mut cursor, chunk.as_bytes());
        let usage = cursor.total;
        assert_eq!(consumed, complete, "a partial line must not be consumed");
        assert_eq!(usage.by_model.len(), 1, "synthetic and user lines counted");
        let opus = tokens_of(&usage, "claude-opus-5");
        assert_eq!(opus.input, 11);
        assert_eq!(opus.output, 22);
        assert_eq!(opus.cache_read, 14);
        // The nested split wins over the flat field on the first line; the
        // second has only the flat one, which is a 5m write.
        assert_eq!(opus.cache_write_5m, 150);
        assert_eq!(opus.cache_write_1h, 200);
    }

    #[test]
    fn a_chunk_with_no_newline_consumes_nothing() {
        let mut cursor = Cursor::default();
        let consumed = tally(
            &mut cursor,
            assistant("claude-opus-5", 1, 1, LEGACY).as_bytes(),
        );
        assert_eq!(consumed, 0);
        assert!(cursor.total.by_model.is_empty());
    }

    fn write(path: &Path, text: &str) {
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }

    fn agent_at(path: &Path, session_id: &str) -> AgentTranscript {
        AgentTranscript {
            agent: AgentId("a1".into()),
            kind: AgentKind::Claude,
            cwd: PathBuf::from("/nowhere"),
            session_id: Some(session_id.into()),
            hinted: Some(path.to_path_buf()),
            projects: path.parent().and_then(Path::parent).map(Path::to_owned),
        }
    }

    fn message(id: &str, input: u64) -> String {
        format!(
            r#"{{"type":"assistant","message":{{"id":"{id}","model":"m","usage":{{"input_tokens":{input}}}}}}}"#
        )
    }

    #[test]
    fn only_the_first_positive_usage_counts_across_sweeps_and_on_replay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let agents = [agent_at(&path, "session")];
        let agent = &agents[0].agent;
        let mut tailer = UsageTailer::default();
        let zero = message("a", 0);
        let first = message("a", 10);
        let other = message("b", 10);
        let mut text = format!("{zero}\n");
        write(&path, &text);
        assert!(tailer.sweep(&agents).tokens[agent].by_model.is_empty());

        text.push_str(&format!("{first}\n{first}\n{zero}\n"));
        write(&path, &text);
        assert_eq!(
            tokens_of(&tailer.sweep(&agents).tokens[agent], "m").input,
            10
        );

        text.push_str(&format!("{}\n{other}", message("a", 99)));
        write(&path, &text);
        assert_eq!(
            tokens_of(&tailer.sweep(&agents).tokens[agent], "m").input,
            10
        );

        text.push('\n');
        write(&path, &text);
        let total = tailer.sweep(&agents).tokens;
        assert_eq!(tokens_of(&total[agent], "m").input, 20);
        assert_eq!(UsageTailer::default().sweep(&agents).tokens, total);
    }

    #[test]
    fn explicit_zeros_reach_stored_usage_without_reserving_the_message_id() {
        use crate::registry::tests::{seed_agent, seed_projects, seed_worktree, test_daemon};
        use crate::usage_store;

        let daemon = test_daemon();
        seed_projects(&daemon, &["p"]);
        seed_worktree(&daemon, "p", "w", "/tmp/p", true);
        seed_agent(&daemon, "a1", "w", Some("session"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let agents = [agent_at(&path, "session")];
        let mut tailer = UsageTailer::default();
        let rows = [
            r#"{"type":"assistant","message":{"id":"a","model":"m","usage":{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation":{"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":0}}}}"#,
            r#"{"type":"assistant","message":{"model":"legacy","usage":{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
            r#"{"type":"assistant","message":{"model":"partial","usage":{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation":{"ephemeral_5m_input_tokens":0}}}}"#,
            r#"{"type":"assistant","message":{"id":"a","model":"m","usage":{"input_tokens":12,"output_tokens":null}}}"#,
            r#"{"type":"assistant","message":{"model":"legacy","usage":{"input_tokens":12,"cache_creation_input_tokens":null}}}"#,
            r#"{"type":"assistant","message":{"model":"m","usage":{"input_tokens":12,"cache_creation":{"ephemeral_1h_input_tokens":null}}}}"#,
        ]
        .join("\n");
        write(&path, &format!("{rows}\n"));
        let first = tailer.sweep(&agents);
        assert_eq!(first.tokens[&agents[0].agent].by_model.len(), 2);
        usage_store::record(&daemon.store, &first).unwrap();
        let reply =
            usage_store::get(&daemon.store, Some(&agents[0].agent), &Default::default()).unwrap();
        let reply: serde_json::Value = serde_json::from_str(&reply).unwrap();
        let expected = ["m", "legacy"].map(|model| ModelTokens {
            model: model.into(),
            ..Default::default()
        });
        assert_eq!(reply["agents"][0]["by_model"], serde_json::json!(expected));

        let next = message("a", 9);
        write(&path, &format!("{rows}\n{next}\n{next}\n"));
        let second = tailer.sweep(&agents);
        assert_eq!(tokens_of(&second.tokens[&agents[0].agent], "m").input, 9);
    }

    /// The three state transitions that decide whether a total is right:
    /// a grown file adds only its tail, a shrunk one starts over, and a
    /// resume is a different conversation.
    #[test]
    fn sweeps_are_incremental_and_reset_on_a_new_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let sid = "11111111-1111-1111-1111-111111111111";
        let path = dir.path().join(format!("{sid}.jsonl"));
        let first_row = message("a", 10);
        write(&path, &format!("{first_row}\n{first_row}\n"));

        let mut tailer = UsageTailer::default();
        let agents = [agent_at(&path, sid)];
        let first = tailer.sweep(&agents);
        assert_eq!(
            tokens_of(&first.tokens[&AgentId("a1".into())], "m").input,
            10
        );

        // Grown: the tail only, not the whole file again.
        write(
            &path,
            &format!(
                "{first_row}\n{first_row}\n{}\n{}\n{}\n{}\n",
                assistant("m", 1, 0, LEGACY),
                assistant("m", 1, 0, LEGACY),
                message(" ", 2),
                message(" ", 2)
            ),
        );
        let second = tailer.sweep(&agents);
        assert_eq!(
            tokens_of(&second.tokens[&AgentId("a1".into())], "m").input,
            16
        );

        // Shrunk: a different file now sits at that path.
        write(&path, &format!("{}\n", message("a", 3)));
        let third = tailer.sweep(&agents);
        assert_eq!(
            tokens_of(&third.tokens[&AgentId("a1".into())], "m").input,
            3
        );

        // Resumed: a new session id is a new conversation, from zero.
        let sid2 = "22222222-2222-2222-2222-222222222222";
        let path2 = dir.path().join(format!("{sid2}.jsonl"));
        write(&path2, &format!("{}\n", message("a", 1)));
        let fourth = tailer.sweep(&[agent_at(&path2, sid2)]);
        assert_eq!(
            tokens_of(&fourth.tokens[&AgentId("a1".into())], "m").input,
            1
        );
    }

    /// Absent and zero are different facts, and the card renders them
    /// differently.
    #[test]
    fn unmeasurable_agents_are_absent_rather_than_zero() {
        let dir = tempfile::tempdir().unwrap();
        let sid = "33333333-3333-3333-3333-333333333333";
        let empty = dir.path().join(format!("{sid}.jsonl"));
        write(&empty, "");

        let mut tailer = UsageTailer::default();
        let measured = tailer.sweep(&[agent_at(&empty, sid)]);
        assert_eq!(
            measured.tokens[&AgentId("a1".into())],
            TokenUsage::default(),
            "a started conversation with no turn is measured, and spent nothing"
        );

        let no_session = AgentTranscript {
            session_id: None,
            ..agent_at(&empty, sid)
        };
        assert!(tailer.sweep(&[no_session]).tokens.is_empty());

        let codex = AgentTranscript {
            kind: AgentKind::Codex,
            ..agent_at(&empty, sid)
        };
        assert!(tailer.sweep(&[codex]).tokens.is_empty());
    }

    /// Every sweep reports the name the conversation holds, the one already
    /// in the transcript included: a rename made before the first read is
    /// still a rename. Telling news from repeats is the store's job.
    #[test]
    fn reports_the_latest_title_the_transcript_holds() {
        let dir = tempfile::tempdir().unwrap();
        let sid = "44444444-4444-4444-4444-444444444444";
        let path = dir.path().join(format!("{sid}.jsonl"));
        let titled = |t: &str| format!(r#"{{"type":"custom-title","customTitle":"{t}"}}"#);
        let a1 = AgentId("a1".into());
        let mut log = String::new();
        let mut grow = |line: String| {
            log.push_str(&line);
            log.push('\n');
            write(&path, &log);
        };

        let mut tailer = UsageTailer::default();
        grow(assistant("m", 1, 0, LEGACY));
        assert!(tailer.sweep(&[agent_at(&path, sid)]).titles.is_empty());

        grow(titled("Old"));
        let old = [(a1.clone(), "Old".to_string())];
        assert_eq!(tailer.sweep(&[agent_at(&path, sid)]).titles, old);
        assert_eq!(tailer.sweep(&[agent_at(&path, sid)]).titles, old);

        grow(titled("Fix Login"));
        grow(assistant("m", 1, 0, LEGACY));
        let renamed = tailer.sweep(&[agent_at(&path, sid)]);
        assert_eq!(renamed.titles, [(a1.clone(), "Fix Login".to_string())]);

        let mut fresh = UsageTailer::default();
        assert_eq!(
            fresh.sweep(&[agent_at(&path, sid)]).titles,
            [(a1, "Fix Login".to_string())]
        );
    }
}
