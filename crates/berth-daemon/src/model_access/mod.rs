mod cache;
pub(crate) mod delivery;
mod dispatch;
mod lease;
pub(crate) mod ownership;
mod report;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use berth_core::definitions::ModelAccessPreference;
use berth_core::model_access::{
    decide, Ask, Choice, EffectivePolicy, ModelAccount, ModelRates, Refusal, RefusalReason,
    Requested, StartedBy,
};
use berth_core::{AgentId, AgentKind, ServerEvent, WorktreeId};
use berth_hub::client::HubClient;
use berth_hub::{ModelChange, UsageGroup, UsageQuery};
use serde_json::json;
use tokio::sync::broadcast;

use crate::embedded_hub::KEY;
use crate::hub_rules::{HUB_PERSONAL, HUB_TEAM};
use crate::not_found;
use crate::registry::{epoch_ms, Daemon};
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

pub(crate) use dispatch::{leased_by_dispatch, leased_by_work};
pub(crate) use lease::{
    held_lease, leased_env, release, renew_if_needed, Leased, LEASE_REPLACED_VARS,
};

const FETCH_TIMEOUT: Duration = Duration::from_secs(2);

fn hubs() -> RuleHubs {
    #[cfg(test)]
    if let Some(hubs) = tests::hubs_override() {
        return hubs;
    }
    RuleHubs::now()
}

fn client_of<'a>(hubs: &'a RuleHubs, hub_key: &str) -> Option<&'a HubClient> {
    hubs.reachable()
        .into_iter()
        .find(|(key, _)| *key == hub_key)
        .map(|(_, client)| client)
}

async fn refresh(store: &Store, hub_key: &str, hub: &HubClient) {
    match tokio::time::timeout(FETCH_TIMEOUT, cache::fetch(store, hub_key, hub)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            tracing::debug!(hub = hub_key, error = %format!("{e:#}"), "reading the Model Access of a hub failed: keeping the cached one")
        }
        Err(_) => {
            tracing::debug!(
                hub = hub_key,
                "the hub did not show its Model Access in time: keeping the cached one"
            )
        }
    }
}

async fn refresh_all(store: &Store, hubs: &RuleHubs) {
    for (hub_key, hub) in hubs.reachable() {
        refresh(store, hub_key, hub).await;
    }
}

fn project_of(store: &Store, worktree: &WorktreeId) -> Result<String> {
    Ok(store
        .get_worktree(worktree)?
        .with_context(not_found::worktree)?
        .project_id
        .0)
}

fn hub_of_project(store: &Store, project: &str, hubs: &RuleHubs) -> Result<String> {
    if let Some(team) = hubs.team_key() {
        if cache::linked_to(store, project, team)? {
            return Ok(team.to_owned());
        }
    }
    Ok(KEY.to_owned())
}

fn hub_label(hub_key: &str) -> &'static str {
    if hub_key == KEY {
        HUB_PERSONAL
    } else {
        HUB_TEAM
    }
}

async fn fresh_hub_of(
    store: &Store,
    hubs: &RuleHubs,
    worktree: &WorktreeId,
) -> Result<(String, String)> {
    let project = project_of(store, worktree)?;
    let hub_key = hub_of_project(store, &project, hubs)?;
    if let Some(client) = client_of(hubs, &hub_key) {
        refresh(store, &hub_key, client).await;
    }
    Ok((project, hub_key))
}

fn ask_of(agent_kind: AgentKind, model: Option<&str>, access: Option<Requested>) -> Ask {
    Ask {
        agent_kind,
        model: model.map(str::to_owned),
        access,
        started_by: StartedBy::Person,
    }
}

pub(crate) enum Access {
    Personal,
    Leased(Box<Leased>),
}

impl Access {
    fn leased(leased: Leased) -> Self {
        Self::Leased(Box::new(leased))
    }

    pub(crate) fn hold_for(&self, agent: &AgentId) {
        if let Access::Leased(leased) = self {
            leased.hold_for(agent);
        }
    }

    pub(crate) fn record_for(&self, store: &Store, agent: &AgentId) -> Result<()> {
        if let Access::Leased(leased) = self {
            leased.record_for(store, agent)?;
        }
        ownership::launch(store, agent, self);
        Ok(())
    }
}

