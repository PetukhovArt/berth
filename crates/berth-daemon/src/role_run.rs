use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use berth_core::{Agent, AgentId, AgentStatus, ServerEvent};
use berth_hub::RoleRun;
use rusqlite::{params, OptionalExtension};
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;

use crate::registry::Daemon;
use crate::store::Store;

const SETTLE: Duration = Duration::from_secs(3);
const REWRITE_WITHIN: Duration = Duration::from_secs(120);
const START_WITHIN: Duration = Duration::from_secs(180);
const NEVER_STARTED: &str = "the Agent did not start its turn within 3 minutes: open it to see what it waits on (Claude asks first whether to trust a folder it has not opened before)";
const ROLE_VAR: &str = "JIG_ROLE";
const TELEMETRY_VAR: &str = "OTEL_RESOURCE_ATTRIBUTES";
const REPORT_FIELDS: [&str; 6] = [
    "status",
    "summary",
    "evidence",
    "notChecked",
    "decisions",
    "questions",
];
const STATUSES: [&str; 4] = ["done", "issues", "blocked", "question"];
const CRASHED: &str = "the Agent's process ended before it wrote its role report";

#[derive(Debug, Clone)]
pub(crate) struct RoleLaunch {
    pub(crate) hub_key: String,
    pub(crate) work: String,
    pub(crate) run: RoleRun,
}

pub(crate) enum Reported {
    Waiting,
    Report(Value),
    Failed(String),
}

pub(crate) fn remember(store: &Store, agent: &AgentId, launch: &RoleLaunch) -> Result<()> {
    store.conn().execute(
        "INSERT OR REPLACE INTO agent_roles
           (agent_id, hub_key, work, role, stage, task, report, error)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL)",
        params![
            agent.as_str(),
            launch.hub_key,
            launch.work,
            launch.run.role,
            launch.run.stage,
            launch.run.task
        ],
    )?;
    Ok(())
}

pub(crate) fn reported(store: &Store, hub_key: &str, work: &str) -> Result<Option<Reported>> {
    let row: Option<(Option<String>, Option<String>)> = store
        .conn()
        .query_row(
            "SELECT report, error FROM agent_roles WHERE hub_key = ?1 AND work = ?2",
            params![hub_key, work],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.map(|(report, error)| match (report, error) {
        (_, Some(error)) => Reported::Failed(error),
        (Some(report), None) => {
            Reported::Report(serde_json::from_str(&report).unwrap_or(Value::Null))
        }
        (None, None) => Reported::Waiting,
    }))
}

fn workspace_name(store: &Store, agent: &Agent) -> Option<String> {
    store
        .conn()
        .query_row(
            "SELECT s.name FROM worktrees w JOIN projects p ON p.id = w.project_id
             JOIN workspaces s ON s.id = COALESCE(p.workspace_id, 'default')
             WHERE w.id = ?1",
            [agent.worktree_id.as_str()],
            |r| r.get(0),
        )
        .ok()
}

fn attribute(value: &str) -> String {
    value.replace([',', '=', ' '], "_")
}

