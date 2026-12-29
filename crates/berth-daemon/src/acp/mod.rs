mod blobs;
mod catalog;
mod chat;
pub mod conn;
mod context;
mod driver;
use driver::codex_profile;
mod extensions;
mod fallback;
mod files;
pub(crate) mod history;
mod latency;
mod launch;
mod lifecycle;
pub mod map;
mod mcp;
#[cfg(test)]
mod mock;
mod persist;
pub(crate) mod profile_copy;
mod prompt;
mod provider_notice;
pub mod providers;
mod questions;
mod relocate;
#[cfg(test)]
mod replay;
mod rewind;
mod shared_hooks;
mod shim;
mod slash;
pub(crate) use slash::parse_command;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod ticket_tests;
pub mod transcript;
#[cfg(windows)]
mod windows_role;
pub mod wire;

use crate::not_found;
use crate::registry::Daemon;
use crate::status::HookEvent;
use anyhow::{bail, Context, Result};
use berth_core::acp::{
    AcpCommand, AcpHistoryRow, AcpItem, AcpItemAt, AcpSessionState, FeedbackAnswer, OptionCategory,
    QuestionForm,
};
use berth_core::host_text;
use berth_core::WorktreeId;
use berth_core::{AgentId, Backend, EntityId, FeedbackKind, FeedbackRequest, ServerEvent};
use conn::{Conn, Inbound};
pub(crate) use driver::builtin_models;
pub(crate) use launch::ChatLaunch;
use providers::AcpProvider;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};
use tokio::time::sleep_until;
use transcript::Transcript;
use wire::Host;

const SESSION_READY_TIMEOUT: Duration = Duration::from_secs(180);
const ACP_PROTOCOL_VERSION: u64 = 1;
const METHOD_NOT_FOUND: i64 = -32601;
const AUTO_TITLE_CHARS: usize = 60;

#[derive(Default)]
pub struct AcpSessions {
    live: Mutex<HashMap<AgentId, Arc<AcpLive>>>,
    blobs: blobs::Blobs,
    persist: persist::Persist,
    history_detail: history::DetailCache,
    history_order: Mutex<u64>,
    latency: latency::Latency,
    skip_terminal_spawn: AtomicBool,
    #[cfg(test)]
    shared_setup_root: Mutex<Option<PathBuf>>,
}

impl AcpSessions {
    pub(crate) fn turn_open(&self, agent: &AgentId) -> Option<bool> {
        self.get(agent)
            .map(|live| live.turn_open.load(Ordering::SeqCst))
    }

    pub fn is_live(&self, agent: &AgentId) -> bool {
        self.live.lock().unwrap().contains_key(agent)
    }

    pub fn pids(&self) -> Vec<(AgentId, u32)> {
        let live: Vec<(AgentId, Arc<AcpLive>)> = self
            .live
            .lock()
            .unwrap()
            .iter()
            .map(|(id, live)| (id.clone(), live.clone()))
            .collect();
        live.into_iter()
            .filter_map(|(id, live)| Some((id, live.conn.pid()?)))
            .collect()
    }

    pub(crate) fn live_sessions(&self) -> Vec<(AgentId, String)> {
        self.live
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(id, live)| Some((id.clone(), live.current_session_id()?)))
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn shared_setup_root(&self) -> Option<PathBuf> {
        self.shared_setup_root.lock().unwrap().clone()
    }

    fn get(&self, agent: &AgentId) -> Option<Arc<AcpLive>> {
        self.live.lock().unwrap().get(agent).cloned()
    }

    fn remove_if_same(&self, agent: &AgentId, live: &Arc<AcpLive>) -> bool {
        let mut map = self.live.lock().unwrap();
        if map.get(agent).is_some_and(|l| Arc::ptr_eq(l, live)) {
            map.remove(agent);
            return true;
        }
        false
    }

    pub fn kill(&self, agent: &AgentId) {
        if let Some(live) = self.live.lock().unwrap().remove(agent) {
            live.conn.kill();
        }
    }

    pub fn kill_all(&self) {
        for (_, live) in self.live.lock().unwrap().drain() {
            live.conn.kill();
        }
    }
}

enum Pending {
    Permission {
        rpc_id: Value,
        option_ids: Vec<String>,
    },
    Question {
        rpc_id: Value,
        form: QuestionForm,
        reply: questions::Reply,
    },
    SignIn {
        method_ids: Vec<String>,
        cwd: PathBuf,
        previous_session: Option<String>,
    },
}

impl Pending {
    fn cancel_reply(&self) -> Option<(Value, Value)> {
        match self {
            Pending::Permission { rpc_id, .. } => Some((rpc_id.clone(), cancelled_outcome())),
            Pending::Question { rpc_id, reply, .. } => Some((rpc_id.clone(), reply.cancel())),
            Pending::SignIn { .. } => None,
        }
    }
}

