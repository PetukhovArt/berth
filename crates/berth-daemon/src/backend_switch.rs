use crate::not_found;
use berth_core::host_text;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use berth_core::{AgentId, AgentStatus, Backend, EntityId, SessionRef};

use crate::acp::{providers, ChatLaunch};
use crate::agent;
use crate::registry::{cli_missing_message, CreateAgentSpec, Daemon};
use crate::status::HookEvent;
use berth_core::AgentKind;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LaunchTarget {
    Chat(providers::AcpProvider),
    Terminal,
}

pub(crate) fn resolve_launch_backend(
    config: &providers::ProvidersConfig,
    kind: AgentKind,
    requested: Option<Backend>,
) -> Result<LaunchTarget> {
    match requested {
        Some(Backend::Terminal) => {
            providers::ensure_native_enabled(config, kind)?;
            Ok(LaunchTarget::Terminal)
        }
        Some(Backend::Chat) => Ok(LaunchTarget::Chat(providers::resolve_enabled(
            config,
            kind.as_str(),
        )?)),
        None => {
            if let Some(provider) = providers::default_chat(config, kind) {
                return Ok(LaunchTarget::Chat(provider));
            }
            providers::ensure_native_enabled(config, kind)?;
            Ok(LaunchTarget::Terminal)
        }
    }
}

const BACK_IN_CHAT: &str =
    "Back in the chat. The turns taken in the terminal are not shown here, but the agent still has them.";

impl Daemon {
    pub async fn switch_backend(self: &Arc<Self>, id: &AgentId, to: Backend) -> Result<()> {
        let agent = self.store.get_agent(id)?.with_context(not_found::agent)?;
        if agent.backend == to {
            return Ok(());
        }
        if agent.archived {
            bail!(host_text!(
                "daemon.agentArchived",
                "agent is archived — unarchive it first"
            ));
        }
        if agent.is_ended() {
            bail!(host_text!("daemon.agentEnded", "agent is ended"));
        }
        let provider = match to {
            Backend::Terminal => {
                anyhow::ensure!(
                    !agent.acp_provider.as_deref().is_some_and(berth_core::AgentKind::is_named_profile),
                    "A session using a separate Claude account cannot switch to the default terminal"
                );
                crate::container::refuse_move(&self.store, id)?;
                if agent::terminal(agent.kind).is_none() {
                    bail!(host_text!(
                        "daemon.noTerminalMode",
                        "{kind} has no terminal",
                        kind = agent.kind.label()
                    ));
                }
                if !self.cli_available_for_create(agent.kind).await {
                    bail!(cli_missing_message(agent.kind));
                }
                None
            }
            Backend::Chat => {
                let provider_id = agent.acp_provider.as_deref().unwrap_or(agent.kind.as_str());
                let config = crate::config::Config::load();
                let provider = providers::resolve_enabled(&config.providers, provider_id)?;
                if providers::requires_git_scope(&config.providers, provider_id) {
                    let worktree = self
                        .store
                        .get_worktree(&agent.worktree_id)?
                        .with_context(not_found::worktree)?;
                    providers::ensure_git_scope(&config.providers, provider_id, &worktree.path)?;
                }
                Some(provider.id)
            }
        };
        let unsaved_session = agent.session_id.as_deref().filter(|session| {
            to == Backend::Terminal
                && agent.status == AgentStatus::Fresh
                && self.acp_unsaved_codex_session(id, session)
        });
        self.apply_hook_event(id, HookEvent::SessionEnded { exit_code: Some(0) }, None);
        self.set_backend(id, to, provider.as_deref(), unsaved_session)?;
        if to == Backend::Chat {
            if let Err(e) = self.restore_acp_agent(id) {
                tracing::warn!(agent = %id, error = %e, "chat did not start after the switch");
            }
        }
        Ok(())
    }

    pub(crate) async fn create_agent_by_default(
        self: &Arc<Self>,
        spec: CreateAgentSpec,
    ) -> Result<EntityId> {
        self.create_agent_with_backend(spec, None).await
    }

    pub(crate) async fn create_agent_with_backend(
        self: &Arc<Self>,
        spec: CreateAgentSpec,
        requested: Option<Backend>,
    ) -> Result<EntityId> {
        let providers = crate::config::Config::load().providers;
        match resolve_launch_backend(&providers, spec.kind, requested)? {
            LaunchTarget::Terminal => self.create_agent(spec).await,
            LaunchTarget::Chat(provider) => {
                let launch = ChatLaunch {
                    creation_source: spec.creation_source,
                    model: spec.model,
                    effort: spec.effort,
                    prompt: spec.starting_prompt,
                    definition: spec.definition,
                    access: spec.access,
                    role: spec.role,
                };
                self.create_acp_agent(
                    spec.worktree,
                    spec.name,
                    &provider.id,
                    spec.auto_title,
                    launch,
                )
                .await
            }
        }
    }

    pub(crate) fn set_backend(
        &self,
        id: &AgentId,
        to: Backend,
        provider: Option<&str>,
        unsaved_session: Option<&str>,
    ) -> Result<()> {
        let held = if to == Backend::Terminal {
            self.acp_take_queue(id)
        } else {
            Vec::new()
        };
        self.kill_session(&SessionRef::Agent(id.clone()));
        self.store
            .set_agent_backend(id, to, provider, unsaved_session)?;
        if to == Backend::Chat {
            self.acp_notice(id, BACK_IN_CHAT.into());
        }
        let broadcast = self.broadcast_agent(id);
        self.acp_announce_cleared(id, held);
        broadcast
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::providers::ProvidersConfig;

    #[test]
    fn omitted_backend_defaults_to_chat_for_all_native_kinds() {
        let config = ProvidersConfig::default();
        for kind in AgentKind::NATIVE {
            let target = resolve_launch_backend(&config, kind, None).unwrap();
            match target {
                LaunchTarget::Chat(provider) => assert_eq!(provider.id, kind.as_str()),
                LaunchTarget::Terminal => panic!("expected chat for {}", kind.as_str()),
            }
        }
    }

    #[test]
    fn disabled_chat_provider_falls_back_to_terminal() {
        let config: ProvidersConfig =
            serde_json::from_str(r#"{"acp": {"codex": {"enabled": false}}}"#).unwrap();
        let target = resolve_launch_backend(&config, AgentKind::Codex, None).unwrap();
        assert_eq!(target, LaunchTarget::Terminal);
    }

    #[test]
    fn explicit_terminal_backend_overrides_chat_default() {
        let config = ProvidersConfig::default();
        for kind in AgentKind::NATIVE {
            let target = resolve_launch_backend(&config, kind, Some(Backend::Terminal)).unwrap();
            assert_eq!(target, LaunchTarget::Terminal);
        }
    }
}
