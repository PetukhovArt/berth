use super::conn::RpcError;
use super::shared_hooks::{Fired, SharedHooks};
use super::{map, mcp, AcpLive, Pending, ACP_PROTOCOL_VERSION};
use crate::registry::Daemon;
use crate::status::HookEvent;
use berth_core::acp::{AcpItem, AcpItemAt};
use berth_core::host_text;
use berth_core::protocol::{FeedbackKind, FeedbackRequest};
use berth_core::{AgentId, AgentStatus};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

const AUTH_REQUIRED_CODE: i64 = -32000;
const STDERR_LINES_IN_NOTICE: usize = 8;

#[derive(Debug, Clone, Default)]
pub(super) struct Capabilities {
    pub(super) resume: bool,
    pub(super) load: bool,
    mcp_http: bool,
    pub(super) mcp_status: bool,
    auth_methods: Vec<(String, String)>,
}

impl Capabilities {
    fn from_initialize(result: &Value) -> Self {
        let caps = result.get("agentCapabilities");
        let resume = caps
            .and_then(|c| c.get("sessionCapabilities"))
            .and_then(|s| s.get("resume"))
            .is_some_and(|r| !r.is_null() && r != &Value::Bool(false));
        let load = caps
            .and_then(|c| c.get("loadSession"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mcp_http = caps
            .and_then(|c| c.get("mcpCapabilities"))
            .and_then(|m| m.get("http"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mcp_status = caps
            .and_then(|c| c.pointer("/_meta/berth/mcp"))
            .is_some_and(|mode| mode != "none");
        let auth_methods = result
            .get("authMethods")
            .and_then(Value::as_array)
            .map(|methods| {
                methods
                    .iter()
                    .filter_map(|m| {
                        let id = m.get("id").and_then(Value::as_str)?;
                        let name = m.get("name").and_then(Value::as_str).unwrap_or(id);
                        Some((id.to_string(), name.to_string()))
                    })
                    .take(crate::feedback::MAX_OPTIONS)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            resume,
            load,
            mcp_http,
            mcp_status,
            auth_methods,
        }
    }
}

pub(super) enum Opened {
    Session(String),
    NeedsSignIn,
}

impl Daemon {
    pub(super) async fn acp_handshake(
        self: Arc<Self>,
        agent_id: AgentId,
        live: Arc<AcpLive>,
        cwd: PathBuf,
        previous_session: Option<String>,
    ) {
        let initialized = live
            .conn
            .request(
                "initialize",
                json!({
                    "protocolVersion": ACP_PROTOCOL_VERSION,
                    "clientCapabilities": {
                        "fs": {"readTextFile": false, "writeTextFile": false},
                        "terminal": false,
                        "elicitation": {"form": {}}
                    },
                    "clientInfo": {"name": "berth", "version": env!("CARGO_PKG_VERSION")}
                }),
            )
            .await;
        let opened = match initialized {
            Ok(result) => {
                *live.capabilities.lock().unwrap() = Capabilities::from_initialize(&result);
                live.state.lock().unwrap().caps = map::chat_caps(&result);
                self.acp_open_session(&agent_id, &live, &cwd, previous_session.as_deref())
                    .await
            }
            Err(error) => Err(error),
        };
        self.acp_settle_session(agent_id, live, cwd, previous_session, opened)
            .await;
    }

    async fn acp_settle_session(
        self: &Arc<Self>,
        agent_id: AgentId,
        live: Arc<AcpLive>,
        cwd: PathBuf,
        previous_session: Option<String>,
        opened: Result<Opened, RpcError>,
    ) {
        match opened {
            Ok(Opened::Session(sid)) => {
                if live.feedback_queue.lock().unwrap().is_empty() {
                    self.clear_feedback(&agent_id);
                }
                self.acp_apply_remembered(&agent_id, &live, &sid).await;
                self.acp_restore_context(&agent_id, &live, &sid);
                if let Err(error) = self.acp_load_native_skills(&live).await {
                    tracing::warn!(agent = %agent_id, %error, "could not load native skills");
                }
                self.acp_refresh_catalog(&agent_id, &live);
                self.apply_hook_event(
                    &agent_id,
                    HookEvent::SessionStart {
                        source: Some("acp".into()),
                    },
                    Some(sid.clone()),
                );
                live.fire_shared_hooks(Fired::session_start(&sid));
                live.ready.send_replace(Some(Ok(sid)));
                self.acp_refresh_mcp_later(&agent_id, &live);
            }
            Ok(Opened::NeedsSignIn) => {
                self.acp_ask_sign_in(&agent_id, &live, cwd, previous_session)
            }
            Err(error) => {
                let mut message = format!("{} did not start: {error}", live.provider_name);
                let tail = live.conn.stderr_tail();
                tracing::warn!(agent = %agent_id, stderr = ?tail, "{message}");
                let shown = &tail[tail.len().saturating_sub(STDERR_LINES_IN_NOTICE)..];
                if !shown.is_empty() {
                    message.push_str("\n\n");
                    message.push_str(&shown.join("\n"));
                }
                self.acp_push(
                    &agent_id,
                    &live,
                    AcpItem::Notice {
                        diagnostic: None,
                        text: message.clone(),
                    },
                );
                live.ready.send_replace(Some(Err(message)));
                live.conn.kill();
            }
        }
    }

    fn acp_take_options(&self, live: &AcpLive, opened: &Value, sid: &str) {
        if let Some(options) = map::config_options(opened) {
            let mut state = live.state.lock().unwrap();
            state.options = options;
            live.context_observation.lock().unwrap().options_session = Some(sid.to_owned());
        }
    }

    pub(super) async fn acp_open_session(
        &self,
        agent_id: &AgentId,
        live: &AcpLive,
        cwd: &Path,
        previous_session: Option<&str>,
    ) -> Result<Opened, RpcError> {
        let caps = live.capabilities.lock().unwrap().clone();
        let setup = self.acp_shared_setup(agent_id, caps.mcp_http);
        *live.shared_hooks.lock().unwrap() =
            SharedHooks::start(agent_id.clone(), cwd.to_path_buf(), setup.hooks);
        let servers = setup.servers;
        if !caps.mcp_status {
            let mut list = mcp::configured(&servers);
            if !self.acp.skip_terminal_spawn.load(Ordering::SeqCst) {
                let kind = berth_core::AgentKind::of_provider(&live.provider_id);
                let paths = crate::agent::of(kind).catalog.mcp_config_home_paths;
                let discovered =
                    if let Some(dir) = berth_core::cli_profiles::home(&live.provider_id) {
                        let relative: Vec<&str> = paths
                            .iter()
                            .map(|path| {
                                path.strip_prefix(".gemini/")
                                    .or_else(|| path.strip_prefix(".grok/"))
                                    .unwrap_or(path)
                            })
                            .collect();
                        mcp::configured_from_dir(&dir, &relative)
                    } else if !berth_core::AgentKind::is_named_profile(&live.provider_id) {
                        mcp::configured_from_home(paths)
                    } else {
                        Vec::new()
                    };
                for server in discovered {
                    if !list.iter().any(|existing| existing.name == server.name) {
                        list.push(server);
                    }
                }
            }
            live.state.lock().unwrap().mcp = list;
        }
        let params = |sid: &str| json!({"sessionId": sid, "cwd": cwd, "mcpServers": servers});
        if let Some(old) = previous_session {
            if caps.resume {
                match live.conn.request("session/resume", params(old)).await {
                    Ok(opened) => {
                        self.acp_take_options(live, &opened, old);
                        return Ok(Opened::Session(old.to_string()));
                    }
                    Err(e) if needs_sign_in(&e, &caps) => return Ok(Opened::NeedsSignIn),
                    Err(RpcError::Closed) => return Err(RpcError::Closed),
                    Err(e) => {
                        tracing::debug!(agent = %agent_id, error = %e, "session/resume failed")
                    }
                }
            }
            if caps.load {
                live.replay_until.store(u64::MAX, Ordering::SeqCst);
                let loaded = live.conn.request("session/load", params(old)).await;
                live.replay_until
                    .store(live.conn.notifications_seen(), Ordering::SeqCst);
                match loaded {
                    Ok(opened) => {
                        self.acp_take_options(live, &opened, old);
                        return Ok(Opened::Session(old.to_string()));
                    }
                    Err(e) if needs_sign_in(&e, &caps) => return Ok(Opened::NeedsSignIn),
                    Err(RpcError::Closed) => return Err(RpcError::Closed),
                    Err(e) => {
                        tracing::debug!(agent = %agent_id, error = %e, "session/load failed")
                    }
                }
            }
            if berth_core::AgentKind::is_named_profile(&live.provider_id)
                || super::codex_profile::switching(agent_id)
            {
                return Err(RpcError::Remote {
                    code: 0,
                    message:
                        "The agent could not resume this conversation with the selected account."
                            .into(),
                });
            }
            if live.requires_exact_resume {
                return Err(RpcError::Remote {
                    code: 0,
                    message: host_text!(
                        "daemon.acpResumeFailed",
                        "The conversation could not be resumed. No new conversation was started."
                    ),
                });
            }
        }
        let created = match live
            .conn
            .request("session/new", json!({"cwd": cwd, "mcpServers": servers}))
            .await
        {
            Ok(created) => created,
            Err(e) if needs_sign_in(&e, &caps) => return Ok(Opened::NeedsSignIn),
            Err(e) => return Err(e),
        };
        let sid = created
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or(RpcError::Remote {
                code: 0,
                message: "session/new returned no sessionId".into(),
            })?;
        self.acp_take_options(live, &created, &sid);
        *live.new_codex_rollout.lock().unwrap() = created
            .pointer("/_meta/berth/codexRolloutPath")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .map(|path| (sid.clone(), path));
        if previous_session.is_some_and(|old| old != sid) {
            self.acp_push(
                agent_id,
                live,
                AcpItem::Notice {
                    diagnostic: None,
                    text: "The previous conversation could not be resumed; this is a new session."
                        .into(),
                },
            );
        }
        Ok(Opened::Session(sid))
    }

    fn acp_ask_sign_in(
        &self,
        agent_id: &AgentId,
        live: &AcpLive,
        cwd: PathBuf,
        previous_session: Option<String>,
    ) {
        let methods = live.capabilities.lock().unwrap().auth_methods.clone();
        let (method_ids, names): (Vec<String>, Vec<String>) = methods.into_iter().unzip();
        let message = format!("{} needs you to sign in.", live.provider_name);
        live.ready.send_replace(Some(Err(format!(
            "{message} Answer the sign-in card first."
        ))));
        self.acp_push(
            agent_id,
            live,
            AcpItem::Notice {
                diagnostic: None,
                text: message.clone(),
            },
        );
        self.acp_enqueue_feedback(
            agent_id,
            live,
            Pending::SignIn {
                method_ids,
                cwd,
                previous_session,
            },
            FeedbackRequest {
                kind: FeedbackKind::Question,
                title: format!("Sign in to {}", live.provider_name),
                detail: Some(
                    "The agent opens its own sign-in flow, usually in the browser.".into(),
                ),
                options: names,
                always_allow: false,
                form: None,
                request_id: String::new(),
                pending_count: 0,
            },
        );
    }

    pub(super) async fn acp_sign_in(
        self: Arc<Self>,
        agent_id: AgentId,
        live: Arc<AcpLive>,
        method_id: String,
        cwd: PathBuf,
        previous_session: Option<String>,
    ) {
        let opened = match live
            .conn
            .request("authenticate", json!({"methodId": method_id}))
            .await
        {
            Ok(_) => {
                self.acp_open_session(&agent_id, &live, &cwd, previous_session.as_deref())
                    .await
            }
            Err(RpcError::Closed) => Err(RpcError::Closed),
            Err(e) => {
                self.acp_push(
                    &agent_id,
                    &live,
                    AcpItem::Notice {
                        diagnostic: None,
                        text: format!("Sign-in failed: {e}"),
                    },
                );
                Ok(Opened::NeedsSignIn)
            }
        };
        self.acp_settle_session(agent_id, live, cwd, previous_session, opened)
            .await;
    }

    pub(crate) fn reap_idle_acp(&self, timeout: Duration) {
        let now = Instant::now();
        let idle: Vec<AgentId> = self
            .acp
            .live
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, live)| {
                !live.turn_open.load(Ordering::SeqCst)
                    && !live.compacting.load(Ordering::SeqCst)
                    && live.feedback_queue.lock().unwrap().is_empty()
                    && now.duration_since(*live.last_active.lock().unwrap()) >= timeout
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in idle {
            let busy = self
                .store
                .get_agent(&id)
                .ok()
                .flatten()
                .is_none_or(|agent| {
                    matches!(
                        agent.status,
                        AgentStatus::Running | AgentStatus::NeedsFeedback
                    )
                });
            if busy {
                continue;
            }
            tracing::info!(agent = %id, "reaping idle ACP agent");
            self.acp.kill(&id);
        }
    }

    pub(crate) fn live_acp_agents(&self) -> Vec<AgentId> {
        self.acp.live.lock().unwrap().keys().cloned().collect()
    }

    pub(crate) fn restore_acp_agent(self: &Arc<Self>, agent_id: &AgentId) -> anyhow::Result<()> {
        self.acp_ensure(agent_id).map(|_| ())
    }

    pub(crate) fn acp_notice(&self, agent_id: &AgentId, text: String) {
        if let Some(live) = self.acp.get(agent_id) {
            self.acp_push(
                agent_id,
                &live,
                AcpItem::Notice {
                    text,
                    diagnostic: None,
                },
            );
            return;
        }
        let seq = self.store.last_acp_seq(agent_id).unwrap_or(0) + 1;
        self.acp_emit(
            agent_id,
            vec![AcpItemAt {
                seq,
                item: AcpItem::Notice {
                    text,
                    diagnostic: None,
                },
            }],
            None,
        );
    }

    pub(crate) fn acp_note_checkpoint_restored(&self, agent_id: &AgentId, number: u32) {
        if !self.is_acp_agent(agent_id) {
            return;
        }
        self.acp_notice(
            agent_id,
            format!(
                "Files were restored to checkpoint {number}. The agent's conversation was not rewound, so it may still refer to the later changes."
            ),
        );
    }

    pub(crate) fn acp_note_trigger_failed(&self, agent_id: &AgentId, error: &anyhow::Error) {
        self.acp_notice(
            agent_id,
            format!(
                "A prompt trigger fired but its prompt was not sent: {}",
                host_text::plain(&format!("{error:#}"))
            ),
        );
    }
}

fn needs_sign_in(error: &RpcError, caps: &Capabilities) -> bool {
    !caps.auth_methods.is_empty()
        && matches!(error, RpcError::Remote { code, message }
            if *code == AUTH_REQUIRED_CODE || message.to_ascii_lowercase().contains("auth"))
}
