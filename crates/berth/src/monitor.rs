use crate::client::{handshake, runtime, try_connect, Connection};
use crate::sessions::{find_any_session, finish, snapshot};
use anyhow::{bail, ensure, Context, Result};
use berth_core::acp::{AcpItem, ProviderDiagnosticKind};
use berth_core::codec::read_frame;
use berth_core::{Agent, AgentId, AgentStatus, Entity, EntityId, ServerEvent, SessionRef};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::time::Duration;

#[derive(Clone, PartialEq)]
struct Session {
    name: String,
    kind: &'static str,
    profile: Option<String>,
    status: AgentStatus,
    changed_at: i64,
    alive: bool,
    ended: bool,
    archived: bool,
    removed: bool,
    failure: Option<Value>,
}

impl From<&Agent> for Session {
    fn from(agent: &Agent) -> Self {
        Self {
            name: agent.name.clone(),
            kind: agent.kind.as_str(),
            profile: agent.acp_provider.clone(),
            status: agent.status,
            changed_at: agent.status_changed_at,
            alive: agent.alive,
            ended: agent.is_ended(),
            archived: agent.archived,
            removed: false,
            failure: agent.provider_error.as_ref().map(|error| json!(error.kind)),
        }
    }
}

impl Session {
    fn outcome(&self) -> &'static str {
        match self.status {
            _ if self.removed || self.failure.is_some() => "failed",
            AgentStatus::Finished => "finished",
            AgentStatus::Terminated | AgentStatus::Disconnected => "failed",
            _ if self.ended || self.archived => "failed",
            AgentStatus::Fresh => "pending",
            _ if !self.alive => "failed",
            AgentStatus::NeedsFeedback => "needs_feedback",
            AgentStatus::Running => "pending",
        }
    }

    fn row(&self, id: &AgentId) -> Value {
        json!({"id":id, "name":self.name, "status":self.status, "status_changed_at":self.changed_at,
            "alive":self.alive, "ended":self.ended, "archived":self.archived, "removed":self.removed,
            "kind":self.kind, "profile":self.profile, "outcome":self.outcome(), "provider_error":self.failure})
    }
}

#[derive(Default)]
struct Monitor {
    sessions: BTreeMap<AgentId, Session>,
    all: bool,
}

impl Monitor {
    async fn subscribe(&mut self, names: &[String]) -> Result<Connection> {
        ensure!(self.all || !names.is_empty(), "name at least one session");
        let stream = try_connect()
            .await
            .context("cannot connect to the running Berth daemon")?;
        let mut conn = handshake(stream).await?;
        let agents = snapshot(&mut conn).await?.agents;
        if self.all {
            for agent in agents.iter().filter(|a| !a.archived && !a.is_ended()) {
                self.sessions.insert(agent.id.clone(), Session::from(agent));
            }
        } else {
            for query in names {
                let agent = find_any_session(&agents, query)?
                    .with_context(|| format!("no session matches `{query}`"))?;
                self.sessions.insert(agent.id.clone(), Session::from(agent));
            }
        }
        Ok(conn)
    }

    fn status(&mut self, event: ServerEvent) -> Result<Option<AgentId>> {
        let removed = matches!(event, ServerEvent::EntityRemoved { .. });
        let id = match event {
            ServerEvent::EntityUpserted {
                entity: Entity::Agent(agent),
            } => {
                let previous = self.sessions.get(&agent.id);
                if previous.is_none() && (!self.all || agent.archived || agent.is_ended()) {
                    return Ok(None);
                }
                let session = Session::from(agent.as_ref());
                if previous == Some(&session) {
                    return Ok(None);
                }
                self.sessions.insert(agent.id.clone(), session);
                agent.id
            }
            ServerEvent::StatusChanged {
                agent,
                status,
                changed_at,
                ..
            } => {
                let Some(session) = self.sessions.get_mut(&agent) else {
                    return Ok(None);
                };
                if session.changed_at > changed_at
                    || (session.status == status && session.changed_at == changed_at)
                {
                    return Ok(None);
                }
                session.status = status;
                session.changed_at = changed_at;
                if status == AgentStatus::Running {
                    session.failure = None;
                }
                agent
            }
            ServerEvent::SessionExited {
                session: SessionRef::Agent(id),
                ..
            }
            | ServerEvent::EntityRemoved {
                id: EntityId::Agent(id),
            } => {
                let Some(session) = self.sessions.get_mut(&id) else {
                    return Ok(None);
                };
                session.alive = false;
                session.removed = removed;
                id
            }
            ServerEvent::AcpHistoryGap => bail!("missed session updates, subscribe again"),
            ServerEvent::Error { message, .. } => bail!("{message}"),
            _ => return Ok(None),
        };
        Ok(Some(id))
    }

