use super::clean_model;
use crate::acp::{providers, ChatLaunch};
use crate::{config::Config, not_found, registry::Daemon, role_run};
use anyhow::{ensure, Context, Result};
use berth_core::model_access::Requested;
use berth_core::{host_text, AgentId, AgentKind, AgentStatus, Backend, EntityId};
use std::sync::Arc;
use std::time::Duration;

impl Daemon {
    pub async fn continue_chat_in(
        self: &Arc<Self>,
        id: &AgentId,
        provider: &str,
        model: Option<String>,
        effort: Option<String>,
    ) -> Result<EntityId> {
        let _handoff = self
            .provider_errors
            .profile_handoff
            .try_lock()
            .context("Another profile switch is already in progress")?;
        let source = self.switchable_chat(id)?;
        let config = Config::load().providers;
        ensure!(
            AgentKind::is_named_profile(provider)
                && !config.archived_subscription_profiles.contains(provider)
                && source.acp_provider.as_deref() != Some(provider),
            host_text!(
                "daemon.switchChatProfile",
                "Choose another active agent profile"
            )
        );
        let profile = providers::resolve_enabled(&config, provider)?;
        let model = clean_model(model)?;
        let effort = clean_model(effort)?;
        let prompt = self.handoff_context(&source, None).await?;
        let spec = self.sibling_spec(id, Some(AgentKind::of_provider(provider)), &prompt, None)?;
        let created = self
            .create_acp_agent(
                spec.worktree,
                spec.name,
                &profile.id,
                spec.auto_title,
                ChatLaunch {
                    access: Some(Requested::Personal.to_string()),
                    ..ChatLaunch::default()
                },
            )
            .await?;

        let EntityId::Agent(next) = &created else {
            unreachable!("ACP creation returns an Agent")
        };
        let readiness = tokio::time::timeout(
            Duration::from_secs(18),
            self.prepare_acp_route(next, model.as_deref(), effort.as_deref()),
        )
        .await
        .context("The selected profile did not become ready in time")
        .and_then(|result| result);
        let prepared = readiness
            .and_then(|_| self.switchable_chat(id))
            .and_then(|_| self.store.set_routed_from(next, id).map_err(Into::into));
        if let Err(error) = prepared {
            let _ = self.delete_agent(next);
            return Err(error.context("Could not switch to the selected profile"));
        }
        let _ = self.broadcast_agent(next);
        let daemon = self.clone();
        let next = next.clone();
        tokio::spawn(async move {
            if let Err(error) = daemon.acp_prompt(&next, &prompt).await {
                daemon.acp_notice(&next, format!("Could not send the handoff: {error}"));
            }
        });
        Ok(created)
    }

    fn switchable_chat(&self, id: &AgentId) -> Result<berth_core::Agent> {
        let source = self.store.get_agent(id)?.with_context(not_found::agent)?;
        ensure!(
            source.backend == Backend::Chat
                && !source.archived
                && !source.is_ended()
                && source.work_item.is_none()
                && !role_run::has_launch(&self.store, id)?,
            host_text!(
                "daemon.switchChatOnly",
                "Only an open personal chat can switch profiles"
            )
        );
        ensure!(
            !matches!(
                source.status,
                AgentStatus::Running | AgentStatus::NeedsFeedback
            ),
            host_text!("daemon.waitForTurnEnd", "wait for the turn to end")
        );
        Ok(source)
    }
}
