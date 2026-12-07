use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use berth_core::ServerEvent;
use berth_hub::client::HubClient;
use berth_hub::{
    Event, RuleFrame, RuleNext, CAPABILITY_RULE_STREAM, KIND_ANSWER, KIND_REQUEST, KIND_SETTLED,
};
use tokio::sync::Notify;

use crate::embedded_hub;
use crate::hub_rules::{HUB_PERSONAL, HUB_TEAM};
use crate::registry::Daemon;
use crate::rule_hubs::RuleHubs;

const RETRY: Duration = Duration::from_secs(5);
const RETRY_WITHOUT_STREAM: Duration = Duration::from_secs(60);

pub(crate) type HubsOf = Arc<dyn Fn() -> RuleHubs + Send + Sync>;

#[derive(Default)]
pub(crate) struct RulePush {
    wake: Notify,
    live: Mutex<HashSet<String>>,
}

impl RulePush {
    pub(crate) fn is_live(&self, hub_key: &str) -> bool {
        self.live.lock().unwrap().contains(hub_key)
    }

    pub(crate) async fn woken(&self) {
        self.wake.notified().await
    }

    fn set_live(&self, hub_key: &str, live: bool) {
        {
            let mut streams = self.live.lock().unwrap();
            if live {
                streams.insert(hub_key.to_owned());
            } else {
                streams.remove(hub_key);
            }
        }
        self.wake.notify_one();
    }
}

#[derive(Clone, Copy)]
enum Slot {
    Personal,
    Team,
}

impl Slot {
    fn name(self) -> &'static str {
        match self {
            Slot::Personal => HUB_PERSONAL,
            Slot::Team => HUB_TEAM,
        }
    }

    fn pick(self, hubs: &RuleHubs) -> Option<(String, HubClient)> {
        match self {
            Slot::Personal => hubs
                .embedded
                .as_ref()
                .ok()
                .map(|hub| (embedded_hub::KEY.to_owned(), hub.clone())),
            Slot::Team => match hubs.team() {
                Some(Ok((key, hub))) => Some((key.to_owned(), hub.clone())),
                _ => None,
            },
        }
    }
}

enum StreamEnd {
    Shutdown,
    Dropped,
    RightsChanged,
    NoStream,
}

impl Daemon {
    pub(crate) async fn run_rule_streams(self: Arc<Self>, push: Arc<RulePush>) {
        let hubs_of: HubsOf = Arc::new(RuleHubs::now);
        tokio::join!(
            self.follow_rules(Slot::Personal, hubs_of.clone(), push.clone()),
            self.follow_rules(Slot::Team, hubs_of, push),
        );
    }

    async fn follow_rules(&self, slot: Slot, hubs_of: HubsOf, push: Arc<RulePush>) {
        loop {
            let picked = slot.pick(&hubs_of());
            let end = match &picked {
                Some((hub_key, hub)) => self.follow_rule_stream(slot, hub_key, hub, &push).await,
                None => StreamEnd::Dropped,
            };
            let wait = match end {
                StreamEnd::Shutdown => return,
                StreamEnd::RightsChanged => continue,
                StreamEnd::Dropped => RETRY,
                StreamEnd::NoStream => RETRY_WITHOUT_STREAM,
            };
            tokio::select! {
                _ = self.shutdown.cancelled() => return,
                _ = tokio::time::sleep(wait) => {}
            }
        }
    }

    async fn follow_rule_stream(
        &self,
        slot: Slot,
        hub_key: &str,
        hub: &HubClient,
        push: &RulePush,
    ) -> StreamEnd {
        let mut subscription = match hub.subscribe_rules().await {
            Ok(subscription) => subscription,
            Err(e) => {
                tracing::debug!(hub = hub_key, error = %e, "rule stream unavailable");
                return match hub.hub_version().await {
                    Ok(found)
                        if !found
                            .capabilities
                            .iter()
                            .any(|c| c == CAPABILITY_RULE_STREAM) =>
                    {
                        StreamEnd::NoStream
                    }
                    _ => StreamEnd::Dropped,
                };
            }
        };
        push.set_live(hub_key, true);
        let mut switched = crate::hub_session::HOLDER.watch_switches();
        let end = loop {
            let next = tokio::select! {
                _ = self.shutdown.cancelled() => break StreamEnd::Shutdown,
                _ = switched.changed() => break StreamEnd::RightsChanged,
                next = subscription.next() => next,
            };
            match next {
                Ok(RuleNext::Frame(frame)) => self.on_rule_frame(slot, frame, push),
                Ok(RuleNext::Event(event)) => self.on_personal_request(slot, event),
                Ok(RuleNext::Closed) => break StreamEnd::Dropped,
                Ok(RuleNext::RightsChanged) => break StreamEnd::RightsChanged,
                Err(e) => {
                    tracing::debug!(hub = hub_key, error = %e, "rule stream dropped");
                    break StreamEnd::Dropped;
                }
            }
        };
        push.set_live(hub_key, false);
        end
    }

    fn on_personal_request(&self, slot: Slot, event: Event) {
        let request = matches!(event.kind, KIND_REQUEST | KIND_ANSWER | KIND_SETTLED);
        if matches!(slot, Slot::Personal)
            && request
            && crate::channels::hub_key() != embedded_hub::KEY
        {
            self.broadcast(ServerEvent::ChannelAppended {
                channel: event.channel,
                seq: event.seq,
            });
        }
    }

