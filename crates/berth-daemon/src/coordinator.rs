use std::sync::Arc;

use anyhow::{bail, Result};
use berth_core::{AgentId, AgentKind, EntityId, WorktreeId};
use berth_hub::client::HubClient;
use berth_hub::{WorkItemDetail, WorkItemEntry};
use rusqlite::{params, OptionalExtension};

use crate::registry::{CreateAgentSpec, Daemon};
use crate::store::Store;

const END_STATES: [&str; 4] = ["done", "closed", "answered", "split_done"];
const STAGES_WITH_OTHER_READERS: [&str; 1] = ["examine"];
const LOG_BUDGET: usize = 10 * 1024;
const LINE_BUDGET: usize = 1500;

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

pub(crate) fn live_agent(store: &Store, key: &str) -> Result<Option<AgentId>> {
    Ok(live(store, Some(key), None)?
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
    if cut > 0 {
        text.push_str("(older entries left out)\n");
    }
    text + &lines[cut..].join("\n")
}

fn prompt(key: &str, detail: &WorkItemDetail) -> String {
    format!(
        "You are the coordinator of the factory Work Item `{key}`. The owner talks to you in the berth Channel `{key}`, and the last message of each of your turns is posted there as your answer, so end every turn with a short answer to the owner. Each stage of the Work Item (triage, plan, examine, implement, verify) runs as its own session; you do not start or stop them. Explain the stage reports and the plan's questions in plain words and answer the owner's counter-questions. Never close a gate yourself: the owner answers the cards. Do not edit files or code, run nothing that writes, and do not run `berth post`.\n\nThe Work Item so far:\n{}\n\nAnswer with one or two sentences on where the Work Item stands now, then wait for the owner.",
        render(detail)
    )
}

impl Daemon {
    pub(crate) async fn start_coordinator(
        self: &Arc<Self>,
        hub_key: &str,
        hub: &HubClient,
        key: &str,
        worktree: WorktreeId,
    ) -> Result<()> {
        if !live(&self.store, Some(key), None)?.is_empty() {
            return Ok(());
        }
        let detail = hub.work_item(key).await?;
        let prompt = prompt(key, &detail);
        let made = self
            .create_agent(CreateAgentSpec {
                worktree,
                name: crate::machine_work::short_key(key).to_owned(),
                kind: AgentKind::default(),
                model: None,
                effort: None,
                auto_title: false,
                starting_prompt: Some(prompt.clone()),
                definition: None,
                access: None,
                role: None,
            })
            .await?;
        let EntityId::Agent(agent) = made else {
            bail!("the coordinator did not start as an Agent");
        };
        self.store.conn().execute(
            "INSERT INTO coordinators (agent_id, hub_key, work_item, prompt, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![agent.0, hub_key, key, prompt, detail.item.updated_at],
        )?;
        self.broadcast_agent(&agent)
    }

    pub(crate) async fn check_coordinators(self: &Arc<Self>, hub_key: &str, hub: &HubClient) {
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
                Some(item) if !END_STATES.contains(&item.state.as_str()) => {
                    if item.updated_at <= seen {
                        continue;
                    }
                    if let Ok(detail) = hub.work_item(&key).await {
                        if let Err(e) = self.store.conn().execute(
                            "UPDATE coordinators SET prompt = ?2, updated_at = ?3 WHERE agent_id = ?1",
                            params![agent.0, prompt(&key, &detail), detail.item.updated_at],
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
