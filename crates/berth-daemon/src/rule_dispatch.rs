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
const UNHELD_FOR: Duration = Duration::from_secs(60);
const LOST_BY_AN_EARLIER_DAEMON: &str =
    "unknown: berth stopped while it delivered this prompt, so it is not delivered again";

type Outcome = std::result::Result<Option<String>, String>;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

static UNHELD: std::sync::Mutex<Option<HashMap<String, Instant>>> = std::sync::Mutex::new(None);

/// Every daemon of the owner pulls the same prompts, so one for an Agent on another Machine is left
/// to that Machine's daemon; after `UNHELD_FOR` with nobody taking it, it is taken here and fails.
fn left_for_another(hub_key: &str, key: &str, held_here: bool) -> bool {
    let mut unheld = UNHELD.lock().unwrap();
    let unheld = unheld.get_or_insert_with(HashMap::new);
    let id = format!("{hub_key}/{key}");
    if held_here {
        unheld.remove(&id);
        return false;
    }
    unheld.entry(id).or_insert_with(Instant::now).elapsed() < UNHELD_FOR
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
        match hub.rule_dispatch_with_access().await {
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
        if left_for_another(hub_key, &row.key, self.holds_recipient(&row.step)) {
            return;
        }
        let outcome = match take_before_typing(&self.store, hub_key, &row.key) {
            Ok(Some(outcome)) => outcome,
            Ok(None) => {
                let sent = match (&row.step, &row.access) {
                    (DispatchStep::CreateIssues { parent, slices }, _) => {
                        crate::tracker::create_children(&self.store, parent, slices)
                            .await
                            .map(|made| Some(made.to_string()))
                    }
                    (
                        DispatchStep::ReplyThreads {
                            merge_request,
                            threads,
                            waiting,
                        },
                        _,
                    ) => crate::merge_request::reply_threads(merge_request, threads)
                        .await
                        .map(|mut made| {
                            made["waiting"] = (*waiting).into();
                            Some(made.to_string())
                        }),
                    (_, Some(_)) => {
                        let start = self.send_rule_prompt(&row.step);
                        crate::model_access::leased_by_dispatch(hub_key, hub, &row.key, start).await
                    }
                    (_, None) => self.send_rule_prompt(&row.step).await,
                };
                let outcome = sent.map_err(|e| format!("{e:#}"));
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
        let reported = match &row.step {
            DispatchStep::CreateIssues { .. } | DispatchStep::ReplyThreads { .. } => {
                let output = outcome.as_ref().map_err(String::as_str).map(|made| {
                    made.as_deref()
                        .and_then(|text| serde_json::from_str(text).ok())
                        .unwrap_or_default()
                });
                hub.rule_dispatch_output(&row.key, output).await
            }
            _ => {
                let agent = outcome
                    .as_ref()
                    .map(Option::as_deref)
                    .map_err(String::as_str);
                hub.rule_dispatch_done(&row.key, agent).await
            }
        };
        match reported {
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

    fn holds_recipient(&self, step: &DispatchStep) -> bool {
        if let DispatchStep::CreateIssues { parent, .. } = step {
            return crate::tracker::binding_for(&self.store, parent).is_some();
        }
        let DispatchStep::SendPrompt { to, .. } = step else {
            return true;
        };
        match to {
            Recipient::Agent(id) => self
                .store
                .load_tree()
                .is_ok_and(|(_, _, agents, _)| agents.iter().any(|a| a.id.0 == *id)),
            Recipient::AgentOnBranch(branch) => self.agent_on_branch(branch).is_ok(),
            Recipient::NewAgent { .. } => true,
        }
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
    use berth_core::host_text::plain;
    use berth_core::model_access::{AccessKind, ModelAccount, ModelApi};
    use berth_core::rules::filter::RuleEvent;
    use berth_core::rules::parse_rule;
    use berth_core::watcher::Source;
    use berth_hub::{ModelChange, OrgChange};

    use super::*;
    use crate::hooks::HookEnv;
    use crate::hub_rules::tests::{mention_rule, test_hub, workspace, TEAM};
    use crate::model_access::{gate, leased_by_dispatch, leased_env, Access};
    use crate::registry::tests::{seed_agent, seed_projects, seed_worktree, test_daemon};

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
        seed_projects(&daemon, &["p"]);
        seed_worktree(&daemon, "p", "w", "/tmp/p", true);
        seed_agent(&daemon, "a", "w", None);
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

    #[tokio::test]
    async fn of_two_daemons_of_one_owner_only_the_agents_own_takes_its_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let (_team_hub, team) = test_hub(dir.path(), "team").await;
        let rule = mention_rule("mine", "personal");
        team.publish_rule(&serde_json::from_str(&rule).unwrap())
            .await
            .unwrap();
        assert_eq!(team.rule_inbound(&mentioned()).await.unwrap(), 1);
        let other = test_daemon();
        let own = test_daemon();
        seed_projects(&own, &["p"]);
        seed_worktree(&own, "p", "w", "/tmp/p", true);
        seed_agent(&own, "a", "w", None);

        other.pull_rule_dispatch(TEAM, &team).await;
        assert_eq!(
            team.rule_dispatch().await.unwrap().len(),
            1,
            "the other daemon left it"
        );
        assert_eq!(taken(&other.store, TEAM), 0);

        own.pull_rule_dispatch(TEAM, &team).await;
        assert!(
            team.rule_dispatch().await.unwrap().is_empty(),
            "the Agent's daemon took it"
        );
    }

    fn mentioned() -> RuleEvent {
        RuleEvent {
            id: "e-1".into(),
            source: Source::new("hub", ""),
            at_ms: 1,
            kind: "hub.mention".into(),
            payload: serde_json::json!({}),
        }
    }

    async fn workspace_rule_prompt_to_a_new_agent(team: &HubClient) -> String {
        let shop = workspace(team, "shop").await;
        let project = team
            .resolve_projects(&["git@example.com:org/shop.git".to_owned()])
            .await
            .unwrap()[0]
            .project
            .clone()
            .unwrap();
        team.org_change(&OrgChange::AssignProject {
            project: project.clone(),
            workspace: Some(shop.clone()),
        })
        .await
        .unwrap();
        let rule = format!(
            "v: 1
name: fixer
scope: workspace:{shop}
trigger: {{ on: hub.mention }}
reaction:
  steps:
    - send_prompt: {{ to: {{ new_agent: {{ worktree: w-shop, kind: claude }} }}, text: fix }}
"
        );
        let ast = serde_json::to_value(parse_rule(&rule).unwrap()).unwrap();
        team.publish_rule(&ast).await.unwrap();
        assert_eq!(
            team.rule_inbound_of(&mentioned(), Some(project.as_str()))
                .await
                .unwrap(),
            1
        );
        assert!(team.rule_dispatch().await.unwrap().is_empty());
        let marked = team.rule_dispatch_with_access().await.unwrap();
        let [row] = marked.as_slice() else {
            panic!("{marked:?}")
        };
        assert!(row.access.is_some(), "{row:?}");
        row.key.clone()
    }

    #[tokio::test]
    async fn a_workspace_rules_new_agent_with_no_team_account_fails_its_step_and_starts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (_team_hub, team) = test_hub(dir.path(), "team").await;
        let key = workspace_rule_prompt_to_a_new_agent(&team).await;
        let daemon = test_daemon();
        seed_projects(&daemon, &["shop"]);
        seed_worktree(&daemon, "shop", "w-shop", "/tmp/shop", true);

        daemon.pull_rule_dispatch(TEAM, &team).await;

        assert!(daemon.store.load_tree().unwrap().2.is_empty());
        assert!(team.rule_dispatch_with_access().await.unwrap().is_empty());
        let db = rusqlite::Connection::open(dir.path().join("team.db")).unwrap();
        let result: String = db
            .query_row(
                "SELECT result FROM rule_dispatch WHERE key = ?1",
                [&key],
                |r| r.get(0),
            )
            .unwrap();
        let result: serde_json::Value = serde_json::from_str(&result).unwrap();
        let result = plain(result["error"].as_str().unwrap());
        assert!(
            result.contains("No team account serves claude agents in Workspace `shop`"),
            "{result}"
        );
    }

    #[tokio::test]
    async fn a_workspace_rules_new_agent_runs_on_the_account_the_hub_leases_for_the_dispatch() {
        let dir = tempfile::tempdir().unwrap();
        let served = berth_hub::serve_with(
            &dir.path().join("team.db"),
            std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
            berth_hub::Options {
                secret_key: berth_hub::SecretKey::BesideDatabase,
                ..berth_hub::Options::default()
            },
        )
        .await
        .unwrap();
        let team = crate::embedded_hub::owner(&Store::open_in_memory().unwrap(), &served)
            .await
            .unwrap();
        team.models_change(&ModelChange::SaveAccount {
            id: None,
            account: ModelAccount {
                name: "corp-gateway".into(),
                kind: AccessKind::Gateway,
                api: ModelApi::Anthropic,
                models: Vec::new(),
                workspaces: Vec::new(),
                rates: Default::default(),
            },
            base_url: Some("https://llm.example".into()),
        })
        .await
        .unwrap();
        team.models_change(&ModelChange::SetSecret {
            account: "corp-gateway".into(),
            secret: "gw-token".into(),
        })
        .await
        .unwrap();
        let key = workspace_rule_prompt_to_a_new_agent(&team).await;
        let daemon = test_daemon();
        seed_projects(&daemon, &["shop"]);
        seed_worktree(&daemon, "shop", "w-shop", "/tmp/shop", true);

        let worktree = WorktreeId("w-shop".into());
        let start = gate(&daemon.store, &worktree, AgentKind::Claude, None, None);
        let access = leased_by_dispatch(TEAM, &team, &key, start).await.unwrap();

        let Access::Leased(leased) = &access else {
            panic!("a workspace rule's Agent started on its owner's own sign-in")
        };
        assert_eq!(leased.lease.account, "corp-gateway");
        assert_eq!(leased.hub_key, TEAM);
        let agent = AgentId::generate();
        access.hold_for(&agent);
        let env = leased_env(&agent);
        crate::model_access::release(&agent);
        assert!(
            env.contains(&("ANTHROPIC_BASE_URL".into(), "https://llm.example".into())),
            "{env:?}"
        );
        assert!(
            env.contains(&("ANTHROPIC_AUTH_TOKEN".into(), "gw-token".into())),
            "{env:?}"
        );
    }
}
