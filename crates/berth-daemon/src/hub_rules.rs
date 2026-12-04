use anyhow::{Context, Result};
use berth_core::ServerEvent;
use serde_json::Value;

use crate::embedded_hub;

pub(crate) async fn list() -> Result<String> {
    let rules = embedded_hub::client()?.rules().await?;
    Ok(serde_json::to_string(&rules)?)
}

pub(crate) async fn apply(rule_json: &str) -> Result<String> {
    let ast: Value = serde_json::from_str(rule_json).context("the rule is not JSON")?;
    let published = embedded_hub::client()?.publish_rule(&ast).await?;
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
