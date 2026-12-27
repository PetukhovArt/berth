use anyhow::Result;
use berth_core::{model_access::cost, TokenUsage};
use serde_json::json;

pub(crate) async fn read() -> Result<String> {
    let mut hubs = Vec::new();
    let rates = crate::config::Config::load().model_rates;
    for (hub_key, hub) in crate::rule_hubs::RuleHubs::now().reachable() {
        hubs.push(match hub.factory().await {
            Ok(mut view) => {
                for report in view
                    .items
                    .iter_mut()
                    .filter_map(|item| item.latest.as_mut())
                {
                    report.cost_usd = report
                        .by_model
                        .take()
                        .filter(|models| !models.is_empty())
                        .and_then(|by_model| cost(&TokenUsage { by_model }, &rates));
                }
                json!({ "hub": hub_key, "view": view })
            }
            Err(e) => json!({ "hub": hub_key, "error": format!("{e:#}") }),
        });
    }
    Ok(serde_json::to_string(&json!({ "hubs": hubs }))?)
}
