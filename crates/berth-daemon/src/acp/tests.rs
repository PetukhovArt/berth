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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn explicit_self_end_yields_to_a_new_chat_turn_and_preserves_its_final_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(dir.path()).await.unwrap();
    let mut events = daemon.events.subscribe();
    let mut script = Vec::new();
    for answer in ["first goodbye", "final goodbye"] {
        script.extend([
            json!({"expect": "session/prompt"}),
            json!({"send": update("tool_call", json!({"toolCallId": answer, "title": "End this session", "kind": "execute", "status": "completed"}))}),
            json!({"expect": "fixture/finish"}),
            json!({"send": update("agent_message_chunk", json!({"content": {"type": "text", "text": answer}}))}),
            json!({"reply_to": "session/prompt", "result": {"stopReason": "end_turn"}}),
        ]);
    }
    let id = self_end_fixture(&daemon, worktree, dir.path(), script);
    let live = daemon.acp.get(&id).unwrap();

    for prompt in ["finish", "one more thing"] {
        daemon.acp_prompt(&id, prompt).await.unwrap();
        tokio::time::timeout(EVENT_WAIT, async {
            loop {
                match events.recv().await.unwrap() {
                    ServerEvent::AcpHistoryItem { row, .. }
                        if matches!(row.item, AcpItem::Tool(_)) =>
                    {
                        break
                    }
                    ServerEvent::AcpItem { item, .. } if matches!(*item, AcpItem::Tool(_)) => break,
                    _ => {}
                }
            }
        })
        .await
        .unwrap();
        if prompt == "one more thing" {
            tokio::time::sleep(crate::self_end::TRANSCRIPT_GRACE + Duration::from_millis(500))
                .await;
            let row = daemon.store.get_agent(&id).unwrap().unwrap();
            let alive = daemon.acp.is_live(&id);
            assert!(
                alive && !row.is_ended(),
                "new turn: ended={}, alive={alive}",
                row.is_ended()
            );
        }
        daemon.end_self(&id).unwrap();
        live.conn.notify("fixture/finish", json!({})).await.unwrap();
        tokio::time::timeout(EVENT_WAIT, async {
            while !matches!(
                events.recv().await.unwrap(),
                ServerEvent::StatusChanged {
                    status: AgentStatus::Finished,
                    ..
                }
            ) {}
        })
        .await
        .unwrap();
    }
    tokio::time::timeout(EVENT_WAIT, async {
        while !matches!(events.recv().await.unwrap(), ServerEvent::EntityUpserted { entity: berth_core::Entity::Agent(row) } if row.is_ended() && !row.alive) {}
    }).await.unwrap();
    let answers = daemon
        .acp_transcript(&id, 0)
        .unwrap()
        .into_iter()
        .filter_map(|at| match at.item {
            AcpItem::Assistant { text } => Some(text),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(answers, ["first goodbye", "final goodbye"]);
}

fn self_end_fixture(
    daemon: &Arc<Daemon>,
    worktree: berth_core::WorktreeId,
    dir: &std::path::Path,
    turn_script: Vec<serde_json::Value>,
) -> AgentId {
    let id = AgentId::generate();
    let path = dir.join(format!("self-end-{id}.json"));
    let mut script = vec![
        json!({"expect": "initialize", "result": {"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []}}),
        json!({"expect": "session/new", "result": {"sessionId": "mock-1"}}),
    ];
    script.extend(turn_script);
    std::fs::write(&path, json!(script).to_string()).unwrap();
    daemon
        .create_acp_agent_with(
            id.clone(),
            worktree,
            "synthetic self-end".into(),
            AcpProvider {
                id: "mock".into(),
                name: "Synthetic self-end".into(),
                command: std::env::current_exe().unwrap().display().to_string(),
                args: mock_agent_args(&path),
                driver: berth_core::acp::ACP_DRIVER.into(),
                enabled: true,
            },
            false,
            None,
            None,
            Arc::new(DaemonHost { agent: id.clone() }),
        )
        .unwrap();
    id
}

#[tokio::test]
async fn explicit_self_end_after_a_limit_leaves_the_other_chat_to_continue() {
    use crate::router::limit_continue;
    let dir = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(dir.path()).await.unwrap();
    let mut events = daemon.events.subscribe();
    let script = vec![
        json!({"expect": "session/prompt", "error": {"code": 429, "message": "Weekly usage limit reached. Try again in 2 hours."}}),
        json!({"expect": "session/prompt", "text": limit_continue::PROMPT, "result": {"stopReason": "end_turn"}}),
    ];
    let a = self_end_fixture(&daemon, worktree.clone(), dir.path(), script.clone());
    let b = self_end_fixture(&daemon, worktree, dir.path(), script);
    for id in [&a, &b] {
        daemon.acp_prompt(id, "work").await.unwrap();
        tokio::time::timeout(EVENT_WAIT, async {
            while !matches!(events.recv().await.unwrap(), ServerEvent::EntityUpserted { entity: berth_core::Entity::Agent(row) } if &row.id == id && row.provider_error.is_some()) {}
        }).await.unwrap();
    }
    daemon.continue_after_limits();
    for id in [&a, &b] {
        assert!(limit_continue::get(&daemon.store, id).is_some());
        assert!(daemon.acp.is_live(id));
    }
    let history = daemon.acp_transcript(&a, 0).unwrap();
    assert_eq!(
        daemon
            .store
            .conn()
            .execute("UPDATE limit_stops SET resets_at_ms = 1", [])
            .unwrap(),
        2
    );
    daemon.continue_after_limits();
    daemon.end_self(&a).unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while !matches!(events.recv().await.unwrap(), ServerEvent::StatusChanged { agent, status: AgentStatus::Finished, .. } if agent == b) {}
        while !daemon.store.get_agent(&a).unwrap().unwrap().is_ended() {
            events.recv().await.unwrap();
        }
    }).await.expect("the queued quota reset must not override A's explicit end");
    assert!(daemon.acp.is_live(&b));
    daemon.continue_after_limits();
    assert_eq!(history, daemon.acp_transcript(&a, 0).unwrap());
    assert!(!daemon.acp.is_live(&a));
    let continued = daemon
        .acp_transcript(&b, 0)
        .unwrap()
        .into_iter()
        .filter(
            |at| matches!(&at.item, AcpItem::User { text, .. } if text == limit_continue::PROMPT),
        )
        .count();
    assert_eq!(continued, 1);
    daemon.acp.kill(&b);
}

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
async fn chat_usage_limit_offers_a_route_for_manual_confirmation() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    daemon.provider_errors.set_test_rules(
        r#"
schema_version = 1
mode = "suggest"
[[rule]]
id = "fallback"
when = { provider_error = { kinds = ["usage_limit"] } }
then = [{ continue_in = { kind = "codex" } }]
"#,
    );
    let mut events = daemon.events.subscribe();
    let script_path = tmp.path().join("limited.json");
    let script = json!([
        {"expect": "initialize", "result": {"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []}},
        {"expect": "session/new", "result": {"sessionId": "mock-1"}},
        {"expect": "session/prompt", "error": {"code": 429, "message": "Weekly usage limit reached"}}
    ]);
    std::fs::write(&script_path, script.to_string()).unwrap();
    let agent = AgentId::generate();
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "mock".into(),
            AcpProvider {
                id: "claude".into(),
                name: "Mock Claude".into(),
                command: std::env::current_exe().unwrap().display().to_string(),
                args: mock_agent_args(&script_path),
                driver: berth_core::acp::ACP_DRIVER.into(),
                enabled: true,
            },
            false,
            None,
            None,
            Arc::new(DaemonHost {
                agent: agent.clone(),
            }),
        )
        .unwrap();
    daemon
        .acp_prompt(&agent, "continue the task")
        .await
        .unwrap();

    let session = tokio::time::timeout(EVENT_WAIT, async {
        loop {
            if let ServerEvent::EntityUpserted {
                entity: berth_core::Entity::Agent(row),
            } = events.recv().await.unwrap()
            {
                if row.id == agent && row.route_suggestion.is_some() {
                    break row;
                }
            }
        }
    })
    .await
    .expect("a chat stopped by its quota should offer a route even without a reset time");

    assert_eq!(session.status, AgentStatus::Finished);
    assert_eq!(
        session.route_suggestion.unwrap().action,
        berth_core::RouteAction::ContinueIn {
            kind: berth_core::AgentKind::Codex,
            model: None,
        }
    );
    assert!(!daemon.store.was_routed_on(&agent).unwrap());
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
            if let ServerEvent::AcpHistoryItem { row, .. } = events.recv().await.unwrap() {
                if matches!(row.item, AcpItem::Notice { .. }) {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn last_acp_context_is_restored_only_for_its_session_profile_and_model() {
    use crate::{hooks::HookEnv, store::Store};
    use berth_core::ContextFill;

    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("context.sqlite");
    let (daemon, worktree, path) =
        super::replay::daemon_in_with_store(temp.path(), Store::open(&db).unwrap())
            .await
            .unwrap();
    let agent = AgentId::generate();
    let host = Arc::new(DaemonHost {
        agent: agent.clone(),
    });
    let launch = |name: &str, script: serde_json::Value| {
        let script_path = temp.path().join(name);
        std::fs::write(&script_path, script.to_string()).unwrap();
        AcpProvider {
            id: "antigravity".into(),
            name: "Synthetic ACP profile".into(),
            command: std::env::current_exe().unwrap().display().to_string(),
            args: mock_agent_args(&script_path),
            driver: berth_core::acp::ACP_DRIVER.into(),
            enabled: true,
        }
    };
    let opts = json!([{
        "id": "model", "category": "model", "type": "select", "currentValue": "observed-model",
        "options": [{"value": "observed-model", "name": "Observed model"},
                    {"value": "another-model", "name": "Another model"}]
    }]);
    let init = json!({"expect": "initialize", "result": {"protocolVersion": 1,
        "agentCapabilities": {"loadSession": true}, "authMethods": []}});
    let mut unrelated = update("usage_update", json!({"used": 812, "size": 1_000}));
    unrelated["params"]["sessionId"] = json!("another-session");
    let first = launch(
        "initial.json",
        json!([
            init,
            {"expect": "session/new", "result": {"sessionId": "mock-1", "configOptions": opts}},
            {"expect": "session/prompt"},
            {"send": update("usage_update", json!({"used": 182, "size": 1_000}))},
            {"send": update("usage_update", json!({"used": 1, "size": 0}))},
            {"send": unrelated},
            {"reply_to": "session/prompt", "result": {"stopReason": "end_turn"}}
        ]),
    );
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "synthetic".into(),
            first,
            false,
            None,
            None,
            host.clone(),
        )
        .unwrap();
    assert_eq!(daemon.store.get_agent(&agent).unwrap().unwrap().model, None);
    let mut events = daemon.events.subscribe();
    daemon
        .acp_prompt(&agent, "offline test input")
        .await
        .unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while !matches!(events.recv().await.unwrap(), ServerEvent::StatusChanged {
            agent: ref id, status: AgentStatus::Finished, .. } if id == &agent)
        {}
    })
    .await
    .unwrap();
    let sample = ContextFill {
        used: 182,
        size: 1_000,
        ..ContextFill::default()
    };
    let expected = Some(sample);

    let replaced = daemon.acp.get(&agent).unwrap();
    daemon.acp.kill(&agent);
    drop(daemon);
    let daemon = Daemon::new(
        Arc::new(Store::open(&db).unwrap()),
        HookEnv {
            port: 0,
            token: String::new(),
        },
    );
    assert_eq!(daemon.acp_session(&agent).context, expected);

    assert_eq!(daemon.store.get_agent(&agent).unwrap().unwrap().model, None);

    let resumed = launch(
        "resumed.json",
        json!([
            init,
            {"expect": "session/load", "result": {"configOptions": opts}},
            {"expect": super::driver::REWIND, "result": {"sessionId": "mock-1"}},
            {"expect": "session/prompt"},
            {"send": update("usage_update", json!({"used": 182, "size": 1_000}))},
            {"reply_to": "session/prompt", "result": {"stopReason": "end_turn"}},
            {"expect": "session/set_config_option", "result": {"configOptions": [{
                "id": "model", "category": "model", "type": "select", "currentValue": "another-model",
                "options": [{"value": "observed-model", "name": "Observed model"},
                            {"value": "another-model", "name": "Another model"}]
            }]}}
        ]),
    );
    daemon
        .acp_start(
            &agent,
            std::path::Path::new(&path),
            &resumed,
            Some("mock-1".into()),
            host,
        )
        .unwrap();
    settled(&daemon, &agent).await;
    assert_eq!(daemon.acp_session(&agent).context, expected);

    let stored = || {
        daemon
            .store
            .acp_context(&agent, "antigravity", "mock-1", Some("observed-model"))
            .unwrap()
    };
    {
        let mut state = replaced.state.lock().unwrap();
        daemon.acp_reset_context(&agent, &replaced, &mut state);
        assert_eq!(
            stored(),
            expected,
            "displaced model change cannot delete the replacement's cache"
        );
        state.options.clear();
    }
    daemon.acp_context_prompt(&agent, &replaced, "mock-1");
    assert_eq!(
        stored(),
        expected,
        "displaced prompt cannot delete the replacement's cache"
    );

    let live = daemon.acp.get(&agent).unwrap();
    daemon
        .acp_rewind_session(&agent, &live, None)
        .await
        .unwrap();
    assert_eq!(daemon.acp_session(&agent).context, None);
    assert_eq!(
        stored(),
        None,
        "same-session rewind must invalidate the durable reading"
    );
    let mut events = daemon.events.subscribe();
    daemon
        .acp_prompt(&agent, "new turn after rewind")
        .await
        .unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while !matches!(events.recv().await.unwrap(), ServerEvent::StatusChanged {
            agent: ref id, status: AgentStatus::Finished, .. } if id == &agent)
        {}
    })
    .await
    .unwrap();
    assert_eq!(stored(), expected);
    daemon
        .acp_set_option(&agent, "model", "another-model")
        .await
        .unwrap();
    assert_eq!(daemon.acp_session(&agent).context, None);
    assert_eq!(stored(), None);
    daemon.acp.kill(&agent);

    // Test storage's identity guard independently of a live config event:
    // profile, session and explicit model changes must not revive an old
    // default snapshot even after the setting is changed back.
    daemon.store.set_agent_model(&agent, None).unwrap();
    let seed = || {
        daemon
            .store
            .remember_acp_context(&agent, "antigravity", "mock-1", "observed-model", sample)
            .unwrap()
    };

    seed();
    daemon
        .store
        .set_agent_model(&agent, Some("another-model"))
        .unwrap();
    assert_eq!(daemon.acp_session(&agent).context, None);
    daemon.store.set_agent_model(&agent, None).unwrap();
    assert_eq!(daemon.acp_session(&agent).context, None);

    seed();
    daemon
        .store
        .update_acp_provider(&agent, "antigravity-other")
        .unwrap();
    assert_eq!(daemon.acp_session(&agent).context, None);
    daemon
        .store
        .update_acp_provider(&agent, "antigravity")
        .unwrap();
    assert_eq!(daemon.acp_session(&agent).context, None);

    seed();
    daemon
        .store
        .set_agent_session_id(&agent, Some("another-session"))
        .unwrap();
    assert_eq!(daemon.acp_session(&agent).context, None);
    daemon
        .store
        .set_agent_session_id(&agent, Some("mock-1"))
        .unwrap();
    assert_eq!(daemon.acp_session(&agent).context, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn antigravity_reconnect_keeps_context_when_resume_defaults_to_another_model() {
    use crate::store::Store;
    use berth_core::ContextFill;

    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("reconnect-context.sqlite");
    let (daemon, worktree, path) =
        super::replay::daemon_in_with_store(temp.path(), Store::open(&db).unwrap())
            .await
            .unwrap();
    let agent = AgentId::generate();
    let host = Arc::new(DaemonHost {
        agent: agent.clone(),
    });
    let opts_for = |current: &str| {
        json!([{
            "id": "model", "category": "model", "type": "select", "currentValue": current,
            "options": [
                {"value": "gemini-4-neon", "name": "Gemini Neon"},
                {"value": "gemini-helium", "name": "Gemini Helium"},
                {"value": "gemini-pro-orchestrator-neon", "name": "Orchestrator (Neon)"},
                {"value": "claude-sonnet-5-5", "name": "Claude Sonnet 5.5"}
            ]
        }, {
            "id": "orchestrator_planner", "category": "other", "type": "select",
            "currentValue": "Gemini Neon (High)",
            "options": [{"value": "Gemini Neon (High)", "name": "Gemini Neon (High)"}]
        }, {
            "id": "orchestrator_executor", "category": "other", "type": "select",
            "currentValue": "Gemini Helium (High)",
            "options": [{"value": "Gemini Helium (High)", "name": "Gemini Helium (High)"}]
        }])
    };
    let launch = |name: &str, script: serde_json::Value| {
        let script_path = temp.path().join(name);
        std::fs::write(&script_path, script.to_string()).unwrap();
        AcpProvider {
            id: "antigravity".into(),
            name: "Antigravity".into(),
            command: std::env::current_exe().unwrap().display().to_string(),
            args: mock_agent_args(&script_path),
            driver: berth_core::acp::ACP_DRIVER.into(),
            enabled: true,
        }
    };
    let init = json!({"expect": "initialize", "result": {"protocolVersion": 1,
        "agentCapabilities": {"loadSession": true, "sessionCapabilities": {"resume": {}}},
        "authMethods": []}});

    let first = launch(
        "first.json",
        json!([
            init,
            {"expect": "session/new", "result": {"sessionId": "mock-1", "configOptions": opts_for("gemini-4-neon")}},
            {"expect": "session/set_config_option", "result": {"configOptions": opts_for("gemini-helium")}},
            {"expect": "session/prompt"},
            {"send": update("usage_update", json!({"used": 0, "size": 1_048_576}))},
            {"send": update("usage_update", json!({"used": 182_000, "size": 1_048_576}))},
            {"reply_to": "session/prompt", "result": {"stopReason": "end_turn"}}
        ]),
    );
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "antigravity".into(),
            first,
            false,
            None,
            None,
            host.clone(),
        )
        .unwrap();
    settled(&daemon, &agent).await;
    daemon
        .acp_set_option(&agent, "model", "gemini-helium")
        .await
        .unwrap();
    let mut events = daemon.events.subscribe();
    daemon.acp_prompt(&agent, "hi").await.unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while !matches!(events.recv().await.unwrap(), ServerEvent::StatusChanged {
            agent: ref id, status: AgentStatus::Finished, .. } if id == &agent)
        {}
    })
    .await
    .unwrap();
    let expected = ContextFill {
        used: 182_000,
        size: 1_048_576,
        ..ContextFill::default()
    };
    assert_eq!(daemon.acp_session(&agent).context, Some(expected));
    assert_eq!(
        daemon
            .store
            .acp_context(&agent, "antigravity", "mock-1", Some("gemini-helium"))
            .unwrap(),
        Some(expected)
    );

    daemon.acp.kill(&agent);
    assert_eq!(daemon.acp_session(&agent).context, Some(expected));

    {
        use super::wire::{Process, Wire};
        use super::{AcpLive, Conn, Transcript};
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicBool, AtomicU64};
        use std::sync::Mutex;
        use std::time::Instant;
        use tokio::sync::watch;

        struct DummyProcess;
        impl Process for DummyProcess {
            fn kill(&self) {}
            fn stderr_tail(&self) -> Vec<String> {
                Vec::new()
            }
        }
        let (_tx_in, rx_in) = tokio::sync::mpsc::unbounded_channel();
        let (tx_out, _rx_out) = tokio::sync::mpsc::unbounded_channel();
        let (conn, _inbound) = Conn::over(Wire {
            inbound: rx_in,
            outbound: tx_out,
            process: Arc::new(DummyProcess),
        });
        let connecting = Arc::new(AcpLive {
            conn,
            provider_id: "antigravity".into(),
            provider_name: "Antigravity".into(),
            cwd: PathBuf::from(&path),
            ready: watch::channel(None).0,
            new_codex_rollout: Default::default(),
            turn_open: AtomicBool::new(false),
            retry_notice_shown: AtomicBool::new(false),
            compacting: AtomicBool::new(false),
            can_cancel_compaction: false,
            requires_exact_resume: false,
            feedback_queue: Mutex::new(std::collections::VecDeque::new()),
            next_feedback_id: AtomicU64::new(1),
            transcript: Mutex::new(Transcript::after(0)),
            capabilities: Default::default(),
            notifications_handled: AtomicU64::new(0),
            replay_until: AtomicU64::new(0),
            last_active: Mutex::new(Instant::now()),
            state: Default::default(),
            context_observation: Default::default(),
            changing_model: AtomicU64::new(0),
            runtime_commands: Default::default(),
            skills: Default::default(),
            native_skills: Default::default(),
            next_queue_id: AtomicU64::new(1),
            prompt_item: Mutex::new(None),
            shared_hooks: Mutex::new(None),
            guidance_sent: AtomicBool::new(true),
        });
        daemon
            .acp
            .live
            .lock()
            .unwrap()
            .insert(agent.clone(), connecting.clone());
        assert_eq!(daemon.acp_session(&agent).context, Some(expected));
        connecting.ready.send_replace(Some(Ok("mock-1".into())));
        assert_eq!(daemon.acp_session(&agent).context, None);
        daemon.acp.kill(&agent);
    }

    let resumed = launch(
        "resumed.json",
        json!([
            init,
            {"expect": "session/resume", "result": {"sessionId": "mock-1", "configOptions": opts_for("gemini-4-neon")}},
            {"expect": "session/set_config_option"},
            {"send": update("config_option_update", json!({"configOptions": opts_for("gemini-helium")}))},
            {"reply_to": "session/set_config_option", "result": {"configOptions": opts_for("gemini-helium")}},
            {"expect": "session/set_config_option", "result": {"configOptions": opts_for("claude-sonnet-5-5")}}
        ]),
    );
    daemon
        .acp_start(
            &agent,
            std::path::Path::new(&path),
            &resumed,
            Some("mock-1".into()),
            host.clone(),
        )
        .unwrap();
    settled(&daemon, &agent).await;
    assert_eq!(daemon.acp_session(&agent).context, Some(expected));
    assert_eq!(
        daemon
            .store
            .acp_context(&agent, "antigravity", "mock-1", Some("gemini-helium"))
            .unwrap(),
        Some(expected)
    );

    daemon
        .acp_set_option(&agent, "model", "claude-sonnet-5-5")
        .await
        .unwrap();
    assert_eq!(daemon.acp_session(&agent).context, None);
    assert_eq!(
        daemon
            .store
            .acp_context(&agent, "antigravity", "mock-1", Some("gemini-helium"))
            .unwrap(),
        None
    );

    daemon.acp.kill(&agent);
    daemon
        .store
        .remember_acp_context(&agent, "antigravity", "mock-1", "gemini-4-neon", expected)
        .unwrap();
    let resumed_mismatch = launch(
        "resumed-mismatch.json",
        json!([
            init,
            {"expect": "session/resume", "result": {"sessionId": "mock-1", "configOptions": opts_for("gemini-4-neon")}},
            {"expect": "session/set_config_option", "result": {"configOptions": opts_for("claude-sonnet-5-5")}}
        ]),
    );
    daemon
        .acp_start(
            &agent,
            std::path::Path::new(&path),
            &resumed_mismatch,
            Some("mock-1".into()),
            host,
        )
        .unwrap();
    settled(&daemon, &agent).await;
    assert_eq!(daemon.acp_session(&agent).context, None);
    daemon.acp.kill(&agent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn antigravity_ambiguous_model_options_and_unconfirmed_usage_never_persist() {
    use crate::store::Store;
    use berth_core::ContextFill;

    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("unconfirmed.sqlite");
    let (daemon, worktree, path) =
        super::replay::daemon_in_with_store(temp.path(), Store::open(&db).unwrap())
            .await
            .unwrap();
    let agent = AgentId::generate();
    let host = Arc::new(DaemonHost {
        agent: agent.clone(),
    });
    let two_models = json!([
        {"id": "model", "category": "model", "type": "select", "currentValue": "gemini-4-neon",
         "options": [{"value": "gemini-4-neon", "name": "Gemini Neon"}]},
        {"id": "planner", "category": "model", "type": "select", "currentValue": "gemini-4-carbon",
         "options": [{"value": "gemini-4-carbon", "name": "Gemini Carbon"}]}
    ]);
    let script_path = temp.path().join("two-models.json");
    std::fs::write(
        &script_path,
        json!([
            {"expect": "initialize", "result": {"protocolVersion": 1,
                "agentCapabilities": {"loadSession": true}, "authMethods": []}},
            {"expect": "session/new", "result": {"sessionId": "mock-1", "configOptions": two_models}},
            {"expect": "session/prompt"},
            {"send": update("usage_update", json!({"used": 42_000, "size": 1_048_576}))},
            {"reply_to": "session/prompt", "result": {"stopReason": "end_turn"}}
        ])
        .to_string(),
    )
    .unwrap();
    let provider = AcpProvider {
        id: "antigravity".into(),
        name: "Antigravity".into(),
        command: std::env::current_exe().unwrap().display().to_string(),
        args: mock_agent_args(&script_path),
        driver: berth_core::acp::ACP_DRIVER.into(),
        enabled: true,
    };
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "antigravity".into(),
            provider,
            false,
            None,
            None,
            host.clone(),
        )
        .unwrap();
    settled(&daemon, &agent).await;
    let mut events = daemon.events.subscribe();
    daemon.acp_prompt(&agent, "hello").await.unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while !matches!(events.recv().await.unwrap(), ServerEvent::StatusChanged {
            agent: ref id, status: AgentStatus::Finished, .. } if id == &agent)
        {}
    })
    .await
    .unwrap();
    assert_eq!(
        daemon.acp_session(&agent).context,
        Some(ContextFill {
            used: 42_000,
            size: 1_048_576,
            ..ContextFill::default()
        })
    );
    assert_eq!(
        daemon
            .store
            .acp_context(&agent, "antigravity", "mock-1", None)
            .unwrap(),
        None
    );
    daemon.acp.kill(&agent);

    let unconfirmed_script = temp.path().join("no-options.json");
    std::fs::write(
        &unconfirmed_script,
        json!([
            {"expect": "initialize", "result": {"protocolVersion": 1,
                "agentCapabilities": {"loadSession": true}, "authMethods": []}},
            {"expect": "session/load", "result": {"sessionId": "mock-1"}},
            {"expect": "session/prompt"},
            {"send": update("usage_update", json!({"used": 55_000, "size": 1_048_576}))},
            {"reply_to": "session/prompt", "result": {"stopReason": "end_turn"}}
        ])
        .to_string(),
    )
    .unwrap();
    let provider2 = AcpProvider {
        id: "antigravity".into(),
        name: "Antigravity".into(),
        command: std::env::current_exe().unwrap().display().to_string(),
        args: mock_agent_args(&unconfirmed_script),
        driver: berth_core::acp::ACP_DRIVER.into(),
        enabled: true,
    };
    daemon
        .acp_start(
            &agent,
            std::path::Path::new(&path),
            &provider2,
            Some("mock-1".into()),
            host,
        )
        .unwrap();
    settled(&daemon, &agent).await;
    let mut events = daemon.events.subscribe();
    daemon.acp_prompt(&agent, "second").await.unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while !matches!(events.recv().await.unwrap(), ServerEvent::StatusChanged {
            agent: ref id, status: AgentStatus::Finished, .. } if id == &agent)
        {}
    })
    .await
    .unwrap();
    assert_eq!(
        daemon.acp_session(&agent).context,
        Some(ContextFill {
            used: 55_000,
            size: 1_048_576,
            ..ContextFill::default()
        })
    );
    assert_eq!(
        daemon
            .store
            .acp_context(&agent, "antigravity", "mock-1", None)
            .unwrap(),
        None
    );
    daemon.acp.kill(&agent);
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

