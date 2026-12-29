use anyhow::{anyhow, Result};
use axum::http::StatusCode;
use berth_core::machines::Isolation;
use berth_core::rules::decide::InputKind;
use berth_core::rules::{AgentTarget, RunOn};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::frame::Out;
use crate::machine_work::{
    MachineWork, PlaceTarget, Placement, Requester, RoleRun, RunStep, WorkDone, WorkProject,
};
use crate::machines::MachinesSeen;
use crate::rights::{Member, Refusal};
use crate::store::{now_ms, Store};

const UNPLACED: &str = "unplaced";
const FAILED: &str = "failed";
const PENDING: &str = "pending";
const ID_PREFIX: &str = "mw-";
pub(crate) const WAITING: &str = "waiting";
const RUN_ENDED: &str = "the rule run ended before a Machine started the Agent";

pub(crate) struct Ask<'a> {
    pub(crate) project: &'a str,
    pub(crate) branch: Option<&'a str>,
    pub(crate) base: Option<&'a str>,
    pub(crate) prompt: &'a str,
    pub(crate) harness: Option<&'a str>,
    pub(crate) model: Option<&'a str>,
    pub(crate) effort: Option<&'a str>,
    pub(crate) profile: Option<&'a str>,
    pub(crate) fallback: Option<&'a AgentTarget>,
    pub(crate) on: &'a RunOn,
    pub(crate) isolation: Isolation,
    pub(crate) own_only: bool,
    pub(crate) role: Option<RoleRun>,
    pub(crate) semaphores: &'a [String],
    pub(crate) reaches: &'a [String],
}

#[derive(Serialize, Deserialize)]
struct Queued {
    placement: Placement,
    own_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fallback: Option<AgentTarget>,
}

fn hub_project(db: &Connection, named: &str) -> Result<Option<WorkProject>> {
    Ok(db
        .query_row(
            "SELECT id, remote, name FROM projects WHERE id = ?1 OR name = ?1
             ORDER BY id = ?1 DESC, created_at LIMIT 1",
            [named],
            |r| {
                Ok(WorkProject {
                    id: r.get(0)?,
                    remote: r.get(1)?,
                    name: r.get(2)?,
                })
            },
        )
        .optional()?)
}

fn member_of(db: &Connection, id: &str) -> Result<Option<Member>> {
    let found: Option<(String, String, String)> = db
        .query_row(
            "SELECT m.name, r.id, r.name FROM members m JOIN roles r ON r.id = m.role
             WHERE m.id = ?1 AND m.kind = 'person' AND m.status = 'approved'",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((name, role, role_name)) = found else {
        return Ok(None);
    };
    Ok(Some(Member::holding(
        db,
        id.to_owned(),
        name,
        role,
        role_name,
        None,
    )?))
}

pub(super) fn fail_unstarted_work_of_runs(db: &Connection, runs: &str, value: &str) -> Result<()> {
    db.execute(
        &format!(
            "UPDATE machine_work SET status = ?2, result = ?3, updated_at = ?4
             WHERE status IN (?5, ?6) AND run IN ({runs})"
        ),
        params![
            value,
            FAILED,
            json!({ "error": RUN_ENDED }).to_string(),
            now_ms(),
            UNPLACED,
            PENDING
        ],
    )?;
    Ok(())
}

fn refusal_text(refusal: Refusal) -> String {
    let (_, text): (StatusCode, String) = refusal.into();
    text
}

pub(super) fn placement_id(db: &Connection, run: &str, step: &str) -> Result<String> {
    let last_failure: Option<i64> = db.query_row(
        "SELECT MAX(n) FROM rule_steps WHERE run = ?1
           AND json_extract(commands, '$[#-1].command') = 'finish'
           AND json_extract(commands, '$[#-1].outcome') = 'failed'",
        [run],
        |r| r.get(0),
    )?;
    let id = format!("{ID_PREFIX}{run}-{step}");
    Ok(match last_failure {
        Some(n) => format!("{id}-retry{n}"),
        None => id,
    })
}

impl Store {
    pub(super) fn queue_placement(
        &self,
        run: &str,
        step: &str,
        owner: &str,
        ask: &Ask,
        at: i64,
    ) -> Result<()> {
        let project = hub_project(&self.db, ask.project)?
            .ok_or_else(|| anyhow!("no Project `{}` on the hub", ask.project))?;
        let owner_name = self.member_name(owner)?;
        let on = match ask.on {
            RunOn::Machine(name) => PlaceTarget::Machine(name.clone()),
            RunOn::Label(labels) => PlaceTarget::Label(labels.clone()),
        };
        let queued = Queued {
            placement: Placement {
                on,
                needs: Vec::new(),
                work: MachineWork::StartAgent {
                    creation_source: Some(berth_core::SessionCreationSource::Agent),
                    project,
                    branch: ask
                        .branch
                        .map(str::to_owned)
                        .filter(|b| !b.trim().is_empty()),
                    base: ask.base.map(str::to_owned).filter(|b| !b.trim().is_empty()),
                    definition: None,
                    harness: ask.harness.map(str::to_owned),
                    model: ask.model.map(str::to_owned),
                    effort: ask.effort.map(str::to_owned),
                    profile: ask.profile.map(str::to_owned),
                    prompt: ask.prompt.to_owned(),
                    isolation: ask.isolation,
                    unattended: false,
                    requester: Requester {
                        member: owner.to_owned(),
                        name: owner_name,
                    },
                    channel: ask
                        .role
                        .as_ref()
                        .and_then(|run| run.task.clone())
                        .filter(|task| !task.trim().is_empty()),
                    role: ask.role.clone(),
                    semaphores: ask.semaphores.to_vec(),
                    reaches: ask.reaches.to_vec(),
                },
            },
            own_only: ask.own_only,
            fallback: ask.fallback.cloned(),
        };
        let id = placement_id(&self.db, run, step)?;
        self.insert_queued(&id, owner, run, step, &queued, at)
    }

