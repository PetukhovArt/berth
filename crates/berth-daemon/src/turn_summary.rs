use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use berth_core::{AgentId, AgentStatus, EntryKind, ServerEvent};
use rusqlite::OptionalExtension;
use tokio::sync::broadcast::error::RecvError;

use crate::config::Config;
use crate::messenger::{answer, ANSWER_SETTLE};
use crate::registry::{epoch_ms, Daemon};

fn last_posts() -> &'static Mutex<HashMap<AgentId, i64>> {
    static POSTS: OnceLock<Mutex<HashMap<AgentId, i64>>> = OnceLock::new();
    POSTS.get_or_init(Default::default)
}

pub(crate) fn note_post(agent: &AgentId) {
    last_posts()
        .lock()
        .unwrap()
        .insert(agent.clone(), epoch_ms());
}

fn posted_since(agent: &AgentId, since: i64) -> bool {
    last_posts()
        .lock()
        .unwrap()
        .get(agent)
        .is_some_and(|at| *at >= since)
}

#[derive(Default)]
struct Turns {
    status: HashMap<AgentId, AgentStatus>,
    started: HashMap<AgentId, i64>,
    summarized: HashMap<AgentId, i64>,
}

impl Turns {
    fn ended(&mut self, agent: &AgentId, status: AgentStatus, at: i64) -> Option<i64> {
        let before = self.status.insert(agent.clone(), status);
        match status {
            AgentStatus::Running
                if !matches!(
                    before,
                    Some(AgentStatus::Running | AgentStatus::NeedsFeedback)
                ) =>
            {
                self.started.insert(agent.clone(), at);
                None
            }
            AgentStatus::Finished => {
                let start = *self.started.get(agent)?;
                if self.summarized.get(agent) == Some(&start) {
                    return None;
                }
                self.summarized.insert(agent.clone(), start);
                Some(start)
            }
            _ => None,
        }
    }
}

fn unmentioned(text: &str) -> String {
    text.replace('@', "@\u{2060}")
}

pub(crate) fn has_branch(branch: &str) -> bool {
    !branch.is_empty() && branch != "(detached)" && !branch.starts_with("detached @ ")
}

impl Daemon {
    fn reports_through_its_rule(&self, agent: &AgentId) -> bool {
        self.store
            .conn()
            .query_row(
                "SELECT 1 FROM agent_roles WHERE agent_id = ?1",
                [agent.as_str()],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    async fn post_turn_summary(self: Arc<Self>, agent: AgentId, start: i64) {
        tokio::time::sleep(ANSWER_SETTLE).await;
        let config = Config::load();
        if !config.channels {
            return;
        }
        let coordinator = crate::coordinator::work_item(&self.store, &agent).is_some();
        let foreman = coordinator
            || crate::front_door::foreman_channel(&self.store, &agent)
                .ok()
                .flatten()
                .is_some();
        if !(config.turn_summary || foreman)
            || posted_since(&agent, start)
            || self.reports_through_its_rule(&agent)
        {
            return;
        }
        let Some(row) = self.store.get_agent(&agent).ok().flatten() else {
            return;
        };
        let branch = self
            .store
            .get_worktree(&row.worktree_id)
            .ok()
            .flatten()
            .map(|w| w.branch);
        if !coordinator && !branch.as_deref().is_some_and(has_branch) {
            return;
        }
        let Some(last) = self.turn_answer(&row).await else {
            return;
        };
        let text = unmentioned(&answer::summary(&last));
        if let Err(e) = self
            .post_entry(None, EntryKind::Summary, text, vec![], Some(agent.clone()))
            .await
        {
            tracing::warn!(agent = %agent.0, error = %e, "posting the turn summary failed");
        }
    }

    pub async fn run_turn_summary(self: Arc<Self>) {
        let mut turns = Turns::default();
        let mut events = self.events.subscribe();
        loop {
            let event = tokio::select! {
                _ = self.shutdown.cancelled() => break,
                event = events.recv() => event,
            };
            match event {
                Ok(ServerEvent::StatusChanged {
                    agent,
                    status,
                    changed_at,
                    ..
                }) => {
                    if let Some(start) = turns.ended(&agent, status, changed_at) {
                        tokio::spawn(self.clone().post_turn_summary(agent, start));
                    }
                }
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> AgentId {
        AgentId(s.into())
    }

    #[test]
    fn a_turn_is_summarized_once_from_the_prompt_that_started_it() {
        let mut turns = Turns::default();
        let a = id("a");
        assert_eq!(turns.ended(&a, AgentStatus::Finished, 5), None);
        assert_eq!(turns.ended(&a, AgentStatus::Running, 10), None);
        assert_eq!(turns.ended(&a, AgentStatus::NeedsFeedback, 20), None);
        assert_eq!(turns.ended(&a, AgentStatus::Running, 30), None);
        assert_eq!(turns.ended(&a, AgentStatus::Finished, 40), Some(10));
        assert_eq!(turns.ended(&a, AgentStatus::Finished, 41), None);
        assert_eq!(turns.ended(&a, AgentStatus::Running, 50), None);
        assert_eq!(turns.ended(&a, AgentStatus::Finished, 60), Some(50));
    }

    #[test]
    fn a_post_counts_for_the_turn_it_was_made_in() {
        let a = id("turn-summary-post");
        assert!(!posted_since(&a, 0));
        note_post(&a);
        assert!(posted_since(&a, epoch_ms() - 1000));
        assert!(!posted_since(&a, epoch_ms() + 1000));
    }

    #[test]
    fn a_summary_names_no_one_and_needs_a_branch() {
        assert_eq!(unmentioned("ask @agent-2"), "ask @\u{2060}agent-2");
        assert!(berth_hub::mentions_in(&unmentioned("ask @agent-2")).is_empty());
        assert!(has_branch("main"));
        assert!(!has_branch("detached @ 1a2b3c4"));
        assert!(!has_branch("(detached)"));
        assert!(!has_branch(""));
    }
}
