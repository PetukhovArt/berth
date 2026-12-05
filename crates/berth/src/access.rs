use anyhow::{bail, Context, Result};
use berth_core::model_access::{AccessKind, AccessPolicy, PolicyScope};
use berth_core::{ClientRequest, ServerEvent, WorktreeId};
use berth_hub::ModelChange;
use serde_json::Value;

use crate::channel::call;
use crate::client::{connect_or_spawn, runtime, ONE_SHOT_REQ_ID};
use crate::resume::worktree_for_dir;
use crate::sessions::snapshot;

async fn hub_reply(request: ClientRequest) -> Result<Value> {
    let ServerEvent::Hub { json, .. } = call(request).await? else {
        bail!("unexpected reply");
    };
    Ok(serde_json::from_str(&json)?)
}

async fn worktree_here() -> Result<Option<WorktreeId>> {
    let mut conn = connect_or_spawn().await?;
    let tree = snapshot(&mut conn).await?;
    let dir = std::env::current_dir()?;
    Ok(worktree_for_dir(&tree.worktrees, &dir).map(|w| w.id.clone()))
}

pub fn run_show() -> Result<()> {
    runtime()?.block_on(async {
        let worktree = worktree_here().await?;
        let access = hub_reply(ClientRequest::GetModelAccess {
            req_id: ONE_SHOT_REQ_ID,
            worktree,
        })
        .await?;
        println!("{}", serde_json::to_string_pretty(&access)?);
        Ok(())
    })
}

fn kinds_of(words: &[String]) -> Result<Vec<AccessKind>> {
    let mut kinds = Vec::new();
    for word in words.iter().flat_map(|w| w.split(',')).map(str::trim) {
        if word.is_empty() {
            continue;
        }
        let kind: AccessKind = serde_json::from_value(Value::String(word.to_owned()))?;
        if kind == AccessKind::Unknown {
            bail!(
                "`{word}` is not a kind of Model Access: take personal, gateway or service_account"
            );
        }
        kinds.push(kind);
    }
    Ok(kinds)
}

fn default_account_of(hub: &Value, scope: &str) -> Option<String> {
    hub["view"]["policies"]
        .as_array()?
        .iter()
        .find(|p| p["scope"] == scope)
        .and_then(|p| p["default_account"].as_str())
        .map(str::to_owned)
}

pub fn run_set(scope: &str, words: &[String]) -> Result<()> {
    let parsed: PolicyScope = serde_json::from_value(Value::String(scope.to_owned()))?;
    let kinds = kinds_of(words)?;
    runtime()?.block_on(async {
        let every = hub_reply(ClientRequest::GetModelAccess {
            req_id: ONE_SHOT_REQ_ID,
            worktree: None,
        })
        .await?;
        let hubs = every["hubs"].as_array().cloned().unwrap_or_default();
        let target = hubs
            .iter()
            .find(|h| h["hub"] == "team")
            .or_else(|| hubs.first())
            .context("this berth sees no hub")?;
        let hub = target["hub"].as_str().unwrap_or("personal").to_owned();
        let change = ModelChange::SetPolicy(AccessPolicy {
            scope: parsed,
            kinds,
            default_account: default_account_of(target, scope),
        });
        hub_reply(ClientRequest::ChangeModelAccess {
            req_id: ONE_SHOT_REQ_ID,
            hub: hub.clone(),
            change_json: serde_json::to_string(&change)?,
        })
        .await?;
        println!("set the Model Access of {scope} on the {hub} hub");
        Ok(())
    })
}
