use anyhow::{anyhow, bail, Result};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use berth_core::rules::decide::{Awaiting, Input, InputKind, Pending, RunState};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::json;

use super::frame::{announce, Out};
use super::run::Feed;
use super::LIVE;
use crate::factory::FactoryActor;
use crate::rights::{authorize, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, Store};
use crate::work_items;

const FAILED: &str = "failed";
const STAGE_EVENTS: [&str; 2] = ["work_item.entered", "work_item.answered"];

#[derive(Deserialize)]
pub(crate) struct Retry {
    key: String,
    #[serde(default)]
    by: FactoryActor,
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
        let now = work_items::state(&self.db, key)?;
        let moved_to: Option<String> = self
            .db
            .query_row(
                "SELECT to_state FROM work_item_log WHERE key = ?1 AND kind = ?2 AND run = ?3
                 ORDER BY n DESC LIMIT 1",
                params![key, work_items::MOVED, run],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(to) = moved_to {
            if now.as_deref() != Some(to.as_str()) {
                bail!(
                    "`{key}` moved on to {} since run {run} failed",
                    now.unwrap_or_default()
                );
            }
            self.resume(&run, state, out)?;
            return Ok(run);
        }
        let mut event = state
            .event
            .filter(|e| STAGE_EVENTS.contains(&e.kind.as_str()))
            .ok_or_else(|| {
                anyhow!("the failed run of `{key}` is not a stage; send its Event again")
            })?;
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

    fn resume(&self, run: &str, mut state: RunState, out: &mut Out) -> Result<()> {
        let last: String = self.db.query_row(
            "SELECT input FROM rule_steps WHERE run = ?1 ORDER BY n DESC LIMIT 1",
            [run],
            |r| r.get(0),
        )?;
        let receipt = serde_json::from_str::<Input>(&last)
            .ok()
            .map(|input| input.kind);
        let invalid = || anyhow!("run {run} did not end on a failed step; send its Event again");
        let (step, failed) = match receipt {
            Some(InputKind::StepDone { step, .. }) => (step, false),
            Some(InputKind::StepFailed { step, .. }) => (step, true),
            _ => return Err(invalid()),
        };
        let step = match step.split_once(".reviewer.") {
            Some((parent, _)) => parent.to_owned(),
            None if failed => step,
            None => return Err(invalid()),
        };
        state.finished = None;
        state.pending = Some(Pending {
            step,
            awaiting: Awaiting::Result,
            due_at_ms: None,
            reviews: Default::default(),
        });
        self.db.execute(
            "UPDATE rule_runs SET status = ?2, reason = NULL, state = ?3, updated_at = ?4
             WHERE id = ?1",
            params![run, LIVE, serde_json::to_string(&state)?, now_ms()],
        )?;
        self.feed(run, Feed::Restart(now_ms()), out)
    }
}

pub(crate) async fn retry(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(Retry { key, by }): Json<Retry>,
) -> Reply {
    let mut out = Out::default();
    let mut retried = String::new();
    {
        let store = s.store.lock().unwrap();
        let m = authorize(&store, &headers, Permission::RulesWrite)?.into_member()?;
        store
            .atomic(&mut out, |store, out| {
                retried = store.retry(&m.id, &key, out)?;
                let kind = crate::factory::FactoryActionKind::Retry;
                crate::factory::note_request(&store.db, &m.id, &key, kind, by)?;
                Ok(())
            })
            .map_err(|e| Refusal::Conflict(e.to_string()))?;
    }
    announce(&s, out);
    Ok(Json(json!({ "key": key, "retried": retried })))
}
