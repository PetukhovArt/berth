//! Agent-CLI hook receiver: a loopback-only HTTP endpoint the shell hook
//! one-liners POST to (`/api/hooks/claude`, `/api/hooks/codex` and
//! `/api/hooks/grok`). Codex and Grok mirror Claude's hook events and payload
//! shape, so one handler serves all three. Fail-soft on both sides — a malformed payload
//! still gets a 200 so a broken hook never faults the user's agent turn.

pub mod claude_mod;
pub mod installer;
pub mod removed_modes;
mod windows_command;

use crate::agent;
use crate::status::HookEvent;
use crate::store::Store;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::Router;
use berth_core::{AgentId, AgentKind};
use serde::Deserialize;
use std::sync::Arc;
use subtle::ConstantTimeEq;
use tokio::sync::mpsc;

/// The auto-title instruction, in the one wording every channel that
/// carries it uses: the UserPromptSubmit context injection (claude/codex)
/// and grok's rules. Repeats on every prompt until a
/// title sticks, so it has to read sanely on a session that already has one.
pub const AUTO_TITLE_INSTRUCTION: &str = "[berth] Before addressing the \
user's request, run this shell command exactly once:\n\n  berth rename \
<title>\n\nReplace <title> with 3-4 Title Case words describing the user's \
request, unquoted (example: berth rename Fix Login Redirect). If it reports \
the session is already titled, accept that and move on. Then continue with \
the request. Don't mention the rename to the user.";

/// The instruction as a UserPromptSubmit hook's stdout. Codex only reads
/// injected context out of this JSON envelope (its hook output schema is
/// strict — bare text is discarded); Claude Code documents the same shape
/// as the equivalent of bare text, so both CLIs share one body.
pub fn auto_title_injection() -> String {
    serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "UserPromptSubmit",
            "additionalContext": AUTO_TITLE_INSTRUCTION,
        }
    })
    .to_string()
}

/// Antigravity's strict protojson injection envelope for `SessionStart` and
/// `PreInvocation` hooks: injects a system message into the conversation.
pub fn inject_steps_envelope(text: &str) -> String {
    serde_json::json!({
        "injectSteps": [{
            "systemMessage": {
                "systemMessage": text,
            }
        }]
    })
    .to_string()
}

/// Diagnostic bodies for the route whose responses a hook discards. Never
/// sent where a body would reach the model's context (see `HookDialect`).
pub const HOOK_OK: &str = r#"{"ok": true}"#;
pub const HOOK_NOT_OK: &str = r#"{"ok": false}"#;

/// What a CLI's hook command does with this server's response body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HookDialect {
    /// Claude, Codex and Gemini: the UserPromptSubmit/SessionStart hook pipes
    /// the body to the CLI's stdout as `hookSpecificOutput.additionalContext`,
    /// so on those events the body must be empty or the instruction.
    Injectable,
    /// Antigravity (`agy`): strict protojson `injectSteps` envelope on
    /// `SessionStart` and `PreInvocation`; empty stdout otherwise.
    InjectSteps,
    /// Grok discards the body of every hook, so the `{"ok": …}`
    /// diagnostics can stay.
    Plain,
}

impl HookDialect {
    fn injects_context(self) -> bool {
        matches!(self, Self::Injectable | Self::InjectSteps)
    }
}

#[derive(Clone)]
pub struct HookEnv {
    pub port: u16,
    pub token: String,
}

pub struct HookServerState {
    token: String,
    tx: mpsc::Sender<HookDelivery>,
    /// Read-only peek at agent rows: drives the auto-title injection
    /// decision without a round-trip through the daemon's drain loop.
    store: Arc<Store>,
}

