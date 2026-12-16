use crate::subscription_quota::QuotaWindow;
use berth_core::{claude_profiles, cli_profiles, AgentKind};
use serde_json::Value;

mod antigravity;
mod claude;
mod codex;
mod grok;
mod json_rpc;

pub(crate) async fn read(id: &str) -> Result<Vec<QuotaWindow>, String> {
    match id {
        "claude" => claude::read(None).await,
        "grok" => grok::read(None).await,
        "codex" => codex::read(None).await,
        "antigravity" => antigravity::read(None).await,
        _ => {
            let (kind, config_key) = if claude_profiles::is_profile(id) {
                (AgentKind::Claude, "claude_profiles")
            } else if berth_core::codex_profiles::is_profile(id) {
                (AgentKind::Codex, "codex_profiles")
            } else if let Some(kind) = cli_profiles::kind(id) {
                (kind, cli_profiles::config_key(kind))
            } else {
                return Ok(Vec::new());
            };
            let settings = crate::claude_profiles::providers_object()?;
            if !settings
                .get(config_key)
                .and_then(|value| value.get(id))
                .is_some_and(Value::is_string)
            {
                return Ok(Vec::new());
            }
            match kind {
                AgentKind::Claude => claude::read(Some(id)).await,
                AgentKind::Grok => grok::read(Some(id)).await,
                AgentKind::Codex => codex::read(Some(id)).await,
                AgentKind::Antigravity => antigravity::read(Some(id)).await,
                _ => Ok(Vec::new()),
            }
        }
    }
}

fn percentage(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|v| v.is_finite() && (0.0..=100.0).contains(v))
        .map(|v| 100.0 - v)
}
