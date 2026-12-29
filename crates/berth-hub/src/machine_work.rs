use crate::admin::{record, AuditAction};
use crate::machines::{checked_labels, offered, MachinesSeen};
use crate::rights::{authorize, Member, Need, Permission, Refusal};
use crate::rules::frame::{announce, Out};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, random_token, Store};
use anyhow::Result;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use berth_core::machines::{endpoint, pick, Candidate, Demand, Isolation, Load, Permits};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const WORK_TABLES: &str = "
    CREATE TABLE IF NOT EXISTS machine_work (
      id TEXT PRIMARY KEY, machine TEXT NOT NULL, requester TEXT NOT NULL, run TEXT, step TEXT,
      payload TEXT NOT NULL, status TEXT NOT NULL, result TEXT,
      created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
    CREATE INDEX IF NOT EXISTS machine_work_machine ON machine_work (machine, status);
    CREATE INDEX IF NOT EXISTS machine_work_requester ON machine_work (requester, created_at);";

const ID_PREFIX: &str = "mw-";
const PENDING: &str = "pending";
const DONE: &str = "done";
const FAILED: &str = "failed";
const REMOVED: &str = "the Machine was removed";
const DEFAULT_MAX_AGENTS: u32 = 4;
const PLACED_SHOWN: i64 = 50;
const LAST_SEEN_EVERY_MS: i64 = 60_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkProject {
    pub id: String,
    #[serde(default)]
    pub remote: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requester {
    pub member: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[allow(
    clippy::large_enum_variant,
    reason = "a wire payload read once per work item; Unknown is only the serde fallback"
)]
pub enum MachineWork {
    StartAgent {
        project: WorkProject,
        #[serde(default)]
        branch: Option<String>,
        #[serde(default)]
        base: Option<String>,
        #[serde(default)]
        definition: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        harness: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
        prompt: String,
        isolation: Isolation,
        #[serde(default)]
        unattended: bool,
        #[serde(default)]
        requester: Requester,
        #[serde(default)]
        channel: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<RoleRun>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        semaphores: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        reaches: Vec<String>,
        #[serde(default)]
        creation_source: Option<berth_core::SessionCreationSource>,
    },
    Deliver {
        agent: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
        #[serde(default)]
        via: berth_core::rules::Via,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        #[serde(default)]
        requester: Requester,
    },
    #[serde(other)]
    Unknown,
}

impl MachineWork {
    pub const ROLE_PROFILE_LABEL: &'static str = "role:profile";
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleRun {
    pub role: String,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub resume: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaceTarget {
    Machine(String),
    Label(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub on: PlaceTarget,
    #[serde(default)]
    pub needs: Vec<String>,
    pub work: MachineWork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkStatus {
    Pending,
    Done,
    Failed,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacedWork {
    pub id: String,
    pub machine: String,
    pub machine_name: String,
    pub status: WorkStatus,
    pub work: Value,
    #[serde(default)]
    pub result: Option<Value>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueuedWork {
    pub id: String,
    pub work: MachineWork,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkDone {
    pub id: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spent: Option<Spent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompts_observed: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Spent {
    pub duration_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<berth_core::TokenUsage>,
}

pub(crate) fn prepare_machine_work(db: &Connection) -> Result<()> {
    db.execute_batch(WORK_TABLES)?;
    let has_ask: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('machine_work') WHERE name = 'ask')",
        [],
        |r| r.get(0),
    )?;
    if !has_ask {
        db.execute_batch("ALTER TABLE machine_work ADD COLUMN ask TEXT;")?;
    }
    Ok(())
}

fn removed_result() -> String {
    json!({ "error": REMOVED }).to_string()
}

pub(crate) fn fail_pending_of_machine(db: &Connection, machine: &str) -> Result<usize> {
    Ok(db.execute(
        "UPDATE machine_work SET status = ?2, result = ?3, updated_at = ?4
         WHERE machine = ?1 AND status = ?5",
        params![machine, FAILED, removed_result(), now_ms(), PENDING],
    )?)
}

pub(crate) fn fail_pending_of_member(db: &Connection, member: &str) -> Result<usize> {
    Ok(db.execute(
        "UPDATE machine_work SET status = ?2, result = ?3, updated_at = ?4
         WHERE status = ?5 AND machine IN
           (SELECT id FROM machines WHERE member = ?1 AND removed_at IS NULL)",
        params![member, FAILED, removed_result(), now_ms(), PENDING],
    )?)
}

struct Listed {
    id: String,
    name: String,
    member: String,
    approved: bool,
    labels: Vec<String>,
    facts: Value,
    accepts: Vec<String>,
}

impl Listed {
    fn team(&self) -> bool {
        self.approved && offered(&self.accepts)
    }
}

fn listed(db: &Connection) -> Result<Vec<Listed>> {
    let mut st = db.prepare(
        "SELECT id, name, member, team, labels, facts, accepts FROM machines
         WHERE removed_at IS NULL ORDER BY name",
    )?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for (id, name, member, approved, labels, facts, accepts) in rows {
        out.push(Listed {
            id,
            name,
            member,
            approved,
            labels: serde_json::from_str(&labels).unwrap_or_default(),
            facts: serde_json::from_str(&facts).unwrap_or(Value::Null),
            accepts: serde_json::from_str(&accepts).unwrap_or_default(),
        });
    }
    Ok(out)
}

fn missing(member: &Member, permission: Permission) -> Refusal {
    Refusal::Missing {
        role: Some(member.role.name.clone()),
        permission,
    }
}

fn may_place_on(member: &Member, m: &Listed) -> Result<(), Refusal> {
    if m.member == member.id {
        return if member.holds(Permission::AgentsJoin) {
            Ok(())
        } else {
            Err(missing(member, Permission::AgentsJoin))
        };
    }
    if m.team() {
        return if member.holds(Permission::MachinesPlace) {
            Ok(())
        } else {
            Err(missing(member, Permission::MachinesPlace))
        };
    }
    if m.accepts.iter().any(|a| a == &member.id) {
        return Ok(());
    }
    Err(Refusal::Denied(format!(
        "`{}` belongs to another member and is not a team Machine",
        m.name
    )))
}

fn pending_count(db: &Connection, machine: &str) -> Result<u32> {
    let n: i64 = db.query_row(
        "SELECT COUNT(*) FROM machine_work WHERE machine = ?1 AND status = ?2",
        params![machine, PENDING],
        |r| r.get(0),
    )?;
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

fn candidate(db: &Connection, m: &Listed, project: &str, seen: &MachinesSeen) -> Result<Candidate> {
    let capacity = &m.facts["capacity"];
    let max = capacity["max"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(DEFAULT_MAX_AGENTS);
    let reported = capacity["running"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0);
    let holds_project = m.facts["projects"]
        .as_array()
        .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(project)));
    let load = serde_json::from_value::<Load>(m.facts["load"].clone()).ok();
    let mut permits = Vec::new();
    if let Some(declared) = m.facts["semaphores"].as_object() {
        for (name, max) in declared {
            let Some(max) = max.as_u64().and_then(|n| u32::try_from(n).ok()) else {
                continue;
            };
            permits.push(Permits {
                name: name.clone(),
                max,
                held: permits_held(db, &m.id, name)?,
            });
        }
    }
    let reaches = m.facts["reaches"]
        .as_object()
        .map(|all| {
            all.iter()
                .filter_map(|(host, ok)| Some((host.clone(), ok.as_bool()?)))
                .collect()
        })
        .unwrap_or_default();
    Ok(Candidate {
        id: m.id.clone(),
        name: m.name.clone(),
        live: seen.live(&m.id),
        labels: m.labels.clone(),
        running: reported.saturating_add(pending_count(db, &m.id)?),
        max,
        holds_project,
        load,
        permits,
        reaches,
    })
}

pub(crate) fn endpoints_to_probe(db: &Connection) -> Result<Vec<String>> {
    let mut st = db.prepare(
        "SELECT remote FROM projects WHERE remote <> ''
         UNION SELECT e.value FROM machine_work w, json_tree(w.payload) t, json_each(t.value) e
         WHERE w.status = 'unplaced' AND t.key = 'reaches' AND t.type = 'array'",
    )?;
    let texts = st
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut found: Vec<String> = texts.iter().filter_map(|t| endpoint(t)).collect();
    found.sort();
    found.dedup();
    Ok(found)
}

fn permits_held(db: &Connection, machine: &str, name: &str) -> Result<u32> {
    let n: i64 = db.query_row(
        "SELECT COUNT(*) FROM machine_work WHERE machine = ?1 AND status = ?2
           AND EXISTS (SELECT 1 FROM json_each(payload, '$.semaphores') WHERE value = ?3)",
        params![machine, PENDING, name],
        |r| r.get(0),
    )?;
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

impl Store {
    pub(crate) fn place(
        &mut self,
        member: &Member,
        placement: Placement,
        seen: &MachinesSeen,
    ) -> Result<PlacedWork, Refusal> {
        self.place_as(member, placement, seen, None, false)
    }

    pub(crate) fn place_as(
        &mut self,
        member: &Member,
        placement: Placement,
        seen: &MachinesSeen,
        queued: Option<&str>,
        own_only: bool,
    ) -> Result<PlacedWork, Refusal> {
        let Placement {
            on,
            needs,
            mut work,
        } = placement;
        let (project, isolation, wants, endpoints) = match &mut work {
            MachineWork::StartAgent {
                project,
                isolation,
                requester,
                prompt,
                harness,
                profile,
                role,
                semaphores,
                reaches,
                ..
            } => {
                if profile.is_some()
                    && (!own_only || *isolation != Isolation::Host || role.is_none())
                {
                    return Err(Refusal::Invalid(
                        "named profiles require a personal role on the owner's host".into(),
                    ));
                }
                if project.id.trim().is_empty()
                    || harness.as_deref().is_some_and(|h| h.trim().is_empty())
                {
                    return Err(Refusal::Invalid(
                        "placed work names its hub Project and a non-empty harness when set".into(),
                    ));
                }
                if prompt.trim().is_empty() {
                    return Err(Refusal::Invalid("placed work needs a prompt".into()));
                }
                *requester = Requester {
                    member: member.id.clone(),
                    name: member.name.clone(),
                };
                let mut endpoints: Vec<String> = std::iter::once(project.remote.as_str())
                    .chain(reaches.iter().map(String::as_str))
                    .filter_map(endpoint)
                    .collect();
                endpoints.sort();
                endpoints.dedup();
                (
                    project.id.clone(),
                    *isolation,
                    semaphores.clone(),
                    endpoints,
                )
            }
            MachineWork::Deliver { .. } => {
                return Err(Refusal::Invalid(
                    "a delivery goes only to the Machine of the Agent that made the change".into(),
                ))
            }
            MachineWork::Unknown => {
                return Err(Refusal::Invalid(
                    "this hub does not know that kind of Machine work".into(),
                ))
            }
        };
        let mut needs = checked_labels(&needs)?;
        if matches!(
            &work,
            MachineWork::StartAgent {
                profile: Some(_),
                ..
            }
        ) {
            needs.push(MachineWork::ROLE_PROFILE_LABEL.to_owned());
        }
        if let PlaceTarget::Label(labels) = &on {
            needs.extend(checked_labels(labels)?);
        }
        needs.push(isolation.label());
        needs.sort();
        needs.dedup();

        let sandbox = if isolation == Isolation::Sandbox {
            Some(crate::sandbox::order(
                &self.db,
                &self.sandboxes,
                member,
                &needs,
                &project,
            )?)
        } else {
            None
        };
        let (machine, machine_name) = match &sandbox {
            Some(order) => (order.machine().to_owned(), order.name().to_owned()),
            None => {
                let demand = Demand {
                    labels: &needs,
                    semaphores: &wants,
                    endpoints: &endpoints,
                };
                self.pick_machine(member, &on, &demand, &project, seen, own_only)?
            }
        };

        let id = match queued {
            Some(id) => id.to_owned(),
            None => format!("{ID_PREFIX}{}", &random_token()[..16]),
        };
        let payload = serde_json::to_string(&work).map_err(|e| Refusal::Internal(e.into()))?;
        let now = now_ms();
        let tx = self.db.transaction()?;
        if queued.is_some() {
            tx.execute(
                "UPDATE machine_work SET machine = ?2, payload = ?3, status = ?4, updated_at = ?5
                 WHERE id = ?1",
                params![id, machine, payload, PENDING, now],
            )?;
        } else {
            tx.execute(
                "INSERT INTO machine_work (id, machine, requester, payload, status, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                params![id, machine, member.id, payload, PENDING, now],
            )?;
        }
        if let Some(order) = &sandbox {
            let channel = match &work {
                MachineWork::StartAgent { channel, .. } => channel.as_deref(),
                MachineWork::Deliver { .. } | MachineWork::Unknown => None,
            };
            order.write(&tx, member, &id, channel)?;
        }
        record(
            &tx,
            (member.id.as_str(), member.name.as_str()),
            AuditAction::AgentPlaced,
            &id,
            json!({
                "machine": machine,
                "machine_name": machine_name,
                "project": project,
                "isolation": isolation,
            }),
        )?;
        tx.commit()?;
        Ok(PlacedWork {
            id,
            machine,
            machine_name,
            status: WorkStatus::Pending,
            work: serde_json::to_value(&work).map_err(|e| Refusal::Internal(e.into()))?,
            result: None,
            created_at: now,
            updated_at: now,
        })
    }

    fn pick_machine(
        &self,
        member: &Member,
        on: &PlaceTarget,
        demand: &Demand,
        project: &str,
        seen: &MachinesSeen,
        own_only: bool,
    ) -> Result<(String, String), Refusal> {
        let machines = listed(&self.db)?;
        let allowed: Vec<&Listed> = match on {
            PlaceTarget::Machine(name) => {
                let m = machines
                    .iter()
                    .find(|m| &m.name == name || &m.id == name)
                    .ok_or_else(|| Refusal::NotFound(format!("no Machine `{name}`")))?;
                if own_only && m.member != member.id {
                    return Err(Refusal::Denied(format!(
                        "a personal rule runs Agents on the host only on its publisher's own Machines, and `{}` is not one",
                        m.name
                    )));
                }
                may_place_on(member, m)?;
                vec![m]
            }
            PlaceTarget::Label(_) => machines
                .iter()
                .filter(|m| {
                    (m.member == member.id && member.holds(Permission::AgentsJoin))
                        || (!own_only && m.team() && member.holds(Permission::MachinesPlace))
                })
                .collect(),
        };
        if allowed.is_empty() {
            return Err(Refusal::Conflict(
                "neither a Machine of yours nor a team Machine is on the hub".into(),
            ));
        }
        let candidates = allowed
            .iter()
            .map(|m| candidate(&self.db, m, project, seen))
            .collect::<Result<Vec<_>>>()?;
        let chosen = pick(demand, &candidates).map_err(|refused| {
            let reasons: Vec<String> = refused
                .iter()
                .map(|(name, why)| format!("`{name}` {why}"))
                .collect();
            let text = format!("no Machine can take this work: {}", reasons.join("; "));
            if refused.iter().all(|(_, why)| why.waits()) {
                Refusal::Busy(text)
            } else {
                Refusal::Conflict(text)
            }
        })?;
        Ok((chosen.id.clone(), chosen.name.clone()))
    }

    pub(crate) fn placed_by(&self, member: &Member) -> Result<Vec<PlacedWork>> {
        let mut st = self.db.prepare(
            "SELECT w.id, w.machine, COALESCE(m.name, ''), w.status, w.payload, w.result,
                    w.created_at, w.updated_at
             FROM machine_work w LEFT JOIN machines m ON m.id = w.machine
             WHERE w.requester = ?1 ORDER BY w.created_at DESC, w.id LIMIT ?2",
        )?;
        let rows = st
            .query_map(params![member.id, PLACED_SHOWN], |r| {
                Ok((
                    (
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ),
                    (
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                    ),
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .map(
                |(
                    (id, machine, machine_name, status),
                    (payload, result, created_at, updated_at),
                )| {
                    PlacedWork {
                        id,
                        machine,
                        machine_name,
                        status: serde_json::from_value(json!(status))
                            .unwrap_or(WorkStatus::Unknown),
                        work: serde_json::from_str(&payload).unwrap_or(Value::Null),
                        result: result.and_then(|r| serde_json::from_str(&r).ok()),
                        created_at,
                        updated_at,
                    }
                },
            )
            .collect())
    }

    fn owned_machine(&self, member: &Member, machine: &str) -> Result<(), Refusal> {
        let owner: Option<String> = self
            .db
            .query_row(
                "SELECT member FROM machines WHERE id = ?1 AND removed_at IS NULL",
                [machine],
                |r| r.get(0),
            )
            .optional()?;
        match owner {
            None => Err(Refusal::NotFound(format!(
                "no Machine `{machine}`: register it first"
            ))),
            Some(owner) if owner != member.id => Err(Refusal::Denied(
                "this Machine is registered to another member".into(),
            )),
            Some(_) => Ok(()),
        }
    }

    fn pending_work(&self, machine: &str) -> Result<Vec<Value>> {
        let now = now_ms();
        self.db.execute(
            "UPDATE machines SET last_seen = ?2 WHERE id = ?1 AND last_seen < ?3",
            params![machine, now, now - LAST_SEEN_EVERY_MS],
        )?;
        let mut st = self.db.prepare(
            "SELECT id, payload FROM machine_work WHERE machine = ?1 AND status = ?2
             ORDER BY created_at, id",
        )?;
        let rows = st
            .query_map(params![machine, PENDING], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .map(|(id, payload)| {
                let work = serde_json::from_str::<Value>(&payload).unwrap_or(Value::Null);
                json!({ "id": id, "work": work })
            })
            .collect())
    }

    fn work_done(&self, member: &Member, done: &WorkDone) -> Result<Option<RunStep>, Refusal> {
        let row: Option<(String, Option<String>, Option<String>, String)> = self
            .db
            .query_row(
                "SELECT w.status, w.run, w.step, m.name FROM machine_work w
                 JOIN machines m ON m.id = w.machine
                 WHERE w.id = ?1 AND m.member = ?2",
                params![done.id, member.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((status, run, step, machine_name)) = row else {
            return Err(Refusal::NotFound(format!(
                "no work `{}` waits on your Machines",
                done.id
            )));
        };
        if status != PENDING {
            return Ok(None);
        }
        let status = if done.error.is_some() { FAILED } else { DONE };
        let result = serde_json::to_string(done).map_err(|e| Refusal::Internal(e.into()))?;
        self.db.execute(
            "UPDATE machine_work SET status = ?2, result = ?3, updated_at = ?4 WHERE id = ?1",
            params![done.id, status, result, now_ms()],
        )?;
        Ok(run.zip(step).map(|(run, step)| RunStep {
            run,
            step,
            machine_name,
        }))
    }

    fn complete_machine_work(&self, member: &Member, done: &WorkDone) -> Result<Out, Refusal> {
        // A terminal receipt and the dependent rule state have one fate. A
        // crash between writes must leave the same work pending for redelivery.
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| {
            let mut out = Out::default();
            if let Some(fed) = self.work_done(member, done)? {
                self.feed_placed_in(&fed, done, &mut out)
                    .map_err(Refusal::Internal)?;
            }
            self.db.execute_batch("COMMIT")?;
            Ok(out)
        })();
        if result.is_err() {
            let _ = self.db.execute_batch("ROLLBACK");
        }
        result
    }
}

pub(crate) struct RunStep {
    pub(crate) run: String,
    pub(crate) step: String,
    pub(crate) machine_name: String,
}

pub(crate) async fn place(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(placement): Json<Placement>,
) -> Reply {
    let mut store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let seen = s.machines_seen.lock().unwrap();
    let placed = store.place(&member, placement, &seen)?;
    Ok(Json(json!(placed)))
}

pub(crate) async fn placed(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let placed = store.placed_by(&member).map_err(Refusal::Internal)?;
    Ok(Json(json!(placed)))
}

#[derive(Deserialize)]
pub(crate) struct WorkQuery {
    machine: String,
}

pub(crate) async fn work(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<WorkQuery>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Need::Signed)?.into_member()?;
    store.owned_machine(&member, &q.machine)?;
    s.machines_seen.lock().unwrap().touch(&q.machine);
    let rows = store.pending_work(&q.machine).map_err(Refusal::Internal)?;
    Ok(Json(json!(rows)))
}

pub(crate) async fn work_done(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(done): Json<WorkDone>,
) -> Reply {
    let out = {
        let store = s.store.lock().unwrap();
        let member = authorize(&store, &headers, Need::Signed)?.into_member()?;
        store.complete_machine_work(&member, &done)?
    };
    announce(&s, out);
    Ok(Json(json!({ "ok": true })))
}
