use crate::client::{
    await_created, connect_or_spawn, handshake, runtime, try_connect, Connection, ONE_SHOT_REQ_ID,
};
use anyhow::{bail, Result};
use berth_core::codec::{read_frame, write_frame};
use berth_core::{
    Agent, AgentId, Attention, Backend, ClientRequest, Project, ServerEvent, SessionRef, Workspace,
    Worktree, WorktreeOverlaps,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

const SUBMIT_DELAY: Duration = Duration::from_millis(150);

pub(crate) fn session_json(
    agent: &Agent,
    workspaces: &[Workspace],
    projects: &[Project],
    worktrees: &[Worktree],
) -> Value {
    let worktree = worktrees.iter().find(|w| w.id == agent.worktree_id);
    let project = worktree.and_then(|w| projects.iter().find(|p| p.id == w.project_id));
    let workspace = project.and_then(|p| workspaces.iter().find(|w| w.id == p.workspace_id));
    json!({
        "id": agent.id.as_str(),
        "name": agent.name,
        "creation_source": agent.creation_source,
        "status": agent.status.as_str(),
        "attention": agent.attention().map(Attention::as_str),
        "alive": agent.alive,
        "archived": agent.archived,
        "ended": agent.is_ended(),
        "kind": agent.kind.as_str(),
        "profile": agent.acp_provider,
        "model": agent.model,
        "status_changed_at": agent.status_changed_at,
        "workspace": workspace.map(|w| w.name.as_str()),
        "project": project.map(|p| p.name.as_str()),
        "branch": worktree.map(|w| w.branch.as_str()),
        "path": worktree.map(|w| w.path.display().to_string()),
    })
}

pub fn sessions_document(
    workspaces: &[Workspace],
    projects: &[Project],
    worktrees: &[Worktree],
    agents: &[Agent],
    all: bool,
    only_attention: bool,
) -> Value {
    let rows: Vec<Value> = agents
        .iter()
        .filter(|a| all || !(a.archived || a.is_ended()))
        .filter(|a| !only_attention || a.attention().is_some())
        .map(|a| session_json(a, workspaces, projects, worktrees))
        .collect();
    json!({ "ok": true, "sessions": rows })
}

fn match_session<'a>(candidates: &[&'a Agent], query: &str) -> Result<Option<&'a Agent>> {
    if query.trim().is_empty() {
        bail!("session name or id cannot be empty");
    }
    if let Some(a) = candidates.iter().find(|a| a.id.as_str() == query) {
        return Ok(Some(a));
    }
    let unique = |matches: Vec<&'a Agent>, how: &str| -> Result<Option<&'a Agent>> {
        match matches.len() {
            0 => Ok(None),
            1 => Ok(Some(matches[0])),
            _ => bail!(
                "{how} `{query}` matches several sessions: {}",
                matches
                    .iter()
                    .map(|a| format!("{} ({}, {})", a.id.as_str(), a.name, a.status.as_str()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    };
    let by_name = candidates
        .iter()
        .copied()
        .filter(|a| a.name == query)
        .collect();
    if let Some(a) = unique(by_name, "name")? {
        return Ok(Some(a));
    }
    let by_prefix = candidates
        .iter()
        .copied()
        .filter(|a| a.id.as_str().starts_with(query))
        .collect();
    unique(by_prefix, "id prefix")
}

pub fn resolve_session<'a>(agents: &'a [Agent], query: &str) -> Result<&'a Agent> {
    let live: Vec<&Agent> = agents
        .iter()
        .filter(|a| !(a.archived || a.is_ended()))
        .collect();
    match_session(&live, query)?.ok_or_else(|| anyhow::anyhow!("no session matches `{query}`"))
}

pub(crate) fn archived_session<'a>(agents: &'a [Agent], query: &str) -> Result<&'a Agent> {
    let rows: Vec<_> = agents.iter().filter(|a| a.archived).collect();
    match_session(&rows, query)?
        .ok_or_else(|| anyhow::anyhow!("no archived session matches `{query}`"))
}

pub fn find_any_session<'a>(agents: &'a [Agent], query: &str) -> Result<Option<&'a Agent>> {
    let all: Vec<&Agent> = agents.iter().collect();
    if let Some(a) = match_session(&all, query)? {
        return Ok(Some(a));
    }
    Ok(all
        .into_iter()
        .filter(|a| a.session_id.as_deref() == Some(query))
        .min_by_key(|a| {
            (
                a.archived,
                a.is_ended(),
                std::cmp::Reverse(a.status_changed_at),
            )
        }))
}

