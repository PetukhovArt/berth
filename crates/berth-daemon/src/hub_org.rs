use anyhow::{bail, Context, Result};
use berth_hub::{from_forge_groups, OrgChange};

use crate::channels::hub;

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

pub(crate) async fn apply(id: &str, edited_changes_json: Option<String>) -> Result<String> {
    let edited = edited_changes_json.as_deref().map(changes_of).transpose()?;
    let view = hub()?.apply_org_proposal(id, edited.as_deref()).await?;
    Ok(serde_json::to_string(&view)?)
}
