use super::catalog;
use super::driver::{SKILLS_CONFIG_WRITE, SKILLS_LIST};
use crate::registry::Daemon;
use anyhow::{anyhow, bail, Result};
use berth_core::acp::{AcpAgentConfig, AcpConfigGap, AcpExtension, AcpExtensionKind};
use berth_core::{host_text, AgentId, AgentKind};
use serde_json::{json, Value};
use std::fs;
use std::sync::atomic::Ordering;
use std::sync::Arc;

impl Daemon {
    pub(super) async fn acp_load_native_skills(&self, live: &super::AcpLive) -> Result<()> {
        if live.native_skills.lock().unwrap().is_none() {
            return Ok(());
        }
        let response = live.conn.request(SKILLS_LIST, json!({})).await?;
        let skills = catalog::codex_skills(&response)
            .ok_or_else(|| anyhow!("Codex did not return a skill catalog for this folder"))?;
        *live.native_skills.lock().unwrap() = Some(skills);
        Ok(())
    }

    pub(super) fn acp_refresh_catalog(
        &self,
        agent_id: &AgentId,
        live: &super::AcpLive,
    ) -> Vec<AcpExtension> {
        let profile = crate::agent::of(AgentKind::of_provider(&live.provider_id));
        let user_dir = if self.acp.skip_terminal_spawn.load(Ordering::SeqCst) {
            None
        } else {
            berth_core::codex_profiles::home(&live.provider_id)
                .or_else(|| (profile.catalog.user_dir)())
        };
        let native_skills = live.native_skills.lock().unwrap();
        let runtime = live.runtime_commands.lock().unwrap().clone();
        let (caps, options, mcp) = {
            let state = live.state.lock().unwrap();
            (state.caps.clone(), state.options.clone(), state.mcp.clone())
        };
        let built = catalog::build(
            profile,
            &live.cwd,
            catalog::CatalogSource {
                user_dir: user_dir.as_deref(),
                native_skills: native_skills.as_deref(),
            },
            &caps,
            &options,
            &mcp,
            &runtime,
        );
        *live.skills.lock().unwrap() = built.skill_paths;
        live.state.lock().unwrap().commands = built.commands;
        self.acp_push_state(agent_id, live);
        built.extensions
    }

    pub async fn acp_get_extensions(
        self: &Arc<Self>,
        agent_id: &AgentId,
    ) -> Result<Vec<AcpExtension>> {
        let live = self.acp_ensure(agent_id)?;
        let _ = live.session_id().await?;
        Ok(self.acp_refresh_catalog(agent_id, &live))
    }

    pub async fn acp_set_extension(
        self: &Arc<Self>,
        agent_id: &AgentId,
        id: &str,
        ext_kind: AcpExtensionKind,
        enabled: bool,
    ) -> Result<()> {
        let live = self.acp_ensure(agent_id)?;
        let _ = live.session_id().await?;
        let kind = AgentKind::of_provider(&live.provider_id);
        let profile = crate::agent::of(kind);
        match ext_kind {
            AcpExtensionKind::Skill => {
                if !profile.catalog.writable_skills_rpc {
                    bail!(host_text!(
                        "daemon.extensionReadOnly",
                        "Skills for this agent are read-only here"
                    ));
                }
                let extensions = self.acp_get_extensions(agent_id).await?;
                let target = extensions
                    .into_iter()
                    .find(|e| e.kind == AcpExtensionKind::Skill && (e.id == id || e.name == id))
                    .ok_or_else(|| anyhow!("skill `{id}` not found"))?;
                if target.conflict_command.is_some() {
                    bail!(host_text!(
                        "daemon.skillConflict",
                        "Skill `{name}` conflicts with a command; rename it manually and run /reload",
                        name = target.name
                    ));
                }
                let path = target
                    .path
                    .ok_or_else(|| anyhow!("skill `{id}` has no path"))?;
                live.conn
                    .request(
                        SKILLS_CONFIG_WRITE,
                        json!({"path": path, "enabled": enabled}),
                    )
                    .await
                    .map_err(|e| anyhow!("{e}"))?;
                let refreshed = self.acp_load_native_skills(&live).await;
                if refreshed.is_err() {
                    if let Some(skills) = live.native_skills.lock().unwrap().as_mut() {
                        skills.clear();
                    }
                    self.acp_refresh_catalog(agent_id, &live);
                }
                refreshed?;
            }
            AcpExtensionKind::Plugin => {
                if !profile.catalog.writable_plugins_settings {
                    bail!(host_text!(
                        "daemon.extensionReadOnly",
                        "Plugins for this agent are read-only here"
                    ));
                }
                let extensions = self.acp_get_extensions(agent_id).await?;
                let target = extensions
                    .into_iter()
                    .find(|e| e.kind == AcpExtensionKind::Plugin && (e.id == id || e.name == id))
                    .ok_or_else(|| anyhow!("plugin `{id}` not found"))?;
                let Some(user_dir) = (profile.catalog.user_dir)() else {
                    bail!("user config directory not found");
                };
                toggle_claude_plugin(&user_dir.join("settings.json"), &target.id, enabled)?;
                let project_claude = live.cwd.join(".claude");
                let project_settings = project_claude.join("settings.json");
                let local_settings = project_claude.join("settings.local.json");
                if has_plugin_override(&project_settings, &target.id)
                    || has_plugin_override(&local_settings, &target.id)
                {
                    toggle_claude_plugin(&local_settings, &target.id, enabled)?;
                }
                if !enabled {
                    let prefix = format!("{}:", target.name.to_ascii_lowercase());
                    live.runtime_commands.lock().unwrap().retain(|cmd| {
                        !cmd.name
                            .trim_start_matches('/')
                            .to_ascii_lowercase()
                            .starts_with(&prefix)
                    });
                }
            }
        }
        self.acp_refresh_catalog(agent_id, &live);
        Ok(())
    }

    pub async fn acp_get_config(self: &Arc<Self>, agent_id: &AgentId) -> Result<AcpAgentConfig> {
        let live = self.acp_ensure(agent_id)?;
        let _ = live.session_id().await?;
        let kind = AgentKind::of_provider(&live.provider_id);
        let profile = crate::agent::of(kind);
        let options = live.state.lock().unwrap().options.clone();
        let gaps = profile
            .catalog
            .config_gaps
            .iter()
            .map(|(setting, reason)| AcpConfigGap {
                setting: (*setting).to_string(),
                reason: (*reason).to_string(),
            })
            .collect();
        Ok(AcpAgentConfig {
            provider: live.provider_name.clone(),
            options,
            gaps,
        })
    }
}

fn has_plugin_override(settings_path: &std::path::Path, plugin_id: &str) -> bool {
    let Ok(text) = fs::read_to_string(settings_path) else {
        return false;
    };
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    root.get("enabledPlugins")
        .and_then(Value::as_object)
        .is_some_and(|map| map.contains_key(plugin_id))
}

fn toggle_claude_plugin(
    settings_path: &std::path::Path,
    plugin_id: &str,
    enabled: bool,
) -> Result<()> {
    let mut root: Value = if settings_path.exists() {
        serde_json::from_str(&fs::read_to_string(settings_path)?)?
    } else {
        json!({})
    };
    let obj = root
        .as_object_mut()
        .ok_or_else(|| anyhow!("settings.json is not a JSON object"))?;
    let plugins = obj
        .entry("enabledPlugins")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow!("enabledPlugins is not a JSON object"))?;
    plugins.insert(plugin_id.to_string(), json!(enabled));
    if let Some(parent) = settings_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(settings_path, serde_json::to_string_pretty(&root)?)?;
    Ok(())
}
