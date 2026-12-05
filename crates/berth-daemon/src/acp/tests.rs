use super::mock::mock_agent_args;
use super::providers::AcpProvider;
use super::replay::daemon_in;
use super::wire::DaemonHost;
use crate::registry::Daemon;
use berth_core::acp::AcpItem;
use berth_core::{AgentId, AgentStatus, Backend, ServerEvent};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const EVENT_WAIT: Duration = Duration::from_secs(30);
const TOOLS: usize = 300;

fn update(kind: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut update = json!({"sessionUpdate": kind});
    update
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "mock-1", "update": update}})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_finishes_only_after_the_answer_sent_before_its_reply() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let mut events = daemon.events.subscribe();
    let mut script = vec![
        json!({"expect": "initialize", "result": {"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []}}),
        json!({"expect": "session/new", "result": {"sessionId": "mock-1"}}),
        json!({"expect": "session/prompt"}),
    ];
    for n in 0..TOOLS {
        script.push(
            json!({"send": update("tool_call", json!({"toolCallId": format!("t{n}"),
            "title": "Read", "kind": "read", "status": "completed"}))}),
        );
    }
    script.push(json!({"send": update("agent_message_chunk", json!({"content": {"type": "text", "text": "done"}}))}));
    script.push(json!({"reply_to": "session/prompt", "result": {"stopReason": "end_turn"}}));
    let script_path = tmp.path().join("burst.json");
    std::fs::write(&script_path, json!(script).to_string()).unwrap();
    let provider = AcpProvider {
        id: "mock".into(),
        name: "Mock".into(),
        command: std::env::current_exe().unwrap().display().to_string(),
        args: mock_agent_args(&script_path),
        driver: berth_core::acp::ACP_DRIVER.into(),
        enabled: true,
    };
    let agent = AgentId::generate();
    let host = Arc::new(DaemonHost {
        agent: agent.clone(),
    });
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "mock".into(),
            provider,
            false,
            None,
            host,
        )
        .unwrap();
    daemon.acp_prompt(&agent, "go").await.unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        loop {
            if let ServerEvent::StatusChanged {
                status: AgentStatus::Finished,
                ..
            } = events.recv().await.unwrap()
            {
                return;
            }
        }
    })
    .await
    .expect("the turn did not finish");

    let items: Vec<AcpItem> = daemon
        .acp_transcript(&agent, 0)
        .unwrap()
        .into_iter()
        .map(|i| i.item)
        .collect();
    assert_eq!(items.len(), TOOLS + 2, "{:?}", items.last());
    assert_eq!(
        items.last(),
        Some(&AcpItem::Assistant {
            text: "done".into()
        })
    );
    daemon.acp.kill(&agent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shared_hook_runs_when_a_chat_agents_tool_call_completes_and_its_turn_ends() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let marker = tmp.path().join("marker.jsonl");
    let marker_arg = marker.display().to_string().replace('\\', "/");
    let record = json!([{ "hooks": [{
        "type": "command",
        "command": format!("cat >> '{marker_arg}'; echo >> '{marker_arg}'")
    }] }]);
    let mut on_edit = record.clone();
    on_edit[0]["matcher"] = json!("Edit|Write");
    let setup = tmp.path().join("setup");
    std::fs::create_dir_all(setup.join("hooks")).unwrap();
    std::fs::write(
        setup.join(crate::shared_setup::SETUP_FILE),
        "[[set]]\nhooks = [\"record\"]\n",
    )
    .unwrap();
    std::fs::write(
        setup.join("hooks/record.json"),
        json!({
            "SessionStart": record,
            "UserPromptSubmit": record,
            "PostToolUse": on_edit,
            "Stop": record,
        })
        .to_string(),
    )
    .unwrap();
    daemon.acp.shared_setup_root.lock().unwrap().replace(setup);
    let mut events = daemon.events.subscribe();
    let script = vec![
        json!({"expect": "initialize", "result": {"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []}}),
        json!({"expect": "session/new", "result": {"sessionId": "mock-1"}}),
        json!({"expect": "session/prompt"}),
        json!({"send": update("tool_call", json!({"toolCallId": "t1", "title": "Edit",
            "kind": "edit", "status": "completed",
            "content": [{"type": "diff", "path": "src/a.rs", "newText": "x"}]}))}),
        json!({"reply_to": "session/prompt", "result": {"stopReason": "end_turn"}}),
    ];
    let script_path = tmp.path().join("hooked.json");
    std::fs::write(&script_path, json!(script).to_string()).unwrap();
    let provider = AcpProvider {
        id: "mock".into(),
        name: "Mock".into(),
        command: std::env::current_exe().unwrap().display().to_string(),
        args: mock_agent_args(&script_path),
        driver: berth_core::acp::ACP_DRIVER.into(),
        enabled: true,
    };
    let agent = AgentId::generate();
    let host = Arc::new(DaemonHost {
        agent: agent.clone(),
    });
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "mock".into(),
            provider,
            false,
            None,
            host,
        )
        .unwrap();
    daemon.acp_prompt(&agent, "go").await.unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        loop {
            if let ServerEvent::StatusChanged {
                status: AgentStatus::Finished,
                ..
            } = events.recv().await.unwrap()
            {
                return;
            }
        }
    })
    .await
    .expect("the turn did not finish");

    let fired = tokio::time::timeout(EVENT_WAIT, async {
        loop {
            let lines: Vec<serde_json::Value> = std::fs::read_to_string(&marker)
                .unwrap_or_default()
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            if lines.iter().any(|l| l["hook_event_name"] == "Stop") {
                return lines;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the Stop hook did not run");
    let names: Vec<&str> = fired
        .iter()
        .map(|l| l["hook_event_name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["SessionStart", "UserPromptSubmit", "PostToolUse", "Stop"]
    );
    assert_eq!(fired[1]["prompt"], "go");
    assert_eq!(fired[2]["tool_name"], "Edit");
    assert_eq!(fired[2]["tool_input"]["file_path"], "src/a.rs");
    assert_eq!(fired[3]["session_id"], "mock-1");
    daemon.acp.kill(&agent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_moves_to_its_terminal_and_back_to_its_chat() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let script = vec![
        json!({"expect": "initialize", "result": {"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []}}),
        json!({"expect": "session/new", "result": {"sessionId": "mock-1"}}),
        json!({"expect": "session/prompt"}),
    ];
    let script_path = tmp.path().join("idle.json");
    std::fs::write(&script_path, json!(script).to_string()).unwrap();
    let provider = AcpProvider {
        id: "grok".into(),
        name: "Mock".into(),
        command: std::env::current_exe().unwrap().display().to_string(),
        args: mock_agent_args(&script_path),
        driver: berth_core::acp::ACP_DRIVER.into(),
        enabled: true,
    };
    daemon.cli_probes.lock().unwrap().insert(
        berth_core::AgentKind::Grok,
        (true, std::time::Instant::now()),
    );
    let agent = AgentId::generate();
    let host = Arc::new(DaemonHost {
        agent: agent.clone(),
    });
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "mock".into(),
            provider,
            false,
            None,
            host,
        )
        .unwrap();
    let row = |daemon: &Daemon| daemon.store.get_agent(&agent).unwrap().unwrap();
    assert_eq!(row(&daemon).kind, berth_core::AgentKind::Grok);
    assert_eq!(row(&daemon).backend, Backend::Chat);
    assert!(daemon.acp.is_live(&agent));
    daemon.acp_prompt(&agent, "go").await.unwrap();
    assert_eq!(row(&daemon).status, AgentStatus::Running);

    daemon
        .switch_backend(&agent, Backend::Terminal)
        .await
        .unwrap();
    assert_eq!(row(&daemon).status, AgentStatus::Finished);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(row(&daemon).status, AgentStatus::Finished);
    assert_eq!(row(&daemon).backend, Backend::Terminal);
    assert_eq!(row(&daemon).acp_provider.as_deref(), Some("grok"));
    assert!(!daemon.acp.is_live(&agent));

    let mut events = daemon.events.subscribe();
    daemon.switch_backend(&agent, Backend::Chat).await.unwrap();
    assert_eq!(row(&daemon).backend, Backend::Chat);
    tokio::time::timeout(EVENT_WAIT, async {
        loop {
            if let ServerEvent::AcpItem { item, .. } = events.recv().await.unwrap() {
                if matches!(*item, AcpItem::Notice { .. }) {
                    return;
                }
            }
        }
    })
    .await
    .expect("no notice about the missing terminal turns");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reload_reopens_the_chat_on_the_same_conversation() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let provider = AcpProvider {
        id: "claude".into(),
        name: "Claude".into(),
        command: "claude-is-never-started".into(),
        args: Vec::new(),
        driver: "claude".into(),
        enabled: true,
    };
    let agent = AgentId::generate();
    let host = Arc::new(DaemonHost {
        agent: agent.clone(),
    });
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "claude".into(),
            provider,
            false,
            None,
            host,
        )
        .unwrap();
    settled(&daemon, &agent).await;
    let before = daemon.acp.get(&agent).unwrap();
    let conversation = before.current_session_id().unwrap();

    tokio::time::timeout(EVENT_WAIT, daemon.acp_reload(&agent))
        .await
        .unwrap()
        .unwrap();

    let after = daemon.acp.get(&agent).unwrap();
    assert!(
        !Arc::ptr_eq(&before, &after),
        "the process was not restarted"
    );
    assert_eq!(after.current_session_id(), Some(conversation.clone()));
    assert_eq!(
        daemon.store.get_agent(&agent).unwrap().unwrap().session_id,
        Some(conversation)
    );
    daemon.acp.kill(&agent);
}

async fn settled(daemon: &Arc<Daemon>, agent: &AgentId) {
    let live = daemon.acp.get(agent).unwrap();
    tokio::time::timeout(EVENT_WAIT, live.session_id())
        .await
        .unwrap()
        .unwrap();
}

fn current(daemon: &Daemon, agent: &AgentId, id: &str) -> String {
    daemon
        .acp_session(agent)
        .options
        .into_iter()
        .find(|option| option.id == id)
        .map(|option| option.current)
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chosen_claude_effort_and_mode_survive_a_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, path) = daemon_in(tmp.path()).await.unwrap();
    let provider = AcpProvider {
        id: "claude".into(),
        name: "Claude".into(),
        command: "claude-is-never-started".into(),
        args: Vec::new(),
        driver: "claude".into(),
        enabled: true,
    };
    let agent = AgentId::generate();
    let host = || {
        Arc::new(DaemonHost {
            agent: agent.clone(),
        })
    };
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "claude".into(),
            provider.clone(),
            false,
            None,
            host(),
        )
        .unwrap();
    settled(&daemon, &agent).await;
    daemon
        .acp_set_option(&agent, "effort", "high")
        .await
        .unwrap();
    daemon.acp_set_option(&agent, "mode", "plan").await.unwrap();
    let row = daemon.store.get_agent(&agent).unwrap().unwrap();
    assert_eq!(row.effort.as_deref(), Some("high"));

    daemon.acp.kill(&agent);
    daemon
        .acp_start(
            &agent,
            std::path::Path::new(&path),
            &provider,
            row.session_id,
            host(),
        )
        .unwrap();
    settled(&daemon, &agent).await;
    assert_eq!(current(&daemon, &agent, "effort"), "high");
    assert_eq!(current(&daemon, &agent, "mode"), "plan");
    daemon.acp.kill(&agent);
}
