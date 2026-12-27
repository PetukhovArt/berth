use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use berth_core::{Agent, AgentId, AgentStatus, ServerEvent};
use berth_hub::RoleRun;
use rusqlite::{params, OptionalExtension};
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;

use crate::registry::Daemon;
use crate::role_dispatch::{self, Dispatch};
use crate::store::Store;

const SETTLE: Duration = Duration::from_secs(3);
const REWRITE_WITHIN: Duration = Duration::from_secs(120);
const START_WITHIN: Duration = Duration::from_secs(180);
const NEVER_STARTED: &str = "the Agent did not start its turn within 3 minutes: open it to see what it waits on (Claude asks first whether to trust a folder it has not opened before)";
pub(crate) const ROLE_VAR: &str = "JIG_ROLE";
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
    /// Full original stage contract, including machine and report instructions.
    pub(crate) brief: Option<String>,
}

impl RoleLaunch {
    pub(crate) fn is_provisional(&self) -> bool {
        self.work.starts_with("handoff/")
    }
}

pub(crate) enum Reported {
    Waiting,
    Report(Value),
    Failed(String),
}

pub(crate) fn remember(store: &Store, agent: &AgentId, launch: &RoleLaunch) -> Result<()> {
    store.conn().execute(
        "INSERT OR REPLACE INTO agent_roles
           (agent_id, hub_key, work, role, stage, task, brief, report, error, prompts_observed)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL, 1)",
        params![
            agent.as_str(),
            launch.hub_key,
            launch.work,
            launch.run.role,
            launch.run.stage,
            launch.run.task,
            launch.brief,
        ],
    )?;
    Ok(())
}

pub(crate) fn has_launch(store: &Store, agent: &AgentId) -> Result<bool> {
    Ok(store.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM agent_roles WHERE agent_id = ?1)",
        [agent.as_str()],
        |row| row.get(0),
    )?)
}

pub(crate) fn pending_launch(store: &Store, agent: &AgentId) -> Result<Option<RoleLaunch>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT hub_key, work, role, stage, task, brief FROM agent_roles
         WHERE agent_id = ?1 AND report IS NULL AND error IS NULL",
            [agent.as_str()],
            |row| {
                Ok(RoleLaunch {
                    hub_key: row.get(0)?,
                    work: row.get(1)?,
                    run: RoleRun {
                        role: row.get(2)?,
                        stage: row.get(3)?,
                        task: row.get(4)?,
                        resume: None,
                    },
                    brief: row.get(5)?,
                })
            },
        )
        .optional()?)
}

/// Publish the new writer only after its Agent starts. An old report that has
/// already landed wins; a late report from the old Agent cannot settle the work.
pub(crate) fn finish_handoff(
    store: &Store,
    previous: &AgentId,
    new: &AgentId,
    launch: &RoleLaunch,
    provisional: &str,
    prompt: &str,
) -> Result<bool> {
    let mut conn = store.conn();
    let tx = conn.transaction()?;
    let retired = tx.execute(
        "UPDATE agent_roles SET work = ?4, error = 'superseded by another agent', brief = NULL
         WHERE agent_id = ?1 AND hub_key = ?2 AND work = ?3 AND report IS NULL AND error IS NULL
           AND NOT EXISTS (SELECT 1 FROM agent_role_dispatch WHERE agent_id = ?1 AND submitted = 0)",
        params![
            previous.as_str(),
            launch.hub_key,
            launch.work,
            format!("retired/{}", previous.as_str())
        ],
    )?;
    if retired == 0 {
        return Ok(false);
    }
    role_dispatch::clear(&tx, previous)?;
    let changed = tx.execute(
        "UPDATE agent_roles SET work = ?4, prompts_observed = MIN(prompts_observed,
           (SELECT prompts_observed FROM agent_roles WHERE agent_id = ?5))
         WHERE agent_id = ?1 AND hub_key = ?2 AND work = ?3 AND report IS NULL AND error IS NULL",
        params![
            new.as_str(),
            launch.hub_key,
            provisional,
            launch.work,
            previous.as_str()
        ],
    )?;
    if changed != 1 {
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO agent_routes (agent_id, routed_from) VALUES (?1, ?2)",
        params![new.as_str(), previous.as_str()],
    )?;
    tx.execute(
        "INSERT INTO agent_placements
           (agent_id, hub_key, work, requester, requester_name, isolation, unattended)
         SELECT ?2, hub_key, work, requester, requester_name, isolation, unattended
         FROM agent_placements WHERE agent_id = ?1",
        params![previous.as_str(), new.as_str()],
    )?;
    role_dispatch::enqueue(&tx, new, prompt, true)?;
    tx.commit()?;
    Ok(true)
}

