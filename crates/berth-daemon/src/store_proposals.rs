use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use berth_core::{AgentId, ServerEvent};
use berth_hub::client::{HubClient, StoreProposal};
use berth_hub::{Event, EVENT_TAG, KIND_ANSWER, KIND_SETTLED};
use tokio::sync::broadcast;

use crate::channel_posts::{find_pending, save_pending, Pending};
use crate::hub_store_clone::fetch_hub;
use crate::hub_stream::HubPush;
use crate::registry::Daemon;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

pub(crate) const STORE_CHANNEL: &str = "store";
const WAITING: &str = "pending";
const SETTLE_WAIT: Duration = Duration::from_secs(2);
const SETTLE_TRIES: u32 = 5;

#[derive(Debug)]
pub(crate) struct Pass {
    open: BTreeSet<String>,
    owed: bool,
}

fn answered(events: &[Event], seq: i64) -> bool {
    let seq = seq.to_string();
    events.iter().any(|e| {
        (e.kind == KIND_ANSWER || e.kind == KIND_SETTLED)
            && e.tags
                .iter()
                .any(|t| t.len() == 2 && t[0] == EVENT_TAG && t[1] == seq)
    })
}

pub(crate) async fn adopt_on(
    store: &Store,
    hub_key: &str,
    hub: &HubClient,
    agents: &[AgentId],
) -> Result<Pass> {
    let proposals = hub.store_proposals().await?;
    let me = hub.me().await?.id;
    let mine: Vec<StoreProposal> = proposals.into_iter().filter(|p| p.owner == me).collect();
    let pass = Pass {
        open: mine.iter().map(|p| p.branch.clone()).collect(),
        owed: mine.iter().any(|p| p.status != WAITING),
    };
    let mut unheld = Vec::new();
    for p in mine.into_iter().filter(|p| p.status == WAITING) {
        if find_pending(store, hub_key, &p.channel, p.seq)?.is_none() {
            unheld.push(p);
        }
    }
    if unheld.is_empty() {
        return Ok(pass);
    }
    let mut ours: HashMap<String, AgentId> = HashMap::new();
    for agent in agents {
        let member = hub.agent(agent.as_str()).await?;
        if !member.is_empty() {
            ours.insert(member, agent.clone());
        }
    }
    for p in unheld {
        let Some(agent) = ours.get(&p.agent) else {
            continue;
        };
        let events = hub.read(&p.channel, p.seq, Some(p.agent.as_str())).await?;
        if answered(&events, p.seq) {
            continue;
        }
        let asked = Pending {
            channel: p.channel,
            seq: p.seq,
            agent: agent.clone(),
            member: p.agent,
            title: p.title,
            options: p.options,
        };
        save_pending(store, hub_key, &asked)?;
    }
    Ok(pass)
}

async fn adopt_pass(
    store: &Store,
    events: &broadcast::Sender<ServerEvent>,
    open: &mut HashMap<String, BTreeSet<String>>,
) -> bool {
    let hubs = RuleHubs::now();
    let agents = crate::channels::live_agents(store);
    let mut owed = false;
    for (key, hub) in hubs.reachable() {
        match adopt_on(store, key, hub, &agents).await {
            Ok(pass) => {
                let was = open.insert(key.to_owned(), pass.open.clone());
                let settled = was.is_some_and(|was| was.iter().any(|b| !pass.open.contains(b)));
                if settled {
                    fetch_hub(key).await;
                    let _ = events.send(ServerEvent::AppsChanged {
                        name: String::new(),
                    });
                }
                owed |= pass.owed;
            }
            Err(e) => {
                tracing::debug!(hub = %key, error = %format!("{e:#}"), "reading the Hub Store proposals failed")
            }
        }
    }
    owed
}

async fn store_appended(events: &mut broadcast::Receiver<ServerEvent>) -> bool {
    loop {
        match events.recv().await {
            Ok(ServerEvent::ChannelAppended { channel, .. }) if channel == STORE_CHANNEL => {
                return true;
            }
            Ok(_) => {}
            Err(broadcast::error::RecvError::Lagged(_)) => return true,
            Err(broadcast::error::RecvError::Closed) => return false,
        }
    }
}

impl Daemon {
    pub(crate) async fn run_store_proposals(self: Arc<Self>, push: Arc<HubPush>) {
        let mut events = self.events.subscribe();
        let mut live = push.watch_live();
        let mut open: HashMap<String, BTreeSet<String>> = HashMap::new();
        let mut tries = 0;
        loop {
            let mut again = false;
            if *live.borrow_and_update() {
                let owed = adopt_pass(&self.store, &self.events, &mut open).await;
                tries = if owed { tries + 1 } else { 0 };
                again = owed && tries <= SETTLE_TRIES;
            }
            let retry = async move {
                if again {
                    tokio::time::sleep(SETTLE_WAIT).await
                } else {
                    std::future::pending::<()>().await
                }
            };
            tokio::select! {
                _ = self.shutdown.cancelled() => break,
                _ = retry => {}
                _ = live.changed() => {}
                woke = store_appended(&mut events) => {
                    if !woke {
                        break;
                    }
                    tokio::select! {
                        _ = self.shutdown.cancelled() => break,
                        _ = tokio::time::sleep(SETTLE_WAIT) => {}
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use berth_hub::StoreChange;

    use super::*;
    use crate::channel_posts::{forget_pending, load_pending};
    use crate::hub_rules::tests::{test_hub, TEAM};

    fn definition(owner: &str, name: &str) -> StoreChange {
        StoreChange {
            path: format!("members/{owner}/definitions/{name}.yaml"),
            content: Some(format!(
                "v: 1\nname: {name}\nscope: personal\nharness: claude\n"
            )),
        }
    }

    #[tokio::test]
    async fn a_proposal_of_this_devices_agent_is_held_for_the_inbox_once() {
        let dir = tempfile::tempdir().unwrap();
        let (_team_hub, team) = test_hub(dir.path(), "team").await;
        let store = Store::open_in_memory().unwrap();
        let me = team.me().await.unwrap().id;
        let ours = AgentId("a-1".into());
        let member = team.agent(ours.as_str()).await.unwrap();
        let elsewhere = team.agent("a-on-another-machine").await.unwrap();
        for (agent, name) in [(&member, "ours"), (&elsewhere, "theirs")] {
            let proposed = team
                .store_commit_as(&[definition(&me, name)], None, Some(agent))
                .await
                .unwrap();
            assert!(proposed.approval.is_some(), "{proposed:?}");
        }
        let agents = [ours.clone()];

        adopt_on(&store, TEAM, &team, &agents).await.unwrap();
        adopt_on(&store, TEAM, &team, &agents).await.unwrap();

        let held = load_pending(&store, TEAM).unwrap();
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!((&held[0].agent, &held[0].member), (&ours, &member));
        assert_eq!(held[0].options, ["Approve", "Reject"]);

        let asked = held[0].clone();
        team.publish(
            &asked.channel,
            KIND_ANSWER,
            "1",
            &[vec![EVENT_TAG.to_owned(), asked.seq.to_string()]],
            None,
        )
        .await
        .unwrap();
        forget_pending(&store, TEAM, &asked.channel, asked.seq);
        adopt_on(&store, TEAM, &team, &agents).await.unwrap();
        assert!(
            load_pending(&store, TEAM).unwrap().is_empty(),
            "an answered proposal came back to the Inbox"
        );
    }
}
