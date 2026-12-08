use anyhow::Result;
use serde_json::json;

pub(crate) async fn read() -> Result<String> {
    let mut hubs = Vec::new();
    for (hub_key, hub) in crate::rule_hubs::RuleHubs::now().reachable() {
        hubs.push(match hub.factory().await {
            Ok(view) => json!({ "hub": hub_key, "view": view }),
            Err(e) => json!({ "hub": hub_key, "error": format!("{e:#}") }),
        });
    }
    Ok(serde_json::to_string(&json!({ "hubs": hubs }))?)
}
