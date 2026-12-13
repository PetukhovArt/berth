use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use berth_core::{env, AgentId, AgentKind};
use berth_hub::{RolePhase, RoleSignal};
use rusqlite::OptionalExtension;
use serde_json::Value;

use crate::rule_hubs::RuleHubs;
use crate::store::Store;

const AGY_SPAWN: &str = "invoke_subagent";
const AGY_REPLY: &str = "send_message";
const CLAUDE_HANDBACK: &str = "SubagentHandback";

struct Seen {
    role: String,
    phase: RolePhase,
    last_message: Option<String>,
}

fn text<'a>(payload: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| payload.get(*key).and_then(Value::as_str))
        .filter(|s| !s.trim().is_empty())
}

fn started(role: &str) -> Seen {
    Seen {
        role: role.to_owned(),
        phase: RolePhase::Started,
        last_message: None,
    }
}

fn ended(role: &str, last_message: Option<&str>) -> Seen {
    Seen {
        role: role.to_owned(),
        phase: RolePhase::Ended,
        last_message: last_message.map(str::to_owned),
    }
}

fn subagent_hook_roles(event: &str, payload: &Value) -> Vec<Seen> {
    let role = text(payload, &["agent_type", "subagentType"]);
    let last = text(payload, &["last_assistant_message", "lastAssistantMessage"]);
    match (event, role) {
        ("SubagentStart", Some(role)) => vec![started(role)],
        ("SubagentStop", Some(role)) => vec![ended(role, last)],
        ("PreToolUse", Some(role)) if text(payload, &["tool_name"]) == Some(CLAUDE_HANDBACK) => {
            vec![ended(role, payload["tool_input"]["message"].as_str())]
        }
        _ => Vec::new(),
    }
}

fn agy_child_roles() -> &'static Mutex<HashMap<String, String>> {
    static CHILDREN: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    CHILDREN.get_or_init(Default::default)
}

fn agy_spawned_roles(args: &Value) -> Vec<String> {
    let one = |spec: &Value| spec["TypeName"].as_str().map(str::to_owned);
    match args["Subagents"].as_array() {
        Some(specs) => specs.iter().filter_map(one).collect(),
        None => one(args).into_iter().collect(),
    }
}

fn agy_tool_roles(event: &str, payload: &Value) -> Vec<Seen> {
    let tool = payload["toolCall"]["name"].as_str();
    let args = &payload["toolCall"]["args"];
    match (event, tool) {
        ("PreToolUse", Some(AGY_SPAWN)) => agy_spawned_roles(args)
            .iter()
            .map(|role| started(role))
            .collect(),
        ("PostToolUse", Some(AGY_SPAWN)) => {
            let result = payload["result"].as_str().unwrap_or_default();
            let children = result
                .split("\"conversationId\"")
                .skip(1)
                .filter_map(|rest| rest.split('"').nth(1).map(str::to_owned));
            let mut known = agy_child_roles().lock().unwrap();
            for (child, role) in children.zip(agy_spawned_roles(args)) {
                known.insert(child, role);
            }
            Vec::new()
        }
        ("PreToolUse", Some(AGY_REPLY)) => {
            let child = payload["conversationId"].as_str().unwrap_or_default();
            let role = agy_child_roles().lock().unwrap().remove(child);
            role.map(|role| vec![ended(&role, args["Message"].as_str())])
                .unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

fn roles_in_hook(event: &str, payload: &Value) -> Vec<Seen> {
    let mut seen = subagent_hook_roles(event, payload);
    seen.extend(agy_tool_roles(event, payload));
    seen
}

fn last_json_block(message: &str) -> Option<Value> {
    let (_, rest) = message.rsplit_once("```json")?;
    let (block, _) = rest.split_once("```")?;
    serde_json::from_str(block.trim()).ok()
}

pub(crate) fn placed(store: &Store, agent: &AgentId) -> bool {
    placement(store, agent).is_some()
}

impl crate::registry::Daemon {
    pub(crate) fn placed_chat_hooks(&self, provider_id: &str, cwd: &Path) -> Vec<(String, String)> {
        let Some(terminal) = crate::agent::terminal(AgentKind::of_provider(provider_id)) else {
            return Vec::new();
        };
        if let Err(e) = (terminal.hooks.install)(cwd) {
            tracing::warn!(error = %e, cwd = %cwd.display(), "hook install failed");
        }
        vec![
            (
                env::API_URL.into(),
                format!("http://127.0.0.1:{}", self.hook_env.port),
            ),
            (env::API_TOKEN.into(), self.hook_env.token.clone()),
        ]
    }
}

fn placement(store: &Store, agent: &AgentId) -> Option<(String, String)> {
    store
        .conn()
        .query_row(
            "SELECT hub_key, work FROM agent_placements WHERE agent_id = ?1",
            [agent.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten()
}

pub(crate) fn observe_placed_agent_hook(
    store: &Arc<Store>,
    agent: &AgentId,
    event: &str,
    body: &str,
) {
    let Some((hub_key, work)) = placement(store, agent) else {
        return;
    };
    let Ok(payload) = serde_json::from_str::<Value>(body) else {
        return;
    };
    let signals: Vec<RoleSignal> = roles_in_hook(event, &payload)
        .into_iter()
        .map(|seen| RoleSignal {
            work: work.clone(),
            role: seen.role,
            phase: seen.phase,
            report: seen.last_message.as_deref().and_then(last_json_block),
        })
        .collect();
    if signals.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let hubs = RuleHubs::now();
        let Some((_, hub)) = hubs
            .reachable()
            .into_iter()
            .find(|(key, _)| *key == hub_key)
        else {
            return;
        };
        for signal in &signals {
            if let Err(e) = hub.role_signal(signal).await {
                tracing::debug!(work = %signal.work, role = %signal.role, error = %e, "telling the hub about a role failed");
            }
        }
    });
}
