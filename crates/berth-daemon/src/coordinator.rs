use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use berth_core::{AgentId, AgentKind, EntityId, Origin, WorktreeId};
use berth_hub::client::HubClient;
use berth_hub::{FactoryActor, WorkItemDetail, WorkItemEntry, WorkItemView};
use rusqlite::{params, OptionalExtension};

use crate::embedded_hub;
use crate::registry::{CreateAgentSpec, Daemon};
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

const END_STATES: [&str; 4] = ["done", "closed", "answered", "split_done"];
const SPLIT_DONE: &str = "split_done";
const STAGES_WITH_OTHER_READERS: [&str; 1] = ["examine"];
const LOG_BUDGET: usize = 10 * 1024;
const LINE_BUDGET: usize = 1500;
pub(crate) const COMMANDS: [&str; 9] = [
    "berth factory retry",
    "berth factory decide",
    "berth factory tell",
    "berth factory propose",
    "berth rules retry",
    "berth rules decide",
    "berth rules tell",
    "berth rules propose",
    "berth channel read",
];
const IMPLEMENT_STAGE: &str = "implement";

fn names_hidden_scenarios(text: &str) -> bool {
    text.contains("jig:hidden-scenarios")
        || text.match_indices("HID-").any(|(at, _)| {
            text[at + 4..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
        })
}

pub(crate) fn work_item(store: &Store, agent: &AgentId) -> Option<String> {
    store
        .conn()
        .query_row(
            "SELECT work_item FROM coordinators WHERE agent_id = ?1",
            [agent.as_str()],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
}

pub(crate) fn lives(item: &WorkItemView) -> bool {
    let open = |state: &str| !END_STATES.contains(&state);
    open(&item.state)
        || item.state == SPLIT_DONE
            && item.children.len() >= 2
            && item
                .children
                .iter()
                .any(|c| c.state.as_deref().is_some_and(open))
}

pub(crate) fn restart_prompt(store: &Store, agent: &AgentId) -> Option<String> {
    store
        .conn()
        .query_row(
            "SELECT prompt FROM coordinators WHERE agent_id = ?1",
            [agent.as_str()],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
}

fn live(
    store: &Store,
    key: Option<&str>,
    hub_key: Option<&str>,
) -> Result<Vec<(AgentId, String, i64)>> {
    let conn = store.conn();
    let mut st = conn.prepare(
        "SELECT c.agent_id, c.work_item, c.updated_at FROM coordinators c
         JOIN agents a ON a.id = c.agent_id
         WHERE a.archived = 0 AND a.ended_at = 0
           AND (?1 IS NULL OR c.work_item = ?1) AND (?2 IS NULL OR c.hub_key = ?2)",
    )?;
    let rows = st
        .query_map(params![key, hub_key], |r| {
            Ok((AgentId(r.get(0)?), r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub(crate) fn hub_of(store: &Store, agent: &AgentId) -> Result<Option<String>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT hub_key FROM coordinators WHERE agent_id = ?1",
            [agent.as_str()],
            |r| r.get(0),
        )
        .optional()?)
}

pub(crate) fn live_agent(store: &Store, hub_key: &str, key: &str) -> Result<Option<AgentId>> {
    Ok(live(store, Some(key), Some(hub_key))?
        .into_iter()
        .next()
        .map(|(agent, _, _)| agent))
}

fn clip(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(LINE_BUDGET) {
        Some((at, _)) => format!("{}...", &flat[..at]),
        None => flat,
    }
}

fn line(entry: &WorkItemEntry, unread_roles: &[&str]) -> Option<String> {
    let d = &entry.detail;
    let s = |field: &str| d[field].as_str().unwrap_or_default();
    let text = match entry.kind.as_str() {
        "moved" => format!(
            "moved {} -> {}",
            entry.from.as_deref().unwrap_or_default(),
            entry.to.as_deref().unwrap_or_default()
        ),
        "reported" if !STAGES_WITH_OTHER_READERS.contains(&s("stage")) => format!(
            "stage {} ({}) reported {}: {}",
            s("stage"),
            s("role"),
            s("status"),
            s("summary")
        ),
        "decision" if !unread_roles.contains(&s("role")) => {
            format!(
                "decision by {}: {} (why: {})",
                s("role"),
                s("decision"),
                s("why")
            )
        }
        "answered" => format!(
            "the owner answered the plan card, {}: {}",
            if d["approved"].as_bool() == Some(true) {
                "approved"
            } else {
                "not approved"
            },
            s("text")
        ),
        "card" => format!("plan card: {}", s("card")),
        "run_failed" => format!(
            "rule {} failed: {}; `berth factory retry` runs it again",
            s("rule"),
            s("reason")
        ),
        _ => return None,
    };
    Some(format!("- {}", clip(&text)))
}

fn render(detail: &WorkItemDetail) -> String {
    let unread_roles: Vec<&str> = detail
        .log
        .iter()
        .filter(|e| e.kind == "reported")
        .filter(|e| {
            STAGES_WITH_OTHER_READERS.contains(&e.detail["stage"].as_str().unwrap_or_default())
        })
        .filter_map(|e| e.detail["role"].as_str())
        .collect();
    let lines: Vec<String> = detail
        .log
        .iter()
        .filter_map(|e| line(e, &unread_roles))
        .collect();
    let mut size: usize = lines.iter().map(|l| l.len() + 1).sum();
    let mut cut = 0;
    while size > LOG_BUDGET && cut < lines.len() {
        size -= lines[cut].len() + 1;
        cut += 1;
    }
    let mut text = format!("State: {}\n", detail.item.state);
    for child in &detail.item.children {
        let state = child.state.as_deref().unwrap_or("not a Work Item");
        text.push_str(&format!("Slice {}: {state}\n", child.key));
    }
    if cut > 0 {
        text.push_str("(older entries left out)\n");
    }
    text + &lines[cut..].join("\n")
}

fn prompt(key: &str, detail: &WorkItemDetail) -> String {
    format!(
        "You are the coordinator of the factory Work Item `{key}`. The owner talks to you in the berth Channel `{key}`, and the last message of each of your turns is posted there as your answer, so end every turn with a short answer to the owner. Each stage of the Work Item (triage, plan, examine, implement, verify) runs as its own session; you do not start or stop them. Explain the stage reports and the plan's questions in plain words and answer the owner's counter-questions. Never close a gate yourself: the owner answers the cards. Do not edit files or code, run nothing that writes except the commands below, and do not run `berth post`.\n\nYour commands:\n- `berth channel read {key}` reads the Channel.\n- `berth factory retry {key}` runs a failed stage again. Use it only after a stage failed and after you told the owner you will retry it.\n- `berth factory decide {key} \"<decision>\"` records a decision in the Work Item's log, and the following stages get it in their prompt. Use it only to record what the owner decided, in the owner's words.\n- `berth factory tell {key} \"<text>\"` sends text to the stage session that runs now. Use it to pass the owner's instruction to the running stage.\n- `berth factory propose {key} \"<answer lines>\"` shows the owner your answer to the open plan card with a button to send it. When you and the owner agree on the answer, run it with the exact lines, one per line: `approve` or `reject`, then `Q<n>: <answer>` and `D<n>: <decision>`. Only the owner's click sends the answer; until berth tells you the owner confirmed, never say the card is answered.\n\nThe Work Item so far:\n{}\n\nAnswer with one or two sentences on where the Work Item stands now, then wait for the owner.",
        render(detail)
    )
}

impl Daemon {
    pub(crate) async fn tell_stage(
        self: &Arc<Self>,
        key: &str,
        text: &str,
        sender: Option<&AgentId>,
        by: FactoryActor,
    ) -> Result<String> {
        let hubs = RuleHubs::now();
        let of_sender = match sender {
            Some(id) => hub_of(&self.store, id)?,
            None => None,
        };
        let candidates: Vec<&str> = match &of_sender {
            Some(hub_key) => vec![hub_key],
            None => [Some(embedded_hub::KEY), hubs.team_key()]
                .into_iter()
                .flatten()
                .collect(),
        };
        let mut running = None;
        for hub_key in candidates {
            if let Some(agent) = crate::front_door::run_agent(&self.store, hub_key, key)? {
                running = Some((hub_key, agent));
                break;
            }
        }
        let Some((hub_key, agent)) = running else {
            bail!("no stage of `{key}` is running now");
        };
        let stage: Option<String> = self.store.conn().query_row(
            "SELECT stage FROM agent_roles WHERE agent_id = ?1",
            [agent.as_str()],
            |r| r.get(0),
        )?;
        if stage.as_deref() == Some(IMPLEMENT_STAGE) && names_hidden_scenarios(text) {
            bail!("the implement stage must not see the hidden scenarios: leave out HID-<n> and jig:hidden-scenarios");
        }
        let writer = match sender {
            None => "The owner".to_owned(),
            Some(id) if work_item(&self.store, id).is_some() => "The coordinator".to_owned(),
            Some(id) => format!("Agent `{}`", id.as_str()),
        };
        let quoted = format!("{writer} writes: {text}");
        let delivered = self.deliver_prompt(&agent, &quoted).await?;
        let by = match sender {
            Some(id) => self.actor_of(Some(&Origin::Agent(id.clone()))),
            None => by,
        };
        self.note_delivered(&agent, delivered, false, by);
        let reachable = hubs.reachable();
        let (_, hub) = reachable
            .iter()
            .find(|(at, _)| *at == hub_key)
            .with_context(|| format!("the hub of `{key}` is not reachable"))?;
        hub.post_note(key, &quoted, None).await?;
        Ok(serde_json::json!({ "agent": agent.as_str() }).to_string())
    }

    pub(crate) async fn start_coordinator(
        self: &Arc<Self>,
        hub_key: &str,
        hub: &HubClient,
        key: &str,
        work: &str,
        worktree: WorktreeId,
    ) -> Result<()> {
        if let Some(agent) = live_agent(&self.store, hub_key, key)? {
            self.store.conn().execute(
                "UPDATE coordinators SET work = ?2 WHERE agent_id = ?1",
                params![agent.0, work],
            )?;
            return Ok(());
        }
        let detail = hub.work_item(key).await?;
        let prompt = prompt(key, &detail);
        let target = self.trusted_coordinator_target(&worktree).await?;
        let made = self
            .create_agent_allowing(
                CreateAgentSpec {
                    creation_source: Some(berth_core::SessionCreationSource::Agent),
                    worktree,
                    name: crate::machine_work::short_key(key).to_owned(),
                    kind: target.kind,
                    model: target.model,
                    effort: target.effort,
                    auto_title: false,
                    starting_prompt: Some(prompt.clone()),
                    definition: None,
                    access: None,
                    role: None,
                },
                &COMMANDS,
            )
            .await?;
        let EntityId::Agent(agent) = made else {
            bail!("the coordinator did not start as an Agent");
        };
        self.store.conn().execute(
            "INSERT INTO coordinators
               (agent_id, hub_key, work_item, prompt, updated_at, work, prompts_observed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1)",
            params![agent.0, hub_key, key, prompt, detail.item.updated_at, work],
        )?;
        self.broadcast_agent(&agent)
    }

    async fn trusted_coordinator_target(
        &self,
        worktree: &WorktreeId,
    ) -> Result<crate::router::rules::RouteTarget> {
        let worktree = self
            .store
            .get_worktree(worktree)?
            .with_context(crate::not_found::worktree)?;
        let project = self
            .store
            .get_project(&worktree.project_id)?
            .with_context(crate::not_found::project)?;
        let config = crate::config::Config::load();
        let target = match crate::config::value_for_project(&config.coordinator_harness, &project) {
            None => self.pick_routed_target(Some("coordinator"), None).await,
            Some(harness) => crate::router::rules::RouteTarget {
                kind: AgentKind::parse(harness)
                    .filter(|kind| AgentKind::NATIVE.contains(kind))
                    .ok_or_else(|| {
                        anyhow!("no harness `{harness}` in berth for coordinator_harness")
                    })?,
                model: None,
                effort: None,
            },
        };
        if let Some(terminal) = crate::agent::terminal(target.kind) {
            if let Err(e) = (terminal.trust_dir)(&worktree.path) {
                tracing::warn!(error = %e, "trusting the coordinator's folder failed");
            }
        }
        Ok(target)
    }

    pub(crate) async fn check_coordinators(self: &Arc<Self>, hub_key: &str, hub: &HubClient) {
        self.note_unwatched_coordinators(hub_key);
        let coordinators = match live(&self.store, None, Some(hub_key)) {
            Ok(found) if !found.is_empty() => found,
            Ok(_) => return,
            Err(e) => {
                tracing::warn!(error = %e, "reading the coordinators failed");
                return;
            }
        };
        let Ok(items) = hub.work_items().await else {
            return;
        };
        for (agent, key, seen) in coordinators {
            match items.iter().find(|i| i.key == key) {
                Some(item) if lives(item) => {
                    let stamp = item
                        .children
                        .iter()
                        .filter_map(|c| items.iter().find(|i| i.key == c.key))
                        .map(|i| i.updated_at)
                        .fold(item.updated_at, i64::max);
                    if stamp <= seen {
                        continue;
                    }
                    if let Ok(detail) = hub.work_item(&key).await {
                        if let Err(e) = self.store.conn().execute(
                            "UPDATE coordinators SET prompt = ?2, updated_at = ?3 WHERE agent_id = ?1",
                            params![agent.0, prompt(&key, &detail), stamp],
                        ) {
                            tracing::warn!(agent = %agent.0, error = %e, "refreshing a coordinator's prompt failed");
                        }
                    }
                }
                _ => self.end_coordinator(&agent),
            }
        }
    }

    pub(crate) fn end_coordinators_of(self: &Arc<Self>, key: &str) {
        match live(&self.store, Some(key), None) {
            Ok(found) => found
                .iter()
                .for_each(|(agent, _, _)| self.end_coordinator(agent)),
            Err(e) => tracing::warn!(error = %e, "reading the coordinators failed"),
        }
    }

    fn end_coordinator(self: &Arc<Self>, agent: &AgentId) {
        if let Err(e) = self.end_agent(agent) {
            tracing::warn!(agent = %agent.0, error = %e, "ending a coordinator failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::tests::{seed_agent, seed_projects, seed_worktree, test_daemon};
    use crate::role_run::{remember, RoleLaunch};

    const KEY: &str = "org/app#42";

    #[tokio::test]
    async fn a_ticket_with_the_same_key_on_another_hub_has_its_own_sessions() {
        let daemon = test_daemon();
        seed_projects(&daemon, &["p"]);
        seed_worktree(&daemon, "p", "root", "/berth-test/p", true);
        let store = &daemon.store;
        let on = |hub_key: &str| {
            let run = |store| crate::front_door::run_agent(store, hub_key, KEY).unwrap();
            let lead = live_agent(store, hub_key, KEY).unwrap();
            (lead.map(|a| a.0), run(store).map(|a| a.0))
        };
        for hub_key in ["embedded", "team"] {
            assert_eq!(on(hub_key), (None, None));
            let (lead, planner) = (format!("lead-{hub_key}"), format!("planner-{hub_key}"));
            seed_agent(&daemon, &lead, "root", None);
            seed_agent(&daemon, &planner, "root", None);
            store
                .conn()
                .execute(
                    "INSERT INTO coordinators (agent_id, hub_key, work_item, prompt, updated_at)
                     VALUES (?1, ?2, ?3, '', 0)",
                    params![lead, hub_key, KEY],
                )
                .unwrap();
            let launch = RoleLaunch {
                hub_key: hub_key.into(),
                work: format!("mw-{hub_key}"),
                run: serde_json::from_value(serde_json::json!({"role":"planner","task":KEY}))
                    .unwrap(),
                brief: None,
            };
            remember(store, &AgentId(planner.clone()), &launch).unwrap();
            assert_eq!(on(hub_key), (Some(lead), Some(planner)));
        }
        assert_eq!(on("embedded").0.as_deref(), Some("lead-embedded"));
    }
}
