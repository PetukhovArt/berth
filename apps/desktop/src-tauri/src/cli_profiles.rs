use berth_core::{cli_profiles, AgentKind};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

fn names(providers: &Map<String, Value>, family: AgentKind) -> BTreeMap<String, String> {
    providers
        .get(cli_profiles::config_key(family))
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(id, _)| cli_profiles::kind(id) == Some(family))
        .filter_map(|(id, name)| Some((id.clone(), name.as_str()?.to_owned())))
        .collect()
}

fn directory(id: &str) -> Result<(AgentKind, PathBuf), String> {
    let family =
        cli_profiles::kind(id).ok_or_else(|| crate::host_text!("unknownProvider", id = id))?;
    if !names(&crate::claude_profiles::providers_object()?, family).contains_key(id) {
        return Err(crate::host_text!("unknownProvider", id = id));
    }
    let dir =
        cli_profiles::home(id).ok_or_else(|| crate::host_text!("unknownProvider", id = id))?;
    Ok((family, dir))
}

pub async fn cli_profile_list() -> Result<Vec<Value>, String> {
    let providers = crate::claude_profiles::providers_object()?;
    let archived = crate::claude_profiles::archived_profiles(&providers);
    Ok(cli_profiles::FAMILIES
        .into_iter()
        .flat_map(|family| {
            let found = family
                .program()
                .and_then(berth_core::platform::resolve_program)
                .is_some();
            let archived = &archived;
            names(&providers, family).into_iter().map(move |(id, name)| serde_json::json!({
            "archived": archived.contains(&id), "id": id, "name": name, "acp": true, "enabled": true, "command": null,
            "program": null, "args": null, "built_in": true, "on_by_default": false, "found": found
        }))
        })
        .collect())
}

pub async fn cli_profile_save(
    family: String,
    id: Option<String>,
    name: String,
) -> Result<String, String> {
    let family = AgentKind::parse(&family)
        .filter(|family| cli_profiles::FAMILIES.contains(family))
        .ok_or_else(|| crate::host_text!("unknownProvider", id = family))?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(crate::host_text!("claudeProfileInvalidName"));
    }
    let _guard = crate::claude_profiles::PROFILE_WRITE
        .lock()
        .map_err(|error| error.to_string())?;
    let mut providers = crate::claude_profiles::providers_object()?;
    let mut profiles = names(&providers, family);
    let id = match id {
        Some(id) if profiles.contains_key(&id) => id,
        Some(id) => return Err(crate::host_text!("unknownProvider", id = id)),
        None => cli_profiles::new_id(family),
    };
    profiles.insert(id.clone(), name.into());
    providers.insert(
        cli_profiles::config_key(family).into(),
        serde_json::json!(profiles),
    );
    crate::settings::berth_config_write("providers", Value::Object(providers))?;
    Ok(id)
}

#[derive(Default, Serialize)]
pub struct CliProfileStatus {
    pub(crate) signed_in: bool,
    pub(crate) email: Option<String>,
    pub(crate) plan: Option<String>,
}

pub async fn cli_profile_status(id: String) -> Result<CliProfileStatus, String> {
    let (family, dir) = directory(&id)?;
    if !dir.is_dir() {
        return Ok(CliProfileStatus::default());
    }
    cli_profiles::prepare(family, &dir).map_err(|error| error.to_string())?;
    if let Some(status) = crate::driver::cli_profile::file_status(family, &dir) {
        return Ok(status);
    }
    let program = family.program().expect("CLI family");
    let binary = berth_core::platform::resolve_program(program).ok_or_else(|| {
        crate::host_text!("launchFailed", program = program, error = "not installed")
    })?;
    let mut command = tokio::process::Command::new(binary);
    command
        .args(["login", "--status"])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    for name in cli_profiles::auth_env(family) {
        command.env_remove(name);
    }
    command.envs(cli_profiles::profile_env(family, &dir));
    let run = async { crate::platform::spawn_tied(&mut command)?.wait().await };
    let status = tokio::time::timeout(Duration::from_secs(12), run)
        .await
        .map_err(|_| {
            crate::host_text!(
                "launchFailed",
                program = program,
                error = "sign-in status timed out"
            )
        })?
        .map_err(|error| error.to_string())?;
    Ok(CliProfileStatus {
        signed_in: status.success(),
        ..Default::default()
    })
}

pub async fn cli_profile_login_command(id: String) -> Result<String, String> {
    let (family, dir) = directory(&id)?;
    let program = family.program().expect("CLI family");
    let program = berth_core::platform::resolve_program(program).ok_or_else(|| {
        crate::host_text!("launchFailed", program = program, error = "not installed")
    })?;
    cli_profiles::prepare(family, &dir).map_err(|error| error.to_string())?;
    let args = crate::driver::cli_profile::login_args(family, &dir);
    let env = cli_profiles::profile_env(family, &dir);
    let unset = cli_profiles::auth_env(family);
    #[cfg(windows)]
    {
        use base64::Engine;
        let quote =
            |value: &std::ffi::OsStr| format!("'{}'", value.to_string_lossy().replace('\'', "''"));
        let remove = unset
            .iter()
            .map(|name| format!("Env:{name}"))
            .collect::<Vec<_>>()
            .join(",");
        let set = env
            .into_iter()
            .map(|(key, value)| format!("$env:{key}={};", quote(&value)))
            .collect::<String>();
        let args = args
            .iter()
            .map(|arg| quote(arg.as_os_str()))
            .collect::<Vec<_>>()
            .join(" ");
        let script = format!("Remove-Item -ErrorAction SilentlyContinue {remove}; {set} Set-Location -LiteralPath {}; & {} {args}", quote(dir.as_os_str()), quote(program.as_os_str()));
        let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
        Ok(format!(
            "powershell.exe -NoProfile -EncodedCommand {}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ))
    }
    #[cfg(not(windows))]
    {
        let quote = |value: &std::ffi::OsStr| {
            format!("'{}'", value.to_string_lossy().replace('\'', "'\"'\"'"))
        };
        let remove = unset.join(" ");
        let set = env
            .into_iter()
            .map(|(key, value)| format!("{key}={}", quote(&value)))
            .collect::<Vec<_>>()
            .join(" ");
        let args = args
            .iter()
            .map(|arg| quote(arg.as_os_str()))
            .collect::<Vec<_>>()
            .join(" ");
        Ok(format!(
            "(cd {} && unset {remove} && {set} {} {args})",
            quote(dir.as_os_str()),
            quote(program.as_os_str())
        ))
    }
}
