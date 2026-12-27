pub(crate) mod provider;

use crate::admin::{record, AuditAction};
use crate::machine_work::{RunStep, WorkDone};
use crate::rights::{authorize, Member, Need, Permission, Refusal};
use crate::rules::frame::{announce, Out};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, random_token, Store, KIND_MESSAGE};
use crate::stream::{Ended, EndedWhy};
use anyhow::{anyhow, Result};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use berth_core::machines::Isolation;
use provider::{Boot, Sandboxes};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::Duration;
use tokio::task::JoinSet;

pub(crate) const ROLE: &str = "sandbox";
const ROLE_NAME: &str = "Sandbox";
const ROLE_PERMISSIONS: [Permission; 9] = [
    Permission::ChannelsRead,
    Permission::ChannelsPost,
    Permission::ChannelsCreate,
    Permission::ChannelsInvite,
    Permission::AgentsJoin,
    Permission::ContextWrite,
    Permission::StoreRead,
    Permission::ModelsUse,
    Permission::ModelsService,
];
const PROVIDER_LABEL: &str = "sandbox:";
const NO_PROVIDER: &str = "this hub has no sandbox provider: cloud sandboxes need a team hub with a `[[sandbox]]` section in hub.toml";
const PASS: Duration = Duration::from_secs(2);
const LOST_AFTER_MS: i64 = 180_000;
const RETRY_MIN_MS: i64 = 5_000;
const RETRY_MAX_MS: i64 = 300_000;
const ORDERED: &str = "ordered";
const CREATING: &str = "creating";
const BOOTING: &str = "booting";
const DESTROYING: &str = "destroying";
const GONE: &str = "gone";
const FINISHED: &str = "finished";

const SANDBOX_TABLES: &str = "
    CREATE TABLE IF NOT EXISTS sandboxes (
      machine TEXT PRIMARY KEY, provider TEXT NOT NULL, work TEXT NOT NULL, image TEXT NOT NULL,
      handle TEXT, status TEXT NOT NULL, reason TEXT, error TEXT,
      tries INTEGER NOT NULL DEFAULT 0, next_try_at INTEGER NOT NULL DEFAULT 0,
      created_at INTEGER NOT NULL, deadline_at INTEGER NOT NULL, ended_at INTEGER);
    CREATE INDEX IF NOT EXISTS sandboxes_status ON sandboxes (status);";

pub(crate) fn prepare_sandboxes(db: &Connection) -> Result<()> {
    db.execute_batch(SANDBOX_TABLES)?;
    let seeded = db.execute(
        "INSERT OR IGNORE INTO roles (id, name, builtin, created_at) VALUES (?1, ?2, 0, ?3)",
        params![ROLE, ROLE_NAME, now_ms()],
    )?;
    if seeded == 1 {
        for p in ROLE_PERMISSIONS {
            db.execute(
                "INSERT OR IGNORE INTO role_permissions (role, permission) VALUES (?1, ?2)",
                params![ROLE, p.key()],
            )?;
        }
    }
    Ok(())
}

pub(crate) struct Order {
    provider: String,
    machine: String,
    member: String,
    name: String,
    image: String,
    deadline_at: i64,
}

