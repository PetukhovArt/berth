mod blocks;
mod defaults;
#[cfg(test)]
mod live;
mod options;
mod subagents;
mod tools;

use super::options::Model;
use super::translator::{
    run, str_at, text_at, Frame, Outputs, Translator, COMPACT, INCOMPATIBLE, MCP_CONTROL,
    MCP_STATUS, REWIND, STEER, STEER_REJECTED,
};
use super::Driver;
use crate::acp::providers::AcpProvider;
use crate::acp::wire::{Host, LaunchSpec, ProfileLaunch, Wire};
use crate::agent::claude::window::{claude_window, learn_claude_window};
use crate::context_fill::claude_prompt_tokens;
use anyhow::{anyhow, bail, ensure, Result};
use berth_core::claude_store::new_session_id;
pub use options::static_models;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const DEFAULT_MODEL: &str = "default";

pub struct Claude;

impl Driver for Claude {
    fn can_cancel_compaction(&self) -> bool {
        true
    }

    fn has_native_guidance(&self) -> bool {
        true
    }

    fn open(&self, provider: &AcpProvider, cwd: &Path, host: Arc<dyn Host>) -> Result<Wire> {
        let mut translator = ClaudeTranslator::new(
            provider.command.clone(),
            provider.args.clone(),
            cwd.to_path_buf(),
        );
        translator.profile_dir = berth_core::claude_profiles::config_dir(&provider.id);
        translator.config_dir = translator
            .profile_dir
            .clone()
            .or_else(|| host.claude_config_dir());
        if let Some(dir) = translator.profile_dir.as_deref() {
            translator.defaults = profile_defaults(cwd, dir);
        }
        translator.mode = host.permission_mode().map(str::to_owned);
        Ok(run(translator, host))
    }
}

enum Start {
    Fresh,
    Resume,
    Fork { from: String, at: String },
}

enum Asked {
    Permission {
        request_id: Value,
        input: Value,
        suggestions: Value,
    },
    Question {
        request_id: Value,
        input: Value,
        questions: Vec<Value>,
    },
}

enum Control {
    Initialize,
    McpStatus(Value),
    ManageMcp(Value),
    Fire,
}

struct CompactRun {
    reply: Value,
    boundary_seen: bool,
}

struct ApiError {
    status: Option<i64>,
    message: String,
}

struct ClaudeTranslator {
    command: String,
    extra_args: Vec<String>,
    cwd: PathBuf,
    config_dir: Option<PathBuf>,
    profile_dir: Option<PathBuf>,
    session: String,
    start: Start,
    model: Option<String>,
    effort: Option<String>,
    mode: Option<String>,
    defaults: defaults::Defaults,
    models: Vec<Model>,
    resolved: Option<String>,
    turn: Option<Value>,
    turn_error: Option<ApiError>,
    compacting: Option<CompactRun>,
    interrupted: bool,
    asked: HashMap<u64, Asked>,
    controls: HashMap<String, Control>,
    streamed: HashSet<String>,
    plan_tools: HashSet<String>,
    tasks: tools::Tasks,
    subagents: subagents::Subagents,
    last_assistant: Option<String>,
    steered: Vec<String>,
    next_control: u64,
    prompt_tokens: Option<u64>,
    known_window: Option<u64>,
    reported_context: Option<(u64, u64)>,
}

fn prompt_blocks(params: &Value) -> Result<&[Value]> {
    params
        .get("prompt")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| anyhow!("the prompt has no blocks"))
}

fn profile_defaults(cwd: &Path, dir: &Path) -> defaults::Defaults {
    profile_defaults_from(
        cwd,
        dir,
        berth_core::claude_profiles::shared_config_dir().as_deref(),
    )
}

fn profile_defaults_from(cwd: &Path, dir: &Path, shared: Option<&Path>) -> defaults::Defaults {
    defaults::read_from(cwd, shared.or(Some(dir)))
}

impl ClaudeTranslator {
    fn new(command: String, extra_args: Vec<String>, cwd: PathBuf) -> Self {
        let defaults = defaults::read(&cwd);
        Self {
            command,
            extra_args,
            cwd,
            config_dir: None,
            profile_dir: None,
            session: new_session_id(),
            start: Start::Fresh,
            model: None,
            effort: None,
            mode: None,
            defaults,
            models: options::static_models(),
            resolved: None,
            turn: None,
            turn_error: None,
            compacting: None,
            interrupted: false,
            asked: HashMap::new(),
            controls: HashMap::new(),
            streamed: HashSet::new(),
            plan_tools: HashSet::new(),
            tasks: tools::Tasks::default(),
            subagents: subagents::Subagents::default(),
            last_assistant: None,
            steered: Vec::new(),
            next_control: 0,
            prompt_tokens: None,
            known_window: None,
            reported_context: None,
        }
    }

