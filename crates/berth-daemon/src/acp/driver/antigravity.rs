use super::{STEER, STEER_REJECTED};
use crate::acp::wire::{Wire, WireIn};
use berth_core::AgentKind;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use tokio::sync::mpsc;

mod subagents;
use subagents::Subagents;

const ORCHESTRATOR_PLANNER_OPT: &str = "orchestrator_planner";
const ORCHESTRATOR_EXECUTOR_OPT: &str = "orchestrator_executor";
const PLANNER_BASES: [&str; 4] = [
    "gemini-4-neon",
    "gemini-4-carbon",
    "gemini-4-argon",
    "claude-opus-5-5",
];
const EXECUTOR_PRIORITY_BASES: [&str; 4] = [
    "gemini-4-hydrogen",
    "gemini-helium",
    "claude-sonnet-5-5",
    "gemini-4-neon",
];

pub(in crate::acp) fn retains_context_on_reconnect(provider: &str) -> bool {
    AgentKind::of_provider(provider) == AgentKind::Antigravity
}

pub(super) fn steering(mut native: Wire, settings_path: Option<PathBuf>) -> Wire {
    let (to_chat, inbound) = mpsc::unbounded_channel();
    let (outbound, mut from_chat) = mpsc::unbounded_channel::<String>();
    let process = native.process.clone();
    tokio::spawn(async move {
        let mut steering = Steering::with_settings(settings_path);
        loop {
            tokio::select! {
                line = from_chat.recv() => {
                    let Some(line) = line else { break };
                    let (to_agent, reply) = steering.request(line);
                    if let Some(line) = to_agent {
                        if native.outbound.send(line).is_err() {
                            break;
                        }
                    }
                    if let Some(reply) = reply {
                        let _ = to_chat.send(WireIn::line(reply.to_string()));
                    }
                }
                frame = native.inbound.recv() => {
                    match frame {
                        Some(WireIn::Line { text, read_at }) => {
                            if let Some(text) = steering.inbound(text, |text| {
                                let _ = to_chat.send(WireIn::Line { text, read_at });
                            }) {
                                let _ = to_chat.send(WireIn::Line { text, read_at });
                            }
                        }
                        Some(exited @ WireIn::Exited(_)) => {
                            if let Some(turn) = steering.turn.take() {
                                turn.subagents.finish("stopped", |text| {
                                    let _ = to_chat.send(WireIn::line(text));
                                });
                            }
                            let _ = to_chat.send(exited);
                            break;
                        }
                        None => break,
                    }
                }
            }
        }
    });
    Wire {
        inbound,
        outbound,
        process,
    }
}

#[derive(Default)]
struct Steering {
    initialize: Option<u64>,
    enabled: bool,
    turn: Option<Turn>,
    settings_path: Option<PathBuf>,
    available_models: Vec<(String, String)>,
    last_raw_config_options: Vec<Value>,
    option_requests: HashSet<u64>,
}

struct Turn {
    subagents: Subagents,
    original: u64,
    latest: u64,
    pending: HashSet<u64>,
    latest_reply: Option<Value>,
    steer_failure: Option<Value>,
}

impl Steering {
    fn with_settings(settings_path: Option<PathBuf>) -> Self {
        Self {
            settings_path,
            ..Self::default()
        }
    }

