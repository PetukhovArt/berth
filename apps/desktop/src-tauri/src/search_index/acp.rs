use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use berth_core::acp::{AcpHistoryRow, AcpItem};
use berth_core::{Agent, AgentId, Backend, Entity, EntityId, Worktree, WorktreeId};
use rusqlite::{params, Connection};
use tokio::runtime::Handle;

use crate::acp_history;
use crate::berth::{Berth, ConnectionState, WatchEvent};
use berth_transcripts::search::Known;

const PREFIX: &str = "acp:";
const HARNESS: &str = "acp";

pub fn key_of(agent: &AgentId) -> String {
    format!("{PREFIX}{agent}")
}

pub fn is_key(path: &str) -> bool {
    path.starts_with(PREFIX)
}

#[derive(Clone)]
pub struct AcpAgent {
    id: AgentId,
    title: String,
    cwd: Option<String>,
    branch: Option<String>,
}

impl AcpAgent {
    pub fn key(&self) -> String {
        key_of(&self.id)
    }
}

#[derive(Default)]
pub struct Roster {
    synced: bool,
    agents: HashMap<AgentId, Agent>,
    worktrees: HashMap<WorktreeId, Worktree>,
    truncated: HashSet<AgentId>,
}

impl Roster {
    pub fn apply(&mut self, event: WatchEvent) {
        match event {
            WatchEvent::Connection { state, .. } => {
                if state != ConnectionState::Connected {
                    self.synced = false;
                }
            }
            WatchEvent::Snapshot {
                worktrees, agents, ..
            } => {
                self.worktrees = worktrees.into_iter().map(|w| (w.id.clone(), w)).collect();
                self.agents = agents.into_iter().map(|a| (a.id.clone(), a)).collect();
                self.synced = true;
            }
            WatchEvent::Upserted {
                entity: Entity::Agent(agent),
            } => {
                self.agents.insert(agent.id.clone(), *agent);
            }
            WatchEvent::Upserted {
                entity: Entity::Worktree(worktree),
            } => {
                self.worktrees.insert(worktree.id.clone(), worktree);
            }
            WatchEvent::Removed {
                id: EntityId::Agent(id),
            } => {
                self.agents.remove(&id);
            }
            WatchEvent::Removed {
                id: EntityId::Worktree(id),
            } => {
                self.worktrees.remove(&id);
            }
            WatchEvent::AcpTruncated { agent, .. } => {
                self.truncated.insert(agent);
            }
            _ => {}
        }
    }

    pub fn take_truncated(&mut self) -> Vec<String> {
        self.truncated.drain().map(|agent| key_of(&agent)).collect()
    }

    pub fn acp_agents(&self) -> Option<Vec<AcpAgent>> {
        if !self.synced {
            return None;
        }
        Some(
            self.agents
                .values()
                .filter(|agent| agent.backend == Backend::Chat)
                .map(|agent| {
                    let worktree = self.worktrees.get(&agent.worktree_id);
                    AcpAgent {
                        id: agent.id.clone(),
                        title: agent.name.clone(),
                        cwd: worktree.map(|w| w.path.to_string_lossy().into_owned()),
                        branch: worktree.map(|w| w.branch.clone()),
                    }
                })
                .collect(),
        )
    }
}

pub struct Daemon {
    berth: Arc<Berth>,
    runtime: Handle,
}

impl Daemon {
    pub fn new(berth: Arc<Berth>, runtime: Handle) -> Self {
        Self { berth, runtime }
    }

    fn transcript(&self, agent: &AgentId, after: u64) -> Option<acp_history::Page> {
        self.runtime
            .block_on(acp_history::page(&self.berth, agent, None, Some(after)))
            .ok()
    }

    fn item(&self, agent: &AgentId, row: AcpHistoryRow) -> Option<AcpItem> {
        self.runtime
            .block_on(acp_history::materialize(&self.berth, agent, row))
            .ok()
            .map(|row| row.item)
    }
}

pub fn forget(conn: &mut Connection, keys: &[String]) -> rusqlite::Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction()?;
    for key in keys {
        tx.execute("DELETE FROM files WHERE path = ?1", [key])?;
        tx.execute("DELETE FROM messages WHERE path = ?1", [key])?;
    }
    tx.commit()
}

