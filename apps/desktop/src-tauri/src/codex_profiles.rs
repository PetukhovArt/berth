use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use berth_core::codex_profiles::{self, AUTH_ENV, FILE_AUTH_ARG, HOME_ENV};
use serde::Serialize;
use serde_json::Value;

const KEY: &str = "codex_profiles";

fn names(providers: &serde_json::Map<String, Value>) -> BTreeMap<String, String> {
    providers
        .get(KEY)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(id, _)| codex_profiles::is_profile(id))
        .filter_map(|(id, name)| Some((id.clone(), name.as_str()?.to_owned())))
        .collect()
}

fn directory(id: &str) -> Result<PathBuf, String> {
    if !names(&crate::claude_profiles::providers_object()?).contains_key(id) {
        return Err(crate::host_text!("unknownProvider", id = id));
    }
    codex_profiles::home(id).ok_or_else(|| crate::host_text!("unknownProvider", id = id))
}

pub async fn codex_profile_list() -> Result<Vec<Value>, String> {
    let found = berth_core::platform::resolve_program("codex").is_some();
    let providers = crate::claude_profiles::providers_object()?;
    let archived = crate::claude_profiles::archived_profiles(&providers);
    Ok(names(&providers).into_iter().map(|(id, name)| serde_json::json!({
        "archived": archived.contains(&id), "id": id, "name": name, "acp": true, "enabled": true, "command": null,
        "program": null, "args": null, "built_in": true, "on_by_default": false, "found": found
    })).collect())
}

pub async fn codex_profile_save(id: Option<String>, name: String) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(crate::host_text!("claudeProfileInvalidName"));
    }
    let _guard = crate::claude_profiles::PROFILE_WRITE
        .lock()
        .map_err(|error| error.to_string())?;
    let mut providers = crate::claude_profiles::providers_object()?;
    let mut profiles = names(&providers);
    let id = match id {
        Some(id) if profiles.contains_key(&id) => id,
        Some(id) => return Err(crate::host_text!("unknownProvider", id = id)),
        None => codex_profiles::new_id(),
    };
    profiles.insert(id.clone(), name.into());
    providers.insert(KEY.into(), serde_json::json!(profiles));
    crate::settings::berth_config_write("providers", Value::Object(providers))?;
    Ok(id)
}

#[derive(Default, Serialize)]
pub struct CodexProfileStatus {
    signed_in: bool,
    email: Option<String>,
    plan: Option<String>,
}

pub async fn codex_profile_status(id: String) -> Result<CodexProfileStatus, String> {
    let dir = directory(&id)?;
    if !codex_profiles::auth_file_is_private(&dir) {
        return Ok(CodexProfileStatus::default());
    }
    let binary = berth_core::platform::resolve_program("codex").ok_or_else(|| {
        crate::host_text!("launchFailed", program = "codex", error = "not installed")
    })?;
    let mut command = tokio::process::Command::new(binary);
    command
        .args(["-c", FILE_AUTH_ARG, "login", "status"])
        .current_dir(&dir)
        .env(HOME_ENV, &dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for name in AUTH_ENV {
        command.env_remove(name);
    }
    let run = async {
        crate::platform::spawn_tied(&mut command)?
            .wait_with_output()
            .await
    };
    let output = tokio::time::timeout(Duration::from_secs(12), run)
        .await
        .map_err(|_| crate::host_text!("codexProfileStatusFailed"))?
        .map_err(|_| crate::host_text!("codexProfileStatusFailed"))?;
    let status = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if output.status.success() && status.to_ascii_lowercase().contains("chatgpt") {
        let (email, plan) = crate::connectors::ai::codex_identity_at(&dir);
        return Ok(CodexProfileStatus {
            signed_in: true,
            email,
            plan,
        });
    }
    Ok(CodexProfileStatus::default())
}

pub async fn codex_profile_login_command(id: String) -> Result<String, String> {
    let dir = directory(&id)?;
    berth_core::claude_profiles::create_config_dir(&dir).map_err(|error| error.to_string())?;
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
        let dir = dir.replace('\'', "''");
        let script = format!("Remove-Item -ErrorAction SilentlyContinue {unset}; $env:CODEX_HOME = '{dir}'; Set-Location -LiteralPath '{dir}'; & codex -c cli_auth_credentials_store=file login");
        let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
        Ok(format!(
            "powershell.exe -NoProfile -EncodedCommand {}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ))
    }
    #[cfg(not(windows))]
    {
        let dir = dir.replace('\'', "'\"'\"'");
        let unset = AUTH_ENV.join(" ");
        Ok(format!("(cd '{dir}' && unset {unset} && CODEX_HOME='{dir}' codex -c 'cli_auth_credentials_store=\"file\"' login)"))
    }
}
