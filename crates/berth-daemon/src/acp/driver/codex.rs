mod items;
mod models;
mod subagents;

use super::blocks::{pieces, Piece};
use super::options::{self, Model};
use super::shape::{self, ALLOW_ALWAYS, ALLOW_ONCE};
use super::translator::{
    run, str_at, text_at, Frame, Outputs, Translator, COMPACT, MCP_STATUS, REWIND,
    SKILLS_CONFIG_WRITE, SKILLS_LIST, STEER, STEER_REJECTED,
};
use super::Driver;
use crate::acp::providers::AcpProvider;
use crate::acp::wire::{Host, LaunchSpec, ProfileLaunch, Wire};
use anyhow::{anyhow, bail, ensure, Result};
use berth_core::host_text;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const NATIVE_ARGS: [&str; 3] = ["app-server", "--listen", "stdio://"];
const DEFAULT_EFFORT: &str = "medium";
const DEFAULT_MODE: &str = "never";
const MODES: [(&str, &str, &str, &str); 4] = [
    (
        "on-request",
        "Ask on request",
        "on-request",
        "workspace-write",
    ),
    (
        "untrusted",
        "Ask unless trusted",
        "untrusted",
        "workspace-write",
    ),
    ("read-only", "Read-only", "on-request", "read-only"),
    ("never", "Full access", "never", "danger-full-access"),
];
const METHOD_NOT_FOUND: i64 = -32601;
const OUTPUT_KEPT: usize = 64 * 1024;
const SILENT_NOTIFICATIONS: [&str; 2] = ["turn/diff/updated", "account/rateLimits/updated"];

pub struct Codex;

impl Driver for Codex {
    fn has_native_skill_catalog(&self) -> bool {
        true
    }

    fn has_native_guidance(&self) -> bool {
        true
    }

    fn open(&self, provider: &AcpProvider, cwd: &Path, host: Arc<dyn Host>) -> Result<Wire> {
        let mut translator = CodexTranslator::new(
            provider.command.clone(),
            provider.args.clone(),
            cwd.to_path_buf(),
        );
        translator.profile_home = berth_core::codex_profiles::home(&provider.id);
        Ok(run(translator, host))
    }
}

enum Open {
    New,
    Resume(String),
    Fork(String),
}

enum Then {
    Initialize(Value),
    Open(Value, Open),
    Opened(Value),
    Prompt(Value, Value),
}

impl Then {
    fn id(&self) -> &Value {
        match self {
            Then::Initialize(id) | Then::Open(id, _) | Then::Opened(id) | Then::Prompt(id, _) => id,
        }
    }
}

enum Pending {
    Initialize(Then),
    Models(Then),
    Thread(Then),
    Turn,
    Steer(Value),
    Mcp(Value),
    Compact(Value),
    Skills(Value),
    Ignore,
}

enum Asked {
    Approval {
        request_id: Value,
        permissions: Option<Value>,
    },
    Question {
        request_id: Value,
        ids: Vec<String>,
    },
}

struct OpenTurn {
    reply: Value,
    id: Option<String>,
    interrupted: bool,
}

struct CodexTranslator {
    command: String,
    extra_args: Vec<String>,
    cwd: PathBuf,
    profile_home: Option<PathBuf>,
    thread: Option<String>,
    rollout_path: Option<String>,
    loaded: bool,
    instructions: Option<String>,
    models: Vec<Model>,
    model: Option<String>,
    effort: Option<String>,
    mode: Option<String>,
    turn: Option<OpenTurn>,
    compacting: Option<Value>,
    pending: HashMap<u64, Pending>,
    asked: HashMap<u64, Asked>,
    calls: HashMap<String, Value>,
    subagents: subagents::Subagents,
    streamed: HashSet<String>,
    output: HashMap<String, String>,
    next_id: u64,
}

fn answer_chunk(id: &str, text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "messageId": id,
           "content": {"type": "text", "text": text}})
}

fn usage_update(usage: &Value) -> Option<Value> {
    let used = usage["last"]["totalTokens"]
        .as_u64()
        .filter(|used| *used > 0)?;
    let size = usage["modelContextWindow"]
        .as_u64()
        .filter(|size| *size > 0)?;
    Some(json!({"sessionUpdate": "usage_update", "used": used, "size": size}))
}