pub(crate) fn same_stage_sessions(store: &Store, launch: &RoleLaunch) -> Result<i64> {
    Ok(store.conn().query_row(
        "SELECT COUNT(*) FROM agent_roles WHERE hub_key = ?1 AND task = ?2 AND stage = ?3",
        params![launch.hub_key, launch.run.task, launch.run.stage],
        |r| r.get(0),
    )?)
}

pub(crate) fn reported_with_agent(
    store: &Store,
    hub_key: &str,
    work: &str,
) -> Result<Option<(AgentId, Reported)>> {
    let row: Option<(String, Option<String>, Option<String>)> = store
        .conn()
        .query_row(
            "SELECT agent_id, report, error FROM agent_roles WHERE hub_key = ?1 AND work = ?2",
            params![hub_key, work],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(row.map(|(agent, report, error)| {
        let disposition = match (report, error) {
            (_, Some(error)) => Reported::Failed(error),
            (Some(report), None) => {
                Reported::Report(serde_json::from_str(&report).unwrap_or(Value::Null))
            }
            (None, None) => Reported::Waiting,
        };
        (AgentId(agent), disposition)
    }))
}

#[cfg(test)]
pub(crate) fn reported(store: &Store, hub_key: &str, work: &str) -> Result<Option<Reported>> {
    Ok(reported_with_agent(store, hub_key, work)?.map(|(_, disposition)| disposition))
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
) -> Result<bool> {
    let (report, error) = match outcome {
        Ok(report) => (Some(report.to_string()), None),
        Err(error) => (None, Some(error)),
    };
    let mut conn = store.conn();
    let tx = conn.transaction()?;
    let changed = tx.execute(
        "UPDATE agent_roles SET report = ?2, error = ?3, brief = NULL
         WHERE agent_id = ?1 AND report IS NULL AND error IS NULL",
        params![agent.as_str(), report, error],
    )?;
    if changed > 0 {
        role_dispatch::clear(&tx, agent)?;
    }
    tx.commit()?;
    Ok(changed > 0)
}

impl Daemon {
    fn dispatch_answer(&self, agent: &Agent) -> Result<Option<Option<String>>> {
        let answer = match agent.backend {
            berth_core::Backend::Chat => {
                let checkpoint = role_dispatch::chat_checkpoint(&self.store.conn(), &agent.id)?;
                checkpoint
                    .map(|checkpoint| self.checkpointed_chat_role_answer(&agent.id, checkpoint))
            }
            berth_core::Backend::Terminal => {
                let prompt = role_dispatch::terminal_prompt(&self.store.conn(), &agent.id)?;
                prompt.map(|prompt| self.terminal_role_answer(agent, &prompt))
            }
        };
        Ok(answer)
    }

    fn checkpointed_chat_role_answer(
        &self,
        agent: &AgentId,
        checkpoint: role_dispatch::ChatCheckpoint,
    ) -> Option<String> {
        use berth_core::acp::AcpItem;
        let rows = self.acp_transcript(agent, checkpoint.after).ok()?;
        let mut saw_prompt = false;
        let mut answer = None;
        for at in rows {
            match at.item {
                AcpItem::User { text, .. } => {
                    if saw_prompt
                        || checkpoint
                            .prompt_not_yet_confirmed
                            .as_ref()
                            .is_some_and(|expected| expected != text.trim())
                    {
                        // Never ascribe an adjacent human or earlier turn to
                        // this dispatch without a positive boundary.
                        return None;
                    }
                    saw_prompt = true;
                }
                AcpItem::Assistant { text } if saw_prompt => answer = Some(text),
                _ => {}
            }
        }
        answer
    }

    fn report_of_finished(&self, agent: &AgentId) -> Option<std::result::Result<Value, String>> {
        let row = self.store.get_agent(agent).ok().flatten()?;
        if row.status != AgentStatus::Finished || !waiting(&self.store, agent) {
            return None;
        }
        let answer = match self.dispatch_answer(&row) {
            Ok(Some(answer)) => answer,
            Ok(None) => self.last_answer(&row),
            Err(_) => return None,
        };
        Some(match answer {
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
        if let Some(outcome) = outcome {
            self.accept_report(&agent, outcome);
        }
    }

    fn accept_report(
        self: &Arc<Self>,
        agent: &AgentId,
        outcome: std::result::Result<Value, String>,
    ) {
        match settle(&self.store, agent, outcome) {
            Ok(true) => {
                if let Err(e) = self.end_agent(agent) {
                    tracing::warn!(agent = %agent.0, error = %e, "ending a reported role run failed");
                }
            }
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(agent = %agent.0, error = %e, "recording a role report failed")
            }
        }
    }

    pub(crate) fn settle_acp_role_report(
        self: &Arc<Self>,
        agent: &AgentId,
        provider_failure: bool,
    ) {
        if let Some(outcome) = self.report_of_finished(agent) {
            // Model routing must be able to transfer the pending work before a
            // missing report becomes terminal. A valid report still wins.
            if provider_failure && outcome.is_err() {
                tokio::spawn(self.clone().read_report(agent.clone()));
                return;
            }
            self.accept_report(agent, outcome);
        }
    }

    pub(crate) fn reopen_for_role(self: &Arc<Self>, agent: &AgentId) -> Result<bool> {
        let Some(row) = self.store.get_agent(agent)? else {
            return Ok(false);
        };
        if row.archived || row.ended_at > 0 {
            self.unarchive_agent(agent)?;
        }
        Ok(true)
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
            let dispatch = role_dispatch::state(&daemon.store.conn(), &agent);
            if fresh && matches!(dispatch, Ok(None)) && waiting(&daemon.store, &agent) {
                if let Err(e) = settle(&daemon.store, &agent, Err(NEVER_STARTED.to_owned())) {
                    tracing::warn!(agent = %agent.0, error = %e, "recording a role run that never started failed");
                }
            }
        });
    }

    pub async fn run_role_reports(self: Arc<Self>) {
        // A crash before publishing a handoff can leave an idle provisional
        // Agent behind. It never received work; only the old writer owns it.
        let abandoned = {
            let conn = self.store.conn();
            conn.prepare("SELECT agent_id FROM agent_roles WHERE work LIKE 'handoff/%'")
                .and_then(|mut query| {
                    query
                        .query_map([], |row| row.get::<_, String>(0))?
                        .collect::<rusqlite::Result<Vec<_>>>()
                })
        };
        match abandoned {
            Ok(agents) => {
                for id in agents {
                    let agent = AgentId(id);
                    if let Err(error) = self.end_agent(&agent) {
                        tracing::warn!(agent = %agent, %error, "ending an abandoned handoff failed");
                    }
                    if let Err(error) = self.store.conn().execute(
                        "DELETE FROM agent_roles WHERE agent_id = ?1 AND work LIKE 'handoff/%'",
                        [agent.as_str()],
                    ) {
                        tracing::warn!(agent = %agent, %error, "forgetting an abandoned handoff failed");
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "checking abandoned handoffs failed"),
        }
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
                            if !self.is_acp_agent(&agent) {
                                tokio::spawn(self.clone().read_report(agent));
                            }
                        }
                        AgentStatus::Terminated => {
                            let host_role = crate::machine_work::isolation_of(&self.store, &agent)
                                .is_some_and(|(isolation, _)| {
                                    isolation == berth_core::machines::Isolation::Host
                                });
                            if host_role {
                                // The machine poll owns recovery and has the
                                // original brief; this watcher must not win
                                // the race by settling the work at process exit.
                                continue;
                            }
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

    async fn dispatch_pending_role(self: &Arc<Self>, id: &AgentId, state: Dispatch) -> Result<()> {
        let (prompt, created_at) = match state {
            Dispatch::Pending { prompt, created_at } => (prompt, created_at),
            Dispatch::SendingHere { at } => {
                let session = berth_core::protocol::SessionRef::Agent(id.clone());
                let fresh = self
                    .store
                    .get_agent(id)?
                    .is_some_and(|agent| agent.status == AgentStatus::Fresh);
                let timed_out = fresh
                    && crate::triggers::now_ms().saturating_sub(at)
                        > START_WITHIN.as_millis() as i64;
                if !self.is_alive(&session) || timed_out {
                    self.block_uncertain_dispatch(
                        id,
                        "the assigned Agent did not confirm the submitted prompt",
                    );
                }
                return Ok(());
            }
            Dispatch::Submitted { .. } => return Ok(()),
            Dispatch::FencingHere { at } => {
                if crate::triggers::now_ms().saturating_sub(at) > 15_000 {
                    self.block_uncertain_dispatch(
                        id,
                        "no confirmation that the old process tree stopped",
                    );
                }
                return Ok(());
            }
            Dispatch::Uncertain => {
                self.block_uncertain_dispatch(
                    id,
                    "the daemon stopped during submission; the provider may already have run the prompt",
                );
                return Ok(());
            }
            Dispatch::Unfenced => {
                self.block_uncertain_dispatch(
                    id,
                    "the daemon stopped before confirming the old process tree was stopped",
                );
                return Ok(());
            }
        };
        let prepare = async {
            if let Some(previous) = self.store.routed_from(id)? {
                if self
                    .store
                    .get_agent(&previous)?
                    .is_some_and(|a| !a.is_ended())
                {
                    self.end_agent(&previous)?;
                }
            }
            let session = berth_core::protocol::SessionRef::Agent(id.clone());
            let started = !self.is_alive(&session);
            if started {
                self.restart_agent(id).await?;
            }
            if self.is_acp_agent(id) {
                let agent = self
                    .store
                    .get_agent(id)?
                    .ok_or_else(|| anyhow::anyhow!("the assigned Agent disappeared"))?;
                self.prepare_acp_route(id, agent.model.as_deref(), agent.effort.as_deref())
                    .await?;
            } else if started {
                tokio::time::sleep(crate::triggers::BOOT_GRACE).await;
            }
            self.ensure_not_ended(id)
        };
        let ready = tokio::time::timeout(Duration::from_secs(30), prepare).await;
        if !matches!(ready, Ok(Ok(()))) {
            // Readiness errors are before submission; the pending record
            // stays eligible over either a transient failure or a restart.
            if crate::triggers::now_ms().saturating_sub(created_at)
                > START_WITHIN.as_millis() as i64
            {
                self.block_uncertain_dispatch(
                    id,
                    "the assigned Agent did not become ready; the prompt was not submitted",
                );
            }
            return Ok(());
        }
        let before_seq = if self.is_acp_agent(id) {
            // Flush prior chat items before taking the boundary. The chat
            // dispatcher will not enqueue this behind an already open turn.
            self.acp_transcript(id, self.store.last_acp_seq(id)?)?;
            Some(self.store.last_acp_seq(id)?)
        } else {
            None
        };
        if self.shutdown.is_cancelled()
            || !role_dispatch::claim(&self.store.conn(), id, before_seq)?
        {
            return Ok(());
        }
        let sent = tokio::time::timeout(Duration::from_secs(30), async {
            if self.is_acp_agent(id) {
                self.acp_dispatch_role(id, &prompt).await
            } else {
                self.type_into_agent(id, &prompt).await
            }
        })
        .await;
        if !matches!(sent, Ok(Ok(()))) {
            self.block_uncertain_dispatch(
                id,
                "the provider may already have received the prompt; it was not submitted again",
            );
            return Ok(());
        }
        // Native prompt hooks and ACP provider responses acknowledge the
        // exact payload, not a local paste or an in-memory RPC enqueue.
        Ok(())
    }

    pub(crate) fn ack_role_dispatch(&self, id: &AgentId, prompt: &str) {
        if let Err(error) = role_dispatch::acknowledge(&self.store.conn(), id, prompt) {
            tracing::warn!(agent = %id, %error, "acknowledging the role prompt failed");
        }
    }

    pub(crate) fn block_uncertain_dispatch(self: &Arc<Self>, id: &AgentId, reason: &str) {
        // A Failed receipt would trigger an automatic Hub retry of this
        // stage. Preserve the blocked result as an explicit human decision.
        self.accept_report(id, Ok(serde_json::json!({
            "status": "blocked",
            "exit": "blocked",
            "summary": reason,
            "evidence": [],
            "notChecked": ["whether the interrupted role changed the worktree or performed a side effect"],
            "decisions": [],
            "questions": ["Inspect the existing worktree and session before restarting this role."]
        })));
    }

    pub(crate) async fn recover_waiting_role(self: &Arc<Self>, id: &AgentId) -> Result<()> {
        if self.shutdown.is_cancelled() {
            return Ok(());
        }
        let Some(agent) = self.store.get_agent(id)? else {
            return Ok(());
        };
        if agent.archived || agent.is_ended() {
            settle(&self.store, id, Err(CRASHED.to_owned()))?;
            return Ok(());
        }
        if !matches!(
            crate::machine_work::isolation_of(&self.store, id),
            None | Some((berth_core::machines::Isolation::Host, _))
        ) {
            return Ok(());
        }
        if let Some(Ok(report)) = self.report_of_finished(id) {
            self.accept_report(id, Ok(report));
            return Ok(());
        }
        let dispatch = role_dispatch::state(&self.store.conn(), id)?;
        let no_worker = !self.is_alive(&berth_core::protocol::SessionRef::Agent(id.clone()));
        if no_worker || matches!(dispatch, Some(Dispatch::Uncertain)) {
            if let Some(report) = self
                .dispatch_answer(&agent)?
                .flatten()
                .and_then(|answer| report_in(&answer).ok())
            {
                self.accept_report(id, Ok(report));
                return Ok(());
            }
        }
        match dispatch {
            Some(Dispatch::Submitted { at }) => {
                if agent.status == AgentStatus::Fresh
                    && crate::triggers::now_ms().saturating_sub(at)
                        > START_WITHIN.as_millis() as i64
                {
                    self.block_uncertain_dispatch(
                        id,
                        "the prompt was submitted but no start was acknowledged",
                    );
                    return Ok(());
                }
            }
            Some(state) => return self.dispatch_pending_role(id, state).await,
            None => {}
        }
        if !no_worker {
            return Ok(());
        }
        // The new daemon's empty process map isn't proof that its predecessor
        // left no writer; only a pending handoff with a durable fence can run.
        self.block_uncertain_dispatch(
            id,
            "cannot prove the interrupted role stopped; inspect its worktree before restarting",
        );
        Ok(())
    }

    pub(crate) async fn resume_role(
        self: &Arc<Self>,
        agent: &AgentId,
        launch: &RoleLaunch,
        prompt: &str,
    ) -> Result<bool> {
        if !self.reopen_for_role(agent)? {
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
    use super::*;
    use crate::registry::tests::{seed_agent, seed_projects, seed_worktree, test_daemon};

    const REPORT: &str = r#"{"status":"done","summary":"s","evidence":[],"notChecked":[],"decisions":[],"questions":[]}"#;

    fn stage_agent(daemon: &Arc<Daemon>) -> AgentId {
        seed_projects(daemon, &["p"]);
        seed_worktree(daemon, "p", "root", "/berth-test/p", true);
        seed_agent(daemon, "a1", "root", None);
        let id = AgentId("a1".into());
        let launch = RoleLaunch {
            hub_key: "hub".into(),
            work: "w1".into(),
            run: RoleRun {
                role: "planner".into(),
                stage: Some("plan".into()),
                task: Some("T-1".into()),
                resume: None,
            },
            brief: Some("full stage brief\nREPORT rules".into()),
        };
        remember(&daemon.store, &id, &launch).unwrap();
        id
    }

    fn ended(daemon: &Daemon, id: &AgentId) -> bool {
        daemon.store.get_agent(id).unwrap().unwrap().is_ended()
    }

    #[tokio::test]
    async fn a_role_handoff_preserves_the_work_key_and_fences_old_report() {
        let daemon = test_daemon();
        let old = stage_agent(&daemon);
        seed_agent(&daemon, "a2", "root", None);
        let new = AgentId("a2".into());
        let launch = pending_launch(&daemon.store, &old).unwrap().unwrap();
        let mut staged = launch.clone();
        staged.work = "handoff/test".into();
        remember(&daemon.store, &new, &staged).unwrap();
        assert!(finish_handoff(
            &daemon.store,
            &old,
            &new,
            &launch,
            &staged.work,
            "successor role brief"
        )
        .unwrap());
        assert!(matches!(
            role_dispatch::state(&daemon.store.conn(), &new).unwrap(),
            Some(Dispatch::FencingHere { .. })
        ));
        assert!(!role_dispatch::claim(&daemon.store.conn(), &new, None).unwrap());
        role_dispatch::fence_confirmed(&daemon.store.conn(), &new).unwrap();
        let state = role_dispatch::state(&daemon.store.conn(), &new).unwrap();
        assert!(
            matches!(state, Some(Dispatch::Pending { prompt, .. }) if prompt == "successor role brief")
        );
        assert!(
            has_launch(&daemon.store, &old).unwrap(),
            "the old agent remains a factory role"
        );
        assert!(
            pending_launch(&daemon.store, &old).unwrap().is_none(),
            "it cannot be continued as a regular chat"
        );
        let err = daemon
            .continue_agent_in(&old, berth_core::AgentKind::Codex, None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("already reported or stopped"));
        assert_eq!(daemon.store.load_tree().unwrap().2.len(), 2);
        assert_eq!(
            pending_launch(&daemon.store, &new).unwrap().unwrap().brief,
            launch.brief
        );
        assert!(!settle(
            &daemon.store,
            &old,
            Ok(serde_json::json!({"summary":"late"}))
        )
        .unwrap());
        assert!(settle(
            &daemon.store,
            &new,
            Ok(serde_json::json!({"summary":"new"}))
        )
        .unwrap());
        let (writer, report) = reported_with_agent(&daemon.store, "hub", "w1")
            .unwrap()
            .unwrap();
        assert_eq!(writer, new);
        assert!(matches!(report, Reported::Report(report) if report["summary"] == "new"));
        assert_eq!(daemon.store.routed_from(&writer).unwrap(), Some(old));
    }

    #[test]
    fn a_settled_role_report_ends_the_stage_session_and_stays_readable() {
        let daemon = test_daemon();
        let id = stage_agent(&daemon);

        daemon.accept_report(&id, Ok(serde_json::from_str(REPORT).unwrap()));
        assert!(ended(&daemon, &id));
        assert!(matches!(
            reported(&daemon.store, "hub", "w1").unwrap(),
            Some(Reported::Report(report)) if report["status"] == "done"
        ));

        daemon.leave_ended(&id);
        daemon.accept_report(&id, Err(CRASHED.to_owned()));
        assert!(!ended(&daemon, &id), "a run settles once");
        assert!(matches!(
            reported(&daemon.store, "hub", "w1").unwrap(),
            Some(Reported::Report(_))
        ));
    }

    #[test]
    fn a_failed_role_report_ends_the_stage_session_too() {
        let daemon = test_daemon();
        let id = stage_agent(&daemon);

        daemon.accept_report(&id, Err("no block".into()));
        assert!(ended(&daemon, &id));
        assert!(matches!(
            reported(&daemon.store, "hub", "w1").unwrap(),
            Some(Reported::Failed(why)) if why == "no block"
        ));
    }

    #[test]
    fn a_role_can_queue_only_one_dispatch_and_never_after_a_report() {
        let daemon = test_daemon();
        let id = stage_agent(&daemon);
        role_dispatch::enqueue(&daemon.store.conn(), &id, "resume from here", false).unwrap();
        assert!(
            role_dispatch::enqueue(&daemon.store.conn(), &id, "do not replace", false).is_err()
        );
        assert!(matches!(
            role_dispatch::state(&daemon.store.conn(), &id).unwrap(),
            Some(Dispatch::Pending { prompt, .. }) if prompt == "resume from here"
        ));
        daemon.accept_report(&id, Ok(serde_json::from_str(REPORT).unwrap()));
        assert!(role_dispatch::enqueue(&daemon.store.conn(), &id, "no", false).is_err());
        assert!(role_dispatch::state(&daemon.store.conn(), &id)
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn a_crash_after_capturing_the_dispatch_slot_blocks_replay_instead_of_retrying() {
        let daemon = test_daemon();
        let id = stage_agent(&daemon);
        role_dispatch::enqueue(&daemon.store.conn(), &id, "possibly sent", false).unwrap();
        assert!(role_dispatch::claim(&daemon.store.conn(), &id, None).unwrap());
        assert!(!role_dispatch::claim(&daemon.store.conn(), &id, None).unwrap());
        assert!(matches!(
            role_dispatch::state(&daemon.store.conn(), &id).unwrap(),
            Some(Dispatch::SendingHere { .. })
        ));
        daemon
            .store
            .conn()
            .execute(
                "UPDATE agent_role_dispatch SET epoch = 'an earlier daemon' WHERE agent_id = ?1",
                [id.as_str()],
            )
            .unwrap();
        daemon.recover_waiting_role(&id).await.unwrap();
        assert!(matches!(
            reported(&daemon.store, "hub", "w1").unwrap(),
            Some(Reported::Report(report)) if report["exit"] == "blocked"
        ));
        assert!(role_dispatch::state(&daemon.store.conn(), &id)
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn a_report_persisted_after_the_matching_chat_prompt_survives_a_crash_before_stop() {
        use berth_core::acp::AcpItem;
        let daemon = test_daemon();
        let id = stage_agent(&daemon);
        daemon
            .store
            .set_agent_backend(&id, berth_core::Backend::Chat, Some("antigravity"), None)
            .unwrap();
        daemon
            .store
            .set_agent_status(&id, AgentStatus::Running)
            .unwrap();
        let put = |seq, item: AcpItem| {
            daemon
                .store
                .put_acp_item(&id, seq, &serde_json::to_string(&item).unwrap(), 10)
                .unwrap()
        };
        let result = |summary: &str| {
            format!(
                "STATUS: done\n```json\n{}\n```",
                REPORT.replace("\"s\"", &format!("\"{summary}\""))
            )
        };
        put(
            1,
            AcpItem::Assistant {
                text: result("old-stage"),
            },
        );
        role_dispatch::enqueue(&daemon.store.conn(), &id, "resume role", false).unwrap();
        assert!(role_dispatch::claim(&daemon.store.conn(), &id, Some(1)).unwrap());
        put(
            2,
            AcpItem::User {
                text: "resume role".into(),
                attachments: Vec::new(),
                rewind: None,
            },
        );
        put(
            3,
            AcpItem::Assistant {
                text: result("current-stage"),
            },
        );
        daemon
            .store
            .conn()
            .execute(
                "UPDATE agent_role_dispatch SET epoch = 'an earlier daemon' WHERE agent_id = ?1",
                [id.as_str()],
            )
            .unwrap();

        daemon.recover_waiting_role(&id).await.unwrap();
        assert!(matches!(
            reported(&daemon.store, "hub", "w1").unwrap(),
            Some(Reported::Report(report)) if report["summary"] == "current-stage"
        ));
    }

    #[tokio::test]
    async fn the_successor_does_not_dispatch_if_the_daemon_died_without_fencing_the_source() {
        let daemon = test_daemon();
        let id = stage_agent(&daemon);
        role_dispatch::enqueue(&daemon.store.conn(), &id, "do not send", true).unwrap();
        daemon.store.conn().execute(
            "UPDATE agent_role_dispatch SET fence_epoch = 'an earlier daemon' WHERE agent_id = ?1",
            [id.as_str()],
        ).unwrap();
        assert!(!role_dispatch::claim(&daemon.store.conn(), &id, None).unwrap());
        daemon.recover_waiting_role(&id).await.unwrap();
        assert!(matches!(
            reported(&daemon.store, "hub", "w1").unwrap(),
            Some(Reported::Report(report)) if report["exit"] == "blocked"
        ));
    }

    #[test]
    fn a_role_resume_takes_an_ended_or_archived_stage_session_back() {
        let daemon = test_daemon();
        let id = stage_agent(&daemon);

        daemon.end_agent(&id).unwrap();
        assert!(daemon.ensure_not_ended(&id).is_err());
        assert!(daemon.reopen_for_role(&id).unwrap());
        assert!(daemon.ensure_not_ended(&id).is_ok());

        daemon.end_agent(&id).unwrap();
        daemon.archive_agent(&id).unwrap();
        assert!(daemon.reopen_for_role(&id).unwrap());
        let row = daemon.store.get_agent(&id).unwrap().unwrap();
        assert!(!row.archived && row.ended_at == 0);

        assert!(!daemon.reopen_for_role(&AgentId("gone".into())).unwrap());
    }

    #[test]
    fn a_claude_stage_session_starts_out_of_remote_control_and_a_plain_session_does_not() {
        let daemon = test_daemon();
        let id = stage_agent(&daemon);
        seed_agent(&daemon, "plain", "root", None);
        let args_of = |id: &str| {
            let agent = daemon
                .store
                .get_agent(&AgentId(id.into()))
                .unwrap()
                .unwrap();
            launch(&daemon.store, &agent).0
        };

        let stage = args_of(id.as_str());
        let at = stage.iter().position(|a| a == "--settings").unwrap();
        let settings: Value = serde_json::from_str(&stage[at + 1]).unwrap();
        assert_eq!(settings["remoteControlAtStartup"], false);
        assert!(args_of("plain").is_empty());
    }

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
