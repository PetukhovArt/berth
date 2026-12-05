use super::{accounts, word};
use crate::rights::{authorize, Member, Need, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, Store};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use berth_core::model_access::{cost, ModelRates};
use berth_core::protocol::{ModelTokens, TokenUsage};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;

pub const USAGE_MODELS_MAX: usize = 16;
pub const USAGE_SESSIONS_PER_LEASE_MAX: i64 = 256;
const MODEL_NAME_MAX: usize = 128;
const SESSION_HASH_MIN: usize = 16;
const SESSION_HASH_MAX: usize = 128;
const BUCKET_MAX: u64 = 1_000_000_000_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageReport {
    pub lease: String,
    pub session: String,
    pub by_model: Vec<ModelTokens>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UsageGroup {
    #[default]
    Account,
    Rule,
    Workspace,
    Member,
}

impl UsageGroup {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::Rule => "rule",
            Self::Workspace => "workspace",
            Self::Member => "member",
        }
    }

    fn lease_column(self) -> &'static str {
        match self {
            Self::Account => "l.account",
            Self::Rule => "l.rule",
            Self::Workspace => "l.workspace",
            Self::Member => "l.member",
        }
    }

    fn name_table(self) -> &'static str {
        match self {
            Self::Account => "model_accounts",
            Self::Rule => "rules",
            Self::Workspace => "workspaces",
            Self::Member => "members",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageQuery {
    pub group: UsageGroup,
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
    pub mine: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageRow {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    pub by_model: Vec<ModelTokens>,
    #[serde(default)]
    pub cost: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageView {
    pub group: UsageGroup,
    pub mine: bool,
    #[serde(default)]
    pub rows: Vec<UsageRow>,
}

#[derive(Deserialize)]
pub(crate) struct UsageParams {
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    from: Option<i64>,
    #[serde(default)]
    to: Option<i64>,
    #[serde(default)]
    mine: Option<String>,
}

pub(crate) async fn report(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(report): Json<UsageReport>,
) -> Reply {
    let mut store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let taken = store.usage_report(&member, &report)?;
    Ok(Json(json!({ "taken": taken })))
}

pub(crate) async fn view(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<UsageParams>,
) -> Reply {
    let group = match q.group.as_deref().map(str::trim) {
        None | Some("") => UsageGroup::default(),
        Some(text) => word::<UsageGroup>(text).map_err(|_| {
            Refusal::Invalid(format!(
                "group `{text}` is not account, rule, workspace or member"
            ))
        })?,
    };
    let query = UsageQuery {
        group,
        from_ms: q.from,
        to_ms: q.to,
        mine: matches!(q.mine.as_deref(), Some("1" | "true")),
    };
    let store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let view = store.usage_view(&member, query)?;
    Ok(Json(json!(view)))
}

fn checked(report: &UsageReport) -> Result<(), Refusal> {
    let session = report.session.as_str();
    if !(SESSION_HASH_MIN..=SESSION_HASH_MAX).contains(&session.len())
        || !session.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(Refusal::Invalid(format!(
            "session is a hash of {SESSION_HASH_MIN} to {SESSION_HASH_MAX} hex digits, not a name"
        )));
    }
    if report.by_model.len() > USAGE_MODELS_MAX {
        return Err(Refusal::Invalid(format!(
            "a report holds at most {USAGE_MODELS_MAX} models, got {}",
            report.by_model.len()
        )));
    }
    for tokens in &report.by_model {
        let model = tokens.model.as_str();
        if model.is_empty()
            || model.len() > MODEL_NAME_MAX
            || model.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(Refusal::Invalid(format!(
                "a model name is 1 to {MODEL_NAME_MAX} bytes without spaces"
            )));
        }
        let buckets = [
            tokens.input,
            tokens.output,
            tokens.cache_read,
            tokens.cache_write_5m,
            tokens.cache_write_1h,
        ];
        if buckets.iter().any(|n| *n > BUCKET_MAX) {
            return Err(Refusal::Invalid(format!(
                "a token count above {BUCKET_MAX} for `{model}` is not a real session"
            )));
        }
    }
    Ok(())
}

fn count(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

impl Store {
    fn usage_report(&mut self, member: &Member, report: &UsageReport) -> Result<usize, Refusal> {
        checked(report)?;
        let owner: Option<String> = self
            .db
            .query_row(
                "SELECT member FROM model_leases WHERE id = ?1",
                [&report.lease],
                |r| r.get(0),
            )
            .optional()?;
        match owner {
            Some(owner) if owner == member.id => {}
            Some(_) => return Err(Refusal::Denied("not your lease".into())),
            None => return Err(Refusal::NotFound(format!("no lease `{}`", report.lease))),
        }
        let tx = self.db.transaction()?;
        let known: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM model_usage WHERE lease = ?1 AND session = ?2)",
            params![report.lease, report.session],
            |r| r.get(0),
        )?;
        if !known {
            let sessions: i64 = tx.query_row(
                "SELECT COUNT(DISTINCT session) FROM model_usage WHERE lease = ?1",
                [&report.lease],
                |r| r.get(0),
            )?;
            if sessions >= USAGE_SESSIONS_PER_LEASE_MAX {
                return Err(Refusal::Conflict(format!(
                    "lease `{}` already reported {USAGE_SESSIONS_PER_LEASE_MAX} sessions: take a new lease",
                    report.lease
                )));
            }
        }
        let at = now_ms();
        let mut taken = 0;
        for tokens in &report.by_model {
            taken += tx.execute(
                "INSERT INTO model_usage
                 (lease, session, model, input, output, cache_read, cache_write_5m,
                  cache_write_1h, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT (lease, session, model) DO UPDATE SET
                   input = MAX(input, excluded.input),
                   output = MAX(output, excluded.output),
                   cache_read = MAX(cache_read, excluded.cache_read),
                   cache_write_5m = MAX(cache_write_5m, excluded.cache_write_5m),
                   cache_write_1h = MAX(cache_write_1h, excluded.cache_write_1h),
                   updated_at = excluded.updated_at
                 WHERE excluded.input > input OR excluded.output > output
                    OR excluded.cache_read > cache_read
                    OR excluded.cache_write_5m > cache_write_5m
                    OR excluded.cache_write_1h > cache_write_1h",
                params![
                    report.lease,
                    report.session,
                    tokens.model,
                    count(tokens.input),
                    count(tokens.output),
                    count(tokens.cache_read),
                    count(tokens.cache_write_5m),
                    count(tokens.cache_write_1h),
                    at
                ],
            )?;
        }
        tx.commit()?;
        Ok(taken)
    }

    fn usage_view(&self, member: &Member, query: UsageQuery) -> Result<UsageView, Refusal> {
        let mine = query.mine || !member.holds(Permission::ModelsManage);
        let sql = format!(
            "SELECT {key}, l.account, u.model, SUM(u.input), SUM(u.output), SUM(u.cache_read),
                    SUM(u.cache_write_5m), SUM(u.cache_write_1h)
             FROM model_usage u JOIN model_leases l ON l.id = u.lease
             WHERE u.updated_at >= ?1 AND u.updated_at < ?2 AND (?3 IS NULL OR l.member = ?3)
             GROUP BY {key}, l.account, u.model
             ORDER BY {key}, l.account, u.model",
            key = query.group.lease_column()
        );
        let sums = self
            .db
            .prepare(&sql)?
            .query_map(
                params![
                    query.from_ms.unwrap_or(i64::MIN),
                    query.to_ms.unwrap_or(i64::MAX),
                    mine.then_some(member.id.as_str())
                ],
                |r| {
                    let bucket = |i: usize| r.get::<_, i64>(i).map(|n| n.max(0) as u64);
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, String>(1)?,
                        ModelTokens {
                            model: r.get(2)?,
                            input: bucket(3)?,
                            output: bucket(4)?,
                            cache_read: bucket(5)?,
                            cache_write_5m: bucket(6)?,
                            cache_write_1h: bucket(7)?,
                        },
                    ))
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let rates: BTreeMap<String, ModelRates> = accounts(&self.db)?
            .into_iter()
            .map(|v| (v.id, v.account.rates))
            .collect();
        let mut groups: BTreeMap<Option<String>, BTreeMap<String, TokenUsage>> = BTreeMap::new();
        for (key, account, tokens) in sums {
            groups
                .entry(key)
                .or_default()
                .entry(account)
                .or_default()
                .add(&tokens.model, &tokens);
        }
        let mut rows = Vec::with_capacity(groups.len());
        for (id, by_account) in groups {
            let mut total = TokenUsage::default();
            let mut spent = Some(0.0);
            for (account, usage) in &by_account {
                for tokens in &usage.by_model {
                    total.add(&tokens.model, tokens);
                }
                spent = match (spent, rates.get(account)) {
                    (Some(sum), Some(rates)) => cost(usage, rates).map(|c| sum + c),
                    _ => None,
                };
            }
            let name = match &id {
                Some(id) => self.usage_name(query.group, id)?,
                None => None,
            };
            rows.push(UsageRow {
                id,
                name,
                by_model: total.by_model,
                cost: spent,
            });
        }
        Ok(UsageView {
            group: query.group,
            mine,
            rows,
        })
    }

    fn usage_name(&self, group: UsageGroup, id: &str) -> Result<Option<String>, Refusal> {
        let sql = format!("SELECT name FROM {} WHERE id = ?1", group.name_table());
        Ok(self
            .db
            .query_row(&sql, [id], |r| r.get::<_, String>(0))
            .optional()?)
    }
}
