use anyhow::Result;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use berth_core::rules::{FollowRoles, Rule, Step};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::rights::{authorize, Need, Refusal};
use crate::server::{Reply, Shared};
use crate::work_items;

pub(crate) const ROLE_STARTED: &str = "role_started";
pub(crate) const ROLE_ENDED: &str = "role_ended";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RolePhase {
    Started,
    Ended,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleSignal {
    pub work: String,
    pub role: String,
    pub phase: RolePhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Value>,
}

#[derive(Deserialize)]
pub(crate) struct Observation {
    #[serde(flatten)]
    signal: RoleSignal,
    subagent: Option<String>,
}

struct Followed {
    run: String,
    work_item: String,
    machine: String,
    follow: FollowRoles,
}

struct Previous {
    n: i64,
    ended: bool,
    status: Option<String>,
    stage_state: Option<String>,
    superseded: bool,
    left_stage: bool,
}

fn previous(
    db: &Connection,
    followed: &Followed,
    signal: &RoleSignal,
    subagent: Option<&str>,
) -> Result<Option<Previous>> {
    Ok(db
        .query_row(
            "SELECT n, kind, json_extract(detail,'$.status'),
                json_extract(detail,'$.stage_state'),
                CASE WHEN ?4 IS NULL THEN EXISTS(
                    SELECT 1 FROM work_item_log next WHERE next.key = l.key AND next.n > l.n
                      AND next.kind IN ('role_started','role_ended'))
                ELSE 0 END,
                COALESCE(json_extract(detail,'$.left_stage'), 0) OR EXISTS(
                    SELECT 1 FROM work_item_log m WHERE m.key = l.key AND m.n > l.n
                      AND m.kind IN ('created','moved') AND (l.kind = 'role_ended'
                          OR m.to_state IS NOT json_extract(l.detail,'$.stage_state')))
         FROM work_item_log l WHERE key = ?1 AND run = ?2 AND kind IN ('role_started','role_ended')
           AND json_extract(detail,'$.work') = ?3 AND json_extract(detail,'$.subagent') IS ?4
           AND json_extract(detail,'$.role') = ?5 ORDER BY n DESC LIMIT 1",
            params![
                followed.work_item,
                followed.run,
                signal.work,
                subagent,
                signal.role
            ],
            |r| {
                Ok(Previous {
                    n: r.get(0)?,
                    ended: r.get::<_, String>(1)? == ROLE_ENDED,
                    status: r.get(2)?,
                    stage_state: r.get(3)?,
                    superseded: r.get(4)?,
                    left_stage: r.get(5)?,
                })
            },
        )
        .optional()?)
}

fn followed(db: &Connection, member: &str, work: &str) -> Result<Option<Followed>> {
    let row = db
        .query_row(
            "SELECT r.id, r.work_item, v.ast, m.name, w.step
             FROM machine_work w
             JOIN machines m ON m.id = w.machine
             JOIN rule_runs r ON r.id = w.run
             JOIN rule_versions v ON v.rule = r.rule AND v.version = r.version
             WHERE w.id = ?1 AND m.member = ?2 AND r.work_item IS NOT NULL
               AND w.status IN ('pending', 'done') AND json_extract(w.payload, '$.kind') = 'start_agent'",
            params![work, member],
            |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?, r.get(3)?, r.get::<_, String>(4)?)),
        )
        .optional()?;
    let Some((run, work_item, ast, machine, step)) = row else {
        return Ok(None);
    };
    let rule = serde_json::from_str::<Rule>(&ast)?;
    let Some(Step::RunAgent(placed)) = step
        .parse::<usize>()
        .ok()
        .and_then(|i| rule.reaction.steps.get(i))
    else {
        return Ok(None);
    };
    Ok(placed
        .follow_roles
        .as_deref()
        .cloned()
        .map(|follow| Followed {
            run,
            work_item,
            machine,
            follow,
        }))
}

