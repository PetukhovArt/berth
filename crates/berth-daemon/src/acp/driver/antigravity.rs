use super::{STEER, STEER_REJECTED};
use crate::acp::wire::{Wire, WireIn};
use berth_core::AgentKind;
use serde_json::{json, Value};
use std::collections::HashSet;
use tokio::sync::mpsc;

pub(in crate::acp) fn retains_context_on_reconnect(provider: &str) -> bool {
    AgentKind::of_provider(provider) == AgentKind::Antigravity
}

pub(super) fn steering(mut native: Wire) -> Wire {
    let (to_chat, inbound) = mpsc::unbounded_channel();
    let (outbound, mut from_chat) = mpsc::unbounded_channel::<String>();
    let process = native.process.clone();
    tokio::spawn(async move {
        let mut steering = Steering::default();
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
                            if let Some(text) = steering.inbound(text) {
                                let _ = to_chat.send(WireIn::Line { text, read_at });
                            }
                        }
                        Some(exited @ WireIn::Exited(_)) => {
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
}

struct Turn {
    original: u64,
    latest: u64,
    pending: HashSet<u64>,
    latest_reply: Option<Value>,
    steer_failure: Option<Value>,
}

impl Steering {
    fn request(&mut self, line: String) -> (Option<String>, Option<Value>) {
        let Ok(mut frame) = serde_json::from_str::<Value>(&line) else {
            return (Some(line), None);
        };
        let Some(id) = frame["id"].as_u64() else {
            return (Some(line), None);
        };
        match frame["method"].as_str() {
            Some("initialize") => self.initialize = Some(id),
            Some("session/prompt") if self.enabled => {
                self.turn = Some(Turn {
                    original: id,
                    latest: id,
                    pending: HashSet::from([id]),
                    latest_reply: None,
                    steer_failure: None,
                });
            }
            Some(STEER) => {
                let Some(turn) = self.turn.as_mut() else {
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

    fn inbound(&mut self, line: String) -> Option<String> {
        let Ok(mut frame) = serde_json::from_str::<Value>(&line) else {
            return Some(line);
        };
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
        reply["id"] = json!(turn.original);
        Some(reply.to_string())
    }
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
