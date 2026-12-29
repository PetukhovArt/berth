use crate::client::{await_created, connect_or_spawn, local_dir, Connection};
use crate::sessions::{self, find_any_session, finish, session_json, snapshot, Snapshot};
use crate::start::resolve_project;
use anyhow::{bail, Context, Result};
use berth_core::codec::write_frame;
use berth_core::paths::{canonical_or_raw, contains};
use berth_core::{
    Agent, AgentId, AgentKind, Backend, ClientRequest, EntityId, Project, Workspace, Worktree,
    WorktreeId,
};
use berth_transcripts::search::{find_conversations_by_session, store, IndexedConversation};
use berth_transcripts::transcript::berth_cwd_for_session;
use serde_json::{json, Value};
use std::path::Path;

const UNARCHIVE_REQ: u64 = 1;
const RESTART_REQ: u64 = 2;
const CONVERSATION_REQ: u64 = 3;
const PROMPT_REQ: u64 = 4;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    AlreadyLive,
    Restart { unarchive: bool },
}

pub(crate) fn step(agent: &Agent) -> Step {
    let put_away = agent.archived || agent.is_ended();
    if agent.alive && !put_away {
        Step::AlreadyLive
    } else {
        Step::Restart {
            unarchive: put_away,
        }
    }
}

pub(crate) fn worktree_for_dir<'a>(worktrees: &'a [Worktree], dir: &Path) -> Option<&'a Worktree> {
    let dir = canonical_or_raw(dir);
    worktrees
        .iter()
        .map(|w| (w, canonical_or_raw(&w.path)))
        .filter(|(_, root)| contains(root, &dir))
        .max_by_key(|(_, root)| root.components().count())
        .map(|(w, _)| w)
}

async fn ask(
    conn: &mut Connection,
    req_id: u64,
    request: ClientRequest,
) -> Result<Option<EntityId>> {
    write_frame(&mut conn.stream, &request).await?;
    await_created(conn, req_id).await
}

fn indexed_conversations(query: &str) -> Result<Vec<IndexedConversation>> {
    let Some(conn) =
        store::open_reader(&berth_core::paths::search_index_db()).map_err(anyhow::Error::msg)?
    else {
        return Ok(Vec::new());
    };
    Ok(find_conversations_by_session(&conn, query)?)
}

pub(crate) fn pick_conversation(
    query: &str,
    found: Vec<IndexedConversation>,
) -> Result<IndexedConversation> {
    let mut found = found.into_iter();
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one),
        (None, _) => bail!("no session or agent conversation matches `{query}`"),
        (Some(first), Some(second)) => {
            let list: Vec<String> = [first, second]
                .into_iter()
                .chain(found)
                .map(|c| match &c.title {
                    Some(title) => format!("{} {} ({title})", c.harness, c.session),
                    None => format!("{} {}", c.harness, c.session),
                })
                .collect();
            bail!(
                "`{query}` matches several conversations: {}",
                list.join(", ")
            )
        }
    }
}

#[derive(Default)]
pub(crate) struct FallbackContext<'a> {
    pub dir: Option<&'a Path>,
    pub project: Option<(&'a str, Option<&'a Path>)>,
    pub berth_cwd: Option<&'a str>,
    pub caller_worktree: Option<&'a WorktreeId>,
    pub current_dir: Option<&'a Path>,
}

fn calling_session_worktree(agents: &[Agent]) -> Option<WorktreeId> {
    let caller = berth_core::env::non_empty(berth_core::env::AGENT_ID)
        .or_else(|| berth_core::env::non_empty(berth_core::legacy::AGENT_ID))?;
    agents
        .iter()
        .find(|a| a.id.as_str() == caller)
        .map(|a| a.worktree_id.clone())
}