    fn ready(&self, any: bool) -> bool {
        let mut rows = self.sessions.values();
        if any {
            rows.any(|s| s.outcome() != "pending")
        } else {
            rows.all(|s| s.outcome() != "pending")
        }
    }

    fn result(&self, timed_out: bool) -> Value {
        let sessions: Vec<_> = self.sessions.iter().map(|(id, s)| s.row(id)).collect();
        let ok = !timed_out
            && self
                .sessions
                .values()
                .all(|s| matches!(s.outcome(), "finished" | "pending"));
        json!({"ok":ok, "timed_out":timed_out, "sessions":sessions})
    }
}

async fn next(conn: &mut Connection) -> Result<ServerEvent> {
    read_frame(&mut conn.stream)
        .await?
        .context("daemon closed the session monitor")
}

pub(crate) async fn wait(names: &[String], any: bool, timeout: Option<Duration>) -> Result<Value> {
    let mut monitor = Monitor::default();
    let deadline = timeout.unwrap_or(Duration::from_secs(15 * 60));
    let result = tokio::time::timeout(deadline, async {
        let mut conn = monitor.subscribe(names).await?;
        while !monitor.ready(any) {
            let event = next(&mut conn).await?;
            match &event {
                ServerEvent::AcpHistoryItem { agent, row } => monitor.notice(agent, &row.item),
                ServerEvent::AcpItem { agent, item, .. } => monitor.notice(agent, item),
                _ => {
                    monitor.status(event)?;
                }
            }
        }
        Ok::<(), anyhow::Error>(())
    })
    .await;
    match result {
        Ok(done) => {
            done?;
            Ok(monitor.result(false))
        }
        Err(_) => Ok(monitor.result(true)),
    }
}

impl Monitor {
    fn notice(&mut self, id: &AgentId, item: &AcpItem) {
        if let AcpItem::Notice {
            diagnostic: Some(diagnostic),
            ..
        } = item
        {
            if diagnostic.kind == ProviderDiagnosticKind::ProviderError {
                if let Some(session) = self.sessions.get_mut(id) {
                    session.failure = Some(json!(diagnostic.code));
                }
            }
        }
    }
}

pub fn run_wait(names: &[String], any: bool, timeout: Option<Duration>) -> Result<()> {
    let result = runtime()?.block_on(wait(names, any, timeout));
    let failed = result.as_ref().is_ok_and(|doc| doc["ok"] != true);
    finish(result)?;
    if failed {
        std::process::exit(1);
    }
    Ok(())
}

fn activity(id: &AgentId, seq: u64, item: &AcpItem, truncated: bool) -> Option<Value> {
    Some(match item {
        AcpItem::Assistant { text } => {
            json!({"event":"answer","id":id,"seq":seq,"text":text,"truncated":truncated})
        }
        AcpItem::Tool(tool) => {
            json!({"event":"tool","id":id,"seq":seq,"tool_id":tool.id,"title":tool.title,"kind":tool.kind,"status":tool.status})
        }
        AcpItem::Notice {
            diagnostic: Some(diagnostic),
            ..
        } => json!({"event":"diagnostic","id":id,"seq":seq,"diagnostic":diagnostic}),
        _ => return None,
    })
}

fn print_status(out: &mut impl Write, table: bool, id: &AgentId, session: &Session) -> Result<()> {
    if table {
        let name = session.name.replace(char::is_control, " ");
        writeln!(
            out,
            "{:<26}  {:<14}  {:<5}  {:<12}  {:<12}  {}",
            id.as_str(),
            if session.removed {
                "removed"
            } else if session.archived {
                "archived"
            } else if session.ended {
                "ended"
            } else {
                session.status.as_str()
            },
            session.alive,
            session.kind,
            session
                .profile
                .as_deref()
                .unwrap_or("-")
                .replace(char::is_control, " "),
            name
        )?;
    } else {
        let mut doc = session.row(id);
        doc["event"] = json!("status");
        writeln!(out, "{doc}")?;
    }
    out.flush()?;
    Ok(())
}

