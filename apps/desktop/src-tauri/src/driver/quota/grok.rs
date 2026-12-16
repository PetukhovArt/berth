use super::{json_rpc, percentage};
use crate::subscription_quota::QuotaWindow;
use berth_core::{cli_profiles, AgentKind};
use std::time::Duration;

pub(super) async fn read(profile: Option<&str>) -> Result<Vec<QuotaWindow>, String> {
    use serde_json::json;
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

    const UNAVAILABLE: &str = "Grok subscription quota unavailable";
    let program = berth_core::platform::resolve_program("grok").ok_or(UNAVAILABLE)?;
    let mut command = tokio::process::Command::new(program);
    command
        .args(["agent", "stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some(id) = profile {
        let home = cli_profiles::home(id)
            .filter(|dir| dir.join("auth.json").is_file())
            .ok_or(UNAVAILABLE)?;
        cli_profiles::prepare(AgentKind::Grok, &home).map_err(|_| UNAVAILABLE)?;
        for key in cli_profiles::auth_env(AgentKind::Grok) {
            command.env_remove(key);
        }
        command
            .envs(cli_profiles::profile_env(AgentKind::Grok, &home))
            .args(cli_profiles::arguments(AgentKind::Grok, &home))
            .current_dir(&home);
    }
    let mut child = crate::platform::spawn_tied(&mut command).map_err(|_| UNAVAILABLE)?;
    let mut stdin = child.stdin.take().ok_or(UNAVAILABLE)?;
    let stdout = child.stdout.take().ok_or(UNAVAILABLE)?;
    let mut lines = BufReader::new(stdout.take(256 * 1024)).lines();
    let result = tokio::time::timeout(Duration::from_secs(12), async {
        json_rpc::write_message(&mut stdin, json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": 1, "clientCapabilities": {}, "clientInfo": {"name": "berth", "version": env!("CARGO_PKG_VERSION")}}
        })).await?;
        json_rpc::read_result(&mut lines, 1).await?;
        json_rpc::write_message(&mut stdin, json!({
            "jsonrpc": "2.0", "id": 2, "method": "_x.ai/billing", "params": {}
        })).await?;
        json_rpc::read_result(&mut lines, 2).await
    }).await;
    drop(stdin);
    let _ = child.start_kill();
    let _ = child.wait().await;
    let result = result
        .map_err(|_| crate::host_text!("quotaTimeout"))?
        .map_err(|_| UNAVAILABLE)?;
    let config = &result["config"];
    let period = &config["currentPeriod"];
    let duration_minutes = match period["type"].as_str() {
        Some("USAGE_PERIOD_TYPE_WEEKLY") => 10080,
        Some("USAGE_PERIOD_TYPE_MONTHLY") => 43200,
        Some("USAGE_PERIOD_TYPE_DAILY") => 1440,
        _ => return Ok(Vec::new()),
    };
    let Some(remaining_percent) = percentage(&config["creditUsagePercent"]) else {
        return Ok(Vec::new());
    };
    Ok(vec![QuotaWindow {
        duration_minutes,
        remaining_percent: Some(remaining_percent),
        reset_at: period["end"].as_str().map(str::to_owned),
        ..Default::default()
    }])
}