pub(crate) fn conversation_target(
    conversation: &IndexedConversation,
    workspaces: &[Workspace],
    projects: &[Project],
    worktrees: &[Worktree],
    fallback: &FallbackContext<'_>,
) -> Result<(AgentKind, WorktreeId)> {
    let kind = AgentKind::parse(&conversation.harness)
        .filter(|kind| AgentKind::NATIVE.contains(kind))
        .with_context(|| {
            let supported = AgentKind::NATIVE
                .iter()
                .map(AgentKind::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "conversation {} is a {} conversation; only {supported} conversations resume as a session",
                conversation.session, conversation.harness
            )
        })?;
    if let Some(dir) = fallback.dir {
        let worktree = worktree_for_dir(worktrees, dir).with_context(|| {
            format!(
                "{} is in no Berth worktree; add its repo with `berth add <dir>`",
                dir.display()
            )
        })?;
        return Ok((kind, worktree.id.clone()));
    }
    if let Some((query, as_dir)) = fallback.project {
        if let Some(w) = as_dir.and_then(|d| worktree_for_dir(worktrees, d)) {
            return Ok((kind, w.id.clone()));
        }
        let target = resolve_project(query, as_dir, workspaces, projects, worktrees)?;
        let worktree = target
            .worktree
            .or_else(|| {
                worktrees
                    .iter()
                    .find(|w| w.project_id == target.project && w.is_main)
                    .or_else(|| worktrees.iter().find(|w| w.project_id == target.project))
                    .map(|w| w.id.clone())
            })
            .with_context(|| format!("project `{query}` has no worktree"))?;
        return Ok((kind, worktree));
    }
    let recorded = fallback
        .berth_cwd
        .and_then(|cwd| worktree_for_dir(worktrees, Path::new(cwd)));
    if let Some(cwd) = conversation.cwd.as_deref() {
        let worktree = worktree_for_dir(worktrees, Path::new(cwd))
            .or(recorded)
            .with_context(|| {
                format!(
                    "conversation {} ran in {cwd}, which is in no Berth worktree; pass --dir <dir> or --project <project>, or add its repo with `berth add <dir>`",
                    conversation.session
                )
            })?;
        return Ok((kind, worktree.id.clone()));
    }
    let worktree = recorded
        .map(|w| w.id.clone())
        .or_else(|| {
            fallback
                .caller_worktree
                .filter(|id| worktrees.iter().any(|w| &w.id == *id))
                .cloned()
        })
        .or_else(|| {
            fallback
                .current_dir
                .and_then(|dir| worktree_for_dir(worktrees, dir))
                .map(|w| w.id.clone())
        })
        .with_context(|| {
            format!(
                "the search index has no folder for conversation {}, and neither the current session nor the current directory is in a Berth worktree; pass --dir <dir> or --project <project>",
                conversation.session
            )
        })?;
    Ok((kind, worktree))
}

async fn resume_conversation(
    conn: &mut Connection,
    query: &str,
    snapshot: &Snapshot,
    dir: Option<&str>,
    project: Option<&str>,
) -> Result<AgentId> {
    if dir.is_some() && project.is_some() {
        bail!("pass either `dir` or `project`, not both");
    }
    let dir_path = dir.map(local_dir).transpose()?;
    let project_dir = project.and_then(|p| local_dir(p).ok());
    let conversation = pick_conversation(query, indexed_conversations(query)?)?;
    let berth_cwd = berth_cwd_for_session(&conversation.session);
    let caller_worktree = calling_session_worktree(&snapshot.agents);
    let current_dir = std::env::current_dir().ok();
    let fallback = FallbackContext {
        dir: dir_path.as_deref(),
        project: project.map(|p| (p, project_dir.as_deref())),
        berth_cwd: berth_cwd.as_deref(),
        caller_worktree: caller_worktree.as_ref(),
        current_dir: current_dir.as_deref(),
    };
    let (kind, worktree) = conversation_target(
        &conversation,
        &snapshot.workspaces,
        &snapshot.projects,
        &snapshot.worktrees,
        &fallback,
    )?;
    let created = ask(
        conn,
        CONVERSATION_REQ,
        ClientRequest::ResumeConversation {
            req_id: CONVERSATION_REQ,
            worktree,
            kind,
            session_id: conversation.session.clone(),
            name: conversation.title.clone().unwrap_or_default(),
        },
    )
    .await?;
    match created {
        Some(EntityId::Agent(id)) => Ok(id),
        _ => bail!(
            "the daemon resumed no session for conversation {}",
            conversation.session
        ),
    }
}

async fn deliver(
    conn: &mut Connection,
    agent: &AgentId,
    backend: Backend,
    booted: bool,
    prompt: &str,
) -> Result<Value> {
    if backend == Backend::Chat {
        ask(
            conn,
            PROMPT_REQ,
            ClientRequest::AcpPrompt {
                req_id: PROMPT_REQ,
                agent: agent.clone(),
                text: prompt.to_string(),
                attachments: Vec::new(),
            },
        )
        .await?;
        return Ok(json!({ "submitted": true, "bytes": prompt.len() }));
    }
    if booted {
        tokio::time::sleep(berth_daemon::triggers::BOOT_GRACE).await;
    }
    let sent = sessions::send(agent.as_str(), prompt, true).await?;
    Ok(json!({ "submitted": sent["submitted"], "bytes": sent["bytes"] }))
}

