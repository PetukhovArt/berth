use berth_core::AgentId;
use rusqlite::OptionalExtension;

use crate::store::Store;

pub(crate) fn started_by_the_factory(store: &Store, agent: &AgentId) -> bool {
    store
        .conn()
        .query_row(
            "SELECT 1 FROM agent_placements WHERE agent_id = ?1
             UNION SELECT 1 FROM agent_roles WHERE agent_id = ?1",
            [agent.as_str()],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some()
}

pub(crate) fn lower_if_factory(store: &Store, agent: &AgentId, pid: Option<u32>) {
    let Some(pid) = pid.filter(|_| started_by_the_factory(store, agent)) else {
        return;
    };
    if let Err(e) = berth_core::platform::lower_priority(pid) {
        tracing::warn!(agent = %agent.0, error = %e, "running a factory Agent below normal priority failed");
    }
}

pub(crate) fn lower_live(daemon: &crate::registry::Daemon, agent: &AgentId) {
    let wanted = berth_core::SessionRef::Agent(agent.clone());
    let pid = daemon
        .session_pids()
        .into_iter()
        .find(|(session, _, _)| *session == wanted)
        .map(|(_, pid, _)| pid);
    lower_if_factory(&daemon.store, agent, pid);
}