struct QueuedFeedback {
    request_id: String,
    pending: Pending,
    request: FeedbackRequest,
}

type SessionReady = Option<Result<String, String>>;

struct AcpLive {
    conn: Arc<Conn>,
    provider_id: String,
    provider_name: String,
    cwd: PathBuf,
    ready: watch::Sender<SessionReady>,
    new_codex_rollout: Mutex<Option<(String, PathBuf)>>,
    turn_open: AtomicBool,
    retry_notice_shown: AtomicBool,
    compacting: AtomicBool,
    can_cancel_compaction: bool,
    requires_exact_resume: bool,
    feedback_queue: Mutex<VecDeque<QueuedFeedback>>,
    next_feedback_id: AtomicU64,
    transcript: Mutex<Transcript>,
    capabilities: Mutex<lifecycle::Capabilities>,
    notifications_handled: AtomicU64,
    replay_until: AtomicU64,
    last_active: Mutex<Instant>,
    state: Mutex<AcpSessionState>,
    context_observation: Mutex<context::Observation>,
    changing_model: AtomicU64,
    runtime_commands: Mutex<Vec<AcpCommand>>,
    skills: Mutex<catalog::PromptSkills>,
    native_skills: Mutex<Option<Vec<catalog::DiscoveredSkill>>>,
    next_queue_id: AtomicU64,
    prompt_item: Mutex<Option<AcpItemAt>>,
    shared_hooks: Mutex<Option<shared_hooks::SharedHooks>>,
    guidance_sent: AtomicBool,
}

impl AcpLive {
    fn fire_shared_hooks(&self, fired: shared_hooks::Fired) {
        if let Some(hooks) = self.shared_hooks.lock().unwrap().as_ref() {
            hooks.fire(fired);
        }
    }

    async fn session_id(&self) -> Result<String> {
        let mut rx = self.ready.subscribe();
        let ready = tokio::time::timeout(SESSION_READY_TIMEOUT, rx.wait_for(Option::is_some))
            .await
            .with_context(|| {
                host_text!(
                    "daemon.agentStartTimeout",
                    "{name} did not start in time",
                    name = self.provider_name
                )
            })?
            .with_context(|| {
                host_text!("daemon.agentConnectionDropped", "agent connection dropped")
            })?
            .clone();
        match ready {
            Some(Ok(sid)) => Ok(sid),
            Some(Err(e)) => bail!("{e}"),
            None => unreachable!("waited for Some"),
        }
    }

    fn touch(&self) {
        *self.last_active.lock().unwrap() = Instant::now();
    }

    fn current_session_id(&self) -> Option<String> {
        self.ready
            .borrow()
            .as_ref()
            .and_then(|r| r.as_ref().ok().cloned())
    }
}

impl Daemon {
    pub async fn create_acp_agent(
        self: &Arc<Self>,
        worktree: WorktreeId,
        name: String,
        provider_id: &str,
        auto_title: bool,
        launch: ChatLaunch,
    ) -> Result<EntityId> {
        self.create_acp_agent_as(
            AgentId::generate(),
            worktree,
            name,
            provider_id,
            auto_title,
            launch,
        )
        .await
    }

