use crate::admin::{record, AuditAction};
use crate::rights::{authorize, Member, Need, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, Store};
use anyhow::Result;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const MACHINE_TABLES: &str = "
    CREATE TABLE IF NOT EXISTS machines (
      id TEXT PRIMARY KEY, member TEXT NOT NULL, name TEXT NOT NULL UNIQUE,
      team INTEGER NOT NULL DEFAULT 0, labels TEXT NOT NULL DEFAULT '[]',
      facts TEXT NOT NULL DEFAULT '{}', accepts TEXT NOT NULL DEFAULT '[]',
      provider TEXT NOT NULL DEFAULT 'registered', registered_at INTEGER NOT NULL,
      last_seen INTEGER NOT NULL, removed_at INTEGER);
    CREATE INDEX IF NOT EXISTS machines_member ON machines (member);";

const ID_PREFIX: &str = "mc-";
const ID_MAX: usize = 64;
const NAME_MAX: usize = 64;
const LABEL_MAX: usize = 64;
const LABELS_MAX: usize = 64;
const FACTS_MAX: usize = 16 * 1024;
const ACCEPT_TEAM: &str = "team";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineRegistration {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub facts: Value,
    #[serde(default)]
    pub accepts: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamStatus {
    Own,
    Offered,
    Team,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineDetail {
    pub labels: Vec<String>,
    pub facts: Value,
    pub accepts: Vec<String>,
    pub team: TeamStatus,
    pub provider: String,
    pub registered_at: i64,
    pub last_seen: i64,
    #[serde(default)]
    pub sandbox: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineView {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub owner_name: String,
    pub live: bool,
    #[serde(default)]
    pub detail: Option<MachineDetail>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probe: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MachineChange {
    SetTeam { machine: String, team: bool },
    Rename { machine: String, name: String },
    Remove { machine: String },
}

pub(crate) struct MachinesSeen {
    ttl: Duration,
    at: HashMap<String, Instant>,
}

impl MachinesSeen {
    pub(crate) fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            at: HashMap::new(),
        }
    }

    pub(crate) fn touch(&mut self, machine: &str) {
        self.at.insert(machine.to_string(), Instant::now());
    }

    pub(crate) fn live(&self, machine: &str) -> bool {
        self.at
            .get(machine)
            .is_some_and(|at| at.elapsed() < self.ttl)
    }
}

pub(crate) fn prepare_machines(db: &Connection) -> Result<()> {
    db.execute_batch(MACHINE_TABLES)?;
    Ok(())
}

pub(crate) fn remove_of_revoked_member(db: &Connection, member: &str) -> Result<usize> {
    crate::machine_work::fail_pending_of_member(db, member)?;
    Ok(db.execute(
        "UPDATE machines SET removed_at = ?2, team = 0 WHERE member = ?1 AND removed_at IS NULL",
        params![member, now_ms()],
    )?)
}

pub(crate) async fn register(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<MachineRegistration>,
) -> Reply {
    let view = {
        let mut store = s.store.lock().unwrap();
        let member = authorize(&store, &headers, Permission::AgentsJoin)?.into_member()?;
        store.register_machine(&member, &b)?;
        let mut seen = s.machines_seen.lock().unwrap();
        seen.touch(&b.id);
        let probe =
            crate::machine_work::endpoints_to_probe(&store.db).map_err(Refusal::Internal)?;
        store
            .machine_views(&member, &seen)
            .map_err(Refusal::Internal)?
            .into_iter()
            .find(|m| m.id == b.id)
            .map(|view| MachineView { probe, ..view })
    };
    Ok(Json(json!(view)))
}

pub(crate) async fn list(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Permission::MachinesRead)?.into_member()?;
    let seen = s.machines_seen.lock().unwrap();
    let views = store
        .machine_views(&member, &seen)
        .map_err(Refusal::Internal)?;
    Ok(Json(json!(views)))
}

pub(crate) async fn change(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(change): Json<MachineChange>,
) -> Reply {
    let mut store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Need::Signed)?.into_member()?;
    store.change_machine(&member, change)?;
    let seen = s.machines_seen.lock().unwrap();
    let views = store
        .machine_views(&member, &seen)
        .map_err(Refusal::Internal)?;
    Ok(Json(json!(views)))
}

fn checked_id(id: &str) -> Result<(), Refusal> {
    let tail = id.strip_prefix(ID_PREFIX).unwrap_or("");
    if tail.is_empty() || id.len() > ID_MAX || !tail.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(Refusal::Invalid(format!(
            "a Machine id is `{ID_PREFIX}` followed by letters and digits, got `{id}`"
        )));
    }
    Ok(())
}

fn checked_name(name: &str) -> Result<String, Refusal> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(Refusal::Invalid(format!(
            "a Machine needs a name of 1 to {NAME_MAX} characters"
        )));
    }
    Ok(name.to_string())
}

