use std::io::Read;

use anyhow::{anyhow, bail, Context, Result};
use berth_core::model_access::{
    AccessKind, AccessPolicy, ModelAccount, ModelApi, ModelRate, ModelRates, PolicyScope,
};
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

fn since_ms(text: &str) -> Result<i64> {
    let text = text.trim();
    let wrong = || anyhow!("`{text}` is not a span: write a number and d, h or m, such as 7d");
    let unit_ms: i64 = match text.chars().last() {
        Some('d') => 86_400_000,
        Some('h') => 3_600_000,
        Some('m') => 60_000,
        _ => return Err(wrong()),
    };
    let count: i64 = text[..text.len() - 1].parse().map_err(|_| wrong())?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as i64;
    Ok(now - count.saturating_mul(unit_ms))
}

pub fn run_usage(by: Option<&str>, since: Option<&str>) -> Result<()> {
    let from_ms = since.map(since_ms).transpose()?;
    runtime()?.block_on(async {
        let (hub, _) = target_hub().await?;
        let usage = hub_reply(ClientRequest::GetModelUsage {
            req_id: ONE_SHOT_REQ_ID,
            hub,
            group: by.map(str::to_owned),
            from_ms,
        })
        .await?;
        println!("{}", serde_json::to_string_pretty(&usage)?);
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

async fn target_hub() -> Result<(String, Value)> {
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
        .context("this berth sees no hub")?
        .clone();
    let hub = target["hub"].as_str().unwrap_or("personal").to_owned();
    Ok((hub, target))
}

async fn change_on(hub: &str, change: &ModelChange) -> Result<()> {
    hub_reply(ClientRequest::ChangeModelAccess {
        req_id: ONE_SHOT_REQ_ID,
        hub: hub.to_owned(),
        change_json: serde_json::to_string(change)?,
    })
    .await?;
    Ok(())
}

pub fn run_set(scope: &str, words: &[String], json: bool) -> Result<()> {
    let parsed: PolicyScope = serde_json::from_value(Value::String(scope.to_owned()))?;
    let kinds = kinds_of(words)?;
    runtime()?.block_on(async {
        let (hub, target) = target_hub().await?;
        let change = ModelChange::SetPolicy(AccessPolicy {
            scope: parsed,
            kinds: kinds.clone(),
            default_account: default_account_of(&target, scope),
        });
        change_on(&hub, &change).await?;
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "scope": scope,
                    "hub": hub,
                    "kinds": kinds,
                })
            );
        } else {
            println!("set the Model Access of {scope} on the {hub} hub");
        }
        Ok(())
    })
}

pub struct NewAccount {
    pub name: String,
    pub gateway: Option<String>,
    pub models: Vec<String>,
    pub workspaces: Vec<String>,
    pub rates: Vec<String>,
}

fn rate_of(text: &str) -> Result<(String, ModelRate)> {
    let wrong =
        || anyhow!("`{text}` is not a rate: write PREFIX=IN,OUT, such as claude-sonnet=3,15");
    let (prefix, prices) = text.split_once('=').ok_or_else(wrong)?;
    let (input, output) = prices.split_once(',').ok_or_else(wrong)?;
    let price = |p: &str| p.trim().parse::<f64>().map_err(|_| wrong());
    Ok((
        prefix.trim().to_owned(),
        ModelRate {
            input: price(input)?,
            output: price(output)?,
            cache_read: None,
            cache_write_5m: None,
            cache_write_1h: None,
        },
    ))
}

fn secret_from_stdin() -> Result<String> {
    let mut secret = String::new();
    std::io::stdin().read_to_string(&mut secret)?;
    let secret = secret.trim().to_owned();
    if secret.is_empty() {
        bail!("no secret on stdin: pipe the token or API key in, such as `berth access account add <name> ... < key.txt`");
    }
    Ok(secret)
}

pub fn run_account_add(new: NewAccount, json: bool) -> Result<()> {
    let rates: ModelRates = new
        .rates
        .iter()
        .map(|r| rate_of(r))
        .collect::<Result<_>>()?;
    let kind = if new.gateway.is_some() {
        AccessKind::Gateway
    } else {
        AccessKind::ServiceAccount
    };
    let secret = secret_from_stdin()?;
    runtime()?.block_on(async {
        let (hub, _) = target_hub().await?;
        change_on(
            &hub,
            &ModelChange::SaveAccount {
                id: None,
                account: ModelAccount {
                    name: new.name.clone(),
                    kind,
                    api: ModelApi::Anthropic,
                    models: new.models,
                    workspaces: new.workspaces,
                    rates,
                },
                base_url: new.gateway,
            },
        )
        .await?;
        change_on(
            &hub,
            &ModelChange::SetSecret {
                account: new.name.clone(),
                secret,
            },
        )
        .await?;
        if json {
            println!(
                "{}",
                serde_json::json!({ "ok": true, "account": new.name, "hub": hub })
            );
        } else {
            println!("added the Model Account {} on the {hub} hub", new.name);
        }
        Ok(())
    })
}

pub fn run_account_rotate(name: &str, json: bool) -> Result<()> {
    let secret = secret_from_stdin()?;
    runtime()?.block_on(async {
        let (hub, _) = target_hub().await?;
        change_on(
            &hub,
            &ModelChange::SetSecret {
                account: name.to_owned(),
                secret,
            },
        )
        .await?;
        if json {
            println!(
                "{}",
                serde_json::json!({ "ok": true, "account": name, "hub": hub })
            );
        } else {
            println!("replaced the secret of {name} on the {hub} hub");
        }
        Ok(())
    })
}

pub fn run_account_rm(name: &str, json: bool) -> Result<()> {
    runtime()?.block_on(async {
        let (hub, _) = target_hub().await?;
        change_on(
            &hub,
            &ModelChange::DeleteAccount {
                account: name.to_owned(),
            },
        )
        .await?;
        if json {
            println!(
                "{}",
                serde_json::json!({ "ok": true, "account": name, "hub": hub })
            );
        } else {
            println!("removed the Model Account {name} from the {hub} hub");
        }
        Ok(())
    })
}
