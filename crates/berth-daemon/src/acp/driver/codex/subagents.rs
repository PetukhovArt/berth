use super::{str_at, text_at};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Subagents(HashMap<String, Child>);

#[derive(Default)]
struct Child {
    name: String,
    role: Option<String>,
    status: &'static str,
}

impl Child {
    fn update(&self, id: &str) -> Value {
        json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": format!("codex:subagent:{id}"),
            "kind": "subagent", "title": self.name, "agentRole": self.role,
            "status": self.status,
        })
    }

    fn status_change(&self, method: &str, params: &Value) -> Option<&'static str> {
        let running = self.status == "in_progress";
        Some(match method {
            "turn/started" => "in_progress",
            "turn/completed" => match text_at(&params["turn"], "status") {
                "completed" => "completed",
                "failed" => "failed",
                "interrupted" => "stopped",
                _ => return None,
            },
            "thread/status/changed" => match text_at(&params["status"], "type") {
                "active" => "in_progress",
                "idle" if running => "completed",
                "systemError" => "failed",
                "notLoaded" if running => "stopped",
                _ => return None,
            },
            "thread/closed" if running => "stopped",
            _ => return None,
        })
    }
}

fn task_name(path: &str) -> Option<&str> {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
}

fn receiver_status(item: &Value, id: &str) -> Option<&'static str> {
    Some(match text_at(&item["agentsStates"][id], "status") {
        "pendingInit" | "running" => "in_progress",
        "completed" => "completed",
        "interrupted" | "shutdown" => "stopped",
        "errored" | "notFound" => "failed",
        _ if text_at(item, "status") == "completed" => match text_at(item, "tool") {
            "spawnAgent" | "resumeAgent" | "sendInput" | "followupTask" => "in_progress",
            "closeAgent" | "interruptAgent" => "stopped",
            _ => return None,
        },
        _ => return None,
    })
}

