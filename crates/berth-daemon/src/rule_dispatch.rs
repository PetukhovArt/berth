use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use berth_core::rules::decide::Recipient;
use berth_core::{AgentId, AgentKind, TriggerTarget, WorktreeId};
use berth_hub::client::{DispatchStep, HubClient, RuleDispatch};
use rusqlite::{params, OptionalExtension};

use crate::registry::Daemon;
use crate::rule_hubs::RuleHubs;
use crate::rule_stream::{HubsOf, RulePush};
use crate::store::Store;

const PULL_EVERY: Duration = Duration::from_secs(5);
const LIVE_PULL_EVERY: Duration = Duration::from_secs(60);
const LOST_BY_AN_EARLIER_DAEMON: &str =
    "unknown: berth stopped while it delivered this prompt, so it is not delivered again";

type Outcome = std::result::Result<Option<String>, String>;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn take_before_typing(store: &Store, hub_key: &str, key: &str) -> Result<Option<Outcome>> {
    let conn = store.conn();
    let before: Option<Option<String>> = conn
        .query_row(
            "SELECT outcome FROM rule_dispatch_taken WHERE hub_key = ?1 AND key = ?2",
            params![hub_key, key],
            |r| r.get(0),
        )
        .optional()?;
    match before {
        Some(Some(outcome)) => Ok(Some(serde_json::from_str(&outcome)?)),
        Some(None) => Ok(Some(Err(LOST_BY_AN_EARLIER_DAEMON.to_owned()))),
        None => {
            conn.execute(
                "INSERT INTO rule_dispatch_taken (hub_key, key, taken_at) VALUES (?1, ?2, ?3)",
                params![hub_key, key, now_ms()],
            )?;
            Ok(None)
        }
    }
}

fn settle(store: &Store, hub_key: &str, key: &str, outcome: &Outcome) -> Result<()> {
    store.conn().execute(
        "UPDATE rule_dispatch_taken SET outcome = ?3 WHERE hub_key = ?1 AND key = ?2",
        params![hub_key, key, serde_json::to_string(outcome)?],
    )?;
    Ok(())
}

fn forget(store: &Store, hub_key: &str, key: &str) -> Result<()> {
    store.conn().execute(
        "DELETE FROM rule_dispatch_taken WHERE hub_key = ?1 AND key = ?2",
        params![hub_key, key],
    )?;
    Ok(())
}

impl Daemon {
    pub(crate) async fn run_rule_dispatch(self: Arc<Self>, push: Arc<RulePush>) {
        self.dispatch_rules(Arc::new(RuleHubs::now), push).await
    }

    pub(crate) async fn dispatch_rules(self: &Arc<Self>, hubs_of: HubsOf, push: Arc<RulePush>) {
        let mut pulled: HashMap<String, Instant> = HashMap::new();
        let mut woken = true;
        loop {
            let hubs = hubs_of();
            for (hub_key, hub) in hubs.reachable() {
                let every = self.pull_every(&push, hub_key);
                let due = woken || pulled.get(hub_key).is_none_or(|at| at.elapsed() >= every);
                if !due {
                    continue;
                }
                crate::rule_outbox::flush(&self.store, hub_key, hub).await;
                self.pull_rule_dispatch(hub_key, hub).await;
                pulled.insert(hub_key.to_owned(), Instant::now());
            }
            woken = tokio::select! {
                _ = self.shutdown.cancelled() => break,
                _ = tokio::time::sleep(PULL_EVERY) => false,
                _ = push.woken() => true,
            };
        }
    }

    fn pull_every(&self, push: &RulePush, hub_key: &str) -> Duration {
        if push.is_live(hub_key) && crate::rule_outbox::is_empty(&self.store, hub_key) {
            LIVE_PULL_EVERY
        } else {
            PULL_EVERY
        }
    }

    async fn pull_rule_dispatch(self: &Arc<Self>, hub_key: &str, hub: &HubClient) {
        match hub.rule_dispatch().await {
            Ok(rows) => {
                for row in rows {
                    self.deliver_rule_prompt(hub_key, hub, row).await;
                }
            }
            Err(e) => {
                tracing::debug!(hub = hub_key, error = %e, "reading the prompts of rules failed")
            }
        }
    }

