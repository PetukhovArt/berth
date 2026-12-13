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
    let row: Option<(String, String, String, String)> = db
        .query_row(
            "SELECT r.id, r.work_item, r.rule,
                    (SELECT v.version FROM rule_versions v WHERE v.rule = r.rule ORDER BY v.v DESC LIMIT 1)
             FROM machine_work w
             JOIN machines m ON m.id = w.machine
             JOIN rule_runs r ON r.id = w.run
             WHERE w.id = ?1 AND m.member = ?2 AND r.work_item IS NOT NULL",
            params![work, member],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((run, work_item, rule, version)) = row else {
        return Ok(None);
    };
    let ast: Option<String> = db
        .query_row(
            "SELECT ast FROM rule_versions WHERE rule = ?1 AND version = ?2",
            params![rule, version],
            |r| r.get(0),
        )
        .optional()?;
    let Some(rule) = ast.and_then(|ast| serde_json::from_str::<Rule>(&ast).ok()) else {
        return Ok(None);
    };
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
        (RolePhase::Started, _) => follow.started(&signal.role, &current),
        (RolePhase::Ended, Some(report)) => follow.reported(&signal.role, &current, report),
        (RolePhase::Ended, None) => None,
    };
    let Some(to) = to else {
        return Ok(None);
    };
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
