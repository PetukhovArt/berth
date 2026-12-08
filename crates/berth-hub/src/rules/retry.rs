use anyhow::{anyhow, bail, Result};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use berth_core::rules::decide::RunState;
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::json;

use super::frame::{announce, Out};
use super::LIVE;
use crate::rights::{authorize, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, Store};
use crate::work_items;

const FAILED: &str = "failed";
const STAGE_EVENTS: [&str; 2] = ["work_item.entered", "work_item.answered"];

#[derive(Deserialize)]
pub(crate) struct Retry {
    key: String,
}

impl Store {
    fn retry(&self, owner: &str, key: &str, out: &mut Out) -> Result<String> {
        let live: Option<String> = self
            .db
            .query_row(
                "SELECT id FROM rule_runs WHERE work_item = ?1 AND status = ?2",
                params![key, LIVE],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(run) = live {
            bail!("run {run} of `{key}` is still live");
        }
        let last: Option<(String, String, String, String)> = self
            .db
            .query_row(
                "SELECT id, owner, status, state FROM rule_runs WHERE work_item = ?1
                 ORDER BY created_at DESC, rowid DESC LIMIT 1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((run, run_owner, status, state)) = last else {
            bail!("no run of `{key}`");
        };
        if run_owner != owner {
            bail!("the last run of `{key}` is not yours");
        }
        if status != FAILED {
            bail!("the last run of `{key}` ended {status}, not failed");
        }
        let state: RunState = serde_json::from_str(&state)?;
        let mut event = state
            .event
            .filter(|e| STAGE_EVENTS.contains(&e.kind.as_str()))
            .ok_or_else(|| {
                anyhow!("the failed run of `{key}` is not a stage; send its Event again")
            })?;
        let now = work_items::state(&self.db, key)?;
        if event.kind == STAGE_EVENTS[0] && now.as_deref() != event.payload["to"].as_str() {
            bail!(
                "`{key}` moved on to {} since run {run} failed",
                now.unwrap_or_default()
            );
        }
        let at = now_ms();
        event.id = format!("{}#retry@{at}", event.id);
        event.at_ms = at;
        if self.inbound(owner, event, None, out)? == 0 {
            bail!("no rule took the retried Event of `{key}`");
        }
        Ok(run)
    }
}

pub(crate) async fn retry(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(Retry { key }): Json<Retry>,
) -> Reply {
    let mut out = Out::default();
    let mut retried = String::new();
    {
        let store = s.store.lock().unwrap();
        let m = authorize(&store, &headers, Permission::RulesWrite)?.into_member()?;
        store
            .atomic(&mut out, |store, out| {
                retried = store.retry(&m.id, &key, out)?;
                Ok(())
            })
            .map_err(|e| Refusal::Conflict(e.to_string()))?;
    }
    announce(&s, out);
    Ok(Json(json!({ "key": key, "retried": retried })))
}
