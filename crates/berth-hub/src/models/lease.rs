use super::{accounts, policies, word, AccountStatus, AccountView};
use crate::rights::{authorize, Member, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, random_token, Store};
use anyhow::anyhow;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use berth_core::agent::AgentKind;
use berth_core::model_access::{
    decide, AccessKind, Ask, Choice, EffectivePolicy, ModelAccount, ModelApi, Requested, StartedBy,
    WorkspaceRef,
};
use berth_core::rules::Scope;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fmt;

pub const LEASE_TTL_MS: i64 = 12 * 60 * 60 * 1000;
const PERSONAL_ASKED: &str =
    "the hub leases only team accounts: your own sign-in needs no lease, the daemon starts it itself";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaseAsk {
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    pub agent_kind: AgentKind,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub dispatch: Option<String>,
    #[serde(default)]
    pub work: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lease {
    pub lease: String,
    #[serde(default)]
    pub member: Option<String>,
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(default)]
    pub at: Option<i64>,
    pub account: String,
    pub kind: AccessKind,
    pub api: ModelApi,
    #[serde(default)]
    pub base_url: Option<String>,
    pub secret: String,
    #[serde(default)]
    pub models: Vec<String>,
    pub expires_at: i64,
}

impl fmt::Debug for Lease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lease")
            .field("lease", &self.lease)
            .field("account", &self.account)
            .field("kind", &self.kind)
            .field("api", &self.api)
            .field("base_url", &self.base_url)
            .field("secret", &"<redacted>")
            .field("models", &self.models)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

struct FromRule {
    rule: Option<String>,
    run: Option<String>,
    workspace: Option<String>,
    started_by: StartedBy,
}

pub(crate) async fn lease(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(ask): Json<LeaseAsk>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Permission::ModelsUse)?.into_member()?;
    let lease = store.lease(&member, &ask)?;
    Ok(Json(json!(lease)))
}

impl Store {
    fn lease(&self, member: &Member, ask: &LeaseAsk) -> Result<Lease, Refusal> {
        let from_rule = match (&ask.dispatch, &ask.work) {
            (Some(key), _) => Some(dispatched(&self.db, &member.id, key)?),
            (None, Some(work)) => Some(sandbox_work(&self.db, &member.id, work)?),
            (None, None) => None,
        };
        let workspace = match (&from_rule, &ask.project) {
            (Some(rule), _) => rule.workspace.clone(),
            (None, Some(project)) => workspace_of(&self.db, project)?,
            (None, None) => None,
        };
        let workspace = match workspace {
            Some(id) => Some(workspace_ref(&self.db, &id)?),
            None => None,
        };
        let requested = ask
            .account
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(Requested::parse);
        if requested == Some(Requested::Personal) {
            return Err(Refusal::Invalid(PERSONAL_ASKED.into()));
        }
        let views = accounts(&self.db)?;
        if let Some(Requested::Account(name)) = &requested {
            leasable(&views, name)?;
        }
        let usable: Vec<ModelAccount> = views
            .iter()
            .filter(|v| v.status == AccountStatus::On && v.has_secret)
            .map(|v| v.account.clone())
            .collect();
        let policy = EffectivePolicy::of(&policies(&self.db)?, workspace.as_ref());
        let started_by = from_rule
            .as_ref()
            .map_or(StartedBy::Person, |r| r.started_by);
        let choice = decide(
            &policy,
            &usable,
            &Ask {
                agent_kind: ask.agent_kind,
                model: ask.model.clone(),
                access: requested,
                started_by,
            },
        )
        .map_err(|refusal| Refusal::Denied(refusal.text()))?;
        let account = match choice {
            Choice::Account(account) => account,
            Choice::Personal => return Err(Refusal::Invalid(PERSONAL_ASKED.into())),
        };
        let view = views
            .iter()
            .find(|v| v.account.name == account.name)
            .ok_or_else(|| anyhow!("the chosen account `{}` is gone", account.name))?;
        if account.kind == AccessKind::ServiceAccount && !member.holds(Permission::ModelsService) {
            return Err(Refusal::Missing {
                role: Some(member.role.name.clone()),
                permission: Permission::ModelsService,
            });
        }
        let sealed: Option<Vec<u8>> = self.db.query_row(
            "SELECT secret FROM model_accounts WHERE id = ?1",
            [&view.id],
            |r| r.get(0),
        )?;
        let sealed = sealed.ok_or_else(|| no_secret(&account.name))?;
        let secret = self.keyring.open(&view.id, &sealed)?;
        let at = now_ms();
        let expires_at = at + LEASE_TTL_MS;
        let id = format!("ml-{}", &random_token()[..16]);
        self.db.execute(
            "INSERT INTO model_leases
             (id, account, member, workspace, rule, run, agent_kind, at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                view.id,
                member.id,
                policy.workspace.as_ref().map(|w| w.id.as_str()),
                from_rule.as_ref().and_then(|r| r.rule.as_deref()),
                from_rule.as_ref().and_then(|r| r.run.as_deref()),
                ask.agent_kind.as_str(),
                at,
                expires_at
            ],
        )?;
        Ok(Lease {
            lease: id,
            member: Some(member.id.clone()),
            workspace: policy.workspace.map(|w| w.id),
            at: Some(at),
            account: account.name,
            kind: account.kind,
            api: account.api,
            base_url: view.base_url.clone(),
            secret,
            models: account.models,
            expires_at,
        })
    }
}

