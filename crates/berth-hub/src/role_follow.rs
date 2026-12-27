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

struct Followed {
    run: String,
    work_item: String,
    follow: FollowRoles,
}

fn followed(db: &Connection, member: &str, work: &str) -> Result<Option<Followed>> {
    let row: Option<(String, String, String)> = db
        .query_row(
            "SELECT r.id, r.work_item, v.ast
             FROM machine_work w
             JOIN machines m ON m.id = w.machine
             JOIN rule_runs r ON r.id = w.run
             JOIN rule_versions v ON v.rule = r.rule AND v.version = r.version
             WHERE w.id = ?1 AND m.member = ?2 AND r.work_item IS NOT NULL",
            params![work, member],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((run, work_item, ast)) = row else {
        return Ok(None);
    };
    let rule = serde_json::from_str::<Rule>(&ast)?;
    let follow = rule.reaction.steps.into_iter().find_map(|s| match s {
        Step::RunAgent(run) => run.follow_roles.map(|follow| *follow),
        _ => None,
    });
    Ok(follow.map(|follow| Followed {
        run,
        work_item,
        follow,
    }))
}

fn apply(db: &Connection, followed: &Followed, signal: &RoleSignal) -> Result<Option<String>> {
    let Followed {
        run,
        work_item,
        follow,
    } = followed;
    let kind = match signal.phase {
        RolePhase::Started => ROLE_STARTED,
        RolePhase::Ended => ROLE_ENDED,
    };
    let status = signal.report.as_ref().map(|r| r["status"].clone());
    work_items::note(
        db,
        work_item,
        kind,
        Some(run),
        json!({ "role": signal.role, "status": status }),
    )?;
    let Some(current) = work_items::state(db, work_item)? else {
        return Ok(None);
    };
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
    Json(signal): Json<RoleSignal>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let Some(followed) =
        followed(&store.db, &member.id, &signal.work).map_err(Refusal::Internal)?
    else {
        return Ok(Json(json!({ "followed": false })));
    };
    let moved = apply(&store.db, &followed, &signal).map_err(Refusal::Internal)?;
    Ok(Json(json!({ "followed": true, "moved": moved })))
}
