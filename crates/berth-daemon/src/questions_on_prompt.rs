use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use berth_core::AgentId;
use berth_hub::{EVENT_TAG, KIND_SETTLED};

use crate::channel_posts::{
    asking_hubs_team_first, asking_keys_team_first, find_pending, forget_pending, load_pending,
    Pending,
};
use crate::hub_rules::RULES_CHANNEL;
use crate::registry::Daemon;
use crate::rule_hubs::RuleHubs;
use crate::store_proposals::STORE_CHANNEL;

const NOTE_TTL: Duration = Duration::from_secs(30 * 60);
const NOTES_PER_AGENT: usize = 16;
const CLOSED: &str = "Closed: the session got a new prompt";

struct Typed {
    at: Instant,
    text: String,
}

static TYPED_BY_BERTH: LazyLock<Mutex<HashMap<AgentId, Vec<Typed>>>> =
    LazyLock::new(Default::default);

fn decided_on_the_hub(p: &Pending) -> bool {
    p.channel == RULES_CHANNEL || p.channel == STORE_CHANNEL
}

fn same_prompt(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

pub fn note_berth_prompt(agent: &AgentId, text: &str) {
    let mut typed = TYPED_BY_BERTH.lock().unwrap();
    let notes = typed.entry(agent.clone()).or_default();
    notes.retain(|note| note.at.elapsed() < NOTE_TTL);
    if notes.len() >= NOTES_PER_AGENT {
        notes.remove(0);
    }
    notes.push(Typed {
        at: Instant::now(),
        text: text.to_string(),
    });
}

pub fn typed_by_berth(agent: &AgentId, prompt: Option<&str>) -> bool {
    let mut typed = TYPED_BY_BERTH.lock().unwrap();
    let Some(notes) = typed.get_mut(agent) else {
        return false;
    };
    notes.retain(|note| note.at.elapsed() < NOTE_TTL);
    let hit = match prompt {
        Some(prompt) => notes
            .iter()
            .position(|note| same_prompt(&note.text, prompt)),
        None => (!notes.is_empty()).then_some(0),
    };
    if let Some(i) = hit {
        notes.remove(i);
    }
    if notes.is_empty() {
        typed.remove(agent);
    }
    hit.is_some()
}

impl Daemon {
    pub fn questions_before_prompt(&self, agent: &AgentId, prompt: Option<&str>) -> Vec<Pending> {
        if typed_by_berth(agent, prompt) {
            return Vec::new();
        }
        self.open_questions(agent)
    }

    pub(crate) fn open_questions(&self, agent: &AgentId) -> Vec<Pending> {
        let mut asked = Vec::new();
        for key in asking_keys_team_first(&RuleHubs::now()) {
            match load_pending(&self.store, key) {
                Ok(pending) => asked.extend(
                    pending
                        .into_iter()
                        .filter(|p| &p.agent == agent && !decided_on_the_hub(p)),
                ),
                Err(e) => {
                    tracing::warn!(agent = %agent.0, error = %e, "reading posted questions failed");
                }
            }
        }
        asked
    }

    pub async fn close_questions(&self, asked: Vec<Pending>) {
        if asked.is_empty() {
            return;
        }
        let hubs = RuleHubs::now();
        let keys = asking_keys_team_first(&hubs);
        let reachable = asking_hubs_team_first(&hubs);
        for p in asked {
            let held = keys.iter().copied().find(|key| {
                find_pending(&self.store, key, &p.channel, p.seq)
                    .ok()
                    .flatten()
                    .is_some_and(|row| row.agent == p.agent)
            });
            let Some(key) = held else {
                continue;
            };
            if let Some((_, hub)) = reachable.iter().find(|(at, _)| *at == key) {
                let tags = [vec![EVENT_TAG.to_string(), p.seq.to_string()]];
                if let Err(e) = hub
                    .publish(&p.channel, KIND_SETTLED, CLOSED, &tags, Some(&p.member))
                    .await
                {
                    tracing::warn!(channel = %p.channel, error = %e, "closing a posted question failed");
                }
            }
            forget_pending(&self.store, key, &p.channel, p.seq);
        }
    }

    pub fn person_prompted(self: &Arc<Self>, agent: &AgentId, prompt: Option<&str>) {
        let asked = self.questions_before_prompt(agent, prompt);
        if asked.is_empty() {
            return;
        }
        let daemon = self.clone();
        tokio::spawn(async move { daemon.close_questions(asked).await });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_berth_typed_is_known_once_by_its_text() {
        let agent = AgentId("typed-agent".into());
        note_berth_prompt(&agent, "Answer to \"Ship it?\": Yes\nnow");
        assert!(!typed_by_berth(&agent, Some("ship it")));
        assert!(typed_by_berth(
            &agent,
            Some("Answer to \"Ship it?\": Yes now")
        ));
        assert!(!typed_by_berth(
            &agent,
            Some("Answer to \"Ship it?\": Yes now")
        ));
        assert!(!typed_by_berth(&agent, None));
        note_berth_prompt(&agent, "continue");
        assert!(typed_by_berth(&agent, None));
        assert!(!typed_by_berth(&AgentId("other".into()), None));
    }
}
