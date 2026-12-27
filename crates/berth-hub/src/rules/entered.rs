use anyhow::Result;
use berth_core::rules::decide::RunState;
use berth_core::rules::filter::RuleEvent;
use berth_core::watcher::Source;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::store::now_ms;
use crate::work_items;

pub(crate) const ENTERED_KIND: &str = "work_item.entered";
const ANSWERED_KIND: &str = "work_item.answered";

fn carried(state: &RunState) -> Option<&RuleEvent> {
    state
        .event
        .as_ref()
        .filter(|e| e.kind == ENTERED_KIND || e.kind == ANSWERED_KIND)
}

pub(crate) fn reports(state: &RunState) -> Value {
    let mut reports = carried(state)
        .and_then(|e| e.payload["reports"].as_object().cloned())
        .unwrap_or_default();
    for output in state.outputs.values() {
        let Some(stage) = output["stage"].as_str() else {
            continue;
        };
        if !output["report"].is_object() {
            continue;
        }
        reports.insert(
            stage.to_owned(),
            json!({
                "text": output["text"],
                "report": output["report"],
                "machine": output["machine"],
                "agent": output["agent"],
            }),
        );
    }
    Value::Object(reports)
}

fn answer(state: &RunState) -> Value {
    match carried(state) {
        Some(e) if e.kind == ANSWERED_KIND => {
            let p = &e.payload;
            json!({
                "approved": p["approved"],
                "text": p["text"],
                "answers": p["answers"],
                "overrides": p["overrides"],
                "stage": p["stage"],
            })
        }
        Some(e) => e.payload["answer"].clone(),
        None => Value::Null,
    }
}

pub(super) fn moves(db: &Connection, key: &str) -> Result<Value> {
    let mut statement = db.prepare(
        "SELECT from_state, to_state, COUNT(*) FROM work_item_log
         WHERE key = ?1 AND kind = ?2 GROUP BY from_state, to_state",
    )?;
    let rows = statement.query_map(params![key, work_items::MOVED], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    let mut moves = Map::new();
    for row in rows {
        let (from, to, count) = row?;
        let by_to = moves
            .entry(from)
            .or_insert_with(|| Value::Object(Map::new()));
        by_to[&to] = json!(count);
    }
    Ok(Value::Object(moves))
}

pub(crate) fn entered(db: &Connection, run: &str, state: &RunState) -> Result<Option<RuleEvent>> {
    let Some(key) = &state.work_item else {
        return Ok(None);
    };
    let last: Option<(String, String)> = db
        .query_row(
            "SELECT from_state, to_state FROM work_item_log
             WHERE key = ?1 AND run = ?2 AND kind = ?3 ORDER BY n DESC LIMIT 1",
            params![key, run, work_items::MOVED],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((from, to)) = last else {
        return Ok(None);
    };
    if work_items::state(db, key)?.as_deref() != Some(to.as_str()) {
        return Ok(None);
    }
    Ok(Some(RuleEvent {
        id: format!("{key}:{ENTERED_KIND}@{run}"),
        source: Source::new("hub", "work_item"),
        at_ms: now_ms(),
        kind: ENTERED_KIND.to_owned(),
        payload: json!({
            "work_item": key,
            "from": from,
            "to": to,
            "reports": reports(state),
            "answer": answer(state),
            "moves": moves(db, key)?,
        }),
    }))
}