impl Subagents {
    pub(super) fn observe(
        &mut self,
        parent: &str,
        method: &str,
        params: &Value,
        mut emit: impl FnMut(Value),
    ) {
        if method == "thread/started" {
            self.register(parent, &params["thread"], &mut emit);
            return;
        }
        let thread = text_at(params, "threadId");
        if thread != parent {
            if let Some(status) = self
                .0
                .get(thread)
                .and_then(|child| child.status_change(method, params))
            {
                self.set(thread, status, None, &mut emit);
            }
            return;
        }
        if method == "turn/completed"
            && matches!(text_at(&params["turn"], "status"), "failed" | "interrupted")
        {
            self.stop_all(emit);
            return;
        }
        if !matches!(method, "item/started" | "item/completed") {
            return;
        }
        let item = &params["item"];
        match text_at(item, "type") {
            "subAgentActivity" => {
                let status = match text_at(item, "kind") {
                    "started" | "interacted" => "in_progress",
                    "completed" => "completed",
                    "interrupted" => "stopped",
                    _ => return,
                };
                let id = text_at(item, "agentThreadId");
                if id != parent {
                    self.set(id, status, task_name(text_at(item, "agentPath")), &mut emit);
                }
            }
            "collabAgentToolCall" if text_at(item, "senderThreadId") == parent => {
                let receivers = item["receiverThreadIds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str);
                let states = item["agentsStates"]
                    .as_object()
                    .into_iter()
                    .flat_map(|states| states.keys().map(String::as_str));
                for id in receivers.chain(states) {
                    if id == parent {
                        continue;
                    }
                    if let Some(status) = receiver_status(item, id) {
                        self.set(id, status, None, &mut emit);
                    }
                }
            }
            _ => {}
        }
    }

    fn register(&mut self, parent: &str, child: &Value, emit: &mut impl FnMut(Value)) {
        let spawn = &child["source"]["subAgent"]["thread_spawn"];
        if str_at(child, "parentThreadId").or_else(|| str_at(spawn, "parent_thread_id"))
            != Some(parent)
        {
            return;
        }
        let id = text_at(child, "id");
        if id.is_empty() || id == parent {
            return;
        }
        let entry = self.0.entry(id.to_owned()).or_default();
        if let Some(name) = task_name(text_at(spawn, "agent_path"))
            .or_else(|| str_at(child, "agentNickname"))
            .or_else(|| str_at(spawn, "agent_nickname"))
        {
            entry.name = name.to_owned();
        }
        entry.role = str_at(child, "agentRole")
            .or_else(|| str_at(spawn, "agent_role"))
            .map(str::to_owned);
        if !entry.status.is_empty() {
            emit(entry.update(id));
        } else if text_at(&child["status"], "type") == "active" {
            self.set(id, "in_progress", None, emit);
        }
    }

    fn set(
        &mut self,
        id: &str,
        status: &'static str,
        name: Option<&str>,
        emit: &mut impl FnMut(Value),
    ) {
        if id.is_empty() {
            return;
        }
        let ordinal = self.0.len() + 1;
        let child = self.0.entry(id.to_owned()).or_default();
        if child.status == status && name.is_none_or(|name| name == child.name) {
            return;
        }
        if let Some(name) = name {
            child.name = name.to_owned();
        } else if child.name.is_empty() {
            child.name = format!("Agent {ordinal}");
        }
        child.status = status;
        emit(child.update(id));
    }

    pub(super) fn stop_all(&mut self, mut emit: impl FnMut(Value)) {
        for (id, child) in &mut self.0 {
            if child.status == "in_progress" {
                child.status = "stopped";
                emit(child.update(id));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::map::{session_update, Update};

    #[test]
    fn child_restarts_in_the_same_tool_and_other_threads_stay_out() {
        let mut children = Subagents::default();
        let mut changes = Vec::new();
        let mut send = |method, params: Value| {
            children.observe("parent", method, &params, |update| {
                let Update::Tool(tool) = session_update(&json!({"update":update})) else {
                    panic!("expected a subagent tool")
                };
                assert_eq!(tool.kind.as_deref(), Some("subagent"));
                assert_eq!(tool.id, "codex:subagent:child");
                assert_eq!(tool.title.as_deref(), Some("review"));
                assert_eq!(tool.detail.as_deref(), Some("worker"));
                assert!(tool.output.is_none());
                changes.push(tool.status.unwrap());
            })
        };
        send(
            "thread/started",
            json!({"thread":{"id":"other","parentThreadId":"unrelated"}}),
        );
        send("turn/started", json!({"threadId":"other"}));
        send(
            "thread/started",
            json!({"thread":{"id":"child","parentThreadId":"parent","agentRole":"worker"}}),
        );
        for kind in ["started", "interrupted", "interacted"] {
            send(
                "item/completed",
                json!({"threadId":"parent","item":{
                    "type":"subAgentActivity","agentThreadId":"child","agentPath":"/root/review","kind":kind
                }}),
            );
        }
        send(
            "turn/completed",
            json!({"threadId":"child","turn":{"status":"failed"}}),
        );
        send(
            "thread/status/changed",
            json!({"threadId":"child","status":{"type":"idle"}}),
        );
        send("turn/started", json!({"threadId":"child"}));
        send(
            "item/completed",
            json!({"threadId":"parent","item":{
                "type":"subAgentActivity","agentThreadId":"child","agentPath":"/root/review","kind":"completed"
            }}),
        );
        assert_eq!(
            changes,
            [
                "in_progress",
                "stopped",
                "in_progress",
                "failed",
                "in_progress",
                "completed"
            ]
        );
    }

    #[test]
    fn completed_spawn_does_not_finish_the_agent_or_forward_the_prompt() {
        let mut children = Subagents::default();
        let mut statuses = Vec::new();
        for (tool, state) in [
            ("spawnAgent", "pendingInit"),
            ("wait", "completed"),
            ("followupTask", "running"),
        ] {
            children.observe("parent", "item/completed", &json!({"threadId":"parent","item":{
                "type":"collabAgentToolCall","senderThreadId":"parent","receiverThreadIds":["child"],
                "status":"completed","tool":tool,"prompt":"private",
                "agentsStates":{"child":{"status":state,"message":"private"}}
            }}), |update| {
                assert!(!update.to_string().contains("private"));
                statuses.push(update["status"].clone());
            });
        }
        children.observe(
            "parent",
            "turn/completed",
            &json!({"threadId":"parent","turn":{"status":"completed"}}),
            |update| statuses.push(update["status"].clone()),
        );
        assert_eq!(statuses.last().unwrap(), "in_progress");
        children.observe(
            "parent",
            "turn/completed",
            &json!({"threadId":"parent","turn":{"status":"interrupted"}}),
            |update| statuses.push(update["status"].clone()),
        );
        assert_eq!(
            statuses,
            ["in_progress", "completed", "in_progress", "stopped"]
        );
    }
}