fn indexed(item: AcpItem) -> Option<(&'static str, String)> {
    let (role, text) = match item {
        AcpItem::User { text, .. } => ("user", text),
        AcpItem::Assistant { text } => ("assistant", text),
        _ => return None,
    };
    (!text.is_empty()).then_some((role, text))
}

fn revision(row: &AcpHistoryRow) -> i64 {
    let (role, text) = match &row.item {
        AcpItem::User { text, .. } => ("user", text),
        AcpItem::Assistant { text } => ("assistant", text),
        _ => return 0,
    };
    let mut revision = DefaultHasher::new();
    role.hash(&mut revision);
    row.detail_id.as_deref().hash(&mut revision);
    if row.detail_id.is_none() {
        text.hash(&mut revision);
    }
    i64::from_ne_bytes(revision.finish().to_ne_bytes())
}

pub fn index(
    conn: &mut Connection,
    daemon: &Daemon,
    agent: &AcpAgent,
    known: Option<&Known>,
) -> rusqlite::Result<bool> {
    let key = agent.key();
    let (seen, tail) = known.map_or((0, 0), |known| (known.offset, known.mtime));
    let after = u64::try_from(seen.saturating_sub(1)).unwrap_or(0);
    let Some(mut page) = daemon.transcript(&agent.id, after) else {
        return Ok(false);
    };
    if seen > 0 && page.items.is_empty() {
        forget(conn, &[key])?;
        return Ok(false);
    }
    if page.has_newer && page.items.last().is_some_and(|row| row.seq == seen as u64) {
        let Some(next) = daemon.transcript(&agent.id, seen as u64) else {
            return Ok(false);
        };
        page.items.extend(next.items);
        page.has_newer = next.has_newer;
    }
    let last = page
        .items
        .last()
        .map_or(seen, |item| i64::try_from(item.seq).unwrap_or(i64::MAX));
    let mut fresh = Vec::new();
    let mut last_revision = tail;
    for row in page.items {
        let seq = i64::try_from(row.seq).unwrap_or(i64::MAX);
        let message_revision = revision(&row);
        if seq == last {
            last_revision = message_revision;
        }
        if known.is_some() && seq == seen && message_revision == tail {
            continue;
        }
        let message = if matches!(row.item, AcpItem::User { .. } | AcpItem::Assistant { .. }) {
            let Some(item) = daemon.item(&agent.id, row) else {
                return Ok(false);
            };
            indexed(item)
        } else {
            None
        };
        if message.is_some() || (seq == seen && tail != 0) {
            fresh.push((seq, message));
        }
    }
    if fresh.is_empty() && last == seen {
        conn.execute(
            "UPDATE files SET title = ?2, cwd = ?3, branch = ?4 WHERE path = ?1 \
             AND (title IS NOT ?2 OR cwd IS NOT ?3 OR branch IS NOT ?4)",
            params![key, agent.title, agent.cwd, agent.branch],
        )?;
        return Ok(true);
    }
    let tx = conn.transaction()?;
    {
        let mut remove = tx.prepare_cached("DELETE FROM messages WHERE path = ?1 AND key = ?2")?;
        let mut insert = tx.prepare_cached(
            "INSERT INTO messages(text, harness, session, key, role, at, path) \
             VALUES (?1, ?2, ?3, ?4, ?5, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), ?6)",
        )?;
        for (seq, message) in &fresh {
            let seq_key = format!("{PREFIX}{seq}");
            if known.is_some() && *seq == seen {
                remove.execute(params![key, seq_key])?;
            }
            let Some((role, text)) = message else {
                continue;
            };
            insert.execute(params![
                text,
                HARNESS,
                agent.id.as_str(),
                seq_key,
                role,
                key
            ])?;
        }
    }
    tx.execute(
        "INSERT INTO files(path, harness, session, size, mtime, offset, title, cwd, branch) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?4, ?6, ?7, ?8) \
         ON CONFLICT(path) DO UPDATE SET size = excluded.size, mtime = excluded.mtime, \
         offset = excluded.offset, title = excluded.title, cwd = excluded.cwd, \
         branch = excluded.branch",
        params![
            key,
            HARNESS,
            agent.id.as_str(),
            last,
            last_revision,
            agent.title,
            agent.cwd,
            agent.branch
        ],
    )?;
    tx.commit()?;
    Ok(!page.has_newer)
}
