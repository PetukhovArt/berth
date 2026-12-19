use super::driver::{MCP_CONTROL, MCP_STATUS};
use super::AcpLive;
use crate::registry::Daemon;
use anyhow::{anyhow, ensure, Result};
use berth_core::acp::{McpAccess, McpAction, McpServer};
use berth_core::AgentId;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const PENDING_RETRY_DELAYS: &[Duration] = &[
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
];

pub(super) fn configured(servers: &[Value]) -> Vec<McpServer> {
    servers
        .iter()
        .filter_map(|server| server.get("name")?.as_str())
        .map(|name| McpServer {
            name: name.into(),
            status: None,
            error: None,
            auth_url: None,
        })
        .collect()
}

pub(super) fn configured_from_home(relative_paths: &[&str]) -> Vec<McpServer> {
    let Some(home) = berth_core::env::home_dir() else {
        return Vec::new();
    };
    configured_from_dir(&home, relative_paths)
}

pub(super) fn configured_from_dir(
    root: &std::path::Path,
    relative_paths: &[&str],
) -> Vec<McpServer> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for rel in relative_paths {
        let Ok(raw) = std::fs::read_to_string(root.join(rel)) else {
            continue;
        };
        let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(map) = doc.get("mcpServers").and_then(Value::as_object) else {
            continue;
        };
        for name in map.keys() {
            if seen.insert(name.clone()) {
                out.push(McpServer {
                    name: name.clone(),
                    status: None,
                    error: None,
                    auth_url: None,
                });
            }
        }
    }
    out
}

impl Daemon {
    pub(super) fn acp_refresh_mcp_later(self: &Arc<Self>, agent_id: &AgentId, live: &AcpLive) {
        if !live.capabilities.lock().unwrap().mcp_status {
            return;
        }
        let daemon = self.clone();
        let agent_id = agent_id.clone();
        tokio::spawn(async move {
            for delay in std::iter::once(Duration::ZERO).chain(PENDING_RETRY_DELAYS.iter().copied())
            {
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                if let Err(error) = daemon.acp_refresh_mcp(&agent_id).await {
                    tracing::debug!(agent = %agent_id, error = %error, "MCP status not refreshed");
                    return;
                }
                let has_pending = daemon.acp.get(&agent_id).is_some_and(|live| {
                    live.state
                        .lock()
                        .unwrap()
                        .mcp
                        .iter()
                        .any(|s| s.status.as_deref() == Some("pending"))
                });
                if !has_pending {
                    return;
                }
            }
        });
    }

    pub async fn acp_mcp_control(
        self: &Arc<Self>,
        agent_id: &AgentId,
        server: &str,
        action: McpAction,
    ) -> Result<()> {
        let live = self.acp_ensure(agent_id)?;
        ensure!(
            live.state.lock().unwrap().caps.mcp == McpAccess::Toggle,
            "this agent cannot manage its MCP servers"
        );
        let sid = live.session_id().await?;
        let params = json!({"sessionId": sid, "server": server, "action": action});
        let outcome = live.conn.request(MCP_CONTROL, params).await;
        let control_err = outcome.as_ref().err().map(|e| e.to_string());
        if let Some(ref error) = control_err {
            tracing::debug!(agent = %agent_id, server, error = %error, "MCP control failed");
        }
        let _ = self.acp_refresh_mcp(agent_id).await;
        if let Some(error) = control_err {
            {
                let mut state = live.state.lock().unwrap();
                if let Some(found) = state.mcp.iter_mut().find(|s| s.name == server) {
                    found.status = Some("failed".into());
                    if found.error.is_none() {
                        found.error = Some(error.clone());
                    }
                }
            }
            self.acp_push_state(agent_id, &live);
            return Err(anyhow!("{error}"));
        }
        let auth_url = outcome
            .ok()
            .and_then(|reply| reply.get("authUrl")?.as_str().map(str::to_string));
        if let Some(url) = auth_url {
            let mut state = live.state.lock().unwrap();
            if let Some(found) = state.mcp.iter_mut().find(|s| s.name == server) {
                found.auth_url = Some(url);
            }
            drop(state);
            self.acp_push_state(agent_id, &live);
        }
        Ok(())
    }

    pub async fn acp_refresh_mcp(self: &Arc<Self>, agent_id: &AgentId) -> Result<()> {
        let Some(live) = self.acp.get(agent_id) else {
            return Ok(());
        };
        if !live.capabilities.lock().unwrap().mcp_status {
            return Ok(());
        }
        let sid = live.session_id().await?;
        let reply = live
            .conn
            .request(MCP_STATUS, json!({"sessionId": sid}))
            .await
            .map_err(|error| anyhow!("{error}"))?;
        let servers: Vec<McpServer> = serde_json::from_value(reply["servers"].clone())?;
        let names_changed = {
            let mut state = live.state.lock().unwrap();
            let changed = state.mcp.len() != servers.len()
                || state
                    .mcp
                    .iter()
                    .zip(&servers)
                    .any(|(a, b)| a.name != b.name);
            state.mcp = servers;
            changed
        };
        if names_changed {
            self.acp_refresh_catalog(agent_id, &live);
        } else {
            self.acp_push_state(agent_id, &live);
        }
        Ok(())
    }
}
