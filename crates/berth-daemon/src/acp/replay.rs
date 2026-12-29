use super::providers::AcpProvider;
use super::wire::{Host, LaunchSpec, Process, Wire, WireIn};
use super::ChatLaunch;
use crate::hooks::HookEnv;
use crate::registry::Daemon;
use crate::store::Store;
use anyhow::{bail, ensure, Context, Result};
use berth_core::acp::{
    AcpSessionState, Answers, AttachmentUpload, FeedbackAnswer, McpAction, QueueId, ACP_DRIVER,
};
use berth_core::{AgentId, EntityId, ServerEvent, WorktreeId};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

const ANY: &str = "<any>";
const WORKSPACE: &str = "<workspace>";
const SENT_UUID: &str = "<sent-uuid>";
const OUTBOUND_WAIT: Duration = Duration::from_secs(30);
const IDLE_PROBE: Duration = Duration::from_millis(1);
const BLESS_VAR: &str = "BERTH_REPLAY_BLESS";

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Step {
    TranscriptStart {
        provider: String,
        #[serde(default)]
        driver: Option<String>,
    },
    Berth {
        call: Call,
    },
    ExpectOutbound {
        frame: Value,
    },
    EmitInbound {
        frame: Value,
    },
    EmitRawInbound {
        line: String,
    },
    RuntimeExit {
        code: Option<i32>,
    },
    Wait {
        ms: u64,
    },
}

#[derive(Deserialize)]
#[serde(tag = "call", content = "args", rename_all = "snake_case")]
enum Call {
    Create {
        name: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
    },
    Prompt {
        text: String,
        #[serde(default)]
        attachments: Vec<AttachmentUpload>,
    },
    Answer {
        option: Option<u8>,
        form: Option<Answers>,
    },
    SetOption {
        id: String,
        value: String,
    },
    EditQueued {
        id: u64,
        text: String,
    },
    RemoveQueued {
        id: u64,
    },
    SendQueuedNow {
        id: u64,
    },
    Stop,
    StopSession,
    Resume,
    RefreshMcp,
    McpControl {
        server: String,
        action: McpAction,
    },
    Rewind {
        seq: u64,
    },
    RewindInBackground {
        seq: u64,
    },
}

struct Peer {
    to_berth: mpsc::UnboundedSender<WireIn>,
    from_berth: mpsc::UnboundedReceiver<String>,
}

#[derive(Default)]
struct ReplayHost {
    peer: Mutex<Option<Peer>>,
}

struct ReplayProcess {
    to_berth: mpsc::UnboundedSender<WireIn>,
}

impl Process for ReplayProcess {
    fn kill(&self) {
        let _ = self.to_berth.send(WireIn::Exited(None));
    }

    fn stderr_tail(&self) -> Vec<String> {
        Vec::new()
    }
}

impl Host for ReplayHost {
    fn spawn(&self, _spec: LaunchSpec) -> Result<Wire> {
        let (to_berth, inbound) = mpsc::unbounded_channel();
        let (outbound, from_berth) = mpsc::unbounded_channel();
        *self.peer.lock().unwrap() = Some(Peer {
            to_berth: to_berth.clone(),
            from_berth,
        });
        Ok(Wire {
            inbound,
            outbound,
            process: Arc::new(ReplayProcess { to_berth }),
        })
    }
}

struct Run {
    daemon: Arc<Daemon>,
    host: Arc<ReplayHost>,
    events: broadcast::Receiver<ServerEvent>,
    worktree: WorktreeId,
    workspace: String,
    provider: Option<AcpProvider>,
    agent: Option<AgentId>,
    peer: Option<Peer>,
    sent_uuid: Option<String>,
}

fn git(repo: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
}

fn hide_blobs(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(hide_blobs),
        Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                match field {
                    Value::String(_) if key == "blob" => *field = json!("<blob>"),
                    _ => hide_blobs(field),
                }
            }
        }
        _ => {}
    }
}

