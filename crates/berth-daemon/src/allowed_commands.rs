use std::sync::Arc;

use anyhow::Result;
use berth_core::{Agent, EntityId, Worktree};

use crate::pty::PtySession;
use crate::registry::{CreateAgentSpec, Daemon};

impl Daemon {
    pub(crate) async fn create_agent(self: &Arc<Self>, spec: CreateAgentSpec) -> Result<EntityId> {
        self.create_agent_allowing(spec, &[]).await
    }

    pub(crate) fn spawn_agent_session_with(
        self: &Arc<Self>,
        agent: &Agent,
        worktree: &Worktree,
        cols: u16,
        rows: u16,
        initial_prompt: Option<&str>,
    ) -> Result<Arc<PtySession>> {
        self.spawn_agent_session_allowing(agent, worktree, (cols, rows), initial_prompt, &[])
    }
}