fn apply(db: &Connection, followed: &Followed, event: &Observation) -> Result<Option<String>> {
    let signal = &event.signal;
    let Followed {
        run,
        work_item,
        machine,
        follow,
    } = followed;
    let Some(current) = work_items::state(db, work_item)? else {
        return Ok(None);
    };
    let subagent = event
        .subagent
        .as_deref()
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    let kind = match signal.phase {
        RolePhase::Started => ROLE_STARTED,
        RolePhase::Ended => ROLE_ENDED,
    };
    let status = signal
        .report
        .as_ref()
        .and_then(crate::factory::report_status);
    let previous = previous(db, followed, signal, subagent)?;
    let replaces = match (&previous, signal.phase) {
        (Some(_), RolePhase::Started) if subagent.is_some() => return Ok(None),
        (Some(last), RolePhase::Ended) if last.ended => {
            if last.status.is_none() && status.is_some() {
                Some(last.n)
            } else if subagent.is_some()
                || (!last.superseded && (status.is_none() || last.status.as_deref() == status))
            {
                return Ok(None);
            } else {
                None
            }
        }
        _ => None,
    };
    let origin = previous
        .as_ref()
        .filter(|last| signal.phase == RolePhase::Ended && (!last.ended || replaces.is_some()));
    let stage_state = match origin {
        Some(last) => last.stage_state.as_deref(),
        None => follow
            .states
            .contains(&current)
            .then(|| follow.started(&signal.role, &current).unwrap_or(&current)),
    };
    let left_stage = origin.is_some_and(|last| {
        last.left_stage || (!last.ended && stage_state != Some(current.as_str()))
    });
    let outcome = match (&signal.phase, &signal.report, status) {
        (RolePhase::Started, ..) => "started",
        (_, None, _) => "missing",
        (_, _, None) => "invalid",
        _ => "reported",
    };
    work_items::note(
        db,
        work_item,
        kind,
        Some(run),
        json!({ "role": signal.role, "status": status, "work": signal.work, "machine": machine,
            "subagent": subagent, "stage_state": stage_state, "outcome": outcome,
            "replaces": replaces, "left_stage": left_stage }),
    )?;
    if left_stage || (signal.phase == RolePhase::Ended && status.is_none()) {
        return Ok(None);
    }
    let to = match (signal.phase, &signal.report) {
        (RolePhase::Started, _) => follow.started(&signal.role, &current).map(|to| (to, None)),
        (RolePhase::Ended, Some(report)) => follow.reported(&signal.role, &current, report),
        (RolePhase::Ended, None) => None,
    };
    let Some((to, rounds)) = to else {
        return Ok(None);
    };
    if let Some(limit) = rounds {
        let moves: u32 = db.query_row(
            "SELECT COUNT(*) FROM work_item_log
             WHERE key = ?1 AND kind = ?2 AND from_state = ?3 AND to_state = ?4",
            params![work_item, work_items::MOVED, current, to],
            |row| row.get(0),
        )?;
        if moves >= limit {
            return Ok(None);
        }
    }
    work_items::transition(db, work_item, &current, to, run)?.map_err(anyhow::Error::msg)?;
    Ok(Some(to.to_owned()))
}

pub(crate) async fn signal(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(event): Json<Observation>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let Some(followed) =
        followed(&store.db, &member.id, &event.signal.work).map_err(Refusal::Internal)?
    else {
        return Ok(Json(json!({ "followed": false })));
    };
    if !followed
        .follow
        .roles
        .iter()
        .any(|r| r.role == event.signal.role)
    {
        return Ok(Json(json!({ "followed": false })));
    }
    let tx = store
        .db
        .unchecked_transaction()
        .map_err(|e| Refusal::Internal(e.into()))?;
    let moved = apply(&tx, &followed, &event).map_err(Refusal::Internal)?;
    tx.commit().map_err(|e| Refusal::Internal(e.into()))?;
    Ok(Json(json!({ "followed": true, "moved": moved })))
}
