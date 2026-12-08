use crate::admin::{record, AuditAction};
use crate::org::workspace_exists;
use crate::rights::{authorize, Member, Need, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, random_token, Store};
use anyhow::Result;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use berth_core::machines::Isolation;
use berth_core::rules::decide::rule_version;
use berth_core::rules::validate::validate;
use berth_core::rules::{Rule, Scope};
use frame::{announce, Out};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use skip::RuleSkip;

pub(crate) mod approval;
pub(crate) mod canvas;
pub(crate) mod card;
mod cause;
mod deliver;
pub(crate) mod entered;
pub(crate) mod frame;
pub(crate) mod mirror;
pub(crate) mod place;
mod report_text;
pub(crate) mod retry;
pub(crate) mod role;
pub(crate) mod run;
pub(crate) mod skip;
pub(crate) mod status;
mod team;

const RULE_TABLES: &str = "
    CREATE TABLE IF NOT EXISTS rules (
      id TEXT PRIMARY KEY, owner TEXT NOT NULL, scope TEXT NOT NULL, name TEXT NOT NULL,
      status TEXT NOT NULL, version TEXT NOT NULL, created_at INTEGER NOT NULL,
      updated_at INTEGER NOT NULL, UNIQUE (owner, scope, name));
    CREATE TABLE IF NOT EXISTS rule_versions (
      rule TEXT NOT NULL, version TEXT NOT NULL, v INTEGER NOT NULL, ast TEXT NOT NULL,
      author TEXT NOT NULL, created_at INTEGER NOT NULL, PRIMARY KEY (rule, version));";

