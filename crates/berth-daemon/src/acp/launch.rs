use crate::registry::Daemon;
use anyhow::{Context, Result};
use berth_core::acp::OptionCategory;
use berth_core::AgentId;
use std::sync::Arc;

#[derive(Default)]
pub struct ChatLaunch {
    pub creation_source: Option<berth_core::SessionCreationSource>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub prompt: Option<String>,
    pub definition: Option<String>,
    pub access: Option<String>,
    pub(crate) role: Option<crate::role_run::RoleLaunch>,
}

impl Daemon {
    pub(crate) async fn prepare_acp_route(
        self: &Arc<Self>,
        id: &AgentId,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<String> {
        let session = self.acp_ensure(id)?.session_id().await?;
        if let Some(model) = model {
            self.acp_set_category(id, OptionCategory::Model, model)
                .await?;
        }
        if let Some(effort) = effort {
            self.acp_set_category(id, OptionCategory::ThoughtLevel, effort)
                .await?;
        }
        Ok(session)
    }

    pub(crate) fn acp_launch(self: &Arc<Self>, id: AgentId, launch: ChatLaunch) {
        let daemon = self.clone();
        tokio::spawn(async move {
            let strict = launch.role.is_some();
            let mut skipped = Vec::new();
            for (label, category, value) in [
                ("model", OptionCategory::Model, launch.model),
                ("effort", OptionCategory::ThoughtLevel, launch.effort),
            ] {
                let Some(value) = value else { continue };
                if !strict
                    && category == OptionCategory::ThoughtLevel
                    && daemon.skips_thought_level(&id).await
                {
                    continue;
                }
                if daemon
                    .acp_set_category(&id, category, &value)
                    .await
                    .is_err()
                {
                    skipped.push(format!("{label} `{value}`"));
                }
            }
            if !skipped.is_empty() {
                let notice = format!("This agent did not take its {}.", skipped.join(" and "));
                daemon.acp_notice(&id, notice);
                if strict {
                    // A factory run must not spend tokens and produce an eval
                    // sample on a silently different model or effort.
                    daemon.note_chat_role_failure(
                        &id,
                        -1,
                        "couldn't set model or effort for the factory role",
                    );
                    return;
                }
            }
            if let Some(prompt) = launch.prompt {
                if let Err(error) = daemon.acp_prompt(&id, &prompt).await {
                    tracing::warn!(agent = %id, error = %error, "first prompt of a new chat failed");
                }
            }
        });
    }

    async fn skips_thought_level(self: &Arc<Self>, id: &AgentId) -> bool {
        let Ok(live) = self.acp_ensure(id) else {
            return false;
        };
        if live.session_id().await.is_err() {
            return false;
        }
        let guard = live.state.lock().unwrap();
        if guard
            .options
            .iter()
            .any(|option| option.category == OptionCategory::ThoughtLevel)
        {
            return false;
        }
        guard.options.iter().any(|option| {
            option.category == OptionCategory::Model
                && option.current.to_ascii_lowercase().contains("orchestrator")
        })
    }

    async fn acp_set_category(
        self: &Arc<Self>,
        id: &AgentId,
        category: OptionCategory,
        value: &str,
    ) -> Result<()> {
        let live = self.acp_ensure(id)?;
        live.session_id().await?;
        let option = live
            .state
            .lock()
            .unwrap()
            .options
            .iter()
            .find(|option| option.category == category)
            .map(|option| option.id.clone())
            .context("the agent has no such option")?;
        self.acp_set_option(id, &option, value).await
    }
}