pub(crate) fn checked_labels(labels: &[String]) -> Result<Vec<String>, Refusal> {
    let mut out: Vec<String> = Vec::new();
    for label in labels {
        let label = label.trim();
        if label.is_empty()
            || label.chars().count() > LABEL_MAX
            || label.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(Refusal::Invalid(format!(
                "a Machine label is 1 to {LABEL_MAX} characters without spaces, got `{label}`"
            )));
        }
        if !out.iter().any(|l| l == label) {
            out.push(label.to_string());
        }
    }
    if out.len() > LABELS_MAX {
        return Err(Refusal::Invalid(format!(
            "a Machine carries at most {LABELS_MAX} labels"
        )));
    }
    out.sort();
    Ok(out)
}

fn checked_facts(facts: &Value) -> Result<String, Refusal> {
    let text = match facts {
        Value::Null => "{}".to_string(),
        Value::Object(_) => facts.to_string(),
        _ => {
            return Err(Refusal::Invalid(
                "a Machine's facts are a JSON object".into(),
            ))
        }
    };
    if text.len() > FACTS_MAX {
        return Err(Refusal::Invalid(format!(
            "a Machine's facts take at most {FACTS_MAX} bytes"
        )));
    }
    Ok(text)
}

fn claim_name_freeing_removed(db: &Connection, id: &str, name: &str) -> Result<(), Refusal> {
    db.execute(
        "DELETE FROM machines WHERE name = ?1 AND id <> ?2 AND removed_at IS NOT NULL",
        params![name, id],
    )?;
    let taken: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM machines WHERE name = ?1 AND id <> ?2)",
        params![name, id],
        |r| r.get(0),
    )?;
    if taken {
        return Err(Refusal::Conflict(format!(
            "a Machine named `{name}` is on the hub: set another `machine_name`"
        )));
    }
    Ok(())
}

struct Row {
    id: String,
    member: String,
    name: String,
    team: bool,
    accepts: String,
}

fn find_by_id_or_name(db: &Connection, machine: &str) -> Result<Row, Refusal> {
    let by = |column: &str| {
        db.query_row(
            &format!(
                "SELECT id, member, name, team, accepts FROM machines
                 WHERE {column} = ?1 AND removed_at IS NULL"
            ),
            [machine],
            |r| {
                Ok(Row {
                    id: r.get(0)?,
                    member: r.get(1)?,
                    name: r.get(2)?,
                    team: r.get(3)?,
                    accepts: r.get(4)?,
                })
            },
        )
        .optional()
    };
    match by("id")? {
        Some(row) => Ok(row),
        None => by("name")?.ok_or_else(|| Refusal::NotFound(format!("no Machine `{machine}`"))),
    }
}

pub(crate) fn offered(accepts: &[String]) -> bool {
    accepts.iter().any(|a| a == ACCEPT_TEAM)
}

fn team_status(approved: bool, accepts: &[String]) -> TeamStatus {
    match (offered(accepts), approved) {
        (true, true) => TeamStatus::Team,
        (true, false) => TeamStatus::Offered,
        (false, _) => TeamStatus::Own,
    }
}

fn missing_manage(actor: &Member) -> Refusal {
    Refusal::Missing {
        role: Some(actor.role.name.clone()),
        permission: Permission::MachinesManage,
    }
}

fn owner_or_manager(actor: &Member, row: &Row) -> Result<(), Refusal> {
    if row.member == actor.id || actor.holds(Permission::MachinesManage) {
        return Ok(());
    }
    Err(missing_manage(actor))
}

