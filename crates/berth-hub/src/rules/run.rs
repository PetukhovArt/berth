use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use anyhow::Result;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use berth_core::machines::Isolation;
use berth_core::rules::decide::{
    advance, restart, run_id, Command, Input, InputKind, Recipient, RunState,
};
use berth_core::rules::filter::{
    filter_holds, source_matches, trigger_matches, work_item_key, RuleEvent,
};
use berth_core::rules::{
    Concurrency, Rule, RunOn, ScheduleSource, Scope, SourceSpec, DEFAULT_MIN_INTERVAL_SECS,
};
use berth_core::watcher::Source;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::frame::{announce, Out};
use super::{card, cause, skip, team, LIVE};
use crate::rights::{authorize, role_permissions, Need, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, Store, EVENT_TAG, KIND_ANSWER, KIND_MESSAGE, KIND_REQUEST};
use crate::work_items;

pub(super) const RUN_TABLES: &str = "
    CREATE TABLE IF NOT EXISTS rule_runs (
      id TEXT PRIMARY KEY, rule TEXT NOT NULL, version TEXT NOT NULL, owner TEXT NOT NULL,
      status TEXT NOT NULL, state TEXT NOT NULL, reason TEXT,
      created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
    CREATE INDEX IF NOT EXISTS rule_runs_rule ON rule_runs (rule, status);
    CREATE TABLE IF NOT EXISTS rule_steps (
      run TEXT NOT NULL, n INTEGER NOT NULL, input TEXT NOT NULL, commands TEXT NOT NULL,
      at INTEGER NOT NULL, PRIMARY KEY (run, n));
    CREATE TABLE IF NOT EXISTS rule_timers (
      key TEXT PRIMARY KEY, rule TEXT NOT NULL, run TEXT, step TEXT, due_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS rule_waits (
      key TEXT PRIMARY KEY, run TEXT NOT NULL, step TEXT NOT NULL, on_kind TEXT, filter TEXT,
      channel TEXT, seq INTEGER, options TEXT);
    CREATE TABLE IF NOT EXISTS rule_dispatch (
      key TEXT PRIMARY KEY, run TEXT NOT NULL, step TEXT NOT NULL, owner TEXT NOT NULL,
      payload TEXT NOT NULL, status TEXT NOT NULL, result TEXT,
      created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);";

const TICK: Duration = Duration::from_secs(1);
pub(super) const RULES_CHANNEL: &str = "rules";
const RULE_TAG: &str = "rule";
const RUN_LIVE: &str = "live";
const STOPS_RUN: [&str; 2] = ["tracker.issue_closed", "tracker.issue_released"];
const PENDING: &str = "pending";

fn follows_installation(db: &Connection, key: &str, owner: &str, revision: &str) -> Result<bool> {
    let pinned: Option<String> = db.query_row(
        "SELECT json_extract(v.ast, '$.trigger.source.blueprint.revision')
         FROM work_item_log l
         JOIN rule_runs r ON r.id = l.run
         JOIN rule_versions v ON v.rule = r.rule AND v.version = r.version
         WHERE l.key = ?1 AND l.kind = 'run_started' AND r.owner = ?2
           AND json_extract(v.ast, '$.trigger.source.blueprint.revision') IS NOT NULL
           AND json_extract(v.ast, '$.trigger.on') IN ('tracker.issue_taken','forge.review_requested')
         ORDER BY l.n DESC LIMIT 1",
        params![key, owner], |row| row.get(0),
    ).optional()?;
    Ok(pinned.as_deref() == Some(revision))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DispatchStep {
    SendPrompt {
        to: Recipient,
        text: String,
    },
    CreateIssues {
        parent: String,
        slices: Value,
    },
    ReplyThreads {
        merge_request: Value,
        threads: Vec<Value>,
        waiting: usize,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchAccess {
    pub workspace: String,
    pub rule: String,
    pub run: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleDispatch {
    pub key: String,
    pub step: DispatchStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<DispatchAccess>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DispatchDone {
    pub key: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
}

struct Loaded {
    id: String,
    rule_id: String,
    owner: String,
    rule: Rule,
    state: RunState,
    workspace: Option<String>,
}

struct Message<'a> {
    channel: &'a str,
    kind: u32,
    text: &'a str,
    tags: Vec<Vec<String>>,
    mentions: bool,
}

#[derive(Default)]
struct About<'a> {
    workspace: Option<&'a str>,
    work_item: Option<&'a str>,
    facts: Value,
}

pub(super) enum Feed {
    Input(Input),
    Restart(i64),
}

enum Effect {
    Nothing,
    Next(InputKind),
    Refused(String),
}

fn refused(db: &Connection, member: &str, need: Permission) -> Result<Option<String>> {
    let role: Option<Option<String>> = db
        .query_row(
            "SELECT role FROM members WHERE id = ?1 AND kind = 'person' AND status = 'approved'",
            [member],
            |r| r.get(0),
        )
        .optional()?;
    let role = role.flatten();
    let Some(role) = role else {
        return Ok(Some(
            "the publisher is no longer a member of the hub".into(),
        ));
    };
    Ok((!role_permissions(db, &role)?.contains(&need))
        .then(|| format!("the publisher no longer holds `{}`", need.key())))
}

fn step_of(key: &str) -> &str {
    key.split_once('/').map_or(key, |(_, step)| step)
}

fn next_fire(schedule: &ScheduleSource, due: i64, now: i64) -> Option<i64> {
    let period = schedule.every?.millis();
    (period > 0).then(|| due + ((now - due).max(0) / period + 1) * period)
}

fn chosen(options: &[String], answer: &str) -> Option<String> {
    let answer = answer.trim();
    if options.is_empty() {
        return (!answer.is_empty()).then(|| answer.to_owned());
    }
    let by_number = answer
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| options.get(i));
    by_number
        .or_else(|| options.iter().find(|o| *o == answer))
        .cloned()
}

fn min_gap_ms(rule: &Rule) -> i64 {
    match (rule.trigger.min_interval, &rule.trigger.source) {
        (Some(span), _) => span.millis(),
        (None, SourceSpec::Schedule(_)) => 0,
        (None, _) => DEFAULT_MIN_INTERVAL_SECS as i64 * 1000,
    }
}

pub(super) fn schedule(
    db: &Connection,
    rule_id: &str,
    rule: &Rule,
    republished: bool,
) -> Result<()> {
    let key = format!("schedule/{rule_id}");
    let now = now_ms();
    let due = match &rule.trigger.source {
        SourceSpec::Schedule(s) => match s.at_ms {
            Some(at) if republished && at < now => next_fire(s, at, now),
            Some(at) => Some(at),
            None => s.every.map(|every| now + every.millis()),
        },
        _ => None,
    };
    match due {
        Some(due) => db.execute(
            "INSERT OR REPLACE INTO rule_timers (key, rule, run, step, due_at)
             VALUES (?1, ?2, NULL, NULL, ?3)",
            params![key, rule_id, due],
        )?,
        None => db.execute("DELETE FROM rule_timers WHERE key = ?1", [key])?,
    };
    Ok(())
}

pub(super) fn forget(db: &Connection, rule_id: &str) -> Result<()> {
    let runs = "SELECT id FROM rule_runs WHERE rule = ?1 AND status = 'live'";
    db.execute("DELETE FROM rule_timers WHERE rule = ?1", [rule_id])?;
    skip::forget(db, rule_id)?;
    db.execute(
        &format!("DELETE FROM rule_waits WHERE run IN ({runs})"),
        [rule_id],
    )?;
    super::place::fail_unstarted_work_of_runs(db, runs, rule_id)?;
    db.execute(
        &format!(
            "UPDATE rule_dispatch SET status = 'cancelled', updated_at = ?2
             WHERE status = 'pending' AND run IN ({runs})"
        ),
        params![rule_id, now_ms()],
    )?;
    db.execute(
        "UPDATE rule_runs SET status = 'abandoned', reason = 'the rule was deleted', updated_at = ?2
         WHERE rule = ?1 AND status = 'live'",
        params![rule_id, now_ms()],
    )?;
    Ok(())
}

impl Store {
    pub(super) fn atomic(
        &self,
        out: &mut Out,
        f: impl FnOnce(&Store, &mut Out) -> Result<()>,
    ) -> Result<()> {
        let mark = out.mark();
        self.db.execute_batch("BEGIN IMMEDIATE")?;
        match f(self, out).and_then(|()| Ok(self.db.execute_batch("COMMIT")?)) {
            Ok(()) => Ok(()),
            Err(e) => {
                let _ = self.db.execute_batch("ROLLBACK");
                out.rewind(mark);
                Err(e)
            }
        }
    }

    fn load(&self, run: &str) -> Result<Option<Loaded>> {
        let row: Option<(String, String, String, String, Option<String>)> = self
            .db
            .query_row(
                "SELECT r.rule, r.owner, r.state, v.ast, r.workspace FROM rule_runs r
                 JOIN rule_versions v ON v.rule = r.rule AND v.version = r.version
                 WHERE r.id = ?1 AND r.status = ?2",
                params![run, RUN_LIVE],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let Some((rule_id, owner, state, ast, workspace)) = row else {
            return Ok(None);
        };
        Ok(Some(Loaded {
            id: run.to_owned(),
            rule_id,
            owner,
            rule: serde_json::from_str(&ast)?,
            state: serde_json::from_str(&state)?,
            workspace,
        }))
    }

    pub(super) fn feed(&self, run: &str, first: Feed, out: &mut Out) -> Result<()> {
        self.feed_taken(run, first, out).map(|_| ())
    }

    pub(super) fn feed_input(&self, run: &str, kind: InputKind, out: &mut Out) -> Result<()> {
        self.feed(
            run,
            Feed::Input(Input {
                at_ms: now_ms(),
                kind,
            }),
            out,
        )
    }

    fn feed_taken(&self, run: &str, first: Feed, out: &mut Out) -> Result<bool> {
        let Some(mut run) = self.load(run)? else {
            return Ok(false);
        };
        let mut taken = false;
        let mut first_input = true;
        let mut feeds = VecDeque::from([first]);
        while let Some(feed) = feeds.pop_front() {
            let is_first = std::mem::replace(&mut first_input, false);
            if run.state.finished.is_some() {
                break;
            }
            let mut needs = vec![Permission::RulesWrite];
            if let Scope::Workspace(_) = run.rule.scope {
                needs.push(Permission::RulesTeam);
            }
            for need in needs {
                if let Some(reason) = refused(&self.db, &run.owner, need)? {
                    return self.stop(&run, &reason, out).map(|()| taken);
                }
            }
            let (at, logged, (state, commands)) = match &feed {
                Feed::Input(input) => (
                    input.at_ms,
                    serde_json::to_value(input)?,
                    advance(&run.rule, &run.state, input),
                ),
                Feed::Restart(at) => (
                    *at,
                    json!({ "input": "restart", "at_ms": at }),
                    restart(&run.rule, &run.state, *at),
                ),
            };
            if commands.is_empty() && state == run.state {
                continue;
            }
            taken |= is_first;
            self.db.execute(
                "INSERT INTO rule_steps (run, n, input, commands, at)
                 VALUES (?1, (SELECT COALESCE(MAX(n), -1) + 1 FROM rule_steps WHERE run = ?1),
                         ?2, ?3, ?4)",
                params![
                    run.id,
                    logged.to_string(),
                    serde_json::to_string(&commands)?,
                    at
                ],
            )?;
            run.state = state;
            self.db.execute(
                "UPDATE rule_runs SET state = ?2, updated_at = ?3 WHERE id = ?1",
                params![run.id, serde_json::to_string(&run.state)?, now_ms()],
            )?;
            for command in &commands {
                match self.carry_out(&run, command, at, out)? {
                    Effect::Nothing => {}
                    Effect::Next(kind) => feeds.push_back(Feed::Input(Input { at_ms: at, kind })),
                    Effect::Refused(reason) => {
                        return self.stop(&run, &reason, out).map(|()| taken)
                    }
                }
            }
            out.run(self, &run.id)?;
        }
        Ok(taken)
    }

    fn stop(&self, run: &Loaded, reason: &str, out: &mut Out) -> Result<()> {
        self.db.execute(
            "UPDATE rules SET status = 'disabled', disabled_reason = ?3, disabled_by = NULL,
               updated_at = ?2
             WHERE id = ?1",
            params![run.rule_id, now_ms(), reason],
        )?;
        self.end(&run.id, "failed", Some(reason))?;
        out.changed(&self.db, &run.rule_id)?;
        out.run(self, &run.id)
    }

    fn tell_work_item_run_failed(&self, run: &Loaded, reason: &str, out: &mut Out) -> Result<()> {
        let Some(item) = run.state.work_item.as_deref() else {
            return Ok(());
        };
        let rule = run.rule.name.as_str();
        work_items::run_failed(&self.db, item, &run.id, rule, reason)?;
        let text =
            format!("Rule `{rule}` failed: {reason}. Retry with `berth rules retry {item}`.");
        let message = Message {
            channel: item,
            kind: KIND_MESSAGE,
            text: &text,
            tags: vec![],
            mentions: false,
        };
        if let Err(e) = self.rule_post(run, &format!("{}/failed", run.id), message, out) {
            tracing::warn!(run = %run.id, error = %e, "telling the Work Item's Channel a run failed did not work");
        }
        Ok(())
    }

    fn end(&self, run: &str, status: &str, reason: Option<&str>) -> Result<()> {
        self.cancel("run", run)?;
        super::place::fail_unstarted_work_of_runs(&self.db, "SELECT ?1", run)?;
        self.db.execute(
            "UPDATE rule_runs SET status = ?2, reason = ?3, updated_at = ?4 WHERE id = ?1",
            params![run, status, reason, now_ms()],
        )?;
        Ok(())
    }

    fn cancel(&self, column: &str, value: &str) -> Result<()> {
        for table in ["rule_timers", "rule_waits"] {
            self.db
                .execute(&format!("DELETE FROM {table} WHERE {column} = ?1"), [value])?;
        }
        self.db.execute(
            &format!(
                "UPDATE rule_dispatch SET status = 'cancelled', updated_at = ?2
                 WHERE {column} = ?1 AND status = 'pending'"
            ),
            params![value, now_ms()],
        )?;
        Ok(())
    }

    fn rule_post(&self, run: &Loaded, key: &str, message: Message, out: &mut Out) -> Result<i64> {
        let owner = run.owner.as_str();
        let Message {
            channel,
            kind,
            text,
            mut tags,
            mentions,
        } = message;
        let tag = vec![RULE_TAG.to_owned(), key.to_owned()];
        let posted: Option<i64> = self
            .db
            .query_row(
                "SELECT seq FROM events WHERE channel = ?1 AND instr(tags, ?2) > 0",
                params![channel, serde_json::to_string(&tag)?],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(seq) = posted {
            return Ok(seq);
        }
        let exists: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM channels WHERE key = ?1)",
            [channel],
            |r| r.get(0),
        )?;
        if !exists && refused(&self.db, owner, Permission::ChannelsCreate)?.is_none() {
            self.create_channel(channel, owner)?;
        }
        tags.push(tag);
        tags.push(cause::tag(&run.id, &run.rule_id, run.state.event.as_ref()));
        if mentions {
            for mention in self.mention_tags(channel, owner, text)? {
                if !tags.contains(&mention) {
                    tags.push(mention);
                }
            }
        }
        let event = self.post(channel, owner, kind, text, &tags)?;
        let seq = event.seq;
        out.push(event);
        Ok(seq)
    }

    fn carry_out(&self, run: &Loaded, command: &Command, at: i64, out: &mut Out) -> Result<Effect> {
        let posts = matches!(
            command,
            Command::Post { .. } | Command::Ask { .. } | Command::Card { .. }
        );
        if let Some(reason) = posts
            .then(|| refused(&self.db, &run.owner, Permission::ChannelsPost))
            .transpose()?
            .flatten()
        {
            return Ok(Effect::Refused(reason));
        }
        match command {
            Command::Post { key, channel, text } => {
                let step = step_of(key).to_owned();
                let message = Message {
                    channel,
                    kind: KIND_MESSAGE,
                    text,
                    tags: vec![],
                    mentions: true,
                };
                let posted = self.rule_post(run, key, message, out);
                return Ok(Effect::Next(match posted {
                    Ok(seq) => InputKind::StepDone {
                        step,
                        output: json!({ "channel": channel, "seq": seq }),
                    },
                    Err(e) => InputKind::StepFailed {
                        step,
                        error: e.to_string(),
                    },
                }));
            }
            Command::Ask { key, text, options } => {
                let mut tags = vec![
                    vec!["request".to_owned(), "question".to_owned()],
                    vec!["post".to_owned(), "question".to_owned()],
                    vec!["title".to_owned(), text.clone()],
                ];
                tags.extend(options.iter().map(|o| vec!["option".to_owned(), o.clone()]));
                let message = Message {
                    channel: RULES_CHANNEL,
                    kind: KIND_REQUEST,
                    text,
                    tags,
                    mentions: false,
                };
                let seq = self.rule_post(run, key, message, out)?;
                self.db.execute(
                    "INSERT OR IGNORE INTO rule_waits (key, run, step, channel, seq, options)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        key,
                        run.id,
                        step_of(key),
                        RULES_CHANNEL,
                        seq,
                        serde_json::to_string(options)?
                    ],
                )?;
            }
            Command::SetTimer { key, due_at_ms } => {
                self.db.execute(
                    "INSERT OR REPLACE INTO rule_timers (key, rule, run, step, due_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![key, run.rule_id, run.id, step_of(key), due_at_ms],
                )?;
            }
            Command::Subscribe { key, on, filter } => {
                self.db.execute(
                    "INSERT OR IGNORE INTO rule_waits (key, run, step, on_kind, filter)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        key,
                        run.id,
                        step_of(key),
                        on,
                        serde_json::to_string(filter)?
                    ],
                )?;
            }
            Command::ReplyThreads {
                key,
                threads,
                waiting,
                ..
            } if threads.is_empty() => {
                return Ok(Effect::Next(InputKind::StepDone {
                    step: step_of(key).to_owned(),
                    output: json!({ "outcome": "replied", "posted": 0, "waiting": waiting }),
                }));
            }
            Command::CreateIssues { key, .. } | Command::ReplyThreads { key, .. } => {
                let step = match command {
                    Command::CreateIssues { parent, slices, .. } => DispatchStep::CreateIssues {
                        parent: parent.clone(),
                        slices: slices.clone(),
                    },
                    Command::ReplyThreads {
                        merge_request,
                        threads,
                        waiting,
                        ..
                    } => DispatchStep::ReplyThreads {
                        merge_request: merge_request.clone(),
                        threads: threads.clone(),
                        waiting: *waiting,
                    },
                    _ => DispatchStep::Unknown,
                };
                let payload = RuleDispatch {
                    key: key.clone(),
                    step,
                    access: None,
                };
                let queued = self.db.execute(
                    "INSERT OR IGNORE INTO rule_dispatch
                     (key, run, step, owner, payload, status, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                    params![
                        key,
                        run.id,
                        step_of(key),
                        run.owner,
                        serde_json::to_string(&payload)?,
                        PENDING,
                        at
                    ],
                )?;
                if queued > 0 {
                    out.dispatch(&run.owner);
                }
            }
            Command::Dispatch { key, to, text } => {
                let elsewhere =
                    team::work_refused(&self.db, &run.rule.scope, run.workspace.as_deref())?;
                if let Some(error) = elsewhere {
                    return Ok(Effect::Next(InputKind::StepFailed {
                        step: step_of(key).to_owned(),
                        error,
                    }));
                }
                let access = match (&run.rule.scope, to) {
                    (Scope::Workspace(own), Recipient::NewAgent { .. }) => Some(DispatchAccess {
                        workspace: run.workspace.clone().unwrap_or_else(|| own.clone()),
                        rule: run.rule_id.clone(),
                        run: run.id.clone(),
                    }),
                    _ => None,
                };
                let payload = RuleDispatch {
                    key: key.clone(),
                    step: DispatchStep::SendPrompt {
                        to: to.clone(),
                        text: text.clone(),
                    },
                    access,
                };
                let queued = self.db.execute(
                    "INSERT OR IGNORE INTO rule_dispatch
                     (key, run, step, owner, payload, status, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                    params![
                        key,
                        run.id,
                        step_of(key),
                        run.owner,
                        serde_json::to_string(&payload)?,
                        PENDING,
                        at
                    ],
                )?;
                if queued > 0 {
                    out.dispatch(&run.owner);
                }
            }
            Command::Place {
                key,
                project,
                branch,
                base,
                prompt,
                harness,
                model,
                effort,
                profile,
                fallback,
                on,
                isolation,
                role,
                stage,
                semaphores,
                reaches,
            } => {
                let step = step_of(key).to_owned();
                let mut planned = match role {
                    Some(role) => Some(super::role::plan(
                        &self.db,
                        run.state.work_item.as_deref(),
                        role,
                        stage.as_deref(),
                        prompt,
                    )?),
                    None => None,
                };
                if let Some(plan) = &mut planned {
                    if matches!(on, RunOn::Machine(_)) && plan.on.as_ref() != Some(on) {
                        plan.role.resume = None;
                        plan.on = None;
                    }
                }
                let prompt = planned
                    .as_ref()
                    .map_or(prompt.as_str(), |p| p.prompt.as_str());
                let on = planned.as_ref().and_then(|p| p.on.as_ref()).unwrap_or(on);
                let elsewhere =
                    team::work_refused(&self.db, &run.rule.scope, run.workspace.as_deref())?;
                if let Some(error) = elsewhere {
                    return Ok(Effect::Next(InputKind::StepFailed { step, error }));
                }
                let team_rule = matches!(run.rule.scope, Scope::Workspace(_));
                let isolation = isolation.unwrap_or(if team_rule {
                    Isolation::Container
                } else {
                    Isolation::Host
                });
                if team_rule && isolation == Isolation::Host {
                    if let Some(reason) =
                        refused(&self.db, &run.owner, Permission::MachinesHostUnattended)?
                    {
                        return Ok(Effect::Refused(reason));
                    }
                }
                let ask = super::place::Ask {
                    project,
                    branch: branch.as_deref(),
                    base: base.as_deref(),
                    prompt,
                    harness: harness.as_deref(),
                    model: model.as_deref(),
                    effort: effort.as_deref(),
                    profile: profile.as_deref(),
                    fallback: fallback.as_deref(),
                    on,
                    isolation,
                    own_only: !team_rule && isolation == Isolation::Host,
                    role: planned.as_ref().map(|p| p.role.clone()),
                    semaphores,
                    reaches,
                };
                if let Err(e) = self.queue_placement(&run.id, &step, &run.owner, &ask, at) {
                    return Ok(Effect::Next(InputKind::StepFailed {
                        step,
                        error: format!("{e:#}"),
                    }));
                }
            }
            Command::Transition { key, from, to } => {
                let step = step_of(key).to_owned();
                let Some(item) = run.state.work_item.as_deref() else {
                    return Ok(Effect::Next(InputKind::StepFailed {
                        step,
                        error: "the run is about no Work Item".to_owned(),
                    }));
                };
                let moved = work_items::transition(&self.db, item, from, to, &run.id)?;
                return Ok(Effect::Next(match moved {
                    Ok(()) => InputKind::StepDone {
                        step,
                        output: json!({ "from": from, "to": to }),
                    },
                    Err(error) => InputKind::StepFailed { step, error },
                }));
            }
            Command::Card { key, report, stage } => {
                let step = step_of(key).to_owned();
                let failed = |error: &str| {
                    Ok(Effect::Next(InputKind::StepFailed {
                        step: step.clone(),
                        error: error.to_owned(),
                    }))
                };
                let Some(item) = run.state.work_item.clone() else {
                    return failed("the run is about no Work Item");
                };
                if !report.is_object() {
                    return failed("the `from` step holds no role report");
                }
                let text = card::render(&item, report);
                let mut tags = vec![
                    vec!["request".to_owned(), "question".to_owned()],
                    vec!["post".to_owned(), "question".to_owned()],
                    vec!["title".to_owned(), card::title(&item, report)],
                    vec!["detail".to_owned(), text.clone()],
                    vec!["card".to_owned(), item.clone()],
                ];
                if let Some(form) = card::form(report) {
                    tags.push(vec!["form".to_owned(), form]);
                }
                if let Some(title) = card::issue_title(&self.db, &item)? {
                    tags.push(vec!["issue".to_owned(), title]);
                }
                tags.extend(
                    card::OPTIONS
                        .iter()
                        .map(|o| vec!["option".to_owned(), (*o).to_owned()]),
                );
                let message = Message {
                    channel: &item,
                    kind: KIND_REQUEST,
                    text: &text,
                    tags,
                    mentions: false,
                };
                let seq = self.rule_post(run, key, message, out)?;
                let reports = super::entered::reports(&run.state);
                self.open_card(
                    &item,
                    seq,
                    (&run.owner, &run.id),
                    (stage.as_deref(), &reports),
                    report,
                    &text,
                )?;
                return Ok(Effect::Next(InputKind::StepDone {
                    step,
                    output: json!({ "channel": item, "seq": seq }),
                }));
            }
            Command::Deliver {
                key,
                agent,
                machine,
                to,
                via,
                title,
                body,
                failed,
            } => {
                let step = step_of(key).to_owned();
                let delivery = super::deliver::Delivery {
                    title: title.as_deref(),
                    body: body.as_deref(),
                    run: &run.id,
                    step: &step,
                    owner: &run.owner,
                    personal: run.rule.scope == Scope::Personal,
                    agent: agent.as_deref(),
                    machine: machine.as_deref(),
                    to: to.as_deref(),
                    via: *via,
                    failed,
                };
                match self.queue_delivery(delivery) {
                    Ok(None) => {}
                    Ok(Some(output)) => {
                        return Ok(Effect::Next(InputKind::StepDone { step, output }));
                    }
                    Err(e) => {
                        return Ok(Effect::Next(InputKind::StepFailed {
                            step,
                            error: format!("{e:#}"),
                        }));
                    }
                }
            }
            Command::Cancel { key } => self.cancel("key", key)?,
            Command::NotifyOwner { key, text } => {
                let key = format!("{key}/error");
                let message = Message {
                    channel: RULES_CHANNEL,
                    kind: KIND_MESSAGE,
                    text,
                    tags: vec![],
                    mentions: false,
                };
                if let Err(e) = self.rule_post(run, &key, message, out) {
                    tracing::warn!(run = %run.id, error = %e, "telling the owner a rule failed did not work");
                }
            }
            Command::Finish { outcome, reason } => {
                let status = serde_json::to_value(outcome)?;
                let status = status.as_str().unwrap_or("done");
                self.end(&run.id, status, reason.as_deref())?;
                if status == "failed" {
                    let reason = reason.as_deref().unwrap_or("no reason given");
                    self.tell_work_item_run_failed(run, reason, out)?;
                }
                if status == "done" {
                    if let Some(event) = super::entered::entered(&self.db, &run.id, &run.state)? {
                        self.inbound(&run.owner, event, None, out)?;
                    }
                }
            }
        }
        Ok(Effect::Nothing)
    }

    fn start_run(
        &self,
        rule_id: &str,
        version: &str,
        owner: &str,
        event: RuleEvent,
        About {
            workspace,
            work_item,
            facts,
        }: About,
        out: &mut Out,
    ) -> Result<()> {
        let id = run_id(rule_id, version, &event.id);
        let now = now_ms();
        let mut state = RunState::new(id.clone(), version.to_owned());
        state.work_item = work_item.map(str::to_owned);
        let started = self.db.execute(
            "INSERT OR IGNORE INTO rule_runs
             (id, rule, version, owner, status, state, created_at, updated_at, workspace, work_item)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?9)",
            params![
                id,
                rule_id,
                version,
                owner,
                RUN_LIVE,
                serde_json::to_string(&state)?,
                now,
                workspace,
                work_item
            ],
        )?;
        if started == 0 {
            return Ok(());
        }
        let mut event = event;
        if let Some(key) = work_item {
            work_items::run_started(&self.db, key, &id, rule_id, &event.id, &facts)?;
            if event.payload.is_object() && event.payload["moves"].is_null() {
                event.payload["moves"] = super::entered::moves(&self.db, key)?;
            }
            let lacks_reports = event.payload.is_object() && event.payload["reports"].is_null();
            if lacks_reports {
                if let Some(reports) = super::card::last_reports(&self.db, key)? {
                    event.payload["reports"] = reports;
                }
            }
        }
        let input = Input {
            at_ms: now,
            kind: InputKind::Started { event },
        };
        self.feed(&id, Feed::Input(input), out)
    }

    fn fire_schedule(&self, key: &str, rule_id: &str, due: i64, out: &mut Out) -> Result<()> {
        let now = now_ms();
        let found: Option<(String, String, String)> = self
            .db
            .query_row(
                "SELECT r.version, r.owner, v.ast FROM rules r
                 JOIN rule_versions v ON v.rule = r.id AND v.version = r.version
                 WHERE r.id = ?1 AND r.status = ?2",
                params![rule_id, LIVE],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let drop_timer = || {
            self.db
                .execute("DELETE FROM rule_timers WHERE key = ?1", [key])
        };
        let Some((version, owner, ast)) = found else {
            drop_timer()?;
            return Ok(());
        };
        let rule: Rule = serde_json::from_str(&ast)?;
        let SourceSpec::Schedule(schedule) = &rule.trigger.source else {
            drop_timer()?;
            return Ok(());
        };
        let held = self.held(rule_id, &rule, now)?;
        if held.is_some() && rule.reaction.concurrency == Concurrency::Queue {
            return Ok(());
        }
        match next_fire(schedule, due, now) {
            Some(next) => self.db.execute(
                "UPDATE rule_timers SET due_at = ?2 WHERE key = ?1",
                params![key, next],
            )?,
            None => drop_timer()?,
        };
        let event = RuleEvent {
            id: format!("{rule_id}@{due}"),
            source: Source::new("schedule", rule_id),
            at_ms: due,
            kind: "schedule.due".into(),
            payload: json!({ "run_at": due }),
        };
        if trigger_matches(&rule.trigger, &event).is_err() {
            return Ok(());
        }
        if let Some(reason) = held {
            skip::record_last(&self.db, rule_id, &event.id, &reason)?;
            return out.changed(&self.db, rule_id);
        }
        self.start_run(rule_id, &version, &owner, event, About::default(), out)
    }

    fn held_for(&self, rule_id: &str, key: &str, rule: &Rule, now: i64) -> Result<Option<String>> {
        if let Some(live) = work_items::live_run(&self.db, key)? {
            return Ok(Some(format!(
                "run {live} of Work Item `{key}` is still going"
            )));
        }
        let last: Option<i64> = self.db.query_row(
            "SELECT MAX(created_at) FROM rule_runs WHERE rule = ?1 AND work_item = ?2",
            params![rule_id, key],
            |r| r.get(0),
        )?;
        let gap = rule.trigger.min_interval.map_or(0, |span| span.millis());
        Ok(last.filter(|last| now - last < gap).map(|last| {
            format!(
                "it came {} s after the last run for `{key}`, inside the rule's min_interval of {} s",
                (now - last) / 1000,
                gap / 1000
            )
        }))
    }

    fn held(&self, rule_id: &str, rule: &Rule, now: i64) -> Result<Option<String>> {
        let (live, last): (bool, Option<i64>) = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM rule_runs WHERE rule = ?1 AND status = ?2),
                    (SELECT MAX(created_at) FROM rule_runs WHERE rule = ?1)",
            params![rule_id, RUN_LIVE],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if live {
            return Ok(Some("a run of this rule is still going".to_owned()));
        }
        let gap = min_gap_ms(rule);
        Ok(last.filter(|last| now - last < gap).map(|last| {
            format!(
                "it came {} s after the last run, inside the rule's min_interval of {} s",
                (now - last) / 1000,
                gap / 1000
            )
        }))
    }

    fn ran_on(&self, rule_id: &str, version: &str, event: &RuleEvent) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM rule_runs WHERE id = ?1)",
            [run_id(rule_id, version, &event.id)],
            |r| r.get(0),
        )?)
    }

    pub(super) fn inbound(
        &self,
        from: &str,
        event: RuleEvent,
        project: Option<&str>,
        out: &mut Out,
    ) -> Result<usize> {
        if event.kind == crate::factory::FACTORY_ACTION_EVENT {
            crate::factory::take_action(&self.db, from, &event)?;
            return Ok(0);
        }
        if event.kind == "tracker.issue_commented" {
            self.answer_from_issue(from, &event, out)?;
        }
        let workspace = match project {
            Some(project) => team::workspace_of(&self.db, project)?,
            None => None,
        };
        let team_scopes = match &workspace {
            Some(workspace) => team::scopes_seeing(&self.db, workspace)?,
            None => Vec::new(),
        };
        let waiting =
            "SELECT w.run, w.step, r.rule FROM rule_waits w JOIN rule_runs r ON r.id = w.run
             JOIN rules ru ON ru.id = r.rule WHERE w.on_kind = ?1";
        let wait_row = |r: &rusqlite::Row| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        };
        let mut waits = self.rows(
            &format!("{waiting} AND ru.scope = 'personal' AND r.owner = ?2"),
            params![event.kind, from],
            wait_row,
        )?;
        for scope in &team_scopes {
            waits.extend(self.rows(
                &format!("{waiting} AND ru.scope = ?2"),
                params![event.kind, scope],
                wait_row,
            )?);
        }
        let mut answered = HashSet::new();
        let caused_by = cause::of(&event);
        for (run, step, rule_id) in waits {
            if caused_by.as_ref().is_some_and(|cause| cause.run == run) {
                continue;
            }
            let kind = InputKind::Matched {
                step,
                event: event.clone(),
            };
            let input = Input {
                at_ms: now_ms(),
                kind,
            };
            if self.feed_taken(&run, Feed::Input(input), out)? {
                answered.insert(rule_id);
            }
        }
        let live = "SELECT r.id, r.version, v.ast, r.owner FROM rules r
             JOIN rule_versions v ON v.rule = r.id AND v.version = r.version
             WHERE r.status = ?1";
        let rule_row = |r: &rusqlite::Row| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        };
        let mut rules = self.rows(
            &format!("{live} AND r.scope = 'personal' AND r.owner = ?2"),
            params![LIVE, from],
            rule_row,
        )?;
        for scope in &team_scopes {
            rules.extend(self.rows(
                &format!("{live} AND r.scope = ?2"),
                params![LIVE, scope],
                rule_row,
            )?);
        }
        let mut started = 0;
        let mut arrived_in = HashMap::new();
        for (rule_id, version, ast, owner) in rules {
            if answered.contains(&rule_id) {
                continue;
            }
            let rule: Rule = serde_json::from_str(&ast)?;
            let other_hook = matches!(rule.trigger.source, SourceSpec::Webhook(_))
                && event.source.instance != rule_id;
            if other_hook
                || source_matches(&rule.trigger, &event).is_err()
                || self.ran_on(&rule_id, &version, &event)?
            {
                continue;
            }
            let work_item = work_item_key(&rule.trigger, &event);
            if let (SourceSpec::Blueprint(source), Some(key)) = (&rule.trigger.source, &work_item) {
                if !matches!(
                    event.kind.as_str(),
                    "tracker.issue_taken" | "forge.review_requested"
                ) && !follows_installation(&self.db, key, &owner, &source.revision)?
                {
                    continue;
                }
            }
            if rule.trigger.work_item.is_some() && work_item.is_none() {
                continue;
            }
            let state = match &work_item {
                Some(key) if !arrived_in.contains_key(key) => {
                    if event.kind == "tracker.issue_taken" {
                        work_items::reopen_closed(&self.db, key, &event.id)?;
                    }
                    let state = work_items::ensure(&self.db, key, &event.id)?;
                    arrived_in.insert(key.clone(), state.clone());
                    Some(state)
                }
                Some(key) => arrived_in.get(key).cloned(),
                None => None,
            };
            let facts = work_item.as_deref().zip(state.as_deref());
            if filter_holds(&rule.trigger, &event, facts).is_err() {
                continue;
            }
            if let Some(reason) = caused_by.as_ref().and_then(|cause| cause.refusal(&rule_id)) {
                skip::record_last(&self.db, &rule_id, &event.id, &reason)?;
                out.changed(&self.db, &rule_id)?;
                continue;
            }
            if let Some(key) = work_item
                .as_deref()
                .filter(|_| STOPS_RUN.contains(&event.kind.as_str()))
            {
                if let Some(live) = work_items::live_run(&self.db, key)? {
                    let reason = format!("{} came for Work Item `{key}`", event.kind);
                    self.end(&live, "abandoned", Some(&reason))?;
                    work_items::run_stopped(&self.db, key, &live, &event.id, &event.kind)?;
                    out.run(self, &live)?;
                }
            }
            let held = match &work_item {
                Some(key) => self.held_for(&rule_id, key, &rule, now_ms())?,
                None => self.held(&rule_id, &rule, now_ms())?,
            };
            if let Some(reason) = held {
                if let Some(key) = &work_item {
                    if let Some(live) = work_items::live_run(&self.db, key)? {
                        work_items::run_refused(&self.db, key, &live, &rule_id, &event.id)?;
                    }
                }
                skip::record_last(&self.db, &rule_id, &event.id, &reason)?;
                out.changed(&self.db, &rule_id)?;
                continue;
            }
            let from_workspace = workspace
                .as_deref()
                .filter(|_| rule.scope != Scope::Personal);
            let about = About {
                workspace: from_workspace,
                work_item: work_item.as_deref(),
                facts: crate::factory::run_facts(&rule),
            };
            self.start_run(&rule_id, &version, &owner, event.clone(), about, out)?;
            started += 1;
        }
        Ok(started)
    }

    fn answer_of(
        &self,
        owner: &str,
        channel: &str,
        seq: i64,
        options: &[String],
    ) -> Result<Option<String>> {
        let needle = serde_json::to_string(&[EVENT_TAG, &seq.to_string()])?;
        let mut st = self.db.prepare(
            "SELECT content FROM events WHERE channel = ?1 AND seq > ?2 AND kind = ?3
             AND author = ?4 AND instr(tags, ?5) > 0 ORDER BY seq",
        )?;
        let answers = st.query_map(params![channel, seq, KIND_ANSWER, owner, needle], |r| {
            r.get::<_, String>(0)
        })?;
        for answer in answers {
            if let Some(option) = chosen(options, &answer?) {
                return Ok(Some(option));
            }
        }
        Ok(None)
    }

    pub(super) fn rows<T>(
        &self,
        sql: &str,
        p: impl rusqlite::Params,
        f: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        let mut st = self.db.prepare(sql)?;
        let rows = st.query_map(p, f)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn tick(&self, first: bool, out: &mut Out) -> Result<()> {
        let now = now_ms();
        let report = |what: &str, outcome: Result<()>| {
            if let Err(e) = outcome {
                tracing::warn!(error = %e, "rules: {what} failed");
            }
        };
        if first {
            let live = self.rows(
                "SELECT id FROM rule_runs WHERE status = ?1",
                [RUN_LIVE],
                |r| r.get::<_, String>(0),
            )?;
            for run in live {
                report(
                    "resuming a run",
                    self.atomic(out, |s, out| s.feed(&run, Feed::Restart(now), out)),
                );
            }
        }
        let schedules = self.rows(
            "SELECT key, rule, due_at FROM rule_timers WHERE run IS NULL AND due_at <= ?1",
            [now],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )?;
        for (key, rule, due) in schedules {
            report(
                "a schedule",
                self.atomic(out, |s, out| s.fire_schedule(&key, &rule, due, out)),
            );
        }
        let timers = self.rows(
            "SELECT key, run, step FROM rule_timers WHERE run IS NOT NULL AND due_at <= ?1",
            [now],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )?;
        for (key, run, step) in timers {
            report(
                "a timer",
                self.atomic(out, |s, out| {
                    s.db.execute("DELETE FROM rule_timers WHERE key = ?1", [&key])?;
                    let kind = InputKind::TimerDue { step };
                    s.feed(&run, Feed::Input(Input { at_ms: now, kind }), out)
                }),
            );
        }
        let asks = self.rows(
            "SELECT w.key, w.run, w.step, w.channel, w.seq, w.options, r.owner
             FROM rule_waits w JOIN rule_runs r ON r.id = w.run WHERE w.seq IS NOT NULL",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            },
        )?;
        for (key, run, step, channel, seq, options, owner) in asks {
            let options: Vec<String> = serde_json::from_str(&options).unwrap_or_default();
            let Some(option) = self.answer_of(&owner, &channel, seq, &options)? else {
                continue;
            };
            report(
                "an answer",
                self.atomic(out, |s, out| {
                    s.db.execute("DELETE FROM rule_waits WHERE key = ?1", [&key])?;
                    let kind = InputKind::Answered { step, option };
                    s.feed(&run, Feed::Input(Input { at_ms: now, kind }), out)
                }),
            );
        }
        report("plan cards", self.settle_cards(out));
        report("approvals", self.settle_approvals(out));
        report("Hub Store proposals", self.mark_answered_proposals());
        Ok(())
    }

    fn dispatch_done(&self, owner: &str, done: &DispatchDone, out: &mut Out) -> Result<bool> {
        let row: Option<(String, String, String, String)> = self
            .db
            .query_row(
                "SELECT run, step, status, payload FROM rule_dispatch WHERE key = ?1 AND owner = ?2",
                params![done.key, owner],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((run, step, status, payload)) = row else {
            return Ok(false);
        };
        if status != PENDING {
            return Ok(true);
        }
        self.db.execute(
            "UPDATE rule_dispatch SET status = 'done', result = ?2, updated_at = ?3 WHERE key = ?1",
            params![done.key, serde_json::to_string(done)?, now_ms()],
        )?;
        let split = serde_json::from_str::<RuleDispatch>(&payload).map(|p| p.step);
        let issues = done.output.as_ref().and_then(|o| o["issues"].as_array());
        if let (Ok(DispatchStep::CreateIssues { parent, .. }), Some(issues), None) =
            (split, issues, &done.error)
        {
            work_items::split(&self.db, &parent, &run, issues)?;
        }
        let kind = match &done.error {
            Some(error) => InputKind::StepFailed {
                step,
                error: error.clone(),
            },
            None => InputKind::StepDone {
                step,
                output: done
                    .output
                    .clone()
                    .unwrap_or_else(|| json!({ "agent": done.agent })),
            },
        };
        self.feed(
            &run,
            Feed::Input(Input {
                at_ms: now_ms(),
                kind,
            }),
            out,
        )?;
        Ok(true)
    }
}

pub(crate) async fn execute(s: Shared) {
    let mut first = true;
    loop {
        let mut out = Out::default();
        let ticked = s.store.lock().unwrap().tick(first, &mut out);
        if let Err(e) = ticked {
            tracing::warn!(error = %e, "rules: a pass failed");
        }
        {
            let mut store = s.store.lock().unwrap();
            let seen = s.machines_seen.lock().unwrap();
            if let Err(e) = store.place_waiting(&seen, &mut out) {
                tracing::warn!(error = %e, "rules: placing Agents on Machines failed");
            }
        }
        first = false;
        announce(&s, out);
        crate::hub_store::settle_proposals(&s).await;
        crate::hub_store::mirror_rules(&s).await;
        crate::hub_store::mirror_to_forge(&s).await;
        tokio::time::sleep(TICK).await;
    }
}

#[derive(Deserialize)]
pub(crate) struct DispatchQuery {
    #[serde(default)]
    access: Option<u8>,
}

pub(crate) async fn dispatch(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<DispatchQuery>,
) -> Reply {
    let with_access = q.access == Some(1);
    let store = s.store.lock().unwrap();
    let m = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let rows = store
        .rows(
            "SELECT payload FROM rule_dispatch WHERE owner = ?1 AND status = ?2 ORDER BY created_at, key",
            params![m.id, PENDING],
            |r| r.get::<_, String>(0),
        )
        .map_err(Refusal::Internal)?;
    let rows: Vec<Value> = rows
        .iter()
        .filter_map(|row| serde_json::from_str::<Value>(row).ok())
        .filter(|row| with_access || row.get("access").is_none_or(Value::is_null))
        .collect();
    Ok(Json(json!(rows)))
}

#[derive(Deserialize)]
pub(crate) struct Inbound {
    #[serde(flatten)]
    event: RuleEvent,
    #[serde(default)]
    project: Option<String>,
}

pub(crate) async fn inbound(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(Inbound { event, project }): Json<Inbound>,
) -> Reply {
    let mut out = Out::default();
    let mut taken = 0;
    {
        let store = s.store.lock().unwrap();
        let m = authorize(&store, &headers, Need::Signed)?.into_member()?;
        let project = project.filter(|_| m.holds(Permission::RulesWrite));
        store
            .atomic(&mut out, |store, out| {
                taken = store.inbound(&m.id, event, project.as_deref(), out)?;
                Ok(())
            })
            .map_err(Refusal::Internal)?;
    }
    announce(&s, out);
    Ok(Json(json!({ "taken": taken })))
}

pub(crate) async fn dispatch_done(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(done): Json<DispatchDone>,
) -> Reply {
    let mut out = Out::default();
    {
        let store = s.store.lock().unwrap();
        let m = authorize(&store, &headers, Need::Signed)?.into_member()?;
        let mut found = false;
        store
            .atomic(&mut out, |store, out| {
                found = store.dispatch_done(&m.id, &done, out)?;
                Ok(())
            })
            .map_err(Refusal::Internal)?;
        if !found {
            return Err(Refusal::NotFound(format!("no prompt `{}` waits on you", done.key)).into());
        }
    }
    announce(&s, out);
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod gap_tests {
    use super::min_gap_ms;
    use berth_core::rules::parse_rule;

    fn rule(trigger: &str) -> berth_core::rules::Rule {
        let text = format!(
            "v: 1\nname: t\ntrigger: {trigger}\nreaction:\n  steps:\n    - send_prompt: {{ to: {{ agent: a }}, text: go }}\n"
        );
        parse_rule(&text).expect("valid rule")
    }

    #[test]
    fn a_schedule_waits_only_for_its_own_period_and_other_triggers_keep_the_default_gap() {
        let every_minute = rule("{ on: schedule.due, source: { schedule: { every: 1m } } }");
        assert_eq!(min_gap_ms(&every_minute), 0);
        let webhook = rule("{ on: webhook.called, source: { webhook: {} } }");
        assert_eq!(min_gap_ms(&webhook), 60_000);
        let spaced =
            rule("{ on: schedule.due, source: { schedule: { every: 1m } }, min_interval: 5m }");
        assert_eq!(min_gap_ms(&spaced), 300_000);
    }
}