fn prompt_chunks(text: &str, submit: bool) -> Vec<Vec<u8>> {
    let clean: String = text.chars().filter(|c| *c != '\u{1b}').collect();
    let mut chunks = vec![format!("\u{1b}[200~{clean}\u{1b}[201~").into_bytes()];
    if submit {
        chunks.push(b"\r".to_vec());
    }
    chunks
}

fn failure_json(err: &anyhow::Error) -> Value {
    json!({ "ok": false, "error": format!("{err:#}") })
}

pub(crate) fn finish(result: Result<Value>) -> Result<()> {
    match result {
        Ok(doc) => {
            println!("{doc}");
            Ok(())
        }
        Err(err) => {
            println!("{}", failure_json(&err));
            std::process::exit(1);
        }
    }
}

pub(crate) struct Snapshot {
    pub(crate) workspaces: Vec<Workspace>,
    pub(crate) projects: Vec<Project>,
    pub(crate) worktrees: Vec<Worktree>,
    pub(crate) agents: Vec<Agent>,
}

pub(crate) async fn snapshot(conn: &mut Connection) -> Result<Snapshot> {
    write_frame(&mut conn.stream, &ClientRequest::Subscribe).await?;
    loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::Snapshot {
                workspaces,
                projects,
                worktrees,
                agents,
                ..
            }) => {
                return Ok(Snapshot {
                    workspaces,
                    projects,
                    worktrees,
                    agents,
                })
            }
            Some(_) => continue,
            None => bail!("daemon closed the connection before sending a snapshot"),
        }
    }
}

pub(crate) async fn usage_by_agent() -> HashMap<String, Value> {
    let request = ClientRequest::GetUsage {
        req_id: ONE_SHOT_REQ_ID,
        agent: None,
    };
    let Ok(ServerEvent::Hub { json, .. }) = crate::channel::call(request).await else {
        return HashMap::new();
    };
    let Ok(usage) = serde_json::from_str::<Value>(&json) else {
        return HashMap::new();
    };
    usage["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| Some((a["agent"].as_str()?.to_owned(), a.clone())))
        .collect()
}

fn with_usage(mut document: Value, usage: &HashMap<String, Value>, agents: &[Agent]) -> Value {
    let unsupported: std::collections::HashSet<_> = agents
        .iter()
        .filter(|a| {
            !berth_daemon::agent::meters_usage(a.kind.of_chat_row(a.acp_provider.as_deref()))
        })
        .map(|a| a.id.as_str())
        .collect();
    if let Some(rows) = document["sessions"].as_array_mut() {
        for row in rows {
            let found = row["id"].as_str().and_then(|id| usage.get(id)).cloned();
            row["tokens"] = found
                .as_ref()
                .map_or(Value::Null, |u| u["by_model"].clone());
            row["tokens_partial"] = found.as_ref().map_or(Value::Null, |u| u["partial"].clone());
            row["token_total_known"] = found
                .as_ref()
                .map_or(Value::Null, |u| u["total_known"].clone());
            row["usage_status"] = Value::from(match found.as_ref() {
                Some(u) if u["partial"] == false && u["total_known"] == true => "measured",
                Some(_) => "partial",
                None if row["id"]
                    .as_str()
                    .is_some_and(|id| unsupported.contains(id)) =>
                {
                    "unsupported"
                }
                None => "unavailable",
            });
            row["cost"] = found.map_or(Value::Null, |u| u["cost"].clone());
        }
    }
    document
}

pub(crate) async fn list(all: bool, only_attention: bool) -> Result<Value> {
    let mut conn = connect_or_spawn().await?;
    let s = snapshot(&mut conn).await?;
    let document = sessions_document(
        &s.workspaces,
        &s.projects,
        &s.worktrees,
        &s.agents,
        all,
        only_attention,
    );
    Ok(with_usage(document, &usage_by_agent().await, &s.agents))
}

fn session_or_caller(session: Option<&str>) -> Result<String> {
    match session {
        Some(s) => Ok(s.to_string()),
        None => berth_core::env::non_empty(berth_core::env::AGENT_ID)
            .or_else(|| berth_core::env::non_empty(berth_core::legacy::AGENT_ID))
            .ok_or_else(|| anyhow::anyhow!("`session` is required outside a berth session")),
    }
}

pub(crate) fn overlaps_json(
    agent: &Agent,
    worktree: Option<&Worktree>,
    found: Option<&WorktreeOverlaps>,
) -> Value {
    let overlaps: Vec<Value> = found
        .map(|f| f.overlaps.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|o| {
            json!({
                "agent": o.agent,
                "session": o.agent_id.as_ref().map(AgentId::as_str),
                "branch": o.branch,
                "member": o.member,
                "modules": o.modules,
            })
        })
        .collect();
    json!({
        "ok": true,
        "session": { "id": agent.id.as_str(), "name": agent.name },
        "worktree": worktree.map(|w| json!({
            "id": w.id.as_str(),
            "branch": w.branch,
            "path": w.path.display().to_string(),
        })),
        "touched": found.map(|f| f.touched.as_slice()).unwrap_or_default(),
        "overlaps": overlaps,
    })
}

pub(crate) async fn overlaps(session: Option<&str>) -> Result<Value> {
    let query = session_or_caller(session)?;
    let mut conn = connect_or_spawn().await?;
    let s = snapshot(&mut conn).await?;
    let agent = resolve_session(&s.agents, &query)?;
    write_frame(
        &mut conn.stream,
        &ClientRequest::GetOverlaps {
            req_id: ONE_SHOT_REQ_ID,
            worktree: Some(agent.worktree_id.clone()),
        },
    )
    .await?;
    loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::Overlaps { overlaps, .. }) => {
                let worktree = s.worktrees.iter().find(|w| w.id == agent.worktree_id);
                let found = overlaps.iter().find(|o| o.worktree == agent.worktree_id);
                return Ok(overlaps_json(agent, worktree, found));
            }
            Some(ServerEvent::Error { message, .. }) => {
                bail!("{}", berth_core::host_text::plain(&message))
            }
            Some(_) => continue,
            None => bail!("daemon closed the connection before answering"),
        }
    }
}