    fn config_options(&self) -> Value {
        let mut all = options::config_options(
            &self.models,
            self.model.as_deref(),
            self.effort.as_deref().or(self.defaults.effort.as_deref()),
            self.resolved.as_deref(),
        );
        if let Value::Array(list) = &mut all {
            let offer_auto = self.defaults.mode.as_deref() == Some(options::AUTO_MODE)
                && !self.defaults.auto_mode_off;
            list.push(options::mode_option(self.shown_mode(), offer_auto));
        }
        all
    }

    fn shown_mode(&self) -> Option<&str> {
        self.mode.as_deref().or(self.defaults.mode.as_deref())
    }

    fn took_mode(&mut self, mode: &str) -> bool {
        if mode.is_empty() || self.shown_mode().unwrap_or(options::DEFAULT_MODE) == mode {
            return false;
        }
        self.mode = Some(mode.to_string());
        true
    }

    fn note_model(&mut self, model: &str, out: &mut Outputs) -> bool {
        if !options::is_real_model(model) || self.resolved.as_deref() == Some(model) {
            return false;
        }
        self.resolved = Some(model.to_string());
        out.update(
            &self.session,
            json!({"sessionUpdate": "config_option_update", "configOptions": self.config_options()}),
        );
        true
    }

    fn forget_context(&mut self) {
        self.prompt_tokens = None;
        self.known_window = None;
        self.reported_context = None;
    }

    fn report_context(&mut self, out: &mut Outputs) {
        let Some(used) = self.prompt_tokens else {
            return;
        };
        let size = self.known_window.unwrap_or_else(|| {
            claude_window(self.resolved.as_deref(), self.model.as_deref(), used)
        });
        if self.reported_context == Some((used, size)) {
            return;
        }
        self.reported_context = Some((used, size));
        out.update(
            &self.session,
            json!({"sessionUpdate": "usage_update", "used": used, "size": size}),
        );
    }