pub(crate) fn order(
    db: &Connection,
    sandboxes: &Sandboxes,
    member: &Member,
    needs: &[String],
    project: &str,
) -> Result<Order, Refusal> {
    if !member.holds(Permission::MachinesSandbox) {
        return Err(Refusal::Missing {
            role: Some(member.role.name.clone()),
            permission: Permission::MachinesSandbox,
        });
    }
    let provider = match needs.iter().find_map(|n| n.strip_prefix(PROVIDER_LABEL)) {
        Some(id) => sandboxes.provider(id).ok_or_else(|| {
            Refusal::NotFound(format!("no sandbox provider `{id}` in this hub's hub.toml"))
        })?,
        None => sandboxes
            .providers
            .first()
            .ok_or_else(|| Refusal::Conflict(NO_PROVIDER.into()))?,
    };
    let live: i64 = db.query_row(
        "SELECT COUNT(*) FROM sandboxes WHERE provider = ?1 AND status <> ?2",
        params![provider.id, GONE],
        |r| r.get(0),
    )?;
    if live >= i64::from(provider.max_live) {
        return Err(Refusal::Conflict(format!(
            "sandbox provider `{}` runs its {} sandboxes already: wait for one to end",
            provider.id, provider.max_live
        )));
    }
    let workspace: Option<String> = db
        .query_row(
            "SELECT workspace FROM projects WHERE id = ?1",
            [project],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let tail = random_token()[..12].to_owned();
    Ok(Order {
        provider: provider.id.clone(),
        machine: format!("mc-{tail}"),
        member: format!("sb-{tail}"),
        name: format!("sandbox-{tail}"),
        image: provider.image_for(workspace.as_deref()),
        deadline_at: now_ms() + i64::from(provider.max_minutes) * 60_000,
    })
}

impl Order {
    pub(crate) fn machine(&self) -> &str {
        &self.machine
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn write(
        &self,
        db: &Connection,
        requester: &Member,
        work: &str,
        channel: Option<&str>,
    ) -> Result<()> {
        let now = now_ms();
        db.execute(
            "INSERT INTO members (id, name, kind, token, status, role, created_at)
             VALUES (?1, ?2, 'sandbox', ?3, 'approved', ?4, ?5)",
            params![self.member, self.name, random_token(), ROLE, now],
        )?;
        db.execute(
            "INSERT INTO machines (id, member, name, labels, provider, registered_at, last_seen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![
                self.machine,
                self.member,
                self.name,
                json!([Isolation::Sandbox.label()]).to_string(),
                self.provider,
                now
            ],
        )?;
        db.execute(
            "INSERT INTO sandboxes (machine, provider, work, image, status, created_at, deadline_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                self.machine,
                self.provider,
                work,
                self.image,
                ORDERED,
                now,
                self.deadline_at
            ],
        )?;
        if let Some(key) = channel.filter(|k| !k.trim().is_empty()) {
            db.execute(
                "INSERT OR IGNORE INTO channels (key, created_at, owner) VALUES (?1, ?2, ?3)",
                params![key, now, self.member],
            )?;
            for member in [self.member.as_str(), requester.id.as_str()] {
                db.execute(
                    "INSERT OR IGNORE INTO channel_members (channel, member) VALUES (?1, ?2)",
                    params![key, member],
                )?;
            }
        }
        record(
            db,
            (requester.id.as_str(), requester.name.as_str()),
            AuditAction::SandboxCreated,
            &self.machine,
            json!({ "provider": self.provider, "work": work }),
        )
    }
}

pub(crate) fn requested_by(db: &Connection, machine: &str, member: &str) -> Result<bool, Refusal> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sandboxes s JOIN machine_work w ON w.id = s.work
           WHERE s.machine = ?1 AND w.requester = ?2)",
        params![machine, member],
        |r| r.get(0),
    )?)
}

pub(crate) fn view_of(db: &Connection, machine: &str) -> Result<Option<Value>> {
    Ok(db
        .query_row(
            "SELECT provider, status, reason, error, deadline_at FROM sandboxes WHERE machine = ?1",
            [machine],
            |r| {
                Ok(json!({
                    "provider": r.get::<_, String>(0)?,
                    "status": r.get::<_, String>(1)?,
                    "reason": r.get::<_, Option<String>>(2)?,
                    "error": r.get::<_, Option<String>>(3)?,
                    "deadline_at": r.get::<_, i64>(4)?,
                }))
            },
        )
        .optional()?)
}

fn gone_line(reason: &str) -> &'static str {
    match reason {
        "time_limit" => "The sandbox was destroyed: its time limit was reached.",
        "boot_timeout" => "The sandbox was destroyed: it did not start in time.",
        "lost" => "The sandbox was destroyed: it stopped answering the hub.",
        "stopped" => "The sandbox was destroyed: someone stopped it.",
        "failed" => "The sandbox was destroyed: its Agent failed.",
        "hub_restarted" => "The sandbox was destroyed: the hub restarted while creating it.",
        _ => "The sandbox was destroyed.",
    }
}

struct Due {
    machine: String,
    provider: String,
    image: String,
    handle: Option<String>,
    token: String,
    deadline_at: i64,
    create: bool,
}

enum Call {
    Created {
        handle: Result<Option<String>>,
        boot_until: i64,
    },
    Destroyed(Result<()>),
}