pub(crate) async fn task_note(session: Option<&str>) -> Result<Value> {
    let query = session_or_caller(session)?;
    let mut conn = connect_or_spawn().await?;
    let s = snapshot(&mut conn).await?;
    let agent = resolve_session(&s.agents, &query)?;
    let worktree = agent.worktree_id.clone();
    write_frame(
        &mut conn.stream,
        &ClientRequest::GetTaskNote {
            req_id: ONE_SHOT_REQ_ID,
            worktree: worktree.clone(),
        },
    )
    .await?;
    loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::TaskNote { text, .. }) => {
                let branch = s
                    .worktrees
                    .iter()
                    .find(|w| w.id == worktree)
                    .map(|w| w.branch.as_str());
                return Ok(json!({
                    "ok": true,
                    "session": { "id": agent.id.as_str(), "name": agent.name },
                    "branch": branch,
                    "note": if text.is_empty() { None } else { Some(text) },
                }));
            }
            Some(ServerEvent::Error { message, .. }) => {
                bail!("{}", berth_core::host_text::plain(&message))
            }
            Some(_) => continue,
            None => bail!("daemon closed the connection before answering"),
        }
    }
}

pub(crate) async fn send(session: &str, text: &str, submit: bool) -> Result<Value> {
    if text.trim().is_empty() {
        bail!("the message is empty");
    }
    let Ok(stream) = try_connect().await else {
        bail!("no berth daemon is running");
    };
    let mut conn = handshake(stream).await?;
    let s = snapshot(&mut conn).await?;
    let agent = resolve_session(&s.agents, session)?;
    if !agent.alive {
        bail!(
            "session `{}` is not running (status {}), the message would be dropped",
            agent.name,
            agent.status.as_str()
        );
    }
    if agent.backend == Backend::Chat {
        if !submit {
            bail!("--no-enter is only supported for terminal sessions");
        }
        write_frame(
            &mut conn.stream,
            &ClientRequest::AcpPrompt {
                req_id: ONE_SHOT_REQ_ID,
                agent: agent.id.clone(),
                text: text.to_string(),
                attachments: Vec::new(),
            },
        )
        .await?;
        await_created(&mut conn, ONE_SHOT_REQ_ID).await?;
        return Ok(json!({
            "ok": true,
            "session": { "id": agent.id.as_str(), "name": agent.name },
            "submitted": true,
            "bytes": text.len(),
        }));
    }
    let target = SessionRef::Agent(AgentId(agent.id.0.clone()));
    let mut bytes = 0;
    for (i, data) in prompt_chunks(text, submit).into_iter().enumerate() {
        if i > 0 {
            tokio::time::sleep(SUBMIT_DELAY).await;
        }
        bytes += data.len();
        write_frame(
            &mut conn.stream,
            &ClientRequest::Input {
                session: target.clone(),
                data,
            },
        )
        .await?;
    }
    write_frame(
        &mut conn.stream,
        &ClientRequest::GetMetrics {
            req_id: ONE_SHOT_REQ_ID,
        },
    )
    .await?;
    loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::Metrics { .. }) => break,
            Some(_) => continue,
            None => bail!("daemon closed the connection before confirming"),
        }
    }
    Ok(json!({
        "ok": true,
        "session": { "id": agent.id.as_str(), "name": agent.name },
        "submitted": submit,
        "bytes": bytes,
    }))
}