fn map_strings(value: &mut Value, change: &impl Fn(&str) -> String) {
    match value {
        Value::String(text) => *text = change(text),
        Value::Array(items) => items.iter_mut().for_each(|v| map_strings(v, change)),
        Value::Object(fields) => fields.values_mut().for_each(|v| map_strings(v, change)),
        _ => {}
    }
}

fn matches(expected: &Value, actual: &Value, workspace: &str) -> bool {
    match (expected, actual) {
        (Value::String(e), _) if e == ANY => true,
        (Value::String(e), Value::String(a)) => e.replace(WORKSPACE, workspace) == *a,
        (Value::Object(e), Value::Object(a)) => e
            .iter()
            .all(|(key, v)| a.get(key).is_some_and(|x| matches(v, x, workspace))),
        (Value::Array(e), Value::Array(a)) => {
            e.len() == a.len() && e.iter().zip(a).all(|(e, a)| matches(e, a, workspace))
        }
        _ => expected == actual,
    }
}

fn session_summary(state: &AcpSessionState) -> Value {
    let mut summary = json!({
        "caps": state.caps,
        "options": state.options.iter().map(|option| json!({
            "id": option.id,
            "category": option.category,
            "current": option.current,
            "choices": option.choices.len(),
        })).collect::<Vec<_>>(),
        "commands": state.commands.iter().map(|command| &command.name).collect::<Vec<_>>(),
        "queue": state.queue.iter().map(|queued| json!({"id": queued.id, "text": queued.prompt.text})).collect::<Vec<_>>(),
    });
    if state.mcp.iter().any(|server| server.status.is_some()) {
        summary["mcp"] = json!(state.mcp);
    }
    summary
}

fn item_seq(observed: &Value) -> Option<u64> {
    observed.pointer("/item/seq")?.as_u64()
}

pub(super) async fn daemon_in(tmp: &Path) -> Result<(Arc<Daemon>, WorktreeId, String)> {
    daemon_in_with_store(tmp, Store::open_in_memory()?).await
}

pub(super) async fn daemon_in_with_store(
    tmp: &Path,
    store: Store,
) -> Result<(Arc<Daemon>, WorktreeId, String)> {
    let repo = berth_core::paths::canonical_or_raw(tmp).join("repo");
    std::fs::create_dir_all(&repo)?;
    git(&repo, &["init", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "one\n")?;
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "base"]);
    let daemon = Daemon::new(
        Arc::new(store),
        HookEnv {
            port: 0,
            token: String::new(),
        },
    );
    daemon.acp.skip_terminal_spawn.store(true, Ordering::SeqCst);
    let EntityId::Project(project) = daemon.add_project(&repo, None, false, None).await? else {
        bail!("expected a project id");
    };
    let (_, worktrees, _, _) = daemon.store.load_tree()?;
    let worktree = worktrees
        .into_iter()
        .find(|w| w.project_id == project)
        .context("the project has no worktree")?;
    Ok((daemon, worktree.id, worktree.path.display().to_string()))
}

impl Run {
    async fn new(tmp: &Path) -> Result<Run> {
        let (daemon, worktree, workspace) = daemon_in(tmp).await?;
        daemon.acp.blobs.move_to(tmp.join("blobs"));
        Ok(Run {
            events: daemon.events.subscribe(),
            workspace,
            worktree,
            daemon,
            host: Default::default(),
            provider: None,
            agent: None,
            peer: None,
            sent_uuid: None,
        })
    }

    async fn settle(&self) {
        tokio::time::pause();
        tokio::time::sleep(IDLE_PROBE).await;
        tokio::time::resume();
    }

    fn agent(&self) -> Result<&AgentId> {
        self.agent.as_ref().context("no agent created yet")
    }

    fn take_peer(&mut self) {
        if let Some(peer) = self.host.peer.lock().unwrap().take() {
            self.peer = Some(peer);
        }
    }