fn keep_tail(text: &mut String) {
    if text.len() > OUTPUT_KEPT {
        let mut cut = text.len() - OUTPUT_KEPT;
        while !text.is_char_boundary(cut) {
            cut += 1;
        }
        text.drain(..cut);
    }
}

impl CodexTranslator {
    fn new(command: String, extra_args: Vec<String>, cwd: PathBuf) -> Self {
        Self {
            command,
            extra_args,
            cwd,
            profile_home: None,
            thread: None,
            rollout_path: None,
            loaded: false,
            instructions: None,
            models: Vec::new(),
            model: None,
            effort: None,
            mode: None,
            turn: None,
            compacting: None,
            pending: HashMap::new(),
            asked: HashMap::new(),
            calls: HashMap::new(),
            subagents: subagents::Subagents::default(),
            streamed: HashSet::new(),
            output: HashMap::new(),
            next_id: 0,
        }
    }

    fn session(&self) -> String {
        self.thread.clone().unwrap_or_default()
    }

    fn current_model(&self) -> Option<&Model> {
        match &self.model {
            Some(value) => self.models.iter().find(|m| &m.value == value),
            None => self.models.first(),
        }
    }

    fn approval_and_sandbox(&self) -> (&'static str, &'static str) {
        let current = self.mode.as_deref().unwrap_or(DEFAULT_MODE);
        MODES
            .iter()
            .find(|(value, ..)| *value == current)
            .map(|(_, _, approval, sandbox)| (*approval, *sandbox))
            .unwrap_or(("never", "danger-full-access"))
    }

    fn config_options(&self) -> Value {
        let model = self.current_model();
        let effort = self
            .effort
            .as_deref()
            .or(model.and_then(|m| m.default_effort.as_deref()))
            .unwrap_or(DEFAULT_EFFORT);
        let value = model.map(|m| m.value.as_str()).unwrap_or_default();
        let mut opts = options::config_options(&self.models, value, effort);
        if let Value::Array(list) = &mut opts {
            let current_mode = self.mode.as_deref().unwrap_or(DEFAULT_MODE);
            list.push(json!({
                "id": "mode",
                "name": "Permissions",
                "category": "mode",
                "type": "select",
                "currentValue": current_mode,
                "options": MODES.iter().map(|(v, label, ..)| json!({"value": v, "name": label})).collect::<Vec<_>>(),
            }));
        }
        opts
    }

    fn capabilities(&self) -> Value {
        let images = self.models.first().is_none_or(|model| model.images);
        json!({
            "protocolVersion": 1,
            "agentCapabilities": {
                "sessionCapabilities": {"resume": {}},
                "promptCapabilities": {"image": images, "embeddedContext": true},
                "_meta": {"berth": {"rewind": true, "steer": true, "mcp": "list", "compact": true}},
            },
            "authMethods": [],
        })
    }

    fn call(
        &mut self,
        out: &mut Outputs,
        method: &str,
        params: Value,
        then: Pending,
    ) -> Result<()> {
        self.next_id += 1;
        out.send_native(&json!({"id": self.next_id, "method": method, "params": params}))?;
        self.pending.insert(self.next_id, then);
        Ok(())
    }

    fn answer(&mut self, out: &mut Outputs, id: Value, result: Value) -> Result<()> {
        out.send_native(&json!({"id": id, "result": result}))
    }

    fn forget_native(&mut self, out: &mut Outputs) {
        if let Some(parent) = self.thread.as_deref() {
            self.subagents.stop_all(|update| out.update(parent, update));
        }
        self.subagents = subagents::Subagents::default();
        self.loaded = false;
        self.pending.clear();
        self.asked.clear();
        self.calls.clear();
        self.streamed.clear();
        self.output.clear();
    }