const LIVE: &str = "live";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleView {
    pub id: String,
    pub name: String,
    pub scope: String,
    pub status: String,
    pub version: String,
    pub owner: String,
    pub ast: Value,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub last_run_at: Option<i64>,
    #[serde(default)]
    pub last_skip: Option<RuleSkip>,
    #[serde(default)]
    pub disabled_reason: Option<String>,
    #[serde(default)]
    pub next_run_at: Option<i64>,
    #[serde(default)]
    pub disabled_by: Option<DisabledBy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisabledBy {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Published {
    pub rule: RuleView,
    pub changed: bool,
    #[serde(default)]
    pub approval: Option<Approval>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    pub channel: String,
    pub seq: i64,
    pub title: String,
    pub options: Vec<String>,
}

pub(crate) fn prepare_rules(db: &Connection) -> Result<()> {
    db.execute_batch(RULE_TABLES)?;
    db.execute_batch(run::RUN_TABLES)?;
    card::prepare(db)?;
    db.execute_batch(skip::SKIP_TABLE)?;
    team::prepare(db)?;
    status::prepare(db)?;
    db.execute_batch(approval::APPROVAL_TABLE)?;
    Ok(())
}

fn checked(ast: Value) -> Result<Rule, Refusal> {
    let rule: Rule =
        serde_json::from_value(ast).map_err(|e| Refusal::Invalid(format!("not a rule: {e}")))?;
    let problems = validate(&rule);
    if problems.is_empty() {
        return Ok(rule);
    }
    let reasons: Vec<String> = problems
        .iter()
        .map(|p| format!("{}: {}", p.path_text(), p.message))
        .collect();
    Err(Refusal::Invalid(format!(
        "not a valid rule: {}",
        reasons.join("; ")
    )))
}

const SELECT_VIEW: &str =
    "SELECT r.id, r.name, r.scope, r.status, r.version, r.owner, v.ast, r.created_at, r.updated_at,
       (SELECT MAX(created_at) FROM rule_runs WHERE rule = r.id), s.event, s.reason, s.at,
       r.disabled_reason, (SELECT due_at FROM rule_timers WHERE key = 'schedule/' || r.id),
       d.id, d.name
     FROM rules r JOIN rule_versions v ON v.rule = r.id AND v.version = r.version
     LEFT JOIN rule_skips s ON s.rule = r.id
     LEFT JOIN members d ON d.id = r.disabled_by";

fn row_view(r: &rusqlite::Row) -> rusqlite::Result<RuleView> {
    let ast: String = r.get(6)?;
    let last_skip = match r.get::<_, Option<String>>(10)? {
        Some(event) => Some(RuleSkip {
            event,
            reason: r.get(11)?,
            at: r.get(12)?,
        }),
        None => None,
    };
    let disabled_by = match r.get::<_, Option<String>>(15)? {
        Some(id) => Some(DisabledBy {
            id,
            name: r.get(16)?,
        }),
        None => None,
    };
    Ok(RuleView {
        id: r.get(0)?,
        name: r.get(1)?,
        scope: r.get(2)?,
        status: r.get(3)?,
        version: r.get(4)?,
        owner: r.get(5)?,
        ast: serde_json::from_str(&ast).unwrap_or(Value::String(ast)),
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        last_run_at: r.get(9)?,
        last_skip,
        disabled_reason: r.get(13)?,
        next_run_at: r.get(14)?,
        disabled_by,
    })
}

fn view(db: &Connection, id: &str) -> Result<RuleView> {
    Ok(db.query_row(&format!("{SELECT_VIEW} WHERE r.id = ?1"), [id], row_view)?)
}

impl Store {
    fn rules_of(&self, owner: &str) -> Result<Vec<RuleView>> {
        let mut st = self.db.prepare(&format!(
            "{SELECT_VIEW} WHERE r.owner = ?1 ORDER BY r.name, r.id"
        ))?;
        let rows = st.query_map([owner], row_view)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn publish_rule(
        &self,
        by: &Member,
        rule: &Rule,
        edit: Option<&Edit>,
        out: &mut Out,
    ) -> Result<Published, Refusal> {
        let scope = rule.scope.to_string();
        let version = rule_version(rule);
        let ast = serde_json::to_string(rule).map_err(anyhow::Error::from)?;
        let before: Option<(String, String, String)> = match edit {
            Some(edit) => Some(self.edited(by, &scope, rule, edit)?),
            None => self
                .db
                .query_row(
                    "SELECT id, version, status FROM rules WHERE owner = ?1 AND scope = ?2 AND name = ?3",
                    params![by.id, scope, rule.name],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?,
        };
        if let Some((id, held, status)) = &before {
            if *held == version && status == LIVE {
                return Ok(Published {
                    rule: view(&self.db, id)?,
                    changed: false,
                    approval: None,
                });
            }
        }
        let now = now_ms();
        let id = match &before {
            Some((id, _, _)) => id.clone(),
            None => format!("rule-{}", &random_token()[..12]),
        };
        let mut published = None;
        self.atomic(out, |s, out| {
            s.db.execute(
                "INSERT OR IGNORE INTO rule_versions (rule, version, v, ast, author, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, version, rule.v, ast, by.id, now],
            )?;
            s.db.execute(
                "INSERT INTO rules (id, owner, scope, name, status, version, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, version = excluded.version,
                   status = excluded.status, disabled_reason = NULL, disabled_by = NULL,
                   updated_at = excluded.updated_at",
                params![id, by.id, scope, rule.name, LIVE, version, now],
            )?;
            run::schedule(&s.db, &id, rule, before.is_some())?;
            s.supersede_approvals(&id, out)?;
            out.changed(&s.db, &id)?;
            record(
                &s.db,
                (&by.id, &by.name),
                AuditAction::RulePublished,
                &id,
                json!({
                    "before": before.as_ref().map(|(_, version, _)| json!({ "version": version })),
                    "after": { "name": rule.name, "scope": scope, "version": version },
                }),
            )?;
            published = Some(view(&s.db, &id)?);
            Ok(())
        })?;
        Ok(Published {
            rule: published.expect("set by the committed transaction"),
            changed: true,
            approval: None,
        })
    }

    fn edited(
        &self,
        by: &Member,
        scope: &str,
        rule: &Rule,
        edit: &Edit,
    ) -> Result<(String, String, String), Refusal> {
        let found: Option<(String, String, String, String)> = self
            .db
            .query_row(
                "SELECT owner, scope, version, status FROM rules WHERE id = ?1",
                [edit.id.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((owner, held_scope, held, status)) = found else {
            return Err(Refusal::NotFound(format!("no rule `{}`", edit.id)));
        };
        if owner != by.id {
            return Err(Refusal::Denied(format!(
                "only the owner of rule `{}` publishes a new version of it",
                edit.id
            )));
        }
        if held_scope != scope {
            return Err(Refusal::Invalid(format!(
                "rule `{}` is {held_scope} and keeps that scope; publish a new rule for {scope}",
                edit.id
            )));
        }
        if let Some(base) = edit.base.as_deref().filter(|base| *base != held) {
            return Err(Refusal::Conflict(format!(
                "rule `{}` changed on the hub: it is at version {}, the edit started from {}",
                edit.id,
                short(&held),
                short(base)
            )));
        }
        let clash: Option<String> = self
            .db
            .query_row(
                "SELECT id FROM rules WHERE owner = ?1 AND scope = ?2 AND name = ?3 AND id != ?4",
                params![by.id, scope, rule.name, edit.id],
                |r| r.get(0),
            )
            .optional()?;
        if clash.is_some() {
            return Err(Refusal::Conflict(format!(
                "you already have a rule named `{}` in {scope}",
                rule.name
            )));
        }
        Ok((edit.id.clone(), held, status))
    }

    fn delete_rule(&mut self, by: &Member, id: &str, out: &mut Out) -> Result<(), Refusal> {
        let status::Managed { name, version, .. } = self.managed_rule(by, id)?;
        let tx = self.db.transaction()?;
        out.changed(&tx, id)?;
        run::forget(&tx, id)?;
        tx.execute("DELETE FROM rule_approvals WHERE rule = ?1", [id])?;
        tx.execute("DELETE FROM rule_versions WHERE rule = ?1", [id])?;
        tx.execute("DELETE FROM rules WHERE id = ?1", [id])?;
        record(
            &tx,
            (&by.id, &by.name),
            AuditAction::RuleDeleted,
            id,
            json!({ "before": { "name": name, "version": version }, "after": null }),
        )?;
        tx.commit()?;
        Ok(())
    }
}

pub(crate) async fn list(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let store = s.store.lock().unwrap();
    let m = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let rules = store.rules_of(&m.id).map_err(Refusal::Internal)?;
    Ok(Json(json!(rules)))
}

#[derive(Deserialize)]
pub(crate) struct PublishBody {
    rule: Value,
    #[serde(default)]
    as_agent: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    base: Option<String>,
}

pub(crate) struct Edit {
    id: String,
    base: Option<String>,
}

fn short(version: &str) -> &str {
    version.get(..12).unwrap_or(version)
}

pub(crate) async fn publish(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<PublishBody>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let who = authorize(&store, &headers, Permission::RulesWrite)?;
    let rule = checked(b.rule)?;
    if let Scope::Workspace(workspace) = &rule.scope {
        who.require(Permission::RulesTeam)?;
        if rule.reaction.runs_an_agent_in(Isolation::Host) {
            who.require(Permission::MachinesHostUnattended)?;
        }
        workspace_exists(&store.db, workspace)?;
    }
    if rule.reaction.runs_an_agent_in(Isolation::Sandbox) {
        who.require(Permission::MachinesSandbox)?;
    }
    let m = who.into_member()?;
    let edit = match (b.id, b.base) {
        (Some(id), base) => Some(Edit { id, base }),
        (None, Some(_)) => {
            return Err(Refusal::Invalid("`base` names the version of the rule `id`".into()).into())
        }
        (None, None) => None,
    };
    let agent = match b.as_agent.as_deref() {
        Some(_) if edit.is_some() => {
            return Err(Refusal::Invalid(
                "an Agent publishes a rule by its name, not by `id`".into(),
            )
            .into())
        }
        Some(agent) => Some(m.acting_for(&store, Some(agent))?),
        None => None,
    };
    let mut out = Out::default();
    let published = match agent {
        Some(agent) if !m.holds(Permission::RulesAutopublish) => store
            .submit_rule(&m, &agent, &rule, &mut out)
            .map_err(Refusal::Internal)?,
        _ => store.publish_rule(&m, &rule, edit.as_ref(), &mut out)?,
    };
    drop(store);
    announce(&s, out);
    Ok(Json(json!(published)))
}

#[derive(Deserialize)]
pub(crate) struct DeleteBody {
    id: String,
}

pub(crate) async fn delete(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<DeleteBody>,
) -> Reply {
    let mut out = Out::default();
    {
        let mut store = s.store.lock().unwrap();
        let m = authorize(&store, &headers, Need::Signed)?.into_member()?;
        store.delete_rule(&m, &b.id, &mut out)?;
    }
    announce(&s, out);
    Ok(Json(json!({ "ok": true })))
}
