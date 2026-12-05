use anyhow::Result;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use berth_core::rules::{Rule, Scope};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::json;

use super::frame::{announce, Out};
use super::run::schedule;
use super::{view, RuleView, LIVE};
use crate::admin::{record, AuditAction};
use crate::rights::{authorize, Member, Need, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, Store};

pub(super) const DISABLED: &str = "disabled";

pub(super) fn prepare(db: &Connection) -> Result<()> {
    for column in ["disabled_reason", "disabled_by"] {
        let present: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('rules') WHERE name = ?1)",
            [column],
            |r| r.get(0),
        )?;
        if !present {
            db.execute_batch(&format!("ALTER TABLE rules ADD COLUMN {column} TEXT;"))?;
        }
    }
    Ok(())
}

pub(super) struct Managed {
    pub(super) name: String,
    pub(super) status: String,
    pub(super) version: String,
}

impl Store {
    pub(super) fn managed_rule(&self, by: &Member, id: &str) -> Result<Managed, Refusal> {
        let found: Option<(String, String, String, String, String)> = self
            .db
            .query_row(
                "SELECT owner, scope, name, status, version FROM rules WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let Some((owner, scope, name, status, version)) = found else {
            return Err(Refusal::NotFound(format!("no rule `{id}`")));
        };
        if owner != by.id {
            if scope == Scope::Personal.to_string() {
                return Err(Refusal::NotFound(format!("no rule `{id}`")));
            }
            if !by.holds(Permission::RulesTeam) {
                return Err(Refusal::Missing {
                    role: Some(by.role.name.clone()),
                    permission: Permission::RulesTeam,
                });
            }
        }
        Ok(Managed {
            name,
            status,
            version,
        })
    }

    fn set_rule_status(
        &self,
        by: &Member,
        id: &str,
        enabled: bool,
        out: &mut Out,
    ) -> Result<RuleView, Refusal> {
        let rule = self.managed_rule(by, id)?;
        let wanted = if enabled { LIVE } else { DISABLED };
        if rule.status == wanted {
            return Ok(view(&self.db, id)?);
        }
        if rule.status != LIVE && rule.status != DISABLED {
            return Err(Refusal::Invalid(format!(
                "rule `{id}` is {}: it has no approved version to turn {}",
                rule.status,
                if enabled { "on" } else { "off" }
            )));
        }
        let now = now_ms();
        self.atomic(out, |s, out| {
            if enabled {
                s.db.execute(
                    "UPDATE rules SET status = ?2, disabled_reason = NULL, disabled_by = NULL, updated_at = ?3
                     WHERE id = ?1",
                    params![id, LIVE, now],
                )?;
                let ast: String = s.db.query_row(
                    "SELECT ast FROM rule_versions WHERE rule = ?1 AND version = ?2",
                    params![id, rule.version],
                    |r| r.get(0),
                )?;
                schedule(&s.db, id, &serde_json::from_str::<Rule>(&ast)?, true)?;
            } else {
                s.db.execute(
                    "UPDATE rules SET status = ?2, disabled_reason = ?3, disabled_by = ?4,
                       updated_at = ?5
                     WHERE id = ?1",
                    params![id, DISABLED, format!("turned off by {}", by.name), by.id, now],
                )?;
                s.db.execute(
                    "DELETE FROM rule_timers WHERE key = ?1",
                    [format!("schedule/{id}")],
                )?;
            }
            let action = if enabled {
                AuditAction::RuleEnabled
            } else {
                AuditAction::RuleDisabled
            };
            record(
                &s.db,
                (&by.id, &by.name),
                action,
                id,
                json!({
                    "before": { "status": rule.status },
                    "after": { "name": rule.name, "status": wanted },
                }),
            )?;
            out.changed(&s.db, id)
        })?;
        Ok(view(&self.db, id)?)
    }
}

#[derive(Deserialize)]
pub(crate) struct StatusBody {
    id: String,
    enabled: bool,
}

pub(crate) async fn set(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<StatusBody>,
) -> Reply {
    let mut out = Out::default();
    let rule = {
        let store = s.store.lock().unwrap();
        let m = authorize(&store, &headers, Need::Signed)?.into_member()?;
        store.set_rule_status(&m, &b.id, b.enabled, &mut out)?
    };
    announce(&s, out);
    Ok(Json(json!(rule)))
}
