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
    subagent: Option<String>,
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
        subagent: None,
    }
}

fn ended(role: &str, last_message: Option<&str>) -> Seen {
    Seen {
        role: role.to_owned(),
        phase: RolePhase::Ended,
        last_message: last_message.map(str::to_owned),
        subagent: None,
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

fn child_id(scope: &str, child: &str) -> String {
    let digest = berth_core::webhooks::hmac_sha256(scope.as_bytes(), child.as_bytes());
    format!(
        "{:032x}",
        u128::from_be_bytes(digest[..16].try_into().unwrap())
    )
}

fn agy_tool_roles(scope: &str, event: &str, payload: &Value) -> Vec<Seen> {
    let tool = payload["toolCall"]["name"].as_str();
    let args = &payload["toolCall"]["args"];
    match (event, tool) {
        ("PostToolUse", Some(AGY_SPAWN)) => {
            let result = payload["result"].as_str().unwrap_or_default();
            let children = result
                .split("\"conversationId\"")
                .skip(1)
                .map(|rest| rest.split('"').nth(1));
            let mut known = agy_child_roles().lock().unwrap();
            children
                .zip(agy_spawned_roles(args))
                .filter_map(|(child, role)| {
                    let id = child_id(scope, child.filter(|s| !s.trim().is_empty())?);
                    let mut seen = started(&role);
                    known.insert(id.clone(), role);
                    seen.subagent = Some(id);
                    Some(seen)
                })
                .collect()
        }
        ("PreToolUse", Some(AGY_REPLY)) => {
            let Some(child) = text(payload, &["conversationId"]) else {
                return vec![];
            };
            let id = child_id(scope, child);
            let role = agy_child_roles().lock().unwrap().remove(&id);
            role.map(|role| {
                let mut seen = ended(&role, args["Message"].as_str());
                seen.subagent = Some(id);
                vec![seen]
            })
            .unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

fn roles_in_hook(scope: &str, event: &str, payload: &Value) -> Vec<Seen> {
    let mut seen = subagent_hook_roles(event, payload);
    if let Some(child) = text(payload, &["agent_id", "subagent_id", "subagentId"]) {
        for role in &mut seen {
            role.subagent = Some(child_id(scope, child));
        }
    }
    seen.extend(agy_tool_roles(scope, event, payload));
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
    let scope = format!("{hub_key}\0{work}\0{agent}");
    let signals: Vec<_> = roles_in_hook(&scope, event, &payload)
        .into_iter()
        .map(|seen| {
            (
                seen.subagent,
                RoleSignal {
                    work: work.clone(),
                    role: seen.role,
                    phase: seen.phase,
                    report: seen.last_message.as_deref().and_then(last_json_block),
                },
            )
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
        for (subagent, signal) in &signals {
            if let Err(e) = hub.subagent_signal(signal, subagent.as_deref()).await {
                tracing::debug!(work = %signal.work, role = %signal.role, error = %e, "telling the hub about a role failed");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn child_ids_join_handbacks_and_stops_only_in_their_placement() {
        let start = json!({"agent_id":"child", "agent_type":"role"});
        let end = json!({"subagentId":"child","subagentType":"role"});
        let handback = json!({"agent_id":"child","agent_type":"role","tool_name":CLAUDE_HANDBACK});
        let id = |scope, event, payload| {
            roles_in_hook(scope, event, payload)[0]
                .subagent
                .clone()
                .unwrap()
        };
        let initial = id("work", "SubagentStart", &start);
        assert_eq!(initial.len(), 32);
        assert_eq!(initial, id("work", "PreToolUse", &handback));
        assert_eq!(initial, id("work", "SubagentStop", &end));
        assert_ne!(initial, id("other", "SubagentStop", &end));
    }

    #[test]
    fn placements_do_not_share_antigravity_conversation_ids() {
        let spawn = json!({"toolCall":{"name":AGY_SPAWN,"args":{"TypeName":"role"}},
                          "result":r#"{"conversationId":"child"}"#});
        let reply = json!({"toolCall":{"name":AGY_REPLY},"conversationId":"child"});
        let mut starts = roles_in_hook("hub-a", "PreToolUse", &spawn);
        starts.extend(roles_in_hook("hub-a", "PostToolUse", &spawn));
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].phase, RolePhase::Started);
        assert!(roles_in_hook("hub-b", "PreToolUse", &reply).is_empty());
        let seen = roles_in_hook("hub-a", "PreToolUse", &reply);
        assert_eq!(seen[0].subagent, Some(child_id("hub-a", "child")));
        assert_eq!(starts[0].subagent, seen[0].subagent);
        assert_eq!(seen[0].role, "role");
    }
}
