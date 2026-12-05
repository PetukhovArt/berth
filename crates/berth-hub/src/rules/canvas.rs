use anyhow::Result;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use berth_core::rules::decide::{RunOutcome, RunState};
use berth_core::rules::{progress, to_yaml, Rule, StepProgress};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{row_view, RuleView, SELECT_VIEW};
use crate::org::{OrgChange, OrgProposal, OrgView, ProposalStatus};
use crate::rights::{authorize, Member, Need, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::Store;

pub const CANVAS_RUNS: usize = 5;
const CANVAS_RUNS_MAX: usize = 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleCanvas {
    pub org: OrgView,
    #[serde(default)]
    pub rules: Vec<CanvasRule>,
    #[serde(default)]
    pub proposals: Vec<OrgProposal>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanvasRule {
    #[serde(flatten)]
    pub rule: RuleView,
    #[serde(default)]
    pub yaml: String,
    #[serde(default)]
    pub runs: Vec<RunView>,
    #[serde(default)]
    pub waiting: Option<WaitingVersion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingVersion {
    pub version: String,
    pub agent: String,
    pub channel: String,
    pub seq: i64,
    pub title: String,
    #[serde(default)]
    pub diff: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunView {
    pub id: String,
    pub version: String,
    pub status: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub workspace: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub event: Option<RunEvent>,
    #[serde(default)]
    pub steps: Vec<StepProgress>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunEvent {
    pub kind: String,
    pub at_ms: i64,
}

fn yaml_of(ast: &Value) -> String {
    serde_json::from_value::<Rule>(ast.clone())
        .map(|rule| to_yaml(&rule))
        .unwrap_or_default()
}

fn ended(status: &str) -> Option<RunOutcome> {
    serde_json::from_value(Value::String(status.to_owned())).ok()
}

const SELECT_RUN: &str =
    "SELECT r.id, r.version, r.status, r.reason, r.workspace, r.created_at, r.updated_at,
       r.state, v.ast
     FROM rule_runs r LEFT JOIN rule_versions v ON v.rule = r.rule AND v.version = r.version";

type RunRow = (RunView, String, Option<String>);

fn run_row(r: &rusqlite::Row) -> rusqlite::Result<RunRow> {
    let run = RunView {
        id: r.get(0)?,
        version: r.get(1)?,
        status: r.get(2)?,
        reason: r.get(3)?,
        workspace: r.get(4)?,
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
        event: None,
        steps: Vec::new(),
    };
    Ok((run, r.get(7)?, r.get(8)?))
}

fn with_steps((mut run, state, ast): RunRow) -> RunView {
    let state: Option<RunState> = serde_json::from_str(&state).ok();
    let version: Option<Rule> = ast.and_then(|ast| serde_json::from_str(&ast).ok());
    if let Some(state) = &state {
        run.event = state.event.as_ref().map(|e| RunEvent {
            kind: e.kind.clone(),
            at_ms: e.at_ms,
        });
        if let Some(rule) = &version {
            run.steps = progress(rule, state, ended(&run.status));
        }
    }
    run
}

impl Store {
    fn rules_seen_by(&self, m: &Member) -> Result<Vec<RuleView>> {
        let mut st = self.db.prepare(&format!(
            "{SELECT_VIEW} WHERE r.owner = ?1 OR (?2 AND r.scope LIKE 'workspace:%')
             ORDER BY r.name, r.id"
        ))?;
        let rows = st.query_map(params![m.id, m.holds(Permission::RulesRead)], row_view)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn last_runs(&self, rule: &str, limit: usize) -> Result<Vec<RunView>> {
        let rows = self.rows(
            &format!("{SELECT_RUN} WHERE r.rule = ?1 ORDER BY r.created_at DESC, r.id LIMIT ?2"),
            params![rule, limit as i64],
            run_row,
        )?;
        Ok(rows.into_iter().map(with_steps).collect())
    }

    pub(super) fn run_view(&self, run: &str) -> Result<Option<RunView>> {
        let rows = self.rows(&format!("{SELECT_RUN} WHERE r.id = ?1"), [run], run_row)?;
        Ok(rows.into_iter().map(with_steps).next())
    }

    fn open_proposals(&self) -> Result<Vec<OrgProposal>> {
        let rows = self.rows(
            "SELECT id, author, created_at, map FROM org_proposals WHERE status = 'open'
             ORDER BY created_at DESC, id",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, author, created_at, map)| {
                let changes: Vec<OrgChange> = serde_json::from_str(&map).ok()?;
                Some(OrgProposal {
                    id,
                    author,
                    created_at,
                    status: ProposalStatus::Open,
                    changes,
                })
            })
            .collect())
    }

    fn rule_canvas(&self, m: &Member, runs: usize) -> Result<RuleCanvas> {
        let mut rules = Vec::new();
        for rule in self.rules_seen_by(m)? {
            let waiting = if rule.owner == m.id {
                self.waiting_version(&rule.id)?
            } else {
                None
            };
            rules.push(CanvasRule {
                yaml: yaml_of(&rule.ast),
                runs: self.last_runs(&rule.id, runs)?,
                waiting,
                rule,
            });
        }
        Ok(RuleCanvas {
            org: self.org_view()?,
            rules,
            proposals: self.open_proposals()?,
        })
    }
}

#[derive(Deserialize)]
pub(crate) struct CanvasQuery {
    #[serde(default)]
    runs: Option<usize>,
}

pub(crate) async fn view(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<CanvasQuery>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let m = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let runs = q.runs.unwrap_or(CANVAS_RUNS).min(CANVAS_RUNS_MAX);
    let canvas = store.rule_canvas(&m, runs).map_err(Refusal::Internal)?;
    Ok(Json(json!(canvas)))
}
