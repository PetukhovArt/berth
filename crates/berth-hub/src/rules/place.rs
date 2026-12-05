use anyhow::{anyhow, Result};
use axum::http::StatusCode;
use berth_core::machines::Isolation;
use berth_core::rules::decide::InputKind;
use berth_core::rules::RunOn;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::frame::Out;
use crate::machine_work::{
    MachineWork, PlaceTarget, Placement, Requester, RunStep, WorkDone, WorkProject,
};
use crate::machines::MachinesSeen;
use crate::rights::{Member, Refusal};
use crate::store::{now_ms, Store};

const UNPLACED: &str = "unplaced";
const FAILED: &str = "failed";
const PENDING: &str = "pending";
const ID_PREFIX: &str = "mw-";
const RUN_ENDED: &str = "the rule run ended before a Machine started the Agent";

pub(crate) struct Ask<'a> {
    pub(crate) project: &'a str,
    pub(crate) branch: Option<&'a str>,
    pub(crate) prompt: &'a str,
    pub(crate) harness: &'a str,
    pub(crate) model: Option<&'a str>,
    pub(crate) effort: Option<&'a str>,
    pub(crate) on: &'a RunOn,
    pub(crate) isolation: Isolation,
    pub(crate) own_only: bool,
}

#[derive(Serialize, Deserialize)]
struct Queued {
    placement: Placement,
    own_only: bool,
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
                    project,
                    branch: ask
                        .branch
                        .map(str::to_owned)
                        .filter(|b| !b.trim().is_empty()),
                    base: None,
                    definition: None,
                    harness: ask.harness.to_owned(),
                    model: ask.model.map(str::to_owned),
                    effort: ask.effort.map(str::to_owned),
                    prompt: ask.prompt.to_owned(),
                    isolation: ask.isolation,
                    unattended: false,
                    requester: Requester {
                        member: owner.to_owned(),
                        name: owner_name,
                    },
                    channel: None,
                },
            },
            own_only: ask.own_only,
        };
        self.db.execute(
            "INSERT OR IGNORE INTO machine_work
               (id, machine, requester, run, step, payload, status, created_at, updated_at)
             VALUES (?1, '', ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![
                format!("{ID_PREFIX}{run}-{step}"),
                owner,
                run,
                step,
                serde_json::to_string(&queued)?,
                UNPLACED,
                at
            ],
        )?;
        Ok(())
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
            let Err(error) = self.place_one(&id, &owner, &payload, seen) else {
                continue;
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
    ) -> std::result::Result<(), String> {
        let member = member_of(&self.db, owner)
            .map_err(|e| format!("{e:#}"))?
            .ok_or_else(|| "the publisher is no longer a member of the hub".to_owned())?;
        let queued: Queued = serde_json::from_str(payload).map_err(|e| e.to_string())?;
        self.place_as(&member, queued.placement, seen, Some(id), queued.own_only)
            .map(drop)
            .map_err(refusal_text)
    }

    pub(crate) fn feed_placed(&self, fed: &RunStep, done: &WorkDone, out: &mut Out) -> Result<()> {
        let kind = match &done.error {
            Some(error) => InputKind::StepFailed {
                step: fed.step.clone(),
                error: error.clone(),
            },
            None => InputKind::StepDone {
                step: fed.step.clone(),
                output: json!({
                    "agent": done.agent,
                    "machine": fed.machine_name,
                    "channel": done.channel,
                }),
            },
        };
        self.atomic(out, |store, out| store.feed_input(&fed.run, kind, out))
    }
}
