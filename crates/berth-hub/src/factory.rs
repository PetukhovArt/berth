use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use berth_core::{ModelTokens, TokenUsage};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::rights::{authorize, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, Store};
use crate::work_items::{view_rows, WorkItemView, SELECT_VIEW};

mod actions;
mod analytics;
mod outcomes;
pub(crate) use actions::{note_request, prepare, take_action};
pub use actions::{
    ChannelMessage, FactoryAction, FactoryActionKind, FactoryActor, FACTORY_ACTION_EVENT,
};
pub(crate) use analytics::run_facts;
pub use analytics::{Delivery, FailedStage};
pub use outcomes::{FactoryWatch, Merged};

const EXPORT_EVERY: Duration = Duration::from_secs(60);
const DASHBOARD_CONTRACT_VERSION: i64 = 1;
const MIN_SAMPLES_FOR_OUTLIERS: usize = 3;
const OUTLIER_FACTOR: f64 = 3.0;
const OUTLIERS_MAX: usize = 50;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FactoryItem {
    #[serde(flatten)]
    pub item: WorkItemView,
    pub owner_answers: i64,
    #[serde(default)]
    pub merged: Option<Merged>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default)]
    pub moves: BTreeMap<String, BTreeMap<String, i64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assigned: Vec<Assignment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<LatestReport>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assignment {
    role: String,
    harness: Option<String>,
    model: Option<String>,
    machine: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LatestReport {
    role: String,
    stage: Option<String>,
    agent: Option<String>,
    machine: Option<String>,
    status: Option<String>,
    tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by_model: Option<Vec<ModelTokens>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleBaseline {
    pub role: String,
    pub runs: usize,
    #[serde(default)]
    pub median_ms: Option<i64>,
    #[serde(default)]
    pub median_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outlier {
    pub key: String,
    pub run: String,
    pub role: String,
    #[serde(default)]
    pub stage: Option<String>,
    pub at: i64,
    #[serde(default)]
    pub duration_ms: Option<i64>,
    #[serde(default)]
    pub tokens: Option<u64>,
    #[serde(default)]
    pub time_over_median: Option<f64>,
    #[serde(default)]
    pub tokens_over_median: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FactoryView {
    pub items: Vec<FactoryItem>,
    pub roles: Vec<RoleBaseline>,
    pub outliers: Vec<Outlier>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deliveries: Option<Vec<Delivery>>,
    #[serde(default)]
    pub deliveries_truncated: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct RoleSample {
    key: String,
    run: String,
    at: i64,
    role: String,
    stage: Option<String>,
    status: Option<String>,
    agent: Option<String>,
    machine: Option<String>,
    duration_ms: Option<i64>,
    tokens: Option<u64>,
    outcome: String,
    stage_state: Option<String>,
    work: Option<String>,
    machine_id: Option<String>,
    parent_agent: Option<String>,
    subagent: Option<String>,
    attempt: i64,
}

pub(crate) fn total_tokens(usage: &TokenUsage) -> u64 {
    usage
        .by_model
        .iter()
        .map(|m| m.input + m.output + m.cache_read + m.cache_write_5m + m.cache_write_1h)
        .sum()
}

pub(crate) fn report_status(report: &Value) -> Option<&str> {
    report["status"]
        .as_str()
        .filter(|s| matches!(*s, "done" | "issues" | "question" | "blocked"))
}

fn samples(db: &Connection) -> Result<Vec<RoleSample>> {
    let mut st = db.prepare(
        "WITH events AS MATERIALIZED (
            SELECT key, run, n, at, detail, kind, json_extract(detail,'$.work') AS work,
                   json_extract(detail,'$.replaces') AS replaces
            FROM work_item_log WHERE kind IN ('reported','role_ended','role_failed')
         ), identities AS MATERIALIZED (
            SELECT key, json_extract(detail,'$.ended') AS ended, json_extract(detail,'$.subagent') AS child
            FROM work_item_log WHERE kind = 'role_identified'
         )
         SELECT e.key, e.run, e.at, e.detail, e.kind, w.machine,
                CASE WHEN e.kind = 'role_ended' THEN json_extract(w.result,'$.agent') END,
                ROW_NUMBER() OVER (
                  PARTITION BY e.key, e.run, json_extract(e.detail,'$.role'),
                    json_extract(e.detail,'$.stage'), json_extract(e.detail,'$.stage_state')
                  ORDER BY COALESCE(e.replaces,e.n)), id.child
         FROM events e LEFT JOIN machine_work w ON w.id = e.work AND w.run = e.run
         LEFT JOIN identities id ON id.key = e.key AND id.ended = e.n
         LEFT JOIN events later ON later.key = e.key AND later.replaces = e.n
         WHERE later.n IS NULL ORDER BY e.at, e.key, e.n",
    )?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, Option<String>>(8)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let text = |d: &Value, k: &str| d[k].as_str().map(str::to_owned);
    Ok(rows
        .into_iter()
        .filter_map(
            |(key, run, at, detail, kind, machine_id, parent_agent, attempt, child)| {
                let d: Value = serde_json::from_str(&detail?).ok()?;
                let status = report_status(&d).map(str::to_owned);
                let outcome = match (kind.as_str(), d["outcome"].as_str()) {
                    (_, Some("failed")) => "failed",
                    (_, Some("missing")) => "missing",
                    _ if status.is_some() => "reported",
                    (crate::role_follow::ROLE_ENDED, None) if d["status"].is_null() => "unknown",
                    _ => "invalid",
                };
                Some(RoleSample {
                    key,
                    run: run.unwrap_or_default(),
                    at,
                    role: text(&d, "role")?,
                    stage: text(&d, "stage"),
                    status,
                    outcome: outcome.to_owned(),
                    stage_state: text(&d, "stage_state"),
                    work: text(&d, "work"),
                    subagent: text(&d, "subagent")
                        .or_else(|| text(&d, "linked_subagent"))
                        .or(child),
                    parent_agent,
                    machine_id,
                    attempt,
                    agent: text(&d, "agent").filter(|a| !a.is_empty()),
                    machine: text(&d, "machine"),
                    duration_ms: d["duration_ms"].as_i64(),
                    tokens: d["tokens"].as_u64(),
                })
            },
        )
        .collect())
}

fn median<T: Copy + Ord>(mut values: Vec<T>) -> Option<T> {
    values.sort_unstable();
    values.get(values.len() / 2).copied()
}

fn far_from(value: Option<f64>, median: Option<f64>) -> Option<f64> {
    let factor = value? / median.filter(|m| *m > 0.0)?;
    (factor >= OUTLIER_FACTOR || factor <= 1.0 / OUTLIER_FACTOR).then_some(factor)
}

fn baselines(samples: &[RoleSample]) -> (Vec<RoleBaseline>, Vec<Outlier>) {
    let mut by_role: BTreeMap<&str, Vec<&RoleSample>> = BTreeMap::new();
    for s in samples {
        by_role.entry(&s.role).or_default().push(s);
    }
    let mut roles = Vec::new();
    let mut outliers = Vec::new();
    for (role, runs) in by_role {
        let times: Vec<i64> = runs.iter().filter_map(|s| s.duration_ms).collect();
        let tokens: Vec<u64> = runs.iter().filter_map(|s| s.tokens).collect();
        let (time_n, tokens_n) = (times.len(), tokens.len());
        let baseline = RoleBaseline {
            role: role.to_owned(),
            runs: runs.len(),
            median_ms: median(times),
            median_tokens: median(tokens),
        };
        let time_median = baseline
            .median_ms
            .filter(|_| time_n >= MIN_SAMPLES_FOR_OUTLIERS);
        let tokens_median = baseline
            .median_tokens
            .filter(|_| tokens_n >= MIN_SAMPLES_FOR_OUTLIERS);
        for s in runs {
            let time_over_median = far_from(
                s.duration_ms.map(|v| v as f64),
                time_median.map(|m| m as f64),
            );
            let tokens_over_median =
                far_from(s.tokens.map(|v| v as f64), tokens_median.map(|m| m as f64));
            if time_over_median.is_some() || tokens_over_median.is_some() {
                outliers.push(Outlier {
                    key: s.key.clone(),
                    run: s.run.clone(),
                    role: s.role.clone(),
                    stage: s.stage.clone(),
                    at: s.at,
                    duration_ms: s.duration_ms,
                    tokens: s.tokens,
                    time_over_median,
                    tokens_over_median,
                });
            }
        }
        roles.push(baseline);
    }
    outliers.sort_by_key(|o| std::cmp::Reverse(o.at));
    outliers.truncate(OUTLIERS_MAX);
    (roles, outliers)
}

fn owner_answers(db: &Connection) -> Result<BTreeMap<String, i64>> {
    let mut st =
        db.prepare("SELECT key, COUNT(*) FROM work_item_log WHERE kind = 'answered' GROUP BY key")?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
    Ok(rows)
}

fn items(db: &Connection, viewer: Option<&str>) -> Result<Vec<FactoryItem>> {
    let answers = owner_answers(db)?;
    let mut merges = outcomes::merges(db, viewer)?;
    let mut items: Vec<FactoryItem> = view_rows(db, SELECT_VIEW, [])?
        .into_iter()
        .map(|item| FactoryItem {
            owner_answers: answers.get(&item.key).copied().unwrap_or(0),
            merged: merges.remove(&item.key),
            revision: None,
            moves: BTreeMap::new(),
            assigned: Vec::new(),
            latest: None,
            item,
        })
        .collect();
    items.sort_by(|a, b| {
        b.item
            .waiting
            .cmp(&a.item.waiting)
            .then(b.item.updated_at.cmp(&a.item.updated_at))
    });
    Ok(items)
}

fn progress(db: &Connection, items: &mut [FactoryItem]) -> Result<()> {
    let mut by_key: BTreeMap<_, _> = items.iter_mut().map(|f| (f.item.key.clone(), f)).collect();
    let mut counts = db.prepare(
        "SELECT key, from_state, to_state, COUNT(*) FROM work_item_log
         WHERE kind = ?1 GROUP BY key, from_state, to_state",
    )?;
    let mut rows = counts.query([crate::work_items::MOVED])?;
    while let Some(row) = rows.next()? {
        if let Some(item) = by_key.get_mut(&row.get::<_, String>(0)?) {
            item.moves
                .entry(row.get(1)?)
                .or_default()
                .insert(row.get(2)?, row.get(3)?);
        }
    }

    let mut current = db.prepare(
        "SELECT w.key,
           (SELECT json_extract(v.ast, '$.trigger.source.blueprint.revision')
            FROM work_item_log l JOIN rule_runs r ON r.id = l.run
            JOIN rule_versions v ON v.rule = r.rule AND v.version = r.version
            WHERE l.key = w.key AND l.kind = 'run_started'
              AND json_extract(v.ast, '$.trigger.on') IN ('tracker.issue_taken','forge.review_requested')
              AND json_extract(v.ast, '$.trigger.source.blueprint.revision') IS NOT NULL
            ORDER BY l.n DESC LIMIT 1),
           (SELECT CASE WHEN l.kind != 'moved' THEN l.detail END FROM work_item_log l
            WHERE l.key = w.key AND (l.kind IN ('reported', 'role_ended', 'role_failed')
              OR (l.kind = 'moved' AND l.from_state = 'closed'))
            ORDER BY l.n DESC LIMIT 1)
         FROM work_items w",
    )?;
    let mut rows = current.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(item) = by_key.get_mut(&row.get::<_, String>(0)?) {
            item.revision = row.get(1)?;
            item.latest = row
                .get::<_, Option<String>>(2)?
                .and_then(|d| serde_json::from_str(&d).ok());
        }
    }

    let mut placements = db.prepare(
        "SELECT r.work_item, json_extract(m.payload, '$.role.role'),
                json_extract(m.payload, '$.harness'), json_extract(m.payload, '$.model'), m.machine
         FROM machine_work m JOIN rule_runs r ON r.id = m.run
         WHERE r.status = 'live' AND r.work_item IS NOT NULL AND m.status = 'pending'
           AND json_extract(m.payload, '$.role.role') IS NOT NULL ORDER BY m.created_at, m.id",
    )?;
    let mut rows = placements.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(item) = by_key.get_mut(&row.get::<_, String>(0)?) {
            item.assigned.push(Assignment {
                role: row.get(1)?,
                harness: row.get(2)?,
                model: row.get(3)?,
                machine: row.get(4)?,
            });
        }
    }
    Ok(())
}

fn factory_view(store: &Store, viewer: &str) -> Result<FactoryView> {
    let db = &store.db;
    let samples = samples(db)?;
    let (roles, outliers) = baselines(&samples);
    let mut items = items(db, Some(viewer))?;
    progress(db, &mut items)?;
    let (deliveries, deliveries_truncated) =
        analytics::deliveries(db, viewer, &samples, store.personal_hub)?;
    Ok(FactoryView {
        items,
        roles,
        outliers,
        deliveries: Some(deliveries),
        deliveries_truncated,
    })
}

pub(crate) async fn view(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let store = s.store.lock().unwrap();
    let viewer = authorize(&store, &headers, Permission::RulesWrite)?;
    let view = factory_view(&store, viewer.actor().0).map_err(Refusal::Internal)?;
    Ok(Json(json!(view)))
}

type LogRow = (
    String,
    i64,
    i64,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);
type RunRow = (
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    i64,
    i64,
);

struct DashboardCopy {
    items: Vec<FactoryItem>,
    log: Vec<LogRow>,
    samples: Vec<RoleSample>,
    runs: Vec<RunRow>,
}

fn changes_since_last_export(db: &Connection) -> Result<(i64, i64, i64)> {
    Ok(db.query_row(
        "SELECT (SELECT COUNT(*) FROM work_item_log), (SELECT COALESCE(MAX(at), 0) FROM work_item_log),
                (SELECT COALESCE(MAX(updated_at), 0) FROM rule_runs)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?)
}

fn read_copy(db: &Connection) -> Result<DashboardCopy> {
    let mut st = db.prepare(
        "SELECT key, n, at, kind, from_state, to_state, run, detail FROM work_item_log ORDER BY key, n",
    )?;
    let log = st
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<LogRow>>>()?;
    let mut st = db.prepare(
        "SELECT id, rule, status, state, reason, work_item, created_at, updated_at FROM rule_runs
         WHERE work_item IS NOT NULL ORDER BY created_at",
    )?;
    let runs = st
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<RunRow>>>()?;
    Ok(DashboardCopy {
        items: items(db, None)?,
        log,
        samples: samples(db)?,
        runs,
    })
}

const COPY_TABLES: &str = "
    CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
    CREATE TABLE work_items (
      key TEXT PRIMARY KEY, state TEXT NOT NULL, created_at INTEGER NOT NULL,
      updated_at INTEGER NOT NULL, waiting INTEGER NOT NULL, waiting_for TEXT, live_run TEXT,
      owner_answers INTEGER NOT NULL);
    CREATE TABLE work_item_log (
      key TEXT NOT NULL, n INTEGER NOT NULL, at INTEGER NOT NULL, kind TEXT NOT NULL,
      from_state TEXT, to_state TEXT, run TEXT, detail TEXT, PRIMARY KEY (key, n));
    CREATE TABLE factory_merges (
      key TEXT PRIMARY KEY, run TEXT NOT NULL, project TEXT NOT NULL, forge TEXT NOT NULL,
      number INTEGER NOT NULL, merged_at INTEGER NOT NULL);
    CREATE TABLE role_runs (
      key TEXT NOT NULL, run TEXT NOT NULL, at INTEGER NOT NULL, role TEXT NOT NULL, stage TEXT,
      status TEXT, agent TEXT, machine TEXT, duration_ms INTEGER, tokens INTEGER,
      outcome TEXT, stage_state TEXT, work TEXT, machine_id TEXT, parent_agent TEXT,
      subagent TEXT, attempt INTEGER);
    CREATE TABLE rule_runs (
      id TEXT PRIMARY KEY, rule TEXT NOT NULL, status TEXT NOT NULL, state TEXT NOT NULL,
      reason TEXT, work_item TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);";

fn write_copy(path: &Path, copy: &DashboardCopy) -> Result<()> {
    let _ = std::fs::remove_file(path);
    let mut db = Connection::open(path)?;
    db.execute_batch(COPY_TABLES)?;
    let tx = db.transaction()?;
    tx.execute(
        "INSERT INTO meta (key, value) VALUES ('contract', ?1), ('exported_at', ?2)",
        params![DASHBOARD_CONTRACT_VERSION.to_string(), now_ms().to_string()],
    )?;
    for f in &copy.items {
        let i = &f.item;
        if let Some(m) = &f.merged {
            tx.execute(
                "INSERT INTO factory_merges VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    i.key,
                    m.run,
                    m.project,
                    json!(m.forge).as_str(),
                    m.number,
                    m.merged_at
                ],
            )?;
        }
        tx.execute(
            "INSERT INTO work_items VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                i.key,
                i.state,
                i.created_at,
                i.updated_at,
                i.waiting,
                i.waiting_for,
                i.live_run,
                f.owner_answers
            ],
        )?;
    }
    for r in &copy.log {
        tx.execute(
            "INSERT INTO work_item_log VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![r.0, r.1, r.2, r.3, r.4, r.5, r.6, r.7],
        )?;
    }
    for s in &copy.samples {
        tx.execute(
            "INSERT INTO role_runs VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                s.key,
                s.run,
                s.at,
                s.role,
                s.stage,
                s.status,
                s.agent,
                s.machine,
                s.duration_ms,
                s.tokens.map(|t| t as i64),
                s.outcome, s.stage_state, s.work, s.machine_id, s.parent_agent, s.subagent, s.attempt
            ],
        )?;
    }
    for r in &copy.runs {
        tx.execute(
            "INSERT INTO rule_runs VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![r.0, r.1, r.2, r.3, r.4, r.5, r.6, r.7],
        )?;
    }
    tx.commit()?;
    db.close().map_err(|(_, e)| e)?;
    Ok(())
}