fn leasable(views: &[AccountView], name: &str) -> Result<(), Refusal> {
    let view = views
        .iter()
        .find(|v| v.account.name == name)
        .ok_or_else(|| Refusal::NotFound(format!("no Model Account `{name}`")))?;
    if view.status != AccountStatus::On {
        return Err(Refusal::Conflict(format!(
            "Model Account `{name}` is off: an admin turns it on before it can be leased"
        )));
    }
    if !view.has_secret {
        return Err(no_secret(name));
    }
    Ok(())
}

fn no_secret(name: &str) -> Refusal {
    Refusal::Conflict(format!(
        "Model Account `{name}` has no secret yet: an admin sets one before it can be leased"
    ))
}

fn dispatched(db: &Connection, member: &str, key: &str) -> Result<FromRule, Refusal> {
    let row: Option<(String, String, String, Option<String>)> = db
        .query_row(
            "SELECT d.run, r.rule, ru.scope, r.workspace FROM rule_dispatch d
             JOIN rule_runs r ON r.id = d.run JOIN rules ru ON ru.id = r.rule
             WHERE d.key = ?1 AND d.owner = ?2 AND d.status = 'pending'",
            params![key, member],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((run, rule, scope, workspace)) = row else {
        return Err(Refusal::NotFound(format!("no prompt `{key}` waits on you")));
    };
    let (started_by, workspace) = match word::<Scope>(&scope)? {
        Scope::Workspace(id) => (StartedBy::WorkspaceRule, workspace.or(Some(id))),
        Scope::Personal => (StartedBy::PersonalRule, workspace),
    };
    Ok(FromRule {
        rule: Some(rule),
        run: Some(run),
        workspace,
        started_by,
    })
}

fn sandbox_work(db: &Connection, member: &str, work: &str) -> Result<FromRule, Refusal> {
    let row: Option<(String, Option<String>, Option<String>)> = db
        .query_row(
            "SELECT w.payload, w.run, r.rule FROM machine_work w
             JOIN machines m ON m.id = w.machine LEFT JOIN rule_runs r ON r.id = w.run
             WHERE w.id = ?1 AND m.member = ?2 AND m.provider <> 'registered'",
            params![work, member],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((payload, run, rule)) = row else {
        return Err(Refusal::NotFound(format!(
            "no work `{work}` runs in a sandbox of yours"
        )));
    };
    let payload: serde_json::Value =
        serde_json::from_str(&payload).map_err(|e| Refusal::Internal(e.into()))?;
    let workspace = match payload["project"]["id"].as_str() {
        Some(project) => workspace_of(db, project)?,
        None => None,
    };
    Ok(FromRule {
        rule,
        run,
        workspace,
        started_by: StartedBy::Sandbox,
    })
}

fn workspace_of(db: &Connection, project: &str) -> Result<Option<String>, Refusal> {
    db.query_row(
        "SELECT workspace FROM projects WHERE id = ?1",
        [project],
        |r| r.get::<_, Option<String>>(0),
    )
    .optional()?
    .ok_or_else(|| Refusal::NotFound(format!("no Project `{project}`")))
}

fn workspace_ref(db: &Connection, id: &str) -> Result<WorkspaceRef, Refusal> {
    let name: String = db
        .query_row("SELECT name FROM workspaces WHERE id = ?1", [id], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
        .ok_or_else(|| Refusal::NotFound(format!("no Workspace `{id}`")))?;
    Ok(WorkspaceRef {
        id: id.to_owned(),
        name,
    })
}
