use crate::client::{connect_or_spawn, runtime, Connection, ONE_SHOT_REQ_ID};
use crate::routing::ask_on;
use crate::sessions::{self, finish, snapshot, Snapshot};
use anyhow::{bail, ensure, Context, Result};
use berth_core::acp::{AcpSessionState, QueueId};
use berth_core::{Agent, AgentStatus, Backend, ClientRequest, ServerEvent};
use serde_json::{json, Value};

mod changes;

#[derive(clap::Args)]
pub(crate) struct Target {
    #[arg(help = "Session id, unique id prefix or exact name")]
    session: String,
    #[arg(
        long,
        help = "Resolve the target and show the request without sending it"
    )]
    dry_run: bool,
}

#[derive(clap::Subcommand)]
pub(crate) enum Command {
    #[command(about = "Read session state, profile, usage and context without waking the agent")]
    Inspect { session: String },
    #[command(about = "List active chat subagents")]
    Subagents { session: String },
    #[command(about = "Read or change the chat queue by stable message id")]
    Queue {
        #[command(flatten)]
        target: Target,
        #[command(subcommand)]
        operation: Option<QueueCommand>,
    },
    #[command(
        about = "Cancel the current chat turn and clear queued prompts, keeping the session open"
    )]
    Stop(Target),
    #[command(about = "Restart a session, resuming its saved conversation if available")]
    Restart(Target),
    #[command(about = "Stop and archive a session")]
    Archive(Target),
    #[command(about = "Remove a session from the archive")]
    Unarchive(Target),
    #[command(about = "Change the model of an idle session (restarts a terminal agent)")]
    Model {
        #[command(flatten)]
        target: Target,
        model: String,
    },
    #[command(about = "Change the reasoning effort of an idle chat")]
    Effort {
        #[command(flatten)]
        target: Target,
        effort: String,
    },
    #[command(about = "Request context compaction on a supported chat")]
    Compact(Target),
    #[command(about = "List the checkpoints of a session")]
    Checkpoints { session: String },
    #[command(about = "Show tracked edits and untracked file names in the session worktree")]
    Diff { session: String },
    #[command(about = "List registered projects")]
    Projects,
    #[command(about = "List worktrees and the open sessions in each")]
    Worktrees {
        #[arg(long)]
        project: Option<String>,
    },
}

#[derive(clap::Subcommand)]
pub(crate) enum QueueCommand {
    #[command(about = "Submit text after the current turn even when live steering is available")]
    Add {
        #[arg(required = true, num_args=1..)]
        text: Vec<String>,
    },
    #[command(about = "Replace a queued prompt by id")]
    Edit {
        id: u64,
        #[arg(required = true, num_args=1..)]
        text: Vec<String>,
    },
    #[command(about = "Remove a queued prompt by id")]
    Remove { id: u64 },
    #[command(about = "Send a queued prompt immediately")]
    SendNow { id: u64 },
}

#[derive(Debug)]
pub(crate) enum Action {
    Inspect,
    Subagents,
    Queue,
    Add(String),
    Edit(u64, String),
    Remove(u64),
    SendNow(u64),
    End { now: bool },
    Stop,
    Restart,
    Archive,
    Unarchive,
    Rename(String),
    Model(String),
    Effort(String),
    Compact,
    Checkpoints,
    Diff,
}

pub(crate) fn run(command: Command) -> Result<()> {
    use Command::*;
    let (target, action) = match command {
        Projects => return finish(runtime()?.block_on(inventory(None, false))),
        Worktrees { project } => {
            return finish(runtime()?.block_on(inventory(project.as_deref(), true)))
        }
        Inspect { session } => return run_action(session, Action::Inspect, false),
        Subagents { session } => return run_action(session, Action::Subagents, false),
        Checkpoints { session } => return run_action(session, Action::Checkpoints, false),
        Diff { session } => return run_action(session, Action::Diff, false),
        Queue { target, operation } => (
            target,
            match operation {
                None => Action::Queue,
                Some(QueueCommand::Add { text }) => Action::Add(text.join(" ")),
                Some(QueueCommand::Edit { id, text }) => Action::Edit(id, text.join(" ")),
                Some(QueueCommand::Remove { id }) => Action::Remove(id),
                Some(QueueCommand::SendNow { id }) => Action::SendNow(id),
            },
        ),
        Stop(t) => (t, Action::Stop),
        Restart(t) => (t, Action::Restart),
        Archive(t) => (t, Action::Archive),
        Unarchive(t) => (t, Action::Unarchive),
        Compact(t) => (t, Action::Compact),
        Model { target, model } => (target, Action::Model(model)),
        Effort { target, effort } => (target, Action::Effort(effort)),
    };
    run_action(target.session, action, target.dry_run)
}

