use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::Result;
use berth_core::rules::filter::WORK_ITEM_NEW;
use berth_core::rules::{Rule, SourceSpec, Step};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::actions::{recorded_since, FactoryAction, FactoryActionKind, FactoryActor, ACTION};
use super::{outcomes, RoleSample};
use crate::role_follow::{ROLE_ENDED, ROLE_STARTED};
use crate::work_items::{self, ANSWERED, MOVED, REPORTED, ROLE_FAILED, RUN_STARTED};

const DELIVERIES_MAX: usize = 500;
const SINGLE: &str = "single";
const PER_STAGE: &str = "per_stage";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailedStage {
    pub stage: Option<String>,
    pub role: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Delivery {
    pub key: String,
    pub run: String,
    pub started_at: i64,
    pub merged_at: Option<i64>,
    pub state: String,
    pub profile: Option<String>,
    pub mode: Option<String>,
    pub owner_answers: Option<i64>,
    pub interventions: Option<i64>,
    pub interventions_gap: Option<String>,
    pub recorded_interventions: i64,
    pub automatic_retries: i64,
    pub first_pass: Option<bool>,
    pub first_pass_gap: Option<String>,
    pub rework: Option<i64>,
    pub failed_stages: Vec<FailedStage>,
    pub tokens: Option<u64>,
}

struct Intake {
    key: String,
    run: String,
    rule: String,
    version: String,
    owner: String,
    at: i64,
    from: i64,
    until: Option<i64>,
    merged_at: Option<i64>,
}

struct Entry {
    n: i64,
    kind: String,
    from: Option<String>,
    to: Option<String>,
    run: Option<String>,
    detail: Value,
}

struct Run {
    owner: String,
    live: bool,
    returned: bool,
}

fn intakes(db: &Connection, viewer: &str) -> Result<Vec<Intake>> {
    let mut st = db.prepare(
        "WITH triggers AS MATERIALIZED (
           SELECT rule, version, json_extract(ast, '$.trigger.on') AS kind FROM rule_versions)
         SELECT l.key, l.run, r.rule, r.version, r.owner, l.at, l.n,
                (SELECT MIN(m.n) FROM work_item_log m WHERE m.key = l.key AND m.n > l.n
                   AND m.kind = 'moved' AND m.from_state = 'closed')
         FROM work_item_log l JOIN rule_runs r ON r.id = l.run
         LEFT JOIN triggers t ON t.rule = r.rule AND t.version = r.version
         WHERE l.kind = 'run_started'
           AND COALESCE(t.kind, json_extract(r.state, '$.event.kind')) = 'tracker.issue_taken'
         ORDER BY l.key, l.n",
    )?;
    let mut found = st
        .query_map([], |r| {
            Ok(Intake {
                key: r.get(0)?,
                run: r.get(1)?,
                rule: r.get(2)?,
                version: r.get(3)?,
                owner: r.get(4)?,
                at: r.get(5)?,
                from: r.get(6)?,
                until: r.get(7)?,
                merged_at: None,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for i in 1..found.len() {
        let (before, after) = found.split_at_mut(i);
        let (earlier, next) = (&mut before[i - 1], &after[0]);
        if earlier.key == next.key {
            earlier.until = Some(earlier.until.map_or(next.from, |n| n.min(next.from)));
        }
    }
    found.retain(|i| i.owner == viewer);
    Ok(found)
}

pub(super) fn intake_runs(db: &Connection, owner: &str, key: &str) -> Result<Vec<String>> {
    let of_key = intakes(db, owner)?.into_iter().filter(|i| i.key == key);
    Ok(of_key.map(|i| i.run).collect())
}

fn entries(db: &Connection, intake: &Intake) -> Result<Vec<Entry>> {
    let mut st = db.prepare_cached(
        "SELECT n, kind, from_state, to_state, run, detail FROM work_item_log
         WHERE key = ?1 AND n >= ?2 AND (?3 IS NULL OR n < ?3) ORDER BY n",
    )?;
    let rows = st.query_map(params![intake.key, intake.from, intake.until], |r| {
        Ok(Entry {
            n: r.get(0)?,
            kind: r.get(1)?,
            from: r.get(2)?,
            to: r.get(3)?,
            run: r.get(4)?,
            detail: r
                .get::<_, Option<String>>(5)?
                .and_then(|d| serde_json::from_str(&d).ok())
                .unwrap_or(Value::Null),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn queued_again_by_berth(id: &str, run: &str, step: &str) -> bool {
    id.split_once(&format!("{run}-{step}"))
        .map(|(_, attempt)| attempt.strip_prefix("-retry").unwrap_or(attempt))
        .is_some_and(|attempt| attempt.contains('-'))
}

#[derive(Default)]
struct Placed {
    automatic_retries: i64,
    unsettled: bool,
    sessions: Vec<Option<bool>>,
}

fn placed_by_run(db: &Connection) -> Result<HashMap<String, Placed>> {
    let mut st = db.prepare(
        "SELECT id, run, step, status IN ('pending', 'unplaced'),
                json_extract(result, '$.agent') IS NOT NULL,
                json_extract(result, '$.prompts_observed')
         FROM machine_work WHERE run IS NOT NULL AND step IS NOT NULL",
    )?;
    let mut rows = st.query([])?;
    let mut by_run: HashMap<String, Placed> = HashMap::new();
    while let Some(row) = rows.next()? {
        let (id, run, step): (String, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
        let again = queued_again_by_berth(&id, &run, &step);
        let placed = by_run.entry(run).or_default();
        placed.automatic_retries += i64::from(again);
        placed.unsettled |= row.get::<_, bool>(3)?;
        if row.get(4)? {
            placed.sessions.push(row.get(5)?);
        }
    }
    Ok(by_run)
}

fn actions(db: &Connection, key: &str) -> Result<Vec<(String, FactoryAction)>> {
    let mut st = db.prepare_cached(
        "SELECT run, detail FROM work_item_log WHERE key = ?1 AND kind = ?2 ORDER BY n",
    )?;
    let rows = st
        .query_map([key, ACTION], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(run, detail)| Some((run, serde_json::from_str(&detail).ok()?)))
        .collect())
}

const SESSION_UNOBSERVABLE: &str = "session_unobservable";
const NOT_RECORDED: &str = "not_recorded";

fn interventions_gap(
    placed: &[&Placed],
    actions: &[FactoryAction],
    recorded_from_start: bool,
) -> Option<&'static str> {
    let sessions = || placed.iter().flat_map(|p| &p.sessions);
    if sessions().any(|observed| *observed == Some(false))
        || actions
            .iter()
            .any(|a| a.kind == FactoryActionKind::Unobserved)
    {
        Some(SESSION_UNOBSERVABLE)
    } else if !recorded_from_start
        || sessions().next().is_none()
        || sessions().any(Option::is_none)
        || placed.iter().any(|p| p.unsettled)
    {
        Some(NOT_RECORDED)
    } else if actions
        .iter()
        .any(|a| a.unprompted() && a.actor == FactoryActor::Unknown)
    {
        Some("actor_unknown")
    } else {
        None
    }
}

fn run_of(db: &Connection, run: &str) -> Result<Option<Run>> {
    let mut st = db.prepare_cached(
        "SELECT owner, status = 'live', json_extract(state, '$.event.kind') = 'forge.returned'
         FROM rule_runs WHERE id = ?1",
    )?;
    Ok(st
        .query_row([run], |r| {
            Ok(Run {
                owner: r.get(0)?,
                live: r.get(1)?,
                returned: r.get::<_, Option<bool>>(2)?.unwrap_or(false),
            })
        })
        .optional()?)
}

fn asked_answers(db: &Connection, run: &str) -> Result<i64> {
    let mut st = db.prepare_cached(
        "SELECT COUNT(*) FROM rule_steps
         WHERE run = ?1 AND json_extract(input, '$.input') = 'answered'",
    )?;
    Ok(st.query_row([run], |r| r.get(0))?)
}

fn mode_of(rule: &Rule) -> Option<&'static str> {
    let follows = |step: &Step| matches!(step, Step::RunAgent(run) if run.follow_roles.is_some());
    if rule.reaction.steps.iter().any(follows) {
        return Some(SINGLE);
    }
    matches!(rule.trigger.source, SourceSpec::Blueprint(_)).then_some(PER_STAGE)
}

pub(crate) fn run_facts(rule: &Rule) -> Value {
    let mut facts = json!({});
    if let Some(mode) = mode_of(rule) {
        facts["mode"] = json!(mode);
    }
    if let SourceSpec::Blueprint(source) = &rule.trigger.source {
        if let Some(profile) = &source.profile {
            facts["profile"] = json!(profile);
        }
    }
    facts
}

fn installed_mode(db: &Connection, intake: &Intake) -> Result<Option<&'static str>> {
    let ast: Option<String> = db
        .query_row(
            "SELECT ast FROM rule_versions WHERE rule = ?1 AND version = ?2",
            params![intake.rule, intake.version],
            |r| r.get(0),
        )
        .optional()?;
    Ok(ast
        .and_then(|ast| serde_json::from_str::<Rule>(&ast).ok())
        .and_then(|rule| mode_of(&rule)))
}

fn seen_mode(log: &[Entry]) -> Option<&'static str> {
    let has = |kinds: [&str; 2]| log.iter().any(|e| kinds.contains(&e.kind.as_str()));
    match (
        has([ROLE_STARTED, ROLE_ENDED]),
        has([REPORTED, ROLE_FAILED]),
    ) {
        (true, false) => Some(SINGLE),
        (false, true) => Some(PER_STAGE),
        _ => None,
    }
}

fn first_visit<'a>(visited: &mut Vec<&'a str>, state: &'a str) -> usize {
    let seen = visited.iter().position(|known| *known == state);
    seen.unwrap_or_else(|| {
        visited.push(state);
        visited.len() - 1
    })
}

fn entered_a_state_again(log: &[Entry]) -> bool {
    let mut visited = BTreeSet::new();
    log.iter().filter(|e| e.kind == MOVED).any(|moved| {
        visited.extend(moved.from.as_deref());
        moved.to.as_deref().is_some_and(|to| !visited.insert(to))
    })
}

fn rework(log: &[Entry]) -> Option<i64> {
    let mut visited = Vec::new();
    let mut returns = None;
    for moved in log.iter().filter(|e| e.kind == MOVED) {
        let left = moved.from.as_deref().map(|s| first_visit(&mut visited, s));
        let entered = moved.to.as_deref().map(|s| first_visit(&mut visited, s));
        let returned = matches!((left, entered), (Some(left), Some(entered)) if entered < left);
        *returns.get_or_insert(0) += i64::from(returned);
    }
    returns
}

fn failed_stages(results: &[&RoleSample]) -> Vec<FailedStage> {
    let mut counts: BTreeMap<(Option<String>, String), i64> = BTreeMap::new();
    for r in results {
        if matches!(r.status.as_deref(), Some("issues" | "blocked")) {
            let stage = r.stage.clone().or_else(|| r.stage_state.clone());
            *counts.entry((stage, r.role.clone())).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .map(|((stage, role), count)| FailedStage { stage, role, count })
        .collect()
}

fn tokens_of_separate_agents(results: &[&RoleSample], of_key: &[&RoleSample]) -> Option<u64> {
    let mut agents = HashSet::new();
    let mut total = None;
    for r in results {
        let agent = r.agent.as_deref()?;
        let resumed = of_key
            .iter()
            .any(|o| o.run != r.run && o.at <= r.at && o.agent.as_deref() == Some(agent));
        if resumed || !agents.insert(agent) {
            return None;
        }
        total = Some(total.unwrap_or(0u64).checked_add(r.tokens?)?);
    }
    total
}

fn role_gap(log: &[Entry], results: &[&RoleSample], live: bool) -> Option<&'static str> {
    let of = |kind: &'static str| log.iter().filter(move |e| e.kind == kind);
    let ended: HashSet<i64> = of(ROLE_ENDED)
        .filter_map(|e| e.detail["started"].as_i64())
        .collect();
    let no_report = |(i, r): (usize, &&RoleSample)| {
        r.status.is_none()
            && !results[i + 1..].iter().any(|later| {
                later.status.is_some()
                    && later.role == r.role
                    && later.stage == r.stage
                    && later.stage_state == r.stage_state
            })
    };
    if results.is_empty() {
        Some("no_role_reports")
    } else if of(ROLE_ENDED).any(|e| e.detail["ambiguous"] == true) {
        Some("role_ambiguous")
    } else if live || of(ROLE_STARTED).any(|e| !ended.contains(&e.n)) {
        Some("role_unfinished")
    } else if results.iter().enumerate().any(no_report) {
        Some("role_report_missing")
    } else if of(MOVED).next().is_none() {
        Some("no_state_history")
    } else {
        None
    }
}

fn delivery(
    db: &Connection,
    intake: Intake,
    of_key: &[&RoleSample],
    placed: &HashMap<String, Placed>,
    recorded_since: i64,
    merges_observed: bool,
) -> Result<Delivery> {
    let log = entries(db, &intake)?;
    let mut runs = BTreeMap::new();
    for id in log
        .iter()
        .filter(|e| e.kind == RUN_STARTED)
        .filter_map(|e| e.run.as_deref())
    {
        if let Some(run) = run_of(db, id)?.filter(|r| r.owner == intake.owner) {
            runs.insert(id, run);
        }
    }
    let results: Vec<&RoleSample> = of_key
        .iter()
        .filter(|s| runs.contains_key(s.run.as_str()))
        .copied()
        .collect();
    let answers = || log.iter().filter(|e| e.kind == ANSWERED);
    let mut owner_answers = answers().count() as i64;
    for run in runs.keys() {
        owner_answers += asked_answers(db, run)?;
    }
    let rework = rework(&log);
    let failed_stages = failed_stages(&results);
    let sent_back = entered_a_state_again(&log)
        || !failed_stages.is_empty()
        || answers().any(|e| e.detail["approved"] == false)
        || runs.values().any(|r| r.returned);
    let gap = match intake.merged_at {
        None if !merges_observed => Some("merge_not_observable"),
        None => Some("not_merged"),
        Some(_) if sent_back => None,
        Some(_) => role_gap(&log, &results, runs.values().any(|r| r.live)),
    };
    let state = match intake.until {
        None => work_items::state(db, &intake.key)?,
        Some(_) => log
            .iter()
            .rev()
            .find(|e| e.kind == MOVED)
            .and_then(|e| e.to.clone()),
    };
    let started = &log[0].detail;
    let mode = match started["mode"].as_str() {
        Some(mode) => Some(mode),
        None => installed_mode(db, &intake)?.or_else(|| seen_mode(&log)),
    };
    let placed: Vec<&Placed> = runs.keys().filter_map(|run| placed.get(*run)).collect();
    let actions: Vec<FactoryAction> = actions(db, &intake.key)?
        .into_iter()
        .filter(|(run, _)| runs.contains_key(run.as_str()))
        .map(|(_, action)| action)
        .collect();
    let by_owner = |a: &&FactoryAction| a.actor == FactoryActor::Owner;
    owner_answers += actions
        .iter()
        .filter(by_owner)
        .filter(|a| !a.unprompted())
        .count() as i64;
    let recorded_interventions = actions
        .iter()
        .filter(by_owner)
        .filter(|a| a.unprompted())
        .count() as i64;
    let interventions_gap = interventions_gap(&placed, &actions, intake.at >= recorded_since);
    let answers_are_known = !matches!(interventions_gap, Some(SESSION_UNOBSERVABLE | NOT_RECORDED))
        && !actions
            .iter()
            .any(|a| !a.unprompted() && a.actor == FactoryActor::Unknown);
    Ok(Delivery {
        state: state.unwrap_or_else(|| WORK_ITEM_NEW.to_owned()),
        profile: started["profile"].as_str().map(str::to_owned),
        mode: mode.map(str::to_owned),
        owner_answers: answers_are_known.then_some(owner_answers),
        interventions: interventions_gap
            .is_none()
            .then_some(recorded_interventions),
        interventions_gap: interventions_gap.map(str::to_owned),
        recorded_interventions,
        automatic_retries: placed.iter().map(|p| p.automatic_retries).sum(),
        first_pass: gap.is_none().then_some(!sent_back),
        first_pass_gap: gap.map(str::to_owned),
        rework,
        failed_stages,
        tokens: tokens_of_separate_agents(&results, of_key),
        key: intake.key,
        run: intake.run,
        started_at: intake.at,
        merged_at: intake.merged_at,
    })
}

pub(super) fn deliveries(
    db: &Connection,
    viewer: &str,
    samples: &[RoleSample],
    merges_observed: bool,
) -> Result<(Vec<Delivery>, bool)> {
    let mut merged = outcomes::confirmed(db, viewer)?;
    let mut found = intakes(db, viewer)?;
    for intake in &mut found {
        intake.merged_at = merged.remove(&intake.run).map(|m| m.merged_at);
    }
    found.sort_by(|a, b| {
        let anchor = |i: &Intake| i.merged_at.unwrap_or(i.at);
        anchor(b)
            .cmp(&anchor(a))
            .then_with(|| a.key.cmp(&b.key))
            .then_with(|| b.from.cmp(&a.from))
    });
    let truncated = found.len() > DELIVERIES_MAX;
    found.truncate(DELIVERIES_MAX);
    let mut by_key: HashMap<&str, Vec<&RoleSample>> = HashMap::new();
    for sample in samples {
        by_key.entry(&sample.key).or_default().push(sample);
    }
    let placed = placed_by_run(db)?;
    let since = recorded_since(db)?;
    let rows = found
        .into_iter()
        .map(|intake| {
            let of_key = by_key
                .get(intake.key.as_str())
                .map_or(&[][..], Vec::as_slice);
            delivery(db, intake, of_key, &placed, since, merges_observed)
        })
        .collect::<Result<_>>()?;
    Ok((rows, truncated))
}
