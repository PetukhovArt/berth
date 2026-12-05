use std::collections::BTreeMap;

use anyhow::Result;
use berth_core::model_access::{EffectivePolicy, ModelAccount, WorkspaceRef};
use berth_hub::client::HubClient;
use berth_hub::{AccountStatus, ModelsView, CAPABILITY_MODEL_ACCESS, CAPABILITY_ORG};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::registry::epoch_ms;
use crate::store::Store;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct HubView {
    pub(crate) models: ModelsView,
    #[serde(default)]
    pub(crate) workspace_of_project: BTreeMap<String, WorkspaceRef>,
}

pub(crate) struct Cached {
    pub(crate) view: HubView,
    pub(crate) fetched_at: i64,
}

impl Cached {
    pub(crate) fn policy_for(&self, project: &str) -> EffectivePolicy {
        EffectivePolicy::of(
            &self.view.models.policies,
            self.view.workspace_of_project.get(project),
        )
    }

    pub(crate) fn accounts_on(&self) -> Vec<ModelAccount> {
        self.view
            .models
            .accounts
            .iter()
            .filter(|a| a.status == AccountStatus::On)
            .map(|a| a.account.clone())
            .collect()
    }
}

pub(crate) async fn fetch(store: &Store, hub_key: &str, hub: &HubClient) -> Result<()> {
    let capabilities = hub.hub_version().await?.capabilities;
    let has = |name: &str| capabilities.iter().any(|c| c == name);
    if !has(CAPABILITY_MODEL_ACCESS) {
        return forget(store, hub_key);
    }
    let models = hub.models().await?;
    let workspace_of_project = if has(CAPABILITY_ORG) {
        let org = hub.org().await?;
        let names: BTreeMap<&str, &str> = org
            .workspaces
            .iter()
            .map(|w| (w.id.as_str(), w.name.as_str()))
            .collect();
        crate::shared_setup::workspace_of_project_in(store, hub_key, &org)?
            .into_iter()
            .map(|(project, id)| {
                let name = names
                    .get(id.as_str())
                    .map_or_else(|| id.clone(), |n| n.to_string());
                (project, WorkspaceRef { id, name })
            })
            .collect()
    } else {
        BTreeMap::new()
    };
    save(
        store,
        hub_key,
        &HubView {
            models,
            workspace_of_project,
        },
    )
}

pub(crate) fn save(store: &Store, hub_key: &str, view: &HubView) -> Result<()> {
    store.conn().execute(
        "INSERT OR REPLACE INTO model_access_cache (hub_key, view, fetched_at) VALUES (?1, ?2, ?3)",
        params![hub_key, serde_json::to_string(view)?, epoch_ms()],
    )?;
    Ok(())
}

fn forget(store: &Store, hub_key: &str) -> Result<()> {
    store.conn().execute(
        "DELETE FROM model_access_cache WHERE hub_key = ?1",
        params![hub_key],
    )?;
    Ok(())
}

pub(crate) fn cached(store: &Store, hub_key: &str) -> Result<Option<Cached>> {
    let row: Option<(String, i64)> = store
        .conn()
        .query_row(
            "SELECT view, fetched_at FROM model_access_cache WHERE hub_key = ?1",
            params![hub_key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((view, fetched_at)) = row else {
        return Ok(None);
    };
    match serde_json::from_str::<HubView>(&view) {
        Ok(view) => Ok(Some(Cached { view, fetched_at })),
        Err(e) => {
            tracing::warn!(hub = hub_key, error = %e, "ignoring an unreadable cached Model Access view");
            Ok(None)
        }
    }
}

pub(crate) fn hub_project(store: &Store, project: &str, hub_key: &str) -> Result<Option<String>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT hub_project FROM hub_projects WHERE project_id = ?1 AND hub_key = ?2",
            params![project, hub_key],
            |r| r.get(0),
        )
        .optional()?)
}

pub(crate) fn linked_to(store: &Store, project: &str, hub_key: &str) -> Result<bool> {
    Ok(store
        .conn()
        .query_row(
            "SELECT 1 FROM hub_projects WHERE project_id = ?1 AND hub_key = ?2",
            params![project, hub_key],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}