#[tokio::test]
async fn session_info_update_only_renames_when_auto_title_pending() {
    use super::conn::Conn;
    use super::transcript::Transcript;
    use super::wire::{Process, Wire};
    use super::AcpLive;
    use berth_core::{Agent, AgentKind, Project, ProjectId, Worktree, WorktreeId};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU64};
    use std::sync::Mutex;
    use std::time::Instant;
    use tokio::sync::watch;

    struct DummyProcess;

    impl Process for DummyProcess {
        fn kill(&self) {}
        fn stderr_tail(&self) -> Vec<String> {
            Vec::new()
        }
    }

    let daemon = crate::registry::tests::test_daemon();
    daemon
        .store
        .insert_project(&Project {
            workspace_id: Default::default(),
            id: ProjectId("p1".into()),
            name: "proj".into(),
            repo_path: PathBuf::from("/tmp/proj"),
            sort_order: 0,
            pin_order: None,
        })
        .unwrap();
    daemon
        .store
        .insert_worktree(&Worktree {
            id: WorktreeId("w1".into()),
            project_id: ProjectId("p1".into()),
            path: PathBuf::from("/tmp/proj"),
            branch: "main".into(),
            is_main: true,
            sort_order: 0,
        })
        .unwrap();
    let make_agent = |id: &str, name: &str| Agent {
        creation_source: None,
        id: AgentId(id.into()),
        worktree_id: WorktreeId("w1".into()),
        name: name.into(),
        status: AgentStatus::Fresh,
        archived: false,
        archived_at: 0,
        ended_at: 0,
        unseen: false,
        kind: AgentKind::Acp,
        model: None,
        effort: None,
        session_id: None,
        sort_order: 0,
        status_changed_at: 0,
        alive: false,
        suggested_prompt: None,
        provider_error: None,
        routed_from: None,
        route_suggestion: None,
        resume_failure: None,
        work_item: None,
        stage: None,
        definition: None,
        acp_provider: Some("test".into()),
        backend: Backend::Chat,
    };

    let (_tx_in, rx_in) = tokio::sync::mpsc::unbounded_channel();
    let (tx_out, _rx_out) = tokio::sync::mpsc::unbounded_channel();
    let (conn, _inbound) = Conn::over(Wire {
        inbound: rx_in,
        outbound: tx_out,
        process: Arc::new(DummyProcess),
    });
    let live = AcpLive {
        conn,
        provider_id: "test".into(),
        provider_name: "test".into(),
        cwd: PathBuf::from("."),
        ready: watch::channel(None).0,
        new_codex_rollout: Default::default(),
        turn_open: AtomicBool::new(false),
        retry_notice_shown: AtomicBool::new(false),
        compacting: AtomicBool::new(false),
        can_cancel_compaction: false,
        requires_exact_resume: false,
        feedback_queue: Mutex::new(std::collections::VecDeque::new()),
        next_feedback_id: AtomicU64::new(1),
        transcript: Mutex::new(Transcript::after(0)),
        capabilities: Default::default(),
        notifications_handled: AtomicU64::new(0),
        replay_until: AtomicU64::new(0),
        last_active: Mutex::new(Instant::now()),
        state: Default::default(),
        context_observation: Default::default(),
        changing_model: AtomicU64::new(0),
        runtime_commands: Default::default(),
        skills: Default::default(),
        native_skills: Default::default(),
        next_queue_id: AtomicU64::new(1),
        prompt_item: Mutex::new(None),
        shared_hooks: Mutex::new(None),
        guidance_sent: AtomicBool::new(true),
    };

    let title_update = |title: &str| {
        json!({
            "update": {
                "sessionUpdate": "session_info_update",
                "title": title,
            }
        })
    };

    let fixed = AgentId("acp-fixed".into());
    daemon
        .store
        .insert_agent_with_auto_title(&make_agent("acp-fixed", "factory-stage"), false)
        .unwrap();
    daemon.acp_update(&fixed, &live, &title_update("Auto Title"), Instant::now());
    assert_eq!(
        daemon.store.get_agent(&fixed).unwrap().unwrap().name,
        "factory-stage"
    );

    let pending = AgentId("acp-pending".into());
    daemon
        .store
        .insert_agent_with_auto_title(&make_agent("acp-pending", "chat 1"), true)
        .unwrap();
    daemon.acp_update(
        &pending,
        &live,
        &title_update("First Title"),
        Instant::now(),
    );
    assert_eq!(
        daemon.store.get_agent(&pending).unwrap().unwrap().name,
        "First Title"
    );
    assert!(!daemon.store.agent_auto_title_pending(&pending).unwrap());

    daemon.acp_update(
        &pending,
        &live,
        &title_update("Second Title"),
        Instant::now(),
    );
    assert_eq!(
        daemon.store.get_agent(&pending).unwrap().unwrap().name,
        "First Title"
    );
}

