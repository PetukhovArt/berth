use super::conn::RpcError;
use super::driver::{INCOMPATIBLE, STEER, STEER_REJECTED};
use super::shared_hooks::Fired;
use super::{context, files, map, prompt, AcpLive, AUTO_TITLE_CHARS};
use crate::factory_actions::Delivered;
use crate::not_found;
use crate::registry::{sanitize_title, Daemon};
use crate::status::HookEvent;
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use berth_core::acp::{
    AcpItem, AcpSessionState, AttachmentUpload, Choice, OptionCategory, PromptInput, QueueId,
    QueuedPrompt, Rewind,
};
use berth_core::host_text;
use berth_core::{AgentId, ServerEvent, WorktreeId};
use serde_json::{json, Value};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptMode {
    User,
    Interactive,
    Notice,
    RoleDispatch,
}

const PREFERRED_DEFAULT_MODES: [&str; 4] = ["auto", "accept-edits", "acceptEdits", "never"];

fn default_mode_choice<'a>(current: &str, choices: &'a [Choice]) -> Option<&'a str> {
    if current != "default" {
        return None;
    }
    PREFERRED_DEFAULT_MODES.iter().find_map(|wanted| {
        choices
            .iter()
            .find(|choice| choice.value == *wanted)
            .map(|choice| choice.value.as_str())
    })
}

fn remembered_choice<'a>(
    category: OptionCategory,
    choices: &'a [Choice],
    wanted: &'a str,
) -> Option<&'a str> {
    choices
        .iter()
        .find(|choice| choice.value == wanted)
        .map(|choice| choice.value.as_str())
        .or((category == OptionCategory::Model).then_some(wanted))
}

async fn prepare_prompt(
    live: &AcpLive,
    input: &PromptInput,
    blocks: Vec<Value>,
    mentions: Vec<prompt::SkillMention>,
    steer: bool,
) -> Result<prompt::PreparedPrompt> {
    let kind = berth_core::AgentKind::of_provider(&live.provider_id);
    prompt::prepare(
        blocks,
        &input.text,
        mentions,
        !steer && crate::agent::of(kind).catalog.native_skill_input,
    )
    .await
}

impl Daemon {
    pub async fn acp_prompt(self: &Arc<Self>, agent_id: &AgentId, text: &str) -> Result<()> {
        self.acp_prompt_with(agent_id, text, Vec::new()).await?;
        Ok(())
    }

    pub async fn acp_prompt_with(
        self: &Arc<Self>,
        agent_id: &AgentId,
        text: &str,
        uploads: Vec<AttachmentUpload>,
    ) -> Result<Delivered> {
        self.acp_submit(agent_id, text, uploads, PromptMode::User)
            .await
    }

    pub(crate) async fn acp_prompt_interactive(
        self: &Arc<Self>,
        agent_id: &AgentId,
        text: &str,
        uploads: Vec<AttachmentUpload>,
    ) -> Result<Delivered> {
        self.acp_submit(agent_id, text, uploads, PromptMode::Interactive)
            .await
    }

    pub(crate) async fn acp_instruct(
        self: &Arc<Self>,
        agent_id: &AgentId,
        text: &str,
    ) -> Result<()> {
        self.acp_submit(agent_id, text, Vec::new(), PromptMode::Notice)
            .await?;
        Ok(())
    }

    pub(crate) async fn acp_dispatch_role(
        self: &Arc<Self>,
        agent_id: &AgentId,
        text: &str,
    ) -> Result<()> {
        self.acp_submit(agent_id, text, Vec::new(), PromptMode::RoleDispatch)
            .await?;
        Ok(())
    }

