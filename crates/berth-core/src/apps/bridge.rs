use serde::Serialize;

use super::ast::AppManifest;

pub const BRIDGE_VERSION: u16 = 1;
pub const BRIDGE_ACCEPTS: [u16; 1] = [1];
pub const APP_TAG: &str = "app";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AppPermission {
    pub key: &'static str,
    pub may: &'static str,
    pub publisher_needs: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BridgeTool {
    pub name: &'static str,
    pub permission: &'static str,
    pub returns: &'static str,
}

pub static PERMISSIONS: [AppPermission; 5] = [
    AppPermission {
        key: "sessions.read",
        may: "read your Sessions",
        publisher_needs: None,
    },
    AppPermission {
        key: "channels.read",
        may: "read Channels",
        publisher_needs: Some("channels.read"),
    },
    AppPermission {
        key: "channels.post",
        may: "post to Channels",
        publisher_needs: Some("channels.post"),
    },
    AppPermission {
        key: "rules.read",
        may: "read rules and their runs",
        publisher_needs: Some("rules.read"),
    },
    AppPermission {
        key: "rules.write",
        may: "start your personal rules",
        publisher_needs: Some("rules.write"),
    },
];

pub static TOOLS: [BridgeTool; 6] = [
    BridgeTool {
        name: "sessions_list",
        permission: "sessions.read",
        returns:
            "the reader's Sessions: id, name, Agent Kind, status, Attention, Project and branch",
    },
    BridgeTool {
        name: "channels_list",
        permission: "channels.read",
        returns: "the Channels the reader is in",
    },
    BridgeTool {
        name: "channel_read",
        permission: "channels.read",
        returns: "the entries of one Channel",
    },
    BridgeTool {
        name: "channel_post",
        permission: "channels.post",
        returns: "the posted entry, tagged `app`",
    },
    BridgeTool {
        name: "rule_runs",
        permission: "rules.read",
        returns: "rules with their runs: each run's Event kind, time and step states",
    },
    BridgeTool {
        name: "event_emit",
        permission: "rules.write",
        returns:
            "the id of the `app.called` Event queued for your personal rules; one per App every 5 s",
    },
];

pub fn permission(key: &str) -> Option<&'static AppPermission> {
    PERMISSIONS.iter().find(|permission| permission.key == key)
}

pub fn tool(name: &str) -> Option<&'static BridgeTool> {
    TOOLS.iter().find(|tool| tool.name == name)
}

pub fn allowed(manifest: &AppManifest, tool_name: &str) -> Result<(), String> {
    let Some(found) = tool(tool_name) else {
        return Err(format!("the App Bridge has no tool `{tool_name}`"));
    };
    if manifest
        .permissions
        .iter()
        .any(|listed| listed == found.permission)
    {
        return Ok(());
    }
    let may = permission(found.permission).map_or(found.permission, |known| known.may);
    Err(format!(
        "App `{}` may not {may}: its manifest does not list `{}`",
        manifest.name, found.permission
    ))
}

#[derive(Serialize)]
struct Catalogue {
    version: u16,
    accepts: &'static [u16],
    permissions: &'static [AppPermission],
    tools: &'static [BridgeTool],
}

pub fn catalogue_json() -> String {
    let catalogue = Catalogue {
        version: BRIDGE_VERSION,
        accepts: &BRIDGE_ACCEPTS,
        permissions: &PERMISSIONS,
        tools: &TOOLS,
    };
    let mut text = serde_json::to_string_pretty(&catalogue).unwrap_or_default();
    text.push('\n');
    text
}