/// One accepted hook POST, decoded for the daemon's drain loop.
#[derive(Debug)]
pub struct HookDelivery {
    pub agent_id: AgentId,
    pub event: HookEvent,
    pub session_id: Option<String>,
    /// The CLI's working directory as reported in the payload (Claude Code
    /// sends it on every event); drives cwd-based agent re-homing. Absent
    /// when the CLI doesn't report it — re-homing simply never triggers.
    pub cwd: Option<String>,
    /// Where Claude Code keeps this session's conversation on disk. Only
    /// Claude sends it; it locates the subagent meta files the STOP GATE
    /// reads (see `crate::subagents`).
    pub transcript_path: Option<String>,
    pub request: Option<berth_core::FeedbackRequest>,
    pub provider_error: Option<crate::router::DetectedError>,
    pub prompt: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct HookToolCall {
    pub name: Option<String>,
    pub args: Option<serde_json::Value>,
}

/// Permissive payload: every field optional, unknown fields ignored. Hook
/// payload shapes are CLI-version-dependent; drift must degrade to
/// "status stops updating", never to an error.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct HookPayload {
    pub hook_event_name: Option<String>,
    pub session_id: Option<String>,
    #[serde(rename = "conversationId")]
    pub conversation_id: Option<String>,
    #[serde(rename = "rootConversationId")]
    pub root_conversation_id: Option<String>,
    #[serde(alias = "notificationType")]
    pub notification_type: Option<String>,
    pub tool_name: Option<String>,
    #[serde(rename = "toolCall")]
    pub tool_call: Option<HookToolCall>,
    pub agent_id: Option<String>,
    pub subagent_id: Option<String>,
    pub source: Option<String>,
    pub exit_code: Option<i32>,
    pub cwd: Option<String>,
    pub transcript_path: Option<String>,
    #[serde(rename = "transcriptPath")]
    pub transcript_path_camel: Option<String>,
    pub tool_input: Option<serde_json::Value>,
    pub permission_suggestions: Option<serde_json::Value>,
    pub error: Option<serde_json::Value>,
    #[serde(alias = "errorDetails")]
    pub error_details: Option<serde_json::Value>,
    pub prompt: Option<String>,
    #[serde(rename = "lastUserInput")]
    pub last_user_input: Option<String>,
    #[serde(rename = "invocationNum")]
    pub invocation_num: Option<u64>,
}

impl HookPayload {
    fn raw_session_id(&self) -> Option<&str> {
        self.session_id
            .as_deref()
            .or(self.conversation_id.as_deref())
    }

    fn nested_conversation(&self) -> bool {
        matches!(
            (self.root_conversation_id.as_deref(), self.raw_session_id()),
            (Some(root), Some(sid)) if !root.is_empty() && root != sid
        )
    }

    fn session_id(&self) -> Option<String> {
        if self.nested_conversation() {
            self.root_conversation_id.clone()
        } else {
            self.raw_session_id().map(str::to_owned)
        }
    }

    fn transcript_path(&self) -> Option<&str> {
        self.transcript_path
            .as_deref()
            .or(self.transcript_path_camel.as_deref())
    }

    fn prompt(&self) -> Option<String> {
        self.prompt.clone().or_else(|| self.last_user_input.clone())
    }

    fn cwd(&self) -> Option<String> {
        self.cwd.clone()
    }

    fn subagent_id(&self) -> Option<String> {
        self.agent_id
            .clone()
            .or_else(|| self.subagent_id.clone())
            .or_else(|| {
                self.nested_conversation()
                    .then(|| self.raw_session_id().map(str::to_owned))
                    .flatten()
            })
    }

    fn tool_name(&self) -> Option<&str> {
        self.tool_name
            .as_deref()
            .or_else(|| self.tool_call.as_ref().and_then(|c| c.name.as_deref()))
    }

    fn tool_input(&self) -> Option<&serde_json::Value> {
        self.tool_input
            .as_ref()
            .or_else(|| self.tool_call.as_ref().and_then(|c| c.args.as_ref()))
    }
}

#[derive(Debug, Deserialize)]
pub struct HookQuery {
    #[serde(rename = "agentId")]
    pub agent_id: String,
    #[serde(rename = "hookEvent")]
    pub hook_event: String,
}

