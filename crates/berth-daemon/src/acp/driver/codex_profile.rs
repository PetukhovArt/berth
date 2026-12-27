use crate::registry::Daemon;
use anyhow::{ensure, Context, Result};
use berth_core::{codex_profiles, host_text, AgentId, Backend};
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, LazyLock, Mutex};

static SWITCHING: LazyLock<Mutex<HashSet<AgentId>>> = LazyLock::new(Mutex::default);

pub(in crate::acp) fn switching(id: &AgentId) -> bool {
    SWITCHING.lock().unwrap().contains(id)
}

struct SwitchGuard(AgentId);

impl Drop for SwitchGuard {
    fn drop(&mut self) {
        SWITCHING.lock().unwrap().remove(&self.0);
    }
}

impl Daemon {
    pub async fn switch_codex_profile(self: &Arc<Self>, id: &AgentId, target: &str) -> Result<()> {
        let agent = self
            .store
            .get_agent(id)?
            .with_context(crate::not_found::agent)?;
        let current = agent.acp_provider.as_deref().unwrap_or_default();
        let valid = |provider: &str| provider == "codex" || codex_profiles::is_profile(provider);
        ensure!(
            agent.backend == Backend::Chat && valid(current) && valid(target),
            host_text!(
                "daemon.codexProfileOnly",
                "choose another Codex account in a Codex chat"
            )
        );
        ensure!(
            !agent.archived && !agent.is_ended() && agent.work_item.is_none(),
            host_text!(
                "daemon.codexProfileOpenChat",
                "open this Codex chat before switching accounts"
            )
        );
        ensure!(
            crate::model_access::leased_env(id).is_empty(),
            host_text!(
                "daemon.codexProfileOpenChat",
                "switching Codex accounts is available in personal chats"
            )
        );
        if current == target {
            return Ok(());
        }
        let config = crate::config::Config::load();
        let provider = super::super::providers::resolve_enabled(&config.providers, target)?;
        ensure!(
            provider.driver == "codex",
            host_text!(
                "daemon.codexProfileOnly",
                "choose another Codex account in a Codex chat"
            )
        );
        if let Some(home) = codex_profiles::home(target) {
            let base =
                codex_profiles::default_home().context("The shared Codex home is unavailable")?;
            tokio::task::spawn_blocking(move || codex_profiles::prepare(&base, &home)).await??;
        }
        let live = self.acp_ensure(id)?;
        let before = live.session_id().await?;
        let _switch = {
            let state = live.state.lock().unwrap();
            ensure!(
                !live.turn_open.load(Ordering::SeqCst)
                    && !live.compacting.load(Ordering::SeqCst)
                    && state.queue.is_empty()
                    && live.feedback_queue.lock().unwrap().is_empty(),
                host_text!("daemon.waitForTurnEnd", "wait for the turn to end")
            );
            ensure!(
                self.acp
                    .get(id)
                    .is_some_and(|active| Arc::ptr_eq(&active, &live))
                    && self.store.agent_acp_provider(id)?.as_deref() == Some(current)
                    && SWITCHING.lock().unwrap().insert(id.clone()),
                host_text!(
                    "daemon.codexProfileSwitchBusy",
                    "a Codex account switch is in progress"
                )
            );
            SwitchGuard(id.clone())
        };
        self.acp.persist.flush(&self.store, id);
        self.store.update_acp_provider(id, target)?;
        self.acp.kill(id);
        let reopened = async {
            let live = self.acp_ensure(id)?;
            let sid = live.session_id().await?;
            ensure!(
                sid == before,
                host_text!(
                    "daemon.codexProfileResumeFailed",
                    "the conversation could not be opened with the selected account"
                )
            );
            Ok(())
        }
        .await;
        if let Err(error) = reopened {
            self.acp.kill(id);
            self.store.update_acp_provider(id, current)?;
            self.store.set_agent_session_id(id, Some(&before))?;
            if self.acp_ensure(id).is_ok() {
                let _ = self.broadcast_agent(id);
            }
            return Err(error);
        }
        crate::model_access::ownership::switched(&self.store, id, target);
        self.broadcast_agent(id)
    }
}