pub(crate) async fn gate(
    store: &Store,
    worktree: &WorktreeId,
    agent_kind: AgentKind,
    model: Option<&str>,
    access: Option<&str>,
) -> Result<Access> {
    if let Some(leased) = dispatch::take_for_dispatch(agent_kind, model).await {
        return Ok(Access::leased(leased?));
    }
    let requested = access
        .map(str::trim)
        .filter(|access| !access.is_empty())
        .map(Requested::parse);
    let hubs = hubs();
    let (project, hub_key) = fresh_hub_of(store, &hubs, worktree).await?;
    let hub = client_of(&hubs, &hub_key);
    let Some(cached) = cache::cached(store, &hub_key)? else {
        return match requested {
            Some(Requested::Account(name)) => Ok(Access::leased(
                lease::take(store, hub, &hub_key, &project, &name, agent_kind, model).await?,
            )),
            _ => Ok(Access::Personal),
        };
    };
    let choice = decide(
        &cached.policy_for(&project),
        &cached.accounts_on(),
        &ask_of(agent_kind, model, requested),
    );
    match choice {
        Ok(Choice::Personal) => Ok(Access::Personal),
        Ok(Choice::Account(account)) => Ok(Access::leased(
            lease::take(
                store,
                hub,
                &hub_key,
                &project,
                &account.name,
                agent_kind,
                model,
            )
            .await?,
        )),
        Err(refusal) => bail!(refusal.text()),
    }
}

pub(crate) async fn preferred(
    store: &Store,
    worktree: &WorktreeId,
    agent_kind: AgentKind,
    preference: &ModelAccessPreference,
) -> Result<Option<String>> {
    if let Some(account) = &preference.account {
        return Ok(Some(account.clone()));
    }
    if preference.prefer.is_empty() {
        return Ok(None);
    }
    let hubs = hubs();
    let (project, hub_key) = fresh_hub_of(store, &hubs, worktree).await?;
    let Some(cached) = cache::cached(store, &hub_key)? else {
        return Ok(None);
    };
    berth_core::model_access::preferred(
        &cached.policy_for(&project),
        &cached.accounts_on(),
        agent_kind,
        &preference.prefer,
    )
    .map(|requested| requested.map(|requested| requested.to_string()))
    .map_err(|refusal| anyhow::anyhow!(refusal.text()))
}

pub(crate) fn check_model(store: &Store, agent: &AgentId, model: Option<&str>) -> Result<()> {
    let Some(model) = model else {
        return Ok(());
    };
    let Some((hub_key, account)) = lease::recorded(store, agent)? else {
        return Ok(());
    };
    let cached = cache::cached(store, &hub_key)?;
    let models = match lease::held_models(agent) {
        Some((_, models)) => models,
        None => cached
            .as_ref()
            .and_then(|c| {
                c.view
                    .models
                    .accounts
                    .iter()
                    .find(|a| a.account.name == account)
            })
            .map(|a| a.account.models.clone())
            .unwrap_or_default(),
    };
    if models.is_empty() || models.iter().any(|m| m == model) {
        return Ok(());
    }
    let workspace = match (store.get_agent(agent)?, &cached) {
        (Some(row), Some(cached)) => {
            cached
                .policy_for(&project_of(store, &row.worktree_id)?)
                .workspace
        }
        _ => None,
    };
    bail!(Refusal {
        workspace,
        reason: RefusalReason::ModelNotServed {
            account,
            model: model.to_owned(),
            models,
        },
    }
    .text())
}

pub(crate) fn is_leased(store: &Store, agent: &AgentId) -> bool {
    matches!(lease::recorded(store, agent), Ok(Some(_)))
}

pub(crate) struct Payer {
    pub(crate) account: Option<String>,
    pub(crate) rates: ModelRates,
}

pub(crate) fn payer(store: &Store, agent: &AgentId, personal: &ModelRates) -> Result<Payer> {
    let Some((hub_key, account)) = lease::recorded(store, agent)? else {
        return Ok(Payer {
            account: None,
            rates: personal.clone(),
        });
    };
    let rates = cache::cached(store, &hub_key)?
        .and_then(|cached| {
            cached
                .view
                .models
                .accounts
                .into_iter()
                .find(|a| a.account.name == account)
        })
        .map(|a| a.account.rates)
        .unwrap_or_default();
    Ok(Payer {
        account: Some(account),
        rates,
    })
}

pub(crate) fn prewarm_allowed(store: &Store, worktree: &WorktreeId, agent_kind: AgentKind) -> bool {
    let personal = || -> Result<bool> {
        let hubs = hubs();
        let project = project_of(store, worktree)?;
        let hub_key = hub_of_project(store, &project, &hubs)?;
        let Some(cached) = cache::cached(store, &hub_key)? else {
            return Ok(true);
        };
        Ok(matches!(
            decide(
                &cached.policy_for(&project),
                &cached.accounts_on(),
                &ask_of(agent_kind, None, None)
            ),
            Ok(Choice::Personal)
        ))
    };
    personal().unwrap_or(true)
}

