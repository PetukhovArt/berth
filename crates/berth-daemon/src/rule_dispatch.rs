use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use berth_core::rules::decide::Recipient;
use berth_core::{AgentId, AgentKind, TriggerTarget, WorktreeId};
use berth_hub::client::{DispatchStep, HubClient, RuleDispatch};
use rusqlite::{params, OptionalExtension};

use crate::embedded_hub;
use crate::registry::Daemon;
use crate::store::Store;

const PULL_EVERY: Duration = Duration::from_secs(5);
const LOST_BY_AN_EARLIER_DAEMON: &str =
    "unknown: berth stopped while it delivered this prompt, so it is not delivered again";

type Outcome = std::result::Result<Option<String>, String>;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn take_before_typing(store: &Store, key: &str) -> Result<Option<Outcome>> {
    let conn = store.conn();
    let before: Option<Option<String>> = conn
        .query_row(
            "SELECT outcome FROM rule_dispatch_taken WHERE hub_key = ?1 AND key = ?2",
            params![embedded_hub::KEY, key],
            |r| r.get(0),
        )
        .optional()?;
    match before {
        Some(Some(outcome)) => Ok(Some(serde_json::from_str(&outcome)?)),
        Some(None) => Ok(Some(Err(LOST_BY_AN_EARLIER_DAEMON.to_owned()))),
        None => {
            conn.execute(
                "INSERT INTO rule_dispatch_taken (hub_key, key, taken_at) VALUES (?1, ?2, ?3)",
                params![embedded_hub::KEY, key, now_ms()],
            )?;
            Ok(None)
        }
    }
}

fn settle(store: &Store, key: &str, outcome: &Outcome) -> Result<()> {
    store.conn().execute(
        "UPDATE rule_dispatch_taken SET outcome = ?3 WHERE hub_key = ?1 AND key = ?2",
        params![embedded_hub::KEY, key, serde_json::to_string(outcome)?],
    )?;
    Ok(())
}

fn forget(store: &Store, key: &str) -> Result<()> {
    store.conn().execute(
        "DELETE FROM rule_dispatch_taken WHERE hub_key = ?1 AND key = ?2",
        params![embedded_hub::KEY, key],
    )?;
    Ok(())
}

impl Daemon {
    pub(crate) async fn run_rule_dispatch(self: Arc<Self>) {
        loop {
            if let Ok(hub) = embedded_hub::client() {
                crate::rule_outbox::flush(&self.store, &hub).await;
                match hub.rule_dispatch().await {
                    Ok(rows) => {
                        for row in rows {
                            self.deliver_rule_prompt(&hub, row).await;
                        }
                    }
                    Err(e) => tracing::debug!(error = %e, "reading the prompts of rules failed"),
                }
            }
            tokio::select! {
                _ = self.shutdown.cancelled() => break,
                _ = tokio::time::sleep(PULL_EVERY) => {}
            }
        }
    }

    async fn deliver_rule_prompt(self: &Arc<Self>, hub: &HubClient, row: RuleDispatch) {
        let outcome = match take_before_typing(&self.store, &row.key) {
            Ok(Some(outcome)) => outcome,
            Ok(None) => {
                let outcome = self
                    .send_rule_prompt(&row.step)
                    .await
                    .map_err(|e| format!("{e:#}"));
                if let Err(e) = settle(&self.store, &row.key, &outcome) {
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
                if let Err(e) = forget(&self.store, &row.key) {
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