    fn request(&mut self, line: String) -> (Option<String>, Option<Value>) {
        let Ok(mut frame) = serde_json::from_str::<Value>(&line) else {
            return (Some(line), None);
        };
        let Some(id) = frame["id"].as_u64() else {
            return (Some(line), None);
        };
        match frame["method"].as_str() {
            Some("initialize") => self.initialize = Some(id),
            Some("session/new" | "session/load" | "session/resume") => {
                self.option_requests.insert(id);
            }
            Some("session/set_config_option") => {
                let config_id = frame["params"]["configId"].as_str().unwrap_or_default();
                if config_id == ORCHESTRATOR_PLANNER_OPT || config_id == ORCHESTRATOR_EXECUTOR_OPT {
                    return (
                        None,
                        Some(self.set_orchestrator_option(id, config_id, &frame["params"])),
                    );
                }
                self.option_requests.insert(id);
            }
            Some("session/prompt") => {
                self.turn = Some(Turn {
                    subagents: Subagents::new(&frame["params"]["sessionId"]),
                    original: id,
                    latest: id,
                    pending: HashSet::from([id]),
                    latest_reply: None,
                    steer_failure: None,
                });
            }
            Some(STEER) => {
                let Some(turn) = self.turn.as_mut().filter(|_| self.enabled) else {
                    return (
                        None,
                        Some(json!({
                            "jsonrpc": "2.0", "id": id, "error": {
                                "code": STEER_REJECTED, "message": "no Antigravity turn is ready for steering"
                            }
                        })),
                    );
                };
                frame["method"] = json!("session/prompt");
                turn.latest = id;
                turn.pending.insert(id);
                return (
                    Some(frame.to_string()),
                    Some(json!({
                        "jsonrpc": "2.0", "id": id, "result": {}
                    })),
                );
            }
            _ => {}
        }
        (Some(line), None)
    }

