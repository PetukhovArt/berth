use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard};

use berth_core::AgentId;

const SENT_KEPT: usize = 2000;

#[derive(Default)]
pub(crate) struct Bridge {
    sent: Mutex<VecDeque<(i64, AgentId)>>,
    awaiting: Mutex<HashSet<AgentId>>,
    queued: Mutex<HashMap<AgentId, VecDeque<String>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Bridge {
    pub fn remember(&self, message: i64, agent: &AgentId) {
        let mut sent = lock(&self.sent);
        if sent.len() >= SENT_KEPT {
            sent.pop_front();
        }
        sent.push_back((message, agent.clone()));
    }

    pub fn agent_of(&self, message: i64) -> Option<AgentId> {
        lock(&self.sent)
            .iter()
            .rev()
            .find(|(id, _)| *id == message)
            .map(|(_, agent)| agent.clone())
    }

    pub fn expect_answer(&self, agent: &AgentId) {
        lock(&self.awaiting).insert(agent.clone());
    }

    pub fn awaiting(&self, agent: &AgentId) -> bool {
        lock(&self.awaiting).contains(agent)
    }

    pub fn answered(&self, agent: &AgentId) {
        lock(&self.awaiting).remove(agent);
    }

    pub fn queue(&self, agent: &AgentId, prompt: String) -> usize {
        let mut queued = lock(&self.queued);
        let line = queued.entry(agent.clone()).or_default();
        line.push_back(prompt);
        line.len()
    }

    pub fn next_queued(&self, agent: &AgentId) -> Option<String> {
        let mut queued = lock(&self.queued);
        let line = queued.get_mut(agent)?;
        let next = line.pop_front();
        if line.is_empty() {
            queued.remove(agent);
        }
        next
    }
}
