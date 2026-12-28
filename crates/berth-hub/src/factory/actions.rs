use anyhow::Result;
use berth_core::rules::filter::RuleEvent;
use berth_core::watcher::Source;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::store::{EVENT_TAG, MENTION_TAG, RULE_TAG};
use crate::work_items;

pub const FACTORY_ACTION_EVENT: &str = "factory.action";
pub(crate) const ACTION: &str = "action";
const RECORDED_SINCE: &str = "factory_actions_since";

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
pub struct ChannelMessage {
    pub channel: String,
    pub seq: i64,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<ChannelMessage>,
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

fn target_row(r: &rusqlite::Row) -> rusqlite::Result<Target> {
    Ok(Target {
        key: r.get(0)?,
        run: r.get(1)?,
        owner: r.get(2)?,
    })
}

fn targets(db: &Connection, from: &str, action: &FactoryAction) -> Result<Vec<Target>> {
    if let Some(work) = &action.work {
        let placed = db
            .query_row(
                "SELECT r.work_item, r.id, r.owner FROM machine_work w
                 JOIN machines m ON m.id = w.machine
                 JOIN rule_runs r ON r.id = w.run
                 WHERE w.id = ?1 AND m.member = ?2 AND r.work_item IS NOT NULL",
                [work.as_str(), from],
                target_row,
            )
            .optional()?;
        return Ok(placed.into_iter().collect());
    }
    let Some(key) = &action.work_item else {
        return Ok(Vec::new());
    };
    let runs = super::analytics::intake_runs(db, from, key)?;
    Ok(runs
        .into_iter()
        .map(|run| Target {
            key: key.clone(),
            run,
            owner: from.to_owned(),
        })
        .collect())
}

struct Writer {
    member: String,
    is_agent: bool,
    is_rule: bool,
}

fn writer_to(
    db: &Connection,
    from: &str,
    session: &str,
    message: &ChannelMessage,
) -> Result<Option<Writer>> {
    Ok(db
        .query_row(
            "SELECT e.author, w.kind = 'agent',
               EXISTS (SELECT 1 FROM json_each(e.tags) t
                 WHERE json_extract(t.value, '$[0]') = ?7)
             FROM events e
             JOIN members w ON w.id = e.author
             WHERE e.seq = ?1 AND e.channel = ?2 AND EXISTS (
               SELECT 1 FROM json_each(e.tags) t
               LEFT JOIN events asked ON json_extract(t.value, '$[0]') = ?6
                 AND asked.seq = CAST(json_extract(t.value, '$[1]') AS INTEGER)
                 AND asked.channel = e.channel
               JOIN members a ON a.id = CASE json_extract(t.value, '$[0]')
                 WHEN ?3 THEN json_extract(t.value, '$[1]')
                 WHEN ?6 THEN asked.author END
               WHERE a.kind = 'agent' AND a.name = ?4 AND a.owner = ?5)",
            params![
                message.seq,
                message.channel,
                MENTION_TAG,
                session,
                from,
                EVENT_TAG,
                RULE_TAG
            ],
            |r| {
                Ok(Writer {
                    member: r.get(0)?,
                    is_agent: r.get(1)?,
                    is_rule: r.get(2)?,
                })
            },
        )
        .optional()?)
}

fn verified_actor(
    db: &Connection,
    from: &str,
    owner: &str,
    action: &FactoryAction,
) -> Result<FactoryActor> {
    if let Some(message) = &action.message {
        let session = action.session.as_deref().unwrap_or_default();
        return Ok(match writer_to(db, from, session, message)? {
            Some(w) if w.member == owner && !w.is_rule => FactoryActor::Owner,
            _ if action.actor == FactoryActor::Unknown => FactoryActor::Unknown,
            Some(w) if w.is_rule => FactoryActor::Automatic,
            Some(w) if w.is_agent => FactoryActor::Agent,
            Some(_) => FactoryActor::Other,
            None => FactoryActor::Unknown,
        });
    }
    Ok(match action.actor {
        FactoryActor::Owner if owner != from => FactoryActor::Other,
        FactoryActor::Other if owner != from => FactoryActor::Unknown,
        actor => actor,
    })
}

fn is_noted(db: &Connection, key: &str, id: &str, action: &FactoryAction) -> Result<bool> {
    let (channel, seq) = match &action.message {
        Some(m) => (Some(&m.channel), Some(m.seq)),
        None => (None, None),
    };
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM work_item_log WHERE key = ?1 AND kind = ?2
           AND (json_extract(detail, '$.event') = ?3
             OR (json_extract(detail, '$.message.channel') = ?4
               AND json_extract(detail, '$.message.seq') = ?5
               AND json_extract(detail, '$.session') IS ?6)))",
        params![key, ACTION, id, channel, seq, action.session],
        |r| r.get(0),
    )?)
}

pub(crate) fn take_action(db: &Connection, from: &str, event: &RuleEvent) -> Result<()> {
    let Ok(mut action) = serde_json::from_value::<FactoryAction>(event.payload.clone()) else {
        return Ok(());
    };
    let targets = targets(db, from, &action)?;
    let Some(first) = targets.first() else {
        return Ok(());
    };
    if is_noted(db, &first.key, &event.id, &action)? {
        return Ok(());
    }
    if targets.len() > 1 {
        if matches!(action.actor, FactoryActor::Agent | FactoryActor::Automatic) {
            return Ok(());
        }
        if action.unprompted() {
            action.kind = FactoryActionKind::Unobserved;
        }
        action.actor = FactoryActor::Unknown;
    } else {
        action.actor = verified_actor(db, from, &first.owner, &action)?;
    }
    for Target { key, run, .. } in &targets {
        note(db, key, run, &event.id, event.at_ms, &action)?;
    }
    Ok(())
}

fn note(
    db: &Connection,
    key: &str,
    run: &str,
    event: &str,
    at: i64,
    action: &FactoryAction,
) -> Result<()> {
    let mut detail = json!({ "event": event, "at": at, "kind": action.kind, "actor": action.actor,
        "session": action.session });
    if let Some(message) = &action.message {
        detail["message"] = json!(message);
    }
    work_items::note(db, key, ACTION, Some(run), detail)
}

pub(crate) fn note_request(
    db: &Connection,
    from: &str,
    key: &str,
    kind: FactoryActionKind,
    actor: FactoryActor,
) -> Result<()> {
    let latest = db
        .query_row(
            "SELECT l.key, r.id, r.owner FROM work_item_log l JOIN rule_runs r ON r.id = l.run
             WHERE l.key = ?1 AND l.kind = 'run_started' AND r.owner = ?2
             ORDER BY l.n DESC LIMIT 1",
            [key, from],
            target_row,
        )
        .optional()?;
    let Some(Target { key, run, .. }) = latest else {
        return Ok(());
    };
    let action = FactoryAction {
        kind,
        actor,
        session: None,
        work: None,
        work_item: None,
        message: None,
    };
    let id = format!("{FACTORY_ACTION_EVENT}:{}", crate::store::random_token());
    note(db, &key, &run, &id, crate::store::now_ms(), &action)
}

pub(crate) fn prepare(db: &Connection) -> Result<()> {
    db.execute(
        "INSERT OR IGNORE INTO meta (k, v) VALUES (?1, ?2)",
        params![RECORDED_SINCE, crate::store::now_ms().to_string()],
    )?;
    Ok(())
}

pub(super) fn recorded_since(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "SELECT CAST(v AS INTEGER) FROM meta WHERE k = ?1",
        [RECORDED_SINCE],
        |r| r.get(0),
    )?)
}