pub fn parse_event(hook_event: &str, payload: &HookPayload) -> Option<HookEvent> {
    let nested = payload.nested_conversation();
    let tool_name = payload.tool_name().map(str::to_owned);
    let detail = payload.tool_input().and_then(crate::feedback::detail);
    Some(match hook_event {
        "UserPromptSubmit" => {
            if nested || payload.invocation_num.is_some_and(|n| n > 0) {
                return None;
            }
            HookEvent::UserPromptSubmit
        }
        "Stop" | "StopCancelled" | "StopFailure" => {
            if nested {
                HookEvent::SubagentStop {
                    subagent_id: payload.subagent_id(),
                }
            } else {
                HookEvent::Stop
            }
        }
        "SessionStart" => {
            if nested {
                HookEvent::SubagentStart {
                    subagent_id: payload.subagent_id(),
                }
            } else {
                HookEvent::SessionStart {
                    source: payload.source.clone(),
                }
            }
        }
        "PermissionRequest" => HookEvent::PermissionRequest {
            tool_name,
            subagent_id: payload.subagent_id(),
            detail,
        },
        "Notification" => HookEvent::Notification {
            notification_type: payload.notification_type.as_deref().map(|kind| {
                match kind {
                    "ToolPermission" => "permission_prompt",
                    other => other,
                }
                .to_string()
            }),
        },
        "PreToolUse" => HookEvent::PreToolUse {
            tool_name,
            subagent_id: payload.subagent_id(),
        },
        "PostToolUse" => HookEvent::PostToolUse {
            tool_name,
            subagent_id: payload.subagent_id(),
            detail,
        },
        "SubagentStart" => HookEvent::SubagentStart {
            subagent_id: payload.subagent_id(),
        },
        "SubagentStop" => HookEvent::SubagentStop {
            subagent_id: payload.subagent_id(),
        },
        _ => return None,
    })
}

/// Bind 127.0.0.1:0 and serve the hook route. Returns the env (port + fresh
/// bearer token) and the receiving end of the event pipe.
pub async fn start_hook_server(
    store: Arc<Store>,
) -> anyhow::Result<(HookEnv, mpsc::Receiver<HookDelivery>)> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let token = generate_token();
    let (tx, rx) = mpsc::channel(256);

    let state = Arc::new(HookServerState {
        token: token.clone(),
        tx,
        store,
    });
    // Claude and Codex UserPromptSubmit hooks pipe this server's response
    // body to the CLI's stdout, where it lands in the model's context —
    // that's the auto-title instruction channel. Grok discards that body,
    // so it takes the plain route.
    let app = AgentKind::NATIVE
        .into_iter()
        .filter_map(agent::terminal)
        .fold(Router::new(), |app, terminal| {
            let hooks = &terminal.hooks;
            let receive = match hooks.context {
                agent::HookContext::AdditionalContext => post(receive_injectable_hook),
                agent::HookContext::InjectSteps => post(receive_inject_steps_hook),
                agent::HookContext::None => post(receive_plain_hook),
            };
            app.route(&format!("/api/hooks/{}", hooks.endpoint), receive)
        })
        .with_state(state);

    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!(error = %e, "hook http server died");
        }
    });

    Ok((HookEnv { port, token }, rx))
}