    fn set_orchestrator_option(&self, id: u64, config_id: &str, params: &Value) -> Value {
        let Some(value) = params["value"].as_str().filter(|v| !v.is_empty()) else {
            return json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32602, "message": "invalid orchestrator model value"}
            });
        };
        let Some(path) = self.settings_path.as_deref() else {
            return json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32602, "message": "Antigravity settings path is unavailable"}
            });
        };
        let known = self.available_models.iter().any(|(_, name)| name == value);
        if !known {
            return json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32602, "message": format!("unknown orchestrator model {value:?}")}
            });
        }
        let field = if config_id == ORCHESTRATOR_PLANNER_OPT {
            "planner"
        } else {
            "executor"
        };
        if let Err(err) = write_orchestrator_setting(path, field, value) {
            return json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32000, "message": format!("could not update settings.json: {err}")}
            });
        }
        let enriched = self.enriched_config_options(&self.last_raw_config_options);
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {"configOptions": enriched}
        })
    }

    fn capture_available_models(&mut self, result: &Value) {
        let Some(list) = result
            .pointer("/models/availableModels")
            .and_then(Value::as_array)
        else {
            return;
        };
        let mut models = Vec::new();
        for entry in list {
            let model_id = entry
                .get("modelId")
                .or_else(|| entry.get("id"))
                .and_then(Value::as_str);
            let name = entry.get("name").and_then(Value::as_str);
            if let (Some(id), Some(name)) = (model_id, name) {
                models.push((id.to_string(), name.to_string()));
            }
        }
        if !models.is_empty() {
            self.available_models = models;
        }
    }

    fn raw_without_synthetic(options: &[Value]) -> Vec<Value> {
        options
            .iter()
            .filter(|opt| {
                !matches!(
                    opt.get("id").and_then(Value::as_str),
                    Some(ORCHESTRATOR_PLANNER_OPT | ORCHESTRATOR_EXECUTOR_OPT)
                )
            })
            .cloned()
            .collect()
    }

    fn enriched_config_options(&self, raw: &[Value]) -> Vec<Value> {
        let mut out = raw.to_vec();
        let has_orchestrator_model = raw.iter().any(|opt| {
            opt.get("category").and_then(Value::as_str) == Some("model")
                && opt
                    .get("options")
                    .and_then(Value::as_array)
                    .is_some_and(|entries| {
                        entries.iter().any(|entry| {
                            let val = entry
                                .get("value")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            let name = entry
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            val.to_ascii_lowercase().contains("orchestrator")
                                || name.to_ascii_lowercase().contains("orchestrator")
                        })
                    })
        });
        if has_orchestrator_model
            && !self.available_models.is_empty()
            && self.settings_path.is_some()
        {
            out.extend(self.build_orchestrator_options());
        }
        out
    }

    fn build_orchestrator_options(&self) -> Vec<Value> {
        let (planner_current, executor_current) = self
            .settings_path
            .as_deref()
            .map(read_orchestrator_settings)
            .unwrap_or((None, None));
        let variants: Vec<&(String, String)> = self
            .available_models
            .iter()
            .filter(|(id, name)| {
                !id.to_ascii_lowercase().contains("orchestrator")
                    && name.ends_with(')')
                    && name.contains(" (")
            })
            .collect();
        if variants.is_empty() {
            return Vec::new();
        }
        let mut planner_items: Vec<&(String, String)> = variants
            .iter()
            .copied()
            .filter(|(id, _)| {
                PLANNER_BASES.iter().any(|base| {
                    id.starts_with(base) && id.as_bytes().get(base.len()) == Some(&b'-')
                })
            })
            .collect();
        if planner_items.is_empty() {
            planner_items = variants.clone();
        }
        let mut executor_items: Vec<&(String, String)> = Vec::with_capacity(variants.len());
        for base in EXECUTOR_PRIORITY_BASES {
            for item in &variants {
                if item.0.starts_with(base) && item.0.as_bytes().get(base.len()) == Some(&b'-') {
                    executor_items.push(*item);
                }
            }
        }
        for item in &variants {
            if !executor_items
                .iter()
                .any(|existing| existing.0 == item.0 && existing.1 == item.1)
            {
                executor_items.push(*item);
            }
        }
        vec![
            build_role_select(
                ORCHESTRATOR_PLANNER_OPT,
                "Orchestrator Planner",
                planner_items,
                &self.available_models,
                planner_current.as_deref(),
            ),
            build_role_select(
                ORCHESTRATOR_EXECUTOR_OPT,
                "Orchestrator Executor",
                executor_items,
                &self.available_models,
                executor_current.as_deref(),
            ),
        ]
    }

    fn inbound(&mut self, line: String, mut send: impl FnMut(String)) -> Option<String> {
        let Ok(mut frame) = serde_json::from_str::<Value>(&line) else {
            return Some(line);
        };
        if let Some(turn) = &mut self.turn {
            turn.subagents.observe(&frame, &mut send);
        }
        if frame.get("method").and_then(Value::as_str) == Some("session/update")
            && frame
                .pointer("/params/update/sessionUpdate")
                .and_then(Value::as_str)
                == Some("config_option_update")
        {
            if let Some(opts) = frame
                .pointer("/params/update/configOptions")
                .and_then(Value::as_array)
            {
                let raw = Self::raw_without_synthetic(opts);
                let enriched = self.enriched_config_options(&raw);
                self.last_raw_config_options = raw;
                frame["params"]["update"]["configOptions"] = Value::Array(enriched);
                return Some(frame.to_string());
            }
            return Some(line);
        }
        let Some(id) = frame["id"]
            .as_u64()
            .filter(|_| frame.get("method").is_none())
        else {
            return Some(line);
        };
        if self.initialize == Some(id) {
            self.initialize = None;
            self.enabled = supports_steering(&frame["result"]);
            if self.enabled {
                frame["result"]["agentCapabilities"]["_meta"]["berth"]["steer"] = json!(true);
                return Some(frame.to_string());
            }
        }
        if self.option_requests.remove(&id) {
            let mut modified = false;
            if let Some(result) = frame.get_mut("result") {
                self.capture_available_models(result);
                if let Some(opts) = result.get("configOptions").and_then(Value::as_array) {
                    let raw = Self::raw_without_synthetic(opts);
                    let enriched = self.enriched_config_options(&raw);
                    self.last_raw_config_options = raw;
                    if enriched.len() != opts.len() {
                        result["configOptions"] = Value::Array(enriched);
                        modified = true;
                    }
                }
            }
            if modified {
                return Some(frame.to_string());
            }
        }
        let Some(turn) = self.turn.as_mut().filter(|turn| turn.pending.contains(&id)) else {
            return Some(line);
        };
        turn.pending.remove(&id);
        if id != turn.original && frame.get("error").is_some() {
            turn.steer_failure = Some(frame.clone());
        }
        if id == turn.latest {
            turn.latest_reply = Some(frame);
        }
        if !turn.pending.is_empty() {
            return None;
        }
        let turn = self.turn.take().unwrap();
        let mut reply = turn.steer_failure.or(turn.latest_reply).unwrap();
        let status = match reply["result"]["stopReason"].as_str() {
            _ if reply.get("error").is_some() => "failed",
            Some("end_turn") => "completed",
            _ => "stopped",
        };
        turn.subagents.finish(status, send);
        reply["id"] = json!(turn.original);
        Some(reply.to_string())
    }
}

