use anyhow::{anyhow, bail, Result};
use berth_core::machines::Isolation;
use berth_core::ProjectId;
use berth_hub::{MachineWork, PlaceTarget, Placement, Requester, WorkProject};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;

use crate::registry::Daemon;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

#[derive(Debug, Deserialize)]
pub(crate) struct PlaceAsk {
    #[serde(default)]
    pub(crate) creation_source: berth_core::SessionCreationSource,
    pub(crate) project: String,
    #[serde(default)]
    pub(crate) branch: Option<String>,
    #[serde(default)]
    pub(crate) base: Option<String>,
    pub(crate) harness: String,
    #[serde(default)]
    pub(crate) model: Option<String>,
    #[serde(default)]
    pub(crate) effort: Option<String>,
    pub(crate) prompt: String,
    pub(crate) on: PlaceTarget,
    #[serde(default = "on_the_host")]
    pub(crate) isolation: Isolation,
    #[serde(default)]
    pub(crate) sandbox: Option<String>,
}

fn on_the_host() -> Isolation {
    Isolation::Host
}

fn hub_project(store: &Store, project: &ProjectId, hub_key: &str) -> Result<Option<String>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT hub_project FROM hub_projects WHERE project_id = ?1 AND hub_key = ?2",
            params![project.0, hub_key],
            |r| r.get(0),
        )
        .optional()?)
}

fn without_credentials(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return url.to_owned();
    }
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if path.is_empty() {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}/{path}")
    }
}

pub(crate) async fn place(daemon: &Daemon, placement_json: &str) -> Result<String> {
    let ask: PlaceAsk = serde_json::from_str(placement_json)?;
    place_in(daemon, &RuleHubs::now(), ask).await
}

pub(crate) async fn place_in(daemon: &Daemon, hubs: &RuleHubs, ask: PlaceAsk) -> Result<String> {
    let prompt = ask.prompt.trim();
    if prompt.is_empty() {
        bail!("the prompt is empty: the new session needs a task to start on");
    }
    let (hub_key, hub) = match hubs.team() {
        Some(team) => team?,
        None => (crate::embedded_hub::KEY, hubs.embedded()?),
    };
    let store = &daemon.store;
    let project_id = ProjectId(ask.project.clone());
    let project = store
        .get_project(&project_id)?
        .ok_or_else(|| anyhow!("no Project `{}`", ask.project))?;
    let known = match hub_project(store, &project_id, hub_key)? {
        Some(id) => Some(id),
        None => {
            crate::hub_projects::register(store, hub_key, hub).await?;
            hub_project(store, &project_id, hub_key)?
        }
    };
    let Some(hub_project_id) = known else {
        bail!(
            "`{}` has no remote the hub knows, so no other Machine can check it out",
            project.name
        );
    };
    let remote = crate::hub_projects::remote_of(&project.repo_path)
        .await
        .map(|url| without_credentials(&url))
        .unwrap_or_default();
    let branch = ask
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(str::to_owned);
    let channel = branch
        .as_deref()
        .map(|b| crate::channel_key::channel_key(&project.name, b, &[prompt]));
    let placement = Placement {
        on: ask.on,
        needs: ask
            .sandbox
            .iter()
            .map(|provider| format!("sandbox:{provider}"))
            .collect(),
        work: MachineWork::StartAgent {
            creation_source: Some(ask.creation_source),
            project: WorkProject {
                id: hub_project_id,
                remote,
                name: project.name.clone(),
            },
            branch,
            base: ask.base,
            definition: None,
            harness: (!ask.harness.trim().is_empty()).then_some(ask.harness),
            profile: None,
            model: ask.model,
            effort: ask.effort,
            prompt: prompt.to_owned(),
            isolation: ask.isolation,
            unattended: false,
            requester: Requester::default(),
            channel,
            role: None,
            semaphores: Vec::new(),
            reaches: Vec::new(),
        },
    };
    let placed = hub.place(&placement).await?;
    Ok(serde_json::to_string(&placed)?)
}
