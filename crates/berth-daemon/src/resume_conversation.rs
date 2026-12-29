use crate::not_found;
use berth_core::host_text;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{bail, Context, Result};
use berth_core::{
    Agent, AgentId, AgentKind, AgentStatus, Backend, Entity, EntityId, OrphanedSession,
    ServerEvent, SessionRef, TerminalId, Worktree, WorktreeId,
};

use crate::acp::{profile_copy, providers};
use crate::agent;
use crate::pty::{DEFAULT_COLS, DEFAULT_ROWS};
use crate::registry::{cli_missing_message, epoch_ms, sanitize_title, Daemon};

static ONE_CLI_PER_TRANSCRIPT: Mutex<()> = Mutex::new(());

impl Daemon {
    pub async fn resume_orphaned_session(
        self: &Arc<Self>,
        session_id: &str,
        worktree_id: &WorktreeId,
    ) -> Result<EntityId> {
        let worktree = self
            .store
            .get_worktree(worktree_id)?
            .with_context(not_found::worktree)?;
        let (project, live) = self.project_with_worktrees(&worktree.project_id)?;
        let orphan = crate::orphans::list(&self.store, &project, &live, true)?
            .into_iter()
            .find(|o| o.session_id == session_id)
            .with_context(|| {
                host_text!(
                    "daemon.sessionGone",
                    "that session is not on record any more"
                )
            })?;
        if let Some(id) = self
            .reopen_owner(orphan.kind, session_id, &worktree)
            .await?
        {
            return Ok(id);
        }
        let name = orphan.name.clone();
        self.resume_as_it_ran(
            &worktree,
            &live,
            orphan.kind,
            session_id,
            name,
            Some(&orphan),
        )
        .await
    }

    pub async fn resume_conversation(
        self: &Arc<Self>,
        worktree_id: &WorktreeId,
        kind: AgentKind,
        session_id: &str,
        name: &str,
    ) -> Result<EntityId> {
        if agent::terminal(kind).is_none() {
            bail!(host_text!(
                "daemon.onlyAgentConversationsResume",
                "only a Claude, Codex or Grok conversation resumes as an agent"
            ));
        }
        let session_id = session_id.trim();
        if session_id.is_empty() {
            bail!(host_text!(
                "daemon.noConversation",
                "no conversation to resume"
            ));
        }
        let worktree = self
            .store
            .get_worktree(worktree_id)?
            .with_context(not_found::worktree)?;
        if let Some(id) = self.reopen_owner(kind, session_id, &worktree).await? {
            return Ok(id);
        }
        let (project, live) = self.project_with_worktrees(&worktree.project_id)?;
        let orphan_record = crate::orphans::list(&self.store, &project, &live, true)?
            .into_iter()
            .find(|o| o.session_id == session_id)
            .or(self.store.get_orphaned_session(session_id)?);
        let given = sanitize_title(name);
        let name = match &orphan_record {
            Some(o) if !o.live || given.is_empty() => o.name.clone(),
            _ if given.is_empty() => session_id.chars().take(8).collect(),
            _ => given,
        };
        self.resume_as_it_ran(
            &worktree,
            &live,
            kind,
            session_id,
            name,
            orphan_record.as_ref(),
        )
        .await
    }

    async fn reopen_owner(
        self: &Arc<Self>,
        kind: AgentKind,
        session_id: &str,
        worktree: &Worktree,
    ) -> Result<Option<EntityId>> {
        self.refuse_unresumable(kind, session_id).await?;
        let Some(owner) = self.owning_agent(session_id)? else {
            return Ok(None);
        };
        let id = self.resume_in_owner_row(owner, worktree)?;
        self.retire_idle_host_terminals(session_id).await;
        Ok(Some(EntityId::Agent(id)))
    }

    async fn resume_as_it_ran(
        self: &Arc<Self>,
        worktree: &Worktree,
        live: &[Worktree],
        kind: AgentKind,
        session_id: &str,
        name: String,
        record: Option<&OrphanedSession>,
    ) -> Result<EntityId> {
        let (provider, backend) = crate::orphans::origin(record, kind, session_id);
        let creation_source = record.and_then(|o| o.creation_source);
        let id = match backend {
            Backend::Chat => {
                let provider = provider.unwrap_or_else(|| kind.as_str().into());
                self.resume_in_chat(worktree, live, &provider, session_id, &name, record)?
            }
            Backend::Terminal => {
                let transcripts = agent::transcripts(kind);
                if let Some(projects) =
                    crate::orphans::claude_projects_dir().filter(|_| transcripts)
                {
                    if let Err(e) = carry_transcript_into_reach(
                        &self.store,
                        &projects,
                        session_id,
                        live,
                        worktree,
                    ) {
                        tracing::warn!(error = %e, "transcript carry failed");
                    }
                }
                let notice = record
                    .filter(|_| transcripts)
                    .and_then(|o| crate::orphans::resume_notice(o, worktree));
                self.spawn_resumed(
                    worktree,
                    kind,
                    session_id,
                    name,
                    notice.as_deref(),
                    creation_source,
                )?
            }
        };
        if record.is_some() {
            if let Err(e) = self.store.set_orphan_resumed(session_id) {
                tracing::warn!(error = %e, "stamping the resumed orphan failed");
            }
        }
        self.retire_idle_host_terminals(session_id).await;
        Ok(EntityId::Agent(id))
    }

