use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use berth_core::claude_profiles::{self, AUTH_ENV};
use serde::Serialize;
use serde_json::{Map, Value};

const KEY: &str = "claude_profiles";
const GIT_HOSTS: &str = "claude_profile_git_hosts";
static WRITE: Mutex<()> = Mutex::new(());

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

fn providers_object() -> Result<Map<String, Value>, String> {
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
    Ok(names(&providers).into_iter().map(|(id, name)| serde_json::json!({
        "git_hosts": scopes.get(&id).cloned().unwrap_or_default(),
        "id": id, "name": name, "acp": true, "enabled": true, "command": null,
        "program": null, "args": null, "built_in": true, "on_by_default": false, "found": found
    })).collect())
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

pub async fn claude_profile_git_origin(repo: String) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || {
        berth_core::git_remote::git_origin_host(&PathBuf::from(repo))
    })
    .await
    .map_err(|error| error.to_string())
}

pub async fn claude_profile_save(
    id: Option<String>,
    name: String,
    git_hosts: Option<Vec<String>>,
) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(crate::host_text!("claudeProfileInvalidName"));
    }
    let _guard = WRITE.lock().map_err(|error| error.to_string())?;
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
                berth_core::git_remote::normalize_git_host(host)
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
