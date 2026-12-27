mod capture;
use crate::{agent, registry::Daemon};
use berth_core::{AgentId, AgentKind, ModelTokens, TokenUsage};
pub(crate) use capture::capture;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

mod meters;
mod sources;

pub(crate) use meters::{ANTIGRAVITY, CLAUDE, CODEX, GROK};

pub(crate) struct Meter {
    profile_home: fn(&str) -> Option<PathBuf>,
    locate: fn(&AgentTranscript, &str) -> Option<PathBuf>,
    reader: Reader,
    capture: capture::Capture,
    root: HistoryRoot,
}

enum HistoryRoot {
    SharedSessions,
    Synced(&'static str),
    Project,
}

enum Reader {
    Lines(fn(&mut Cursor, &[u8])),
    Snapshot(fn(&mut Cursor, &[u8]) -> bool),
}

/// What the tailer needs to find and attribute one conversation.
pub(crate) struct AgentTranscript {
    pub agent: AgentId,
    pub kind: AgentKind,
    /// Where the session runs (its worktree's path).
    pub cwd: PathBuf,
    pub home: PathBuf,
    pub profile: Option<String>,
    /// CLI session id; None until the first hook lands.
    pub session_id: Option<String>,
    pub hinted: Option<PathBuf>,
}

pub(crate) fn transcript_of(daemon: &Daemon, id: &AgentId) -> Option<AgentTranscript> {
    let agent = daemon.store.get_agent(id).ok().flatten()?;
    let provider = agent.acp_provider.as_deref();
    let kind = agent.kind.of_chat_row(provider);
    let home = agent::of(kind).meter?.home(kind, provider)?;
    let cwd = daemon
        .store
        .get_worktree(&agent.worktree_id)
        .ok()
        .flatten()
        .map(|w| crate::workspace_worktree::launch_dir(&daemon.store, &w))?;
    Some(AgentTranscript {
        agent: id.clone(),
        kind,
        home,
        profile: provider
            .filter(|id| berth_core::AgentKind::is_named_profile(id))
            .map(str::to_owned),
        cwd,
        session_id: agent.session_id.clone(),
        hinted: daemon.transcript_path(id),
    })
}

#[derive(Default)]
pub(crate) struct UsageTailer {
    by_agent: HashMap<AgentId, Cursor>,
}

#[derive(Default)]
struct Cursor {
    session_id: String,
    kind: AgentKind,
    home: PathBuf,
    path: PathBuf,
    offset: u64,
    modified: Option<std::time::SystemTime>,
    anchor: Option<(usize, u64)>,
    total: TokenUsage,
    title: Option<String>,
    counted: HashSet<Evidence>,
    previous: Option<meters::Counts>,
    model: Option<String>,
    effort: Option<String>,
    partial: bool,
    omitted: bool,
    missing: bool,
    pending: bool,
    reasoning: (u64, u64),
}

#[derive(Hash, Eq, PartialEq)]
enum Evidence {
    Message(Box<str>),
    Step(u64),
    Counter,
    Turn(u64),
    Unidentified,
}

impl Cursor {
    fn record(
        &mut self,
        evidence: Evidence,
        model: Option<String>,
        amount: ModelTokens,
        reasoning: Option<u64>,
    ) {
        if [
            amount.input,
            amount.output,
            amount.cache_read,
            amount.cache_write_5m,
            amount.cache_write_1h,
        ]
        .iter()
        .any(|&v| v > u32::MAX as u64)
        {
            self.missing = true;
            return;
        }
        let model = model.filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && !s.starts_with("sk-")
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.:/+@[]()".contains(&c))
        });
        self.partial |= model.is_none()
            || model.as_deref() == Some("unknown")
            || reasoning.is_some_and(|tokens| tokens > amount.output);
        let mut model = model.as_deref().unwrap_or("unknown");
        if self.total.by_model.len() >= 64 && !self.total.by_model.iter().any(|m| m.model == model)
        {
            self.partial = true;
            model = "unknown";
        }
        match evidence {
            Evidence::Unidentified => self.omitted |= amount != ModelTokens::default(),
            Evidence::Counter => (),
            _ => {
                if amount != ModelTokens::default() && !self.counted.insert(evidence) {
                    return;
                }
            }
        }
        self.total.add(model, &amount);
    }
}

