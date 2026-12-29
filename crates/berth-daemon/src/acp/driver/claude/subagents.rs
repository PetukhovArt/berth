use super::{str_at, text_at};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Subagents(HashMap<String, Child>);

struct Child {
    title: String,
    role: Option<String>,
    invocation: String,
    task: Option<String>,
    background: bool,
    running: bool,
}

impl Child {
    fn update(&self, id: &str, status: &str) -> Value {
        json!({"sessionUpdate":"tool_call_update","toolCallId":format!("claude:subagent:{id}"),"kind":"subagent","status":status,"title":self.title,"agentRole":self.role})
    }
}

fn title(input: &Value) -> String {
    ["description", "name", "subagent_type"]
        .into_iter()
        .filter_map(|field| str_at(input, field))
        .map(str::trim)
        .find(|name| !name.is_empty())
        .unwrap_or("Agent")
        .chars()
        .take(100)
        .collect()
}

fn terminal_status(status: &str) -> Option<&'static str> {
    match status {
        "completed" => Some("completed"),
        "failed" => Some("failed"),
        "stopped" | "killed" | "interrupted" => Some("stopped"),
        _ => None,
    }
}

impl Subagents {
    pub(super) fn launch(&mut self, id: &str, input: &Value) -> Value {
        let child = Child {
            title: title(input),
            role: str_at(input, "subagent_type").map(str::to_owned),
            invocation: id.to_owned(),
            task: None,
            running: true,
            background: input["run_in_background"] == true || input["run_in_background"] == "true",
        };
        let call = child.update(id, "in_progress");
        self.0.insert(id.to_owned(), child);
        call
    }

    pub(super) fn task(&mut self, frame: &Value) -> Option<Value> {
        let task = str_at(frame, "task_id").filter(|id| !id.is_empty())?;
        let call = str_at(frame, "tool_use_id").filter(|id| !id.is_empty());
        if text_at(frame, "subtype") == "task_started" {
            let call = call?;
            if text_at(frame, "task_type") != "local_agent"
                || frame["spawn_depth"].as_u64().is_some_and(|depth| depth > 1)
            {
                return None;
            }
            let id = self
                .0
                .iter()
                .find(|(_, child)| child.task.as_deref() == Some(task))
                .map(|(id, _)| id.clone())
                .unwrap_or_else(|| call.to_owned());
            if !self.0.contains_key(&id) {
                if frame["spawn_depth"] != 1 {
                    return None;
                }
                self.launch(&id, frame);
            }
            let child = self.0.get_mut(&id)?;
            child.invocation = call.to_owned();
            child.task = Some(task.to_owned());
            child.running = true;
            child.background |= frame["is_backgrounded"] == true;
            if let Some(role) = str_at(frame, "subagent_type") {
                child.role = Some(role.to_owned());
            }
            return Some(child.update(&id, "in_progress"));
        }
        let (id, child) = self.0.iter_mut().find(|(_, child)| {
            child.running
                && child.task.as_deref() == Some(task)
                && call.is_none_or(|call| child.invocation == call)
        })?;
        let status = terminal_status(text_at(frame, "status"))?;
        child.running = false;
        Some(child.update(id, status))
    }

    pub(super) fn result(&mut self, call: &str, failed: bool, result: &Value) -> Option<Value> {
        let (id, child) = self
            .0
            .iter_mut()
            .find(|(_, child)| child.running && child.invocation == call)?;
        let status = text_at(result, "status");
        if !failed
            && (status == "async_launched"
                || result["isAsync"] == true
                || result["resumedAgentId"].is_string())
        {
            child.background = true;
            if child.task.is_none() {
                child.task = str_at(result, "agentId")
                    .or_else(|| str_at(result, "resumedAgentId"))
                    .map(str::to_owned);
            }
            return None;
        }
        if failed || !child.background || terminal_status(status).is_some() {
            child.running = false;
            return Some(child.update(
                id,
                if failed {
                    "failed"
                } else {
                    terminal_status(status).unwrap_or("completed")
                },
            ));
        }
        None
    }

    pub(super) fn stop(&mut self, disconnected: bool, mut emit: impl FnMut(Value)) {
        for (id, child) in &mut self.0 {
            if child.running && (disconnected || !child.background) {
                child.running = false;
                emit(child.update(id, "stopped"));
            }
        }
        if disconnected {
            self.0.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::map::{session_update, Update};

    #[test]
    fn background_agent_survives_the_parent_and_resumes_on_the_same_row() {
        let mut agents = Subagents::default();
        let start = agents.launch(
            "call",
            &json!({"description":"Review","subagent_type":"worker","prompt":"private"}),
        );
        let Update::Tool(tool) = session_update(&json!({"update":start})) else {
            panic!()
        };
        assert_eq!(tool.kind.as_deref(), Some("subagent"));
        assert_eq!(tool.title.as_deref(), Some("Review"));
        assert_eq!(tool.detail.as_deref(), Some("worker"));
        assert_eq!(tool.status.as_deref(), Some("in_progress"));
        let start_task = |id| json!({"subtype":"task_started","task_type":"local_agent","tool_use_id":id,"task_id":"task","spawn_depth":1,"is_backgrounded":true});
        let finish = |id, status| json!({"subtype":"task_notification","task_id":"task","tool_use_id":id,"status":status});
        agents.task(&start_task("call")).unwrap();
        let mut rows = Vec::new();
        assert!(agents
            .result(
                "call",
                false,
                &json!({"status":"async_launched","agentId":"task"})
            )
            .is_none());
        agents.stop(false, |row| rows.push(row));
        assert!(rows.is_empty());
        assert!(agents.task(&finish("other", "completed")).is_none());
        assert_eq!(
            agents.task(&finish("call", "completed")).unwrap()["status"],
            "completed"
        );
        let resumed = agents.task(&start_task("send")).unwrap();
        assert_eq!(resumed["toolCallId"], "claude:subagent:call");
        assert_eq!(resumed["status"], "in_progress");
        assert!(agents.task(&finish("call", "completed")).is_none());
        assert_eq!(
            agents.task(&finish("send", "stopped")).unwrap()["status"],
            "stopped"
        );
        agents.task(&start_task("again")).unwrap();
        agents.stop(true, |row| rows.push(row));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["status"], "stopped");
    }

    #[test]
    fn foreground_results_settle_only_their_own_agent() {
        let mut agents = Subagents::default();
        let mut rows = Vec::new();
        for id in ["one", "two"] {
            agents.launch(id, &json!({}));
        }
        assert!(agents.task(&json!({"subtype":"task_started","task_id":"shell","task_type":"local_bash","tool_use_id":"other","spawn_depth":1})).is_none());
        assert!(agents.task(&json!({"subtype":"task_started","task_id":"nested","task_type":"local_agent","tool_use_id":"other","spawn_depth":2})).is_none());
        for (id, failed) in [("two", true), ("one", false)] {
            rows.push(agents.result(id, failed, &Value::Null).unwrap());
        }
        agents.stop(true, |row| rows.push(row));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["toolCallId"], "claude:subagent:two");
        assert_eq!(rows[0]["status"], "failed");
        assert_eq!(rows[1]["toolCallId"], "claude:subagent:one");
        assert_eq!(rows[1]["status"], "completed");
    }
}
