use std::path::{Path, PathBuf};

use berth_core::acp::AcpTool;
use berth_core::AgentId;
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;

use crate::shared_setup::run::{run_command, HookEvent};
use crate::shared_setup::{claude_tool_name, AcpHook};

const SESSION_START: &str = "SessionStart";
const USER_PROMPT_SUBMIT: &str = "UserPromptSubmit";
const POST_TOOL_USE: &str = "PostToolUse";
const STOP: &str = "Stop";
const EXECUTE_TOOL_KIND: &str = "execute";

pub(super) struct SharedHooks {
    fired: mpsc::UnboundedSender<Fired>,
}

impl SharedHooks {
    pub(super) fn start(agent: AgentId, checkout: PathBuf, hooks: Vec<AcpHook>) -> Option<Self> {
        if hooks.is_empty() {
            return None;
        }
        let (fired, mut queue) = mpsc::unbounded_channel::<Fired>();
        tokio::spawn(async move {
            while let Some(event) = queue.recv().await {
                event.run(&agent, &checkout, &hooks).await;
            }
        });
        Some(Self { fired })
    }

    pub(super) fn fire(&self, event: Fired) {
        let _ = self.fired.send(event);
    }
}

pub(super) struct Fired {
    name: &'static str,
    session_id: String,
    tool_kind: Option<String>,
    tool_input: Option<Value>,
    prompt: Option<String>,
}

impl Fired {
    fn new(name: &'static str, session_id: &str) -> Self {
        Self {
            name,
            session_id: session_id.to_string(),
            tool_kind: None,
            tool_input: None,
            prompt: None,
        }
    }

    pub(super) fn session_start(session_id: &str) -> Self {
        Self::new(SESSION_START, session_id)
    }

    pub(super) fn prompt(session_id: &str, prompt: &str) -> Self {
        Self {
            prompt: Some(prompt.to_string()),
            ..Self::new(USER_PROMPT_SUBMIT, session_id)
        }
    }

    pub(super) fn stop(session_id: &str) -> Self {
        Self::new(STOP, session_id)
    }

    pub(super) fn tool_done(session_id: &str, tool: &AcpTool) -> Self {
        let mut input = Map::new();
        if let Some(diff) = &tool.diff {
            input.insert("file_path".into(), json!(diff.path));
        }
        if tool.kind == EXECUTE_TOOL_KIND {
            if let Some(command) = &tool.detail {
                input.insert("command".into(), json!(command));
            }
        }
        Self {
            tool_kind: Some(tool.kind.clone()),
            tool_input: Some(Value::Object(input)),
            ..Self::new(POST_TOOL_USE, session_id)
        }
    }

    async fn run(self, agent: &AgentId, checkout: &Path, hooks: &[AcpHook]) {
        let tool_kind = self.tool_kind.as_deref();
        let event = HookEvent {
            name: self.name,
            session_id: Some(&self.session_id),
            tool_name: tool_kind.map(|kind| claude_tool_name(kind).unwrap_or(kind)),
            tool_input: self.tool_input.clone(),
            prompt: self.prompt.as_deref(),
        };
        for hook in hooks.iter().filter(|h| h.fires_on(self.name, tool_kind)) {
            run_command(&hook.command, hook.timeout, checkout, agent, &event).await;
        }
    }
}
