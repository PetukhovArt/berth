use crate::rights::{authorize, Member, Need, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::Store;
use anyhow::Result;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use berth_core::model_access::{AccessKind, AccessPolicy, ModelAccount, ModelApi, ModelRates};
use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

mod change;
mod lease;
mod secret;
mod usage;
pub(crate) mod usage_events;
pub use change::ModelChange;
pub(crate) use lease::lease;
pub use lease::{Lease, LeaseAsk, LEASE_TTL_MS};
pub(crate) use secret::Keyring;
pub use secret::SecretKey;
pub(crate) use usage::{report as usage_report, view as usage_view};
pub use usage::{
    UsageGroup, UsageQuery, UsageReport, UsageRow, UsageView, USAGE_MODELS_MAX,
    USAGE_SESSIONS_PER_LEASE_MAX,
};

const MODEL_TABLES: &str = "
    CREATE TABLE IF NOT EXISTS model_access (
      scope TEXT PRIMARY KEY, kinds TEXT NOT NULL, default_account TEXT,
      updated_by TEXT NOT NULL, updated_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS model_accounts (
      id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, kind TEXT NOT NULL, api TEXT NOT NULL,
      base_url TEXT, models TEXT NOT NULL DEFAULT '[]', workspaces TEXT NOT NULL DEFAULT '[]',
      rates TEXT NOT NULL DEFAULT '{}', secret BLOB, secret_tail TEXT,
      status TEXT NOT NULL DEFAULT 'on', rotated_at INTEGER, created_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS model_leases (
      id TEXT PRIMARY KEY, account TEXT NOT NULL, member TEXT NOT NULL, workspace TEXT,
      rule TEXT, run TEXT, agent_kind TEXT NOT NULL, at INTEGER NOT NULL,
      expires_at INTEGER NOT NULL);
    CREATE INDEX IF NOT EXISTS model_leases_account ON model_leases (account, at);
    CREATE INDEX IF NOT EXISTS model_leases_scope ON model_leases (member, workspace, account);
    CREATE TABLE IF NOT EXISTS model_usage (
      lease TEXT NOT NULL, session TEXT NOT NULL, model TEXT NOT NULL,
      input INTEGER NOT NULL DEFAULT 0, output INTEGER NOT NULL DEFAULT 0,
      cache_read INTEGER NOT NULL DEFAULT 0, cache_write_5m INTEGER NOT NULL DEFAULT 0,
      cache_write_1h INTEGER NOT NULL DEFAULT 0, updated_at INTEGER NOT NULL,
      PRIMARY KEY (lease, session, model));
    CREATE INDEX IF NOT EXISTS model_usage_updated ON model_usage (updated_at);
    CREATE TABLE IF NOT EXISTS model_usage_events (
      member TEXT NOT NULL, workspace TEXT NOT NULL, kind TEXT NOT NULL, origin TEXT NOT NULL,
      at INTEGER NOT NULL, last_at INTEGER NOT NULL, account TEXT, agent TEXT, parent TEXT,
      project TEXT, provider TEXT, model TEXT, profile TEXT, effort TEXT,
      input INTEGER, output INTEGER, cache_read INTEGER, cache_write_5m INTEGER,
      cache_write_1h INTEGER, reasoning INTEGER, partial INTEGER NOT NULL,
      conflict INTEGER NOT NULL DEFAULT 0,
      UNIQUE (member, workspace, kind, origin));
    CREATE INDEX IF NOT EXISTS usage_scope ON model_usage_events (member, workspace, at);
    CREATE INDEX IF NOT EXISTS usage_expiry ON model_usage_events (last_at);";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountStatus {
    On,
    Off,
    #[serde(other)]
    Unknown,
}

impl AccountStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountView {
    pub id: String,
    #[serde(flatten)]
    pub account: ModelAccount,
    #[serde(default)]
    pub base_url: Option<String>,
    pub status: AccountStatus,
    #[serde(default)]
    pub has_secret: bool,
    #[serde(default)]
    pub secret_tail: Option<String>,
    #[serde(default)]
    pub rotated_at: Option<i64>,
    pub created_at: i64,
    #[serde(default)]
    pub leased_to_revoked: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRights {
    #[serde(rename = "use")]
    pub use_accounts: bool,
    pub service: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelsView {
    #[serde(default)]
    pub policies: Vec<AccessPolicy>,
    #[serde(default)]
    pub accounts: Vec<AccountView>,
    #[serde(default)]
    pub mine: ModelRights,
    #[serde(default)]
    pub keeps_secrets: bool,
}

pub(crate) fn prepare_models(db: &Connection) -> Result<()> {
    db.execute_batch(MODEL_TABLES)?;
    Ok(())
}

pub(crate) async fn view(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let view = store.models_view(&member).map_err(Refusal::Internal)?;
    Ok(Json(json!(view)))
}

pub(crate) async fn change(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(change): Json<ModelChange>,
) -> Reply {
    let mut store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Permission::ModelsManage)?.into_member()?;
    store.apply_models((member.id.as_str(), member.name.as_str()), change)?;
    let view = store.models_view(&member).map_err(Refusal::Internal)?;
    Ok(Json(json!(view)))
}

impl Store {
    fn models_view(&self, member: &Member) -> Result<ModelsView> {
        Ok(ModelsView {
            policies: policies(&self.db)?,
            accounts: accounts(&self.db)?,
            mine: ModelRights {
                use_accounts: member.holds(Permission::ModelsUse),
                service: member.holds(Permission::ModelsService),
            },
            keeps_secrets: self.keyring.keeps_secrets(),
        })
    }
}

pub(crate) fn policies(db: &Connection) -> Result<Vec<AccessPolicy>> {
    let rows = db
        .prepare("SELECT scope, kinds, default_account FROM model_access ORDER BY scope")?
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(scope, kinds, default_account)| {
            Ok(AccessPolicy {
                scope: word(&scope)?,
                kinds: serde_json::from_str::<Vec<AccessKind>>(&kinds)?,
                default_account,
            })
        })
        .collect()
}

struct AccountRow {
    id: String,
    name: String,
    kind: String,
    api: String,
    base_url: Option<String>,
    models: String,
    workspaces: String,
    rates: String,
    has_secret: bool,
    secret_tail: Option<String>,
    status: String,
    rotated_at: Option<i64>,
    created_at: i64,
    leased_to_revoked: bool,
}

pub(crate) fn accounts(db: &Connection) -> Result<Vec<AccountView>> {
    let rows = db
        .prepare(
            "SELECT id, name, kind, api, base_url, models, workspaces, rates,
                    secret IS NOT NULL, secret_tail, status, rotated_at, created_at,
                    EXISTS (SELECT 1 FROM model_leases l LEFT JOIN members m ON m.id = l.member
                            WHERE l.account = model_accounts.id
                              AND l.at >= COALESCE(model_accounts.rotated_at, 0)
                              AND (m.id IS NULL OR m.status = 'revoked'))
             FROM model_accounts ORDER BY name",
        )?
        .query_map([], |r| {
            Ok(AccountRow {
                id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                api: r.get(3)?,
                base_url: r.get(4)?,
                models: r.get(5)?,
                workspaces: r.get(6)?,
                rates: r.get(7)?,
                has_secret: r.get(8)?,
                secret_tail: r.get(9)?,
                status: r.get(10)?,
                rotated_at: r.get(11)?,
                created_at: r.get(12)?,
                leased_to_revoked: r.get(13)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(account_view).collect()
}

fn account_view(row: AccountRow) -> Result<AccountView> {
    Ok(AccountView {
        account: ModelAccount {
            name: row.name,
            kind: word::<AccessKind>(&row.kind)?,
            api: word::<ModelApi>(&row.api)?,
            models: serde_json::from_str(&row.models)?,
            workspaces: serde_json::from_str(&row.workspaces)?,
            rates: serde_json::from_str::<ModelRates>(&row.rates)?,
        },
        id: row.id,
        base_url: row.base_url,
        status: word::<AccountStatus>(&row.status)?,
        has_secret: row.has_secret,
        secret_tail: row.secret_tail,
        rotated_at: row.rotated_at,
        created_at: row.created_at,
        leased_to_revoked: row.leased_to_revoked,
    })
}

fn word<T: DeserializeOwned>(text: &str) -> Result<T> {
    Ok(serde_json::from_value(Value::String(text.to_owned()))?)
}

fn text_of<T: Serialize>(value: &T) -> Result<String> {
    Ok(match serde_json::to_value(value)? {
        Value::String(text) => text,
        other => other.to_string(),
    })
}