fn age_ms(fetched_at: Option<i64>) -> Option<i64> {
    fetched_at.map(|at| (epoch_ms() - at).max(0))
}

pub(crate) async fn get(store: &Store, worktree: Option<WorktreeId>) -> Result<String> {
    let hubs = hubs();
    let Some(worktree) = worktree else {
        return every_hub(store, &hubs).await;
    };
    let (project, hub_key) = fresh_hub_of(store, &hubs, &worktree).await?;
    let cached = cache::cached(store, &hub_key)?;
    let fetched_at = cached.as_ref().map(|c| c.fetched_at);
    let (policy, accounts, mine) = match &cached {
        Some(cached) => {
            let policy = cached.policy_for(&project);
            let accounts: Vec<ModelAccount> = cached
                .accounts_on()
                .into_iter()
                .filter(|a| policy.admits(a))
                .collect();
            (policy, accounts, Some(cached.view.models.mine))
        }
        None => (EffectivePolicy::of(&[], None), Vec::new(), None),
    };
    Ok(json!({
        "hub": hub_label(&hub_key),
        "hub_key": hub_key,
        "worktree": worktree,
        "policy": policy,
        "accounts": accounts,
        "mine": mine,
        "fetched_at": fetched_at,
        "age_ms": age_ms(fetched_at),
    })
    .to_string())
}

async fn every_hub(store: &Store, hubs: &RuleHubs) -> Result<String> {
    refresh_all(store, hubs).await;
    let mut keys = vec![KEY.to_owned()];
    keys.extend(hubs.team_key().map(str::to_owned));
    let mut views = Vec::new();
    for hub_key in keys {
        let cached = cache::cached(store, &hub_key)?;
        let fetched_at = cached.as_ref().map(|c| c.fetched_at);
        views.push(json!({
            "hub": hub_label(&hub_key),
            "hub_key": hub_key,
            "view": cached.map(|c| c.view.models),
            "fetched_at": fetched_at,
            "age_ms": age_ms(fetched_at),
        }));
    }
    Ok(json!({ "hubs": views }).to_string())
}

pub(crate) async fn change(store: &Store, hub: &str, change_json: &str) -> Result<String> {
    let change: ModelChange = serde_json::from_str(change_json)
        .context("the Model Access change is not JSON a hub takes")?;
    let hubs = hubs();
    let (hub_key, client) = crate::hub_rules::named(&hubs, hub)?;
    let view = client.models_change(&change).await?;
    refresh(store, hub_key, client).await;
    let fetched_at = cache::cached(store, hub_key)?.map(|c| c.fetched_at);
    Ok(json!({
        "hub": hub_label(hub_key),
        "hub_key": hub_key,
        "view": view,
        "fetched_at": fetched_at,
        "age_ms": age_ms(fetched_at),
    })
    .to_string())
}

pub(crate) async fn usage(hub: &str, group: Option<&str>, from_ms: Option<i64>) -> Result<String> {
    let group = match group.map(str::trim).filter(|g| !g.is_empty()) {
        None => UsageGroup::default(),
        Some(text) => serde_json::from_value(serde_json::Value::String(text.to_owned()))
            .with_context(|| {
                format!("`{text}` is not a usage grouping: take account, rule, workspace or member")
            })?,
    };
    let hubs = hubs();
    let (hub_key, client) = crate::hub_rules::named(&hubs, hub)?;
    let view = client
        .models_usage(&UsageQuery {
            group,
            from_ms,
            to_ms: None,
            mine: false,
        })
        .await?;
    Ok(json!({
        "hub": hub_label(hub_key),
        "hub_key": hub_key,
        "view": view,
    })
    .to_string())
}

async fn hub_changed(events: &mut broadcast::Receiver<ServerEvent>) -> bool {
    loop {
        match events.recv().await {
            Ok(ServerEvent::HubChanged) => return true,
            Ok(_) => {}
            Err(broadcast::error::RecvError::Lagged(_)) => return true,
            Err(broadcast::error::RecvError::Closed) => return false,
        }
    }
}

impl Daemon {
    pub(crate) async fn run_model_access(self: Arc<Self>) {
        tokio::spawn(self.clone().run_usage_reports());
        let mut events = self.events.subscribe();
        loop {
            refresh_all(&self.store, &hubs()).await;
            tokio::select! {
                _ = self.shutdown.cancelled() => break,
                changed = hub_changed(&mut events) => if !changed { break },
            }
        }
    }
}