#[derive(clap::Args, Default)]
pub(crate) struct Filters {
    #[arg(long, help = "Include ended and archived sessions")]
    pub all: bool,
    #[arg(long, help = "idle, closed, archived or an exact agent status")]
    pub status: Option<String>,
    #[arg(long)]
    pub project: Option<String>,
    #[arg(long)]
    pub profile: Option<String>,
    #[arg(long)]
    pub kind: Option<String>,
    #[arg(long, conflicts_with = "json")]
    pub table: bool,
}

fn matches_status(row: &Value, status: &str) -> bool {
    let active = row["alive"] == true && row["archived"] != true && row["ended"] != true;
    match status {
        "idle" => active && matches!(row["status"].as_str(), Some("fresh" | "finished")),
        "closed" => !active && row["archived"] != true,
        "archived" => row["archived"] == true,
        "running" | "needs_feedback" => active && row["status"] == status,
        _ => row["status"] == status,
    }
}

impl Filters {
    pub(crate) async fn query(&self) -> Result<Value> {
        let status = self.status.as_deref();
        if let Some(s) = status {
            if !matches!(s, "idle" | "closed" | "archived")
                && berth_core::AgentStatus::parse(s).is_none()
            {
                bail!("unknown session status `{s}`");
            }
        }
        let profile = match &self.profile {
            Some(profile) => Some(crate::routing::resolve_profile(profile).await?),
            None => None,
        };
        let mut doc = list(
            self.all || matches!(status, Some("closed" | "archived")),
            false,
        )
        .await?;
        if let Some(rows) = doc["sessions"].as_array_mut() {
            rows.retain(|row| {
                status.is_none_or(|s| matches_status(row, s))
                    && self.project.as_deref().is_none_or(|s| row["project"] == s)
                    && self.kind.as_deref().is_none_or(|s| row["kind"] == s)
                    && profile.as_deref().is_none_or(|s| row["profile"] == s)
            });
        }
        Ok(doc)
    }
}

pub fn run_sessions(filters: Filters) -> Result<()> {
    match runtime()?.block_on(filters.query()) {
        Ok(doc) if filters.table => {
            println!("ID\tSESSION\tKIND\tPROFILE\tSTATUS\tPROJECT");
            for row in doc["sessions"].as_array().into_iter().flatten() {
                let columns = ["id", "name", "kind", "profile", "status", "project"].map(|k| {
                    row[k]
                        .as_str()
                        .unwrap_or("-")
                        .replace(char::is_control, " ")
                });
                println!("{}", columns.join("\t"));
            }
            Ok(())
        }
        result => finish(result),
    }
}

pub fn run_attention() -> Result<()> {
    finish(runtime()?.block_on(list(false, true)))
}

pub fn run_send(session: String, text: String, submit: bool) -> Result<()> {
    finish(runtime()?.block_on(send(&session, &text, submit)))
}

