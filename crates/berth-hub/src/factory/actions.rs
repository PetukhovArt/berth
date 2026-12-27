use anyhow::Result;
use berth_core::rules::filter::RuleEvent;
use berth_core::watcher::Source;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::work_items;

pub const FACTORY_ACTION_EVENT: &str = "factory.action";
pub(crate) const ACTION: &str = "action";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactoryActor {
    Owner,
    Agent,
    Automatic,
    Other,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactoryActionKind {
    Message,
    Answer,
    Stop,
    Rewind,
    Retry,
    Decide,
    Unobserved,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactoryAction {
    pub kind: FactoryActionKind,
    pub actor: FactoryActor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_item: Option<String>,
}

impl FactoryAction {
    pub fn into_event(self, id: String, at_ms: i64) -> RuleEvent {
        RuleEvent {
            id,
            source: Source::new("factory", ""),
            at_ms,
            kind: FACTORY_ACTION_EVENT.to_owned(),
            payload: json!(self),
        }
    }

    pub(crate) fn unprompted(&self) -> bool {
        self.kind != FactoryActionKind::Answer
    }
}

struct Target {
    key: String,
    run: String,
    owner: String,
}

fn target(db: &Connection, from: &str, action: &FactoryAction) -> Result<Option<Target>> {
    let row = |r: &rusqlite::Row| {
        Ok(Target {
            key: r.get(0)?,
            run: r.get(1)?,
            owner: r.get(2)?,
        })
    };
    if let Some(work) = &action.work {
        return Ok(db
            .query_row(
                "SELECT r.work_item, r.id, r.owner FROM machine_work w
                 JOIN machines m ON m.id = w.machine
                 JOIN rule_runs r ON r.id = w.run
                 WHERE w.id = ?1 AND m.member = ?2 AND r.work_item IS NOT NULL",
                [work.as_str(), from],
                row,
            )
            .optional()?);
    }
    Ok(db
        .query_row(
            "SELECT l.key, r.id, r.owner FROM work_item_log l JOIN rule_runs r ON r.id = l.run
             WHERE l.key = ?1 AND l.kind = 'run_started' AND r.owner = ?2
             ORDER BY l.n DESC LIMIT 1",
            params![action.work_item, from],
            row,
        )
        .optional()?)
}

pub(crate) fn take_action(db: &Connection, from: &str, event: &RuleEvent) -> Result<()> {
    let Ok(mut action) = serde_json::from_value::<FactoryAction>(event.payload.clone()) else {
        return Ok(());
    };
    let Some(Target { key, run, owner }) = target(db, from, &action)? else {
        return Ok(());
    };
    if action.actor == FactoryActor::Owner && owner != from {
        action.actor = FactoryActor::Other;
    }
    let known: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM work_item_log WHERE key = ?1 AND kind = ?2
           AND json_extract(detail, '$.event') = ?3)",
        params![key, ACTION, event.id],
        |r| r.get(0),
    )?;
    if known {
        return Ok(());
    }
    note(db, &key, &run, &event.id, event.at_ms, &action)
}

fn note(
    db: &Connection,
    key: &str,
    run: &str,
    event: &str,
    at: i64,
    action: &FactoryAction,
) -> Result<()> {
    let detail = json!({ "event": event, "at": at, "kind": action.kind, "actor": action.actor,
        "session": action.session });
    work_items::note(db, key, ACTION, Some(run), detail)
}

pub(crate) fn note_request(
    db: &Connection,
    from: &str,
    key: &str,
    kind: FactoryActionKind,
    actor: FactoryActor,
) -> Result<()> {
    let action = FactoryAction {
        kind,
        actor,
        session: None,
        work: None,
        work_item: Some(key.to_owned()),
    };
    let Some(Target { key, run, .. }) = target(db, from, &action)? else {
        return Ok(());
    };
    let id = format!("{FACTORY_ACTION_EVENT}:{}", crate::store::random_token());
    note(db, &key, &run, &id, crate::store::now_ms(), &action)
}