struct RecordingHost {
    specs: std::sync::Mutex<Vec<super::wire::LaunchSpec>>,
    reply: std::sync::Mutex<String>,
    prompts: Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    response_gate: std::sync::Mutex<Option<Arc<tokio::sync::Notify>>>,
}

impl RecordingHost {
    fn new(reply: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            specs: Default::default(),
            reply: std::sync::Mutex::new(reply.into()),
            prompts: Default::default(),
            response_gate: Default::default(),
        })
    }

    fn take_specs(&self) -> Vec<super::wire::LaunchSpec> {
        std::mem::take(&mut *self.specs.lock().unwrap())
    }
}

struct ChannelProcess {
    to_berth: tokio::sync::mpsc::UnboundedSender<super::wire::WireIn>,
}

impl super::wire::Process for ChannelProcess {
    fn kill(&self) {
        let _ = self.to_berth.send(super::wire::WireIn::Exited(None));
    }

    fn stderr_tail(&self) -> Vec<String> {
        Vec::new()
    }
}

impl super::wire::Host for RecordingHost {
    fn spawn(&self, spec: super::wire::LaunchSpec) -> anyhow::Result<super::wire::Wire> {
        self.specs.lock().unwrap().push(spec);
        let reply = self.reply.lock().unwrap().clone();
        let prompts = self.prompts.clone();
        let response_gate = self.response_gate.lock().unwrap().clone();
        let (to_berth, inbound) = tokio::sync::mpsc::unbounded_channel();
        let (outbound, mut from_berth) = tokio::sync::mpsc::unbounded_channel::<String>();
        let tx = to_berth.clone();
        tokio::spawn(async move {
            while let Some(raw) = from_berth.recv().await {
                let Ok(msg) = serde_json::from_str::<serde_json::Value>(&raw) else {
                    continue;
                };
                let Some(method) = msg.get("method").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                let id = msg.get("id").cloned().unwrap_or(serde_json::Value::Null);
                let send = |value: serde_json::Value| {
                    let _ = tx.send(super::wire::WireIn::line(value.to_string()));
                };
                match method {
                    "initialize" => send(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []}
                    })),
                    "session/new" | "session/load" => send(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {"sessionId": "mock-role-1"}
                    })),
                    "session/prompt" => {
                        prompts
                            .lock()
                            .unwrap()
                            .push(msg["params"]["prompt"].clone());
                        if let Some(gate) = &response_gate {
                            gate.notified().await;
                        }
                        send(update(
                            "agent_message_chunk",
                            json!({"content": {"type": "text", "text": reply}}),
                        ));
                        send(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {"stopReason": "end_turn"}
                        }));
                    }
                    _ => {}
                }
            }
        });
        Ok(super::wire::Wire {
            inbound,
            outbound,
            process: Arc::new(ChannelProcess { to_berth }),
        })
    }
}