    fn resume_in_chat(
        self: &Arc<Self>,
        worktree: &Worktree,
        live: &[Worktree],
        provider: &str,
        session_id: &str,
        name: &str,
        record: Option<&OrphanedSession>,
    ) -> Result<AgentId> {
        let config = crate::config::Config::load().providers;
        if providers::resolve(&config, provider).is_none() {
            bail!(host_text!(
                "daemon.sessionProfileGone",
                "the profile this session ran in (`{id}`) is no longer set up in Berth, so the session was not resumed",
                id = provider
            ));
        }
        providers::ensure_git_scope(&config, provider, &worktree.path)?;
        let _gate = ONE_CLI_PER_TRANSCRIPT
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.refuse_if_an_agent_runs(session_id)?;
        let mut history = self.orphaned_history(session_id)?;
        if AgentKind::of_provider(provider).has_claude_project_history() {
            let missing = || {
                host_text!(
                    "daemon.sessionHistoryMissing",
                    "Claude has no saved conversation for this session, so there is nothing to resume"
                )
            };
            let projects = crate::orphans::projects_dir(Some(provider)).with_context(missing)?;
            carry_transcript_into_reach(&self.store, &projects, session_id, live, worktree)?;
            let transcript = crate::orphans::find_transcript_under(&projects, session_id)
                .with_context(missing)?;
            if history.is_empty() {
                history = profile_copy::legacy_history(&transcript);
            }
        }
        let id = self.open_chat_on(
            &worktree.id,
            name,
            provider,
            session_id,
            history,
            record.and_then(|o| o.creation_source),
        )?;
        let notice = record.and_then(|o| crate::orphans::resume_notice(o, worktree));
        if let Some(notice) = notice {
            let (daemon, id) = (self.clone(), id.clone());
            tokio::spawn(async move {
                if let Err(error) = daemon.acp_instruct(&id, &notice).await {
                    tracing::warn!(agent = %id, %error, "the resume notice failed");
                }
            });
        }
        Ok(id)
    }

    async fn refuse_unresumable(&self, kind: AgentKind, session_id: &str) -> Result<()> {
        if kind.requires_cli_binary() && !self.cli_available_for_create(kind).await {
            bail!(cli_missing_message(kind));
        }
        self.refuse_if_an_agent_runs(session_id)?;
        if let Some(terminal) = self.terminal_running_claude_on(session_id).await {
            bail!(host_text!(
                "daemon.conversationInTerminal",
                "that conversation is running in the terminal \"{terminal}\" — close it first",
                terminal = terminal
            ));
        }
        Ok(())
    }

    fn refuse_if_an_agent_runs(&self, session_id: &str) -> Result<()> {
        let running = self
            .store
            .agent_ids_by_session_id(session_id)?
            .into_iter()
            .any(|id| self.is_alive(&SessionRef::Agent(id)));
        if running {
            bail!(host_text!(
                "daemon.conversationAlreadyRunning",
                "that conversation is already running — stop its session first"
            ));
        }
        Ok(())
    }

    async fn terminal_running_claude_on(&self, session_id: &str) -> Option<String> {
        let terminals: Vec<(TerminalId, u32)> = self
            .session_pids()
            .into_iter()
            .filter_map(|(sref, pid, _)| match sref {
                SessionRef::Terminal(id) => Some((id, pid)),
                SessionRef::Agent(_) => None,
            })
            .collect();
        if terminals.is_empty() {
            return None;
        }
        let wanted = session_id.to_string();
        let found = tokio::task::spawn_blocking(move || {
            let table = berth_core::platform::process_table();
            let dir = crate::cli_title::claude_sessions_dir();
            crate::cli_title::terminal_sessions(&table, &terminals, &dir)
                .into_iter()
                .find(|(_, running)| *running == wanted)
                .map(|(id, _)| id)
        })
        .await
        .ok()
        .flatten()?;
        let name = self
            .store
            .get_terminal(&found)
            .ok()
            .flatten()
            .map(|terminal| terminal.name)
            .unwrap_or_else(|| found.to_string());
        Some(name)
    }