pub(crate) fn launch(store: &Store, agent: &Agent) -> (Vec<String>, Vec<(String, String)>) {
    let row: Option<(String, Option<String>, Option<String>)> = store
        .conn()
        .query_row(
            "SELECT role, stage, task FROM agent_roles WHERE agent_id = ?1",
            [agent.id.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .ok()
        .flatten();
    let Some((role, stage, task)) = row else {
        return (Vec::new(), Vec::new());
    };
    let mut attributes = vec![format!("berth.role={}", attribute(&role))];
    for (name, value) in [
        ("berth.stage", stage),
        ("berth.task", task),
        ("berth.workspace", workspace_name(store, agent)),
    ] {
        if let Some(value) = value {
            attributes.push(format!("{name}={}", attribute(&value)));
        }
    }
    let env = vec![
        (ROLE_VAR.to_owned(), role.clone()),
        (TELEMETRY_VAR.to_owned(), attributes.join(",")),
    ];
    let args = crate::agent::terminal(agent.kind)
        .map(|terminal| (terminal.role_args)(&role))
        .unwrap_or_default();
    (args, env)
}

pub(crate) fn report_in(message: &str) -> std::result::Result<Value, String> {
    let status_line = message
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("STATUS:"))
        .map(|s| s.trim().to_owned());
    let block = message
        .rsplit_once("```json")
        .and_then(|(_, rest)| rest.split_once("```"))
        .map(|(json, _)| json.trim())
        .ok_or("the last message has no ```json block")?;
    let report: Value =
        serde_json::from_str(block).map_err(|e| format!("the report block is not JSON: {e}"))?;
    let missing: Vec<&str> = REPORT_FIELDS
        .iter()
        .copied()
        .filter(|field| report.get(field).is_none())
        .collect();
    if !missing.is_empty() {
        return Err(format!("the report lacks {}", missing.join(", ")));
    }
    let status = report["status"].as_str().unwrap_or_default();
    if !STATUSES.contains(&status) {
        return Err(format!(
            "the report status `{status}` is not one of {}",
            STATUSES.join(", ")
        ));
    }
    if status_line.as_deref().is_some_and(|line| line != status) {
        return Err(format!(
            "the STATUS line says `{}`, the report `{status}`",
            status_line.unwrap_or_default()
        ));
    }
    Ok(report)
}

fn waiting(store: &Store, agent: &AgentId) -> bool {
    store
        .conn()
        .query_row(
            "SELECT 1 FROM agent_roles WHERE agent_id = ?1 AND report IS NULL AND error IS NULL",
            [agent.as_str()],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some()
}

fn settle(
    store: &Store,
    agent: &AgentId,
    outcome: std::result::Result<Value, String>,
) -> Result<()> {
    let (report, error) = match outcome {
        Ok(report) => (Some(report.to_string()), None),
        Err(error) => (None, Some(error)),
    };
    store.conn().execute(
        "UPDATE agent_roles SET report = ?2, error = ?3
         WHERE agent_id = ?1 AND report IS NULL AND error IS NULL",
        params![agent.as_str(), report, error],
    )?;
    Ok(())
}

impl Daemon {
    fn report_of_finished(&self, agent: &AgentId) -> Option<std::result::Result<Value, String>> {
        let row = self.store.get_agent(agent).ok().flatten()?;
        if row.status != AgentStatus::Finished || !waiting(&self.store, agent) {
            return None;
        }
        Some(match self.last_answer(&row) {
            Some(text) => report_in(&text)
                .map_err(|why| format!("the Agent stopped without a valid role report: {why}")),
            None => Err("the Agent stopped without a role report".to_owned()),
        })
    }

    async fn read_report(self: Arc<Self>, agent: AgentId) {
        tokio::time::sleep(SETTLE).await;
        let mut outcome = self.report_of_finished(&agent);
        if matches!(outcome, Some(Err(_))) {
            tokio::time::sleep(REWRITE_WITHIN).await;
            outcome = self.report_of_finished(&agent);
        }
        let Some(outcome) = outcome else {
            return;
        };
        if let Err(e) = settle(&self.store, &agent, outcome) {
            tracing::warn!(agent = %agent.0, error = %e, "recording a role report failed");
        }
    }

    pub(crate) fn watch_role_start(self: &Arc<Self>, agent: AgentId) {
        let daemon = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(START_WITHIN).await;
            let fresh = daemon
                .store
                .get_agent(&agent)
                .ok()
                .flatten()
                .is_some_and(|row| row.status == AgentStatus::Fresh);
            if fresh && waiting(&daemon.store, &agent) {
                if let Err(e) = settle(&daemon.store, &agent, Err(NEVER_STARTED.to_owned())) {
                    tracing::warn!(agent = %agent.0, error = %e, "recording a role run that never started failed");
                }
            }
        });
    }

    pub async fn run_role_reports(self: Arc<Self>) {
        let mut events = self.events.subscribe();
        loop {
            let event = tokio::select! {
                _ = self.shutdown.cancelled() => break,
                event = events.recv() => event,
            };
            match event {
                Ok(ServerEvent::StatusChanged { agent, status, .. }) => {
                    if !waiting(&self.store, &agent) {
                        continue;
                    }
                    match status {
                        AgentStatus::Finished => {
                            tokio::spawn(self.clone().read_report(agent));
                        }
                        AgentStatus::Terminated => {
                            if let Err(e) = settle(&self.store, &agent, Err(CRASHED.to_owned())) {
                                tracing::warn!(agent = %agent.0, error = %e, "recording a crashed role run failed");
                            }
                        }
                        _ => {}
                    }
                }
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    }

    pub(crate) async fn resume_role(
        self: &Arc<Self>,
        agent: &AgentId,
        launch: &RoleLaunch,
        prompt: &str,
    ) -> Result<bool> {
        if self.store.get_agent(agent)?.is_none() {
            return Ok(false);
        }
        remember(&self.store, agent, launch)?;
        self.fire_target(&berth_core::TriggerTarget::Agent(agent.clone()), prompt)
            .await?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::report_in;

    #[test]
    fn a_role_report_is_the_last_json_block_and_matches_its_status_line() {
        let report = r#"{"status":"done","summary":"s","evidence":[],"notChecked":[],"decisions":[],"questions":[]}"#;
        let good = format!("STATUS: done\n\nwork\n\n```json\n{report}\n```");
        assert_eq!(report_in(&good).unwrap()["status"], "done");
        let wrong = format!("STATUS: blocked\n```json\n{report}\n```");
        assert!(report_in(&wrong).unwrap_err().contains("STATUS line"));
        assert!(report_in("STATUS: done\nno block").is_err());
        let partial = "STATUS: done\n```json\n{\"status\":\"done\"}\n```";
        assert!(report_in(partial).unwrap_err().contains("lacks summary"));
    }
}
