use anyhow::Result;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use berth_core::rules::filter::WORK_ITEM_NEW;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::machine_work::RoleRun;
use crate::rights::{authorize, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::now_ms;

const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS work_items (key TEXT PRIMARY KEY, created_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS work_item_log (
      key TEXT NOT NULL, n INTEGER NOT NULL, at INTEGER NOT NULL, kind TEXT NOT NULL,
      from_state TEXT, to_state TEXT, run TEXT, detail TEXT, PRIMARY KEY (key, n));
    CREATE INDEX IF NOT EXISTS work_item_role_attempt ON work_item_log (
      key, run, json_extract(detail,'$.work'), json_extract(detail,'$.role'),
      COALESCE(json_extract(detail,'$.subagent'),json_extract(detail,'$.linked_subagent')), n)
      WHERE kind IN ('role_started','role_ended');
    CREATE INDEX IF NOT EXISTS work_item_state ON work_item_log (key, n)
      WHERE kind IN ('created','moved');";

const CREATED: &str = "created";
pub(crate) const MOVED: &str = "moved";
const REFUSED: &str = "refused";
pub(crate) const RUN_STARTED: &str = "run_started";
const RUN_REFUSED: &str = "run_refused";
const RUN_STOPPED: &str = "run_stopped";
const RUN_FAILED: &str = "run_failed";
pub(crate) const REPORTED: &str = "reported";
pub(crate) const ANSWERED: &str = "answered";
pub(crate) const ROLE_FAILED: &str = "role_failed";
const DECISION: &str = "decision";
const PARENT: &str = "parent";
const CHILDREN: &str = "children";
const CLOSED: &str = "closed";
const STAGE_READERS: [(&str, &[&str]); 1] = [("examine", &["verify"])];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkItemView {
    pub key: String,
    pub state: String,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub live_run: Option<String>,
    #[serde(default)]
    pub waiting: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<CardView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<WorkItemChild>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkItemChild {
    pub key: String,
    #[serde(default)]
    pub state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardView {
    pub seq: i64,
    pub text: String,
    #[serde(default)]
    pub channel: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkItemEntry {
    pub n: i64,
    pub at: i64,
    pub kind: String,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub run: Option<String>,
    #[serde(default)]
    pub detail: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkItemDetail {
    #[serde(flatten)]
    pub item: WorkItemView,
    pub log: Vec<WorkItemEntry>,
}

pub(crate) fn prepare(db: &Connection) -> Result<()> {
    db.execute_batch(TABLES)?;
    let has_column: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('rule_runs') WHERE name = 'work_item')",
        [],
        |r| r.get(0),
    )?;
    if !has_column {
        db.execute_batch(
            "ALTER TABLE rule_runs ADD COLUMN work_item TEXT;
             CREATE INDEX IF NOT EXISTS rule_runs_work_item ON rule_runs (work_item, status);",
        )?;
    }
    Ok(())
}

struct Entry<'a> {
    kind: &'a str,
    from: Option<&'a str>,
    to: Option<&'a str>,
    run: Option<&'a str>,
    detail: Value,
}

fn append(db: &Connection, key: &str, entry: Entry) -> Result<()> {
    db.execute(
        "INSERT INTO work_item_log (key, n, at, kind, from_state, to_state, run, detail)
         VALUES (?1, (SELECT COALESCE(MAX(n), -1) + 1 FROM work_item_log WHERE key = ?1),
                 ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            key,
            now_ms(),
            entry.kind,
            entry.from,
            entry.to,
            entry.run,
            entry.detail.to_string()
        ],
    )?;
    Ok(())
}

pub(crate) fn state(db: &Connection, key: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT to_state FROM work_item_log WHERE key = ?1
         AND kind IN ('created','moved') AND to_state IS NOT NULL ORDER BY n DESC LIMIT 1",
            [key],
            |r| r.get(0),
        )
        .optional()?)
}

pub(crate) fn ensure(db: &Connection, key: &str, event: &str) -> Result<String> {
    let made = db.execute(
        "INSERT OR IGNORE INTO work_items (key, created_at) VALUES (?1, ?2)",
        params![key, now_ms()],
    )?;
    if made > 0 {
        append(
            db,
            key,
            Entry {
                kind: CREATED,
                from: None,
                to: Some(WORK_ITEM_NEW),
                run: None,
                detail: json!({ "event": event }),
            },
        )?;
    }
    Ok(state(db, key)?.unwrap_or_else(|| WORK_ITEM_NEW.to_owned()))
}

pub(crate) fn reopen_closed(db: &Connection, key: &str, event: &str) -> Result<()> {
    if state(db, key)?.as_deref() == Some(CLOSED) {
        append(
            db,
            key,
            Entry {
                kind: MOVED,
                from: Some(CLOSED),
                to: Some(WORK_ITEM_NEW),
                run: None,
                detail: json!({ "event": event, "reason": "the issue was handed over again" }),
            },
        )?;
    }
    Ok(())
}

pub(crate) fn live_run(db: &Connection, key: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT id FROM rule_runs WHERE work_item = ?1 AND status = 'live' LIMIT 1",
            [key],
            |r| r.get(0),
        )
        .optional()?)
}

