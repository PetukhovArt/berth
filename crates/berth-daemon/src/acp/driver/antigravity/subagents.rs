use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(super) struct Subagents {
    session: String,
    calls: BTreeMap<String, Batch>,
}

#[derive(Default)]
struct Batch {
    children: Vec<Child>,
    running: bool,
}

struct Child {
    title: String,
    role: Option<String>,
}

impl Subagents {
    pub(super) fn new(session: &Value) -> Self {
        Self {
            session: session.as_str().unwrap_or_default().into(),
            calls: BTreeMap::new(),
        }
    }

    pub(super) fn observe(&mut self, frame: &Value, send: &mut impl FnMut(String)) {
        let params = &frame["params"];
        if self.session.is_empty() || params["sessionId"] != self.session {
            return;
        }
        let call = match frame["method"].as_str() {
            Some("session/request_permission") => &params["toolCall"],
            Some("session/update")
                if matches!(
                    params["update"]["sessionUpdate"].as_str(),
                    Some("tool_call" | "tool_call_update")
                ) =>
            {
                &params["update"]
            }
            _ => return,
        };
        let Some(id) = call["toolCallId"].as_str().filter(|id| !id.is_empty()) else {
            return;
        };
        if call["_meta"]["is_mcp_tool_call"] == true
            || !matches!(call["kind"].as_str(), None | Some("other"))
        {
            return;
        }
        if !self.calls.contains_key(id)
            && !matches!(
                call["title"].as_str(),
                Some(
                    "Running start_subagent"
                        | "Run start_subagent?"
                        | "Running invoke_subagent"
                        | "Run invoke_subagent?"
                        | "Run invoke_subagent"
                )
            )
        {
            return;
        }
        let batch = self.calls.entry(id.to_owned()).or_default();
        if !batch.running {
            if let Some(specs) = call["rawInput"]["Subagents"].as_array() {
                batch.children = specs
                    .iter()
                    .filter_map(|spec| {
                        Some(Child {
                            title: spec["Role"].as_str()?.to_owned(),
                            role: spec["TypeName"].as_str().map(str::to_owned),
                        })
                    })
                    .collect();
            }
        }
        if frame["method"] == "session/request_permission" {
            return;
        }
        match call["status"].as_str() {
            Some(status @ ("failed" | "stopped")) => {
                batch.emit(&self.session, id, status, send);
                self.calls.remove(id);
            }
            Some("pending") => {}
            Some("completed" | "in_progress") if !batch.running => {
                batch.running = true;
                batch.emit(&self.session, id, "in_progress", send);
            }
            _ => {}
        }
    }

    pub(super) fn finish(self, status: &str, mut send: impl FnMut(String)) {
        for (id, batch) in self.calls {
            if batch.running {
                batch.emit(&self.session, &id, status, &mut send);
            }
        }
    }
}

impl Batch {
    fn emit(&self, session: &str, id: &str, status: &str, send: &mut impl FnMut(String)) {
        let mut update = |id: String, kind: &str, title: &str, role: Option<&str>| {
            send(
                json!({
                    "jsonrpc": "2.0", "method": "session/update",
                    "params": {"sessionId": session, "update": {
                        "sessionUpdate": "tool_call_update", "toolCallId": id, "kind": kind,
                        "title": title, "agentRole": role, "status": status,
                    }}
                })
                .to_string(),
            );
        };
        if self.children.is_empty() {
            update(format!("agy:subagent:{id}"), "subagent_group", "", None);
        }
        for (index, child) in self.children.iter().enumerate() {
            update(
                format!("agy:subagent:{id}:{index}"),
                "subagent",
                &child.title,
                child.role.as_deref(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Steering, STEER};
    use super::*;

    fn prompt() -> Steering {
        let mut steering = Steering {
            enabled: true,
            ..Default::default()
        };
        steering.request(
            json!({"method":"session/prompt","id":1,"params":{"sessionId":"parent"}}).to_string(),
        );
        steering
    }

    fn update(id: &str, status: &str) -> Value {
        json!({"method":"session/update","params":{"sessionId":"parent","update":{
            "sessionUpdate":"tool_call_update","toolCallId":id,"status":status
        }}})
    }

    fn receive(steering: &mut Steering, frame: Value) -> Vec<Value> {
        let mut updates = Vec::new();
        steering.inbound(frame.to_string(), |line| {
            let frame = serde_json::from_str::<Value>(&line).unwrap();
            updates.push(frame["params"]["update"].clone());
        });
        updates
    }

    #[test]
    fn successful_batch_launch_stays_active_across_follow_ups() {
        let mut steering = prompt();
        let permission = json!({"method":"session/request_permission","params":{
            "sessionId":"parent","toolCall":{"toolCallId":"a","kind":"other",
            "title":"Run invoke_subagent?","rawInput":{"Subagents":[
                {"Role":"Reader","TypeName":"research","Prompt":"private"},
                {"Role":"Reviewer","TypeName":"review","Prompt":"private"}
            ]}}
        }});
        assert!(receive(&mut steering, permission).is_empty());
        let started = receive(&mut steering, update("a", "in_progress"));
        assert_eq!(started.len(), 2);
        assert_eq!(started[0]["kind"], "subagent");
        assert_eq!(started[0]["title"], "Reader");
        assert_eq!(started[0]["agentRole"], "research");
        assert_ne!(started[0]["toolCallId"], started[1]["toolCallId"]);
        assert!(!started[0].to_string().contains("private"));
        assert!(receive(&mut steering, update("a", "completed")).is_empty());
        steering
            .request(json!({"method":STEER,"id":2,"params":{"sessionId":"parent"}}).to_string());
        let end = |id| json!({"id":id,"result":{"stopReason":"end_turn"}});
        assert!(receive(&mut steering, end(1)).is_empty());
        let finished = receive(&mut steering, end(2));
        assert_eq!(finished.len(), 2);
        for (start, end) in started.iter().zip(finished) {
            assert_eq!(start["status"], "in_progress");
            assert_eq!(end["status"], "completed");
            assert_eq!(end["toolCallId"], start["toolCallId"]);
        }
    }

    #[test]
    fn ignores_unrelated_tools_and_keeps_failures_separate_from_cancellation() {
        let mut steering = prompt();
        let launch = |id: &str| {
            let mut frame = update(id, "completed");
            frame["params"]["update"]["title"] = json!("Run invoke_subagent");
            frame
        };
        let mut mcp = launch("mcp");
        mcp["params"]["update"]["_meta"] = json!({"is_mcp_tool_call":true});
        let mut unrelated = launch("foreign");
        unrelated["params"]["sessionId"] = json!("child");
        let mut command = launch("cmd");
        command["params"]["update"]["kind"] = json!("execute");
        for frame in [mcp, unrelated, command, update("unseen", "completed")] {
            assert!(receive(&mut steering, frame).is_empty());
        }
        let group = receive(&mut steering, launch("one"));
        assert_eq!(group[0]["kind"], "subagent_group");
        assert_eq!(group[0]["status"], "in_progress");
        let mut failing = launch("two");
        failing["params"]["update"]["status"] = json!("failed");
        assert_eq!(receive(&mut steering, failing)[0]["status"], "failed");
        let stopped = receive(
            &mut steering,
            json!({"id":1,"result":{"stopReason":"cancelled"}}),
        );
        assert_eq!(stopped.len(), 1);
        assert_eq!(stopped[0]["status"], "stopped");
        assert_eq!(stopped[0]["toolCallId"], group[0]["toolCallId"]);
    }
}