pub(crate) async fn resume(
    query: &str,
    prompt: Option<&str>,
    dir: Option<&str>,
    project: Option<&str>,
) -> Result<Value> {
    let query = query.trim();
    if query.is_empty() {
        bail!("name the session to resume: an id, an id prefix, a name or a conversation id");
    }
    let prompt = prompt.map(str::trim).filter(|p| !p.is_empty());
    let dir = dir.map(str::trim).filter(|d| !d.is_empty());
    let project = project.map(str::trim).filter(|p| !p.is_empty());
    let mut conn = connect_or_spawn().await?;
    let s = snapshot(&mut conn).await?;
    let (id, backend, booted) = match find_any_session(&s.agents, query)? {
        Some(agent) => {
            let id = agent.id.clone();
            match step(agent) {
                Step::AlreadyLive => (id, agent.backend, false),
                Step::Restart { unarchive } => {
                    if unarchive {
                        ask(
                            &mut conn,
                            UNARCHIVE_REQ,
                            ClientRequest::UnarchiveAgent {
                                req_id: UNARCHIVE_REQ,
                                id: id.clone(),
                            },
                        )
                        .await?;
                    }
                    ask(
                        &mut conn,
                        RESTART_REQ,
                        ClientRequest::RestartAgent {
                            req_id: RESTART_REQ,
                            id: id.clone(),
                        },
                    )
                    .await?;
                    (id, agent.backend, true)
                }
            }
        }
        None => {
            let id = resume_conversation(&mut conn, query, &s, dir, project).await?;
            let agents = snapshot(&mut connect_or_spawn().await?).await?.agents;
            let backend = agents.iter().find(|a| a.id == id).map(|a| a.backend);
            (id, backend.unwrap_or_default(), true)
        }
    };
    let sent = match prompt {
        Some(prompt) => Some(deliver(&mut conn, &id, backend, booted, prompt).await?),
        None => None,
    };
    drop(conn);
    let mut conn = connect_or_spawn().await?;
    let s = snapshot(&mut conn).await?;
    let row = s
        .agents
        .iter()
        .find(|a| a.id == id)
        .map(|a| session_json(a, &s.workspaces, &s.projects, &s.worktrees))
        .with_context(|| format!("session {} resumed but is not listed", id.as_str()))?;
    let note = (!booted && sent.is_none()).then_some("the session is already running");
    Ok(json!({
        "ok": true,
        "session": row,
        "resumed": booted,
        "sent": sent,
        "note": note,
    }))
}