    fn spec(&mut self) -> LaunchSpec {
        let mut args: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-prompt-tool",
            "stdio",
            "--allow-dangerously-skip-permissions",
            "--include-partial-messages",
            "--replay-user-messages",
        ]
        .iter()
        .map(|arg| arg.to_string())
        .collect();
        args.extend(self.extra_args.iter().cloned());
        args.extend([
            "--append-system-prompt".into(),
            crate::agent::claude::system_prompt(None),
        ]);
        if let Some(model) = self.model.as_deref().filter(|m| *m != DEFAULT_MODEL) {
            args.extend(["--model".into(), model.into()]);
        }
        if let Some(effort) = &self.effort {
            args.extend(["--effort".into(), effort.clone()]);
        }
        if let Some(mode) = &self.mode {
            args.extend(["--permission-mode".into(), mode.clone()]);
        }
        let start = std::mem::replace(&mut self.start, Start::Resume);
        let start = match start {
            Start::Resume if self.transcript().is_none() => Start::Fresh,
            other => other,
        };
        match start {
            Start::Fresh => args.extend(["--session-id".into(), self.session.clone()]),
            Start::Resume => args.extend(["--resume".into(), self.session.clone()]),
            Start::Fork { from, at } => args.extend([
                "--resume".into(),
                from,
                "--resume-session-at".into(),
                at,
                "--fork-session".into(),
                "--session-id".into(),
                self.session.clone(),
            ]),
        }
        LaunchSpec {
            program: self.command.clone(),
            args,
            cwd: self.cwd.clone(),
            env: vec![("CLAUDE_CODE_ENABLE_TODO_TOOLS".into(), "true".into())],
            profile: self.profile_dir.clone().map(ProfileLaunch::Claude),
            shell_env_args: None,
        }
    }

    fn transcript(&self) -> Option<PathBuf> {
        match &self.config_dir {
            Some(dir) => {
                crate::orphans::find_transcript_under(&dir.join("projects"), &self.session)
            }
            None => crate::orphans::find_transcript(&self.session),
        }
    }

    fn control(&mut self, out: &mut Outputs, request: Value, then: Control) -> Result<()> {
        self.next_control += 1;
        let request_id = format!("b{}", self.next_control);
        self.controls.insert(request_id.clone(), then);
        out.send_native(&json!({
            "type": "control_request",
            "request_id": request_id,
            "request": request,
        }))
    }

    fn ensure_native(&mut self, out: &mut Outputs) -> Result<()> {
        if out.native_running() {
            return Ok(());
        }
        let spec = self.spec();
        out.start_native(spec)?;
        self.control(out, json!({"subtype": "initialize"}), Control::Initialize)
    }

    fn forget_native(&mut self, out: &mut Outputs) {
        self.subagents
            .stop(true, |update| out.update(&self.session, update));
        self.asked.clear();
        for (_, control) in self.controls.drain() {
            if let Control::McpStatus(id) | Control::ManageMcp(id) = control {
                out.fail(id, "claude is no longer running");
            }
        }
        self.streamed.clear();
        self.plan_tools.clear();
        self.tasks.clear();
        self.steered.clear();
    }

    fn fail_handshake(&mut self, out: &mut Outputs, reason: &str) {
        out.stop_native();
        self.forget_native(out);
        if let Some(id) = self.turn.take() {
            out.fail_with(id, INCOMPATIBLE, reason.trim());
        }
    }

    fn request(
        &mut self,
        id: Value,
        method: &str,
        params: &Value,
        out: &mut Outputs,
    ) -> Result<()> {
        match method {
            "initialize" => out.reply(
                id,
                json!({
                    "protocolVersion": 1,
                    "agentCapabilities": {
                        "sessionCapabilities": {"resume": {}},
                        "promptCapabilities": {"image": true, "embeddedContext": true},
                        "_meta": {"berth": {"rewind": true, "steer": true, "reload": true, "compact": true, "mcp": "toggle"}},
                    },
                    "authMethods": [],
                }),
            ),
            "session/new" => {
                self.defaults = match self.profile_dir.as_deref() {
                    Some(dir) => profile_defaults(&self.cwd, dir),
                    None => defaults::read(&self.cwd),
                };
                self.session = new_session_id();
                self.start = Start::Fresh;
                self.forget_context();
                out.reply(
                    id,
                    json!({"sessionId": self.session, "configOptions": self.config_options()}),
                );
            }
            "session/resume" => {
                self.defaults = match self.profile_dir.as_deref() {
                    Some(dir) => profile_defaults(&self.cwd, dir),
                    None => defaults::read(&self.cwd),
                };
                self.session = text_at(params, "sessionId").to_string();
                ensure!(!self.session.is_empty(), "the session id is missing");
                self.start = Start::Resume;
                self.forget_context();
                out.reply(id, json!({"configOptions": self.config_options()}));
            }
            "session/set_config_option" => {
                self.set_option(text_at(params, "configId"), text_at(params, "value"), out)?;
                out.reply(id, json!({"configOptions": self.config_options()}));
            }
            "session/prompt" => {
                ensure!(
                    self.turn.is_none() && self.compacting.is_none(),
                    "a turn is already open"
                );
                let blocks = prompt_blocks(params)?;
                self.ensure_native(out)?;
                out.send_native(&blocks::user_message(blocks, None))?;
                self.turn = Some(id);
                self.turn_error = None;
                self.interrupted = false;
            }
            STEER => {
                if self.turn.is_none() || self.interrupted {
                    out.fail_with(id, STEER_REJECTED, "no turn is open");
                    return Ok(());
                }
                let uuid = new_session_id();
                out.send_native(&blocks::user_message(prompt_blocks(params)?, Some(&uuid)))?;
                self.steered.push(uuid);
                out.reply(id, json!({}));
            }
            REWIND => {
                ensure!(
                    self.turn.is_none() && self.compacting.is_none(),
                    "a turn is open"
                );
                let from = std::mem::replace(&mut self.session, new_session_id());
                self.start = match params.get("to").and_then(Value::as_str) {
                    Some(at) => Start::Fork {
                        from,
                        at: at.to_string(),
                    },
                    None => Start::Fresh,
                };
                self.last_assistant = None;
                out.stop_native();
                self.forget_native(out);
                self.forget_context();
                out.reply(id, json!({"sessionId": self.session}));
            }
            MCP_STATUS => {
                self.ensure_native(out)?;
                self.control(
                    out,
                    json!({"subtype": "mcp_status"}),
                    Control::McpStatus(id),
                )?;
            }
            MCP_CONTROL => {
                let server = text_at(params, "server");
                let request = match text_at(params, "action") {
                    "reconnect" => json!({"subtype": "mcp_reconnect", "serverName": server}),
                    "enable" => {
                        json!({"subtype": "mcp_toggle", "serverName": server, "enabled": true})
                    }
                    "disable" => {
                        json!({"subtype": "mcp_toggle", "serverName": server, "enabled": false})
                    }
                    "authenticate" => json!({"subtype": "mcp_authenticate", "serverName": server}),
                    other => bail!("{other} is not an MCP action"),
                };
                self.ensure_native(out)?;
                self.control(out, request, Control::ManageMcp(id))?;
            }
            COMPACT => {
                ensure!(
                    self.turn.is_none() && self.compacting.is_none(),
                    "a turn is already open"
                );
                ensure!(
                    self.last_assistant.is_some() || self.transcript().is_some(),
                    "no conversation history to compact"
                );
                let focus = text_at(params, "args").trim();
                let prompt = if focus.is_empty() {
                    "/compact".to_string()
                } else {
                    format!("/compact {focus}")
                };
                self.ensure_native(out)?;
                out.send_native(&blocks::user_message(
                    &[json!({"type": "text", "text": prompt})],
                    None,
                ))?;
                self.compacting = Some(CompactRun {
                    reply: id,
                    boundary_seen: false,
                });
                self.interrupted = false;
            }
            other => bail!("{other} is not supported"),
        }
        Ok(())
    }

    fn set_option(&mut self, id: &str, value: &str, out: &mut Outputs) -> Result<()> {
        ensure!(!value.is_empty(), "the value is missing");
        let live = out.native_running();
        match id {
            "model" => {
                self.model = Some(value.to_string());
                self.resolved = None;
                self.known_window = None;
                if live {
                    self.control(
                        out,
                        json!({"subtype": "set_model", "model": value}),
                        Control::Fire,
                    )?;
                }
            }
            "effort" => {
                self.effort = Some(value.to_string());
                if live {
                    self.control(
                        out,
                        json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": value}}),
                        Control::Fire,
                    )?;
                }
            }
            options::MODE_ID => {
                self.mode = Some(value.to_string());
                if live {
                    self.control(
                        out,
                        json!({"subtype": "set_permission_mode", "mode": value}),
                        Control::Fire,
                    )?;
                }
            }
            other => bail!("no option `{other}`"),
        }
        Ok(())
    }

    fn answered(
        &mut self,
        id: Value,
        outcome: Result<Value, String>,
        out: &mut Outputs,
    ) -> Result<()> {
        let Some(asked) = id.as_u64().and_then(|id| self.asked.remove(&id)) else {
            return Ok(());
        };
        let answer = outcome.unwrap_or(Value::Null);
        let (request_id, reply) = match asked {
            Asked::Permission {
                request_id,
                input,
                suggestions,
            } => {
                let option = answer.pointer("/outcome/optionId").and_then(Value::as_str);
                (
                    request_id,
                    tools::permission_reply(option, &input, &suggestions),
                )
            }
            Asked::Question {
                request_id,
                mut input,
                questions,
            } => {
                let answers = (text_at(&answer, "action") == "accept")
                    .then(|| tools::question_reply(&questions, &answer["content"]))
                    .flatten();
                let reply = match answers {
                    Some(answers) => {
                        input["answers"] = answers;
                        json!({"behavior": "allow", "updatedInput": input})
                    }
                    None => json!({"behavior": "deny", "message": "The user did not answer."}),
                };
                (request_id, reply)
            }
        };
        out.send_native(&json!({
            "type": "control_response",
            "response": {"subtype": "success", "request_id": request_id, "response": reply},
        }))
    }

    fn can_use_tool(
        &mut self,
        request_id: Value,
        request: &Value,
        out: &mut Outputs,
    ) -> Result<()> {
        let input = request.get("input").cloned().unwrap_or(Value::Null);
        let asked = if text_at(request, "tool_name") == tools::ASK_USER {
            let questions = input
                .get("questions")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if questions.is_empty() {
                return self.deny(out, request_id, "The question has no content.");
            }
            let id = out.ask("elicitation/create", tools::elicitation_params(&questions));
            (
                id,
                Asked::Question {
                    request_id,
                    input,
                    questions,
                },
            )
        } else {
            let params = tools::permission_params(&self.session, request);
            let id = out.ask("session/request_permission", params);
            let suggestions = request
                .get("permission_suggestions")
                .cloned()
                .unwrap_or(Value::Null);
            (
                id,
                Asked::Permission {
                    request_id,
                    input,
                    suggestions,
                },
            )
        };
        self.asked.insert(asked.0, asked.1);
        Ok(())
    }

    fn deny(&mut self, out: &mut Outputs, request_id: Value, message: &str) -> Result<()> {
        out.send_native(&json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": request_id,
                "response": {"behavior": "deny", "message": message},
            },
        }))
    }

    fn stream_event(&mut self, frame: &Value, out: &mut Outputs) {
        let delta = &frame["event"]["delta"];
        let (kind, text) = match (text_at(&frame["event"], "type"), text_at(delta, "type")) {
            ("content_block_delta", "text_delta") => {
                ("agent_message_chunk", text_at(delta, "text"))
            }
            ("content_block_delta", "thinking_delta") => {
                ("agent_thought_chunk", text_at(delta, "thinking"))
            }
            _ => return,
        };
        if !frame["parent_tool_use_id"].is_null() {
            return;
        }
        self.streamed
            .insert(text_at(frame, "api_message_id").to_string());
        out.chunk(&self.session, kind, text);
    }

    fn assistant(&mut self, frame: &Value, out: &mut Outputs) {
        let nested = !frame["parent_tool_use_id"].is_null();
        if !nested {
            self.last_assistant = frame["uuid"].as_str().map(str::to_string);
        }
        let message = &frame["message"];
        if !nested {
            self.note_model(text_at(message, "model"), out);
            let used = claude_prompt_tokens(&message["usage"]);
            if used > 0 {
                self.prompt_tokens = Some(used);
                self.report_context(out);
            }
        }
        let streamed = self.streamed.contains(text_at(message, "id")) || nested;
        for block in message["content"].as_array().into_iter().flatten() {
            match text_at(block, "type") {
                "text" if !streamed => {
                    out.chunk(&self.session, "agent_message_chunk", text_at(block, "text"))
                }
                "thinking" if !streamed && !text_at(block, "thinking").is_empty() => out.chunk(
                    &self.session,
                    "agent_thought_chunk",
                    text_at(block, "thinking"),
                ),
                "tool_use" => {
                    let (id, name, input) = (
                        text_at(block, "id"),
                        text_at(block, "name"),
                        &block["input"],
                    );
                    if !nested && matches!(name, "Agent" | "Task") && !id.is_empty() {
                        out.update(&self.session, self.subagents.launch(id, input));
                    }
                    if name == tools::TODO_WRITE {
                        self.plan_tools.insert(id.to_string());
                        out.update(&self.session, tools::plan(input));
                    } else if name == tools::TASK_CREATE {
                        self.plan_tools.insert(id.to_string());
                        self.tasks.creating(id, input);
                    } else if name == tools::TASK_UPDATE {
                        self.plan_tools.insert(id.to_string());
                        if self.tasks.update(input) {
                            out.update(&self.session, self.tasks.plan());
                        }
                    } else {
                        out.update(&self.session, tools::tool_call(id, name, input));
                    }
                }
                _ => {}
            }
        }
    }

    fn user(&mut self, frame: &Value, out: &mut Outputs) {
        if frame["isReplay"] == json!(true) {
            self.steered.retain(|uuid| uuid != text_at(frame, "uuid"));
        }
        for block in frame["message"]["content"].as_array().into_iter().flatten() {
            let id = text_at(block, "tool_use_id");
            if text_at(block, "type") != "tool_result" {
                continue;
            }
            let failed = block["is_error"].as_bool() == Some(true);
            if frame["parent_tool_use_id"].is_null() {
                if let Some(update) = self.subagents.result(id, failed, &frame["tool_use_result"]) {
                    out.update(&self.session, update);
                }
            }
            if self.tasks.created(id, failed, &block["content"]) {
                out.update(&self.session, self.tasks.plan());
            } else if !self.plan_tools.contains(id) {
                out.update(
                    &self.session,
                    tools::result_update(id, failed, &block["content"]),
                );
            }
        }
    }

    fn publish_commands(&self, frame: &Value, out: &mut Outputs) {
        let commands: Vec<Value> = frame["commands"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| json!({"name": c["name"], "description": c["description"]}))
            .collect();
        out.update(
            &self.session,
            json!({"sessionUpdate": "available_commands_update", "availableCommands": commands}),
        );
    }

    fn control_response(&mut self, frame: &Value, out: &mut Outputs) {
        let response = &frame["response"];
        let Some(control) = self.controls.remove(text_at(response, "request_id")) else {
            return;
        };
        let failed = text_at(response, "subtype") == "error";
        let body = &response["response"];
        match control {
            Control::Initialize if !failed => {
                let models = options::models_from(body);
                let moved = self.took_mode(text_at(body, "current_permission_mode"));
                if !models.is_empty() || moved {
                    if !models.is_empty() {
                        self.models = models;
                    }
                    out.update(
                        &self.session,
                        json!({"sessionUpdate": "config_option_update", "configOptions": self.config_options()}),
                    );
                }
                self.publish_commands(body, out);
            }
            Control::Initialize => {
                let error = text_at(response, "error");
                self.fail_handshake(out, &format!("claude refused the handshake: {error}"));
            }
            Control::McpStatus(id) | Control::ManageMcp(id) if failed => {
                out.fail(id, text_at(response, "error"))
            }
            Control::ManageMcp(id) => out.reply(
                id,
                if body.is_null() {
                    json!({})
                } else {
                    body.clone()
                },
            ),
            Control::McpStatus(id) => {
                let servers: Vec<Value> = body["mcpServers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| json!({"name": s["name"], "status": s["status"], "error": s["error"]}))
                    .collect();
                out.reply(id, json!({"servers": servers}));
            }
            _ => {}
        }
    }

    fn result(&mut self, frame: &Value, out: &mut Outputs) {
        if let Some(window) = result_window(frame, self.resolved.as_deref()) {
            self.known_window = Some(window);
            self.report_context(out);
        }
        if !self.interrupted && !self.steered.is_empty() {
            return;
        }
        let succeeded = text_at(frame, "subtype") == "success"
            && frame["is_error"] != json!(true)
            && text_at(frame, "terminal_reason") != "api_error";
        if let Some(compact) = self.compacting.take() {
            if self.interrupted || text_at(frame, "terminal_reason") == "aborted_streaming" {
                out.fail(compact.reply, "compaction interrupted");
            } else if succeeded && compact.boundary_seen {
                out.reply(
                    compact.reply,
                    json!({"compacted": true, "evidence": "compact_boundary"}),
                );
            } else if succeeded {
                out.fail(
                    compact.reply,
                    "compaction did not produce a native compact_boundary signal",
                );
            } else {
                let message = match text_at(frame, "result") {
                    "" => text_at(frame, "subtype"),
                    text => text,
                };
                out.fail(compact.reply, message);
            }
            self.interrupted = false;
            self.steered.clear();
            self.streamed.clear();
            return;
        }
        let Some(id) = self.turn.take() else {
            return;
        };
        self.subagents
            .stop(false, |update| out.update(&self.session, update));
        if let Some(error) = self.turn_error.take() {
            if let Some(status) = error.status.or_else(|| frame["api_error_status"].as_i64()) {
                out.fail_with(id, status, &error.message);
            } else {
                out.fail(id, &error.message);
            }
        } else if self.interrupted || text_at(frame, "terminal_reason") == "aborted_streaming" {
            out.reply(id, json!({"stopReason": "cancelled"}));
        } else if succeeded {
            let stop = match text_at(frame, "stop_reason") {
                "max_tokens" => "max_tokens",
                "refusal" => "refusal",
                _ => "end_turn",
            };
            out.reply(
                id,
                json!({
                    "stopReason": stop,
                    "_meta": {"berth": {"rewindPoint": self.last_assistant}},
                }),
            );
        } else {
            let message = match text_at(frame, "result") {
                "" => frame["errors"]
                    .as_array()
                    .and_then(|errors| errors.iter().find_map(Value::as_str))
                    .unwrap_or_else(|| text_at(frame, "terminal_reason")),
                text => text,
            };
            if let Some(status) = frame["api_error_status"].as_i64() {
                out.fail_with(id, status, message);
            } else {
                out.fail(id, message);
            }
        }
        self.interrupted = false;
        self.steered.clear();
        self.streamed.clear();
    }
}