#[tokio::test]
async fn retired_gemini_history_stays_readable_without_spawning_a_provider() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let id = AgentId::generate();
    daemon
        .store
        .insert_acp_agent(&id, &worktree, "Old Gemini chat", "gemini", false, None)
        .unwrap();
    let message = berth_core::acp::AcpItem::Assistant {
        text: "saved answer".into(),
    };
    daemon
        .store
        .put_acp_item(&id, 1, &serde_json::to_string(&message).unwrap(), 10)
        .unwrap();

    let transcript = daemon.acp_transcript(&id, 0).unwrap();
    assert_eq!(transcript.len(), 1);
    assert_eq!(transcript[0].item, message);
    assert!(daemon.acp_ensure(&id).is_err());
    assert!(!daemon.is_alive(&berth_core::protocol::SessionRef::Agent(id)));
}

fn antigravity_provider() -> AcpProvider {
    AcpProvider {
        id: "antigravity".into(),
        name: "Antigravity".into(),
        command: "agy".into(),
        args: vec!["acp".into()],
        driver: berth_core::acp::ACP_DRIVER.into(),
        enabled: true,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn antigravity_accepts_follow_ups_before_the_subagent_finishes() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let agent = AgentId::generate();
    let script_path = tmp.path().join("steering.json");
    let end_turn = json!({"stopReason": "end_turn"});
    let script = json!([
        {"expect": "initialize", "result": {
            "protocolVersion": 1, "agentCapabilities": {}, "authMethods": [],
            "agentInfo": {"name": "Antigravity ACP Server", "version": "1.5.31"}
        }},
        {"expect": "session/new", "result": {"sessionId": "mock-1"}},
        {"expect": "session/prompt", "text": "start child", "save_as": "original"},
        {"send": update("tool_call", json!({
            "toolCallId": "child", "title": "Run invoke_subagent", "status": "in_progress"
        }))},
        {"expect": "session/prompt", "text": "first follow-up", "save_as": "first"},
        {"reply_to": "original", "result": end_turn},
        {"expect": "session/prompt", "text": "second follow-up", "save_as": "second"},
        {"reply_to": "first", "result": end_turn},
        {"send": update("tool_call_update", json!({"toolCallId": "child", "status": "completed"}))},
        {"reply_to": "second", "result": end_turn},
    ]);
    std::fs::write(&script_path, script.to_string()).unwrap();
    let provider = AcpProvider {
        command: std::env::current_exe().unwrap().display().to_string(),
        args: mock_agent_args(&script_path),
        ..antigravity_provider()
    };
    let mut events = daemon.events.subscribe();
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "steering".into(),
            provider,
            false,
            None,
            None,
            Arc::new(DaemonHost {
                agent: agent.clone(),
            }),
        )
        .unwrap();
    daemon.acp_prompt(&agent, "start child").await.unwrap();
    assert!(daemon.acp_session(&agent).caps.steer);
    tokio::time::timeout(EVENT_WAIT, async {
        loop {
            if let ServerEvent::AcpHistoryItem { row, .. } = events.recv().await.unwrap() {
                if matches!(row.item, AcpItem::Tool(tool) if tool.status == "in_progress") {
                    break;
                }
            }
        }
        assert!(daemon.acp_session(&agent).subagents["agy:subagent:child"].group);
        for text in ["first follow-up", "second follow-up"] {
            daemon.acp_prompt_interactive(&agent, text, vec![]).await.unwrap();
            assert!(daemon.acp_session(&agent).queue.is_empty());
        }
        let mut completed = false;
        loop {
            match events.recv().await.unwrap() {
                ServerEvent::AcpHistoryItem { row, .. }
                    if matches!(&row.item, AcpItem::Tool(tool) if tool.status == "completed") =>
                {
                    completed = true;
                }
                ServerEvent::StatusChanged { status: AgentStatus::Finished, .. } => {
                    assert!(completed, "Antigravity ended the turn while the child was running");
                    assert!(daemon.acp_session(&agent).subagents.is_empty());
                    break;
                }
                _ => {}
            }
        }
    })
    .await
    .expect("Antigravity did not finish the steered turn");
    daemon.acp.kill(&agent);
}