    fn start(&mut self, then: Then, out: &mut Outputs) -> Result<()> {
        let mut args: Vec<String> = NATIVE_ARGS.iter().map(|arg| arg.to_string()).collect();
        args.extend(self.extra_args.iter().cloned());
        if self.profile_home.is_some() {
            args.extend([
                "-c".to_owned(),
                berth_core::codex_profiles::FILE_AUTH_ARG.to_owned(),
            ]);
        }
        out.start_native(LaunchSpec {
            program: self.command.clone(),
            args,
            cwd: self.cwd.clone(),
            env: Vec::new(),
            profile: self.profile_home.clone().map(ProfileLaunch::Codex),
            shell_env_args: Some(crate::codex_server::shell_env_args),
        })?;
        self.forget_native(out);
        let params = json!({
            "clientInfo": {"name": "berth", "title": "Berth", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": {"experimentalApi": true, "optOutNotificationMethods": SILENT_NOTIFICATIONS},
        });
        self.call(out, "initialize", params, Pending::Initialize(then))
    }

    fn run(&mut self, then: Then, out: &mut Outputs) {
        let id = then.id().clone();
        let result = if out.native_running() {
            self.proceed(then, out)
        } else {
            self.start(then, out)
        };
        if let Err(error) = result {
            self.reject(id, &error, out);
        }
    }

    fn reject(&mut self, id: Value, error: &anyhow::Error, out: &mut Outputs) {
        if self.turn.as_ref().is_some_and(|turn| turn.reply == id) {
            self.turn = None;
        }
        out.fail_error(id, error);
    }

    fn thread_params(&self) -> Value {
        let (approval, sandbox) = self.approval_and_sandbox();
        let mut params = json!({
            "cwd": self.cwd,
            "approvalPolicy": approval,
            "sandbox": sandbox,
        });
        let guidance = crate::guidance::cli_guidance();
        let instructions = match &self.instructions {
            Some(extra) => format!("{extra}\n\n{guidance}"),
            None => guidance.to_string(),
        };
        params["developerInstructions"] = json!(instructions);
        params
    }

    fn proceed(&mut self, then: Then, out: &mut Outputs) -> Result<()> {
        match then {
            Then::Initialize(id) => out.reply(id, self.capabilities()),
            Then::Opened(id) => out.reply(
                id,
                json!({
                    "sessionId": self.session(),
                    "configOptions": self.config_options(),
                    "_meta": {"berth": {"codexRolloutPath": self.rollout_path}},
                }),
            ),
            Then::Open(id, open) => {
                let mut params = self.thread_params();
                let method = match open {
                    Open::New => "thread/start",
                    Open::Resume(thread) => {
                        params["threadId"] = json!(thread);
                        params["excludeTurns"] = json!(true);
                        "thread/resume"
                    }
                    Open::Fork(turn) => {
                        params["threadId"] = json!(self.session());
                        params["lastTurnId"] = json!(turn);
                        params["excludeTurns"] = json!(true);
                        "thread/fork"
                    }
                };
                self.call(out, method, params, Pending::Thread(Then::Opened(id)))?;
            }
            Then::Prompt(id, params) if !self.loaded => {
                let mut open = self.thread_params();
                open["threadId"] = json!(self
                    .thread
                    .clone()
                    .ok_or_else(|| anyhow!("no session is open"))?);
                open["excludeTurns"] = json!(true);
                self.call(
                    out,
                    "thread/resume",
                    open,
                    Pending::Thread(Then::Prompt(id, params)),
                )?;
            }
            Then::Prompt(_, params) => self.begin_turn(&params, out)?,
        }
        Ok(())
    }

    fn prompt_input(&self, params: &Value) -> Result<Vec<Value>> {
        let blocks = params
            .get("prompt")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("the prompt has no blocks"))?;
        let mut input = Vec::new();
        if let Some(skills) = params.pointer("/_meta/berth/skill") {
            // Previous clients sent a single object; prepared turns send an ordered array.
            let skills = skills
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_else(|| std::slice::from_ref(skills));
            for skill in skills {
                if let (Some(name), Some(path)) = (
                    skill.get("name").and_then(Value::as_str),
                    skill.get("path").and_then(Value::as_str),
                ) {
                    input.push(json!({"type": "skill", "name": name, "path": path}));
                }
            }
        }
        let mut images = false;
        for piece in pieces(blocks) {
            match piece {
                Piece::Text(text) => {
                    if !text.is_empty() || input.is_empty() {
                        input.push(json!({"type": "text", "text": text}));
                    }
                }
                Piece::Image { mime, data } => {
                    images = true;
                    input.push(
                        json!({"type": "image", "url": format!("data:{mime};base64,{data}")}),
                    );
                }
            }
        }
        ensure!(!input.is_empty(), "the prompt is empty");
        if let Some(model) = self.current_model().filter(|m| images && !m.images) {
            bail!(host_text!(
                "daemon.modelTakesNoImages",
                "{model} takes no images",
                model = model.name
            ));
        }
        Ok(input)
    }

