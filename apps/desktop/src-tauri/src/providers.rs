use berth_core::provider_config::{self, ProviderRow};

const LOG_BYTES_SHOWN: u64 = 64 * 1024;

pub async fn providers_read() -> Result<Vec<ProviderRow>, String> {
    provider_config::providers_read(&berth_core::paths::config_path())
}

pub async fn providers_write(id: String, acp: bool, enabled: bool) -> Result<(), String> {
    provider_config::providers_write(&berth_core::paths::config_path(), id, acp, enabled)
}

pub async fn providers_save_acp(
    id: String,
    name: String,
    command: String,
    args: Vec<String>,
    create_only: Option<bool>,
) -> Result<(), String> {
    provider_config::providers_save_acp(
        &berth_core::paths::config_path(),
        id,
        name,
        command,
        args,
        create_only,
    )
}

pub async fn providers_remove_acp(id: String) -> Result<(), String> {
    provider_config::providers_remove_acp(&berth_core::paths::config_path(), id)
}

pub async fn acp_agent_log(agent: String) -> Result<String, String> {
    if agent.is_empty() || !agent.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(crate::host_text!("invalidAgentId"));
    }
    let path = berth_core::paths::acp_log_path(&agent);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(e.to_string()),
    };
    let start = bytes.len().saturating_sub(LOG_BYTES_SHOWN as usize);
    Ok(String::from_utf8_lossy(&bytes[start..]).into_owned())
}