fn build_role_select<'a>(
    id: &str,
    label: &str,
    mut items: Vec<&'a (String, String)>,
    all_models: &'a [(String, String)],
    current: Option<&str>,
) -> Value {
    let mut current_value = String::new();
    if let Some(target) = current {
        if items.iter().any(|(_, name)| name == target) {
            current_value = target.to_string();
        } else if let Some(extra) = all_models.iter().find(|(_, name)| name == target) {
            items.push(extra);
            current_value = target.to_string();
        }
    }
    if current_value.is_empty() {
        current_value = items
            .first()
            .map(|(_, name)| name.clone())
            .unwrap_or_default();
    }
    let options: Vec<Value> = items
        .into_iter()
        .map(|(model_id, name)| {
            json!({
                "value": name,
                "name": name,
                "description": model_id,
            })
        })
        .collect();
    json!({
        "id": id,
        "name": label,
        "category": "other",
        "type": "select",
        "currentValue": current_value,
        "options": options,
    })
}

fn read_orchestrator_settings(path: &Path) -> (Option<String>, Option<String>) {
    let Ok(text) = fs::read_to_string(path) else {
        return (None, None);
    };
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        return (None, None);
    };
    let planner = root
        .pointer("/orchestrator/planner")
        .and_then(Value::as_str)
        .map(str::to_string);
    let executor = root
        .pointer("/orchestrator/executor")
        .and_then(Value::as_str)
        .map(str::to_string);
    (planner, executor)
}

fn write_orchestrator_setting(path: &Path, field: &str, value: &str) -> std::io::Result<()> {
    let mut root: Value = match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_| json!({})),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(err) => return Err(err),
    };
    let Some(obj) = root.as_object_mut() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "settings.json root is not an object",
        ));
    };
    let orch = obj.entry("orchestrator").or_insert_with(|| json!({}));
    let Some(orch_obj) = orch.as_object_mut() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "settings.json orchestrator field is not an object",
        ));
    };
    orch_obj.insert(field.to_string(), Value::String(value.to_string()));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let serialized = serde_json::to_string_pretty(&root)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &serialized)?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        fs::write(path, &serialized)?;
    }
    Ok(())
}