#[derive(Default)]
pub(crate) struct Sweep {
    pub tokens: HashMap<AgentId, TokenUsage>,
    pub sessions: HashMap<AgentId, String>,
    pub titles: Vec<(AgentId, String)>,
    pub partial: HashSet<AgentId>,
    pub incomplete: HashSet<AgentId>,
    pub replacements: HashSet<AgentId>,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

impl UsageTailer {
    pub(crate) fn sweep(&mut self, agents: &[AgentTranscript]) -> Sweep {
        let mut out = Sweep::default();
        for agent in agents {
            let Some(meter) = agent::of(agent.kind).meter else {
                continue;
            };
            let Some(sid) = agent.session_id.as_deref().filter(|id| valid_id(id)) else {
                continue;
            };
            let cursor = self.by_agent.entry(agent.agent.clone()).or_default();
            if cursor.session_id != sid
                || cursor.kind != agent.kind
                || cursor.home != agent.home
                || !cursor.path.is_file()
            {
                let Some(path) = (meter.locate)(agent, sid) else {
                    continue;
                };
                *cursor = Cursor {
                    session_id: sid.to_owned(),
                    kind: agent.kind,
                    home: agent.home.clone(),
                    path,
                    ..Default::default()
                };
            }
            let Some(path) = sources::scoped(meter, agent, &cursor.path) else {
                continue;
            };
            let Ok(Some(len)) = advance(cursor, &path, &meter.reader) else {
                continue;
            };
            let interrupted = cursor.missing || cursor.pending;
            if cursor.omitted && !interrupted && cursor.offset == len {
                out.replacements.insert(agent.agent.clone());
            }
            let incomplete = interrupted || cursor.omitted;
            if incomplete {
                out.incomplete.insert(agent.agent.clone());
            }
            if cursor.partial || incomplete {
                out.partial.insert(agent.agent.clone());
            }
            if let Some(title) = &cursor.title {
                out.titles.push((agent.agent.clone(), title.clone()));
            }
            if !cursor.total.by_model.is_empty() {
                out.tokens.insert(agent.agent.clone(), cursor.total.clone());
            }
            if incomplete || !cursor.total.by_model.is_empty() {
                out.sessions
                    .insert(agent.agent.clone(), cursor.session_id.clone());
            }
        }
        self.by_agent
            .retain(|id, _| agents.iter().any(|a| &a.agent == id));
        out
    }
}

fn anchor(bytes: &[u8]) -> (usize, u64) {
    use std::hash::{Hash, Hasher};
    let tail = &bytes[bytes.len().saturating_sub(4096)..];
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    tail.hash(&mut hasher);
    (tail.len(), hasher.finish())
}

fn advance(cursor: &mut Cursor, path: &Path, reader: &Reader) -> std::io::Result<Option<u64>> {
    let mut file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    let len = meta.len();
    let modified = meta.modified().ok();
    let mut restart = len < cursor.offset || len == cursor.offset && modified != cursor.modified;
    if let Some((size, hash)) = cursor.anchor.filter(|_| !restart) {
        file.seek(SeekFrom::Start(cursor.offset - size as u64))?;
        let mut previous = vec![0; size];
        file.read_exact(&mut previous)?;
        restart = anchor(&previous) != (size, hash);
    }
    if !restart && len == cursor.offset && modified.is_some() {
        return Ok(Some(len));
    }
    if restart || matches!(reader, Reader::Snapshot(_)) {
        *cursor = Cursor {
            session_id: std::mem::take(&mut cursor.session_id),
            path: std::mem::take(&mut cursor.path),
            home: std::mem::take(&mut cursor.home),
            kind: cursor.kind,
            ..Default::default()
        };
    }
    file.seek(SeekFrom::Start(cursor.offset))?;
    const LIMIT: u64 = 128 * 1024 * 1024;
    if len - cursor.offset > LIMIT {
        return Ok(None);
    }
    let mut chunk = Vec::new();
    file.take(len - cursor.offset).read_to_end(&mut chunk)?;
    let consumed = match reader {
        Reader::Lines(parse) => tally(cursor, &chunk, *parse),
        Reader::Snapshot(parse) => {
            if !parse(cursor, &chunk) {
                return Ok(None);
            }
            chunk.len()
        }
    };
    if consumed > 0 {
        cursor.anchor = Some(anchor(&chunk[..consumed]));
        cursor.offset += consumed as u64;
    }
    cursor.modified = modified;
    Ok(Some(len))
}

fn tally(cursor: &mut Cursor, chunk: &[u8], parse: fn(&mut Cursor, &[u8])) -> usize {
    let Some(last) = chunk.iter().rposition(|b| *b == b'\n') else {
        return 0;
    };
    for line in chunk[..last].split(|b| *b == b'\n') {
        parse(cursor, line);
    }
    last + 1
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
        let consumed = tally(&mut cursor, chunk.as_bytes(), meters::claude);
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
            meters::claude,
        );
        assert_eq!(consumed, 0);
        assert!(cursor.total.by_model.is_empty());
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }

    fn agent_at(path: &Path, session_id: &str) -> AgentTranscript {
        AgentTranscript {
            agent: AgentId("a1".into()),
            kind: AgentKind::Claude,
            cwd: PathBuf::from("/nowhere"),
            profile: None,
            home: path.ancestors().nth(3).unwrap().to_owned(),
            session_id: Some(session_id.into()),
            hinted: Some(path.to_path_buf()),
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
        let path = dir.path().join("projects/p").join("session.jsonl");
        let agents = [agent_at(&path, "session")];
        let agent = &agents[0].agent;
        let mut tailer = UsageTailer::default();
        let zero = message("a", 0);
        let first = message("a", 10);
        let other = message("b", 10);
        let mut text = format!("{zero}\n");
        write(&path, &text);
        assert!(tailer.sweep(&agents).tokens.is_empty());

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
        let path = dir.path().join("projects/p/session.jsonl");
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
        let path = dir.path().join("projects/p").join(format!("{sid}.jsonl"));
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
        let path2 = dir.path().join("projects/p").join(format!("{sid2}.jsonl"));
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
        let empty = dir.path().join("projects/p").join(format!("{sid}.jsonl"));
        write(&empty, "");

        let mut tailer = UsageTailer::default();
        assert!(tailer.sweep(&[agent_at(&empty, sid)]).tokens.is_empty());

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
        let path = dir.path().join("projects/p").join(format!("{sid}.jsonl"));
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

#[cfg(test)]
mod native_tests;