impl Store {
    fn sandbox_pass(&self) -> Result<Vec<Due>> {
        let now = now_ms();
        let lost_before = now - LOST_AFTER_MS;
        for (reason, cond) in [
            (
                "stopped",
                "machine IN (SELECT id FROM machines WHERE removed_at IS NOT NULL)".to_owned(),
            ),
            ("time_limit", format!("deadline_at < {now}")),
            (
                "boot_timeout",
                format!("status = '{BOOTING}' AND next_try_at < {now}"),
            ),
            (
                "failed",
                format!("status = '{BOOTING}' AND work IN (SELECT id FROM machine_work WHERE status = 'failed')"),
            ),
            (
                "lost",
                format!("status = 'running' AND machine IN (SELECT id FROM machines WHERE last_seen < {lost_before})"),
            ),
        ] {
            self.db.execute(
                &format!(
                    "UPDATE sandboxes SET status = '{DESTROYING}', reason = ?1, next_try_at = 0
                     WHERE status IN ('{BOOTING}', 'running') AND {cond}"
                ),
                [reason],
            )?;
        }
        self.db.execute(
            &format!(
                "UPDATE sandboxes SET status = 'running' WHERE status = '{BOOTING}'
                 AND work IN (SELECT id FROM machine_work WHERE status = 'done')"
            ),
            [],
        )?;
        let mut st = self.db.prepare(
            "SELECT s.machine, s.provider, s.image, s.handle, p.token, s.deadline_at, s.status
             FROM sandboxes s JOIN machines m ON m.id = s.machine JOIN members p ON p.id = m.member
             WHERE s.status = ?1 OR (s.status = ?2 AND s.next_try_at <= ?3)",
        )?;
        let due = st
            .query_map(params![ORDERED, DESTROYING, now], |r| {
                Ok(Due {
                    machine: r.get(0)?,
                    provider: r.get(1)?,
                    image: r.get(2)?,
                    handle: r.get(3)?,
                    token: r.get(4)?,
                    deadline_at: r.get(5)?,
                    create: r.get::<_, String>(6)? == ORDERED,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        self.db.execute(
            "UPDATE sandboxes SET status = ?2 WHERE status = ?1",
            params![ORDERED, CREATING],
        )?;
        Ok(due)
    }

    fn fail_sandbox_work(&self, machine: &str, error: &str, out: &mut Out) -> Result<()> {
        let row: Option<(String, Option<String>, Option<String>)> = self
            .db
            .query_row(
                "SELECT id, run, step FROM machine_work WHERE machine = ?1 AND status = 'pending'",
                [machine],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((id, run, step)) = row else {
            return Ok(());
        };
        self.db.execute(
            "UPDATE machine_work SET status = 'failed', result = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, json!({ "error": error }).to_string(), now_ms()],
        )?;
        if let (Some(run), Some(step)) = (run, step) {
            let fed = RunStep {
                run,
                step,
                machine_name: machine.to_owned(),
            };
            let done = WorkDone {
                id,
                agent: None,
                channel: None,
                error: Some(error.to_owned()),
                report: None,
                spent: None,
                prompts_observed: None,
            };
            self.feed_placed(&fed, &done, out)?;
        }
        Ok(())
    }

    fn finish_sandbox(&self, machine: &str, out: &mut Out) -> Result<Ended> {
        let (member, reason, work, created_at): (String, Option<String>, String, i64) =
            self.db.query_row(
                "SELECT m.member, s.reason, s.work, s.created_at FROM sandboxes s
                 JOIN machines m ON m.id = s.machine WHERE s.machine = ?1",
                [machine],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
        let reason = reason.unwrap_or_default();
        if reason != FINISHED {
            let texts: Option<(String, Option<String>)> = self
                .db
                .query_row(
                    "SELECT payload, result FROM machine_work WHERE id = ?1",
                    [&work],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            // The order carries the Channel; the result only after the sandbox reported.
            let channel = texts.and_then(|(payload, result)| {
                [Some(payload), result]
                    .into_iter()
                    .flatten()
                    .find_map(|text| {
                        serde_json::from_str::<Value>(&text)
                            .ok()
                            .and_then(|v| v["channel"].as_str().map(str::to_owned))
                    })
            });
            if let Some(channel) = channel {
                match self.post(&channel, &member, KIND_MESSAGE, gone_line(&reason), &[]) {
                    Ok(event) => out.push(event),
                    Err(e) => {
                        tracing::warn!(sandbox = %machine, error = %e, "posting why the sandbox is gone failed")
                    }
                }
            }
        }
        self.db.execute(
            "UPDATE members SET status = 'revoked' WHERE id = ?1 OR (owner = ?1 AND kind = 'agent')",
            [&member],
        )?;
        crate::machines::remove_of_revoked_member(&self.db, &member)?;
        let now = now_ms();
        self.db.execute(
            "UPDATE sandboxes SET status = ?2, ended_at = ?3 WHERE machine = ?1",
            params![machine, GONE, now],
        )?;
        record(
            &self.db,
            ("hub", "hub"),
            AuditAction::SandboxDestroyed,
            machine,
            json!({ "reason": reason, "minutes": (now - created_at) / 60_000 }),
        )?;
        Ok(Ended {
            member,
            why: EndedWhy::Revoked,
            session: None,
        })
    }

    fn settle_sandbox_call(
        &self,
        machine: &str,
        call: Call,
        out: &mut Out,
    ) -> Result<Option<Ended>> {
        match call {
            Call::Created {
                handle: Ok(handle),
                boot_until,
            } => {
                self.db.execute(
                    "UPDATE sandboxes SET handle = ?2 WHERE machine = ?1",
                    params![machine, handle],
                )?;
                self.db.execute(
                    "UPDATE sandboxes SET status = ?2, next_try_at = ?3 WHERE machine = ?1 AND status = ?4",
                    params![machine, BOOTING, boot_until, CREATING],
                )?;
            }
            Call::Created { handle: Err(e), .. } => {
                let error = format!("the sandbox could not be created: {e:#}");
                self.db.execute(
                    "UPDATE sandboxes SET status = ?2, reason = 'create_failed', error = ?3, next_try_at = 0
                     WHERE machine = ?1",
                    params![machine, DESTROYING, error],
                )?;
                self.fail_sandbox_work(machine, &error, out)?;
            }
            Call::Destroyed(Ok(())) => return self.finish_sandbox(machine, out).map(Some),
            Call::Destroyed(Err(e)) => {
                let tries: i64 = self.db.query_row(
                    "SELECT tries FROM sandboxes WHERE machine = ?1",
                    [machine],
                    |r| r.get(0),
                )?;
                let wait = (RETRY_MIN_MS << tries.clamp(0, 6)).min(RETRY_MAX_MS);
                self.db.execute(
                    "UPDATE sandboxes SET tries = tries + 1, error = ?2, next_try_at = ?3 WHERE machine = ?1",
                    params![machine, format!("{e:#}"), now_ms() + wait],
                )?;
            }
        }
        Ok(None)
    }
}

fn spawn_call(calls: &mut JoinSet<(String, Call)>, sandboxes: &Sandboxes, due: Due) {
    let provider = sandboxes.provider(&due.provider).cloned();
    let env_dir = sandboxes.env_dir.clone();
    calls.spawn(async move {
        let missing = || anyhow!("no [[sandbox]] `{}` in hub.toml", due.provider);
        let call = match (&provider, due.create) {
            (Some(p), true) => {
                let boot = Boot {
                    machine: &due.machine,
                    token: &due.token,
                    image: &due.image,
                    deadline_ms: due.deadline_at,
                };
                let handle = p.create(&env_dir, &boot).await;
                Call::Created {
                    handle,
                    boot_until: now_ms() + i64::from(p.boot_seconds) * 1000,
                }
            }
            (None, true) => Call::Created {
                handle: Err(missing()),
                boot_until: 0,
            },
            (Some(p), false) => {
                Call::Destroyed(p.destroy(&due.machine, due.handle.as_deref()).await)
            }
            (None, false) => Call::Destroyed(Err(missing())),
        };
        (due.machine, call)
    });
}

pub(crate) async fn keep(s: Shared) {
    let sandboxes = s.store.lock().unwrap().sandboxes.clone();
    sandboxes.sweep_env_files();
    let restarted = s.store.lock().unwrap().db.execute(
        "UPDATE sandboxes SET status = ?2, reason = 'hub_restarted', next_try_at = 0 WHERE status = ?1",
        params![CREATING, DESTROYING],
    );
    if let Err(e) = restarted {
        tracing::warn!(error = %e, "sandboxes: resuming after a restart failed");
    }
    let mut calls: JoinSet<(String, Call)> = JoinSet::new();
    let mut busy: HashSet<String> = HashSet::new();
    loop {
        let mut out = Out::default();
        let mut ended = Vec::new();
        {
            let store = s.store.lock().unwrap();
            while let Some(joined) = calls.try_join_next() {
                let Ok((machine, call)) = joined else {
                    continue;
                };
                busy.remove(&machine);
                match store.settle_sandbox_call(&machine, call, &mut out) {
                    Ok(Some(gone)) => ended.push(gone),
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!(sandbox = %machine, error = %e, "sandboxes: recording a provider call failed")
                    }
                }
            }
            match store.sandbox_pass() {
                Ok(due) => {
                    for due in due {
                        if busy.insert(due.machine.clone()) {
                            spawn_call(&mut calls, &sandboxes, due);
                        }
                    }
                }
                Err(e) => tracing::warn!(error = %e, "sandboxes: a pass failed"),
            }
        }
        for gone in ended {
            s.end(gone);
        }
        announce(&s, out);
        tokio::time::sleep(PASS).await;
    }
}

#[derive(Deserialize)]
pub(crate) struct EndedBody {
    work: String,
    outcome: String,
}

pub(crate) async fn ended(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<EndedBody>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let reason = match b.outcome.as_str() {
        FINISHED | "time_limit" => b.outcome.as_str(),
        _ => "failed",
    };
    let changed = store
        .db
        .execute(
            "UPDATE sandboxes SET status = ?4, reason = ?3, next_try_at = 0
             WHERE work = ?1 AND status IN (?5, 'running')
               AND machine IN (SELECT id FROM machines WHERE member = ?2)",
            params![b.work, member.id, reason, DESTROYING, BOOTING],
        )
        .map_err(Refusal::from)?;
    Ok(Json(json!({ "ok": true, "ending": changed > 0 })))
}
