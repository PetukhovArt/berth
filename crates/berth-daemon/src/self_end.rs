use std::collections::HashMap;
use std::sync::{Arc, MutexGuard};
use std::time::Duration;
use tokio::sync::watch;

use anyhow::{bail, Context, Result};
use berth_core::{AgentId, AgentStatus, SessionRef};

use crate::registry::Daemon;
use crate::status::HookEvent;

pub const CLAUDE_END_GUIDANCE: &str = "[berth] When the user asks you to end, close or kill this \
session or its agents (\"kill session\", \"end session\", \"закрой сессию\", \"закрой агентов\"), run \
this shell command exactly once:\n\n  berth end-session\n\nberth ends this session once your current \
turn ends and moves it to Ended in the Sessions tree, where opening it resumes the conversation; \
later it moves to the Archive. It ends only this session, never another one. Run it only when the user asks. When the command succeeds, end your \
turn at once with a one-line goodbye, passing on any warning it printed, and make no further tool \
calls. If it fails, report the error.";

pub(crate) const TRANSCRIPT_GRACE: Duration = Duration::from_secs(3);

pub(crate) fn is_turn_end(event: &HookEvent) -> bool {
    match event {
        HookEvent::Stop => true,
        HookEvent::Notification { notification_type } => {
            notification_type.as_deref() == Some("idle_prompt")
        }
        _ => false,
    }
}

pub(crate) type PendingEnds = HashMap<AgentId, watch::Sender<bool>>;

impl Daemon {
    pub fn end_self(self: &Arc<Self>, id: &AgentId) -> Result<()> {
        let mut ends = self.pending_ends.lock().unwrap();
        let agent = self.store.get_agent(id)?.context("agent not found")?;
        if agent.archived {
            bail!("agent is archived");
        }
        if !self.is_alive(&SessionRef::Agent(id.clone())) {
            return self.finish_end(id, ends);
        }
        if ends.contains_key(id) {
            return Ok(());
        }
        let (sender, mut turn) = watch::channel(self.turn_done(id, agent.status));
        ends.insert(id.clone(), sender);
        let daemon = Arc::downgrade(self);
        let id = id.clone();
        tokio::spawn(async move {
            while turn.wait_for(|done| *done).await.is_ok() {
                tokio::select! {
                    changed = turn.changed() => if changed.is_err() { return; },
                    _ = tokio::time::sleep(TRANSCRIPT_GRACE) => {
                        let Some(daemon) = daemon.upgrade() else { return };
                        let ends = daemon.pending_ends.lock().unwrap();
                        match turn.has_changed() {
                            Err(_) => return,
                            Ok(true) => continue,
                            Ok(false) => {
                                if let Err(e) = daemon.finish_end(&id, ends) {
                                    tracing::warn!(agent = %id, error = %e, "end at turn end failed");
                                }
                                return;
                            }
                        }
                    }
                }
            }
        });
        Ok(())
    }

    fn turn_done(&self, id: &AgentId, terminal_status: AgentStatus) -> bool {
        self.acp.turn_open(id).map_or_else(
            || {
                matches!(
                    terminal_status,
                    AgentStatus::Finished | AgentStatus::Terminated
                )
            },
            |open| !open,
        )
    }

    pub(crate) fn update_pending_end(&self, id: &AgentId) {
        if let Some(turn) = self.pending_ends.lock().unwrap().get(id) {
            if let Ok(Some(agent)) = self.store.get_agent(id) {
                let done = self.turn_done(id, agent.status);
                turn.send_if_modified(|previous| std::mem::replace(previous, done) != done);
            }
        }
    }

    pub fn end_agent(&self, id: &AgentId) -> Result<()> {
        self.finish_end(id, self.pending_ends.lock().unwrap())
    }

    fn finish_end(&self, id: &AgentId, mut ends: MutexGuard<'_, PendingEnds>) -> Result<()> {
        self.store.set_agent_ended(id, true)?;
        ends.remove(id);
        self.stop_session_process(&SessionRef::Agent(id.clone()));
        drop(ends);
        self.note_session_killed(id);
        self.broadcast_agent(id)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::tests::{seed_agent, seed_projects, seed_worktree, test_daemon};

    fn ended(daemon: &Daemon, id: &AgentId) -> bool {
        daemon.store.get_agent(id).unwrap().unwrap().is_ended()
    }

    #[tokio::test]
    async fn a_stopped_session_ends_at_once_unless_archived() {
        let daemon = test_daemon();
        seed_projects(&daemon, &["p"]);
        seed_worktree(&daemon, "p", "root", "/berth-test/p", true);
        seed_agent(&daemon, "a2", "root", None);
        let a2 = AgentId("a2".into());

        daemon.end_self(&a2).unwrap();
        assert!(ended(&daemon, &a2), "a stopped session ends at once");
        assert!(
            !daemon.store.get_agent(&a2).unwrap().unwrap().archived,
            "ending is not archiving"
        );
        daemon.archive_agent(&a2).unwrap();
        assert!(daemon.end_self(&a2).is_err(), "an archived row is refused");
    }
}
