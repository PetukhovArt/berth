use anyhow::{Context, Result};
use berth_core::{AgentId, ServerEvent};
use serde_json::Value;

use crate::channel_posts::{save_pending, Pending};
use crate::embedded_hub;
use crate::store::Store;

pub(crate) async fn list() -> Result<String> {
    let rules = embedded_hub::client()?.rules().await?;
    Ok(serde_json::to_string(&rules)?)
}

pub(crate) async fn apply(
    store: &Store,
    rule_json: &str,
    agent: Option<AgentId>,
) -> Result<String> {
    let ast: Value = serde_json::from_str(rule_json).context("the rule is not JSON")?;
    let hub = embedded_hub::client()?;
    let member = match &agent {
        Some(agent) => Some(hub.agent(agent.as_str()).await?),
        None => None,
    };
    let published = hub.publish_rule_as(&ast, member.as_deref()).await?;
    if let (Some(agent), Some(member), Some(approval)) = (agent, member, &published.approval) {
        let asked = Pending {
            channel: approval.channel.clone(),
            seq: approval.seq,
            agent,
            member,
            title: approval.title.clone(),
            options: approval.options.clone(),
        };
        if let Err(e) = save_pending(store, embedded_hub::KEY, &asked) {
            tracing::warn!(error = %e, "saving the approval request of a rule failed");
        }
    }
    Ok(serde_json::to_string(&published)?)
}

pub(crate) async fn delete(id: &str) -> Result<String> {
    embedded_hub::client()?.delete_rule(id).await?;
    Ok(serde_json::json!({ "id": id }).to_string())
}

pub(crate) fn reply(req_id: u64, result: Result<String>) -> ServerEvent {
    match result {
        Ok(json) => ServerEvent::Hub { req_id, json },
        Err(e) => ServerEvent::Error {
            req_id: Some(req_id),
            message: format!("{e:#}"),
        },
    }
}