    pub(crate) async fn create_acp_agent_as(
        self: &Arc<Self>,
        id: AgentId,
        worktree: WorktreeId,
        name: String,
        provider_id: &str,
        auto_title: bool,
        launch: ChatLaunch,
    ) -> Result<EntityId> {
        let config = crate::config::Config::load();
        let provider = providers::resolve_enabled(&config.providers, provider_id)?;
        if berth_core::AgentKind::is_named_profile(provider_id) {
            anyhow::ensure!(
                launch.access.as_deref() == Some("personal")
                    || (launch.access.is_none() && launch.role.is_none()),
                "Named accounts are only available for personal chat sessions"
            );
        }
        if providers::requires_git_scope(&config.providers, provider_id) {
            let target = self
                .store
                .get_worktree(&worktree)?
                .with_context(not_found::worktree)?;
            providers::ensure_git_scope(&config.providers, provider_id, &target.path)?;
        }
        let access = crate::model_access::gate(
            &self.store,
            &worktree,
            berth_core::AgentKind::of_provider(&provider.id),
            launch.model.as_deref(),
            launch.access.as_deref(),
        )
        .await?;
        let host = crate::container::host_for(&self.store, &id)?;
        access.hold_for(&id);
        let created = self
            .create_acp_agent_with(
                id.clone(),
                worktree,
                name,
                provider,
                auto_title,
                Some(crate::store::AgentOrigin {
                    definition: launch.definition.as_deref(),
                    creation_source: launch.creation_source,
                }),
                launch.role.as_ref(),
                host,
            )
            .inspect_err(|_| crate::model_access::release(&id))?;
        let recorded = access.record_for(&self.store, &id);
        self.rollback_agent_on_spawn_error(&id, recorded)?;
        // The router awaits the replacement's options before making it the
        // active report writer, or sending any prompt to it.
        if !launch
            .role
            .as_ref()
            .is_some_and(|role| role.is_provisional())
        {
            self.acp_launch(id, launch);
        }
        Ok(created)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the plain fields of one Agent row; a struct for one internal call adds churn in every caller"
    )]
    pub(crate) fn create_acp_agent_with(
        self: &Arc<Self>,
        id: AgentId,
        worktree_id: WorktreeId,
        name: String,
        provider: AcpProvider,
        auto_title: bool,
        origin: Option<crate::store::AgentOrigin<'_>>,
        role: Option<&crate::role_run::RoleLaunch>,
        host: Arc<dyn Host>,
    ) -> Result<EntityId> {
        let worktree = self
            .store
            .get_worktree(&worktree_id)?
            .with_context(not_found::worktree)?;
        let name = match name.trim() {
            "" => provider.name.clone(),
            trimmed => trimmed.to_string(),
        };
        self.store
            .insert_acp_agent(&id, &worktree_id, &name, &provider.id, auto_title, origin)?;
        if let Some(role) = role {
            if let Some(terminal) =
                crate::agent::terminal(berth_core::AgentKind::of_provider(&provider.id))
            {
                if let Err(e) = (terminal.trust_dir)(&worktree.path) {
                    tracing::warn!(agent = %id.0, error = %e, "trusting a role run's folder failed");
                }
            }
            if let Err(remember_error) = crate::role_run::remember(&self.store, &id, role) {
                let _ = self.store.delete_agent(&id);
                return Err(remember_error);
            }
        }
        let dir = crate::workspace_worktree::launch_dir(&self.store, &worktree);
        if let Err(spawn_error) = self.acp_start(&id, &dir, &provider, None, host) {
            let _ = self.store.delete_agent(&id);
            return Err(spawn_error);
        }
        if role.is_some() {
            self.watch_role_start(id.clone());
        }
        self.broadcast_agent(&id)?;
        Ok(EntityId::Agent(id))
    }

    fn acp_ensure(self: &Arc<Self>, agent_id: &AgentId) -> Result<Arc<AcpLive>> {
        self.acp_restore(agent_id, false)
    }

    pub(crate) fn resume_acp_agent(self: &Arc<Self>, agent_id: &AgentId) -> Result<()> {
        self.acp_restore(agent_id, true).map(|_| ())
    }

    fn acp_restore(
        self: &Arc<Self>,
        agent_id: &AgentId,
        resume_ended: bool,
    ) -> Result<Arc<AcpLive>> {
        if let Some(live) = self.acp.get(agent_id) {
            return Ok(live);
        }
        let agent = self
            .store
            .get_agent(agent_id)?
            .with_context(not_found::agent)?;
        if agent.backend != Backend::Chat {
            bail!("not an ACP agent");
        }
        if agent.archived {
            bail!(host_text!(
                "daemon.agentArchived",
                "agent is archived — unarchive it first"
            ));
        }
        let ended = agent.is_ended();
        if ended && !resume_ended {
            bail!(host_text!("daemon.agentEnded", "agent is ended"));
        }
        let provider_id = self
            .store
            .agent_acp_provider(agent_id)?
            .with_context(|| host_text!("daemon.agentNoProvider", "the agent has no provider"))?;
        let config = crate::config::Config::load();
        let provider = providers::resolve(&config.providers, &provider_id).with_context(|| {
            host_text!(
                "daemon.unknownProvider",
                "unknown ACP provider `{id}`",
                id = provider_id
            )
        })?;
        let worktree = self
            .store
            .get_worktree(&agent.worktree_id)?
            .with_context(not_found::worktree)?;
        if providers::requires_git_scope(&config.providers, &provider_id) {
            providers::ensure_git_scope(&config.providers, &provider_id, &worktree.path)?;
        }
        self.ensure_leased(agent_id)?;
        let host = crate::container::host_for(&self.store, agent_id)?;
        let dir = crate::workspace_worktree::launch_dir(&self.store, &worktree);
        self.pending_ends.lock().unwrap().remove(agent_id);
        let live = self.acp_start(agent_id, &dir, &provider, agent.session_id, host)?;
        if ended {
            self.leave_ended(agent_id);
        } else {
            self.try_broadcast_acp_agent(agent_id);
        }
        Ok(live)
    }

    fn acp_start(
        self: &Arc<Self>,
        agent_id: &AgentId,
        cwd: &Path,
        provider: &AcpProvider,
        previous_session: Option<String>,
        host: Arc<dyn Host>,
    ) -> Result<Arc<AcpLive>> {
        let config = crate::config::Config::load();
        if providers::requires_git_scope(&config.providers, &provider.id) {
            let agent = self
                .store
                .get_agent(agent_id)?
                .with_context(not_found::agent)?;
            let worktree = self
                .store
                .get_worktree(&agent.worktree_id)?
                .with_context(not_found::worktree)?;
            providers::ensure_git_scope(&config.providers, &provider.id, &worktree.path)?;
        }
        let mut map = self.acp.live.lock().unwrap();
        if let Some(live) = map.get(agent_id) {
            return Ok(live.clone());
        }
        let (role_args, mut role_env) = self
            .store
            .get_agent(agent_id)
            .ok()
            .flatten()
            .map(|agent| crate::role_run::launch(&self.store, &agent))
            .unwrap_or_default();
        if crate::factory_roles::placed(&self.store, agent_id) {
            role_env.extend(self.placed_chat_hooks(&provider.id, cwd));
        }
        let mut provider = provider.clone();
        let mut host = host;
        if !role_args.is_empty() || !role_env.is_empty() {
            provider.args.extend(role_args);
            if !role_env.is_empty() {
                host = Arc::new(wire::WithEnvHost::new(host, role_env));
            }
        }
        let (wire, driver) =
            driver::open(&provider, cwd, host).with_context(|| provider.name.clone())?;
        let (conn, inbound) = Conn::over(wire);
        let live = Arc::new(AcpLive {
            conn,
            provider_id: provider.id.clone(),
            provider_name: provider.name.clone(),
            cwd: cwd.to_path_buf(),
            ready: watch::channel(None).0,
            new_codex_rollout: Default::default(),
            turn_open: AtomicBool::new(false),
            retry_notice_shown: AtomicBool::new(false),
            compacting: AtomicBool::new(false),
            can_cancel_compaction: driver.can_cancel_compaction(),
            requires_exact_resume: driver.requires_exact_resume(&provider),
            feedback_queue: Mutex::new(VecDeque::new()),
            next_feedback_id: AtomicU64::new(1),
            transcript: Mutex::new(Transcript::after(
                self.store.last_acp_seq(agent_id).unwrap_or(0),
            )),
            capabilities: Default::default(),
            notifications_handled: AtomicU64::new(0),
            replay_until: AtomicU64::new(0),
            last_active: Mutex::new(Instant::now()),
            state: Default::default(),
            context_observation: Default::default(),
            changing_model: AtomicU64::new(0),
            runtime_commands: Default::default(),
            skills: Default::default(),
            native_skills: Mutex::new(driver.has_native_skill_catalog().then(Vec::new)),
            next_queue_id: AtomicU64::new(1),
            prompt_item: Default::default(),
            shared_hooks: Default::default(),
            guidance_sent: AtomicBool::new(driver.has_native_guidance()),
        });
        map.insert(agent_id.clone(), live.clone());
        drop(map);
        tokio::spawn(
            self.clone()
                .acp_inbound(agent_id.clone(), live.clone(), inbound),
        );
        tokio::spawn(self.clone().acp_handshake(
            agent_id.clone(),
            live.clone(),
            cwd.to_path_buf(),
            previous_session,
        ));
        Ok(live)
    }

    async fn acp_inbound(
        self: Arc<Self>,
        agent_id: AgentId,
        live: Arc<AcpLive>,
        mut inbound: mpsc::UnboundedReceiver<Inbound>,
    ) {
        loop {
            let due = live.transcript.lock().unwrap().flush_due();
            let message = match due {
                Some(at) => tokio::select! {
                    message = inbound.recv() => message,
                    _ = sleep_until(at) => {
                        self.acp_flush_tail(&agent_id, &live);
                        continue;
                    }
                },
                None => inbound.recv().await,
            };
            let Some(message) = message else {
                break;
            };
            match message {
                Inbound::Notification {
                    method,
                    params,
                    read_at,
                } if method == "session/update" => {
                    if let Some(commands) = map::available_commands(&params) {
                        *live.runtime_commands.lock().unwrap() = commands;
                        self.acp_refresh_catalog(&agent_id, &live);
                    }
                    let session = params.get("sessionId").and_then(Value::as_str);
                    if let Some(mut options) = map::config_option_update(&params).filter(|_| {
                        !context::is_durable(&live.provider_id)
                            || live
                                .current_session_id()
                                .is_none_or(|id| session == Some(id.as_str()))
                    }) {
                        let moved = {
                            let mut state = live.state.lock().unwrap();
                            map::preserve_model_efforts(&mut options, &state.options);
                            let moved = map::moved_mode(&state.options, &options);
                            let before = context::model(&state).map(str::to_owned);
                            state.options = options;
                            live.context_observation.lock().unwrap().options_session =
                                session.map(str::to_owned);
                            if context::is_durable(&live.provider_id)
                                && before.as_deref() != context::model(&state)
                            {
                                self.acp_reset_context(&agent_id, &live, &mut state);
                            }
                            moved
                        };
                        if let Some(mode) = moved.filter(|_| live.current_session_id().is_some()) {
                            let remembered =
                                self.acp_remember_option(&agent_id, OptionCategory::Mode, &mode);
                            if let Err(error) = remembered {
                                tracing::debug!(agent = %agent_id, error = %error, "mode not remembered");
                            }
                        }
                        self.acp_refresh_catalog(&agent_id, &live);
                    }
                    if let Some(fill) = map::usage_update(&params) {
                        self.acp_record_context(&agent_id, &live, session, fill);
                    }
                    let n = live.notifications_handled.fetch_add(1, Ordering::SeqCst) + 1;
                    if n > live.replay_until.load(Ordering::SeqCst) {
                        self.acp_update(&agent_id, &live, &params, read_at)
                    }
                }
                Inbound::Notification { .. } => {}
                Inbound::Request {
                    id, method, params, ..
                } if method == "session/request_permission" => {
                    self.acp_permission(&agent_id, &live, id, &params).await
                }
                Inbound::Request {
                    id, method, params, ..
                } if method == "elicitation/create" => {
                    let asked = map::elicitation(&params);
                    self.acp_question(&agent_id, &live, id, asked, questions::Reply::Elicitation)
                        .await
                }
                Inbound::Request {
                    id, method, params, ..
                } if method == questions::GROK_ASK_METHOD => {
                    let asked = questions::grok_form(&params);
                    self.acp_question(&agent_id, &live, id, asked, questions::Reply::Grok)
                        .await
                }
                Inbound::Request { id, method, .. } => {
                    tracing::debug!(agent = %agent_id, method, "ACP request berth does not serve");
                    let _ = live
                        .conn
                        .respond_error(id, METHOD_NOT_FOUND, "method not found")
                        .await;
                }
                Inbound::Response(response) => response.deliver(),
                Inbound::Exited(exit_code) => {
                    self.acp_exited(&agent_id, &live, exit_code);
                    break;
                }
            }
        }
    }

    fn acp_update(
        self: &Arc<Self>,
        agent_id: &AgentId,
        live: &AcpLive,
        params: &Value,
        read_at: Instant,
    ) {
        if let Some(notice) = provider_notice::retry_notice(params) {
            if live.turn_open.load(Ordering::SeqCst)
                && !live.retry_notice_shown.swap(true, Ordering::SeqCst)
            {
                self.acp_push(agent_id, live, notice);
            }
            return;
        }
        let update = map::session_update(params);
        if let map::Update::Title(title) = &update {
            let _ = self.adopt_auto_title(agent_id, title);
            return;
        }
        let tool_id = match &update {
            map::Update::Tool(patch)
                if patch.id.contains(":subagent:")
                    && matches!(patch.kind.as_deref(), Some("subagent" | "subagent_group")) =>
            {
                let changed = {
                    let mut state = live.state.lock().unwrap();
                    if patch.status.as_deref() == Some("in_progress") {
                        let child = berth_core::acp::AcpSubagent {
                            name: patch.title.clone().unwrap_or_default(),
                            role: patch.detail.clone(),
                            group: patch.kind.as_deref() == Some("subagent_group"),
                        };
                        if state.subagents.get(&patch.id) == Some(&child) {
                            return;
                        }
                        state.subagents.insert(patch.id.clone(), child);
                        true
                    } else {
                        state.subagents.remove(&patch.id).is_some()
                    }
                };
                if changed {
                    self.acp_push_state(agent_id, live);
                }
                return;
            }
            map::Update::Tool(patch) => Some(patch.id.clone()),
            _ => None,
        };
        let completed = {
            let mut transcript = live.transcript.lock().unwrap();
            let was_completed = tool_id
                .as_deref()
                .is_some_and(|id| transcript.completed_tool(id).is_some());
            let items = transcript.apply(update, tokio::time::Instant::now(), read_at);
            let stamp = transcript.stamp(&items);
            let completed = tool_id
                .as_deref()
                .filter(|_| !was_completed)
                .and_then(|id| transcript.completed_tool(id).cloned());
            self.acp_emit(agent_id, items, stamp);
            completed
        };
        if let (Some(tool), Some(sid)) = (completed, live.current_session_id()) {
            live.fire_shared_hooks(shared_hooks::Fired::tool_done(&sid, &tool));
        }
    }

    fn acp_flush_tail(&self, agent_id: &AgentId, live: &AcpLive) {
        let mut transcript = live.transcript.lock().unwrap();
        let items = transcript.flush();
        let stamp = transcript.stamp(&items);
        self.acp_emit(agent_id, items, stamp);
    }

    async fn acp_permission(
        self: &Arc<Self>,
        agent_id: &AgentId,
        live: &AcpLive,
        rpc_id: Value,
        params: &Value,
    ) {
        let permission = map::permission(params);
        let pending = Pending::Permission {
            rpc_id,
            option_ids: permission.option_ids,
        };
        self.acp_wait_for_human(agent_id, live, pending, permission.request)
            .await;
    }

    async fn acp_question(
        self: &Arc<Self>,
        agent_id: &AgentId,
        live: &AcpLive,
        rpc_id: Value,
        asked: Option<(String, QuestionForm)>,
        reply: questions::Reply,
    ) {
        let Some((message, form)) = asked else {
            let _ = live.conn.respond(rpc_id, reply.cancel()).await;
            return;
        };
        let request = FeedbackRequest {
            kind: FeedbackKind::Question,
            title: message,
            detail: None,
            options: questions::option_names(&form),
            always_allow: false,
            form: Some(form.clone()),
            request_id: String::new(),
            pending_count: 0,
        };
        let pending = Pending::Question {
            rpc_id,
            form,
            reply,
        };
        self.acp_wait_for_human(agent_id, live, pending, request)
            .await;
    }

    fn acp_publish_feedback_head(
        &self,
        agent_id: &AgentId,
        live: &AcpLive,
        queue: &VecDeque<QueuedFeedback>,
        answered: bool,
    ) {
        match queue.front() {
            Some(entry) => {
                let mut request = entry.request.clone();
                request.pending_count = queue.len() as u32;
                self.set_feedback_request(agent_id, request);
            }
            None => {
                self.clear_feedback(agent_id);
                if answered {
                    self.apply_hook_event(
                        agent_id,
                        HookEvent::UserPromptSubmit,
                        live.current_session_id(),
                    );
                }
            }
        }
    }

    fn acp_refresh_feedback_after_answer(&self, agent_id: &AgentId, live: &AcpLive) {
        let queue = live.feedback_queue.lock().unwrap();
        self.acp_publish_feedback_head(agent_id, live, &queue, true);
    }

    fn acp_enqueue_feedback(
        &self,
        agent_id: &AgentId,
        live: &AcpLive,
        pending: Pending,
        mut request: FeedbackRequest,
    ) -> String {
        let request_id = format!(
            "fb-{}",
            live.next_feedback_id.fetch_add(1, Ordering::SeqCst)
        );
        request.request_id = request_id.clone();
        let mut queue = live.feedback_queue.lock().unwrap();
        queue.push_back(QueuedFeedback {
            request_id: request_id.clone(),
            pending,
            request,
        });
        self.apply_hook_event(
            agent_id,
            HookEvent::PermissionRequest {
                tool_name: None,
                subagent_id: None,
                detail: None,
            },
            live.current_session_id(),
        );
        self.acp_publish_feedback_head(agent_id, live, &queue, false);
        request_id
    }

    async fn acp_wait_for_human(
        self: &Arc<Self>,
        agent_id: &AgentId,
        live: &AcpLive,
        pending: Pending,
        request: FeedbackRequest,
    ) {
        self.acp_flush_tail(agent_id, live);
        live.touch();
        self.acp_enqueue_feedback(agent_id, live, pending, request);
    }

    fn acp_exited(&self, agent_id: &AgentId, live: &Arc<AcpLive>, exit_code: Option<i32>) {
        live.feedback_queue.lock().unwrap().clear();
        live.ready.send_if_modified(|ready| {
            let unanswered = ready.is_none();
            if unanswered {
                *ready = Some(Err("the agent exited".into()));
            }
            unanswered
        });
        self.acp_flush_tail(agent_id, live);
        self.acp.persist.flush(&self.store, agent_id);
        let removed = self.acp.remove_if_same(agent_id, live);
        if removed && !live.state.lock().unwrap().subagents.is_empty() {
            live.state.lock().unwrap().subagents.clear();
            self.acp_push_state(agent_id, live);
        }
        if codex_profile::switching(agent_id)
            || (!removed && (self.acp.is_live(agent_id) || !self.is_acp_agent(agent_id)))
        {
            return;
        }
        self.clear_feedback(agent_id);
        self.apply_hook_event(agent_id, HookEvent::SessionEnded { exit_code }, None);
        self.try_broadcast_acp_agent(agent_id);
    }

    pub(crate) fn is_acp_agent(&self, agent_id: &AgentId) -> bool {
        self.store
            .get_agent(agent_id)
            .ok()
            .flatten()
            .is_some_and(|agent| agent.backend == Backend::Chat)
    }

    pub(crate) fn acp_role_process_group(
        &self,
        id: &AgentId,
    ) -> Option<crate::pty::kill::ProcessGroup> {
        self.acp.get(id)?.conn.role_process_group()
    }

    pub async fn answer_feedback(
        self: &Arc<Self>,
        agent_id: &AgentId,
        answer: FeedbackAnswer,
        request_id: Option<String>,
        by: impl Into<crate::factory_actions::Author>,
    ) -> Result<()> {
        let by = by.into();
        let live = self.acp.get(agent_id).with_context(|| {
            host_text!(
                "daemon.answerNeedsRunningAgent",
                "only a running ACP agent can be answered this way"
            )
        })?;
        let (index, entry) = {
            let mut queue = live.feedback_queue.lock().unwrap();
            let idx = match request_id.as_deref().filter(|id| !id.is_empty()) {
                Some(wanted) => queue
                    .iter()
                    .position(|item| item.request_id == wanted)
                    .with_context(|| {
                        host_text!(
                            "daemon.staleFeedbackRequest",
                            "this prompt was already answered"
                        )
                    })?,
                None => {
                    if queue.is_empty() {
                        bail!(host_text!(
                            "daemon.notWaitingForAnswer",
                            "the agent is not waiting for an answer"
                        ));
                    }
                    0
                }
            };
            (idx, queue.remove(idx).unwrap())
        };
        let reply = match &entry.pending {
            Pending::SignIn { .. } => None,
            _ => match entry.pending.reply_to(&answer) {
                Ok(reply) => Some(reply),
                Err(error) => {
                    let mut queue = live.feedback_queue.lock().unwrap();
                    let at = index.min(queue.len());
                    queue.insert(at, entry);
                    return Err(error);
                }
            },
        };
        let Some((rpc_id, result)) = reply else {
            return self.acp_answer_sign_in(agent_id, live, index, entry, answer);
        };
        live.touch();
        let delivered = live.conn.respond(rpc_id, result).await;
        self.acp_refresh_feedback_after_answer(agent_id, &live);
        delivered?;
        if matches!(entry.pending, Pending::Question { .. }) {
            self.note_answer(agent_id, by);
        }
        Ok(())
    }

    fn acp_answer_sign_in(
        self: &Arc<Self>,
        agent_id: &AgentId,
        live: Arc<AcpLive>,
        index: usize,
        entry: QueuedFeedback,
        answer: FeedbackAnswer,
    ) -> Result<()> {
        let Pending::SignIn {
            method_ids,
            cwd,
            previous_session,
        } = entry.pending
        else {
            bail!("not a sign-in");
        };
        let method_id = match answer {
            FeedbackAnswer::Option(option) => method_ids.get(option as usize).cloned(),
            FeedbackAnswer::Form(_) => None,
        };
        let Some(method_id) = method_id else {
            let mut queue = live.feedback_queue.lock().unwrap();
            let at = index.min(queue.len());
            queue.insert(
                at,
                QueuedFeedback {
                    request_id: entry.request_id,
                    pending: Pending::SignIn {
                        method_ids,
                        cwd,
                        previous_session,
                    },
                    request: entry.request,
                },
            );
            bail!(host_text!("daemon.noSuchOption", "no such option"));
        };
        self.acp_refresh_feedback_after_answer(agent_id, &live);
        live.ready.send_replace(None);
        tokio::spawn(self.clone().acp_sign_in(
            agent_id.clone(),
            live,
            method_id,
            cwd,
            previous_session,
        ));
        Ok(())
    }

    pub(crate) async fn acp_stop(self: &Arc<Self>, agent_id: &AgentId) -> Result<()> {
        self.acp_stop_inner(agent_id, false).await
    }

    pub(crate) async fn acp_stop_or_kill_idle(self: &Arc<Self>, agent_id: &AgentId) -> Result<()> {
        self.acp_stop_inner(agent_id, true).await
    }

    async fn acp_stop_inner(self: &Arc<Self>, agent_id: &AgentId, kill_idle: bool) -> Result<()> {
        let Some(live) = self.acp.get(agent_id) else {
            return Ok(());
        };
        if live.compacting.load(Ordering::SeqCst) && !live.can_cancel_compaction {
            bail!("The agent cannot cancel compaction. Wait for it to finish.");
        }
        let Some(sid) = live.current_session_id().filter(|_| {
            live.turn_open.load(Ordering::SeqCst) || live.compacting.load(Ordering::SeqCst)
        }) else {
            if kill_idle {
                self.acp.kill(agent_id);
            }
            return Ok(());
        };
        let cleared = std::mem::take(&mut live.state.lock().unwrap().queue);
        self.acp_push_state(agent_id, &live);
        self.acp_announce_cleared(agent_id, cleared);
        live.conn
            .notify("session/cancel", json!({"sessionId": sid}))
            .await?;
        let cancelled: Vec<(Value, Value)> = {
            let mut queue = live.feedback_queue.lock().unwrap();
            let replies = queue
                .drain(..)
                .filter_map(|entry| entry.pending.cancel_reply())
                .collect();
            self.acp_publish_feedback_head(agent_id, &live, &queue, false);
            replies
        };
        for (rpc_id, reply) in cancelled {
            let _ = live.conn.respond(rpc_id, reply).await;
        }
        Ok(())
    }

    pub fn acp_transcript(&self, agent_id: &AgentId, after: u64) -> Result<Vec<AcpItemAt>> {
        self.acp.persist.flush(&self.store, agent_id);
        self.store
            .acp_items_after(agent_id, after)?
            .into_iter()
            .map(|(seq, item)| {
                Ok(AcpItemAt {
                    seq,
                    item: serde_json::from_str(&item)?,
                })
            })
            .collect()
    }

    pub(crate) fn acp_unsaved_codex_session(&self, agent: &AgentId, session: &str) -> bool {
        self.acp.get(agent).is_some_and(|live| {
            !live.turn_open.load(Ordering::SeqCst)
                && !live.compacting.load(Ordering::SeqCst)
                && live
                    .new_codex_rollout
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|(id, path)| {
                        id == session && matches!(path.try_exists(), Ok(false))
                    })
        })
    }

    fn acp_push(&self, agent_id: &AgentId, live: &AcpLive, item: AcpItem) -> Option<AcpItemAt> {
        let mut transcript = live.transcript.lock().unwrap();
        let items = transcript.push(item);
        let pushed = items.last().cloned();
        self.acp_emit(agent_id, items, None);
        pushed
    }

    fn acp_emit(&self, agent_id: &AgentId, items: Vec<AcpItemAt>, read_at: Option<Instant>) {
        let mut revision = self.acp.history_order.lock().unwrap();
        for AcpItemAt { seq, item } in items {
            match serde_json::to_string(&item) {
                Ok(json) => self
                    .acp
                    .persist
                    .put(&self.store, agent_id, seq, json, is_open(&item)),
                Err(e) => tracing::warn!(error = %e, "encode ACP item failed"),
            }
            *revision = revision.saturating_add(1);
            self.broadcast(ServerEvent::AcpHistoryItem {
                agent: agent_id.clone(),
                row: Box::new(AcpHistoryRow {
                    seq,
                    item,
                    detail_id: None,
                    revision: *revision,
                }),
            });
        }
        if let Some(read_at) = read_at {
            self.acp.latency.record(agent_id, read_at.elapsed());
        }
    }

    fn try_broadcast_acp_agent(&self, agent_id: &AgentId) {
        let _ = self.broadcast_agent(agent_id);
    }
}