fn result_window(frame: &Value, model: Option<&str>) -> Option<u64> {
    let usage = frame.get("modelUsage")?.as_object()?;
    let window_of = |entry: &Value| entry.get("contextWindow").and_then(Value::as_u64);
    for (seen, entry) in usage {
        if let Some(window) = window_of(entry) {
            learn_claude_window(seen, window);
        }
    }
    model
        .and_then(|model| usage.get(model))
        .and_then(window_of)
        .or_else(|| usage.values().filter_map(window_of).max())
        .filter(|window| *window > 0)
}

impl Translator for ClaudeTranslator {
    fn on_berth(&mut self, frame: Frame, out: &mut Outputs) -> Result<()> {
        match frame {
            Frame::Request { id, method, params } => self.request(id, &method, &params, out),
            Frame::Notification { method, .. } => {
                if method == "session/cancel" && (self.turn.is_some() || self.compacting.is_some())
                {
                    self.interrupted = true;
                    self.control(out, json!({"subtype": "interrupt"}), Control::Fire)?;
                }
                Ok(())
            }
            Frame::Response { id, outcome } => self.answered(id, outcome, out),
        }
    }

    fn on_native(&mut self, line: &str, out: &mut Outputs) -> Result<()> {
        let Ok(frame) = serde_json::from_str::<Value>(line) else {
            return Ok(());
        };
        match text_at(&frame, "type") {
            "stream_event" => self.stream_event(&frame, out),
            "system" => {
                let mode_changed = self.took_mode(text_at(&frame, "permissionMode"));
                let mut emitted = false;
                match text_at(&frame, "subtype") {
                    "task_started" | "task_notification"
                        if str_at(&frame, "session_id").is_none_or(|id| id == self.session) =>
                    {
                        if let Some(update) = self.subagents.task(&frame) {
                            out.update(&self.session, update);
                        }
                    }
                    "init" => emitted = self.note_model(text_at(&frame, "model"), out),
                    "commands_changed" if frame["commands"].is_array() => {
                        self.publish_commands(&frame, out);
                    }
                    "status" if text_at(&frame, "status") == "compacting" => {
                        out.update(
                            &self.session,
                            json!({"sessionUpdate": "compact_progress", "status": "compacting"}),
                        );
                    }
                    "api_retry" if self.turn.is_some() && !self.interrupted => {
                        out.update(
                            &self.session,
                            crate::acp::provider_notice::retry_update(
                                frame["error_status"].as_u64(),
                                text_at(&frame, "error"),
                            ),
                        );
                    }
                    "compact_boundary" => {
                        if let Some(compact) = self.compacting.as_mut() {
                            compact.boundary_seen = true;
                        }
                        if let Some(used) = frame["compact_metadata"]["post_tokens"].as_u64() {
                            self.prompt_tokens = Some(used);
                            self.report_context(out);
                        }
                    }
                    _ => {}
                }
                if mode_changed && !emitted {
                    out.update(
                        &self.session,
                        json!({"sessionUpdate": "config_option_update", "configOptions": self.config_options()}),
                    );
                }
            }
            "assistant" => {
                if ["isApiErrorMessage", "is_api_error_message"]
                    .iter()
                    .any(|key| frame[*key].as_bool() == Some(true))
                {
                    if self.turn.is_some() && frame["parent_tool_use_id"].is_null() {
                        let message = frame["message"]["content"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|block| block["text"].as_str())
                            .collect::<Vec<_>>()
                            .join(" ");
                        if crate::router::detect::explicit_usage_limit(&message) {
                            self.turn_error = Some(ApiError {
                                status: ["apiErrorStatus", "api_error_status"]
                                    .iter()
                                    .find_map(|key| frame[*key].as_i64()),
                                message,
                            });
                        }
                    }
                } else {
                    self.assistant(&frame, out);
                }
            }
            "user" => self.user(&frame, out),
            "control_response" => self.control_response(&frame, out),
            "result" => self.result(&frame, out),
            "control_request" => {
                let request_id = frame["request_id"].clone();
                let request = &frame["request"];
                if text_at(request, "subtype") == "can_use_tool" {
                    self.can_use_tool(request_id, request, out)?;
                } else {
                    out.send_native(&json!({
                        "type": "control_response",
                        "response": {"subtype": "error", "request_id": request_id, "error": "not supported"},
                    }))?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn native_exited(&mut self, code: Option<i32>, out: &mut Outputs) -> Result<()> {
        let handshaking = self
            .controls
            .values()
            .any(|control| matches!(control, Control::Initialize));
        let code = code.map(|c| format!(" with code {c}")).unwrap_or_default();
        let tail = out.failure_tail();
        if handshaking {
            let reason = format!("claude exited{code} before the handshake\n{tail}");
            self.fail_handshake(out, &reason);
            return Ok(());
        }
        self.forget_native(out);
        if let Some(id) = self.turn.take() {
            let reason = format!("claude exited{code} during the turn\n{tail}");
            out.fail(id, reason.trim());
        }
        if let Some(compact) = self.compacting.take() {
            let reason = format!("claude exited{code} during compaction\n{tail}");
            out.fail(compact.reply, reason.trim());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_claude_accounts_resume_only_their_own_transcript() {
        let homes = tempfile::tempdir().unwrap();
        let a = homes.path().join("account-a");
        let b = homes.path().join("account-b");
        let project_a = a.join("projects/example");
        let project_b = b.join("projects/example");
        std::fs::create_dir_all(&project_a).unwrap();
        std::fs::create_dir_all(&project_b).unwrap();
        let session = new_session_id();
        let transcript = project_a.join(format!("{session}.jsonl"));
        std::fs::write(&transcript, "{}").unwrap();
        let prepare = |home: &PathBuf| {
            let mut translator =
                ClaudeTranslator::new("claude".into(), Vec::new(), PathBuf::from("."));
            translator.profile_dir = Some(home.clone());
            translator.config_dir = Some(home.clone());
            translator.session = session.clone();
            translator.start = Start::Resume;
            translator
        };
        let mut own = prepare(&a);
        assert_eq!(own.transcript(), Some(transcript));
        let own = own.spec();
        assert!(matches!(own.profile.as_ref(), Some(ProfileLaunch::Claude(dir)) if dir == &a));
        assert!(own
            .args
            .windows(2)
            .any(|args| args[0] == "--resume" && args[1] == session));

        let mut other = prepare(&b);
        assert_eq!(other.transcript(), None);
        let other = other.spec();
        assert!(matches!(other.profile.as_ref(), Some(ProfileLaunch::Claude(dir)) if dir == &b));
        assert!(!other.args.iter().any(|arg| arg == "--resume"));
    }

    #[test]
    fn the_launch_appends_the_berth_guidance_the_terminal_gets() {
        let mut translator = ClaudeTranslator::new("claude".into(), Vec::new(), PathBuf::from("."));
        let args = translator.spec().args;
        let at = args
            .iter()
            .position(|arg| arg == "--append-system-prompt")
            .expect("the guidance flag");
        assert_eq!(args[at + 1], crate::agent::claude::system_prompt(None));
    }

    #[test]
    fn with_nothing_chosen_the_options_show_what_claude_settings_name() {
        let mut translator = ClaudeTranslator::new("claude".into(), Vec::new(), PathBuf::from("."));
        translator.defaults = defaults::Defaults {
            effort: Some("high".into()),
            mode: Some("auto".into()),
            ..Default::default()
        };
        let options = translator.config_options();
        let current = |id: &str| {
            options
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["id"] == id)
                .map(|o| o["currentValue"].clone())
                .unwrap()
        };
        assert_eq!(current("effort"), "high");
        assert_eq!(current("mode"), "auto");
        let args = translator.spec().args;
        assert!(!args
            .iter()
            .any(|a| a == "--effort" || a == "--permission-mode"));
        translator.effort = Some("low".into());
        assert_eq!(translator.config_options()[1]["currentValue"], "low");
    }

    fn mode_values(translator: &ClaudeTranslator) -> Vec<String> {
        let options = translator.config_options();
        let mode = options
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["id"] == "mode")
            .unwrap()
            .clone();
        mode["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|choice| choice["value"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn auto_stays_a_choice_after_leaving_it_when_the_settings_start_there() {
        let mut translator = ClaudeTranslator::new("claude".into(), Vec::new(), PathBuf::from("."));
        translator.defaults = defaults::Defaults {
            mode: Some("auto".into()),
            ..Default::default()
        };
        assert!(mode_values(&translator).contains(&"auto".to_string()));
        translator.mode = Some("plan".into());
        assert!(mode_values(&translator).contains(&"auto".to_string()));
        translator.defaults.auto_mode_off = true;
        assert!(!mode_values(&translator).contains(&"auto".to_string()));
        translator.defaults.mode = None;
        translator.defaults.auto_mode_off = false;
        assert!(!mode_values(&translator).contains(&"auto".to_string()));
    }

    #[test]
    fn the_launch_carries_the_chosen_permission_mode() {
        let mut translator = ClaudeTranslator::new("claude".into(), Vec::new(), PathBuf::from("."));
        assert!(!translator
            .spec()
            .args
            .iter()
            .any(|a| a == "--permission-mode"));
        translator.mode = Some("bypassPermissions".into());
        let args = translator.spec().args;
        assert!(args
            .iter()
            .any(|a| a == "--allow-dangerously-skip-permissions"));
        let at = args.iter().position(|a| a == "--permission-mode").unwrap();
        assert_eq!(args[at + 1], "bypassPermissions");
    }

    #[test]
    fn gateway_and_account_profiles_share_the_same_user_defaults() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("worktree");
        let shared = root.path().join("shared-claude");
        let account = root.path().join("account-profile");
        let gateway = root.path().join("gateway-profile");
        std::fs::create_dir(&cwd).unwrap();
        std::fs::create_dir(&shared).unwrap();
        std::fs::create_dir(&account).unwrap();
        std::fs::create_dir_all(berth_core::claude_profiles::gateway_dir(&gateway)).unwrap();
        std::fs::write(
            shared.join("settings.json"),
            r#"{"effortLevel":"high","permissions":{"defaultMode":"auto"}}"#,
        )
        .unwrap();

        let account_defaults = profile_defaults_from(&cwd, &account, Some(&shared));
        let gateway_defaults = profile_defaults_from(&cwd, &gateway, Some(&shared));
        assert_eq!(account_defaults, gateway_defaults);
        assert_eq!(account_defaults.effort.as_deref(), Some("high"));
        assert_eq!(account_defaults.mode.as_deref(), Some("auto"));
    }
}