fn supports_steering(result: &Value) -> bool {
    let info = &result["agentInfo"];
    if info["name"] != "Antigravity ACP Server" {
        return false;
    }
    let mut version = info["version"].as_str().unwrap_or_default().split('.');
    let major = version.next().and_then(|part| part.parse::<u32>().ok());
    let minor = version.next().and_then(|part| part.parse::<u32>().ok());
    matches!((major, minor), (Some(1), Some(5..)) | (Some(2..), Some(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_session_new() -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "sessionId": "s1",
                "configOptions": [
                    {
                        "id": "model",
                        "name": "Model",
                        "category": "model",
                        "type": "select",
                        "currentValue": "gemini-pro-orchestrator-neon",
                        "options": [
                            {"value": "gemini-4-neon", "name": "Gemini Neon"},
                            {"value": "gemini-pro-orchestrator-neon", "name": "Orchestrator (Neon)"}
                        ]
                    }
                ],
                "models": {
                    "availableModels": [
                        {"modelId": "gemini-4-neon-xhigh", "name": "Gemini Neon (XHigh)"},
                        {"modelId": "gemini-4-neon-high", "name": "Gemini Neon (High)"},
                        {"modelId": "gemini-4-carbon-high", "name": "Gemini Carbon (High)"},
                        {"modelId": "gemini-4-hydrogen-medium", "name": "Gemini Hydrogen (Medium)"},
                        {"modelId": "gemini-helium-low", "name": "Gemini Helium (Low)"},
                        {"modelId": "claude-sonnet-5-5-medium", "name": "Claude Sonnet 5.5 (Medium)"},
                        {"modelId": "claude-opus-5-5-high", "name": "Claude Opus 5.5 (High)"},
                        {"modelId": "gemini-pro-orchestrator-neon", "name": "Orchestrator (Neon)"}
                    ]
                }
            }
        })
    }

    #[test]
    fn injects_orchestrator_options_and_persists_settings() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("settings.json");
        fs::write(
            &settings,
            serde_json::to_string_pretty(&json!({
                "theme": "dark",
                "orchestrator": {
                    "planner": "Gemini Neon (XHigh)",
                    "executor": "Claude Sonnet 5.5 (Medium)"
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let mut steering = Steering::with_settings(Some(settings.clone()));
        let (forwarded, _) = steering.request(
            json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {}}).to_string(),
        );
        assert!(forwarded.is_some());

        let inbound = steering
            .inbound(sample_session_new().to_string(), |_| {})
            .expect("session/new passed through");
        let parsed: Value = serde_json::from_str(&inbound).unwrap();
        let opts = parsed["result"]["configOptions"].as_array().unwrap();
        let planner = opts
            .iter()
            .find(|o| o["id"] == ORCHESTRATOR_PLANNER_OPT)
            .expect("planner injected");
        let executor = opts
            .iter()
            .find(|o| o["id"] == ORCHESTRATOR_EXECUTOR_OPT)
            .expect("executor injected");
        assert_eq!(planner["currentValue"], "Gemini Neon (XHigh)");
        assert_eq!(executor["currentValue"], "Claude Sonnet 5.5 (Medium)");
        assert_eq!(executor["options"][0]["value"], "Gemini Hydrogen (Medium)");

        let (to_agent, reply) = steering.request(
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "session/set_config_option",
                "params": {
                    "sessionId": "s1",
                    "configId": ORCHESTRATOR_EXECUTOR_OPT,
                    "value": "Gemini Helium (Low)"
                }
            })
            .to_string(),
        );
        assert!(to_agent.is_none());
        let reply = reply.expect("synthetic reply returned");
        let updated_exec = reply["result"]["configOptions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["id"] == ORCHESTRATOR_EXECUTOR_OPT)
            .unwrap();
        assert_eq!(updated_exec["currentValue"], "Gemini Helium (Low)");

        let saved: Value = serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(saved["theme"], "dark");
        assert_eq!(saved["orchestrator"]["planner"], "Gemini Neon (XHigh)");
        assert_eq!(saved["orchestrator"]["executor"], "Gemini Helium (Low)");

        let notif = steering
            .inbound(
                json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "s1",
                        "update": {
                            "sessionUpdate": "config_option_update",
                            "configOptions": [{
                                "id": "model",
                                "name": "Model",
                                "category": "model",
                                "type": "select",
                                "currentValue": "gemini-pro-orchestrator-neon",
                                "options": [{"value": "gemini-pro-orchestrator-neon", "name": "Orchestrator (Neon)"}]
                            }]
                        }
                    }
                })
                .to_string(),
                |_| {},
            )
            .expect("notification passed through");
        let notif_parsed: Value = serde_json::from_str(&notif).unwrap();
        let notif_opts = notif_parsed["params"]["update"]["configOptions"]
            .as_array()
            .unwrap();
        assert!(notif_opts
            .iter()
            .any(|o| o["id"] == ORCHESTRATOR_PLANNER_OPT));
        assert!(notif_opts
            .iter()
            .any(|o| o["id"] == ORCHESTRATOR_EXECUTOR_OPT));

        let (to_agent, bad_reply) = steering.request(
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "session/set_config_option",
                "params": {
                    "sessionId": "s1",
                    "configId": ORCHESTRATOR_PLANNER_OPT,
                    "value": "Unknown Model (Max)"
                }
            })
            .to_string(),
        );
        assert!(to_agent.is_none());
        assert_eq!(bad_reply.unwrap()["error"]["code"], -32602);
        let after_bad: Value =
            serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(after_bad["orchestrator"]["planner"], "Gemini Neon (XHigh)");
    }
}