    fn begin_turn(&mut self, params: &Value, out: &mut Outputs) -> Result<()> {
        let input = self.prompt_input(params)?;
        let (approval, sandbox) = self.approval_and_sandbox();
        let mut turn = json!({
            "threadId": self.session(),
            "input": input,
            "approvalPolicy": approval,
            "sandboxPolicy": sandbox_policy(sandbox),
        });
        if let Some(model) = &self.model {
            turn["model"] = json!(model);
        }
        if let Some(effort) = &self.effort {
            turn["effort"] = json!(effort);
        }
        self.call(out, "turn/start", turn, Pending::Turn)
    }

    fn interrupt(&mut self, out: &mut Outputs) -> Result<()> {
        let Some(turn) = self.turn.as_mut() else {
            return Ok(());
        };
        turn.interrupted = true;
        let Some(id) = turn.id.clone() else {
            return Ok(());
        };
        let params = json!({"threadId": self.session(), "turnId": id});
        self.call(out, "turn/interrupt", params, Pending::Ignore)
    }

    fn request(
        &mut self,
        id: Value,
        method: &str,
        params: &Value,
        out: &mut Outputs,
    ) -> Result<()> {
        match method {
            "initialize" => self.run(Then::Initialize(id), out),
            "session/new" | "session/resume" => {
                self.instructions = params
                    .pointer("/_meta/berth/instructions")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let open = match method {
                    "session/new" => Open::New,
                    _ => {
                        let thread = text_at(params, "sessionId");
                        ensure!(!thread.is_empty(), "the session id is missing");
                        Open::Resume(thread.to_string())
                    }
                };
                self.run(Then::Open(id, open), out);
            }
            "session/set_config_option" => {
                self.set_option(text_at(params, "configId"), text_at(params, "value"))?;
                out.reply(id, json!({"configOptions": self.config_options()}));
            }
            "session/prompt" => {
                ensure!(
                    self.turn.is_none() && self.compacting.is_none(),
                    "a turn is already open"
                );
                self.turn = Some(OpenTurn {
                    reply: id.clone(),
                    id: None,
                    interrupted: false,
                });
                self.run(Then::Prompt(id, params.clone()), out);
            }
            STEER => {
                let Some(turn_id) = self
                    .turn
                    .as_ref()
                    .filter(|turn| !turn.interrupted)
                    .and_then(|turn| turn.id.as_deref())
                else {
                    out.fail_with(id, STEER_REJECTED, "no turn is ready for steering");
                    return Ok(());
                };
                let input = self.prompt_input(params)?;
                let steer = json!({
                    "threadId": self.session(),
                    "expectedTurnId": turn_id,
                    "input": input,
                });
                self.call(out, "turn/steer", steer, Pending::Steer(id))?;
            }
            REWIND => {
                ensure!(
                    self.turn.is_none() && self.compacting.is_none(),
                    "a turn is open"
                );
                let open = match str_at(params, "to") {
                    Some(turn) => Open::Fork(turn.to_string()),
                    None => Open::New,
                };
                self.run(Then::Open(id, open), out);
            }
            MCP_STATUS => {
                let params = json!({"threadId": self.thread});
                self.call(out, "mcpServerStatus/list", params, Pending::Mcp(id))?;
            }
            COMPACT => {
                ensure!(self.turn.is_none(), "a turn is open");
                ensure!(self.compacting.is_none(), "compaction is already running");
                let thread = self
                    .thread
                    .clone()
                    .filter(|t| !t.is_empty())
                    .ok_or_else(|| anyhow!("no conversation history to compact"))?;
                self.compacting = Some(id.clone());
                if let Err(err) = self.call(
                    out,
                    "thread/compact/start",
                    json!({"threadId": thread}),
                    Pending::Compact(id),
                ) {
                    self.compacting = None;
                    return Err(err);
                }
            }
            SKILLS_LIST => {
                self.call(
                    out,
                    "skills/list",
                    json!({"cwds": [self.cwd], "forceReload": true}),
                    Pending::Skills(id),
                )?;
            }
            SKILLS_CONFIG_WRITE => {
                self.call(
                    out,
                    "skills/config/write",
                    params.clone(),
                    Pending::Skills(id),
                )?;
            }
            other => bail!("{other} is not supported"),
        }
        Ok(())
    }

