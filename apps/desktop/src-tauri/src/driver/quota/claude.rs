use super::percentage;
use crate::subscription_quota::QuotaWindow;
use berth_core::claude_profiles;
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

fn read_json(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn headers(token: &str) -> Result<reqwest::header::HeaderValue, String> {
    let mut value = reqwest::header::HeaderValue::from_str(&format!("Bearer {token}"))
        .map_err(|_| crate::host_text!("quotaUnavailable"))?;
    value.set_sensitive(true);
    Ok(value)
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|_| crate::host_text!("quotaUnavailable"))
}

async fn get(request: reqwest::RequestBuilder) -> Result<Value, String> {
    let reply = request
        .send()
        .await
        .map_err(|_| crate::host_text!("quotaUnavailable"))?;
    if !reply.status().is_success() {
        return Err(crate::host_text!(
            "quotaHttp",
            status = reply.status().as_u16()
        ));
    }
    reply
        .json()
        .await
        .map_err(|_| crate::host_text!("quotaUnavailable"))
}

pub(super) async fn read(profile: Option<&str>) -> Result<Vec<QuotaWindow>, String> {
    let dir = match profile {
        Some(id) => {
            let dir =
                claude_profiles::config_dir(id).ok_or(crate::host_text!("quotaUnavailable"))?;
            if claude_profiles::gateway_dir(&dir).is_dir() {
                return crate::claude_profiles::claude_profile_quota(id.to_owned()).await;
            }
            dir
        }
        None => {
            let dir = claude_profiles::shared_config_dir()
                .ok_or(crate::host_text!("quotaUnavailable"))?;
            if berth_core::env::non_empty("ANTHROPIC_BASE_URL").is_some()
                || read_json(&dir.join("settings.json")).is_some_and(|settings| {
                    nonempty(&settings["env"]["ANTHROPIC_BASE_URL"]).is_some()
                })
            {
                return Ok(Vec::new());
            }
            dir
        }
    };
    let Some(credentials) = read_json(&dir.join(".credentials.json")) else {
        return Ok(Vec::new());
    };
    let Some(token) = nonempty(&credentials["claudeAiOauth"]["accessToken"]) else {
        return Ok(Vec::new());
    };
    let result = get(client()?
        .get("https://api.anthropic.com/api/oauth/usage")
        .header(reqwest::header::AUTHORIZATION, headers(token)?)
        .header("anthropic-beta", "oauth-2025-04-20"))
    .await?;
    Ok([("five_hour", 300), ("seven_day", 10080)]
        .into_iter()
        .filter_map(|(key, minutes)| {
            let window = &result[key];
            Some(QuotaWindow {
                duration_minutes: minutes,
                remaining_percent: Some(percentage(&window["utilization"])?),
                reset_at: window["resets_at"].as_str().map(str::to_owned),
                ..Default::default()
            })
        })
        .collect())
}
