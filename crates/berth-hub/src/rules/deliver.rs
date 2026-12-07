use anyhow::{anyhow, Result};
use berth_core::rules::Via;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use crate::machine_work::{MachineWork, Requester};
use crate::store::{now_ms, Store};

const PERSONAL: &str = "a personal project";
const HELD: &str = "held";

pub(super) struct Delivery<'a> {
    pub(super) run: &'a str,
    pub(super) step: &'a str,
    pub(super) owner: &'a str,
    pub(super) personal: bool,
    pub(super) agent: Option<&'a str>,
    pub(super) machine: Option<&'a str>,
    pub(super) branch: Option<&'a str>,
    pub(super) to: &'a str,
    pub(super) via: Via,
    pub(super) title: Option<&'a str>,
    pub(super) body: Option<&'a str>,
    pub(super) failed: &'a [String],
}

impl Store {
    pub(super) fn queue_delivery(&self, d: Delivery) -> Result<Option<Value>> {
        let mut failed: Vec<String> = Vec::new();
        if !d.personal && d.via != Via::Discard {
            failed.push(PERSONAL.to_owned());
        }
        failed.extend(d.failed.iter().cloned());
        if !failed.is_empty() {
            return Ok(Some(json!({ "outcome": HELD, "failed": failed })));
        }
        let (Some(agent), Some(machine)) = (d.agent, d.machine) else {
            return Err(anyhow!(
                "the `from` step names no Agent and Machine: it must be a run_agent step that ran"
            ));
        };
        let machine_id: String = self
            .db
            .query_row(
                "SELECT id FROM machines WHERE name = ?1 AND member = ?2",
                params![machine, d.owner],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| anyhow!("the Machine `{machine}` is not one of the publisher's"))?;
        let work = MachineWork::Deliver {
            agent: agent.to_owned(),
            branch: d.branch.map(str::to_owned),
            to: d.to.to_owned(),
            via: d.via,
            title: d.title.map(str::to_owned),
            body: d.body.map(str::to_owned),
            requester: Requester {
                member: d.owner.to_owned(),
                name: self.member_name(d.owner)?,
            },
        };
        let now = now_ms();
        self.db.execute(
            "INSERT OR IGNORE INTO machine_work
               (id, machine, requester, run, step, payload, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?7)",
            params![
                format!("mw-{}-{}", d.run, d.step),
                machine_id,
                d.owner,
                d.run,
                d.step,
                serde_json::to_string(&work)?,
                now
            ],
        )?;
        Ok(None)
    }
}
