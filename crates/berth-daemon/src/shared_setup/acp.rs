use anyhow::Result;
use berth_core::{AgentId, AgentKind, Project, WorktreeId};

use super::{AcpSetup, AcpSources};
use crate::registry::Daemon;

struct ChatTarget {
    project: Project,
    worktree: WorktreeId,
    kinds: Vec<AgentKind>,
}

impl Daemon {
    pub(crate) fn acp_shared_setup(&self, agent: &AgentId, http: bool) -> AcpSetup {
        match self.chat_target(agent) {
            Ok(Some(target)) => super::acp_setup(
                self.acp_setup_sources(),
                &self.store,
                &target.project,
                &target.worktree,
                http,
                &target.kinds,
            ),
            Ok(None) => AcpSetup::default(),
            Err(e) => {
                tracing::warn!(agent = %agent, error = %format!("{e:#}"), "finding the agent's project failed");
                AcpSetup::default()
            }
        }
    }

    #[cfg(not(test))]
    fn acp_setup_sources(&self) -> Option<AcpSources> {
        AcpSources::here()
    }

    #[cfg(test)]
    fn acp_setup_sources(&self) -> Option<AcpSources> {
        match self.acp.shared_setup_root() {
            Some(root) => AcpSources::at(root),
            None => AcpSources::here(),
        }
    }

    fn chat_target(&self, agent: &AgentId) -> Result<Option<ChatTarget>> {
        let Some(row) = self.store.get_agent(agent)? else {
            return Ok(None);
        };
        let Some(worktree) = self.store.get_worktree(&row.worktree_id)? else {
            return Ok(None);
        };
        let Some(project) = self.store.get_project(&worktree.project_id)? else {
            return Ok(None);
        };
        let mut kinds = vec![row.kind];
        let layout = self
            .store
            .agent_acp_provider(agent)?
            .as_deref()
            .and_then(AgentKind::parse);
        if let Some(kind) = layout.filter(|kind| !kinds.contains(kind)) {
            kinds.push(kind);
        }
        Ok(Some(ChatTarget {
            project,
            worktree: worktree.id,
            kinds,
        }))
    }
}
