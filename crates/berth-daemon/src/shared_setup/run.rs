#![cfg_attr(not(test), allow(dead_code))]

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use berth_core::platform::{self, NoWindow};
use berth_core::AgentId;
use serde_json::{json, Map, Value};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) struct HookEvent<'a> {
    pub name: &'a str,
    pub session_id: Option<&'a str>,
    pub tool_name: Option<&'a str>,
    pub tool_input: Option<Value>,
    pub prompt: Option<&'a str>,
}

impl HookEvent<'_> {
    fn stdin_json(&self, cwd: &Path) -> Value {
        let mut event = Map::new();
        event.insert("hook_event_name".into(), json!(self.name));
        event.insert("session_id".into(), json!(self.session_id.unwrap_or("")));
        event.insert("cwd".into(), json!(cwd.display().to_string()));
        if let Some(tool_name) = self.tool_name {
            event.insert("tool_name".into(), json!(tool_name));
        }
        if let Some(tool_input) = &self.tool_input {
            event.insert("tool_input".into(), tool_input.clone());
        }
        if let Some(prompt) = self.prompt {
            event.insert("prompt".into(), json!(prompt));
        }
        Value::Object(event)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Exited,
    TimedOut,
    NoShell,
    SpawnFailed,
}

pub(crate) async fn run_command(
    command: &str,
    timeout_secs: Option<u64>,
    checkout: &Path,
    agent: &AgentId,
    event: &HookEvent<'_>,
) -> Outcome {
    let Some(shell) = platform::posix_shell() else {
        tracing::debug!(
            event = event.name,
            "no POSIX shell (Git for Windows' bash.exe) found: shared hook skipped"
        );
        return Outcome::NoShell;
    };
    let mut cmd = Command::new(&shell);
    cmd.arg("-c")
        .arg(command)
        .current_dir(checkout)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .no_window();
    for name in berth_core::env::AGENT_SESSION_VARS
        .iter()
        .chain(berth_core::env::HOST_AGENT_SESSION_VARS)
    {
        cmd.env_remove(name);
    }
    cmd.env(berth_core::env::AGENT_ID, &agent.0);
    platform::lead_process_tree(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(error) => {
            tracing::debug!(event = event.name, %error, "starting a shared hook failed");
            return Outcome::SpawnFailed;
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let line = event.stdin_json(checkout).to_string();
        if let Err(error) = stdin.write_all(line.as_bytes()).await {
            tracing::debug!(event = event.name, %error, "a shared hook did not take its stdin");
        }
    }
    let limit = timeout_secs.map_or(DEFAULT_TIMEOUT, Duration::from_secs);
    match tokio::time::timeout(limit, child.wait()).await {
        Ok(Ok(status)) => {
            if !status.success() {
                tracing::debug!(event = event.name, %status, "a shared hook failed");
            }
            Outcome::Exited
        }
        Ok(Err(error)) => {
            tracing::debug!(event = event.name, %error, "waiting on a shared hook failed");
            Outcome::Exited
        }
        Err(_) => {
            if let Some(pid) = child.id() {
                if let Err(error) = platform::kill_process_tree(pid) {
                    tracing::debug!(event = event.name, %error, "killing a shared hook failed");
                }
            }
            let _ = child.kill().await;
            tracing::debug!(event = event.name, ?limit, "a shared hook ran out of time");
            Outcome::TimedOut
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[tokio::test]
    async fn a_command_handler_gets_the_event_on_stdin_and_is_killed_at_its_timeout() {
        let tmp = tempfile::tempdir().unwrap();
        let checkout = berth_core::paths::canonical_or_raw(tmp.path());
        let event = HookEvent {
            name: "PostToolUse",
            session_id: Some("s-1"),
            tool_name: Some("Edit"),
            tool_input: Some(json!({ "file_path": "src/a.rs" })),
            prompt: None,
        };
        let started = Instant::now();

        let outcome = run_command(
            "cat > event.json; echo \"$BERTH_AGENT_ID\" > agent.txt; sleep 30",
            Some(1),
            &checkout,
            &AgentId("agent-hook".into()),
            &event,
        )
        .await;

        assert_eq!(outcome, Outcome::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(15));
        let stdin: Value =
            serde_json::from_str(&std::fs::read_to_string(checkout.join("event.json")).unwrap())
                .unwrap();
        assert_eq!(stdin["hook_event_name"], "PostToolUse");
        assert_eq!(stdin["tool_name"], "Edit");
        assert_eq!(stdin["tool_input"]["file_path"], "src/a.rs");
        assert_eq!(
            std::fs::read_to_string(checkout.join("agent.txt"))
                .unwrap()
                .trim(),
            "agent-hook"
        );
    }
}