pub(crate) fn run_started(
    db: &Connection,
    key: &str,
    run: &str,
    rule: &str,
    event: &str,
    facts: &Value,
) -> Result<()> {
    let mut detail = json!({ "rule": rule, "event": event });
    for (name, fact) in facts.as_object().into_iter().flatten() {
        detail[name] = fact.clone();
    }
    append(
        db,
        key,
        Entry {
            kind: RUN_STARTED,
            from: None,
            to: None,
            run: Some(run),
            detail,
        },
    )
}

pub(crate) fn run_refused(
    db: &Connection,
    key: &str,
    live: &str,
    rule: &str,
    event: &str,
) -> Result<()> {
    append(
        db,
        key,
        Entry {
            kind: RUN_REFUSED,
            from: None,
            to: None,
            run: Some(live),
            detail: json!({ "rule": rule, "event": event }),
        },
    )
}

pub(crate) fn run_stopped(
    db: &Connection,
    key: &str,
    live: &str,
    event: &str,
    kind: &str,
) -> Result<()> {
    append(
        db,
        key,
        Entry {
            kind: RUN_STOPPED,
            from: None,
            to: None,
            run: Some(live),
            detail: json!({ "event": event, "kind": kind }),
        },
    )
}

pub(crate) fn run_failed(
    db: &Connection,
    key: &str,
    run: &str,
    rule: &str,
    reason: &str,
) -> Result<()> {
    append(
        db,
        key,
        Entry {
            kind: RUN_FAILED,
            from: None,
            to: None,
            run: Some(run),
            detail: json!({ "rule": rule, "reason": reason }),
        },
    )
}

pub(crate) fn reported(
    db: &Connection,
    key: &str,
    run: &str,
    role: &RoleRun,
    machine: &str,
    report: &Value,
    done: &crate::machine_work::WorkDone,
) -> Result<()> {
    let spent = done.spent.as_ref();
    let tokens = spent.and_then(|s| s.tokens.as_ref());
    append(
        db,
        key,
        Entry {
            kind: REPORTED,
            from: None,
            to: None,
            run: Some(run),
            detail: json!({
                "role": role.role,
                "stage": role.stage,
                "agent": done.agent.as_deref().unwrap_or_default(),
                "work": done.id,
                "machine": machine,
                "status": report["status"],
                "summary": report["summary"],
                "duration_ms": spent.map(|s| s.duration_ms),
                "tokens": tokens.map(crate::factory::total_tokens),
                "by_model": tokens.map(|t| &t.by_model),
            }),
        },
    )?;
    let decisions = report["decisions"].as_array().cloned().unwrap_or_default();
    for decision in decisions {
        let mut detail = decision;
        detail["role"] = json!(role.role);
        append(
            db,
            key,
            Entry {
                kind: DECISION,
                from: None,
                to: None,
                run: Some(run),
                detail,
            },
        )?;
    }
    Ok(())
}