pub fn run_resume(
    session: String,
    prompt: Option<String>,
    dir: Option<String>,
    project: Option<String>,
) -> Result<()> {
    finish(crate::client::runtime()?.block_on(resume(
        &session,
        prompt.as_deref(),
        dir.as_deref(),
        project.as_deref(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use berth_core::{AgentStatus, ProjectId};
    use std::path::PathBuf;

    fn agent(id: &str, name: &str, alive: bool, archived: bool, ended_at: i64) -> Agent {
        Agent {
            creation_source: None,
            id: AgentId(id.into()),
            worktree_id: WorktreeId("wt".into()),
            name: name.into(),
            status: AgentStatus::Finished,
            archived,
            archived_at: 0,
            ended_at,
            unseen: false,
            status_changed_at: 0,
            kind: AgentKind::default(),
            model: None,
            effort: None,
            session_id: None,
            sort_order: 0,
            alive,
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

    fn agents() -> Vec<Agent> {
        vec![
            agent("01LIVE", "live", true, false, 0),
            agent("01ENDED", "ended", false, false, 5),
            Agent {
                session_id: Some("conv-7".into()),
                ..agent("02ARCH", "archived", false, true, 0)
            },
            agent("03DEAD", "dead", false, false, 0),
            agent("04TWIN", "twin", false, false, 5),
            agent("05TWIN", "twin", false, true, 0),
        ]
    }

    #[test]
    fn resume_finds_ended_and_archived_sessions_that_send_does_not() {
        let all = agents();
        let found = |q: &str| find_any_session(&all, q).unwrap().map(|a| a.id.as_str());
        assert_eq!(found("ended"), Some("01ENDED"));
        assert_eq!(found("02A"), Some("02ARCH"));
        assert_eq!(found("conv-7"), Some("02ARCH"));
        assert_eq!(found("nothing"), None);
        assert!(sessions::resolve_session(&all, "ended").is_err());
        assert!(sessions::resolve_session(&all, "02A").is_err());
        let err = find_any_session(&all, "twin").unwrap_err().to_string();
        assert!(err.contains("04TWIN") && err.contains("05TWIN"), "{err}");
        assert!(find_any_session(&all, "0").is_err());
    }

    #[test]
    fn a_live_session_is_left_running_and_the_rest_come_back() {
        let all = agents();
        assert_eq!(step(&all[0]), Step::AlreadyLive);
        assert_eq!(step(&all[1]), Step::Restart { unarchive: true });
        assert_eq!(step(&all[2]), Step::Restart { unarchive: true });
        assert_eq!(step(&all[3]), Step::Restart { unarchive: false });
    }

    fn worktree(id: &str, path: &str) -> Worktree {
        Worktree {
            id: WorktreeId(id.into()),
            project_id: ProjectId("p".into()),
            path: PathBuf::from(path),
            branch: id.into(),
            is_main: id == "root",
            sort_order: 0,
        }
    }

    fn conversation(harness: &str, cwd: Option<&str>) -> IndexedConversation {
        IndexedConversation {
            harness: harness.into(),
            session: "conv-1".into(),
            path: "/conv-1.jsonl".into(),
            title: None,
            cwd: cwd.map(str::to_string),
            branch: None,
            mtime: 1,
        }
    }

    #[test]
    fn a_conversation_resumes_in_the_deepest_worktree_holding_its_folder() {
        let worktrees = vec![
            worktree("root", "/no/such/repo"),
            worktree("fix", "/no/such/repo/.worktrees/fix"),
        ];
        let empty = FallbackContext::default();
        let target = |c: &IndexedConversation, fb: &FallbackContext<'_>| {
            conversation_target(c, &[], &[], &worktrees, fb)
        };
        assert_eq!(
            target(
                &conversation("codex", Some("/no/such/repo/.worktrees/fix/src")),
                &empty,
            )
            .unwrap(),
            (AgentKind::Codex, WorktreeId("fix".into()))
        );
        assert_eq!(
            target(&conversation("claude", Some("/no/such/repo")), &empty)
                .unwrap()
                .1,
            WorktreeId("root".into())
        );
        let main_of_a_deleted_worktree = FallbackContext {
            berth_cwd: Some("/no/such/repo"),
            ..Default::default()
        };
        assert_eq!(
            target(
                &conversation("claude", Some("/no/such/repo-worktrees/gone")),
                &main_of_a_deleted_worktree,
            )
            .unwrap()
            .1,
            WorktreeId("root".into())
        );
        let err = target(&conversation("claude", Some("/elsewhere")), &empty)
            .unwrap_err()
            .to_string();
        assert!(err.contains("no Berth worktree"), "{err}");
        assert!(target(&conversation("claude", None), &empty).is_err());
        let acp_err = target(&conversation("acp", Some("/no/such/repo")), &empty)
            .unwrap_err()
            .to_string();
        assert!(acp_err.contains("antigravity"), "{acp_err}");
        let caller = WorktreeId("fix".into());
        assert_eq!(
            target(
                &conversation("antigravity", None),
                &FallbackContext {
                    caller_worktree: Some(&caller),
                    current_dir: Some(Path::new("/no/such/repo")),
                    ..Default::default()
                },
            )
            .unwrap(),
            (AgentKind::Antigravity, WorktreeId("fix".into()))
        );
        assert_eq!(
            target(
                &conversation("antigravity", None),
                &FallbackContext {
                    current_dir: Some(Path::new("/no/such/repo")),
                    ..Default::default()
                },
            )
            .unwrap(),
            (AgentKind::Antigravity, WorktreeId("root".into()))
        );
        assert_eq!(
            target(
                &conversation("antigravity", Some("/elsewhere")),
                &FallbackContext {
                    dir: Some(Path::new("/no/such/repo/.worktrees/fix")),
                    ..Default::default()
                },
            )
            .unwrap(),
            (AgentKind::Antigravity, WorktreeId("fix".into()))
        );
    }

    #[test]
    fn several_matching_conversations_are_listed_not_guessed() {
        assert!(pick_conversation("c", Vec::new()).is_err());
        let one = conversation("claude", None);
        assert_eq!(pick_conversation("c", vec![one.clone()]).unwrap(), one);
        let two = IndexedConversation {
            session: "conv-2".into(),
            ..one.clone()
        };
        let err = pick_conversation("conv", vec![one, two])
            .unwrap_err()
            .to_string();
        assert!(err.contains("conv-1") && err.contains("conv-2"), "{err}");
    }
}
