use crate::registry::{relocation_prompt, Daemon};
use anyhow::{ensure, Result};
use berth_core::acp::AcpItem;
use berth_core::host_text;
use berth_core::{Agent, AgentId, ServerEvent, Worktree};
use std::sync::atomic::Ordering;
use std::sync::Arc;

impl Daemon {
    pub(crate) fn acp_take_queue(&self, id: &AgentId) -> Vec<String> {
        let Some(live) = self.acp.get(id) else {
            return Vec::new();
        };
        let cleared = std::mem::take(&mut live.state.lock().unwrap().queue);
        cleared
            .into_iter()
            .map(|queued| queued.prompt.text)
            .filter(|text| !text.is_empty())
            .collect()
    }

    pub(crate) fn acp_announce_cleared(&self, id: &AgentId, texts: Vec<String>) {
        if !texts.is_empty() {
            self.broadcast(ServerEvent::AcpQueueCleared {
                agent: id.clone(),
                texts,
            });
        }
    }

    pub(crate) fn acp_restart(self: &Arc<Self>, id: &AgentId) -> Result<()> {
        self.acp.kill(id);
        self.acp_ensure(id)?;
        self.broadcast_agent(id)
    }

    /// Restarts the agent's process on the same conversation, so it reads its
    /// plugins and skills again. A running turn is never cut: the reload is
    /// refused until the turn ends, as a rewind is.
    pub async fn acp_reload(self: &Arc<Self>, id: &AgentId) -> Result<()> {
        let live = self.acp_ensure(id)?;
        let conversation = live.session_id().await?;
        let can_reload = live.state.lock().unwrap().caps.reload || {
            let caps = live.capabilities.lock().unwrap();
            caps.resume || caps.load
        };
        ensure!(
            can_reload,
            host_text!(
                "daemon.cannotReload",
                "this agent cannot reload its plugins and skills"
            )
        );
        ensure!(
            !live.turn_open.load(Ordering::SeqCst) && !live.compacting.load(Ordering::SeqCst),
            host_text!("daemon.waitForTurnEnd", "wait for the turn to end")
        );
        crate::model_access::renew_if_needed(&self.store, id).await?;
        let had_conversation = self
            .store
            .acp_items_after(id, 0)
            .map(|items| {
                items.iter().any(|(_, raw)| {
                    serde_json::from_str::<AcpItem>(raw).is_ok_and(|item| {
                        matches!(item, AcpItem::User { .. } | AcpItem::Assistant { .. })
                    })
                })
            })
            .unwrap_or(false);
        let queue = std::mem::take(&mut live.state.lock().unwrap().queue);
        let next_id = live.next_queue_id.load(Ordering::SeqCst);
        self.acp.kill(id);
        let live = self.acp_ensure(id)?;
        live.state.lock().unwrap().queue = queue;
        live.next_queue_id.store(next_id, Ordering::SeqCst);
        self.broadcast_agent(id)?;
        let reopened = live.session_id().await?;
        ensure!(
            !had_conversation || reopened == conversation,
            host_text!(
                "daemon.reloadNewConversation",
                "the conversation could not be resumed; this is a new session"
            )
        );
        Ok(())
    }

    pub(crate) fn acp_relocate(self: &Arc<Self>, agent: &Agent, target: &Worktree) {
        let id = &agent.id;
        let carried = self.acp.get(id).map(|live| {
            let queue = std::mem::take(&mut live.state.lock().unwrap().queue);
            (queue, live.next_queue_id.load(Ordering::SeqCst))
        });
        self.acp.kill(id);
        self.carry_claude_transcript(agent, target);
        let live = match self.acp_ensure(id) {
            Ok(live) => live,
            Err(error) => {
                tracing::warn!(agent = %id, error = %error, "restart after worktree relocation failed");
                return;
            }
        };
        if let Some((queue, next_id)) = carried {
            live.state.lock().unwrap().queue = queue;
            live.next_queue_id.store(next_id, Ordering::SeqCst);
        }
        let (daemon, id, prompt) = (self.clone(), id.clone(), relocation_prompt(target));
        tokio::spawn(async move {
            if let Err(error) = daemon.acp_instruct(&id, &prompt).await {
                tracing::warn!(agent = %id, error = %error, "relocation prompt failed");
            }
        });
    }
}
