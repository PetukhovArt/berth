use anyhow::Result;
use berth_core::rules::decide::InputKind;
use berth_core::rules::RunOn;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::machine_work::{MachineWork, RoleRun, RunStep, WorkDone};
use crate::work_items;

pub(crate) const MAX_ATTEMPTS: i64 = 3;
const NO_REPORT: &str =
    "the Machine reported the Agent started, not its role report: update berth on that Machine";

pub(crate) struct Planned {
    pub(crate) role: RoleRun,
    pub(crate) prompt: String,
    pub(crate) on: Option<RunOn>,
}

pub(crate) fn plan(
    db: &Connection,
    task: Option<&str>,
    role: &str,
    stage: Option<&str>,
    prompt: &str,
) -> Result<Planned> {
    let earlier = match (task, stage) {
        (Some(key), Some(stage)) => work_items::session_of(db, key, stage)?,
        _ => None,
    };
    let machine = match (&earlier, task) {
        (Some((_, machine)), _) => Some(machine.clone()),
        (None, Some(key)) => work_items::first_machine(db, key)?,
        (None, None) => None,
    };
    let decisions = match task {
        Some(key) => work_items::decisions(db, key, stage)?,
        None => Vec::new(),
    };
    let prompt = if decisions.is_empty() {
        prompt.to_owned()
    } else {
        let task = task.unwrap_or_default();
        let lines: Vec<String> = decisions.iter().map(|d| format!("- {d}")).collect();
        format!(
            "Decisions recorded for {task} so far:\n{}\n\n{prompt}",
            lines.join("\n")
        )
    };
    Ok(Planned {
        role: RoleRun {
            role: role.to_owned(),
            stage: stage.map(str::to_owned),
            task: task.map(str::to_owned),
            resume: earlier.map(|(agent, _)| agent),
        },
        prompt: work_items::redact_hidden(&prompt, stage),
        on: machine.map(RunOn::Machine),
    })
}

pub(crate) fn role_of(db: &Connection, work: &str) -> Result<Option<RoleRun>> {
    let payload: Option<String> = db
        .query_row(
            "SELECT payload FROM machine_work WHERE id = ?1",
            [work],
            |r| r.get(0),
        )
        .optional()?;
    let work: Option<MachineWork> = payload.and_then(|p| serde_json::from_str(&p).ok());
    Ok(match work {
        Some(MachineWork::StartAgent { role, .. }) => role,
        _ => None,
    })
}

pub(crate) fn attempts(db: &Connection, run: &str, step: &str) -> Result<i64> {
    let id = super::place::placement_id(db, run, step)?;
    Ok(db.query_row(
        "SELECT COUNT(*) FROM machine_work WHERE run = ?1 AND step = ?2
           AND (id = ?3 OR id GLOB ?3 || '-[0-9]*')",
        params![run, step, id],
        |r| r.get(0),
    )?)
}

pub(crate) enum Settled {
    Retry(String),
    Feed(InputKind),
}

pub(crate) fn settle(
    db: &Connection,
    fed: &RunStep,
    done: &WorkDone,
    role: &RoleRun,
) -> Result<Settled> {
    let step = fed.step.clone();
    let failure = match (&done.error, &done.report) {
        (Some(error), _) => Some(error.clone()),
        (None, None) => Some(NO_REPORT.to_owned()),
        (None, Some(_)) => None,
    };
    if let Some(error) = failure {
        if let Some(key) = &role.task {
            work_items::note(
                db,
                key,
                work_items::ROLE_FAILED,
                Some(&fed.run),
                json!({
                    "role": role.role, "stage": role.stage, "work": done.id,
                    "agent": done.agent, "machine": fed.machine_name,
                    "outcome": if done.error.is_some() { "failed" } else { "missing" },
                }),
            )?;
        }
        if attempts(db, &fed.run, &fed.step)? < MAX_ATTEMPTS {
            return Ok(Settled::Retry(error));
        }
        let tries = format!("{error} (after {MAX_ATTEMPTS} attempts)");
        return Ok(Settled::Feed(InputKind::StepFailed { step, error: tries }));
    }
    let report = done.report.clone().unwrap_or(Value::Null);
    if let Some(key) = &role.task {
        work_items::reported(db, key, &fed.run, role, &fed.machine_name, &report, done)?;
    }
    Ok(Settled::Feed(InputKind::StepDone {
        step,
        output: json!({
            "agent": done.agent,
            "machine": fed.machine_name,
            "channel": done.channel,
            "status": report["status"],
            "stage": role.stage,
            "text": super::report_text::render(&role.role, &report),
            "report": report,
        }),
    }))
}
