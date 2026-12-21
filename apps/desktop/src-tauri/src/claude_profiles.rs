use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use crate::subscription_quota::QuotaWindow;
use berth_core::claude_profiles::{self, AUTH_ENV};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const KEY: &str = "claude_profiles";
const LIMITS: &str = "claude_profile_limits";
const GIT_HOSTS: &str = "claude_profile_git_hosts";
pub(crate) static PROFILE_WRITE: Mutex<()> = Mutex::new(());

fn names(providers: &Map<String, Value>) -> BTreeMap<String, String> {
    providers
        .get(KEY)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(id, _)| claude_profiles::is_profile(id))
        .filter_map(|(id, name)| Some((id.clone(), name.as_str()?.to_owned())))
        .collect()
}

pub(crate) fn providers_object() -> Result<Map<String, Value>, String> {
    let config = crate::settings::berth_config_object(&berth_core::paths::config_path())?;
    Ok(config
        .get("providers")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default())
}

pub async fn claude_profile_list() -> Result<Vec<Value>, String> {
    let found = berth_core::platform::resolve_program("claude").is_some();
    let providers = providers_object()?;
    let scopes = git_scopes(&providers);
    let limits = quota_configs(&providers);
    let archived = archived_profiles(&providers);
    Ok(names(&providers).into_iter().map(|(id, name)| serde_json::json!({
        "git_hosts": scopes.get(&id).cloned().unwrap_or_default(), "limits": limits.get(&id),
        "archived": archived.contains(&id),
        "id": id, "name": name, "acp": true, "enabled": true, "command": null,
        "program": null, "args": null, "built_in": true, "on_by_default": false, "found": found
    })).collect())
}

pub(crate) async fn launch_profiles(repo: String) -> Result<Vec<Value>, String> {
    let providers = providers_object()?;
    let profiles = names(&providers);
    if profiles.is_empty() {
        return Ok(Vec::new());
    }
    let archived = archived_profiles(&providers);
    let scopes = git_scopes(&providers);
    let origin = if scopes.is_empty() {
        None
    } else {
        claude_profile_git_origin(repo).await?
    };
    let found = berth_core::platform::resolve_program("claude").is_some();
    Ok(profiles
        .into_iter()
        .filter(|(id, _)| !archived.contains(id))
        .filter(|(id, _)| {
            scopes.get(id).is_none_or(|hosts| {
                hosts.is_empty()
                    || origin
                        .as_ref()
                        .is_some_and(|origin| hosts.iter().any(|scope| origin.matches(scope)))
            })
        })
        .map(|(id, name)| serde_json::json!({ "id": id, "name": name, "found": found }))
        .collect())
}

fn directory(id: &str) -> Result<PathBuf, String> {
    if !names(&providers_object()?).contains_key(id) {
        return Err(crate::host_text!("unknownProvider", id = id));
    }
    claude_profiles::config_dir(id).ok_or_else(|| crate::host_text!("unknownProvider", id = id))
}