pub(crate) fn run_action(session: String, action: Action, dry_run: bool) -> Result<()> {
    finish(runtime()?.block_on(execute(&session, action, dry_run)))
}

pub(crate) async fn inventory(project: Option<&str>, trees: bool) -> Result<Value> {
    let mut conn = connect_or_spawn().await?;
    let tree = snapshot(&mut conn).await?;
    if !trees {
        let projects: Vec<_> = tree.projects.iter().map(|p|json!({
            "id":p.id,"name":p.name,"path":p.repo_path,"workspace_id":p.workspace_id,
            "workspace":tree.workspaces.iter().find(|w| w.id==p.workspace_id).map(|w|&w.name)
        })).collect();
        return Ok(json!({"ok":true,"projects":projects}));
    }
    let mut rows = Vec::new();
    for wt in &tree.worktrees {
        let Some(p) = tree.projects.iter().find(|p| p.id == wt.project_id) else {
            continue;
        };
        if project.is_some_and(|s| s != p.name && s != p.id.as_str()) {
            continue;
        }
        let sessions: Vec<_> = tree
            .agents
            .iter()
            .filter(|a| a.worktree_id == wt.id && !a.archived && !a.is_ended())
            .map(|a| json!({"id":a.id,"name":a.name,"alive":a.alive}))
            .collect();
        rows.push(
            json!({"id":wt.id,"path":wt.path,"branch":wt.branch,"root":wt.is_main,
            "project":p.name,"project_id":p.id,"sessions":sessions}),
        );
    }
    Ok(json!({"ok":true,"worktrees":rows}))
}

async fn state(conn: &mut Connection, a: &Agent) -> Result<Box<AcpSessionState>> {
    ensure!(a.backend == Backend::Chat, "requires a chat session");
    let request = ClientRequest::InspectSession {
        req_id: ONE_SHOT_REQ_ID,
        id: a.id.clone(),
    };
    match ask_on(conn, request).await? {
        ServerEvent::AcpSessionState { agent, state, .. } if agent == a.id => Ok(state),
        _ => bail!("unexpected state reply"),
    }
}

async fn inspect(conn: &mut Connection, tree: &Snapshot, a: &Agent) -> Result<Value> {
    let mut row = sessions::session_json(a, &tree.workspaces, &tree.projects, &tree.worktrees);
    row["backend"] = json!(a.backend);
    row["effort"] = json!(a.effort);
    row["routed_from"] = json!(a.routed_from);
    row["provider_error"] = json!(a.provider_error);
    row["worktree_id"] = json!(a.worktree_id);
    row["usage"] = sessions::usage_by_agent()
        .await
        .remove(a.id.as_str())
        .unwrap_or_default();
    if a.backend == Backend::Chat {
        let chat = state(conn, a).await?;
        row["context"] = json!(chat.context);
        row["capabilities"] = json!(chat.caps);
        row["subagents"] = json!(chat.subagents);
        row["queue_length"] = json!(chat.queue.len());
        row["compacting"] = json!(chat.compacting);
    }
    Ok(json!({"ok":true,"session":row}))
}

