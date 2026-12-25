use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::connectors::secrets::{self, Lookup};

const LEGACY_TOKEN_ID: &str = "remote-pairing-token";
const DEVICES_ID: &str = "remote-devices";
const DEFAULT_NAME: &str = "Default";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Full,
    ReadOnly,
    Session(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: u64,
    pub name: String,
    pub scope: Scope,
    pub token: String,
    pub created_at: u64,
    #[serde(default)]
    pub diffs: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceInfo {
    pub id: u64,
    pub name: String,
    pub scope: Scope,
    pub created_at: u64,
    pub diffs: bool,
}

#[derive(Debug, Serialize)]
pub struct Pairing {
    pub url: String,
    pub qr_svg: Option<String>,
}

impl Device {
    pub fn info(&self) -> DeviceInfo {
        DeviceInfo {
            id: self.id,
            name: self.name.clone(),
            scope: self.scope.clone(),
            created_at: self.created_at,
            diffs: self.diffs,
        }
    }
}

pub fn fresh(devices: &[Device], name: &str, scope: Scope, token: String, now: u64) -> Device {
    Device {
        id: devices.iter().map(|device| device.id).max().unwrap_or(0) + 1,
        name: name.trim().to_owned(),
        scope,
        token,
        created_at: now,
        diffs: false,
    }
}

pub fn default_device(token: String, now: u64) -> Device {
    fresh(&[], DEFAULT_NAME, Scope::Full, token, now)
}

pub fn load(now: u64, mint: impl Fn() -> Result<String, String>) -> Result<Vec<Device>, String> {
    match secrets::lookup(DEVICES_ID) {
        Lookup::Found(text) => {
            let devices: Vec<Device> =
                serde_json::from_str(&text).map_err(|error| error.to_string())?;
            if !devices.is_empty() {
                return Ok(devices);
            }
        }
        Lookup::Missing => {}
        Lookup::Failed(message) => return Err(message),
    }
    let token = match secrets::lookup(LEGACY_TOKEN_ID) {
        Lookup::Found(token) => token,
        Lookup::Missing => mint()?,
        Lookup::Failed(message) => return Err(message),
    };
    let devices = vec![default_device(token, now)];
    save(&devices)?;
    Ok(devices)
}

pub fn save(devices: &[Device]) -> Result<(), String> {
    let text = serde_json::to_string(devices).map_err(|error| error.to_string())?;
    secrets::save(DEVICES_ID, &text)
}

const READ_ONLY_COMMANDS: &[&str] = &[
    "berth_watch",
    "berth_attach",
    "berth_resize",
    "berth_detach",
    "berth_mark_seen",
    "settings_watch",
    "connectors_watch",
    "agent_session_watch",
    "fs_watch",
    "fs_unwatch",
    "connectors_list",
    "connector_asset",
    "forge_inbox",
    "forge_for_worktree",
    "forge_change_request",
    "forge_diff",
    "forge_discussions",
    "forge_pipeline",
    "forge_file",
    "forge_source",
    "project_repo_url",
    "merge_watch_list",
    "jira_search",
    "jira_issue",
    "confluence_search",
    "confluence_page",
    "platform_info",
    "settings_read",
    "berth_idle_timeout_read",
    "berth_session_archive_after_read",
    "berth_restore_sessions_read",
    "berth_flag_read",
    "berth_worktree_base_read",
    "providers_read",
    "acp_agent_log",
    "agent_sessions_list",
    "agent_session_transcript",
    "search_conversations",
    "agent_subagent_transcript",
    "slash_commands",
    "review_queue",
    "review_adapter",
    "fs_read_text",
    "html_preview_open",
    "fs_read_doc",
    "fs_read_binary",
    "fs_list_markdown",
    "fs_list_dirs",
    "history_projects",
    "worktree_changes",
    "worktree_commits",
    "worktree_git_state",
];

const READ_ONLY_REQUESTS: &[&str] = &[
    "Hello",
    "Subscribe",
    "Attach",
    "Detach",
    "Resize",
    "ListBranches",
    "ListOrphanedSessions",
    "MarkAgentSeen",
    "GetMetrics",
    "GetUsageLimits",
    "GetTaskNote",
    "GetProjectSetup",
    "ListTriggers",
    "ListChannels",
    "ListOpenQuestions",
    "ReadChannel",
    "GetChannelPresence",
    "GetAgentChannelKeys",
    "GetChannelTouched",
    "GetOverlaps",
    "ListChannelGrants",
    "GetHub",
    "GetHubProviders",
    "ListRules",
    "ListRuleCanvas",
    "ListWorkspaceWorktrees",
    "ListMachines",
    "GetOrg",
    "ListLocalChannels",
    "ReadLocalChannel",
    "ListDefinitions",
    "ListApps",
    "ReadApp",
    "CheckRule",
    "GetModelAccess",
    "GetUsage",
    "GetModelUsage",
];

fn acts_as_agent(request: &Value) -> bool {
    request
        .get("ReadChannel")
        .and_then(|read| read.get("agent"))
        .is_some_and(|agent| !agent.is_null())
}

fn request_kind(request: &Value) -> Option<&str> {
    match request {
        Value::String(kind) => Some(kind),
        Value::Object(map) if map.len() == 1 => map.keys().next().map(String::as_str),
        _ => None,
    }
}

pub fn permits(scope: &Scope, cmd: &str, args: &Value) -> bool {
    match scope {
        Scope::Full => true,
        Scope::Session(_) => false,
        Scope::ReadOnly if cmd == "berth_call" => args.get("request").is_some_and(|request| {
            !acts_as_agent(request)
                && request_kind(request).is_some_and(|kind| READ_ONLY_REQUESTS.contains(&kind))
        }),
        Scope::ReadOnly => READ_ONLY_COMMANDS.contains(&cmd),
    }
}
