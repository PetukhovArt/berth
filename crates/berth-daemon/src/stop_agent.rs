use anyhow::Result;
use berth_core::{AgentId, SessionRef};
use std::sync::Arc;

use crate::registry::Daemon;

impl Daemon {
    pub fn kill_session(&self, sref: &SessionRef) {
        self.stop_session_process(sref);
        if let SessionRef::Agent(id) = sref {
            self.note_session_killed(id);
        }
    }

    pub fn stop_agent(&self, id: &AgentId) -> Result<()> {
        self.kill_session(&SessionRef::Agent(id.clone()));
        self.broadcast_agent(id)
    }

    pub async fn stop_agent_or_its_acp_turn(self: &Arc<Self>, id: &AgentId) -> Result<()> {
        if !self.acp.is_live(id) {
            return self.stop_agent(id);
        }
        self.acp_stop_or_kill_idle(id).await?;
        self.broadcast_agent(id)
    }
}