    async fn deliver_rule_prompt(
        self: &Arc<Self>,
        hub_key: &str,
        hub: &HubClient,
        row: RuleDispatch,
    ) {
        let outcome = match take_before_typing(&self.store, hub_key, &row.key) {
            Ok(Some(outcome)) => outcome,
            Ok(None) => {
                let outcome = self
                    .send_rule_prompt(&row.step)
                    .await
                    .map_err(|e| format!("{e:#}"));
                if let Err(e) = settle(&self.store, hub_key, &row.key, &outcome) {
                    tracing::warn!(key = %row.key, error = %e, "recording a rule prompt failed");
                }
                outcome
            }
            Err(e) => {
                tracing::warn!(key = %row.key, error = %e, "taking a rule prompt failed");
                return;
            }
        };
        let reported = outcome
            .as_ref()
            .map(Option::as_deref)
            .map_err(String::as_str);
        match hub.rule_dispatch_done(&row.key, reported).await {
            Ok(()) => {
                if let Err(e) = forget(&self.store, hub_key, &row.key) {
                    tracing::warn!(key = %row.key, error = %e, "forgetting a rule prompt failed");
                }
            }
            Err(e) => tracing::debug!(key = %row.key, error = %e, "reporting a rule prompt failed"),
        }
    }

    async fn send_rule_prompt(self: &Arc<Self>, step: &DispatchStep) -> Result<Option<String>> {
        let DispatchStep::SendPrompt { to, text } = step else {
            bail!("unsupported step: update berth");
        };
        let (target, agent) = match to {
            Recipient::Agent(id) => (TriggerTarget::Agent(AgentId(id.clone())), Some(id.clone())),
            Recipient::AgentOnBranch(branch) => {
                let id = self.agent_on_branch(branch)?;
                (TriggerTarget::Agent(id.clone()), Some(id.0))
            }
            Recipient::NewAgent { worktree, kind } => {
                let kind = match kind {
                    Some(kind) => {
                        AgentKind::parse(kind).ok_or_else(|| anyhow!("no Agent Kind `{kind}`"))?
                    }
                    None => AgentKind::default(),
                };
                let worktree = WorktreeId(worktree.clone());
                (TriggerTarget::NewAgent { worktree, kind }, None)
            }
        };
        self.fire_target(&target, text).await?;
        Ok(agent)
    }

    fn agent_on_branch(&self, branch: &str) -> Result<AgentId> {
        let (_, worktrees, agents, _) = self.store.load_tree()?;
        worktrees
            .iter()
            .filter(|w| w.branch == branch)
            .flat_map(|w| {
                agents
                    .iter()
                    .filter(move |a| a.worktree_id == w.id && !a.archived && !a.is_ended())
            })
            .max_by_key(|a| a.status_changed_at)
            .map(|a| a.id.clone())
            .ok_or_else(|| anyhow!("no Agent works on branch `{branch}`"))
    }
}

#[cfg(test)]
mod tests {
    use berth_core::rules::filter::RuleEvent;
    use berth_core::watcher::Source;

    use super::*;
    use crate::hooks::HookEnv;
    use crate::hub_rules::tests::{mention_rule, test_hub, TEAM};

    fn taken(store: &Store, hub_key: &str) -> i64 {
        store
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM rule_dispatch_taken WHERE hub_key = ?1",
                [hub_key],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[tokio::test]
    async fn a_dispatch_from_the_team_hub_is_sent_once() {
        let dir = tempfile::tempdir().unwrap();
        let (_team_hub, team) = test_hub(dir.path(), "team").await;
        let rule = mention_rule("mine", "personal");
        team.publish_rule(&serde_json::from_str(&rule).unwrap())
            .await
            .unwrap();
        let event = RuleEvent {
            id: "e-1".into(),
            source: Source::new("hub", ""),
            at_ms: 1,
            kind: "hub.mention".into(),
            payload: serde_json::json!({}),
        };
        assert_eq!(team.rule_inbound(&event).await.unwrap(), 1);
        let key = team.rule_dispatch().await.unwrap()[0].key.clone();
        let daemon = Daemon::new(
            Arc::new(Store::open_in_memory().unwrap()),
            HookEnv {
                port: 0,
                token: String::new(),
            },
        );
        daemon
            .store
            .conn()
            .execute(
                "INSERT INTO rule_dispatch_taken (hub_key, key, taken_at) VALUES (?1, ?2, 0)",
                params![TEAM, key],
            )
            .unwrap();

        daemon.pull_rule_dispatch(TEAM, &team).await;

        assert!(team.rule_dispatch().await.unwrap().is_empty());
        assert_eq!(taken(&daemon.store, TEAM), 0, "the hub took the report");
        assert_eq!(taken(&daemon.store, crate::embedded_hub::KEY), 0);
        let db = rusqlite::Connection::open(dir.path().join("team.db")).unwrap();
        let result: String = db
            .query_row(
                "SELECT result FROM rule_dispatch WHERE key = ?1",
                [&key],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            result.contains(LOST_BY_AN_EARLIER_DAEMON),
            "a prompt taken before a crash was typed again: {result}"
        );
    }
}