impl Store {
    pub(crate) fn register_machine(
        &mut self,
        member: &Member,
        b: &MachineRegistration,
    ) -> Result<(), Refusal> {
        checked_id(&b.id)?;
        let name = checked_name(&b.name)?;
        let labels = checked_labels(&b.labels)?;
        let labels_text = json!(labels).to_string();
        let facts = checked_facts(&b.facts)?;
        let accepts = json!(b.accepts).to_string();
        let now = now_ms();
        let tx = self.db.transaction()?;
        let existing: Option<(String, Option<i64>)> = tx
            .query_row(
                "SELECT member, removed_at FROM machines WHERE id = ?1",
                [&b.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let newly_registered = match existing {
            Some((owner, removed))
                if owner != member.id
                    && (removed.is_none() || member.role.id == crate::sandbox::ROLE) =>
            {
                return Err(Refusal::Denied(
                    "this Machine id is registered to another member".into(),
                ));
            }
            None if member.role.id == crate::sandbox::ROLE => {
                return Err(Refusal::Denied(
                    "a sandbox registers only the Machine the hub made for it".into(),
                ));
            }
            None => {
                claim_name_freeing_removed(&tx, &b.id, &name)?;
                tx.execute(
                    "INSERT INTO machines (id, member, name, team, labels, facts, accepts,
                       registered_at, last_seen)
                     VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, ?7, ?7)",
                    params![b.id, member.id, name, labels_text, facts, accepts, now],
                )?;
                true
            }
            Some((_, Some(_))) => {
                claim_name_freeing_removed(&tx, &b.id, &name)?;
                tx.execute(
                    "UPDATE machines SET member = ?7, name = ?2, team = 0, labels = ?3, facts = ?4,
                       accepts = ?5, registered_at = ?6, last_seen = ?6, removed_at = NULL
                     WHERE id = ?1",
                    params![b.id, name, labels_text, facts, accepts, now, member.id],
                )?;
                true
            }
            Some((_, None)) => {
                tx.execute(
                    "UPDATE machines SET labels = ?2, facts = ?3, accepts = ?4, last_seen = ?5,
                       team = CASE WHEN ?6 THEN team ELSE 0 END
                     WHERE id = ?1",
                    params![b.id, labels_text, facts, accepts, now, offered(&b.accepts)],
                )?;
                false
            }
        };
        if newly_registered {
            record(
                &tx,
                (member.id.as_str(), member.name.as_str()),
                AuditAction::MachineRegistered,
                &b.id,
                json!({ "name": name, "labels": labels }),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn change_machine(
        &mut self,
        actor: &Member,
        change: MachineChange,
    ) -> Result<(), Refusal> {
        let tx = self.db.transaction()?;
        let who = (actor.id.as_str(), actor.name.as_str());
        match change {
            MachineChange::SetTeam { machine, team } => {
                let row = find_by_id_or_name(&tx, &machine)?;
                if team {
                    if !actor.holds(Permission::MachinesManage) {
                        return Err(missing_manage(actor));
                    }
                    let accepts: Vec<String> = serde_json::from_str(&row.accepts)
                        .map_err(|e| Refusal::Internal(e.into()))?;
                    if !offered(&accepts) {
                        return Err(Refusal::Conflict(format!(
                            "the owner of `{}` has not offered it to the team: they add `team` to `machine_accept`",
                            row.name
                        )));
                    }
                } else {
                    owner_or_manager(actor, &row)?;
                }
                if row.team == team {
                    return Ok(());
                }
                tx.execute(
                    "UPDATE machines SET team = ?2 WHERE id = ?1",
                    params![row.id, team],
                )?;
                record(
                    &tx,
                    who,
                    AuditAction::MachineChanged,
                    &row.id,
                    json!({ "before": { "team": row.team }, "after": { "team": team } }),
                )?;
            }
            MachineChange::Rename { machine, name } => {
                let row = find_by_id_or_name(&tx, &machine)?;
                owner_or_manager(actor, &row)?;
                let name = checked_name(&name)?;
                if row.name == name {
                    return Ok(());
                }
                claim_name_freeing_removed(&tx, &row.id, &name)?;
                tx.execute(
                    "UPDATE machines SET name = ?2 WHERE id = ?1",
                    params![row.id, name],
                )?;
                record(
                    &tx,
                    who,
                    AuditAction::MachineChanged,
                    &row.id,
                    json!({ "before": { "name": row.name }, "after": { "name": name } }),
                )?;
            }
            MachineChange::Remove { machine } => {
                let row = find_by_id_or_name(&tx, &machine)?;
                if !crate::sandbox::requested_by(&tx, &row.id, &actor.id)? {
                    owner_or_manager(actor, &row)?;
                }
                tx.execute(
                    "UPDATE machines SET removed_at = ?2, team = 0 WHERE id = ?1",
                    params![row.id, now_ms()],
                )?;
                crate::machine_work::fail_pending_of_machine(&tx, &row.id)?;
                record(
                    &tx,
                    who,
                    AuditAction::MachineRemoved,
                    &row.id,
                    json!({ "name": row.name, "owner": row.member }),
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn machine_views(
        &self,
        viewer: &Member,
        seen: &MachinesSeen,
    ) -> Result<Vec<MachineView>> {
        let sees_every_machine = viewer.holds(Permission::MachinesManage);
        let mut st = self.db.prepare(
            "SELECT m.id, m.name, m.member, COALESCE(p.name, ''), m.team, m.labels, m.facts,
                    m.accepts, m.provider, m.registered_at, m.last_seen
             FROM machines m LEFT JOIN members p ON p.id = m.member
             WHERE m.removed_at IS NULL ORDER BY m.name",
        )?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    (
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ),
                    (
                        r.get::<_, bool>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                    ),
                    (
                        r.get::<_, String>(8)?,
                        r.get::<_, i64>(9)?,
                        r.get::<_, i64>(10)?,
                    ),
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut views = Vec::new();
        for (
            (id, name, owner, owner_name),
            (approved, labels, facts, accepts),
            (provider, registered_at, last_seen),
        ) in rows
        {
            let accepts: Vec<String> = serde_json::from_str(&accepts)?;
            let team = team_status(approved, &accepts);
            let full = sees_every_machine || owner == viewer.id || team == TeamStatus::Team;
            let detail = if full {
                Some(MachineDetail {
                    sandbox: crate::sandbox::view_of(&self.db, &id)?,
                    labels: serde_json::from_str(&labels)?,
                    facts: serde_json::from_str(&facts)?,
                    accepts,
                    team,
                    provider,
                    registered_at,
                    last_seen,
                })
            } else {
                None
            };
            views.push(MachineView {
                live: seen.live(&id),
                id,
                name,
                owner,
                owner_name,
                detail,
                probe: Vec::new(),
            });
        }
        Ok(views)
    }
}