    fn set_option(&mut self, id: &str, value: &str) -> Result<()> {
        ensure!(!value.is_empty(), "the value is missing");
        match id {
            "model" => {
                let model = self.models.iter().find(|m| m.value == value);
                let model = model.ok_or_else(|| anyhow!("no model `{value}`"))?;
                if self
                    .effort
                    .as_ref()
                    .is_some_and(|e| !model.efforts.contains(e))
                {
                    self.effort = None;
                }
                self.model = Some(value.to_string());
            }
            "effort" => {
                let supported = self
                    .current_model()
                    .is_some_and(|m| m.efforts.iter().any(|e| e == value));
                ensure!(supported, "the model has no effort `{value}`");
                self.effort = Some(value.to_string());
            }
            "mode" => {
                let supported = MODES.iter().any(|(v, ..)| *v == value);
                ensure!(supported, "unknown permissions mode `{value}`");
                self.mode = Some(value.to_string());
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
            Asked::Approval {
                request_id,
                permissions,
            } => {
                let option = answer.pointer("/outcome/optionId").and_then(Value::as_str);
                let reply = match permissions {
                    None => {
                        let decision = match option {
                            Some(ALLOW_ONCE) => "accept",
                            Some(ALLOW_ALWAYS) => "acceptForSession",
                            _ => "decline",
                        };
                        json!({"decision": decision})
                    }
                    Some(requested) => match option {
                        Some(ALLOW_ONCE) => json!({"permissions": requested, "scope": "turn"}),
                        Some(ALLOW_ALWAYS) => json!({"permissions": requested, "scope": "session"}),
                        _ => json!({"permissions": {}}),
                    },
                };
                (request_id, reply)
            }
            Asked::Question { request_id, ids } => {
                let mut answers = serde_json::Map::new();
                if text_at(&answer, "action") == "accept" {
                    for (index, id) in ids.iter().enumerate() {
                        if let Some(values) = shape::answer_values(&answer["content"], index) {
                            answers.insert(id.clone(), json!({"answers": values}));
                        }
                    }
                }
                (request_id, json!({"answers": answers}))
            }
        };
        self.answer(out, request_id, reply)
    }

    fn response(
        &mut self,
        id: Value,
        outcome: Result<Value, String>,
        out: &mut Outputs,
    ) -> Result<()> {
        let Some(pending) = id.as_u64().and_then(|id| self.pending.remove(&id)) else {
            return Ok(());
        };
        let result = match outcome {
            Ok(result) => result,
            Err(message) => {
                if let Pending::Steer(id) = pending {
                    out.fail_with(id, STEER_REJECTED, &message);
                } else {
                    self.failed(pending, &message, out);
                }
                return Ok(());
            }
        };
        match pending {
            Pending::Initialize(then) => {
                out.send_native(&json!({"method": "initialized"}))?;
                if self.models.is_empty() {
                    return self.call(out, "model/list", json!({}), Pending::Models(then));
                }
                self.resume(then, out);
            }
            Pending::Models(then) => {
                self.models = models::listed(&result);
                self.resume(then, out);
            }
            Pending::Thread(then) => {
                let thread = &result["thread"];
                self.thread = str_at(thread, "id").map(str::to_string);
                self.rollout_path = str_at(thread, "path").map(str::to_string);
                self.loaded = true;
                if self.model.is_none() {
                    self.model = str_at(&result, "model").map(str::to_string);
                }
                if self.effort.is_none() {
                    self.effort = str_at(&result, "reasoningEffort").map(str::to_string);
                }
                self.resume(then, out);
            }
            Pending::Turn => {
                let id = str_at(&result["turn"], "id").map(str::to_string);
                let interrupted = self.turn.as_mut().is_some_and(|turn| {
                    turn.id = id;
                    turn.interrupted
                });
                if interrupted {
                    self.interrupt(out)?;
                }
            }
            Pending::Steer(id) => out.reply(id, json!({})),
            Pending::Mcp(id) => {
                let servers: Vec<Value> = result["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| json!({"name": s["name"], "status": s["runtimeStatus"]}))
                    .collect();
                out.reply(id, json!({"servers": servers}));
            }
            Pending::Compact(id) => {
                // Completion can arrive before the native start acknowledgement.
                if self.compacting.as_ref() == Some(&id) {
                    out.update(
                        &self.session(),
                        json!({"sessionUpdate": "compact_progress", "status": "compacting"}),
                    );
                }
            }
            Pending::Skills(id) => {
                out.reply(id, result);
            }
            Pending::Ignore => {}
        }
        Ok(())
    }

    fn resume(&mut self, then: Then, out: &mut Outputs) {
        let id = then.id().clone();
        if let Err(error) = self.proceed(then, out) {
            self.reject(id, &error, out);
        }
    }

    fn failed(&mut self, pending: Pending, message: &str, out: &mut Outputs) {
        match pending {
            Pending::Initialize(then) | Pending::Models(then) | Pending::Thread(then) => self
                .reject(
                    then.id().clone(),
                    &anyhow::Error::msg(message.to_string()),
                    out,
                ),
            Pending::Turn => {
                if let Some(turn) = self.turn.take() {
                    out.fail(turn.reply, message);
                }
            }
            Pending::Compact(id) => {
                if self.compacting.as_ref() == Some(&id) {
                    self.compacting = None;
                    out.fail(id, message);
                }
            }
            Pending::Steer(id) | Pending::Mcp(id) | Pending::Skills(id) => out.fail(id, message),
            Pending::Ignore => {}
        }
    }

    fn server_request(
        &mut self,
        id: Value,
        method: &str,
        params: &Value,
        out: &mut Outputs,
    ) -> Result<()> {
        let session = self.session();
        let (ask, asked) = match method {
            items::COMMAND_APPROVAL | items::FILE_APPROVAL | items::PERMISSIONS_APPROVAL => {
                let call = match self.calls.get(text_at(params, "itemId")) {
                    Some(call) => items::pending(call),
                    None => items::requested(method, params),
                };
                let ask = out.ask(
                    "session/request_permission",
                    json!({
                        "sessionId": session,
                        "toolCall": call,
                        "options": shape::permission_options(true),
                    }),
                );
                let permissions =
                    (method == items::PERMISSIONS_APPROVAL).then(|| params["permissions"].clone());
                (
                    ask,
                    Asked::Approval {
                        request_id: id,
                        permissions,
                    },
                )
            }
            "item/tool/requestUserInput" => {
                let questions = params
                    .get("questions")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let ids = questions
                    .iter()
                    .map(|q| text_at(q, "id").to_string())
                    .collect();
                let ask = out.ask(
                    "elicitation/create",
                    shape::elicitation_params(&questions, "Codex has a question"),
                );
                (
                    ask,
                    Asked::Question {
                        request_id: id,
                        ids,
                    },
                )
            }
            _ => {
                return out.send_native(&json!({
                    "id": id,
                    "error": {"code": METHOD_NOT_FOUND, "message": "not supported"},
                }));
            }
        };
        self.asked.insert(ask, asked);
        Ok(())
    }

    fn notification(&mut self, method: &str, params: &Value, out: &mut Outputs) {
        if let Some(parent) = self.thread.as_deref() {
            self.subagents
                .observe(parent, method, params, |update| out.update(parent, update));
        }
        let thread = str_at(params, "threadId");
        if thread.is_some() && thread != self.thread.as_deref() {
            return;
        }
        let session = self.session();
        let item_id = text_at(params, "itemId");
        match method {
            "item/agentMessage/delta" => {
                self.streamed.insert(item_id.to_string());
                out.update(&session, answer_chunk(item_id, text_at(params, "delta")));
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                self.streamed.insert(item_id.to_string());
                out.chunk(&session, "agent_thought_chunk", text_at(params, "delta"));
            }
            "item/reasoning/summaryPartAdded" if params["summaryIndex"].as_u64() > Some(0) => {
                out.chunk(&session, "agent_thought_chunk", "\n\n");
            }
            "item/commandExecution/outputDelta" => {
                let text = self.output.entry(item_id.to_string()).or_default();
                text.push_str(text_at(params, "delta"));
                keep_tail(text);
                let update = shape::tool_update(item_id, "in_progress", text);
                out.update(&session, update);
            }
            "item/started" => {
                if text_at(&params["item"], "type") == "contextCompaction" {
                    out.update(
                        &session,
                        json!({"sessionUpdate": "compact_progress", "status": "compacting"}),
                    );
                } else if let Some(call) = items::started(&params["item"]) {
                    self.calls
                        .insert(text_at(&params["item"], "id").to_string(), call.clone());
                    out.update(&session, call);
                }
            }
            "item/completed" => {
                if text_at(&params["item"], "type") == "contextCompaction" {
                    if let Some(reply) = self.compacting.take() {
                        out.reply(
                            reply,
                            json!({"compacted": true, "evidence": "contextCompaction"}),
                        );
                    }
                } else {
                    self.item_completed(&params["item"], &session, out);
                }
            }
            "thread/compacted" => {
                if let Some(reply) = self.compacting.take() {
                    out.reply(
                        reply,
                        json!({"compacted": true, "evidence": "thread/compacted"}),
                    );
                }
            }
            "turn/plan/updated" => out.update(&session, items::plan(params)),
            "thread/tokenUsage/updated" => {
                if let Some(update) = usage_update(&params["tokenUsage"]) {
                    out.update(&session, update);
                }
            }
            "thread/name/updated" => {
                if let Some(title) = str_at(params, "threadName") {
                    out.update(
                        &session,
                        json!({"sessionUpdate": "session_info_update", "title": title}),
                    );
                }
            }
            "turn/started" => {
                if let Some(turn) = self.turn.as_mut().filter(|turn| turn.id.is_none()) {
                    turn.id = str_at(&params["turn"], "id").map(str::to_string);
                }
            }
            "error" if params["willRetry"].as_bool() == Some(true) => {
                let active = self.turn.as_ref().is_some_and(|turn| {
                    !turn.interrupted
                        && str_at(params, "turnId").is_none_or(|id| turn.id.as_deref() == Some(id))
                });
                if active {
                    let error = &params["error"];
                    out.update(
                        &session,
                        crate::acp::provider_notice::retry_update(
                            error_http_status(error),
                            text_at(error, "message"),
                        ),
                    );
                }
            }
            "turn/completed" => self.turn_completed(&params["turn"], out),
            _ => {}
        }
    }

    fn item_completed(&mut self, item: &Value, session: &str, out: &mut Outputs) {
        let id = text_at(item, "id");
        let silent = self.streamed.contains(id);
        match text_at(item, "type") {
            "agentMessage" if !silent => {
                out.update(session, answer_chunk(id, text_at(item, "text")))
            }
            "reasoning" if !silent => {
                let summary = item.get("summary").and_then(Value::as_array);
                let text: Vec<&str> = summary
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                if !text.is_empty() {
                    out.chunk(session, "agent_thought_chunk", &text.join("\n\n"));
                }
            }
            _ => {
                let streamed = self.output.get(id).map(String::as_str);
                if let Some(update) = items::finished(item, streamed) {
                    out.update(session, update);
                }
            }
        }
    }

    fn turn_completed(&mut self, turn: &Value, out: &mut Outputs) {
        self.calls.clear();
        self.streamed.clear();
        self.output.clear();
        let Some(open) = self.turn.take() else {
            return;
        };
        let status = text_at(turn, "status");
        if open.interrupted || status == "interrupted" {
            out.reply(open.reply, json!({"stopReason": "cancelled"}));
        } else if status == "failed" {
            let error = &turn["error"];
            let message = str_at(error, "message").unwrap_or("the turn failed");
            if let Some(status) =
                error_http_status(error).and_then(|status| i64::try_from(status).ok())
            {
                out.fail_with(open.reply, status, message);
            } else {
                out.fail(open.reply, message);
            }
        } else {
            out.reply(
                open.reply,
                json!({
                    "stopReason": "end_turn",
                    "_meta": {"berth": {"rewindPoint": str_at(turn, "id")}},
                }),
            );
        }
    }
}

fn sandbox_policy(sandbox: &str) -> Value {
    match sandbox {
        "danger-full-access" => json!({"type": "dangerFullAccess"}),
        "read-only" => json!({"type": "readOnly", "networkAccess": false}),
        _ => json!({
            "type": "workspaceWrite",
            "writableRoots": [],
            "networkAccess": false,
            "excludeTmpdirEnvVar": false,
            "excludeSlashTmp": false,
        }),
    }
}

fn error_http_status(error: &Value) -> Option<u64> {
    error["httpStatusCode"].as_u64().or_else(|| {
        error["codexErrorInfo"]
            .as_object()?
            .values()
            .find_map(|detail| detail["httpStatusCode"].as_u64())
    })
}

impl Translator for CodexTranslator {
    fn on_berth(&mut self, frame: Frame, out: &mut Outputs) -> Result<()> {
        match frame {
            Frame::Request { id, method, params } => self.request(id, &method, &params, out),
            Frame::Notification { method, .. } => {
                if method == "session/cancel" {
                    self.interrupt(out)?;
                }
                Ok(())
            }
            Frame::Response { id, outcome } => self.answered(id, outcome, out),
        }
    }

    fn on_native(&mut self, line: &str, out: &mut Outputs) -> Result<()> {
        match Frame::parse(line) {
            Some(Frame::Response { id, outcome }) => self.response(id, outcome, out),
            Some(Frame::Request { id, method, params }) => {
                self.server_request(id, &method, &params, out)
            }
            Some(Frame::Notification { method, params }) => {
                self.notification(&method, &params, out);
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn native_exited(&mut self, code: Option<i32>, out: &mut Outputs) -> Result<()> {
        let code = code.map(|c| format!(" with code {c}")).unwrap_or_default();
        let reason = format!("codex exited{code}\n{}", out.failure_tail());
        let pending: Vec<Pending> = self.pending.drain().map(|(_, pending)| pending).collect();
        for pending in pending {
            self.failed(pending, reason.trim(), out);
        }
        if let Some(turn) = self.turn.take() {
            out.fail(turn.reply, reason.trim());
        }
        if let Some(compact) = self.compacting.take() {
            out.fail(compact, reason.trim());
        }
        self.forget_native(out);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_option_is_exposed_and_updates_approval_and_sandbox() {
        let mut t = CodexTranslator::new("codex".into(), Vec::new(), PathBuf::from("."));
        let opts = t.config_options();
        let mode = opts
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["category"] == "mode")
            .expect("mode config option");
        assert_eq!(mode["currentValue"], "never");
        assert_eq!(t.approval_and_sandbox(), ("never", "danger-full-access"));
        assert_eq!(
            sandbox_policy("danger-full-access"),
            json!({"type": "dangerFullAccess"})
        );

        t.set_option("mode", "read-only").unwrap();
        assert_eq!(t.approval_and_sandbox(), ("on-request", "read-only"));

        t.set_option("mode", "on-request").unwrap();
        assert_eq!(t.approval_and_sandbox(), ("on-request", "workspace-write"));

        t.set_option("mode", "never").unwrap();
        assert_eq!(t.approval_and_sandbox(), ("never", "danger-full-access"));

        assert!(t.set_option("mode", "bogus").is_err());
        assert_eq!(t.approval_and_sandbox(), ("never", "danger-full-access"));
    }

    #[test]
    fn switching_model_refreshes_effort_choices_and_drops_unsupported_effort() {
        let mut t = CodexTranslator::new("codex".into(), Vec::new(), PathBuf::from("."));
        t.models = vec![
            Model {
                value: "gpt-5".into(),
                name: "GPT-5".into(),
                description: None,
                efforts: vec!["low".into(), "high".into(), "xhigh".into()],
                default_effort: Some("high".into()),
                images: true,
            },
            Model {
                value: "gpt-mini".into(),
                name: "GPT Mini".into(),
                description: None,
                efforts: vec!["low".into(), "medium".into()],
                default_effort: Some("low".into()),
                images: true,
            },
        ];
        t.set_option("model", "gpt-5").unwrap();
        t.set_option("effort", "xhigh").unwrap();
        assert_eq!(t.effort.as_deref(), Some("xhigh"));

        t.set_option("model", "gpt-mini").unwrap();
        assert_eq!(t.effort, None);
        let opts = t.config_options();
        let effort = opts
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["category"] == "thought_level")
            .expect("effort option");
        let values: Vec<&str> = effort["options"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["value"].as_str())
            .collect();
        assert_eq!(values, vec!["low", "medium"]);
    }

    #[test]
    fn thread_params_include_cli_guidance_and_preserve_extra_instructions() {
        let mut t = CodexTranslator::new("codex".into(), Vec::new(), PathBuf::from("."));
        assert_eq!(
            t.thread_params()["developerInstructions"],
            json!(crate::guidance::CLI_GUIDANCE)
        );
        t.instructions = Some("Role rules".into());
        assert_eq!(
            t.thread_params()["developerInstructions"],
            json!(format!("Role rules\n\n{}", crate::guidance::CLI_GUIDANCE))
        );
    }
}