impl Pending {
    fn reply_to(&self, answer: &FeedbackAnswer) -> Result<(Value, Value)> {
        match (self, answer) {
            (Pending::Permission { rpc_id, option_ids }, FeedbackAnswer::Option(option)) => {
                let option_id = option_ids
                    .get(*option as usize)
                    .with_context(|| host_text!("daemon.noSuchOption", "no such option"))?;
                Ok((
                    rpc_id.clone(),
                    json!({"outcome": {"outcome": "selected", "optionId": option_id}}),
                ))
            }
            (
                Pending::Question {
                    rpc_id,
                    form,
                    reply,
                },
                answer,
            ) => {
                let answers = match answer {
                    FeedbackAnswer::Option(option) => {
                        questions::answers_for_option(form, *option as usize)?
                    }
                    FeedbackAnswer::Form(answers) => answers.clone(),
                };
                Ok((rpc_id.clone(), reply.accept(form, &answers)?))
            }
            _ => bail!("this request takes another kind of answer"),
        }
    }
}

fn is_open(item: &AcpItem) -> bool {
    match item {
        AcpItem::User { .. } | AcpItem::Assistant { .. } | AcpItem::Thought { .. } => true,
        AcpItem::Tool(tool) => !matches!(tool.status.as_str(), "completed" | "failed"),
        AcpItem::Plan { .. } | AcpItem::Notice { .. } => false,
    }
}

fn cancelled_outcome() -> Value {
    json!({"outcome": {"outcome": "cancelled"}})
}