#[cfg(windows)]
struct WindowsRoleFixtureHost {
    marker: std::path::PathBuf,
    source_pid: Option<u32>,
}

#[cfg(windows)]
impl super::wire::Host for WindowsRoleFixtureHost {
    fn spawn(&self, spec: super::wire::LaunchSpec) -> anyhow::Result<super::wire::Wire> {
        let program = std::env::current_exe()?;
        let (_, module) = module_path!().split_once("::").unwrap();
        let fixture = format!("{module}::run_unattended_role_fixture");
        let mut command = tokio::process::Command::new(&program);
        command.args(["--exact", &fixture, "--ignored", "--nocapture", "--quiet"]);
        command
            .current_dir(spec.cwd)
            .env("BERTH_ROLE_FIXTURE_PROMPT", &self.marker);
        if let Some(pid) = self.source_pid {
            command.env("BERTH_ROLE_FIXTURE_SOURCE_PID", pid.to_string());
        } else {
            command.env_remove("BERTH_ROLE_FIXTURE_SOURCE_PID");
        }
        super::wire::pipe(command, &AgentId::generate(), &program, None, true)
    }
}

#[cfg(windows)]
#[test]
#[ignore = "subprocess fixture for the Windows ACP handoff test"]
fn run_unattended_role_fixture() {
    use std::io::{BufRead, Write};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};
    let Some(marker) = std::env::var_os("BERTH_ROLE_FIXTURE_PROMPT") else {
        return;
    };
    let source = if let Ok(pid) = std::env::var("BERTH_ROLE_FIXTURE_SOURCE_PID") {
        let pid = pid.parse().unwrap();
        unsafe {
            let handle = OpenProcess(SYNCHRONIZE, 0, pid);
            assert!(!handle.is_null());
            let handle = OwnedHandle::from_raw_handle(handle);
            assert_eq!(WaitForSingleObject(handle.as_raw_handle(), 0), WAIT_TIMEOUT);
            Some(handle)
        }
    } else {
        std::fs::write(&marker, std::process::id().to_string()).unwrap();
        None
    };
    let mut out = std::io::stdout().lock();
    // libtest can print a test prefix before entering the fixture; keep it
    // off the JSON-RPC response line.
    writeln!(out).unwrap();
    out.flush().unwrap();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(request) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        let id = request["id"].clone();
        let result = match request["method"].as_str() {
            Some("initialize") => {
                json!({"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []})
            }
            Some("session/new" | "session/load") => json!({"sessionId": "fixture-role"}),
            Some("session/prompt") => {
                let prompt = request["params"]["prompt"][0]["text"].as_str().unwrap();
                let source_stopped = source.as_ref().is_some_and(|handle| unsafe {
                    WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_OBJECT_0
                });
                let mut log = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&marker)
                    .unwrap();
                writeln!(
                    log,
                    "{}",
                    json!({"prompt": prompt, "source_stopped": source_stopped})
                )
                .unwrap();
                let report = "STATUS: done\n\n```json\n{\"status\":\"done\",\"summary\":\"exact handoff\",\"evidence\":[],\"notChecked\":[],\"decisions\":[],\"questions\":[]}\n```";
                writeln!(out, "{}", json!({
                    "jsonrpc": "2.0", "method": "session/update",
                    "params": {"sessionId": "fixture-role", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": report}}}
                })).unwrap();
                json!({"stopReason": "end_turn"})
            }
            _ => continue,
        };
        writeln!(
            out,
            "{}",
            json!({"jsonrpc": "2.0", "id": id, "result": result})
        )
        .unwrap();
        out.flush().unwrap();
    }
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn windows_acp_handoff_runs_only_after_the_original_job_is_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let old = AgentId::generate();
    let new = AgentId::generate();
    let role = role_launch("windows-handoff");
    let mut staged = role.clone();
    staged.work = "handoff/windows-fixture".into();
    let provider = AcpProvider {
        id: "windows-role-fixture".into(),
        ..antigravity_provider()
    };
    let received = tmp.path().join("received");
    let marker = tmp.path().join("old");
    daemon
        .create_acp_agent_with(
            old.clone(),
            worktree.clone(),
            "old role".into(),
            provider.clone(),
            false,
            None,
            Some(&role),
            Arc::new(WindowsRoleFixtureHost {
                marker: marker.clone(),
                source_pid: None,
            }),
        )
        .unwrap();
    tokio::time::timeout(
        Duration::from_secs(8),
        daemon.prepare_acp_route(&old, None, None),
    )
    .await
    .expect("old fixture did not become ready")
    .unwrap();
    let source = daemon.acp_role_process_group(&old).unwrap();
    assert!(source.supports_fence());
    let source_pid = std::fs::read_to_string(marker).unwrap().parse().unwrap();
    daemon
        .create_acp_agent_with(
            new.clone(),
            worktree,
            "new role".into(),
            provider,
            false,
            None,
            Some(&staged),
            Arc::new(WindowsRoleFixtureHost {
                marker: received.clone(),
                source_pid: Some(source_pid),
            }),
        )
        .unwrap();
    tokio::time::timeout(
        Duration::from_secs(8),
        daemon.prepare_acp_route(&new, None, None),
    )
    .await
    .expect("new fixture did not become ready")
    .unwrap();
    assert!(daemon
        .acp_role_process_group(&new)
        .is_some_and(|group| group.supports_fence()));
    assert!(crate::role_run::finish_handoff(
        &daemon.store,
        &old,
        &new,
        &role,
        &staged.work,
        "original brief; do not redo verified work",
    )
    .unwrap());
    daemon.recover_waiting_role(&new).await.unwrap();
    assert!(matches!(
        crate::role_dispatch::state(&daemon.store.conn(), &new).unwrap(),
        Some(crate::role_dispatch::Dispatch::FencingHere { .. })
    ));
    assert!(!crate::role_dispatch::claim(&daemon.store.conn(), &new, None).unwrap());
    assert!(source.leader_alive());
    assert!(source.fence().await);
    crate::role_dispatch::fence_confirmed(&daemon.store.conn(), &new).unwrap();
    daemon.recover_waiting_role(&new).await.unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if let Some(crate::role_run::Reported::Report(report)) =
                crate::role_run::reported(&daemon.store, &role.hub_key, &role.work).unwrap()
            {
                assert_eq!(report["summary"], "exact handoff");
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the fenced successor did not settle the original role");
    daemon.recover_waiting_role(&new).await.unwrap();
    let marker = std::fs::read_to_string(received).unwrap();
    let receipts: Vec<_> = marker
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect();
    assert_eq!(
        receipts,
        [json!({"prompt": "original brief; do not redo verified work", "source_stopped": true})]
    );
    assert!(!source.leader_alive());
}

fn role_launch(work: &str) -> crate::role_run::RoleLaunch {
    crate::role_run::RoleLaunch {
        hub_key: "hub".into(),
        work: work.into(),
        brief: None,
        run: berth_hub::RoleRun {
            role: "reviewer".into(),
            stage: Some("review".into()),
            task: Some("T-42".into()),
            resume: None,
        },
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_antigravity_acp_role_run_passes_args_and_env_and_settles_on_turn_end() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let mut events = daemon.events.subscribe();
    let report = r#"{"status":"done","summary":"ok","evidence":[],"notChecked":[],"decisions":[],"questions":[]}"#;
    let host = RecordingHost::new(format!("STATUS: done\n\n```json\n{report}\n```"));
    let agent = AgentId::generate();
    let role = role_launch("w-acp-1");

    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "reviewer".into(),
            antigravity_provider(),
            false,
            None,
            Some(&role),
            host.clone(),
        )
        .unwrap();

    let row = daemon.store.get_agent(&agent).unwrap().unwrap();
    assert_eq!(row.work_item.as_deref(), Some("T-42"));
    assert_eq!(row.stage.as_deref(), Some("review"));

    let specs = host.take_specs();
    assert_eq!(specs.len(), 1);
    assert_eq!(
        specs[0].args,
        vec![
            "acp",
            "--agent",
            "reviewer",
            "--dangerously-skip-permissions"
        ]
    );
    assert!(specs[0]
        .env
        .iter()
        .any(|(k, v)| k == "JIG_ROLE" && v == "reviewer"));
    assert!(specs[0]
        .env
        .iter()
        .any(|(k, v)| k == "OTEL_RESOURCE_ATTRIBUTES" && v.contains("berth.role=reviewer")));

    daemon.acp_prompt(&agent, "review this").await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let ServerEvent::StatusChanged {
                agent: id,
                status: AgentStatus::Finished,
                ..
            } = events.recv().await.unwrap()
            {
                if id == agent {
                    break;
                }
            }
        }
    })
    .await
    .expect("the turn did not finish");

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let ended = daemon.store.get_agent(&agent).unwrap().unwrap().is_ended();
            if ended {
                if let Some(crate::role_run::Reported::Report(value)) =
                    crate::role_run::reported(&daemon.store, "hub", "w-acp-1").unwrap()
                {
                    assert_eq!(value["status"], "done");
                    break;
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the ACP role report did not settle and end immediately");
    daemon.acp.kill(&agent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_live_idle_acp_successor_dispatches_the_saved_role_brief_only_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let report = r#"{"status":"done","summary":"ok","evidence":[],"notChecked":[],"decisions":[],"questions":[]}"#;
    let host = RecordingHost::new(format!("STATUS: done\n\n```json\n{report}\n```"));
    let gate = Arc::new(tokio::sync::Notify::new());
    *host.response_gate.lock().unwrap() = Some(gate.clone());
    let agent = AgentId::generate();
    let role = role_launch("w-saved-dispatch");
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "reviewer".into(),
            antigravity_provider(),
            false,
            None,
            Some(&role),
            host.clone(),
        )
        .unwrap();
    daemon.prepare_acp_route(&agent, None, None).await.unwrap();
    assert!(daemon.is_alive(&berth_core::protocol::SessionRef::Agent(agent.clone())));
    assert!(host.prompts.lock().unwrap().is_empty());
    crate::role_dispatch::enqueue(
        &daemon.store.conn(),
        &agent,
        "inspect the existing change",
        false,
    )
    .unwrap();

    daemon.recover_waiting_role(&agent).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while host.prompts.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the request did not reach the provider");
    assert!(
        matches!(
            crate::role_dispatch::state(&daemon.store.conn(), &agent).unwrap(),
            Some(crate::role_dispatch::Dispatch::SendingHere { .. })
        ),
        "an in-memory request without a provider response is still uncertain on restart"
    );
    daemon.recover_waiting_role(&agent).await.unwrap();
    assert_eq!(host.prompts.lock().unwrap().len(), 1);
    gate.notify_one();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !matches!(
            crate::role_run::reported(&daemon.store, "hub", &role.work).unwrap(),
            Some(crate::role_run::Reported::Report(_))
        ) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the saved dispatch did not reach the live successor");
    daemon.recover_waiting_role(&agent).await.unwrap();
    let prompts = host.prompts.lock().unwrap();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0][0]["text"], "inspect the existing change");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_acp_role_run_without_a_json_block_settles_as_failed_and_ends() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let host = RecordingHost::new("STATUS: done\n\nforgot the fenced json block");
    let agent = AgentId::generate();
    let role = role_launch("w-acp-bad");

    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "reviewer".into(),
            antigravity_provider(),
            false,
            None,
            Some(&role),
            host,
        )
        .unwrap();

    daemon.acp_prompt(&agent, "review this").await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let ended = daemon.store.get_agent(&agent).unwrap().unwrap().is_ended();
            if ended {
                if let Some(crate::role_run::Reported::Failed(why)) =
                    crate::role_run::reported(&daemon.store, "hub", "w-acp-bad").unwrap()
                {
                    assert!(why.contains("no ```json block"), "{why}");
                    break;
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the invalid ACP role report did not fail and end immediately");
    daemon.acp.kill(&agent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reopened_acp_role_run_respawns_with_its_stored_role_args_and_env() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, path) = daemon_in(tmp.path()).await.unwrap();
    let host = RecordingHost::new("STATUS: done\n\nno json");
    let agent = AgentId::generate();
    let role = role_launch("w-acp-reopen");

    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "reviewer".into(),
            antigravity_provider(),
            false,
            None,
            Some(&role),
            host.clone(),
        )
        .unwrap();
    settled(&daemon, &agent).await;
    let _ = host.take_specs();

    daemon.end_agent(&agent).unwrap();
    assert!(daemon.store.get_agent(&agent).unwrap().unwrap().is_ended());
    assert!(!daemon.acp.is_live(&agent));

    assert!(daemon.reopen_for_role(&agent).unwrap());
    let next_role = role_launch("w-acp-reopen-2");
    crate::role_run::remember(&daemon.store, &agent, &next_role).unwrap();
    daemon
        .acp_start(
            &agent,
            std::path::Path::new(&path),
            &antigravity_provider(),
            Some("mock-role-1".into()),
            host.clone(),
        )
        .unwrap();

    let specs = host.take_specs();
    assert_eq!(specs.len(), 1);
    assert_eq!(
        specs[0].args,
        vec![
            "acp",
            "--agent",
            "reviewer",
            "--dangerously-skip-permissions"
        ]
    );
    assert!(specs[0]
        .env
        .iter()
        .any(|(k, v)| k == "JIG_ROLE" && v == "reviewer"));
    assert!(specs[0]
        .env
        .iter()
        .any(|(k, v)| k == "OTEL_RESOURCE_ATTRIBUTES" && v.contains("berth.role=reviewer")));
    daemon.acp.kill(&agent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acp_slash_handles_ui_action_shared_commands_without_forwarding() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _path) = daemon_in(tmp.path()).await.unwrap();
    let agent = AgentId::generate();
    let host = RecordingHost::new("ok");
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "chat".into(),
            antigravity_provider(),
            false,
            None,
            None,
            host,
        )
        .unwrap();
    settled(&daemon, &agent).await;
    let live = daemon.acp.get(&agent).unwrap();
    for cmd in [
        "/config",
        "/settings",
        "/skills",
        "/plugins",
        "/mcp",
        "/resume",
        "/diff",
    ] {
        assert!(
            daemon
                .acp_slash(&agent, &live, cmd)
                .await
                .unwrap()
                .is_some(),
            "{cmd} must be handled locally rather than forwarded to the LLM"
        );
    }
    daemon.acp.kill(&agent);
}