    fn on_rule_frame(&self, slot: Slot, frame: RuleFrame, push: &RulePush) {
        match frame {
            RuleFrame::RuleDispatch => push.wake.notify_one(),
            RuleFrame::RuleRun { rule, run } => match serde_json::to_string(&run) {
                Ok(run_json) => self.broadcast(ServerEvent::RuleRun {
                    hub: slot.name().to_owned(),
                    rule,
                    run_json,
                }),
                Err(e) => tracing::warn!(rule = %rule, error = %e, "a rule run did not encode"),
            },
            RuleFrame::RuleChanged { rule } => self.broadcast(ServerEvent::RulesChanged {
                hub: slot.name().to_owned(),
                rule,
            }),
            RuleFrame::Unknown => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use berth_core::rules::filter::RuleEvent;
    use berth_core::watcher::Source;
    use serde_json::Value;

    use super::*;
    use crate::hooks::HookEnv;
    use crate::hub_rules::tests::{mention_rule, test_hub};
    use crate::registry::tests::{seed_agent, seed_projects, seed_worktree};
    use crate::store::Store;

    fn daemon() -> Arc<Daemon> {
        let daemon = Daemon::new(
            Arc::new(Store::open_in_memory().unwrap()),
            HookEnv {
                port: 0,
                token: String::new(),
            },
        );
        seed_projects(&daemon, &["p"]);
        seed_worktree(&daemon, "p", "w", "/tmp/p", true);
        seed_agent(&daemon, "a", "w", None);
        daemon
            .store
            .set_agent_ended(&berth_core::AgentId("a".into()), true)
            .unwrap();
        daemon
    }

    fn mention(id: &str) -> RuleEvent {
        RuleEvent {
            id: id.into(),
            source: Source::new("hub", ""),
            at_ms: 1,
            kind: "hub.mention".into(),
            payload: serde_json::json!({}),
        }
    }

    fn only(hub: &HubClient) -> HubsOf {
        let hub = hub.clone();
        Arc::new(move || RuleHubs {
            embedded: Ok(hub.clone()),
            team: None,
        })
    }

    async fn taken_within(hub: &HubClient, limit: Duration) -> bool {
        let until = Instant::now() + limit;
        while Instant::now() < until {
            if hub.rule_dispatch().await.unwrap().is_empty() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    #[tokio::test]
    async fn a_dispatch_frame_wakes_the_pull_and_each_step_of_the_run_is_broadcast() {
        let dir = tempfile::tempdir().unwrap();
        let (_embedded_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let rule: serde_json::Value =
            serde_json::from_str(&mention_rule("mine", "personal")).unwrap();
        let rule = embedded.publish_rule(&rule).await.unwrap().rule.id;
        let daemon = daemon();
        let mut events = daemon.events.subscribe();
        let push = Arc::new(RulePush::default());

        let follower = daemon.clone();
        let (hubs_of, pushed) = (only(&embedded), push.clone());
        tokio::spawn(async move { follower.follow_rules(Slot::Personal, hubs_of, pushed).await });
        let live_by = Instant::now() + Duration::from_secs(5);
        while !push.is_live(embedded_hub::KEY) && Instant::now() < live_by {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            push.is_live(embedded_hub::KEY),
            "the rule stream never went live"
        );
        let puller = daemon.clone();
        let (hubs_of, pushed) = (only(&embedded), push.clone());
        tokio::spawn(async move { puller.dispatch_rules(hubs_of, pushed).await });
        tokio::time::sleep(Duration::from_millis(300)).await;

        assert_eq!(embedded.rule_inbound(&mention("e-1")).await.unwrap(), 1);
        assert!(
            taken_within(&embedded, Duration::from_secs(3)).await,
            "the prompt waited for the timer, not the frame"
        );

        let mut runs: Vec<Value> = Vec::new();
        let until = Instant::now() + Duration::from_secs(5);
        while runs.last().is_none_or(|run| run["status"] == "live") {
            let left = until.saturating_duration_since(Instant::now());
            match tokio::time::timeout(left, events.recv()).await {
                Ok(Ok(ServerEvent::RuleRun {
                    hub,
                    rule: of,
                    run_json,
                })) => {
                    assert_eq!((hub.as_str(), of.as_str()), (HUB_PERSONAL, rule.as_str()));
                    runs.push(serde_json::from_str(&run_json).unwrap());
                }
                Ok(Ok(_)) => {}
                _ => break,
            }
        }
        assert!(runs.len() >= 2, "{runs:?}");
        assert_ne!(runs.last().unwrap()["status"], "live", "{runs:?}");
        daemon.shutdown.cancel();
    }

    #[tokio::test]
    async fn without_a_live_rule_stream_the_pull_still_delivers() {
        let dir = tempfile::tempdir().unwrap();
        let (_embedded_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let rule: serde_json::Value =
            serde_json::from_str(&mention_rule("mine", "personal")).unwrap();
        embedded.publish_rule(&rule).await.unwrap();
        let daemon = daemon();
        let push = Arc::new(RulePush::default());

        let puller = daemon.clone();
        let hubs_of = only(&embedded);
        tokio::spawn(async move { puller.dispatch_rules(hubs_of, push).await });
        tokio::time::sleep(Duration::from_millis(300)).await;

        assert_eq!(embedded.rule_inbound(&mention("e-1")).await.unwrap(), 1);
        assert!(taken_within(&embedded, Duration::from_secs(8)).await);
        daemon.shutdown.cancel();
    }
}
