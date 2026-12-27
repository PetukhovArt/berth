use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{anyhow, bail, Context, Result};
use berth_core::model_access::{AccessKind, ModelApi};
use berth_core::{host_text, AgentId, AgentKind, Backend};
use berth_hub::client::HubClient;
use berth_hub::{Lease, LeaseAsk};
use rusqlite::{params, OptionalExtension};

use super::{cache, client_of, hubs, project_of};
use crate::not_found;
use crate::registry::{epoch_ms, Daemon};
use crate::store::Store;

const ANTHROPIC_BASE_URL: &str = "ANTHROPIC_BASE_URL";
const ANTHROPIC_AUTH_TOKEN: &str = "ANTHROPIC_AUTH_TOKEN";
const ANTHROPIC_API_KEY: &str = "ANTHROPIC_API_KEY";

pub(crate) const LEASE_REPLACED_VARS: &[&str] = &[
    ANTHROPIC_BASE_URL,
    ANTHROPIC_AUTH_TOKEN,
    ANTHROPIC_API_KEY,
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
];

static HELD: LazyLock<Mutex<HashMap<AgentId, Lease>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) struct Leased {
    pub(crate) hub_key: String,
    pub(crate) lease: Lease,
}

fn env_of(lease: &Lease) -> Vec<(String, String)> {
    match (lease.api, lease.kind) {
        (ModelApi::Anthropic, AccessKind::Gateway) => {
            let mut env = Vec::new();
            if let Some(url) = &lease.base_url {
                env.push((ANTHROPIC_BASE_URL.to_owned(), url.clone()));
            }
            env.push((ANTHROPIC_AUTH_TOKEN.to_owned(), lease.secret.clone()));
            env
        }
        (ModelApi::Anthropic, AccessKind::ServiceAccount) => {
            vec![(ANTHROPIC_API_KEY.to_owned(), lease.secret.clone())]
        }
        _ => Vec::new(),
    }
}

fn live(lease: &Lease) -> bool {
    lease.expires_at > epoch_ms()
}

pub(crate) fn leased_env(agent: &AgentId) -> Vec<(String, String)> {
    HELD.lock()
        .unwrap()
        .get(agent)
        .filter(|lease| live(lease))
        .map(env_of)
        .unwrap_or_default()
}

pub(crate) fn held_models(agent: &AgentId) -> Option<(String, Vec<String>)> {
    HELD.lock()
        .unwrap()
        .get(agent)
        .map(|lease| (lease.account.clone(), lease.models.clone()))
}

pub(crate) fn held_lease(agent: &AgentId) -> Option<String> {
    HELD.lock()
        .unwrap()
        .get(agent)
        .map(|lease| lease.lease.clone())
}

fn hold(agent: &AgentId, lease: Lease) {
    HELD.lock().unwrap().insert(agent.clone(), lease);
}

pub(crate) fn release(agent: &AgentId) {
    HELD.lock().unwrap().remove(agent);
}

fn holds_live(agent: &AgentId) -> bool {
    HELD.lock().unwrap().get(agent).is_some_and(live)
}

pub(crate) fn recorded(store: &Store, agent: &AgentId) -> Result<Option<(String, String)>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT hub_key, account FROM agent_model_access WHERE agent_id = ?1",
            params![agent.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

fn record(store: &Store, agent: &AgentId, hub_key: &str, account: &str) -> Result<()> {
    store.conn().execute(
        "INSERT OR REPLACE INTO agent_model_access (agent_id, hub_key, account) VALUES (?1, ?2, ?3)",
        params![agent.as_str(), hub_key, account],
    )?;
    Ok(())
}

impl Leased {
    pub(crate) fn hold_for(&self, agent: &AgentId) {
        hold(agent, self.lease.clone());
    }

    pub(crate) fn record_for(&self, store: &Store, agent: &AgentId) -> Result<()> {
        record(store, agent, &self.hub_key, &self.lease.account)
    }
}

pub(super) fn needs_hub(account: &str) -> String {
    host_text!(
        "modelAccess.needsHub",
        "`{account}` needs the hub, which is not reachable",
        account = account
    )
}

pub(super) async fn take(
    store: &Store,
    hub: Option<&HubClient>,
    hub_key: &str,
    project: &str,
    account: &str,
    agent_kind: AgentKind,
    model: Option<&str>,
) -> Result<Leased> {
    let hub = hub.ok_or_else(|| anyhow!(needs_hub(account)))?;
    let ask = LeaseAsk {
        account: Some(account.to_owned()),
        project: cache::hub_project(store, project, hub_key)?,
        agent_kind,
        model: model.map(str::to_owned),
        dispatch: None,
        work: None,
    };
    let lease = hub.models_lease(&ask).await.with_context(|| {
        host_text!(
            "modelAccess.leaseFailed",
            "the hub did not lease `{account}`",
            account = account
        )
    })?;
    Ok(Leased {
        hub_key: hub_key.to_owned(),
        lease,
    })
}

fn kind_of(store: &Store, agent: &berth_core::Agent) -> Result<AgentKind> {
    if agent.backend != Backend::Chat {
        return Ok(agent.kind);
    }
    let provider = store
        .agent_acp_provider(&agent.id)?
        .with_context(|| host_text!("daemon.agentNoProvider", "the agent has no provider"))?;
    Ok(AgentKind::of_provider(&provider))
}

pub(crate) async fn renew_if_needed(store: &Store, agent_id: &AgentId) -> Result<()> {
    let Some((hub_key, account)) = recorded(store, agent_id)? else {
        return Ok(());
    };
    if holds_live(agent_id) {
        return Ok(());
    }
    let agent = store.get_agent(agent_id)?.with_context(not_found::agent)?;
    let project = project_of(store, &agent.worktree_id)?;
    let hubs = hubs();
    let leased = take(
        store,
        client_of(&hubs, &hub_key),
        &hub_key,
        &project,
        &account,
        kind_of(store, &agent)?,
        agent.model.as_deref(),
    )
    .await?;
    super::ownership::renewed(store, agent_id, &leased);
    leased.hold_for(agent_id);
    Ok(())
}

impl Daemon {
    pub(crate) fn ensure_leased(self: &Arc<Self>, agent: &AgentId) -> Result<()> {
        let Some((hub_key, account)) = recorded(&self.store, agent)? else {
            return Ok(());
        };
        if holds_live(agent) {
            return Ok(());
        }
        if client_of(&hubs(), &hub_key).is_none() {
            bail!(needs_hub(&account));
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let store = self.store.clone();
            let agent = agent.clone();
            runtime.spawn(async move {
                if let Err(e) = renew_if_needed(&store, &agent).await {
                    tracing::warn!(agent = %agent, error = %format!("{e:#}"), "renewing the lease of a team account failed");
                }
            });
        }
        bail!(host_text!(
            "modelAccess.leaseRenewing",
            "The lease on `{account}` ran out: berth is asking the hub for a new one, so start the session again in a moment",
            account = account
        ))
    }
}