    async fn acp_submit(
        self: &Arc<Self>,
        agent_id: &AgentId,
        text: &str,
        uploads: Vec<AttachmentUpload>,
        mode: PromptMode,
    ) -> Result<Delivered> {
        ensure!(
            !super::codex_profile::switching(agent_id),
            host_text!(
                "daemon.codexProfileSwitchBusy",
                "a Codex account switch is in progress"
            )
        );
        let live = self.acp_ensure(agent_id)?;
        let sid = live.session_id().await?;
        live.touch();
        let user_prompt = matches!(mode, PromptMode::User | PromptMode::Interactive);
        let mentions = if user_prompt {
            prompt::mentions(text, &live.skills.lock().unwrap().paths)
        } else {
            Vec::new()
        };
        let starts_with_skill = mentions
            .first()
            .is_some_and(|skill| skill.range.start == text.len() - text.trim_start().len());
        let mut delivered = Delivered::Prompt;
        if user_prompt && !starts_with_skill {
            if let Some(done) = self.acp_slash(agent_id, &live, text).await? {
                return Ok(done);
            }
            if super::parse_command(text)
                .is_some_and(|(name, _)| name.eq_ignore_ascii_case("compact"))
            {
                delivered = Delivered::Handled;
            }
        }
        ensure!(
            !live.compacting.load(Ordering::SeqCst),
            "Wait for compaction to finish before sending a prompt."
        );
        let worktree = self.checkpoint_dir(agent_id)?;
        let input = PromptInput {
            text: text.into(),
            attachments: prompt::store(&self.acp.blobs, &worktree, uploads).await?,
        };
        if input.text.trim().is_empty() && input.attachments.is_empty() {
            bail!(host_text!("daemon.promptEmpty", "the prompt is empty"));
        }
        let mut blocks = self.acp_blocks(agent_id, &live, &input).await?;
        if user_prompt && mentions.is_empty() {
            prompt::include_descriptions(&mut blocks, &live.skills.lock().unwrap().descriptions);
        }
        let attach_guidance = user_prompt && !live.guidance_sent.load(Ordering::SeqCst);
        if attach_guidance {
            blocks.push(json!({"type": "text", "text": crate::guidance::cli_guidance()}));
        }
        let steer = mode == PromptMode::Interactive
            && live.turn_open.load(Ordering::SeqCst)
            && live.state.lock().unwrap().caps.steer;
        let prepared = prepare_prompt(&live, &input, blocks, mentions, steer).await?;
        self.pending_ends.lock().unwrap().remove(agent_id);
        if steer {
            match self
                .acp_steer(agent_id, &live, &sid, &input, &prepared, attach_guidance)
                .await
            {
                Ok(()) => return Ok(delivered),
                Err(RpcError::Remote {
                    code: STEER_REJECTED | -32601,
                    ..
                }) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let queued = {
            let mut state = live.state.lock().unwrap();
            ensure!(
                !super::codex_profile::switching(agent_id)
                    && self
                        .acp
                        .get(agent_id)
                        .is_some_and(|active| Arc::ptr_eq(&active, &live)),
                host_text!(
                    "daemon.codexProfileSwitchBusy",
                    "an agent account switch is in progress"
                )
            );
            ensure!(
                !live.compacting.load(Ordering::SeqCst),
                "Wait for compaction to finish before sending a prompt."
            );
            let running = live.turn_open.swap(true, Ordering::SeqCst);
            if running {
                ensure!(
                    mode != PromptMode::RoleDispatch,
                    "the assigned Agent was already busy"
                );
                let id = QueueId(live.next_queue_id.fetch_add(1, Ordering::SeqCst));
                state.queue.push(QueuedPrompt {
                    id,
                    prompt: input.clone(),
                    internal_notice: mode == PromptMode::Notice,
                });
            }
            running
        };
        if queued {
            self.acp_push_state(agent_id, &live);
            return Ok(delivered);
        }
        if attach_guidance {
            live.guidance_sent.store(true, Ordering::SeqCst);
        }
        self.acp_run_turn(agent_id, &live, sid, input, prepared, mode)
            .await;
        Ok(delivered)
    }

    async fn acp_steer(
        &self,
        agent_id: &AgentId,
        live: &AcpLive,
        sid: &str,
        input: &PromptInput,
        prepared: &prompt::PreparedPrompt,
        attach_guidance: bool,
    ) -> Result<(), RpcError> {
        live.conn.request(STEER, prepared.params(sid)).await?;
        if attach_guidance {
            live.guidance_sent.store(true, Ordering::SeqCst);
        }
        self.acp_push(
            agent_id,
            live,
            AcpItem::User {
                text: input.text.clone(),
                attachments: input.attachments.clone(),
                rewind: None,
            },
        );
        Ok(())
    }

    async fn acp_blocks(
        &self,
        agent_id: &AgentId,
        live: &AcpLive,
        input: &PromptInput,
    ) -> Result<Vec<Value>> {
        let worktree = self.checkpoint_dir(agent_id)?;
        let caps = live.state.lock().unwrap().caps.clone();
        prompt::blocks(input, &caps, &worktree, &self.acp.blobs).await
    }

    async fn prepare_queued(
        &self,
        agent_id: &AgentId,
        live: &AcpLive,
        queued: &QueuedPrompt,
        steer: bool,
    ) -> Result<(prompt::PreparedPrompt, bool)> {
        let mut blocks = self.acp_blocks(agent_id, live, &queued.prompt).await?;
        let mentions = if queued.internal_notice {
            Vec::new()
        } else {
            let skills = live.skills.lock().unwrap();
            let mentions = prompt::mentions(&queued.prompt.text, &skills.paths);
            if mentions.is_empty() {
                prompt::include_descriptions(&mut blocks, &skills.descriptions);
            }
            mentions
        };
        let attach_guidance = !queued.internal_notice && !live.guidance_sent.load(Ordering::SeqCst);
        if attach_guidance {
            blocks.push(json!({"type": "text", "text": crate::guidance::cli_guidance()}));
        }
        Ok((
            prepare_prompt(live, &queued.prompt, blocks, mentions, steer).await?,
            attach_guidance,
        ))
    }

    fn acp_run_turn(
        self: &Arc<Self>,
        agent_id: &AgentId,
        live: &Arc<AcpLive>,
        sid: String,
        input: PromptInput,
        prepared: prompt::PreparedPrompt,
        mode: PromptMode,
    ) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let daemon = self.clone();
        let agent_id = agent_id.clone();
        let live = live.clone();
        Box::pin(async move {
            daemon.pending_ends.lock().unwrap().remove(&agent_id);
            let prompt = input.text.clone();
            let notice = mode == PromptMode::Notice;
            let item = if notice {
                AcpItem::Notice {
                    text: input.text,
                    diagnostic: None,
                }
            } else {
                let checkpoint = daemon.checkpoint_for_prompt(&agent_id).await;
                daemon.acp_title_from_prompt(&agent_id, &input.text);
                AcpItem::User {
                    text: input.text,
                    attachments: input.attachments,
                    rewind: Some(Rewind {
                        checkpoint,
                        after: None,
                    }),
                }
            };
            live.retry_notice_shown.store(false, Ordering::SeqCst);
            let pushed = daemon.acp_push(&agent_id, &live, item);
            *live.prompt_item.lock().unwrap() = pushed;
            daemon.apply_hook_event(&agent_id, HookEvent::UserPromptSubmit, Some(sid.clone()));
            daemon.clear_chat_route_error(&agent_id);
            if !notice {
                live.fire_shared_hooks(Fired::prompt(&sid, &prompt));
            }
            let params = prepared.params(&sid);
            tokio::spawn(async move {
                daemon.acp_context_prompt(&agent_id, &live, &sid);
                let outcome = live.conn.request("session/prompt", params).await;
                daemon
                    .acp_turn_ended(&agent_id, &live, sid, &prompt, outcome, mode)
                    .await;
            });
        })
    }

    fn acp_title_from_prompt(self: &Arc<Self>, agent_id: &AgentId, text: &str) {
        if !self
            .store
            .agent_auto_title_pending(agent_id)
            .unwrap_or(false)
        {
            return;
        }
        let first_line = text.trim_start().lines().next().unwrap_or_default();
        let title = sanitize_title(
            &first_line
                .chars()
                .take(AUTO_TITLE_CHARS)
                .collect::<String>(),
        );
        if !title.is_empty()
            && self
                .store
                .set_prompt_title(agent_id, &title)
                .unwrap_or(false)
        {
            let _ = self.broadcast_agent(agent_id);
        }
    }

    async fn acp_turn_ended(
        self: &Arc<Self>,
        agent_id: &AgentId,
        live: &Arc<AcpLive>,
        sid: String,
        prompt: &str,
        outcome: Result<Value, RpcError>,
        mode: PromptMode,
    ) {
        self.acp_flush_tail(agent_id, live);
        self.acp_mark_rewind_point(agent_id, live, &outcome);
        self.acp.persist.flush(&self.store, agent_id);
        live.touch();
        live.feedback_queue.lock().unwrap().clear();
        if mode == PromptMode::RoleDispatch && !matches!(&outcome, Err(RpcError::Closed)) {
            self.ack_role_dispatch(agent_id, prompt);
        }
        if let Err(RpcError::Remote {
            code: INCOMPATIBLE,
            message,
        }) = &outcome
        {
            if self.acp_fall_back(agent_id, prompt, message) {
                return;
            }
        }
        let info = |text| AcpItem::Notice {
            text,
            diagnostic: None,
        };
        let notice = match &outcome {
            Err(RpcError::Closed) => {
                live.state.lock().unwrap().queue.clear();
                self.acp_push_state(agent_id, live);
                live.turn_open.store(false, Ordering::SeqCst);
                return;
            }
            Err(RpcError::Remote { code, message }) => {
                tracing::debug!(agent = %agent_id, code, "turn failed");
                Some(super::provider_notice::failure_notice(*code, message))
            }
            Ok(result) => match result.get("stopReason").and_then(Value::as_str) {
                Some("end_turn") | Some("cancelled") => None,
                Some("refusal") => Some(info("The agent refused to continue.".into())),
                Some("max_tokens") => Some(info("The turn hit the token limit.".into())),
                Some("max_turn_requests") => Some(info("The turn hit its request limit.".into())),
                other => other.map(|r| info(format!("The turn stopped: {r}"))),
            },
        };
        let usage_limit = notice
            .as_ref()
            .and_then(crate::router::limit_continue::chat_stop);
        if let Some(notice) = notice {
            self.acp_push(agent_id, live, notice);
        }
        self.apply_hook_event(agent_id, HookEvent::Stop, Some(sid.clone()));
        live.fire_shared_hooks(Fired::stop(&sid));
        self.complete_pending_move(agent_id, &HookEvent::Stop);
        let provider_failure = match &outcome {
            Err(RpcError::Remote { code, message }) => {
                self.note_chat_role_failure(agent_id, *code, message)
            }
            _ => false,
        };
        self.settle_acp_role_report(agent_id, provider_failure);
        self.acp_start_queued(agent_id, live, sid).await;
        if let Some(limit) = usage_limit.filter(|_| !live.turn_open.load(Ordering::SeqCst)) {
            self.note_chat_usage_limit(agent_id, limit);
        }
    }

    async fn acp_start_queued(
        self: &Arc<Self>,
        agent_id: &AgentId,
        live: &Arc<AcpLive>,
        sid: String,
    ) {
        loop {
            let next = {
                let mut state = live.state.lock().unwrap();
                if state.queue.is_empty() {
                    live.turn_open.store(false, Ordering::SeqCst);
                    drop(state);
                    self.update_pending_end(agent_id);
                    return;
                }
                state.queue.remove(0)
            };
            self.acp_push_state(agent_id, live);
            match self.prepare_queued(agent_id, live, &next, false).await {
                Ok((prepared, attach_guidance)) => {
                    let mode = if next.internal_notice {
                        PromptMode::Notice
                    } else {
                        PromptMode::User
                    };
                    if attach_guidance {
                        live.guidance_sent.store(true, Ordering::SeqCst);
                    }
                    self.acp_run_turn(agent_id, live, sid, next.prompt, prepared, mode)
                        .await;
                    return;
                }
                Err(error) => {
                    self.acp_push(
                        agent_id,
                        live,
                        AcpItem::Notice {
                            diagnostic: None,
                            text: format!(
                                "A queued message was not sent: {}",
                                host_text::plain(&format!("{error:#}"))
                            ),
                        },
                    );
                }
            }
        }
    }

    pub fn acp_edit_queued(&self, agent_id: &AgentId, id: QueueId, text: &str) -> Result<()> {
        let live = self
            .acp
            .get(agent_id)
            .with_context(|| host_text!("daemon.agentNotRunning", "the agent is not running"))?;
        {
            let mut state = live.state.lock().unwrap();
            let queued = state
                .queue
                .iter_mut()
                .find(|queued| queued.id == id)
                .with_context(|| {
                    host_text!("daemon.messageAlreadySent", "that message was already sent")
                })?;
            let text = text.trim();
            if text.is_empty() && queued.prompt.attachments.is_empty() {
                bail!(host_text!("daemon.promptEmpty", "the prompt is empty"));
            }
            queued.prompt.text = text.into();
        }
        self.acp_push_state(agent_id, &live);
        Ok(())
    }

    pub fn acp_remove_queued(&self, agent_id: &AgentId, id: QueueId) -> Result<()> {
        let live = self
            .acp
            .get(agent_id)
            .with_context(|| host_text!("daemon.agentNotRunning", "the agent is not running"))?;
        {
            let mut state = live.state.lock().unwrap();
            let before = state.queue.len();
            state.queue.retain(|queued| queued.id != id);
            if state.queue.len() == before {
                bail!(host_text!(
                    "daemon.messageAlreadySent",
                    "that message was already sent"
                ));
            }
        }
        self.acp_push_state(agent_id, &live);
        Ok(())
    }

    pub async fn acp_send_queued_now(
        self: &Arc<Self>,
        agent_id: &AgentId,
        id: QueueId,
    ) -> Result<()> {
        let live = self
            .acp
            .get(agent_id)
            .with_context(|| host_text!("daemon.agentNotRunning", "the agent is not running"))?;
        ensure!(
            live.state.lock().unwrap().caps.steer,
            host_text!(
                "daemon.cannotSteer",
                "this agent cannot take a message during a turn"
            )
        );
        let sid = live.session_id().await?;
        let (at, queued) = {
            let mut state = live.state.lock().unwrap();
            ensure!(
                live.turn_open.load(Ordering::SeqCst),
                host_text!("daemon.turnEnded", "the turn already ended")
            );
            let at = state
                .queue
                .iter()
                .position(|queued| queued.id == id)
                .with_context(|| {
                    host_text!("daemon.messageAlreadySent", "that message was already sent")
                })?;
            (at, state.queue.remove(at))
        };
        self.acp_push_state(agent_id, &live);
        let steered = async {
            let (prepared, attach_guidance) =
                self.prepare_queued(agent_id, &live, &queued, true).await?;
            self.acp_steer(
                agent_id,
                &live,
                &sid,
                &queued.prompt,
                &prepared,
                attach_guidance,
            )
            .await?;
            Ok(())
        }
        .await;
        match steered {
            Ok(()) => Ok(()),
            Err(error) => {
                {
                    let mut state = live.state.lock().unwrap();
                    let at = at.min(state.queue.len());
                    state.queue.insert(at, queued);
                }
                self.acp_push_state(agent_id, &live);
                Err(error)
            }
        }
    }

    pub async fn acp_set_option(
        self: &Arc<Self>,
        agent_id: &AgentId,
        id: &str,
        value: &str,
    ) -> Result<()> {
        let live = self.acp_ensure(agent_id)?;
        let sid = live.session_id().await?;
        let (resolved_id, category) = {
            let guard = live.state.lock().unwrap();
            guard
                .options
                .iter()
                .find(|option| option.id == id)
                .or_else(|| match id {
                    "model" => guard
                        .options
                        .iter()
                        .find(|option| option.category == OptionCategory::Model),
                    "effort" | "thought_level" => guard
                        .options
                        .iter()
                        .find(|option| option.category == OptionCategory::ThoughtLevel),
                    _ => None,
                })
                .map(|option| (option.id.clone(), option.category))
                .context("the agent has no such option")?
        };
        if category == OptionCategory::Model {
            crate::model_access::check_model(&self.store, agent_id, Some(value))?;
        }
        self.acp_request_option(agent_id, &live, &sid, &resolved_id, value)
            .await
            .map_err(|error| anyhow!("{error}"))?;
        self.acp_remember_option(agent_id, category, value)
    }

    pub(super) fn acp_remember_option(
        &self,
        agent_id: &AgentId,
        category: OptionCategory,
        value: &str,
    ) -> Result<()> {
        match category {
            OptionCategory::Model => self.store.set_agent_model(agent_id, Some(value)),
            OptionCategory::ThoughtLevel => self.store.set_agent_effort(agent_id, Some(value)),
            OptionCategory::Mode => self.store.set_agent_permission_mode(agent_id, Some(value)),
            OptionCategory::Other => Ok(()),
        }
    }

    async fn acp_request_option(
        &self,
        agent_id: &AgentId,
        live: &AcpLive,
        sid: &str,
        id: &str,
        value: &str,
    ) -> Result<(), RpcError> {
        let change = context::ModelChange::begin(live, id);
        let reply = live
            .conn
            .request(
                "session/set_config_option",
                json!({"sessionId": sid, "configId": id, "value": value}),
            )
            .await?;
        {
            let mut state = live.state.lock().unwrap();
            let before = context::model(&state).map(str::to_owned);
            match map::config_options(&reply) {
                Some(mut options) => {
                    map::preserve_model_efforts(&mut options, &state.options);
                    state.options = options;
                    live.context_observation.lock().unwrap().options_session = Some(sid.to_owned());
                }
                None => {
                    if let Some(option) = state.options.iter_mut().find(|o| o.id == id) {
                        option.current = value.into();
                    }
                }
            }
            if context::is_durable(&live.provider_id) && before.as_deref() != context::model(&state)
            {
                self.acp_reset_context(agent_id, live, &mut state);
            }
        }
        drop(change);
        self.acp_push_state(agent_id, live);
        Ok(())
    }

    pub(super) async fn acp_apply_remembered(&self, agent_id: &AgentId, live: &AcpLive, sid: &str) {
        let Ok(Some(row)) = self.store.get_agent(agent_id) else {
            return;
        };
        let mode = self.store.agent_permission_mode(agent_id).ok().flatten();
        for (category, wanted) in [
            (OptionCategory::Model, row.model),
            (OptionCategory::ThoughtLevel, row.effort),
            (OptionCategory::Mode, mode),
        ] {
            let found = live
                .state
                .lock()
                .unwrap()
                .options
                .iter()
                .filter(|option| option.category == category)
                .find_map(|option| {
                    let value = match wanted.as_deref() {
                        Some(wanted) => remembered_choice(category, &option.choices, wanted)?,
                        None if category == OptionCategory::Mode => {
                            default_mode_choice(&option.current, &option.choices)?
                        }
                        None => return None,
                    };
                    (option.current != value).then(|| (option.id.clone(), value.to_string()))
                });
            let Some((id, value)) = found else {
                continue;
            };
            if let Err(error) = self
                .acp_request_option(agent_id, live, sid, &id, &value)
                .await
            {
                tracing::debug!(agent = %agent_id, error = %error, "remembered option not applied");
            }
        }
    }

    pub(super) fn acp_push_state(&self, agent_id: &AgentId, live: &AcpLive) {
        let mut state = live.state.lock().unwrap().clone();
        state.compacting = live.compacting.load(Ordering::SeqCst);
        self.store
            .model_lists
            .record(&live.provider_id, &state.options);
        self.broadcast(ServerEvent::AcpSessionChanged {
            agent: agent_id.clone(),
            state: Box::new(state),
        });
    }

    fn cached_acp_options(&self, agent: &berth_core::Agent) -> Vec<berth_core::acp::ConfigOption> {
        let provider = self
            .store
            .agent_acp_provider(&agent.id)
            .ok()
            .flatten()
            .or_else(|| agent.acp_provider.clone())
            .unwrap_or_else(|| agent.kind.as_str().to_string());
        self.store.model_lists.cached_options(
            &provider,
            agent.model.as_deref(),
            agent.effort.as_deref(),
        )
    }

    pub fn acp_session(&self, agent_id: &AgentId) -> AcpSessionState {
        if let Some(live) = self.acp.get(agent_id) {
            let mut state = live.state.lock().unwrap().clone();
            state.compacting = live.compacting.load(Ordering::SeqCst);
            let connecting = state.context.is_none() && live.current_session_id().is_none();
            if state.options.is_empty() || connecting {
                if let Ok(Some(agent)) = self.store.get_agent(agent_id) {
                    if agent.backend == berth_core::Backend::Chat {
                        if state.options.is_empty() {
                            state.options = self.cached_acp_options(&agent);
                        }
                        if connecting {
                            state.context = self.acp_context_offline(&agent);
                        }
                    }
                }
            }
            return state;
        }
        let mut state = AcpSessionState::default();
        let Ok(Some(agent)) = self.store.get_agent(agent_id) else {
            return state;
        };
        if agent.backend != berth_core::Backend::Chat {
            return state;
        }
        state.context = self.acp_context_offline(&agent);
        state.options = self.cached_acp_options(&agent);
        let Ok(Some(worktree)) = self.store.get_worktree(&agent.worktree_id) else {
            return state;
        };
        let cwd = crate::workspace_worktree::launch_dir(&self.store, &worktree);
        let profile = crate::agent::of(agent.kind);
        let user_dir = if self.acp.skip_terminal_spawn.load(Ordering::SeqCst) {
            None
        } else {
            agent
                .acp_provider
                .as_deref()
                .and_then(berth_core::codex_profiles::home)
                .or_else(|| (profile.catalog.user_dir)())
        };
        let built = super::catalog::build(
            profile,
            &cwd,
            super::catalog::CatalogSource {
                user_dir: user_dir.as_deref(),
                native_skills: profile.catalog.native_skill_input.then_some(&[]),
            },
            &state.caps,
            &[],
            &[],
            &[],
        );
        state.commands = built.commands;
        state
    }

    pub(crate) fn acp_warm_if_needed(self: &Arc<Self>, agent_id: &AgentId) {
        if self.acp.skip_terminal_spawn.load(Ordering::SeqCst) || self.acp.get(agent_id).is_some() {
            return;
        }
        let Ok(Some(agent)) = self.store.get_agent(agent_id) else {
            return;
        };
        if agent.backend != berth_core::Backend::Chat
            || agent.archived
            || agent.is_ended()
            || matches!(
                agent.status,
                berth_core::AgentStatus::Terminated | berth_core::AgentStatus::Disconnected
            )
        {
            return;
        }
        let daemon = self.clone();
        let id = agent_id.clone();
        tokio::spawn(async move {
            if let Err(error) = daemon.acp_ensure(&id) {
                tracing::debug!(agent = %id, error = %error, "ACP background warm skipped");
            }
        });
    }

    pub async fn acp_attachment(&self, blob: &str) -> Result<String> {
        Ok(STANDARD.encode(self.acp.blobs.get(blob).await?))
    }

    pub async fn list_worktree_files(
        &self,
        worktree: &WorktreeId,
        query: &str,
        limit: usize,
    ) -> Result<Vec<String>> {
        let worktree = self
            .store
            .get_worktree(worktree)?
            .with_context(not_found::worktree)?;
        files::list(&worktree.path, query, limit).await
    }
}

#[cfg(test)]
mod remembered_tests {
    use super::*;

    fn choice(value: &str) -> Choice {
        Choice {
            value: value.into(),
            name: value.into(),
            description: None,
            efforts: Vec::new(),
        }
    }

    #[test]
    fn a_remembered_model_keeps_its_exact_id() {
        let choices = [choice("default"), choice("haiku")];
        let model = OptionCategory::Model;
        assert_eq!(remembered_choice(model, &choices, "haiku"), Some("haiku"));
        assert_eq!(
            remembered_choice(model, &choices, "claude-haiku-4-5-20251001"),
            Some("claude-haiku-4-5-20251001")
        );
    }

    #[test]
    fn an_unknown_effort_is_not_applied() {
        let choices = [choice("low"), choice("high")];
        let effort = OptionCategory::ThoughtLevel;
        assert_eq!(remembered_choice(effort, &choices, "high"), Some("high"));
        assert_eq!(remembered_choice(effort, &choices, "max"), None);
    }
}
