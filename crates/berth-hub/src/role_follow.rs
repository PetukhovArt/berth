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
    started: Option<i64>,
    subagent: Option<String>,
    ended: bool,
    status: Option<String>,
    stage_state: Option<String>,
    superseded: bool,
    left_stage: bool,
}

enum Attempt {
    New,
    Linked(Previous),
    Ambiguous,
    Duplicate,
}

fn attempt(
    db: &Connection,
    followed: &Followed,
    signal: &RoleSignal,
    subagent: Option<&str>,
    status: Option<&str>,
) -> Result<Attempt> {
    let scope = params![
        followed.work_item,
        followed.run,
        signal.work,
        signal.role,
        subagent
    ];
    if subagent.is_some() {
        let exact = db.query_row(
            "SELECT n FROM work_item_log WHERE key = ?1 AND run = ?2
               AND kind IN ('role_started','role_ended')
               AND json_extract(detail,'$.work') = ?3 AND json_extract(detail,'$.role') = ?4
               AND COALESCE(json_extract(detail,'$.subagent'),json_extract(detail,'$.linked_subagent')) = ?5
             ORDER BY n DESC LIMIT 1",
            scope, |row| row.get(0),
        ).optional()?;
        if let Some(n) = exact {
            let last = previous(db, &followed.work_item, n)?;
            return Ok(
                if signal.phase == RolePhase::Started
                    || (last.ended && (last.status.is_some() || status.is_none()))
                {
                    Attempt::Duplicate
                } else {
                    Attempt::Linked(last)
                },
            );
        }
    }
    if signal.phase == RolePhase::Started {
        return Ok(Attempt::New);
    }

    let mut candidates = db.prepare(
        "WITH latest AS (
           SELECT MAX(n) AS n,
                  COALESCE(json_extract(detail,'$.subagent'),json_extract(detail,'$.linked_subagent')) AS child
           FROM work_item_log WHERE key = ?1 AND run = ?2 AND kind IN ('role_started','role_ended')
             AND json_extract(detail,'$.work') = ?3 AND json_extract(detail,'$.role') = ?4
             AND json_extract(detail,'$.ambiguous') IS NOT 1
           GROUP BY child
         )
         SELECT a.n, json_extract(l.detail,'$.status') IS NULL AS pending
         FROM latest a JOIN work_item_log l ON l.key = ?1 AND l.n = a.n
         WHERE (?5 IS NULL OR a.child IS NULL)
           AND (a.child IS NOT NULL OR NOT EXISTS (
             SELECT 1 FROM work_item_log e WHERE e.key = ?1 AND e.n > a.n AND e.kind = 'role_ended'
               AND COALESCE(json_extract(e.detail,'$.replaces'),json_extract(e.detail,'$.started')) = a.n))
         ORDER BY pending DESC, a.n DESC LIMIT 2",
    )?;
    let mut rows = candidates.query(scope)?;
    let Some(first) = rows.next()? else {
        return Ok(Attempt::New);
    };
    let n = first.get(0)?;
    let pending = first.get::<_, bool>(1)?;
    if pending && rows.next()?.map(|r| r.get(1)).transpose()?.unwrap_or(false) {
        return Ok(Attempt::Ambiguous);
    }
    let last = previous(db, &followed.work_item, n)?;
    if !last.ended || (pending && status.is_some()) {
        return Ok(Attempt::Linked(last));
    }
    if (pending || subagent.is_none())
        && !last.superseded
        && (status.is_none() || last.status.as_deref() == status)
    {
        return Ok(Attempt::Duplicate);
    }
    Ok(Attempt::New)
}

fn previous(db: &Connection, key: &str, n: i64) -> Result<Previous> {
    Ok(db.query_row(
        "SELECT kind, json_extract(detail,'$.status'), json_extract(detail,'$.stage_state'),
                COALESCE(json_extract(detail,'$.subagent'),json_extract(detail,'$.linked_subagent')),
                json_extract(detail,'$.started'),
                EXISTS(SELECT 1 FROM work_item_log next WHERE next.key = l.key AND next.n > l.n
                      AND next.kind IN ('role_started','role_ended')),
                COALESCE(json_extract(detail,'$.left_stage'), 0) OR EXISTS(
                    SELECT 1 FROM work_item_log m WHERE m.key = l.key AND m.n > l.n
                      AND m.kind IN ('created','moved') AND (l.kind = 'role_ended'
                          OR m.to_state IS NOT json_extract(l.detail,'$.stage_state')))
         FROM work_item_log l WHERE key = ?1 AND n = ?2",
        params![key, n],
        |r| Ok(Previous {
            n,
            ended: r.get::<_, String>(0)? == ROLE_ENDED,
            status: r.get(1)?,
            stage_state: r.get(2)?,
            subagent: r.get(3)?,
            started: r.get(4)?,
            superseded: r.get(5)?,
            left_stage: r.get(6)?,
        }),
    )?)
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
    let attempt = attempt(db, followed, signal, subagent, status)?;
    let (stage_state, left_stage) = match &attempt {
        Attempt::Duplicate => return Ok(None),
        Attempt::Ambiguous => (None, true),
        Attempt::New => (
            follow
                .states
                .contains(&current)
                .then(|| follow.started(&signal.role, &current).unwrap_or(&current)),
            false,
        ),
        Attempt::Linked(last) => (
            last.stage_state.as_deref(),
            last.left_stage || (!last.ended && last.stage_state.as_deref() != Some(&current)),
        ),
    };
    let outcome = match (&signal.phase, &signal.report, status) {
        (RolePhase::Started, ..) => "started",
        (_, None, _) => "missing",
        (_, _, None) => "invalid",
        _ => "reported",
    };
    let mut detail = json!({ "role": signal.role, "status": status, "work": signal.work, "machine": machine,
        "subagent": subagent, "stage_state": stage_state, "outcome": outcome, "left_stage": left_stage });
    match &attempt {
        Attempt::Linked(last) => {
            detail["started"] = json!(if last.ended {
                last.started
            } else {
                Some(last.n)
            });
            if last.ended {
                detail["replaces"] = json!(last.n);
            }
            if subagent.is_none() {
                detail["linked_subagent"] = json!(last.subagent);
            }
        }
        Attempt::Ambiguous => detail["ambiguous"] = json!(true),
        _ => {}
    }
    work_items::note(db, work_item, kind, Some(run), detail)?;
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
