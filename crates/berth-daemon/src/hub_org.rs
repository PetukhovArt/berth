use anyhow::{bail, Context, Result};
use berth_hub::{from_forge_groups, OrgChange};

use crate::channels::{hub, hub_key};
use crate::embedded_hub;
use crate::registry::Daemon;

fn changes_of(json: &str) -> Result<Vec<OrgChange>> {
    serde_json::from_str(json).context("the map is not a JSON list of OrgChange")
}

pub(crate) async fn propose(changes_json: Option<String>) -> Result<String> {
    let hub = hub()?;
    let changes = match changes_json {
        Some(json) => changes_of(&json)?,
        None => from_forge_groups(&hub.org().await?),
    };
    if changes.is_empty() {
        bail!(
            "nothing to propose: every Project on the hub that has a forge group is in a Workspace"
        );
    }
    Ok(serde_json::to_string(&hub.propose_org(&changes).await?)?)
}

pub(crate) async fn apply(
    daemon: &Daemon,
    id: &str,
    edited_changes_json: Option<String>,
) -> Result<String> {
    let edited = edited_changes_json.as_deref().map(changes_of).transpose()?;
    let on_this_machine = hub_key() == embedded_hub::KEY;
    let view = hub()?.apply_org_proposal(id, edited.as_deref()).await?;
    if on_this_machine {
        crate::workspace_hub::applied(daemon, &view).await;
    }
    Ok(serde_json::to_string(&view)?)
}