async fn watch(names: &[String], all: bool, table: bool) -> Result<()> {
    let mut monitor = Monitor {
        all,
        ..Default::default()
    };
    let mut conn = monitor.subscribe(names).await?;
    let mut out = io::stdout().lock();
    if table {
        writeln!(
            out,
            "{:<26}  {:<14}  {:<5}  {:<12}  {:<12}  NAME",
            "ID", "STATUS", "ALIVE", "KIND", "PROFILE"
        )?;
    }
    for (id, session) in &monitor.sessions {
        print_status(&mut out, table, id, session)?;
    }
    let mut activity_by_agent = BTreeMap::new();
    loop {
        let event = next(&mut conn).await?;
        let (id, seq, item, truncated) = match &event {
            ServerEvent::AcpSessionChanged { agent, state }
                if !table && monitor.sessions.contains_key(agent) =>
            {
                let activity = json!({"event":"activity", "id":agent, "subagents":state.subagents,
                    "queue_length":state.queue.len(), "compacting":state.compacting});
                if activity_by_agent.get(agent) != Some(&activity) {
                    writeln!(out, "{activity}")?;
                    out.flush()?;
                    activity_by_agent.insert(agent.clone(), activity);
                }
                continue;
            }
            ServerEvent::AcpHistoryItem { agent, row } => {
                (agent, row.seq, &row.item, row.detail_id.is_some())
            }
            ServerEvent::AcpItem { agent, seq, item } => (agent, *seq, item.as_ref(), false),
            _ => {
                if let Some(id) = monitor.status(event)? {
                    let session = &monitor.sessions[&id];
                    print_status(&mut out, table, &id, session)?;
                    if all && (session.archived || session.ended || session.removed) {
                        monitor.sessions.remove(&id);
                        activity_by_agent.remove(&id);
                    }
                }
                continue;
            }
        };
        if !monitor.sessions.contains_key(id) {
            continue;
        }
        monitor.notice(id, item);
        if !table {
            if let Some(doc) = activity(id, seq, item, truncated) {
                writeln!(out, "{doc}")?;
                out.flush()?;
            }
        }
    }
}

pub fn run_watch(
    names: &[String],
    all: bool,
    timeout: Option<Duration>,
    table: bool,
) -> Result<()> {
    let result = runtime()?.block_on(async {
        let stream = watch(names, all, table);
        match timeout {
            Some(limit) => tokio::time::timeout(limit, stream).await.unwrap_or(Ok(())),
            None => stream.await,
        }
    });
    if let Err(error) = result {
        if error
            .downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
        {
            return Ok(());
        }
        return finish(Err(error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn session(status: AgentStatus) -> Session {
        Session {
            name: "worker".into(),
            kind: "claude",
            profile: None,
            status,
            changed_at: 1,
            alive: true,
            ended: false,
            archived: false,
            removed: false,
            failure: None,
        }
    }

    #[test]
    fn fresh_is_pending_and_wait_distinguishes_feedback_and_process_failures() {
        let mut monitor = Monitor::default();
        let a = AgentId("a".into());
        let b = AgentId("b".into());
        monitor
            .sessions
            .insert(a.clone(), session(AgentStatus::Fresh));
        monitor
            .sessions
            .insert(b.clone(), session(AgentStatus::Running));
        let event = |agent, status, changed_at| ServerEvent::StatusChanged {
            agent,
            status,
            changed_at,
            unseen: false,
            raised: None,
        };
        assert!(!monitor.ready(true));
        assert_eq!(monitor.result(true)["ok"], false);
        monitor
            .status(event(a.clone(), AgentStatus::Finished, 2))
            .unwrap();
        assert!(monitor.ready(true));
        assert!(!monitor.ready(false));
        assert_eq!(monitor.result(false)["ok"], true);
        monitor
            .status(event(b.clone(), AgentStatus::NeedsFeedback, 3))
            .unwrap();
        assert!(monitor.ready(false));
        assert_eq!(
            monitor.result(false)["sessions"][1]["outcome"],
            "needs_feedback"
        );
        monitor
            .status(event(b, AgentStatus::Terminated, 4))
            .unwrap();
        assert_eq!(monitor.result(false)["sessions"][1]["outcome"], "failed");
        assert_eq!(monitor.result(false)["ok"], false);
    }

    #[test]
    fn watch_only_emits_public_tool_fields_and_assistant_replacements() {
        let id = AgentId("a".into());
        let tool = AcpItem::Tool(berth_core::acp::AcpTool {
            title: "Read".into(),
            status: "in_progress".into(),
            detail: Some("private".into()),
            output: Some("private".into()),
            ..Default::default()
        });
        let row = activity(&id, 3, &tool, false).unwrap();
        assert_eq!(row["status"], "in_progress");
        assert!(!row.to_string().contains("private"));
        let answer = activity(
            &id,
            4,
            &AcpItem::Assistant {
                text: "result".into(),
            },
            true,
        )
        .unwrap();
        assert_eq!(answer["text"], "result");
        assert_eq!(answer["truncated"], true);
        assert!(activity(
            &id,
            5,
            &AcpItem::Thought {
                text: "private".into()
            },
            false
        )
        .is_none());
    }

    #[test]
    fn require_watch_scope_and_mutually_exclusive_options() {
        let parse = |s: &str| crate::Cli::try_parse_from(s.split_whitespace());
        assert!(parse("berth watch").is_err());
        assert!(parse("berth watch --all --timeout 2m --table").is_ok());
        assert!(parse("berth watch a --all").is_err());
        assert!(parse("berth wait a b --any --timeout 15m").is_ok());
        assert!(parse("berth wait a --all --any").is_err());
        assert!(parse("berth transcript a --last --limit 3").is_err());
    }
}