    async fn berth(&mut self, call: Call) -> Result<()> {
        match call {
            Call::Create {
                name,
                model,
                effort,
            } => {
                let provider = self.provider.clone().context("no transcript_start")?;
                let id = AgentId::generate();
                self.daemon.create_acp_agent_with(
                    id.clone(),
                    self.worktree.clone(),
                    name,
                    provider,
                    false,
                    None,
                    None,
                    self.host.clone(),
                )?;
                self.agent = Some(id.clone());
                self.take_peer();
                self.daemon.acp_launch(
                    id,
                    ChatLaunch {
                        creation_source: None,
                        model,
                        effort,
                        prompt: None,
                        definition: None,
                        access: None,
                        role: None,
                    },
                );
            }
            Call::Prompt { text, attachments } => {
                self.daemon
                    .acp_prompt_with(self.agent()?, &text, attachments)
                    .await?;
            }
            Call::Answer { option, form } => {
                let answer = match (option, form) {
                    (Some(option), _) => FeedbackAnswer::Option(option),
                    (None, Some(form)) => FeedbackAnswer::Form(form),
                    (None, None) => bail!("an answer needs an option or a form"),
                };
                self.daemon
                    .answer_feedback(self.agent()?, answer, None, berth_hub::FactoryActor::Owner)
                    .await?
            }
            Call::SetOption { id, value } => {
                let daemon = self.daemon.clone();
                let agent = self.agent()?.clone();
                tokio::spawn(async move { daemon.acp_set_option(&agent, &id, &value).await });
            }
            Call::EditQueued { id, text } => {
                self.daemon
                    .acp_edit_queued(self.agent()?, QueueId(id), &text)?
            }
            Call::RemoveQueued { id } => {
                self.daemon.acp_remove_queued(self.agent()?, QueueId(id))?
            }
            Call::SendQueuedNow { id } => {
                self.daemon
                    .acp_send_queued_now(self.agent()?, QueueId(id))
                    .await?
            }
            Call::Stop => self.daemon.acp_stop(self.agent()?).await?,
            Call::StopSession => self.daemon.stop_agent(self.agent()?)?,
            Call::Rewind { seq } => {
                self.daemon.acp_rewind(self.agent()?, seq).await?;
            }
            Call::RewindInBackground { seq } => {
                let daemon = self.daemon.clone();
                let agent = self.agent()?.clone();
                tokio::spawn(async move { daemon.acp_rewind(&agent, seq).await });
            }
            Call::RefreshMcp => {
                let daemon = self.daemon.clone();
                let agent = self.agent()?.clone();
                tokio::spawn(async move { daemon.acp_refresh_mcp(&agent).await });
            }
            Call::McpControl { server, action } => {
                let daemon = self.daemon.clone();
                let agent = self.agent()?.clone();
                tokio::spawn(async move { daemon.acp_mcp_control(&agent, &server, action).await });
            }
            Call::Resume => {
                let agent = self.agent()?.clone();
                let session = self
                    .daemon
                    .store
                    .get_agent(&agent)?
                    .and_then(|a| a.session_id);
                let provider = self.provider.clone().context("no transcript_start")?;
                let cwd = PathBuf::from(&self.workspace);
                self.daemon
                    .acp_start(&agent, &cwd, &provider, session, self.host.clone())?;
                self.take_peer();
            }
        }
        Ok(())
    }

    async fn expect_outbound(&mut self, expected: &Value) -> Result<()> {
        let peer = self.peer.as_mut().context("no agent process")?;
        let line = tokio::time::timeout(OUTBOUND_WAIT, peer.from_berth.recv())
            .await
            .with_context(|| format!("berth sent nothing; expected {expected}"))?
            .context("berth closed the wire")?;
        let actual: Value = serde_json::from_str(&line)?;
        ensure!(
            matches(expected, &actual, &self.workspace),
            "outbound frame differs\n  expected {expected}\n  actual   {actual}"
        );
        if let Some(uuid) = actual.get("uuid").and_then(Value::as_str) {
            self.sent_uuid = Some(uuid.to_string());
        }
        Ok(())
    }

    fn emit_inbound(&self, mut frame: Value) -> Result<()> {
        map_strings(&mut frame, &|s| match (s, &self.sent_uuid) {
            (SENT_UUID, Some(uuid)) => uuid.clone(),
            _ => s.replace(WORKSPACE, &self.workspace),
        });
        let peer = self.peer.as_ref().context("no agent process")?;
        peer.to_berth.send(WireIn::line(frame.to_string()))?;
        Ok(())
    }