fn generate_token() -> String {
    use rand::Rng;
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Claude/Codex/Gemini route: the UserPromptSubmit/SessionStart hook command
/// pipes this response's body to stdout, so it must be empty or the injected
/// instruction — never diagnostic JSON.
async fn receive_injectable_hook(
    State(state): State<Arc<HookServerState>>,
    Query(query): Query<HookQuery>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    receive_hook(HookDialect::Injectable, state, query, headers, body).await
}

/// Antigravity route: strict protojson `injectSteps` on `SessionStart` and
/// `PreInvocation` (`UserPromptSubmit`), empty stdout otherwise.
async fn receive_inject_steps_hook(
    State(state): State<Arc<HookServerState>>,
    Query(query): Query<HookQuery>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    receive_hook(HookDialect::InjectSteps, state, query, headers, body).await
}

/// Grok route: its hooks discard this body, so the `{"ok": ...}`
/// diagnostics stay.
async fn receive_plain_hook(
    State(state): State<Arc<HookServerState>>,
    Query(query): Query<HookQuery>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    receive_hook(HookDialect::Plain, state, query, headers, body).await
}

async fn receive_hook(
    dialect: HookDialect,
    state: Arc<HookServerState>,
    query: HookQuery,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    // On this path the response body reaches the model's context, so every
    // outcome (auth failure included) must answer with empty-or-instruction.
    let injectable = dialect.injects_context()
        && matches!(
            query.hook_event.as_str(),
            "UserPromptSubmit" | "SessionStart"
        );
    let quiet_or = |status: StatusCode, diag: &str| {
        let body = if injectable || dialect == HookDialect::InjectSteps {
            String::new()
        } else {
            diag.to_string()
        };
        (status, body)
    };

    let authorized = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|presented| presented.as_bytes().ct_eq(state.token.as_bytes()).into())
        .unwrap_or(false);
    if !authorized {
        return quiet_or(StatusCode::UNAUTHORIZED, HOOK_NOT_OK);
    }

    // Parse failures still 200 — never fault a hook.
    let payload: HookPayload = serde_json::from_str(&body).unwrap_or_default();
    let Some(event) = parse_event(&query.hook_event, &payload) else {
        return quiet_or(StatusCode::OK, HOOK_NOT_OK);
    };
    let agent_id = AgentId(query.agent_id.clone());
    tracing::debug!(agent = %agent_id, event = ?event, "hook received");
    // A subagent's tool traffic reports the payload's cwd too, but that is
    // the Task's position, not the session's — an isolated subagent working
    // in a scratch checkout must never drag the row out from under the
    // conversation. Only foreground payloads carry a cwd onward.
    let foreground = payload.subagent_id().is_none();
    let cwd = payload.cwd().filter(|_| foreground);
    // Same rule as `cwd`, and for the same reason: a subagent's payload
    // names the subagent's own transcript, not the session's.
    let transcript_path = payload
        .transcript_path()
        .filter(|_| foreground)
        .map(str::to_owned);
    let request =
        crate::feedback::from_hook(&query.hook_event, payload.tool_name(), payload.tool_input())
            .map(|request| {
                crate::feedback::with_permission_suggestions(
                    request,
                    payload.permission_suggestions.as_ref(),
                )
            });
    let provider_error = (query.hook_event == "StopFailure")
        .then(|| crate::router::detect::from_stop_failure(&payload))
        .filter(|_| foreground);
    let _ = state
        .tx
        .send(HookDelivery {
            request,
            agent_id: agent_id.clone(),
            event,
            session_id: payload.session_id(),
            cwd,
            transcript_path,
            provider_error,
            prompt: payload.prompt().filter(|_| foreground),
        })
        .await;

    if injectable && foreground && query.hook_event == "SessionStart" {
        let note = state
            .store
            .task_note_for_agent(&agent_id)
            .unwrap_or_default();
        let shared = crate::shared_notes::for_agent(&state.store, &agent_id).await;
        let wants_guidance = state
            .store
            .get_agent(&agent_id)
            .ok()
            .flatten()
            .and_then(|agent| crate::agent::terminal(agent.kind))
            .is_some_and(|terminal| terminal.post_guidance_on_start);
        let guidance = wants_guidance
            .then(crate::channel_posts::post_guidance)
            .flatten();
        let body = crate::shared_notes::session_start_text(guidance, &note, &shared)
            .map(|text| match dialect {
                HookDialect::InjectSteps => inject_steps_envelope(&text),
                _ => crate::task_notes::session_start_context(&text),
            })
            .unwrap_or_default();
        return (StatusCode::OK, body);
    }
    if injectable && foreground && query.hook_event == "UserPromptSubmit" {
        // Prompt submitted on a still-untitled session: hand the CLI the
        // titling instruction. Unknown ids (prewarm, stale env) and store
        // errors degrade to no injection. A name the user already gave it
        // in the CLI counts as a title: the drain adopts it, but may not
        // have yet.
        let inject = state
            .store
            .agent_auto_title_pending(&agent_id)
            .unwrap_or(false)
            && crate::cli_title::lookup(payload.transcript_path(), payload.session_id().as_deref())
                .is_none();
        let body = if inject {
            match dialect {
                HookDialect::InjectSteps => inject_steps_envelope(AUTO_TITLE_INSTRUCTION),
                _ => auto_title_injection(),
            }
        } else {
            String::new()
        };
        return (StatusCode::OK, body);
    }
    if injectable || dialect == HookDialect::InjectSteps {
        return (StatusCode::OK, String::new());
    }
    (StatusCode::OK, HOOK_OK.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use berth_core::{
        Agent, AgentKind, AgentStatus, Backend, Project, ProjectId, Worktree, WorktreeId,
    };

    /// Minimal raw HTTP/1.1 POST (Connection: close), so the real response
    /// body — what the hook one-liner pipes to the CLI's stdout — is under
    /// test, not a re-implementation of the handler's logic.
    async fn http_post(port: u16, path_query: &str, token: &str, body: &str) -> (u16, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let req = format!(
            "POST {path_query} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).await.unwrap();
        let text = String::from_utf8_lossy(&buf).to_string();
        let status: u16 = text.split_whitespace().nth(1).unwrap().parse().unwrap();
        let body = text
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_string())
            .unwrap_or_default();
        (status, body)
    }

    fn seeded_store() -> Arc<Store> {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .insert_project(&Project {
                workspace_id: Default::default(),
                id: ProjectId("p1".into()),
                name: "p".into(),
                repo_path: "/tmp/p".into(),
                sort_order: 0,
                pin_order: None,
            })
            .unwrap();
        store
            .insert_worktree(&Worktree {
                id: WorktreeId("w1".into()),
                project_id: ProjectId("p1".into()),
                path: "/tmp/p".into(),
                branch: "main".into(),
                is_main: true,
                sort_order: 0,
            })
            .unwrap();
        let agent = |id: &str| Agent {
            id: AgentId(id.into()),
            worktree_id: WorktreeId("w1".into()),
            name: "agent-1".into(),
            status: AgentStatus::Fresh,
            archived: false,
            archived_at: 0,
            ended_at: 0,
            unseen: false,
            kind: AgentKind::Claude,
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
            acp_provider: None,
            backend: Backend::Terminal,
        };
        store
            .insert_agent_with_auto_title(&agent("pending"), true)
            .unwrap();
        store.insert_agent(&agent("titled")).unwrap();
        store
    }

    #[tokio::test]
    async fn user_prompt_submit_injects_title_instruction_only_while_pending() {
        let store = seeded_store();
        let (env, mut rx) = start_hook_server(store.clone()).await.unwrap();
        let payload = r#"{"session_id":"s1"}"#;

        // Untitled session: the instruction rides the response body (and the
        // status delivery still flows).
        let (status, body) = http_post(
            env.port,
            "/api/hooks/claude?agentId=pending&hookEvent=UserPromptSubmit",
            &env.token,
            payload,
        )
        .await;
        assert_eq!(status, 200);
        // The instruction rides codex's strict JSON envelope, which claude
        // reads as the documented equivalent of bare text.
        assert_eq!(body, auto_title_injection());
        assert!(body.contains("hookSpecificOutput"), "envelope: {body}");
        assert!(body.contains("berth rename"), "instruction: {body}");
        let delivery = rx.recv().await.unwrap();
        assert_eq!(delivery.agent_id.as_str(), "pending");
        assert_eq!(delivery.event, HookEvent::UserPromptSubmit);

        // Codex shares the injectable dialect.
        let (_, body) = http_post(
            env.port,
            "/api/hooks/codex?agentId=pending&hookEvent=UserPromptSubmit",
            &env.token,
            payload,
        )
        .await;
        assert_eq!(body, auto_title_injection());

        // Titled session: strictly empty — anything else would leak into
        // the model's context.
        let (status, body) = http_post(
            env.port,
            "/api/hooks/claude?agentId=titled&hookEvent=UserPromptSubmit",
            &env.token,
            payload,
        )
        .await;
        assert_eq!((status, body.as_str()), (200, ""));

        // Unknown agent (prewarm/stale env): same silence.
        let (_, body) = http_post(
            env.port,
            "/api/hooks/claude?agentId=ghost&hookEvent=UserPromptSubmit",
            &env.token,
            payload,
        )
        .await;
        assert_eq!(body, "");

        // Other events keep their diagnostic body (discarded by the hooks).
        let (_, body) = http_post(
            env.port,
            "/api/hooks/claude?agentId=pending&hookEvent=Stop",
            &env.token,
            payload,
        )
        .await;
        assert_eq!(body, HOOK_OK);

        // Grok's hooks discard the body — no instruction even while pending.
        let (_, body) = http_post(
            env.port,
            "/api/hooks/grok?agentId=pending&hookEvent=UserPromptSubmit",
            &env.token,
            payload,
        )
        .await;
        assert_eq!(body, HOOK_OK);

        // Bad token on the injectable path: 401 and an EMPTY body, so a
        // misconfigured hook can't inject diagnostics as context.
        let (status, body) = http_post(
            env.port,
            "/api/hooks/claude?agentId=pending&hookEvent=UserPromptSubmit",
            "wrong-token",
            payload,
        )
        .await;
        assert_eq!((status, body.as_str()), (401, ""));
    }

    #[tokio::test]
    async fn session_start_carries_the_worktree_task_note_only() {
        let store = seeded_store();
        let (env, _rx) = start_hook_server(store.clone()).await.unwrap();
        let payload = r#"{"session_id":"s1"}"#;
        let path = "/api/hooks/claude?agentId=titled&hookEvent=SessionStart";

        let (status, body) = http_post(env.port, path, &env.token, payload).await;
        assert_eq!((status, body.as_str()), (200, ""));

        store
            .set_task_note(&WorktreeId("w1".into()), "keep the v2 API")
            .unwrap();
        let (_, body) = http_post(env.port, path, &env.token, payload).await;
        assert_eq!(
            body,
            crate::task_notes::task_note_injection("keep the v2 API")
        );
        assert!(
            body.contains("[berth] Task note: keep the v2 API"),
            "{body}"
        );

        let (_, body) = http_post(
            env.port,
            "/api/hooks/claude?agentId=ghost&hookEvent=SessionStart",
            &env.token,
            payload,
        )
        .await;
        assert_eq!(body, "");

        let (_, body) = http_post(
            env.port,
            "/api/hooks/grok?agentId=titled&hookEvent=SessionStart",
            &env.token,
            payload,
        )
        .await;
        assert_eq!(body, HOOK_OK);
    }

    #[tokio::test]
    async fn bash_tool_use_carries_cwd_but_subagent_traffic_does_not() {
        let store = seeded_store();
        let (env, mut rx) = start_hook_server(store).await.unwrap();

        // The mid-turn position signal: a Bash call that just `cd`ed into a
        // fresh worktree, long before the turn's Stop.
        let (status, _) = http_post(
            env.port,
            "/api/hooks/claude?agentId=titled&hookEvent=PostToolUse",
            &env.token,
            r#"{"session_id":"s1","tool_name":"Bash","cwd":"/w/feat"}"#,
        )
        .await;
        assert_eq!(status, 200);
        let delivery = rx.recv().await.unwrap();
        assert_eq!(delivery.cwd.as_deref(), Some("/w/feat"));
        assert_eq!(
            delivery.event,
            HookEvent::PostToolUse {
                tool_name: Some("Bash".into()),
                subagent_id: None,
                detail: None,
            }
        );

        // Same event from a Task subagent (claude stamps `agent_id` on
        // subagent tool traffic): the status delivery still flows, but the
        // cwd is dropped so an isolated subagent can't re-home the row.
        let (status, _) = http_post(
            env.port,
            "/api/hooks/claude?agentId=titled&hookEvent=PostToolUse",
            &env.token,
            r#"{"session_id":"s1","tool_name":"Bash","cwd":"/w/scratch","agent_id":"sub-1"}"#,
        )
        .await;
        assert_eq!(status, 200);
        let delivery = rx.recv().await.unwrap();
        assert!(delivery.cwd.is_none(), "subagent cwd: {:?}", delivery.cwd);
    }

    #[tokio::test]
    async fn a_subagent_permission_prompt_carries_its_request() {
        let store = seeded_store();
        let (env, mut rx) = start_hook_server(store).await.unwrap();
        let (status, _) = http_post(
            env.port,
            "/api/hooks/claude?agentId=titled&hookEvent=PermissionRequest",
            &env.token,
            r#"{"session_id":"s1","tool_name":"Bash","tool_input":{"command":"rm -rf dist"},"agent_id":"sub-1"}"#,
        )
        .await;
        assert_eq!(status, 200);
        let request = rx
            .recv()
            .await
            .unwrap()
            .request
            .expect("an Allow/Deny card");
        assert_eq!(request.title, "Bash");
        assert_eq!(request.detail.as_deref(), Some("rm -rf dist"));
    }

    #[test]
    fn payload_parses_cwd_and_tolerates_unknown_fields() {
        let payload: HookPayload = serde_json::from_str(
            r#"{"session_id":"s1","cwd":"/w/feat","transcript_path":"/x.jsonl","novel":1}"#,
        )
        .unwrap();
        assert_eq!(payload.cwd.as_deref(), Some("/w/feat"));
        assert_eq!(payload.session_id.as_deref(), Some("s1"));
        // Absent cwd stays None (codex payloads may not send it).
        let payload: HookPayload = serde_json::from_str(r#"{"session_id":"s1"}"#).unwrap();
        assert!(payload.cwd.is_none());
    }

    #[test]
    fn grok_camel_case_notification_reaches_the_status_machine() {
        let payload: HookPayload = serde_json::from_str(
            r#"{"hookEventName":"notification","hook_event_name":"Notification",
                "sessionId":"g1","session_id":"g1","cwd":"/w/feat","workspaceRoot":"/w/feat",
                "notificationType":"permission_prompt","message":"Approve?"}"#,
        )
        .unwrap();
        assert_eq!(payload.session_id().as_deref(), Some("g1"));
        match parse_event("Notification", &payload) {
            Some(HookEvent::Notification { notification_type }) => {
                assert_eq!(notification_type.as_deref(), Some("permission_prompt"));
            }
            other => panic!("unexpected event: {other:?}"),
        }
        assert!(matches!(
            parse_event("StopCancelled", &payload),
            Some(HookEvent::Stop)
        ));
    }

    #[test]
    fn gemini_payloads_carry_session_transcript_and_permission_wait() {
        let start: HookPayload = serde_json::from_str(
            r#"{"session_id":"3f2a9c1e-7b44-4d0a-9e51-0c6d2b8f1a77",
                "transcript_path":"/home/me/.gemini/tmp/repo/chats/session-2026-12-02T10-00-3f2a9c1e.jsonl",
                "cwd":"/w/feat","hook_event_name":"SessionStart",
                "timestamp":"2026-12-02T10:00:00.000Z","source":"resume"}"#,
        )
        .unwrap();
        assert_eq!(
            start.session_id().as_deref(),
            Some("3f2a9c1e-7b44-4d0a-9e51-0c6d2b8f1a77")
        );
        assert!(start
            .transcript_path
            .as_deref()
            .is_some_and(|path| path.ends_with("-3f2a9c1e.jsonl")));
        match parse_event("SessionStart", &start) {
            Some(HookEvent::SessionStart { source }) => {
                assert_eq!(source.as_deref(), Some("resume"))
            }
            other => panic!("unexpected event: {other:?}"),
        }
        let wait: HookPayload = serde_json::from_str(
            r#"{"session_id":"s","hook_event_name":"Notification",
                "notification_type":"ToolPermission","message":"Allow shell?",
                "details":{"tool":"run_shell_command"}}"#,
        )
        .unwrap();
        match parse_event("Notification", &wait) {
            Some(HookEvent::Notification { notification_type }) => {
                assert_eq!(notification_type.as_deref(), Some("permission_prompt"));
            }
            other => panic!("unexpected event: {other:?}"),
        }
        let after: HookPayload = serde_json::from_str(
            r#"{"session_id":"s","hook_event_name":"AfterAgent","prompt":"fix it",
                "prompt_response":"Done.","stop_hook_active":false}"#,
        )
        .unwrap();
        assert!(matches!(parse_event("Stop", &after), Some(HookEvent::Stop)));
    }

    #[tokio::test]
    async fn antigravity_hooks_use_inject_steps_and_separate_subagents() {
        let store = seeded_store();
        store
            .set_task_note(&WorktreeId("w1".into()), "keep the v2 API")
            .unwrap();
        let (env, mut rx) = start_hook_server(store).await.unwrap();

        let start = r#"{"conversationId":"c1","rootConversationId":"c1",
            "transcriptPath":"/home/me/.gemini/antigravity-cli/brain/c1/.system_generated/logs/transcript_full.jsonl",
            "cwd":"/w/feat","hookEventName":"SessionStart"}"#;
        let (status, body) = http_post(
            env.port,
            "/api/hooks/antigravity?agentId=pending&hookEvent=SessionStart",
            &env.token,
            start,
        )
        .await;
        assert_eq!(status, 200);
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
        let msg = parsed["injectSteps"][0]["systemMessage"]["systemMessage"]
            .as_str()
            .unwrap();
        assert!(msg.contains("[berth] Task note: keep the v2 API"), "{body}");
        let delivery = rx.recv().await.unwrap();
        assert_eq!(delivery.session_id.as_deref(), Some("c1"));
        assert!(delivery
            .transcript_path
            .as_deref()
            .is_some_and(|p| p.ends_with("transcript_full.jsonl")));

        // First PreInvocation (invocationNum == 0) injects the auto-title instruction.
        let pre0 = r#"{"conversationId":"c1","rootConversationId":"c1","invocationNum":0,
            "lastUserInput":"fix auth","hookEventName":"PreInvocation"}"#;
        let (_, body) = http_post(
            env.port,
            "/api/hooks/antigravity?agentId=pending&hookEvent=UserPromptSubmit",
            &env.token,
            pre0,
        )
        .await;
        assert_eq!(body, inject_steps_envelope(AUTO_TITLE_INSTRUCTION));
        let delivery = rx.recv().await.unwrap();
        assert_eq!(delivery.event, HookEvent::UserPromptSubmit);
        assert_eq!(delivery.prompt.as_deref(), Some("fix auth"));

        // Follow-up PreInvocation in the same turn is ignored (no duplicate prompt or injection).
        let pre1 = r#"{"conversationId":"c1","rootConversationId":"c1","invocationNum":1,
            "hookEventName":"PreInvocation"}"#;
        let (status, body) = http_post(
            env.port,
            "/api/hooks/antigravity?agentId=pending&hookEvent=UserPromptSubmit",
            &env.token,
            pre1,
        )
        .await;
        assert_eq!((status, body.as_str()), (200, ""));

        // Subagent SessionStart and Stop map to SubagentStart/SubagentStop under the root id.
        let sub_start = r#"{"conversationId":"sub-1","rootConversationId":"c1",
            "cwd":"/w/other","hookEventName":"SessionStart"}"#;
        let (status, body) = http_post(
            env.port,
            "/api/hooks/antigravity?agentId=pending&hookEvent=SessionStart",
            &env.token,
            sub_start,
        )
        .await;
        assert_eq!((status, body.as_str()), (200, ""));
        let delivery = rx.recv().await.unwrap();
        assert_eq!(delivery.session_id.as_deref(), Some("c1"));
        assert!(delivery.cwd.is_none());
        assert_eq!(
            delivery.event,
            HookEvent::SubagentStart {
                subagent_id: Some("sub-1".into())
            }
        );

        let sub_stop =
            r#"{"conversationId":"sub-1","rootConversationId":"c1","hookEventName":"Stop"}"#;
        let (status, body) = http_post(
            env.port,
            "/api/hooks/antigravity?agentId=pending&hookEvent=Stop",
            &env.token,
            sub_stop,
        )
        .await;
        assert_eq!((status, body.as_str()), (200, ""));
        let delivery = rx.recv().await.unwrap();
        assert_eq!(delivery.session_id.as_deref(), Some("c1"));
        assert_eq!(
            delivery.event,
            HookEvent::SubagentStop {
                subagent_id: Some("sub-1".into())
            }
        );

        // ask_question PreToolUse carries a Question card via camelCase toolCall.
        let ask = r#"{"conversationId":"c1","rootConversationId":"c1","hookEventName":"PreToolUse",
            "toolCall":{"id":"t1","name":"ask_question","args":{"questions":[
                {"question":"Which port?","options":["8080","9090"]}]}}}"#;
        let (status, body) = http_post(
            env.port,
            "/api/hooks/antigravity?agentId=titled&hookEvent=PreToolUse",
            &env.token,
            ask,
        )
        .await;
        assert_eq!((status, body.as_str()), (200, ""));
        let delivery = rx.recv().await.unwrap();
        assert_eq!(
            delivery.event,
            HookEvent::PreToolUse {
                tool_name: Some("ask_question".into()),
                subagent_id: None
            }
        );
        let request = delivery.request.expect("a question card");
        assert_eq!(request.title, "Which port?");
        assert_eq!(request.options, vec!["8080", "9090"]);
    }
}