pub(crate) async fn execute(query: &str, action: Action, dry_run: bool) -> Result<Value> {
    use Action::*;
    let mut conn = connect_or_spawn().await?;
    let tree = snapshot(&mut conn).await?;
    let a = match action {
        Unarchive => sessions::archived_session(&tree.agents, query)?,
        Inspect | Diff | Checkpoints => {
            sessions::find_any_session(&tree.agents, query)?.context("no matching session")?
        }
        _ => sessions::resolve_session(&tree.agents, query)?,
    };
    let id = a.id.clone();
    let req_id = ONE_SHOT_REQ_ID;
    let chat = a.backend == Backend::Chat;
    let idle = !matches!(a.status, AgentStatus::Running | AgentStatus::NeedsFeedback);
    let request = match action {
        Inspect => return inspect(&mut conn, &tree, a).await,
        Diff => {
            let wt = tree
                .worktrees
                .iter()
                .find(|wt| wt.id == a.worktree_id)
                .context("worktree missing")?;
            return changes::read(&wt.path, &id);
        }
        Checkpoints => {
            let list = ClientRequest::ListCheckpoints {
                req_id,
                agent: id.clone(),
            };
            let ServerEvent::Checkpoints { checkpoints, .. } = ask_on(&mut conn, list).await?
            else {
                bail!("unexpected checkpoint reply")
            };
            return Ok(json!({"ok":true,"session":id,"checkpoints":checkpoints}));
        }
        Subagents => {
            let state = state(&mut conn, a).await?;
            return Ok(json!({"ok":true,"session":id,"subagents":state.subagents}));
        }
        Queue => {
            let state = state(&mut conn, a).await?;
            return Ok(json!({"ok":true,"session":id,"queue":state.queue}));
        }
        Add(text) => {
            ensure!(
                chat && a.alive && !text.trim().is_empty(),
                "a live chat and non-empty text are required"
            );
            ensure!(
                !text.trim_start().starts_with('/'),
                "use send for slash commands"
            );
            ClientRequest::QueueAcpPrompt {
                req_id,
                agent: id,
                text,
            }
        }
        Edit(n, text) => {
            ensure!(
                chat && !text.trim().is_empty(),
                "a chat and non-empty text are required"
            );
            ClientRequest::AcpEditQueued {
                req_id,
                agent: id,
                id: QueueId(n),
                text,
            }
        }
        Remove(n) => ClientRequest::AcpRemoveQueued {
            req_id,
            agent: id,
            id: QueueId(n),
        },
        SendNow(n) => ClientRequest::AcpSendQueuedNow {
            req_id,
            agent: id,
            id: QueueId(n),
        },
        End { now: true } => ClientRequest::EndAgent { req_id, id },
        End { now: false } => ClientRequest::EndSelf { req_id, id },
        Stop => {
            ensure!(
                chat,
                "stop cancels chat turns only; use end-session --now to end a terminal"
            );
            ClientRequest::CancelAcpTurn { req_id, id }
        }
        Restart => ClientRequest::RestartAgent { req_id, id },
        Archive => ClientRequest::ArchiveAgent { req_id, id },
        Unarchive => ClientRequest::UnarchiveAgent { req_id, id },
        Rename(name) => {
            ensure!(!name.trim().is_empty(), "name cannot be empty");
            ClientRequest::RenameAgent { req_id, id, name }
        }
        Model(ref value) | Effort(ref value) => {
            ensure!(
                idle && !value.trim().is_empty(),
                "wait for an idle session and provide a non-empty value"
            );
            let model = matches!(action, Model(_));
            if chat {
                ClientRequest::SetConfigOption {
                    req_id,
                    agent: id,
                    id: if model { "model" } else { "effort" }.into(),
                    value: value.clone(),
                }
            } else {
                ensure!(model, "effort requires chat");
                ClientRequest::SwitchAgentModel {
                    req_id,
                    id,
                    model: Some(value.clone()),
                }
            }
        }
        Compact => {
            let state = state(&mut conn, a).await?;
            ensure!(
                a.alive && idle && !state.compacting,
                "wait for a live idle chat"
            );
            ensure!(
                state.caps.compact
                    || state
                        .commands
                        .iter()
                        .any(|c| c.source.as_deref() == Some("runtime")
                            && c.name
                                .trim_start_matches('/')
                                .eq_ignore_ascii_case("compact")),
                "this agent does not offer compaction"
            );
            ClientRequest::AcpPrompt {
                req_id,
                agent: id,
                text: "/compact".into(),
                attachments: vec![],
            }
        }
    };
    let session =
        json!({"id":a.id,"name":a.name,"profile":a.acp_provider,"status":a.status.as_str()});
    if dry_run {
        return Ok(json!({"ok":true,"dry_run":true,"session":session,"request":request}));
    }
    ensure!(
        matches!(ask_on(&mut conn, request).await?, ServerEvent::Ack { .. }),
        "unexpected control reply"
    );
    Ok(json!({"ok":true,"session":{"id":a.id},"accepted":true}))
}