fn git_scopes(providers: &Map<String, Value>) -> BTreeMap<String, Vec<String>> {
    providers
        .get(GIT_HOSTS)
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub async fn claude_profile_git_origin(
    repo: String,
) -> Result<Option<berth_core::git_remote::GitOriginScope>, String> {
    tokio::task::spawn_blocking(move || {
        berth_core::git_remote::git_origin_scope(&PathBuf::from(repo))
    })
    .await
    .map_err(|error| error.to_string())
}

pub async fn claude_profile_save(
    id: Option<String>,
    name: String,
    git_hosts: Option<Vec<String>>,
    limits: Option<QuotaConfig>,
) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(crate::host_text!("claudeProfileInvalidName"));
    }
    let _guard = PROFILE_WRITE.lock().map_err(|error| error.to_string())?;
    let mut providers = providers_object()?;
    let mut profiles = names(&providers);
    let id = match id {
        Some(id) if profiles.contains_key(&id) => id,
        Some(id) => return Err(crate::host_text!("unknownProvider", id = id)),
        None => claude_profiles::new_id(),
    };
    profiles.insert(id.clone(), name.into());
    providers.insert(KEY.into(), serde_json::json!(profiles));
    if let Some(hosts) = git_hosts {
        let mut scopes = git_scopes(&providers);
        let mut normalized = hosts
            .iter()
            .map(|host| {
                berth_core::git_remote::normalize_git_scope(host)
                    .ok_or_else(|| crate::host_text!("claudeProfileInvalidGitHost"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        normalized.sort();
        normalized.dedup();
        if normalized.is_empty() {
            scopes.remove(&id);
        } else {
            scopes.insert(id.clone(), normalized);
        }
        providers.insert(GIT_HOSTS.into(), serde_json::json!(scopes));
    }

    if let Some(mut config) = limits {
        let mut configs = quota_configs(&providers);
        match config.source.as_str() {
            "none" => {
                configs.remove(&id);
            }
            "omnistat" => {
                let profile = claude_profiles::config_dir(&id).ok_or("Unknown profile")?;
                let (_, endpoint) = quota_credentials(&profile, &config.url)?;
                if config
                    .daily_limit_usd
                    .is_some_and(|budget| !budget.is_finite() || budget <= 0.0)
                {
                    return Err(crate::host_text!("quotaInvalidBudget"));
                }
                config.url = endpoint.origin().ascii_serialization();
                configs.insert(id.clone(), config);
            }
            _ => return Err(crate::host_text!("quotaInvalidSource")),
        }
        providers.insert(LIMITS.into(), serde_json::json!(configs));
    }
    crate::settings::berth_config_write("providers", Value::Object(providers))?;
    Ok(id)
}

#[derive(Serialize)]
pub struct ProfileStatus {
    signed_in: bool,
    gateway: bool,
    gateway_configured: bool,
    email: Option<String>,
}

pub async fn claude_profile_status(id: String) -> Result<ProfileStatus, String> {
    let dir = directory(&id)?;
    let signed_out = ProfileStatus {
        signed_in: false,
        gateway: false,
        gateway_configured: false,
        email: None,
    };
    if claude_profiles::gateway_dir(&dir).exists() {
        return Ok(ProfileStatus {
            gateway: true,
            gateway_configured: matches!(claude_profiles::gateway_settings(&dir), Ok(Some(_))),
            ..signed_out
        });
    }
    if !dir.is_dir() {
        return Ok(signed_out);
    }
    let mut command = tokio::process::Command::new("claude");
    command
        .args(["auth", "status"])
        .current_dir(&dir)
        .env("CLAUDE_CONFIG_DIR", &dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    for name in AUTH_ENV {
        command.env_remove(name);
    }
    let run = async {
        crate::platform::spawn_tied(&mut command)?
            .wait_with_output()
            .await
    };
    let output = tokio::time::timeout(Duration::from_secs(15), run)
        .await
        .map_err(|_| crate::host_text!("claudeProfileStatusFailed"))?
        .map_err(|error| crate::host_text!("launchFailed", program = "claude", error = error))?;
    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| crate::host_text!("claudeProfileStatusFailed"))?;
    match json.get("loggedIn").and_then(Value::as_bool) {
        Some(false) => Ok(signed_out),
        Some(true) if output.status.success() => Ok(ProfileStatus {
            signed_in: true,
            gateway: false,
            gateway_configured: false,
            email: json.get("email").and_then(Value::as_str).map(str::to_owned),
        }),
        _ => Err(crate::host_text!("claudeProfileStatusFailed")),
    }
}

pub async fn claude_profile_gateway_path(id: String) -> Result<String, String> {
    let profile = directory(&id)?;
    let gateway = claude_profiles::gateway_dir(&profile);
    if !gateway.exists()
        && (profile.join("projects").exists()
            || profile.join(".credentials.json").exists()
            || claude_profile_status(id).await?.signed_in)
    {
        return Err(crate::host_text!("claudeProfileGatewayInUse"));
    }
    claude_profiles::create_config_dir(&gateway).map_err(|err| err.to_string())?;
    let path = gateway.join("settings.json");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    berth_core::platform::owner_only(&mut options);
    let file = options.open(&path);
    match file {
        Ok(mut file) => file
            .write_all(
                br#"{
  "env": {
    "ANTHROPIC_BASE_URL": "",
    "ANTHROPIC_AUTH_TOKEN": "",
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1"
  }
}
"#,
            )
            .map_err(|err| err.to_string())?,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err.to_string()),
    }
    Ok(path.to_string_lossy().into_owned())
}

pub async fn claude_profile_login_command(id: String) -> Result<String, String> {
    let dir = directory(&id)?;
    if claude_profiles::gateway_dir(&dir).exists() {
        return Err(crate::host_text!("claudeProfileGatewayInUse"));
    }
    claude_profiles::create_config_dir(&dir).map_err(|error| error.to_string())?;
    let dir = dir
        .to_str()
        .ok_or_else(|| crate::host_text!("claudeProfilePathFailed"))?;
    #[cfg(windows)]
    {
        use base64::Engine;
        let unset = AUTH_ENV
            .iter()
            .map(|name| format!("Env:{name}"))
            .collect::<Vec<_>>()
            .join(",");
        let escaped = dir.replace('\'', "''");
        let script = format!("Remove-Item -ErrorAction SilentlyContinue {unset}; $env:CLAUDE_CONFIG_DIR = '{escaped}'; Set-Location -LiteralPath '{escaped}'; & claude auth login");
        let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
        Ok(format!(
            "powershell.exe -NoProfile -EncodedCommand {}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ))
    }
    #[cfg(not(windows))]
    {
        let escaped = dir.replace('\'', "'\"'\"'");
        let unset = AUTH_ENV.join(" ");
        Ok(format!(
            "(cd '{escaped}' && unset {unset} && CLAUDE_CONFIG_DIR='{escaped}' claude auth login)"
        ))
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaConfig {
    source: String,
    url: String,
    daily_limit_usd: Option<f64>,
}

fn quota_configs(providers: &Map<String, Value>) -> BTreeMap<String, QuotaConfig> {
    providers
        .get(LIMITS)
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn quota_credentials(
    dir: &std::path::Path,
    origin: &str,
) -> Result<(reqwest::header::HeaderValue, reqwest::Url), String> {
    let path = claude_profiles::gateway_settings(dir)
        .map_err(|_| crate::host_text!("quotaGatewayUnavailable"))?
        .ok_or(crate::host_text!("quotaGatewayUnavailable"))?;
    let text =
        std::fs::read_to_string(path).map_err(|_| crate::host_text!("quotaGatewayUnavailable"))?;
    let json: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| crate::host_text!("quotaGatewayUnavailable"))?;
    let env = |name| json.get("env")?.get(name)?.as_str();
    let gateway = env("ANTHROPIC_BASE_URL")
        .and_then(|raw| reqwest::Url::parse(raw).ok())
        .ok_or(crate::host_text!("quotaGatewayUnavailable"))?;
    let origin = reqwest::Url::parse(origin).map_err(|_| crate::host_text!("quotaInvalidUrl"))?;
    let local_http = origin
        .host_str()
        .and_then(|host| host.parse::<std::net::Ipv4Addr>().ok())
        .is_some_and(|ip| ip.is_private() || ip.is_loopback());
    if (origin.scheme() != "https" && !(origin.scheme() == "http" && local_http))
        || origin.host_str() != gateway.host_str()
        || !origin.has_host()
        || origin.path() != "/"
        || !origin.username().is_empty()
        || origin.password().is_some()
        || origin.query().is_some()
        || origin.fragment().is_some()
    {
        return Err(crate::host_text!("quotaHostMismatch"));
    }
    let key = env("ANTHROPIC_AUTH_TOKEN")
        .filter(|key| !key.trim().is_empty())
        .ok_or(crate::host_text!("quotaGatewayUnavailable"))?;
    let mut auth = reqwest::header::HeaderValue::from_str(&format!("Bearer {key}"))
        .map_err(|_| crate::host_text!("quotaGatewayUnavailable"))?;
    auth.set_sensitive(true);
    Ok((auth, origin))
}

#[derive(Deserialize)]
struct OmniQuota {
    usage: OmniPeriods,
}

#[derive(Deserialize)]
struct OmniPeriods {
    daily: Option<OmniWindow>,
    weekly: Option<OmniWindow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OmniWindow {
    cost_usd: Option<f64>,
    used_usd: Option<f64>,
    limit_usd: Option<f64>,
    used_percent: Option<f64>,
    reset_at: Option<String>,
}

impl OmniWindow {
    fn quota(self, duration_minutes: u32, fallback: Option<f64>) -> QuotaWindow {
        let limit_usd = self
            .limit_usd
            .or(fallback)
            .filter(|n| n.is_finite() && *n > 0.0);
        let used_usd = self
            .used_usd
            .or(self.cost_usd)
            .filter(|n| n.is_finite() && *n >= 0.0);
        let used_percent = self.used_percent.filter(|n| n.is_finite()).or_else(|| {
            used_usd
                .zip(limit_usd)
                .map(|(used, limit)| used / limit * 100.0)
        });
        QuotaWindow {
            duration_minutes,
            used_usd,
            limit_usd,
            reset_at: self.reset_at,
            remaining_percent: used_percent.map(|n| (100.0 - n).clamp(0.0, 100.0)),
            ..Default::default()
        }
    }
}

pub async fn claude_profile_quota(id: String) -> Result<Vec<QuotaWindow>, String> {
    let Some(config) = quota_configs(&providers_object()?).remove(&id) else {
        return Ok(Vec::new());
    };
    if config.source != "omnistat" {
        return Ok(Vec::new());
    }
    let (auth, mut endpoint) = quota_credentials(&directory(&id)?, &config.url)?;
    endpoint.set_path("/api/status");
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(6))
        .build()
        .map_err(|_| crate::host_text!("quotaUnavailable"))?;
    let response = client
        .get(endpoint)
        .header(reqwest::header::AUTHORIZATION, auth)
        .send()
        .await
        .map_err(|_| crate::host_text!("quotaUnavailable"))?;
    if !response.status().is_success() {
        return Err(crate::host_text!(
            "quotaHttp",
            status = response.status().as_u16()
        ));
    }
    let body: OmniQuota = response
        .json()
        .await
        .map_err(|_| crate::host_text!("quotaUnavailable"))?;
    Ok(body
        .usage
        .daily
        .into_iter()
        .map(|w| w.quota(1440, config.daily_limit_usd))
        .chain(body.usage.weekly.into_iter().map(|w| w.quota(10080, None)))
        .collect())
}

const ARCHIVED: &str = "archived_subscription_profiles";

pub(crate) fn archived_profiles(
    providers: &Map<String, Value>,
) -> std::collections::BTreeSet<String> {
    providers
        .get(ARCHIVED)
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub async fn subscription_profile_archive(id: String, archived: bool) -> Result<(), String> {
    let _guard = PROFILE_WRITE.lock().map_err(|error| error.to_string())?;
    let mut providers = providers_object()?;
    let key = if claude_profiles::is_profile(&id) {
        KEY
    } else if berth_core::codex_profiles::is_profile(&id) {
        "codex_profiles"
    } else if let Some(kind) = berth_core::cli_profiles::kind(&id) {
        berth_core::cli_profiles::config_key(kind)
    } else {
        return Err(crate::host_text!("unknownProvider", id = id));
    };
    if !providers
        .get(key)
        .and_then(|profiles| profiles.get(&id))
        .is_some_and(Value::is_string)
    {
        return Err(crate::host_text!("unknownProvider", id = id));
    }
    let mut profiles = archived_profiles(&providers);
    if archived {
        profiles.insert(id);
    } else {
        profiles.remove(&id);
    }
    providers.insert(ARCHIVED.into(), serde_json::json!(profiles));
    crate::settings::berth_config_write("providers", Value::Object(providers))
}