fn details_of(db: &Connection, key: &str, kind: &str) -> Result<Vec<Value>> {
    let mut st = db.prepare(
        "SELECT detail FROM work_item_log WHERE key = ?1 AND kind = ?2
           AND n > COALESCE((SELECT MAX(n) FROM work_item_log
                             WHERE key = ?1 AND kind = ?3 AND from_state = ?4), 0)
         ORDER BY n",
    )?;
    let rows = st
        .query_map(params![key, kind, MOVED, CLOSED], |r| {
            r.get::<_, Option<String>>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .flatten()
        .filter_map(|d| serde_json::from_str(&d).ok())
        .collect())
}

pub(crate) fn note(
    db: &Connection,
    key: &str,
    kind: &str,
    run: Option<&str>,
    detail: Value,
) -> Result<()> {
    append(
        db,
        key,
        Entry {
            kind,
            from: None,
            to: None,
            run,
            detail,
        },
    )
}

pub(crate) fn split(db: &Connection, parent: &str, run: &str, issues: &[Value]) -> Result<()> {
    let keys: Vec<&str> = issues.iter().filter_map(|i| i["key"].as_str()).collect();
    note(db, parent, CHILDREN, Some(run), json!({ "keys": keys }))?;
    for issue in issues.iter().filter(|i| i["for"] == "factory") {
        let Some(key) = issue["key"].as_str() else {
            continue;
        };
        ensure(db, key, run)?;
        note(db, key, PARENT, Some(run), json!({ "key": parent }))?;
    }
    Ok(())
}

fn last_detail(db: &Connection, key: &str, kind: &str) -> Result<Value> {
    Ok(details_of(db, key, kind)?.pop().unwrap_or(Value::Null))
}

fn reads_hidden(stage: Option<&str>) -> bool {
    STAGE_READERS
        .iter()
        .any(|(hidden, readers)| stage.is_some_and(|s| s == *hidden || readers.contains(&s)))
}

fn hidden_mark(text: &str) -> Option<usize> {
    let id = text
        .match_indices("HID-")
        .find(|(at, _)| text[at + 4..].starts_with(|c: char| c.is_ascii_digit()))
        .map(|(at, _)| at);
    let tag = text.find("jig:hidden-scenarios");
    id.into_iter().chain(tag).min()
}

pub(crate) fn redact_hidden(prompt: &str, stage: Option<&str>) -> String {
    if reads_hidden(stage) {
        return prompt.to_owned();
    }
    let mut out = String::with_capacity(prompt.len());
    let mut rest = prompt;
    let mut dropped = 0;
    while let Some(at) = hidden_mark(rest) {
        let kept = &rest[..at];
        out.push_str(
            kept.strip_suffix("- ")
                .unwrap_or(kept)
                .trim_end_matches(' '),
        );
        let after = &rest[at + 4..];
        let end = ["  ", " - ", "»", "\n"]
            .iter()
            .filter_map(|b| after.find(b))
            .min()
            .unwrap_or(after.len());
        rest = &after[end..];
        dropped += 1;
    }
    if dropped == 0 {
        return prompt.to_owned();
    }
    out.push_str(rest);
    format!(
        "{out}\n\n{dropped} mentions of hidden scenarios were left out; the verifier checks those scenarios again after your fix."
    )
}

pub(crate) fn decisions(db: &Connection, key: &str, stage: Option<&str>) -> Result<Vec<String>> {
    let reported = details_of(db, key, REPORTED)?;
    let unread: Vec<&str> = reported
        .iter()
        .filter(|d| {
            STAGE_READERS.iter().any(|(hidden, readers)| {
                d["stage"].as_str() == Some(*hidden)
                    && !stage.is_some_and(|s| s == *hidden || readers.contains(&s))
            })
        })
        .filter_map(|d| d["role"].as_str())
        .collect();
    Ok(details_of(db, key, DECISION)?
        .iter()
        .filter(|d| {
            !d["role"]
                .as_str()
                .is_some_and(|role| unread.contains(&role))
        })
        .filter_map(|d| {
            let decision = d["decision"].as_str()?;
            let why = d["why"].as_str().unwrap_or_default();
            let by = d["by"].as_str().unwrap_or("agent");
            Some(format!("{decision} (why: {why}; by {by})"))
        })
        .collect())
}

pub(crate) fn session_of(
    db: &Connection,
    key: &str,
    stage: &str,
) -> Result<Option<(String, String)>> {
    Ok(details_of(db, key, REPORTED)?
        .iter()
        .rev()
        .find(|d| d["stage"].as_str() == Some(stage))
        .and_then(|d| {
            let agent = d["agent"].as_str().filter(|a| !a.is_empty())?;
            Some((agent.to_owned(), d["machine"].as_str()?.to_owned()))
        }))
}

pub(crate) fn first_machine(db: &Connection, key: &str) -> Result<Option<String>> {
    Ok(details_of(db, key, REPORTED)?.iter().find_map(|d| {
        d["machine"]
            .as_str()
            .filter(|m| !m.is_empty())
            .map(str::to_owned)
    }))
}

pub(crate) fn transition(
    db: &Connection,
    key: &str,
    from: &str,
    to: &str,
    run: &str,
) -> Result<std::result::Result<(), String>> {
    let found = state(db, key)?;
    if found.as_deref() == Some(from) {
        append(
            db,
            key,
            Entry {
                kind: MOVED,
                from: Some(from),
                to: Some(to),
                run: Some(run),
                detail: Value::Null,
            },
        )?;
        return Ok(Ok(()));
    }
    let found = found.unwrap_or_else(|| "missing".to_owned());
    append(
        db,
        key,
        Entry {
            kind: REFUSED,
            from: Some(from),
            to: Some(to),
            run: Some(run),
            detail: json!({ "state": found }),
        },
    )?;
    Ok(Err(format!(
        "Work Item `{key}` is in state `{found}`, not `{from}`, so it did not move to `{to}`"
    )))
}

pub(crate) const SELECT_VIEW: &str = "SELECT w.key, w.created_at,
       (SELECT MAX(at) FROM work_item_log l WHERE l.key = w.key),
       COALESCE(
         (SELECT id FROM rule_runs r WHERE r.work_item = w.key AND r.status = 'live' LIMIT 1),
         (SELECT CASE WHEN l.kind = 'role_started' THEN l.run END FROM work_item_log l
          WHERE l.key = w.key AND l.kind IN ('role_started', 'role_ended')
          ORDER BY l.n DESC LIMIT 1)),
       EXISTS(SELECT 1 FROM rule_waits q JOIN rule_runs r ON r.id = q.run
              WHERE r.work_item = w.key AND r.status = 'live' AND q.options IS NOT NULL),
       (SELECT seq FROM work_item_cards c WHERE c.work_item = w.key AND c.status = 'open'
        ORDER BY seq DESC LIMIT 1),
       (SELECT text FROM work_item_cards c WHERE c.work_item = w.key AND c.status = 'open'
        ORDER BY seq DESC LIMIT 1),
       (SELECT channel FROM work_item_cards c WHERE c.work_item = w.key AND c.status = 'open'
        ORDER BY seq DESC LIMIT 1),
       (SELECT json_extract(m.result, '$.waiting') FROM machine_work m
          JOIN rule_runs r ON r.id = m.run
        WHERE r.work_item = w.key AND r.status = 'live' AND m.status = 'unplaced'
          AND json_extract(m.result, '$.waiting') IS NOT NULL
        ORDER BY m.created_at LIMIT 1)
     FROM work_items w";

pub(crate) fn view_rows(
    db: &Connection,
    sql: &str,
    p: impl rusqlite::Params,
) -> Result<Vec<WorkItemView>> {
    let mut st = db.prepare(sql)?;
    let rows = st
        .query_map(p, |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, bool>(4)?,
                r.get::<_, Option<i64>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<String>>(8)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(
            |(key, created_at, updated_at, live_run, waiting, seq, text, channel, waiting_for)| {
                let card = seq.zip(text).map(|(seq, text)| CardView {
                    seq,
                    text,
                    channel: channel.unwrap_or_default(),
                });
                let parent = last_detail(db, &key, PARENT)?["key"]
                    .as_str()
                    .map(str::to_owned);
                let children = last_detail(db, &key, CHILDREN)?["keys"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|child| {
                        Ok(WorkItemChild {
                            state: state(db, child)?,
                            key: child.to_owned(),
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(WorkItemView {
                    state: state(db, &key)?.unwrap_or_else(|| WORK_ITEM_NEW.to_owned()),
                    key,
                    created_at,
                    updated_at: updated_at.unwrap_or(created_at),
                    live_run,
                    waiting: waiting || card.is_some() || waiting_for.is_some(),
                    waiting_for,
                    card,
                    parent,
                    children,
                })
            },
        )
        .collect()
}

fn log_of(db: &Connection, key: &str, viewer: &str) -> Result<Vec<WorkItemEntry>> {
    let mut st = db.prepare(
        "SELECT n, at, kind, from_state, to_state, run, detail FROM work_item_log
         WHERE key = ?1 AND (kind NOT IN ('forge_opened','forge_merged','forge_ambiguous','action')
            OR EXISTS (SELECT 1 FROM rule_runs r WHERE r.id = work_item_log.run AND r.owner = ?2))
         ORDER BY n",
    )?;
    let rows = st.query_map([key, viewer], |r| {
        let detail: Option<String> = r.get(6)?;
        Ok(WorkItemEntry {
            n: r.get(0)?,
            at: r.get(1)?,
            kind: r.get(2)?,
            from: r.get(3)?,
            to: r.get(4)?,
            run: r.get(5)?,
            detail: detail
                .and_then(|d| serde_json::from_str(&d).ok())
                .unwrap_or(Value::Null),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) async fn list(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let store = s.store.lock().unwrap();
    authorize(&store, &headers, Permission::RulesWrite)?;
    let items = view_rows(
        &store.db,
        &format!("{SELECT_VIEW} ORDER BY w.created_at, w.key"),
        [],
    )
    .map_err(Refusal::Internal)?;
    Ok(Json(json!(items)))
}

#[derive(Deserialize)]
pub(crate) struct KeyQuery {
    key: String,
}

pub(crate) async fn one(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(KeyQuery { key }): Query<KeyQuery>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let viewer = authorize(&store, &headers, Permission::RulesWrite)?;
    let found = view_rows(
        &store.db,
        &format!("{SELECT_VIEW} WHERE w.key = ?1"),
        [&key],
    )
    .map_err(Refusal::Internal)?;
    let Some(item) = found.into_iter().next() else {
        return Err(Refusal::NotFound(format!("no Work Item `{key}`")).into());
    };
    let log = log_of(&store.db, &key, viewer.actor().0).map_err(Refusal::Internal)?;
    Ok(Json(json!(WorkItemDetail { item, log })))
}

#[derive(Deserialize)]
pub(crate) struct Decision {
    key: String,
    text: String,
    #[serde(default)]
    by: crate::factory::FactoryActor,
}

pub(crate) async fn decide(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(Decision { key, text, by }): Json<Decision>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let who = authorize(&store, &headers, Permission::RulesWrite)?;
    if state(&store.db, &key).map_err(Refusal::Internal)?.is_none() {
        return Err(Refusal::NotFound(format!("no Work Item `{key}`")).into());
    }
    let detail = json!({
        "decision": text,
        "why": "the owner decided it with the coordinator",
        "reversible": true,
        "by": "coordinator",
    });
    note(&store.db, &key, DECISION, None, detail).map_err(Refusal::Internal)?;
    let kind = crate::factory::FactoryActionKind::Decide;
    crate::factory::note_request(&store.db, who.actor().0, &key, kind, by)
        .map_err(Refusal::Internal)?;
    Ok(Json(json!({ "key": key })))
}
