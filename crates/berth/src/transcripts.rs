use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use berth_core::acp::{AcpItem, AcpItemAt};
use berth_core::codec::{read_frame, write_frame};
use berth_core::{AgentId, AgentKind, Backend, ClientRequest, ServerEvent};
use berth_transcripts::search::{
    find_conversations_by_session, search_filtered, store, IndexedConversation, SearchFilter,
};
use berth_transcripts::transcript::{
    read_transcript_slice, SliceQuery, SLICE_DEFAULT_LIMIT, SLICE_DEFAULT_MAX_BYTES,
    SLICE_MAX_LIMIT,
};
use serde_json::{json, Value};

use crate::client::{handshake, runtime, try_connect, Connection, ONE_SHOT_REQ_ID};
use crate::sessions::{find_any_session, finish, snapshot};
use crate::triggers::parse_span;

pub use berth_transcripts::search::SEARCHABLE_KINDS;

pub fn parse_searchable_kind(s: &str) -> Result<AgentKind, String> {
    AgentKind::parse(s)
        .filter(|kind| SEARCHABLE_KINDS.contains(kind))
        .ok_or_else(|| {
            format!(
                "unknown kind `{s}`, expected one of {}",
                SEARCHABLE_KINDS
                    .iter()
                    .map(|k| k.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchRequest {
    pub query: Option<String>,
    pub kind: Option<AgentKind>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub session: Option<String>,
    pub since: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TranscriptRequest {
    pub session: String,
    pub kind: Option<AgentKind>,
    pub limit: Option<u32>,
    pub reach: Option<String>,
    pub before: Option<String>,
}

fn since_ms(span: Option<&str>) -> Result<Option<i64>> {
    let Some(span) = span.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let duration = parse_span(span).map_err(anyhow::Error::msg)?;
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0);
    let delta_ms = i64::try_from(duration.as_millis()).unwrap_or(i64::MAX);
    Ok(Some(now_ms.saturating_sub(delta_ms)))
}

pub fn search_in(db_path: &Path, req: &SearchRequest) -> Result<Value> {
    let since_ms = since_ms(req.since.as_deref())?;
    let Some(conn) = store::open_reader(db_path).map_err(anyhow::Error::msg)? else {
        return Ok(json!({
            "ok": true,
            "index_ready": false,
            "indexed": 0,
            "total_files": 0,
            "total": 0,
            "conversations": [],
        }));
    };
    let result = search_filtered(
        &conn,
        &SearchFilter {
            query: req.query.as_deref(),
            kind: req.kind,
            cwd: req.cwd.as_deref(),
            branch: req.branch.as_deref(),
            session: req.session.as_deref(),
            since_ms,
            limit: req.limit.unwrap_or(20),
        },
    )?;
    Ok(json!({
        "ok": true,
        "index_ready": true,
        "indexed": result.indexed,
        "total_files": result.total_files,
        "total": result.total,
        "conversations": result.conversations,
    }))
}

pub fn search(req: &SearchRequest) -> Result<Value> {
    search_in(&berth_core::paths::search_index_db(), req)
}

pub fn run_search(req: SearchRequest) -> Result<()> {
    finish(search(&req))
}

fn pick_indexed(
    query: &str,
    found: Vec<IndexedConversation>,
    kind: Option<AgentKind>,
) -> Result<Option<IndexedConversation>> {
    let filtered: Vec<IndexedConversation> = match kind {
        Some(want) => found
            .into_iter()
            .filter(|c| AgentKind::parse(&c.harness) == Some(want))
            .collect(),
        None => found,
    };
    let mut iter = filtered.into_iter();
    match (iter.next(), iter.next()) {
        (None, _) => Ok(None),
        (Some(one), None) => Ok(Some(one)),
        (Some(first), Some(second)) => {
            let list: Vec<String> = [first, second]
                .into_iter()
                .chain(iter)
                .map(|c| match &c.title {
                    Some(title) => format!("{} {} ({title})", c.harness, c.session),
                    None => format!("{} {}", c.harness, c.session),
                })
                .collect();
            bail!(
                "`{query}` matches several conversations (pass --kind or a longer id): {}",
                list.join(", ")
            )
        }
    }
}

fn read_indexed_file(conv: &IndexedConversation, req: &TranscriptRequest) -> Result<Value> {
    let kind = AgentKind::parse(&conv.harness)
        .with_context(|| format!("unknown agent kind `{}` in search index", conv.harness))?;
    let slice = read_transcript_slice(
        kind,
        Path::new(&conv.path),
        SliceQuery {
            limit: req.limit,
            reach: req.reach.as_deref(),
            before: req.before.as_deref(),
            max_bytes: None,
        },
    )?;
    Ok(json!({
        "ok": true,
        "kind": kind.as_str(),
        "session": conv.session,
        "title": conv.title,
        "cwd": conv.cwd,
        "branch": conv.branch,
        "truncated": slice.truncated,
        "has_earlier": slice.has_earlier,
        "has_later": slice.has_later,
        "messages": slice.messages,
    }))
}

async fn fetch_acp_items(conn: &mut Connection, agent_id: &AgentId) -> Result<Vec<AcpItemAt>> {
    write_frame(
        &mut conn.stream,
        &ClientRequest::AcpTranscript {
            req_id: ONE_SHOT_REQ_ID,
            agent: agent_id.clone(),
            after: 0,
        },
    )
    .await?;
    loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::AcpTranscript { req_id, items, .. }) if req_id == ONE_SHOT_REQ_ID => {
                return Ok(items);
            }
            Some(ServerEvent::Error { req_id, message }) if req_id == Some(ONE_SHOT_REQ_ID) => {
                bail!("{message}");
            }
            Some(_) => {}
            None => bail!("daemon closed the connection before replying"),
        }
    }
}

fn acp_item_to_json(entry: AcpItemAt) -> Option<Value> {
    let key = format!("acp:{}", entry.seq);
    match entry.item {
        AcpItem::User { text, .. } => {
            if text.is_empty() {
                return None;
            }
            Some(json!({
                "key": key,
                "role": "user",
                "text": text,
                "tool": Value::Null,
                "at": Value::Null,
            }))
        }
        AcpItem::Assistant { text } => {
            if text.is_empty() {
                return None;
            }
            Some(json!({
                "key": key,
                "role": "assistant",
                "text": text,
                "tool": Value::Null,
                "at": Value::Null,
            }))
        }
        AcpItem::Tool(tool) => {
            let text = tool.detail.or(tool.output).unwrap_or_default();
            Some(json!({
                "key": key,
                "role": "assistant",
                "text": text,
                "tool": tool.title,
                "at": Value::Null,
            }))
        }
        AcpItem::Thought { .. } | AcpItem::Plan { .. } | AcpItem::Notice { .. } => None,
    }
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

fn slice_acp_messages(
    items: Vec<AcpItemAt>,
    req: &TranscriptRequest,
) -> Result<(Vec<Value>, bool, bool, bool)> {
    let limit = req
        .limit
        .unwrap_or(SLICE_DEFAULT_LIMIT)
        .clamp(1, SLICE_MAX_LIMIT) as usize;
    let max_bytes = SLICE_DEFAULT_MAX_BYTES;
    let mut msgs: Vec<Value> = items.into_iter().filter_map(acp_item_to_json).collect();

    let (mut has_earlier, mut has_later) = if let Some(before_key) = req.before.as_deref() {
        let idx = msgs
            .iter()
            .position(|m| m["key"].as_str() == Some(before_key))
            .with_context(|| format!("message key `{before_key}` not found in transcript"))?;
        msgs.truncate(idx);
        let earlier = if msgs.len() > limit {
            let skip = msgs.len() - limit;
            msgs.drain(..skip);
            true
        } else {
            false
        };
        (earlier, true)
    } else if let Some(reach_key) = req.reach.as_deref() {
        let idx = msgs
            .iter()
            .position(|m| m["key"].as_str() == Some(reach_key))
            .with_context(|| format!("message key `{reach_key}` not found in transcript"))?;
        let half = limit / 2;
        let mut start = idx.saturating_sub(half);
        let end = (start + limit).min(msgs.len());
        if end - start < limit && start > 0 {
            start = end.saturating_sub(limit);
        }
        let earlier = start > 0;
        let later = end < msgs.len();
        msgs.truncate(end);
        msgs.drain(..start);
        (earlier, later)
    } else {
        let earlier = if msgs.len() > limit {
            let skip = msgs.len() - limit;
            msgs.drain(..skip);
            true
        } else {
            false
        };
        (earlier, false)
    };

    let mut sizes: Vec<usize> = msgs.iter().map(|m| m.to_string().len()).collect();
    let mut total: usize = sizes.iter().sum();
    let mut truncated = false;
    let mut target_idx = req
        .reach
        .as_deref()
        .and_then(|key| msgs.iter().position(|m| m["key"].as_str() == Some(key)));

    while total > max_bytes && msgs.len() > 1 {
        truncated = true;
        let drop_front = match target_idx {
            Some(idx) => {
                let dist_front = idx;
                let dist_back = msgs.len() - 1 - idx;
                dist_front > 0 && dist_front >= dist_back
            }
            None => true,
        };
        if drop_front {
            msgs.remove(0);
            total = total.saturating_sub(sizes.remove(0));
            has_earlier = true;
            if let Some(idx) = target_idx.as_mut() {
                *idx -= 1;
            }
        } else {
            msgs.pop();
            total = total.saturating_sub(sizes.pop().unwrap_or(0));
            has_later = true;
        }
    }

    if msgs.len() == 1 && total > max_bytes {
        truncated = true;
        if let Some(text) = msgs[0]["text"].as_str().map(str::to_owned) {
            let overhead = total.saturating_sub(text.len());
            let budget = max_bytes.saturating_sub(overhead + 4);
            msgs[0]["text"] = Value::String(clip_utf8_bytes(&text, budget));
        }
    }

    Ok((msgs, truncated, has_earlier, has_later))
}

async fn read_acp_from_daemon(
    conn: &mut Connection,
    agent_id: &AgentId,
    kind: AgentKind,
    title: Option<String>,
    cwd: Option<String>,
    branch: Option<String>,
    req: &TranscriptRequest,
) -> Result<Value> {
    let items = fetch_acp_items(conn, agent_id).await?;
    let (messages, truncated, has_earlier, has_later) = slice_acp_messages(items, req)?;
    Ok(json!({
        "ok": true,
        "kind": kind.as_str(),
        "session": agent_id.as_str(),
        "title": title,
        "cwd": cwd,
        "branch": branch,
        "truncated": truncated,
        "has_earlier": has_earlier,
        "has_later": has_later,
        "messages": messages,
    }))
}

async fn read_live_session_fallback(
    req: &TranscriptRequest,
    db_path: &Path,
) -> Result<Option<Value>> {
    let Ok(stream) = try_connect().await else {
        return Ok(None);
    };
    let Ok(mut daemon) = handshake(stream).await else {
        return Ok(None);
    };
    let Ok(snap) = snapshot(&mut daemon).await else {
        return Ok(None);
    };
    let Some(agent) = find_any_session(&snap.agents, &req.session)? else {
        return Ok(None);
    };
    if let Some(want) = req.kind {
        if agent.kind != want {
            bail!(
                "session `{}` is a {} session, not {}",
                req.session,
                agent.kind.as_str(),
                want.as_str()
            );
        }
    }
    let wt = snap.worktrees.iter().find(|w| w.id == agent.worktree_id);
    let cwd = wt.map(|w| w.path.display().to_string());
    let branch = wt.map(|w| w.branch.clone());
    if agent.backend == Backend::Chat {
        return read_acp_from_daemon(
            &mut daemon,
            &agent.id,
            agent.kind,
            Some(agent.name.clone()),
            cwd,
            branch,
            req,
        )
        .await
        .map(Some);
    }
    if let Some(sid) = agent.session_id.as_deref() {
        if let Some(conn) = store::open_reader(db_path).map_err(anyhow::Error::msg)? {
            let found = find_conversations_by_session(&conn, sid)?;
            if let Some(conv) = pick_indexed(sid, found, Some(agent.kind))? {
                return read_indexed_file(&conv, req).map(Some);
            }
        }
    }
    bail!(
        "session `{}` ({}) has no indexed transcript yet",
        agent.id.as_str(),
        agent.name
    )
}

pub async fn read(req: &TranscriptRequest) -> Result<Value> {
    if req.reach.is_some() && req.before.is_some() {
        bail!("name either --reach or --before, not both");
    }
    let db_path = berth_core::paths::search_index_db();
    if let Some(conn) = store::open_reader(&db_path).map_err(anyhow::Error::msg)? {
        let found = find_conversations_by_session(&conn, &req.session)?;
        if let Some(conv) = pick_indexed(&req.session, found, req.kind)? {
            if let Some(agent_id) = conv.path.strip_prefix("acp:") {
                let stream = try_connect()
                    .await
                    .context("cannot connect to berth daemon to read ACP transcript")?;
                let mut daemon = handshake(stream).await?;
                let kind = AgentKind::parse(&conv.harness)
                    .ok_or_else(|| anyhow::anyhow!("unknown indexed kind `{}`", conv.harness))?;
                return read_acp_from_daemon(
                    &mut daemon,
                    &AgentId(agent_id.to_owned()),
                    kind,
                    conv.title,
                    conv.cwd,
                    conv.branch,
                    req,
                )
                .await;
            }
            return read_indexed_file(&conv, req);
        }
    }

    if let Some(doc) = read_live_session_fallback(req, &db_path).await? {
        return Ok(doc);
    }

    bail!("no conversation or session matches `{}`", req.session)
}

pub fn run_transcript(req: TranscriptRequest) -> Result<()> {
    let rt = runtime()?;
    finish(rt.block_on(read(&req)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_searchable_kind_accepts_all_five_and_rejects_others() {
        for (raw, expected) in [
            ("claude", AgentKind::Claude),
            ("codex", AgentKind::Codex),
            ("grok", AgentKind::Grok),
            ("antigravity", AgentKind::Antigravity),
            ("acp", AgentKind::Acp),
        ] {
            assert_eq!(parse_searchable_kind(raw).unwrap(), expected);
        }
        assert!(parse_searchable_kind("cursor").is_err());
        assert!(parse_searchable_kind("opencode").is_err());
        assert!(parse_searchable_kind("unknown").is_err());
    }

    #[test]
    fn search_in_returns_index_ready_false_when_db_is_absent() {
        let dir = tempfile::tempdir().unwrap();
        let doc = search_in(&dir.path().join("missing.db"), &SearchRequest::default()).unwrap();
        assert_eq!(
            doc,
            json!({
                "ok": true,
                "index_ready": false,
                "indexed": 0,
                "total_files": 0,
                "total": 0,
                "conversations": [],
            })
        );
    }

    #[test]
    fn slice_acp_messages_supports_tail_reach_and_before() {
        let items: Vec<AcpItemAt> = (1..=6)
            .map(|seq| AcpItemAt {
                seq,
                item: if seq % 2 == 1 {
                    AcpItem::User {
                        text: format!("u-{seq}"),
                        attachments: vec![],
                        rewind: None,
                    }
                } else {
                    AcpItem::Assistant {
                        text: format!("a-{seq}"),
                    }
                },
            })
            .collect();

        let (tail, truncated, earlier, later) = slice_acp_messages(
            items.clone(),
            &TranscriptRequest {
                session: "a1".into(),
                limit: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(tail.len(), 2);
        assert!(!truncated);
        assert!(earlier);
        assert!(!later);
        assert_eq!(tail[0]["key"], "acp:5");

        let (before, _, earlier, later) = slice_acp_messages(
            items.clone(),
            &TranscriptRequest {
                session: "a1".into(),
                limit: Some(2),
                before: Some("acp:5".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(before.len(), 2);
        assert!(earlier);
        assert!(later);
        assert_eq!(before[0]["key"], "acp:3");
        assert_eq!(before[1]["key"], "acp:4");

        let (reached, _, earlier, later) = slice_acp_messages(
            items,
            &TranscriptRequest {
                session: "a1".into(),
                limit: Some(3),
                reach: Some("acp:3".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(reached.len(), 3);
        assert!(earlier);
        assert!(later);
        assert!(reached.iter().any(|m| m["key"] == "acp:3"));
    }
}