    fn insert_queued(
        &self,
        id: &str,
        owner: &str,
        run: &str,
        step: &str,
        queued: &Queued,
        at: i64,
    ) -> Result<()> {
        let payload = serde_json::to_string(queued)?;
        self.db.execute(
            "INSERT OR IGNORE INTO machine_work
               (id, machine, requester, run, step, payload, status, created_at, updated_at, ask)
             VALUES (?1, '', ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?5)",
            params![id, owner, run, step, payload, UNPLACED, at],
        )?;
        Ok(())
    }

    fn retry_placement(&self, work: &str, fed: &RunStep) -> Result<bool> {
        let row: Option<(String, Option<String>)> = self
            .db
            .query_row(
                "SELECT requester, ask FROM machine_work WHERE id = ?1",
                [work],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((owner, Some(ask))) = row else {
            return Ok(false);
        };
        let mut queued: Queued = serde_json::from_str(&ask)?;
        if let MachineWork::StartAgent {
            role: Some(role),
            harness,
            model,
            effort,
            profile,
            ..
        } = &mut queued.placement.work
        {
            role.resume = None;
            if let Some(target) = queued.fallback.take() {
                *harness = Some(target.harness);
                *model = target.model;
                *effort = target.effort;
                *profile = target.profile;
            }
        }
        let attempt = super::role::attempts(&self.db, &fed.run, &fed.step)? + 1;
        let id = format!("{}-{attempt}", placement_id(&self.db, &fed.run, &fed.step)?);
        self.insert_queued(&id, &owner, &fed.run, &fed.step, &queued, now_ms())?;
        Ok(true)
    }

    pub(crate) fn place_waiting(&mut self, seen: &MachinesSeen, out: &mut Out) -> Result<()> {
        let waiting = self.rows(
            "SELECT id, requester, run, step, payload FROM machine_work
             WHERE status = ?1 ORDER BY created_at, id",
            params![UNPLACED],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            },
        )?;
        for (id, owner, run, step, payload) in waiting {
            let error = match self.place_one(&id, &owner, &payload, seen) {
                Ok(()) => continue,
                Err(Refusal::Busy(why)) => {
                    self.db.execute(
                        "UPDATE machine_work SET result = ?2 WHERE id = ?1",
                        params![id, json!({ WAITING: why }).to_string()],
                    )?;
                    continue;
                }
                Err(refusal) => refusal_text(refusal),
            };
            self.db.execute(
                "UPDATE machine_work SET status = ?2, result = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, FAILED, json!({ "error": error }).to_string(), now_ms()],
            )?;
            self.atomic(out, |store, out| {
                store.feed_input(&run, InputKind::StepFailed { step, error }, out)
            })?;
        }
        Ok(())
    }

    fn place_one(
        &mut self,
        id: &str,
        owner: &str,
        payload: &str,
        seen: &MachinesSeen,
    ) -> std::result::Result<(), Refusal> {
        let member = member_of(&self.db, owner)?.ok_or_else(|| {
            Refusal::Conflict("the publisher is no longer a member of the hub".to_owned())
        })?;
        let queued: Queued =
            serde_json::from_str(payload).map_err(|e| Refusal::Internal(e.into()))?;
        self.place_as(&member, queued.placement, seen, Some(id), queued.own_only)
            .map(drop)
    }

    pub(crate) fn feed_placed(&self, fed: &RunStep, done: &WorkDone, out: &mut Out) -> Result<()> {
        self.atomic(out, |store, out| store.feed_placed_in(fed, done, out))
    }

    /// Apply to the same transaction that writes the machine's receipt.
    pub(crate) fn feed_placed_in(
        &self,
        fed: &RunStep,
        done: &WorkDone,
        out: &mut Out,
    ) -> Result<()> {
        if let Some(role) = super::role::role_of(&self.db, &done.id)? {
            let kind = match super::role::settle(&self.db, fed, done, &role)? {
                super::role::Settled::Retry(error) => {
                    tracing::info!(run = %fed.run, step = %fed.step, error = %error, "rules: retrying a role run");
                    if self.retry_placement(&done.id, fed)? {
                        return Ok(());
                    }
                    InputKind::StepFailed {
                        step: fed.step.clone(),
                        error,
                    }
                }
                super::role::Settled::Feed(kind) => kind,
            };
            return self.feed_input(&fed.run, kind, out);
        }
        let kind = match &done.error {
            Some(error) => InputKind::StepFailed {
                step: fed.step.clone(),
                error: error.clone(),
            },
            None if done
                .report
                .as_ref()
                .is_some_and(|r| r.get("outcome").is_some()) =>
            {
                InputKind::StepDone {
                    step: fed.step.clone(),
                    output: done.report.clone().unwrap_or_default(),
                }
            }
            None => InputKind::StepDone {
                step: fed.step.clone(),
                output: json!({
                    "agent": done.agent,
                    "machine": fed.machine_name,
                    "channel": done.channel,
                }),
            },
        };
        self.feed_input(&fed.run, kind, out)
    }
}
