use crate::subscription_quota::QuotaWindow;
use berth_core::{cli_profiles, AgentKind};
use serde::Deserialize;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

const FAMILY: AgentKind = AgentKind::Antigravity;
const DISABLE_AUTO_UPDATE_ENV: (&str, &str) = ("AGY_CLI_DISABLE_AUTO_UPDATE", "true");

pub(crate) async fn read(profile: Option<&str>) -> Result<Vec<QuotaWindow>, String> {
    let binary = FAMILY
        .program()
        .and_then(berth_core::platform::resolve_program)
        .ok_or(crate::host_text!("quotaUnavailable"))?;
    let mut command = Command::new(binary);
    command
        .args(["usage", "--json"])
        .env(DISABLE_AUTO_UPDATE_ENV.0, DISABLE_AUTO_UPDATE_ENV.1)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some(id) = profile {
        let home = cli_profiles::home(id)
            .filter(|_| cli_profiles::kind(id) == Some(FAMILY))
            .filter(|dir| cli_profiles::antigravity_data_dir(dir).is_dir())
            .ok_or(crate::host_text!("quotaUnavailable"))?;
        cli_profiles::prepare(FAMILY, &home).map_err(|_| crate::host_text!("quotaUnavailable"))?;
        command.current_dir(&home);
        for var in cli_profiles::auth_env(FAMILY) {
            command.env_remove(var);
        }
        command.envs(cli_profiles::profile_env(FAMILY, &home));
    }

    let output = tokio::time::timeout(Duration::from_secs(12), async {
        crate::platform::spawn_tied(&mut command)?
            .wait_with_output()
            .await
    })
    .await
    .map_err(|_| crate::host_text!("quotaTimeout"))?
    .map_err(|_| crate::host_text!("quotaUnavailable"))?;
    if !output.status.success() {
        return Err(crate::host_text!("quotaUnavailable"));
    }
    decode(&output.stdout)
}

#[derive(Deserialize)]
struct Report {
    status: String,
    command: UsageCommand,
}

#[derive(Deserialize)]
struct UsageCommand {
    name: String,
    data: UsageData,
}

#[derive(Deserialize)]
struct UsageData {
    groups: Vec<Group>,
}

#[derive(Deserialize)]
struct Group {
    name: String,
    description: Option<String>,
    buckets: Vec<Bucket>,
}

#[derive(Deserialize)]
struct Bucket {
    window: String,
    remaining_fraction: Option<f64>,
    reset_time: Option<String>,
}

fn decode(bytes: &[u8]) -> Result<Vec<QuotaWindow>, String> {
    let report: Report =
        serde_json::from_slice(bytes).map_err(|_| crate::host_text!("quotaUnavailable"))?;
    if report.status != "SUCCESS" || report.command.name != "usage" {
        return Err(crate::host_text!("quotaUnavailable"));
    }
    let mut windows = Vec::new();
    for group in report.command.data.groups {
        let models = group
            .description
            .as_deref()
            .and_then(|description| description.strip_prefix("Models within this group: "))
            .into_iter()
            .flat_map(|list| list.split(','))
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        for bucket in group.buckets {
            let duration_minutes = match bucket.window.as_str() {
                "5h" => 5 * 60,
                "weekly" => 7 * 24 * 60,
                _ => continue,
            };
            let remaining_percent = bucket
                .remaining_fraction
                .filter(|value| (0.0..=1.0).contains(value))
                .map(|value| value * 100.0);
            if remaining_percent.is_none() {
                continue;
            }
            windows.push(QuotaWindow {
                group: Some(group.name.clone()),
                models: models.clone(),
                duration_minutes,
                remaining_percent,
                reset_at: bucket.reset_time,
                resets_at_ms: None,
                used_usd: None,
                limit_usd: None,
            });
        }
    }
    if windows.is_empty() {
        return Err(crate::host_text!("quotaUnavailable"));
    }
    Ok(windows)
}