pub(crate) fn copy_path(db: &Path) -> PathBuf {
    let stem = db
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "hub".to_owned());
    db.with_file_name(format!("{stem}.factory.db"))
}

fn set_readonly(path: &Path, readonly: bool) -> std::io::Result<()> {
    let mut perms = std::fs::metadata(path)?.permissions();
    #[allow(
        clippy::permissions_set_readonly_false,
        reason = "the hub replaces its own read-only dashboard copy"
    )]
    perms.set_readonly(readonly);
    std::fs::set_permissions(path, perms)
}

pub(crate) fn export_read_only_copy(db: &Connection, to: &Path) -> Result<()> {
    let copy = read_copy(db)?;
    let fresh = to.with_extension("db.new");
    write_copy(&fresh, &copy)?;
    if to.exists() {
        set_readonly(to, false)?;
    }
    std::fs::rename(&fresh, to)?;
    set_readonly(to, true)?;
    Ok(())
}

pub(crate) async fn export(state: Shared, db: PathBuf) {
    let to = copy_path(&db);
    let mut exported = None;
    loop {
        let done = {
            let store = state.store.lock().unwrap();
            match changes_since_last_export(&store.db) {
                Ok(now) if exported == Some(now) && to.exists() => Ok(None),
                Ok(now) => export_read_only_copy(&store.db, &to).map(|()| Some(now)),
                Err(e) => Err(e),
            }
        };
        match done {
            Ok(Some(now)) => exported = Some(now),
            Ok(None) => {}
            Err(e) => {
                tracing::debug!(error = %e, path = %to.display(), "exporting the factory copy failed")
            }
        }
        tokio::time::sleep(EXPORT_EVERY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(role: &str, duration_ms: i64, tokens: u64) -> RoleSample {
        RoleSample {
            key: format!("k{duration_ms}"),
            run: format!("r{duration_ms}"),
            at: duration_ms,
            role: role.to_owned(),
            stage: None,
            status: Some("done".to_owned()),
            agent: None,
            machine: None,
            duration_ms: Some(duration_ms),
            tokens: Some(tokens),
            ..Default::default()
        }
    }

    #[test]
    fn a_run_three_times_off_its_roles_median_is_an_outlier() {
        let runs = vec![
            sample("triage", 1_000, 100),
            sample("triage", 1_100, 110),
            sample("triage", 900, 90),
            sample("triage", 9_000, 105),
            sample("planner", 50_000, 10),
        ];
        let (roles, outliers) = baselines(&runs);
        assert_eq!(roles.len(), 2);
        let triage = roles.iter().find(|r| r.role == "triage").unwrap();
        assert_eq!(triage.median_ms, Some(1_100));
        assert_eq!(outliers.len(), 1, "{outliers:?}");
        assert_eq!(outliers[0].run, "r9000");
        assert!(outliers[0].tokens_over_median.is_none());
    }
}