pub fn run_overlaps(session: Option<String>) -> Result<()> {
    finish(runtime()?.block_on(overlaps(session.as_deref())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use berth_core::{AgentKind, AgentStatus, Backend, ProjectId, WorkspaceId, WorktreeId};
    use std::path::PathBuf;

    fn agent(id: &str, name: &str, status: AgentStatus, unseen: bool, archived: bool) -> Agent {
        Agent {
            creation_source: Some(berth_core::SessionCreationSource::Manual),
            id: AgentId(id.into()),
            worktree_id: WorktreeId("wt".into()),
            name: name.into(),
            status,
            archived,
            archived_at: 0,
            ended_at: 0,
            unseen,
            status_changed_at: 7,
            kind: AgentKind::default(),
            model: None,
            effort: None,
            session_id: None,
            sort_order: 0,
            alive: true,
            suggested_prompt: None,
            provider_error: None,
            routed_from: None,
            route_suggestion: None,
            resume_failure: None,
            work_item: None,
            stage: None,
            definition: None,
            acp_provider: None,
            backend: Backend::Terminal,
        }
    }

    fn world() -> (Vec<Workspace>, Vec<Project>, Vec<Worktree>) {
        (
            vec![Workspace {
                id: WorkspaceId("default".into()),
                name: "Main".into(),
            }],
            vec![Project {
                id: ProjectId("p".into()),
                name: "api".into(),
                workspace_id: WorkspaceId("default".into()),
                repo_path: PathBuf::from("/repo"),
                sort_order: 0,
                pin_order: None,
            }],
            vec![Worktree {
                id: WorktreeId("wt".into()),
                project_id: ProjectId("p".into()),
                path: PathBuf::from("/repo"),
                branch: "main".into(),
                is_main: true,
                sort_order: 0,
            }],
        )
    }

    #[test]
    fn chat_usage_status_distinguishes_unsupported_clients_and_zero_measurements() {
        let agents = ["external", "codex", "grok", "antigravity"].map(|provider| Agent {
            kind: AgentKind::Acp,
            acp_provider: Some(provider.into()),
            backend: Backend::Chat,
            ..agent(provider, provider, AgentStatus::Running, false, false)
        });
        let usage = HashMap::from([
            (
                "grok".into(),
                json!({"by_model":[{"input":0}],"partial":false,"total_known":true}),
            ),
            (
                "antigravity".into(),
                json!({"by_model":[{"input":3}],"partial":true,"total_known":false}),
            ),
        ]);
        let doc = with_usage(
            sessions_document(&[], &[], &[], &agents, false, false),
            &usage,
            &agents,
        );
        let rows = doc["sessions"].as_array().unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| r["usage_status"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["unsupported", "unavailable", "measured", "partial"]
        );
        assert!(rows[0]["tokens"].is_null() && rows[1]["tokens"].is_null());
        assert_eq!(rows[2]["tokens"][0]["input"], 0);
    }

    #[test]
    fn idle_excludes_closed_and_archived_agents_even_after_a_successful_turn() {
        let mut row = json!({"status":"finished", "alive":true});
        assert!(matches_status(&row, "idle"));
        row["alive"] = false.into();
        assert!(!matches_status(&row, "idle"));
        assert!(matches_status(&row, "closed"));
        row["archived"] = true.into();
        assert!(!matches_status(&row, "closed"));
        assert!(matches_status(&row, "archived"));
    }

    #[test]
    fn session_row_has_the_stable_fields() {
        let (ws, ps, wts) = world();
        let agents = vec![agent(
            "a1",
            "fix login",
            AgentStatus::NeedsFeedback,
            false,
            false,
        )];
        let doc = sessions_document(&ws, &ps, &wts, &agents, false, false);
        assert_eq!(doc["ok"], true);
        assert_eq!(
            doc["sessions"][0],
            json!({
                "id": "a1",
                "name": "fix login",
                "creation_source": "manual",
                "status": "needs_feedback",
                "attention": "needs_feedback",
                "alive": true,
                "archived": false,
                "ended": false,
                "kind": AgentKind::default().as_str(),
                "profile": null,
                "model": null,
                "status_changed_at": 7,
                "workspace": "Main",
                "project": "api",
                "branch": "main",
                "path": PathBuf::from("/repo").display().to_string(),
            })
        );
    }

    #[test]
    fn attention_lists_waiting_unseen_and_crashed_but_not_archived_or_seen() {
        let (ws, ps, wts) = world();
        let agents = vec![
            agent("a1", "waiting", AgentStatus::NeedsFeedback, false, false),
            agent("a2", "unseen", AgentStatus::Finished, true, false),
            agent("a3", "seen", AgentStatus::Finished, false, false),
            agent("a4", "busy", AgentStatus::Running, false, false),
            agent("a5", "old", AgentStatus::NeedsFeedback, false, true),
            agent("a6", "crashed", AgentStatus::Terminated, false, false),
        ];
        let doc = sessions_document(&ws, &ps, &wts, &agents, true, true);
        let rows = doc["sessions"].as_array().unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["a1", "a2", "a6"]);
        assert_eq!(rows[1]["attention"], "unseen");
        assert_eq!(rows[2]["attention"], "terminated");
    }

    #[test]
    fn sessions_hide_ended_and_archived_unless_all() {
        let (ws, ps, wts) = world();
        let agents = vec![
            agent("a1", "x", AgentStatus::Fresh, false, false),
            agent("a2", "y", AgentStatus::Fresh, false, true),
            Agent {
                ended_at: 5,
                ..agent("a3", "z", AgentStatus::Fresh, false, false)
            },
        ];
        let live = sessions_document(&ws, &ps, &wts, &agents, false, false);
        assert_eq!(live["sessions"].as_array().unwrap().len(), 1);
        let all = sessions_document(&ws, &ps, &wts, &agents, true, false);
        let rows = all["sessions"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2]["ended"], true);
        assert_eq!(rows[0]["ended"], false);
    }

    #[test]
    fn resolve_prefers_id_then_name_then_prefix_and_rejects_ambiguity() {
        let agents = vec![
            agent("01AAA", "fix", AgentStatus::Fresh, false, false),
            agent("01AAB", "fix", AgentStatus::Fresh, false, false),
            agent("01BBB", "docs", AgentStatus::Fresh, false, false),
        ];
        assert_eq!(
            resolve_session(&agents, "01AAB").unwrap().id.as_str(),
            "01AAB"
        );
        assert_eq!(
            resolve_session(&agents, "docs").unwrap().id.as_str(),
            "01BBB"
        );
        assert_eq!(
            resolve_session(&agents, "01BB").unwrap().id.as_str(),
            "01BBB"
        );
        let err = resolve_session(&agents, "fix").unwrap_err().to_string();
        assert!(err.contains("01AAA") && err.contains("01AAB"), "{err}");
        assert!(resolve_session(&agents, "01A").is_err());
        assert!(resolve_session(&agents, "nope").is_err());
        assert!(resolve_session(&agents[..1], "").is_err());
        assert!(resolve_session(&agents[..1], "  ").is_err());
    }

    #[test]
    fn prompt_is_a_bracketed_paste_then_enter_and_cannot_break_out() {
        let chunks = prompt_chunks("hi\nthere\u{1b}[201~x", true);
        assert_eq!(chunks[0], b"\x1b[200~hi\nthere[201~x\x1b[201~".to_vec());
        assert_eq!(chunks[1], b"\r".to_vec());
        assert_eq!(prompt_chunks("hi", false).len(), 1);
    }

    #[test]
    fn overlaps_row_names_the_worktree_its_modules_and_each_overlapping_agent() {
        let (_, _, wts) = world();
        let a = agent("a1", "fix login", AgentStatus::Running, false, false);
        let found = WorktreeOverlaps {
            worktree: WorktreeId("wt".into()),
            touched: vec!["src/a".into()],
            overlaps: vec![
                berth_core::Overlap {
                    agent: "docs".into(),
                    agent_id: Some(AgentId("a2".into())),
                    worktree: Some(WorktreeId("wt2".into())),
                    branch: Some("ov-2".into()),
                    member: None,
                    modules: vec!["src/a".into()],
                },
                berth_core::Overlap {
                    agent: "fixer".into(),
                    agent_id: None,
                    worktree: None,
                    branch: None,
                    member: Some("Ann".into()),
                    modules: vec!["src/a".into()],
                },
            ],
        };
        assert_eq!(
            overlaps_json(&a, wts.first(), Some(&found)),
            json!({
                "ok": true,
                "session": { "id": "a1", "name": "fix login" },
                "worktree": { "id": "wt", "branch": "main", "path": PathBuf::from("/repo").display().to_string() },
                "touched": ["src/a"],
                "overlaps": [
                    { "agent": "docs", "session": "a2", "branch": "ov-2", "member": null, "modules": ["src/a"] },
                    { "agent": "fixer", "session": null, "branch": null, "member": "Ann", "modules": ["src/a"] },
                ],
            })
        );
        assert_eq!(overlaps_json(&a, None, None)["overlaps"], json!([]));
    }

    #[test]
    fn failure_is_json_with_ok_false() {
        let v = failure_json(&anyhow::anyhow!("boom"));
        assert_eq!(v, json!({ "ok": false, "error": "boom" }));
    }
}