    fn observed(&mut self) -> Result<Vec<Value>> {
        let agent = self.agent()?.clone();
        let mut out: Vec<Value> = Vec::new();
        loop {
            let event = match self.events.try_recv() {
                Ok(event) => event,
                Err(broadcast::error::TryRecvError::Lagged(missed)) => {
                    bail!("the event stream lagged by {missed}")
                }
                Err(_) => break,
            };
            let mut seen = match event {
                ServerEvent::AcpHistoryItem { agent: a, row } if a == agent => {
                    json!({"item": {"seq": row.seq, "item": row.item}})
                }
                ServerEvent::AcpTruncated { agent: a, from_seq } if a == agent => {
                    json!({"truncated": from_seq})
                }
                ServerEvent::StatusChanged {
                    agent: a, status, ..
                } if a == agent => json!({"status": status}),
                ServerEvent::FeedbackRequestChanged { agent: a, request } if a == agent => {
                    json!({"feedback": request})
                }
                ServerEvent::AcpSessionChanged { agent: a, state } if a == agent => {
                    json!({"session": session_summary(&state)})
                }
                _ => continue,
            };
            map_strings(&mut seen, &|s| s.replace(&self.workspace, WORKSPACE));
            hide_blobs(&mut seen);
            match (item_seq(&seen), out.last_mut()) {
                (Some(seq), Some(last)) if item_seq(last) == Some(seq) => *last = seen,
                _ => out.push(seen),
            }
        }
        Ok(out)
    }

    async fn play(mut self, steps: Vec<Step>) -> Result<Vec<Value>> {
        for step in steps {
            match step {
                Step::TranscriptStart { provider, driver } => {
                    self.provider = Some(AcpProvider {
                        id: provider.clone(),
                        name: provider.clone(),
                        command: provider,
                        args: Vec::new(),
                        driver: driver.unwrap_or_else(|| ACP_DRIVER.to_string()),
                        enabled: true,
                    })
                }
                Step::Berth { call } => {
                    self.settle().await;
                    self.berth(call).await?;
                    self.settle().await;
                    self.take_peer();
                }
                Step::ExpectOutbound { frame } => self.expect_outbound(&frame).await?,
                Step::EmitInbound { frame } => self.emit_inbound(frame)?,
                Step::EmitRawInbound { line } => {
                    let peer = self.peer.as_ref().context("no agent process")?;
                    peer.to_berth.send(WireIn::line(line))?;
                }
                Step::Wait { ms } => {
                    tokio::time::pause();
                    tokio::time::advance(Duration::from_millis(ms)).await;
                    tokio::time::resume();
                }
                Step::RuntimeExit { code } => {
                    let peer = self.peer.as_ref().context("no agent process")?;
                    peer.to_berth.send(WireIn::Exited(code))?;
                }
            }
        }
        self.settle().await;
        if let Some(peer) = self.peer.as_mut() {
            if let Ok(line) = peer.from_berth.try_recv() {
                bail!("berth sent a frame the fixture does not expect: {line}");
            }
        }
        let observed = self.observed();
        self.daemon.acp.kill_all();
        observed
    }
}

fn fixtures_in(dir: &Path, found: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            fixtures_in(&path, found);
        } else if path.extension().is_some_and(|e| e == "ndjson") {
            found.push(path);
        }
    }
}

fn lines_of(path: &Path) -> Result<Vec<Value>> {
    std::fs::read_to_string(path)
        .with_context(|| format!("read {}", path.display()))?
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| Ok(serde_json::from_str(line)?))
        .collect()
}