    fn owning_agent(&self, session_id: &str) -> Result<Option<Agent>> {
        let mut owners = Vec::new();
        for id in self.store.agent_ids_by_session_id(session_id)? {
            if let Some(agent) = self.store.get_agent(&id)? {
                owners.push(agent);
            }
        }
        owners.sort_by_key(|agent| agent.archived);
        Ok(owners.into_iter().next())
    }

    fn resume_in_owner_row(self: &Arc<Self>, owner: Agent, worktree: &Worktree) -> Result<AgentId> {
        let _gate = ONE_CLI_PER_TRANSCRIPT
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let sref = SessionRef::Agent(owner.id.clone());
        if self.is_alive(&sref) {
            bail!(host_text!(
                "daemon.conversationAlreadyRunning",
                "that conversation is already running — stop its session first"
            ));
        }
        if let Some(profile) = owner.acp_provider.as_deref() {
            if berth_core::claude_profiles::is_profile(profile) {
                let origin = self
                    .store
                    .get_worktree(&owner.worktree_id)?
                    .with_context(not_found::worktree)?;
                crate::acp::providers::ensure_git_scope(
                    &crate::config::Config::load().providers,
                    profile,
                    &origin.path,
                )?;
            }
        }
        if owner.archived {
            self.unarchive_agent(&owner.id)?;
        }
        if owner.backend == Backend::Chat {
            self.resume_acp_agent(&owner.id)?;
            return Ok(owner.id);
        }
        if owner.worktree_id != worktree.id {
            if let Err(e) = self.move_agent(&owner.id, &worktree.id) {
                tracing::warn!(agent = %owner.id, error = %e, "the conversation resumes in its own worktree");
            }
        }
        self.ensure_session(&sref, DEFAULT_COLS, DEFAULT_ROWS)?;
        Ok(owner.id)
    }

    fn spawn_resumed(
        self: &Arc<Self>,
        worktree: &Worktree,
        kind: AgentKind,
        session_id: &str,
        name: String,
        notice: Option<&str>,
        creation_source: Option<berth_core::SessionCreationSource>,
    ) -> Result<AgentId> {
        let _gate = ONE_CLI_PER_TRANSCRIPT
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.refuse_if_an_agent_runs(session_id)?;
        let agent = Agent {
            creation_source,
            id: AgentId::generate(),
            worktree_id: worktree.id.clone(),
            name,
            status: AgentStatus::Fresh,
            archived: false,
            archived_at: 0,
            ended_at: 0,
            unseen: false,
            kind,
            model: None,
            effort: None,
            session_id: Some(session_id.to_string()),
            sort_order: 0,
            status_changed_at: epoch_ms(),
            alive: false,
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
        };
        self.store.insert_agent(&agent)?;
        let spawned =
            self.spawn_agent_session_with(&agent, worktree, DEFAULT_COLS, DEFAULT_ROWS, notice);
        self.rollback_agent_on_spawn_error(&agent.id, spawned)?;
        let mut broadcast_agent = agent.clone();
        broadcast_agent.alive = true;
        self.broadcast(ServerEvent::EntityUpserted {
            entity: Entity::Agent(Box::new(broadcast_agent)),
        });
        Ok(agent.id)
    }

    async fn retire_idle_host_terminals(self: &Arc<Self>, session_id: &str) {
        let terminals = match self.store.load_tree() {
            Ok((_, _, _, terminals)) => terminals,
            Err(e) => {
                tracing::warn!(error = %e, "looking for the conversation's old terminal failed");
                return;
            }
        };
        let hosts: Vec<(TerminalId, Option<Option<u32>>)> = terminals
            .into_iter()
            .filter(|terminal| terminal.session_id.as_deref() == Some(session_id))
            .map(|terminal| {
                let shell_pid = self
                    .session(&SessionRef::Terminal(terminal.id.clone()))
                    .map(|session| session.child_pid);
                (terminal.id, shell_pid)
            })
            .collect();
        if hosts.is_empty() {
            return;
        }
        let idle = tokio::task::spawn_blocking(move || {
            hosts
                .into_iter()
                .filter(|(_, shell_pid)| match shell_pid {
                    None => true,
                    Some(None) => false,
                    Some(Some(pid)) => !berth_core::platform::has_child_processes(*pid),
                })
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        for id in idle {
            if let Err(e) = self.close_terminal(&id) {
                tracing::warn!(terminal = %id, error = %e, "closing the conversation's old terminal failed");
            }
        }
    }
}

fn carry_transcript_into_reach(
    store: &crate::store::Store,
    projects: &Path,
    session_id: &str,
    live: &[Worktree],
    worktree: &Worktree,
) -> std::io::Result<()> {
    let checkouts: Vec<PathBuf> = live.iter().map(|w| w.path.clone()).collect();
    let (checkouts, target) =
        crate::workspace_worktree::transcript_reach(store, worktree, checkouts);
    crate::orphans::carry_transcript(projects, session_id, &checkouts, &target)
}
