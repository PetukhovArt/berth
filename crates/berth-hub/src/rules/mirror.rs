use anyhow::Result;
use berth_core::rules::{to_yaml, Rule, Scope};
use rusqlite::params;
use serde_json::Value;

use super::status::DISABLED;
use super::LIVE;
use crate::admin::AuditAction;
use crate::store::Store;

pub(crate) struct MirroredRule {
    pub(crate) id: String,
    pub(crate) workspace: String,
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) yaml: String,
}

pub(crate) struct RuleChange {
    pub(crate) actor: String,
    pub(crate) actor_name: String,
    pub(crate) name: Option<String>,
    pub(crate) version: Option<String>,
}

fn action_key(action: AuditAction) -> String {
    match serde_json::to_value(action) {
        Ok(Value::String(key)) => key,
        _ => String::new(),
    }
}

impl Store {
    pub(crate) fn mirrored_rules(&self) -> Result<Vec<MirroredRule>> {
        let rows = self.rows(
            "SELECT r.id, r.name, r.version, v.ast FROM rules r
             JOIN rule_versions v ON v.rule = r.id AND v.version = r.version
             WHERE r.scope LIKE 'workspace:%' AND r.status IN (?1, ?2) ORDER BY r.id",
            params![LIVE, DISABLED],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )?;
        let mut mirrored = Vec::new();
        for (id, name, version, ast) in rows {
            let rule: Rule = serde_json::from_str(&ast)?;
            let Scope::Workspace(workspace) = &rule.scope else {
                continue;
            };
            mirrored.push(MirroredRule {
                workspace: workspace.clone(),
                yaml: to_yaml(&rule),
                id,
                name,
                version,
            });
        }
        Ok(mirrored)
    }

    pub(crate) fn last_rule_change(&self, rule: &str) -> Result<Option<RuleChange>> {
        let rows = self.rows(
            "SELECT actor, actor_name, detail FROM audit
             WHERE target = ?1 AND action IN (?2, ?3, ?4) ORDER BY seq DESC LIMIT 1",
            params![
                rule,
                action_key(AuditAction::RulePublished),
                action_key(AuditAction::RuleApproved),
                action_key(AuditAction::RuleDeleted)
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )?;
        let Some((actor, actor_name, detail)) = rows.into_iter().next() else {
            return Ok(None);
        };
        let detail: Value = serde_json::from_str(&detail).unwrap_or(Value::Null);
        let side = match &detail["after"] {
            Value::Object(_) => &detail["after"],
            _ => &detail["before"],
        };
        let text = |key: &str| side[key].as_str().map(str::to_owned);
        Ok(Some(RuleChange {
            actor,
            actor_name,
            name: text("name"),
            version: text("version"),
        }))
    }
}