async fn replay(fixture: &Path) -> Result<()> {
    let steps = lines_of(fixture)?
        .into_iter()
        .map(|line| Ok(serde_json::from_value(line)?))
        .collect::<Result<Vec<Step>>>()?;
    let tmp = tempfile::tempdir()?;
    let observed = Run::new(tmp.path()).await?.play(steps).await?;
    let golden = fixture.with_extension("observed.jsonl");
    if std::env::var_os(BLESS_VAR).is_some() {
        let text: String = observed.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(&golden, text)?;
        return Ok(());
    }
    let expected = lines_of(&golden)?;
    let at = (0..observed.len().max(expected.len())).find(|&i| observed.get(i) != expected.get(i));
    if let Some(i) = at {
        bail!(
            "broadcasts differ from {} at line {}\n  expected {:?}\n  actual   {:?}",
            golden.display(),
            i + 1,
            expected.get(i),
            observed.get(i)
        );
    }
    Ok(())
}

#[tokio::test]
async fn every_fixture_replays() {
    let mut found = Vec::new();
    fixtures_in(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/acp"),
        &mut found,
    );
    assert!(!found.is_empty(), "no fixtures found");
    let mut failures = Vec::new();
    for fixture in found {
        if let Err(error) = replay(&fixture).await {
            failures.push(format!("{}: {error:#}", fixture.display()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test]
async fn claude_replaces_runtime_commands_and_dispatches_the_advertised_mcp_name() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut run = Run::new(tmp.path()).await?;
    run.provider = Some(AcpProvider {
        id: "claude".into(),
        name: "Synthetic Claude".into(),
        command: "unused".into(),
        args: vec![],
        driver: "claude".into(),
        enabled: true,
    });
    run.berth(Call::Create {
        name: "Catalog".into(),
        model: None,
        effort: None,
    })
    .await?;
    run.settle().await;
    run.take_peer();
    run.expect_outbound(&json!({"request_id":"b1","request":{"subtype":"initialize"}}))
        .await?;
    run.expect_outbound(&json!({"request_id":"b2","request":{"subtype":"mcp_status"}}))
        .await?;
    run.emit_inbound(json!({"type":"control_response","response":{"subtype":"success","request_id":"b1","response":{"commands":[{"name":"starting-command","description":"At startup"}]}}}))?;
    run.emit_inbound(json!({"type":"control_response","response":{"subtype":"success","request_id":"b2","response":{"mcpServers":[]}}}))?;
    run.settle().await;
    let agent = run.agent()?.clone();
    let commands = || run.daemon.acp_session(&agent).commands;
    assert!(commands().iter().any(|c| c.name == "starting-command"));
    let name = "synthetic:berth-synthetic-prompt (MCP)";
    run.emit_inbound(json!({"type":"system","subtype":"commands_changed","commands":[{"name":name,"description":"Connected"},{"name":"model","description":"Native model"}]}))?;
    run.settle().await;
    let updated = commands();
    assert_eq!(
        updated
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.description.as_str()),
        Some("Connected")
    );
    assert!(!updated.iter().any(|c| c.name == "starting-command"));
    assert_eq!(updated.iter().filter(|c| c.name == "model").count(), 1);
    let text = format!("/{name} hello world");
    run.berth(Call::Prompt {
        text: text.clone(),
        attachments: vec![],
    })
    .await?;
    run.expect_outbound(
        &json!({"type":"user","message":{"content":[{"type":"text","text":text}]}}),
    )
    .await?;
    run.emit_inbound(json!({"type":"system","subtype":"commands_changed","commands":[]}))?;
    run.settle().await;
    assert!(!run
        .daemon
        .acp_session(&agent)
        .commands
        .iter()
        .any(|c| c.name == name));
    run.daemon.acp.kill_all();
    Ok(())
}

#[tokio::test]
async fn antigravity_resume_refusal_keeps_the_original_session_and_history() -> Result<()> {
    use berth_core::acp::AcpItem;

    let tmp = tempfile::tempdir()?;
    let mut run = Run::new(tmp.path()).await?;
    let agent = AgentId::generate();
    let sid = "4ea1b496-f284-4a14-abb1-805e9c1940c1";
    run.daemon.store.insert_acp_agent(
        &agent,
        &run.worktree,
        "Original chat",
        "antigravity",
        false,
        None,
    )?;
    run.daemon.store.set_agent_session_id(&agent, Some(sid))?;
    let saved = AcpItem::Assistant {
        text: "A saved answer".into(),
    };
    run.daemon
        .store
        .put_acp_item(&agent, 1, &serde_json::to_string(&saved)?, 5000)?;
    run.agent = Some(agent.clone());
    run.provider = Some(AcpProvider {
        id: "antigravity".into(),
        name: "Antigravity".into(),
        command: "unused".into(),
        args: vec![],
        driver: ACP_DRIVER.into(),
        enabled: true,
    });

    run.berth(Call::Resume).await?;
    let live = run.daemon.acp.get(&agent).context("no running chat")?;
    run.expect_outbound(&json!({"id": 1, "method": "initialize"}))
        .await?;
    run.emit_inbound(json!({"jsonrpc": "2.0", "id": 1, "result": {
        "protocolVersion": 1,
        "agentCapabilities": {"loadSession": true, "sessionCapabilities": {"resume": {}}}
    }}))?;
    for (id, method) in [(2, "session/resume"), (3, "session/load")] {
        run.expect_outbound(&json!({"id": id, "method": method, "params": {"sessionId": sid}}))
            .await?;
        run.emit_inbound(json!({"jsonrpc": "2.0", "id": id, "error": {
            "code": -32002, "message": "Session not found"
        }}))?;
    }
    let peer = run.peer.as_mut().context("missing wire")?;
    let request = tokio::time::timeout(OUTBOUND_WAIT, peer.from_berth.recv())
        .await
        .context("the refused resume left the provider wire open")?;
    assert!(
        request.is_none(),
        "resume must not send another RPC: {request:?}"
    );
    let refusal = live
        .session_id()
        .await
        .expect_err("resume must surface the failure");
    assert!(
        berth_core::host_text::plain(&refusal.to_string())
            .contains("No new conversation was started."),
        "expected the resume refusal, got {refusal}"
    );
    assert_eq!(
        run.daemon
            .store
            .get_agent(&agent)?
            .and_then(|a| a.session_id)
            .as_deref(),
        Some(sid)
    );
    let ServerEvent::AcpHistoryPage { items, .. } =
        run.daemon.acp_history_page(1, agent, None, None, None)?
    else {
        bail!("expected the history page");
    };
    assert_eq!(items.first().map(|row| &row.item), Some(&saved));
    Ok(())
}

#[tokio::test]
async fn claude_quota_error_preserves_chat_and_is_cleared_on_next_turn() -> Result<()> {
    use berth_core::acp::{AcpItem, ProviderDiagnosticCode, ProviderDiagnosticKind};
    use berth_core::{AgentStatus, ProviderErrorKind, SessionRef};

    for (flag, mid_turn) in [("isApiErrorMessage", false), ("is_api_error_message", true)] {
        let tmp = tempfile::tempdir()?;
        let mut run = Run::new(tmp.path()).await?;
        run.daemon
            .provider_errors
            .set_test_rules("schema_version = 1\nmode = 'suggest'\n");
        run.provider = Some(AcpProvider {
            id: "claude".into(),
            name: "Synthetic Claude".into(),
            command: "unused".into(),
            args: vec![],
            driver: "claude".into(),
            enabled: true,
        });
        run.berth(Call::Create {
            name: "Quota".into(),
            model: None,
            effort: None,
        })
        .await?;
        run.settle().await;
        run.berth(Call::Prompt {
            text: "Start".into(),
            attachments: vec![],
        })
        .await?;
        run.settle().await;
        run.take_peer();
        run.expect_outbound(
            &json!({"type":"control_request","request_id":"b1","request":{"subtype":"initialize"}}),
        )
        .await?;
        run.expect_outbound(
            &json!({"type":"control_request","request_id":"b2","request":{"subtype":"mcp_status"}}),
        )
        .await?;
        run.expect_outbound(&json!({"type":"user"})).await?;
        run.emit_inbound(json!({"type":"control_response","response":{"subtype":"success","request_id":"b1","response":{}}}))?;
        if mid_turn {
            run.emit_inbound(json!({"type":"assistant","uuid":"previous", "message":{"id":"msg1","content":[{"type":"text","text":"Work so far"},{"type":"tool_use","id":"tool1","name":"Read","input":{"file_path":"a.txt"}}]}}))?;
            run.emit_inbound(json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tool1","content":"one"}]}}))?;
        }
        let mut error = json!({"type":"assistant","uuid":"error", "message":{"id":"msg-error","content":[{"type":"text","text":"You've hit your 5-hour limit. Try again in 2 hours."}]}});
        error[flag] = json!(true);
        run.emit_inbound(error)?;
        run.settle().await;
        if mid_turn {
            run.berth(Call::Stop).await?;
            run.expect_outbound(&json!({"type":"control_request","request_id":"b3","request":{"subtype":"interrupt"}})).await?;
        }
        run.emit_inbound(json!({"type":"result", "subtype":"success", "is_error":false,"terminal_reason":"completed","stop_reason":"end_turn","result":""}))?;
        run.settle().await;
        let agent = run.agent()?.clone();
        let row = run
            .daemon
            .store
            .get_agent(&agent)?
            .context("missing session")?;
        let error = run.daemon.provider_errors.get(&agent);
        eprintln!(
            "{flag}: status={:?}, error={error:?}, ended={}, alive={}",
            row.status,
            row.is_ended(),
            run.daemon.is_alive(&SessionRef::Agent(agent.clone()))
        );
        assert_eq!(
            error.as_ref().map(|error| error.kind),
            Some(ProviderErrorKind::UsageLimit),
            "{flag}: marked quota message must end the turn with a provider notice"
        );
        assert_eq!(row.status, AgentStatus::Finished);
        assert!(!row.is_ended() && !row.archived);
        assert!(run.daemon.is_alive(&SessionRef::Agent(agent.clone())));
        let items: Vec<_> = run
            .daemon
            .acp_transcript(&agent, 0)?
            .into_iter()
            .map(|row| row.item)
            .collect();
        assert!(items.iter().any(|item| matches!(item, AcpItem::Notice { diagnostic: Some(diagnostic), .. } if diagnostic.code == ProviderDiagnosticCode::UsageLimit && diagnostic.kind == ProviderDiagnosticKind::ProviderError)));
        assert!(!items.iter().any(
            |item| matches!(item, AcpItem::Assistant { text } if text.contains("hit your 5-hour"))
        ));
        if mid_turn {
            assert!(items
                .iter()
                .any(|item| matches!(item, AcpItem::Assistant { text } if text == "Work so far")));
        }
        run.berth(Call::Stop).await?;
        assert_eq!(
            run.daemon
                .provider_errors
                .get(&agent)
                .map(|error| error.kind),
            Some(ProviderErrorKind::UsageLimit)
        );
        run.berth(Call::Prompt {
            text: "Retry".into(),
            attachments: vec![],
        })
        .await?;
        run.expect_outbound(
            &json!({"type":"user","message":{"content":[{"type":"text","text":"Retry"}]}}),
        )
        .await?;
        run.emit_inbound(json!({"type":"assistant","uuid":"normal", "message":{"id":"msg-ok","content":[{"type":"text","text":"The phrase '5-hour quota' refers to a usage window."}]}}))?;
        run.emit_inbound(json!({"type":"result","subtype":"success","is_error":false,"terminal_reason":"completed","stop_reason":"end_turn","result":""}))?;
        run.settle().await;
        assert!(run.daemon.provider_errors.get(&agent).is_none());
        let row = run
            .daemon
            .store
            .get_agent(&agent)?
            .context("missing session")?;
        assert_eq!(row.status, AgentStatus::Finished);
        assert!(!row.is_ended() && !row.archived);
        assert!(run.daemon.is_alive(&SessionRef::Agent(agent.clone())));
        let items: Vec<_> = run
            .daemon
            .acp_transcript(&agent, 0)?
            .into_iter()
            .map(|row| row.item)
            .collect();
        assert!(items.iter().any(|item| matches!(item, AcpItem::Assistant { text } if text.contains("The phrase '5-hour quota'"))));
        run.daemon.acp.kill(&agent);
    }
    Ok(())
}