async fn mock_idle_chat() -> (tempfile::TempDir, Arc<Daemon>, AgentId, Arc<super::AcpLive>) {
    mock_chat_with_steps(vec![]).await
}

async fn mock_chat_with_steps(
    steps: Vec<serde_json::Value>,
) -> (tempfile::TempDir, Arc<Daemon>, AgentId, Arc<super::AcpLive>) {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let script_path = tmp.path().join("idle.json");
    let mut script = vec![
        json!({"expect": "initialize", "result": {"protocolVersion": 1, "agentCapabilities": {}}}),
        json!({"expect": "session/new", "result": {"sessionId": "mock-1"}}),
    ];
    script.extend(steps);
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
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "mock".into(),
            provider,
            false,
            None,
            None,
            Arc::new(DaemonHost {
                agent: agent.clone(),
            }),
        )
        .unwrap();
    let live = daemon.acp.get(&agent).unwrap();
    tokio::time::timeout(EVENT_WAIT, live.session_id())
        .await
        .unwrap()
        .unwrap();
    (tmp, daemon, agent, live)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chat_stop_cancels_the_turn_without_killing_the_session() {
    use std::sync::atomic::Ordering;

    let (_tmp, daemon, agent, live) = mock_chat_with_steps(vec![
        json!({"expect": "session/prompt"}),
        json!({"send": update("agent_message_chunk", json!({
            "content": {"type": "text", "text": "first turn running"}
        }))}),
        json!({"expect": "session/cancel"}),
        json!({"reply_to": "session/prompt", "result": {"stopReason": "cancelled"}}),
        json!({"expect": "session/prompt", "result": {"stopReason": "end_turn"}}),
    ])
    .await;

    // An idle click and a stale click after cancellation must preserve the ACP connection.
    daemon.acp_stop(&agent).await.unwrap();
    assert!(Arc::ptr_eq(&daemon.acp.get(&agent).unwrap(), &live));
    daemon.acp_prompt(&agent, "first turn").await.unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while live.notifications_handled.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    daemon.acp_stop(&agent).await.unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while live.turn_open.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    daemon.acp_stop(&agent).await.unwrap();
    assert!(Arc::ptr_eq(&daemon.acp.get(&agent).unwrap(), &live));
    daemon
        .acp_prompt(&agent, "next turn in the same session")
        .await
        .unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while live.turn_open.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(Arc::ptr_eq(&daemon.acp.get(&agent).unwrap(), &live));
    daemon.acp.kill(&agent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compact_is_forwarded_only_when_the_agent_advertises_the_native_command() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let host = RecordingHost::new("mock compact result");
    let agent = AgentId::generate();
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "chat".into(),
            antigravity_provider(),
            false,
            None,
            None,
            host.clone(),
        )
        .unwrap();
    settled(&daemon, &agent).await;
    let live = daemon.acp.get(&agent).unwrap();
    assert!(!live.state.lock().unwrap().caps.compact);
    let advertise = |commands| {
        let params = json!({"update": {
            "sessionUpdate": "available_commands_update",
            "availableCommands": commands
        }});
        *live.runtime_commands.lock().unwrap() = super::map::available_commands(&params).unwrap();
        daemon.acp_refresh_catalog(&agent, &live);
    };
    let text = "/compact keep deployment notes";
    daemon.acp_prompt(&agent, text).await.unwrap();
    advertise(json!([{"name": "compact", "_meta": {"berth": {"kind": "skill"}}}]));
    daemon.acp_prompt(&agent, text).await.unwrap();
    assert_eq!(
        daemon
            .acp_transcript(&agent, 0)
            .unwrap()
            .iter()
            .filter(
                |at| matches!(&at.item, AcpItem::Notice { text, .. } if text.contains("/compact"))
            )
            .count(),
        2
    );
    assert!(host.prompts.lock().unwrap().is_empty());

    advertise(json!([{"name": "compact", "description": "Compact"}]));
    daemon.acp_prompt(&agent, text).await.unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while host.prompts.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("compact did not reach the provider as a prompt");
    assert_eq!(host.prompts.lock().unwrap()[0][0]["text"], text);
    daemon.acp.kill(&agent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compaction_rejects_prompts_before_history_and_refuses_unavailable_cancel() {
    use std::sync::atomic::Ordering;

    let (_tmp, daemon, agent, live) = mock_idle_chat().await;
    live.compacting.store(true, Ordering::SeqCst);

    let error = daemon.acp_prompt(&agent, "not yet").await.unwrap_err();
    assert!(error.to_string().contains("Wait for compaction"));
    daemon.acp_prompt(&agent, "/stop").await.unwrap();
    assert!(live.compacting.load(Ordering::SeqCst));
    let err = daemon.acp_stop(&agent).await.unwrap_err();
    assert!(err.to_string().contains("cannot cancel compaction"));
    let items = daemon.acp_transcript(&agent, 0).unwrap();
    assert!(!items
        .iter()
        .any(|at| matches!(&at.item, AcpItem::User { .. })));
    assert!(items.iter().any(|at| matches!(&at.item, AcpItem::Notice { text, .. } if text.contains("cannot cancel compaction"))));
    daemon.acp.kill(&agent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_followup_feedback_request_remains_visible_after_the_previous_reply() {
    use super::Pending;
    use berth_core::{FeedbackKind, FeedbackRequest};

    let (_tmp, daemon, agent, live) = mock_idle_chat().await;
    let enqueue = |title: &str| {
        daemon.acp_enqueue_feedback(
            &agent,
            &live,
            Pending::Permission {
                rpc_id: json!(title),
                option_ids: vec!["allow".into()],
            },
            FeedbackRequest {
                kind: FeedbackKind::Permission,
                title: title.into(),
                detail: None,
                options: vec!["Allow".into()],
                always_allow: false,
                form: None,
                request_id: String::new(),
                pending_count: 0,
            },
        )
    };
    let first = enqueue("first");
    let in_flight = live.feedback_queue.lock().unwrap().pop_front().unwrap();
    assert_eq!(in_flight.request_id, first);
    let next = enqueue("next");
    daemon.acp_refresh_feedback_after_answer(&agent, &live);
    let visible = daemon.feedback.all();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].1.request_id, next);
    assert_eq!(visible[0].1.pending_count, 1);
    assert_eq!(
        daemon.store.get_agent(&agent).unwrap().unwrap().status,
        AgentStatus::NeedsFeedback
    );
    daemon
        .answer_feedback(
            &agent,
            berth_core::acp::FeedbackAnswer::Option(0),
            Some(next),
            berth_hub::FactoryActor::Owner,
        )
        .await
        .unwrap();
    assert!(daemon.feedback.all().is_empty());
    assert_eq!(
        daemon.store.get_agent(&agent).unwrap().unwrap().status,
        AgentStatus::Running
    );
    daemon.acp.kill(&agent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn acp_sessions_report_pids_to_metrics_without_duplicating_restore() {
    use super::driver::{run_translator, Frame, Outputs, Translator};
    use super::wire::{Host, LaunchSpec, Process, Wire, WireIn};
    use super::{AcpLive, Conn, Transcript};
    use crate::registry::tests::{seed_agent, seed_projects, seed_worktree, test_daemon};
    use berth_core::SessionRef;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU64};
    use std::sync::Mutex;
    use std::time::Instant;
    use tokio::sync::{mpsc, watch};

    struct FixedPidProcess(Option<u32>);
    impl Process for FixedPidProcess {
        fn kill(&self) {}
        fn stderr_tail(&self) -> Vec<String> {
            Vec::new()
        }
        fn pid(&self) -> Option<u32> {
            self.0
        }
    }

    struct FakeHost {
        pid: u32,
        native_in: Mutex<Option<mpsc::UnboundedSender<WireIn>>>,
    }
    impl Host for FakeHost {
        fn spawn(&self, _spec: LaunchSpec) -> anyhow::Result<Wire> {
            let (tx_in, rx_in) = mpsc::unbounded_channel();
            let (tx_out, _rx_out) = mpsc::unbounded_channel();
            *self.native_in.lock().unwrap() = Some(tx_in);
            Ok(Wire {
                inbound: rx_in,
                outbound: tx_out,
                process: Arc::new(FixedPidProcess(Some(self.pid))),
            })
        }
    }

    struct FakeTranslator;
    impl Translator for FakeTranslator {
        fn on_berth(&mut self, frame: Frame, out: &mut Outputs) -> anyhow::Result<()> {
            if let Frame::Request { id, .. } = frame {
                out.start_native(LaunchSpec {
                    program: "fake".into(),
                    args: Vec::new(),
                    cwd: PathBuf::from("."),
                    env: Vec::new(),
                    profile: None,
                    shell_env_args: None,
                })?;
                out.reply(id, json!({}));
            }
            Ok(())
        }
        fn on_native(&mut self, _line: &str, _out: &mut Outputs) -> anyhow::Result<()> {
            Ok(())
        }
        fn native_exited(&mut self, _code: Option<i32>, _out: &mut Outputs) -> anyhow::Result<()> {
            Ok(())
        }
    }

    let make_live = |conn: Arc<Conn>, cwd: PathBuf| {
        Arc::new(AcpLive {
            conn,
            provider_id: "antigravity".into(),
            provider_name: "Antigravity".into(),
            cwd,
            ready: watch::channel(None).0,
            new_codex_rollout: Default::default(),
            turn_open: AtomicBool::new(false),
            retry_notice_shown: AtomicBool::new(false),
            compacting: AtomicBool::new(false),
            can_cancel_compaction: false,
            requires_exact_resume: false,
            feedback_queue: Mutex::new(std::collections::VecDeque::new()),
            next_feedback_id: AtomicU64::new(1),
            transcript: Mutex::new(Transcript::after(0)),
            capabilities: Default::default(),
            notifications_handled: AtomicU64::new(0),
            replay_until: AtomicU64::new(0),
            last_active: Mutex::new(Instant::now()),
            state: Default::default(),
            context_observation: Default::default(),
            changing_model: AtomicU64::new(0),
            runtime_commands: Default::default(),
            skills: Default::default(),
            native_skills: Default::default(),
            next_queue_id: AtomicU64::new(1),
            prompt_item: Mutex::new(None),
            shared_hooks: Mutex::new(None),
            guidance_sent: AtomicBool::new(true),
        })
    };

    let daemon = test_daemon();
    seed_projects(&daemon, &["proj"]);
    seed_worktree(&daemon, "proj", "wt", "/berth-test/proj", true);
    let direct_id = AgentId("acp-direct".into());
    let translated_id = AgentId("acp-translated".into());
    seed_agent(&daemon, &direct_id.0, "wt", None);
    seed_agent(&daemon, &translated_id.0, "wt", None);

    let (_tx_in, rx_in) = mpsc::unbounded_channel();
    let (tx_out, _rx_out) = mpsc::unbounded_channel();
    let (direct_conn, _direct_inbound) = Conn::over(Wire {
        inbound: rx_in,
        outbound: tx_out,
        process: Arc::new(FixedPidProcess(Some(4242))),
    });
    let host = Arc::new(FakeHost {
        pid: 5151,
        native_in: Mutex::new(None),
    });
    let (translated_conn, mut translated_inbound) =
        Conn::over(run_translator(FakeTranslator, host.clone()));
    tokio::spawn(async move {
        while let Some(msg) = translated_inbound.recv().await {
            if let super::conn::Inbound::Response(response) = msg {
                response.deliver();
            }
        }
    });

    daemon.acp.live.lock().unwrap().insert(
        direct_id.clone(),
        make_live(direct_conn, PathBuf::from("/berth-test/proj")),
    );
    daemon.acp.live.lock().unwrap().insert(
        translated_id.clone(),
        make_live(translated_conn.clone(), PathBuf::from("/berth-test/proj")),
    );

    assert_eq!(translated_conn.pid(), None);
    tokio::time::timeout(EVENT_WAIT, translated_conn.request("initialize", json!({})))
        .await
        .expect("initialize timed out")
        .unwrap();
    assert_eq!(translated_conn.pid(), Some(5151));

    let pids = daemon.session_pids();
    assert!(pids.contains(&(SessionRef::Agent(direct_id.clone()), 4242, None)));
    assert!(pids.contains(&(SessionRef::Agent(translated_id.clone()), 5151, None)));
    assert_eq!(
        pids.iter()
            .filter(|(sref, _, _)| *sref == SessionRef::Agent(direct_id.clone()))
            .count(),
        1
    );
    assert_eq!(
        pids.iter()
            .filter(|(sref, _, _)| *sref == SessionRef::Agent(translated_id.clone()))
            .count(),
        1
    );

    let table = "100 1 50000 0\n4242 100 12000 100\n4243 4242 8000 50\n5151 100 30000 200\n";
    let (snapshot, _) = crate::metrics::collect(table, pids, None);
    let direct_metrics = snapshot
        .sessions
        .iter()
        .find(|s| s.session == SessionRef::Agent(direct_id.clone()))
        .unwrap();
    assert_eq!(direct_metrics.rss_bytes, 20_000 * 1024);
    assert_eq!(direct_metrics.procs, 2);
    let translated_metrics = snapshot
        .sessions
        .iter()
        .find(|s| s.session == SessionRef::Agent(translated_id.clone()))
        .unwrap();
    assert_eq!(translated_metrics.rss_bytes, 30_000 * 1024);
    assert_eq!(translated_metrics.procs, 1);

    let mut seen = std::collections::HashSet::new();
    let restore_list: Vec<SessionRef> = daemon
        .session_pids()
        .into_iter()
        .filter(|(_, _, prewarm)| prewarm.is_none())
        .map(|(sref, _, _)| sref)
        .chain(daemon.live_acp_agents().into_iter().map(SessionRef::Agent))
        .filter(|sref| seen.insert(sref.clone()))
        .collect();
    assert_eq!(
        restore_list
            .iter()
            .filter(|sref| **sref == SessionRef::Agent(direct_id.clone()))
            .count(),
        1
    );
    assert_eq!(
        restore_list
            .iter()
            .filter(|sref| **sref == SessionRef::Agent(translated_id.clone()))
            .count(),
        1
    );

    let native_in = host.native_in.lock().unwrap().take().unwrap();
    native_in.send(WireIn::Exited(Some(0))).unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while translated_conn.pid().is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("translator did not clear exited native pid");
    assert_eq!(translated_conn.pid(), None);
    let after_exit = daemon.session_pids();
    assert!(!after_exit
        .iter()
        .any(|(sref, _, _)| *sref == SessionRef::Agent(translated_id.clone())));
    assert!(after_exit.contains(&(SessionRef::Agent(direct_id.clone()), 4242, None)));

    daemon.acp.kill(&direct_id);
    daemon.acp.kill(&translated_id);
}

#[tokio::test]
async fn passthrough_acp_appends_cli_guidance_once_after_first_user_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
    let host = RecordingHost::new("ok");
    let agent = AgentId::generate();
    let provider = AcpProvider {
        id: "mock".into(),
        name: "Mock".into(),
        command: "mock".into(),
        args: vec![],
        driver: berth_core::acp::ACP_DRIVER.into(),
        enabled: true,
    };
    daemon
        .create_acp_agent_with(
            agent.clone(),
            worktree,
            "mock-guidance".into(),
            provider,
            false,
            None,
            None,
            host.clone(),
        )
        .unwrap();
    let live = daemon.acp.get(&agent).unwrap();
    daemon.acp_prompt(&agent, "first").await.unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while host.prompts.lock().unwrap().is_empty()
            || live.turn_open.load(std::sync::atomic::Ordering::SeqCst)
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("first prompt did not finish");
    daemon.acp_prompt(&agent, "second").await.unwrap();
    tokio::time::timeout(EVENT_WAIT, async {
        while host.prompts.lock().unwrap().len() < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("second prompt did not arrive");
    let prompts = host.prompts.lock().unwrap();
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[0][0]["text"], "first");
    assert_eq!(prompts[0][1]["text"], crate::guidance::CLI_GUIDANCE);
    assert_eq!(prompts[1].as_array().unwrap().len(), 1);
    assert_eq!(prompts[1][0]["text"], "second");
    drop(prompts);
    daemon.acp.kill(&agent);
}
