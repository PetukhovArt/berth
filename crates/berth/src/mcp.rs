use crate::channel;
use crate::client::runtime;
use crate::resume;
use crate::sessions;
use crate::start::{self, parse_agent_kind, StartRequest};
use crate::transcripts::{
    self, parse_searchable_kind, SearchRequest, TranscriptRequest, SEARCHABLE_KINDS,
};
use anyhow::Result;
use berth_core::tracker::TrackerCall;
use berth_core::{AgentKind, EntryKind};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

mod operations;
use operations::Operation;

const DEFAULT_PROTOCOL: &str = "2025-06-18";

trait Backend {
    fn operate(&self, op: Operation) -> Result<Value>;
    fn sessions(&self, filters: sessions::Filters, only_attention: bool) -> Result<Value>;
    fn send(&self, session: &str, text: &str, submit: bool) -> Result<Value>;
    fn notes(&self, session: Option<&str>) -> Result<Value>;
    fn post(
        &self,
        text: &str,
        kind: EntryKind,
        options: Vec<String>,
        channel: Option<String>,
    ) -> Result<Value>;
    fn start(&self, req: &StartRequest) -> Result<Value>;
    fn resume(
        &self,
        session: &str,
        prompt: Option<&str>,
        dir: Option<&str>,
        project: Option<&str>,
    ) -> Result<Value>;
    fn overlaps(&self, session: Option<&str>) -> Result<Value>;
    fn tracker(&self, call: &TrackerCall) -> Result<Value>;
    fn search(&self, req: &SearchRequest) -> Result<Value>;
    fn transcript(&self, req: &TranscriptRequest) -> Result<Value>;
}

struct Daemon {
    rt: tokio::runtime::Runtime,
}

impl Backend for Daemon {
    fn operate(&self, op: Operation) -> Result<Value> {
        self.rt.block_on(op.execute())
    }

    fn sessions(&self, filters: sessions::Filters, only_attention: bool) -> Result<Value> {
        if only_attention {
            self.rt.block_on(sessions::list(false, true))
        } else {
            self.rt.block_on(filters.query())
        }
    }

    fn send(&self, session: &str, text: &str, submit: bool) -> Result<Value> {
        self.rt.block_on(sessions::send(session, text, submit))
    }

    fn notes(&self, session: Option<&str>) -> Result<Value> {
        self.rt.block_on(sessions::task_note(session))
    }

    fn post(
        &self,
        text: &str,
        kind: EntryKind,
        options: Vec<String>,
        channel: Option<String>,
    ) -> Result<Value> {
        self.rt.block_on(channel::post_entry(
            channel,
            kind,
            text.to_string(),
            options,
        ))
    }

    fn start(&self, req: &StartRequest) -> Result<Value> {
        self.rt.block_on(start::start(req))
    }

    fn resume(
        &self,
        session: &str,
        prompt: Option<&str>,
        dir: Option<&str>,
        project: Option<&str>,
    ) -> Result<Value> {
        self.rt
            .block_on(resume::resume(session, prompt, dir, project))
    }

    fn overlaps(&self, session: Option<&str>) -> Result<Value> {
        self.rt.block_on(sessions::overlaps(session))
    }

    fn tracker(&self, call: &TrackerCall) -> Result<Value> {
        crate::tracker::send(call, None)
    }

    fn search(&self, req: &SearchRequest) -> Result<Value> {
        transcripts::search(req)
    }

    fn transcript(&self, req: &TranscriptRequest) -> Result<Value> {
        self.rt.block_on(transcripts::read(req))
    }
}

fn tool_list() -> Value {
    let kinds: Vec<&str> = AgentKind::NATIVE.iter().map(|k| k.as_str()).collect();
    let searchable_kinds: Vec<&str> = SEARCHABLE_KINDS.iter().map(|k| k.as_str()).collect();
    let mut list = json!([
        {
            "name": "berth_sessions",
            "description": "List the Berth sessions (agents) as JSON: id, name, status, attention, alive, kind, workspace, project, branch and path.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "all": { "type": "boolean", "description": "Include ended and archived sessions" },
                    "project": {"type":"string"},
                    "profile": {"type":"string"},
                    "kind": {"type":"string"},
                    "status": {"type":"string","description":"idle, closed, archived or an exact agent status"}
                }
            }
        },
        {
            "name": "berth_attention",
            "description": "List the sessions that need a person: waiting on a permission or question, or finished a turn nobody has read.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "berth_send",
            "description": "Type a message into a running session, for example another agent of the same task, and press Enter. Does not wait for the answer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session": { "type": "string", "description": "Session id, unique id prefix or exact name" },
                    "text": { "type": "string", "description": "The message" },
                    "submit": { "type": "boolean", "description": "Press Enter after the message (default true)" }
                },
                "required": ["session", "text"]
            }
        },
        {
            "name": "berth_notes",
            "description": "Read the Task note of a session's worktree: a decision or caveat the user attached to the task. Defaults to the calling session.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session": { "type": "string", "description": "Session id, unique id prefix or exact name (default: this session)" }
                }
            }
        },
        {
            "name": "berth_post",
            "description": "Post to the Channel of this session's worktree for the people on the task. Use kind question or approval when you need a person: the answer arrives later as your next prompt, and you are not blocked. Use result when the task is done. Berth posts a summary after each turn on its own.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "The post, or the question to ask" },
                    "kind": { "type": "string", "enum": ["summary", "question", "result", "approval"], "description": "Default summary" },
                    "options": { "type": "array", "items": { "type": "string" }, "description": "Answers to pick from, for a question or approval; an approval with none offers Approve and Reject" },
                    "channel": { "type": "string", "description": "Channel key (default: the key of this session's branch)" }
                },
                "required": ["text"]
            }
        },
        {
            "name": "berth_start",
            "description": "Start a new Berth session (an Agent) in a project on this machine, opening on the given task as its Starting Prompt, and return its row with the id. It runs in the project's Root Worktree, or in the worktree of `worktree` (a branch), which is created with its branch when there is none. Does not wait for the answer: follow it with berth_sessions or berth_send.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string", "description": "Project name as Berth shows it, its repo directory or one of its worktree directories" },
                    "profile": {"type":"string","description":"Chat profile id or unique name from berth_profiles"},
                    "prompt": { "type": "string", "description": "The task the session starts on" },
                    "worktree": { "type": "string", "description": "Branch whose worktree the session runs in; created with the branch when there is none (default: the Root Worktree)" },
                    "base": { "type": "string", "description": "Start point of a new worktree branch (default: worktree_base in the config, else develop, main or master)" },
                    "kind": { "type": "string", "enum": kinds, "description": "Agent CLI (default: the calling session's, else the default one)" },
                    "model": { "type": "string", "description": "Model the agent starts with (default: the agent's own)" },
                    "effort": { "type": "string", "description": "Reasoning effort the agent starts with (default: the agent's own)" },
                    "chat": { "type": "boolean", "description": "Start a chat session (deprecated; use `backend`: \"chat\" or \"terminal\")" },
                    "backend": { "type": "string", "enum": ["chat", "terminal"], "description": "Launch backend (default: daemon policy, chat for built-in providers)" },
                    "name": { "type": "string", "description": "Session title (default: agent-N, retitled by the agent on its first prompt)" },
                    "definition": { "type": "string", "description": "Start from an Agent Definition, such as personal/reviewer or org/fixer, which sets the harness, model and effort; not with kind, model, effort or chat" },
                    "access": { "type": "string", "description": "Who pays for the session: a Model Account's name or personal (default: the Workspace's default); not with definition" },
                    "write": { "type": "array", "items": { "type": "string" }, "description": "Other Projects of the same Workspace the session writes to: each gets a worktree on the `worktree` branch in the session's folder; not with base" },
                    "read": { "type": "array", "items": { "type": "string" }, "description": "Projects of the same Workspace the session reads: the shared read-only checkout of each one's base branch, linked into the session's folder; not with base" }
                },
                "required": ["project", "prompt"]
            }
        },
        {
            "name": "berth_resume",
            "description": "Continue a Berth session that has ended or been archived, resuming its conversation, or continue an agent CLI conversation Berth's Search knows in the worktree of its folder; with a prompt, type it in as the next prompt once the session is back. A running session is not restarted: it only gets the prompt. Returns the session's row with the id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session": { "type": "string", "description": "Session id, unique id prefix or exact name (ended and archived included), or an agent conversation id" },
                    "prompt": { "type": "string", "description": "The next prompt (default: none, the session only comes back)" },
                    "dir": { "type": "string", "description": "Worktree or repo directory to resume an indexed conversation in (overrides or supplies a missing folder)" },
                    "project": { "type": "string", "description": "Project name, repo directory or worktree directory to resume an indexed conversation in" }
                },
                "required": ["session"]
            }
        },
        {
            "name": "berth_tracker",
            "description": "Read and write the issue tracker bound to this session's Workspace, with the user's Connector tokens. `op` is search (query, project?), get (key), create (title, body?, project?, parent?, labels?), comment (key, body), label (key, add?, remove?), link (key, to, kind: parent|blocked_by) or binding. A key is #12 or owner/repo#12; a project outside the binding is refused, and label and comment need the binding's mirror rights.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "op": { "type": "string", "enum": ["search", "get", "create", "comment", "label", "link", "binding"] },
                    "key": { "type": "string" },
                    "to": { "type": "string" },
                    "kind": { "type": "string", "enum": ["parent", "blocked_by"] },
                    "query": { "type": "string" },
                    "project": { "type": "string", "description": "owner/repo" },
                    "title": { "type": "string" },
                    "body": { "type": "string" },
                    "parent": { "type": "string" },
                    "labels": { "type": "array", "items": { "type": "string" } },
                    "add": { "type": "array", "items": { "type": "string" } },
                    "remove": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["op"]
            }
        },
        {
            "name": "berth_overlaps",
            "description": "List the modules (first two directories of a changed path) a session's worktree changed, and the other agents changing the same ones: sessions in other worktrees of the project, and team members' agents on the same task. Defaults to the calling session.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session": { "type": "string", "description": "Session id, unique id prefix or exact name (default: this session)" }
                }
            }
        },
        {
            "name": "berth_search",
            "description": "Search indexed agent conversations across all Agent Kinds, or list recent conversations when query is omitted. Returns JSON with index_ready, indexed, total_files, total and conversations.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Text to search for; omit to list recent conversations" },
                    "kind": { "type": "string", "enum": searchable_kinds, "description": "Filter by Agent Kind" },
                    "cwd": { "type": "string", "description": "Filter to conversations under this directory" },
                    "branch": { "type": "string", "description": "Filter by git branch" },
                    "session": { "type": "string", "description": "Filter by session id or prefix" },
                    "since": { "type": "string", "description": "Only conversations updated within this span, such as 24h or 7d" },
                    "limit": { "type": "integer", "description": "Maximum conversations to return (default 20, max 200)" }
                }
            }
        },
        {
            "name": "berth_transcript",
            "description": "Read a bounded slice of messages from an indexed or live conversation transcript. Use reach to center around a snippet key or before to page older.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session": { "type": "string", "description": "Conversation id, unique id prefix, or Berth session id/name" },
                    "last": {"type":"boolean","description":"Return the latest assistant reply"},
                    "kind": { "type": "string", "enum": searchable_kinds, "description": "Disambiguate by Agent Kind" },
                    "limit": { "type": "integer", "description": "Maximum messages to return (default 50, max 200)" },
                    "reach": { "type": "string", "description": "Center the slice around this message key" },
                    "before": { "type": "string", "description": "Read messages strictly before this message key" }
                },
                "required": ["session"]
            }
        }
    ]);
    list.as_array_mut().unwrap().extend(operations::tools());
    list
}

fn call_tool(backend: &dyn Backend, name: &str, args: &Value) -> Result<Value, String> {
    let doc = match name {
        "berth_sessions" => backend.sessions(
            sessions::Filters {
                all: args["all"].as_bool().unwrap_or(false),
                project: args["project"].as_str().map(String::from),
                profile: args["profile"].as_str().map(String::from),
                kind: args["kind"].as_str().map(String::from),
                status: args["status"].as_str().map(String::from),
                ..Default::default()
            },
            false,
        ),
        "berth_attention" => backend.sessions(Default::default(), true),
        "berth_send" => {
            let session = args["session"].as_str().ok_or("`session` is required")?;
            let text = args["text"].as_str().ok_or("`text` is required")?;
            backend.send(session, text, args["submit"].as_bool().unwrap_or(true))
        }
        "berth_notes" => backend.notes(args["session"].as_str()),
        "berth_overlaps" => backend.overlaps(args["session"].as_str()),
        "berth_post" => {
            let text = args["text"].as_str().ok_or("`text` is required")?;
            let kind = match args["kind"].as_str().unwrap_or("summary") {
                "summary" => EntryKind::Summary,
                "result" => EntryKind::Result,
                "question" => EntryKind::Question,
                "approval" => EntryKind::Approval,
                other => return Err(format!("unknown kind `{other}`")),
            };
            let options = args["options"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|o| o.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            backend.post(
                text,
                kind,
                options,
                args["channel"].as_str().map(str::to_string),
            )
        }
        "berth_start" => {
            let text = |key: &str| args[key].as_str().map(str::to_string);
            let texts = |key: &str| -> Vec<String> {
                args[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            };
            let project = text("project").ok_or("`project` is required")?;
            let prompt = text("prompt").ok_or("`prompt` is required")?;
            let kind = text("kind").map(|k| parse_agent_kind(&k)).transpose()?;
            let backend_choice = match text("backend").as_deref() {
                Some("chat") => Some(berth_core::Backend::Chat),
                Some("terminal") => Some(berth_core::Backend::Terminal),
                Some(other) => {
                    return Err(format!(
                        "unknown backend `{other}` — expected `chat` or `terminal`"
                    ))
                }
                None => args["chat"].as_bool().map(|c| {
                    if c {
                        berth_core::Backend::Chat
                    } else {
                        berth_core::Backend::Terminal
                    }
                }),
            };
            backend.start(&StartRequest {
                creation_source: berth_core::SessionCreationSource::Agent,
                project,
                prompt,
                profile: operations::optional(args, "profile")?,
                worktree: text("worktree"),
                base: text("base"),
                kind,
                model: text("model"),
                effort: text("effort"),
                backend: backend_choice,
                name: text("name"),
                definition: text("definition"),
                access: text("access"),
                write: texts("write"),
                read: texts("read"),
            })
        }
        "berth_resume" => {
            let session = args["session"].as_str().ok_or("`session` is required")?;
            backend.resume(
                session,
                args["prompt"].as_str(),
                args["dir"].as_str(),
                args["project"].as_str(),
            )
        }
        "berth_tracker" => {
            let call: TrackerCall = serde_json::from_value(args.clone())
                .map_err(|e| format!("not a tracker call: {e}"))?;
            if matches!(call, TrackerCall::Bind { .. }) {
                return Err("binding a Workspace is for people: `berth tracker bind`".to_owned());
            }
            backend.tracker(&call)
        }
        "berth_search" => {
            let text = |key: &str| args[key].as_str().map(str::to_string);
            let kind = text("kind")
                .map(|k| parse_searchable_kind(&k))
                .transpose()?;
            let limit = args["limit"]
                .as_u64()
                .map(|n| u32::try_from(n).unwrap_or(u32::MAX));
            backend.search(&SearchRequest {
                query: text("query"),
                kind,
                cwd: text("cwd"),
                branch: text("branch"),
                session: text("session"),
                since: text("since"),
                limit,
            })
        }
        "berth_transcript" => {
            let text = |key: &str| args[key].as_str().map(str::to_string);
            let session = text("session").ok_or("`session` is required")?;
            let kind = text("kind")
                .map(|k| parse_searchable_kind(&k))
                .transpose()?;
            let limit = args["limit"]
                .as_u64()
                .map(|n| u32::try_from(n).unwrap_or(u32::MAX));
            backend.transcript(&TranscriptRequest {
                last: args["last"].as_bool().unwrap_or(false),
                session,
                kind,
                limit,
                reach: text("reach"),
                before: text("before"),
            })
        }
        _ => backend.operate(operations::parse(name, args)?),
    };
    Ok(match doc {
        Ok(doc) => json!({
            "content": [{ "type": "text", "text": doc.to_string() }],
            "isError": doc["ok"] == false,
        }),
        Err(err) => json!({
            "content": [{ "type": "text", "text": json!({ "ok": false, "error": format!("{err:#}") }).to_string() }],
            "isError": true,
        }),
    })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn handle(backend: &dyn Backend, line: &str) -> Option<Value> {
    let Ok(msg) = serde_json::from_str::<Value>(line) else {
        return Some(error(Value::Null, -32700, "parse error"));
    };
    let id = msg.get("id").cloned()?;
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match msg["method"].as_str().unwrap_or("") {
        "initialize" => json!({
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or(DEFAULT_PROTOCOL),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "berth", "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_list() }),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            match call_tool(backend, name, &params["arguments"]) {
                Ok(result) => result,
                Err(message) => return Some(error(id, -32602, &message)),
            }
        }
        other => return Some(error(id, -32601, &format!("method not found: {other}"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn serve(backend: &dyn Backend, input: impl BufRead, mut output: impl Write) -> Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle(backend, line.trim_start_matches('\u{feff}')) {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

pub fn run_mcp() -> Result<()> {
    let backend = Daemon { rt: runtime()? };
    serve(&backend, std::io::stdin().lock(), std::io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    type Posted = (String, EntryKind, Vec<String>, Option<String>);

    #[derive(Default)]
    struct Stub {
        sent: RefCell<Vec<(String, String, bool)>>,
        posted: RefCell<Vec<Posted>>,
        started: RefCell<Vec<StartRequest>>,
        resumed: RefCell<Vec<(String, Option<String>)>>,
        overlaps_of: RefCell<Vec<Option<String>>>,
        searched: RefCell<Vec<SearchRequest>>,
        transcripts: RefCell<Vec<TranscriptRequest>>,
    }

    impl Backend for Stub {
        fn operate(&self, _op: Operation) -> Result<Value> {
            Ok(json!({"ok":true}))
        }

        fn sessions(&self, filters: sessions::Filters, only_attention: bool) -> Result<Value> {
            let all = filters.all;
            Ok(json!({ "ok": true, "sessions": [], "all": all, "attention": only_attention }))
        }

        fn send(&self, session: &str, text: &str, submit: bool) -> Result<Value> {
            if session == "gone" {
                anyhow::bail!("no session matches `gone`");
            }
            self.sent
                .borrow_mut()
                .push((session.into(), text.into(), submit));
            Ok(json!({ "ok": true, "session": { "id": "a1", "name": session } }))
        }

        fn notes(&self, session: Option<&str>) -> Result<Value> {
            Ok(json!({ "ok": true, "session": session, "note": "keep v2" }))
        }

        fn post(
            &self,
            text: &str,
            kind: EntryKind,
            options: Vec<String>,
            channel: Option<String>,
        ) -> Result<Value> {
            self.posted
                .borrow_mut()
                .push((text.into(), kind, options, channel));
            Ok(json!({ "ok": true }))
        }

        fn start(&self, req: &StartRequest) -> Result<Value> {
            self.started.borrow_mut().push(req.clone());
            Ok(json!({ "ok": true, "session": { "id": "a9" }, "worktree_created": true }))
        }

        fn resume(
            &self,
            session: &str,
            prompt: Option<&str>,
            _dir: Option<&str>,
            _project: Option<&str>,
        ) -> Result<Value> {
            self.resumed
                .borrow_mut()
                .push((session.into(), prompt.map(str::to_string)));
            Ok(json!({ "ok": true, "session": { "id": session }, "resumed": true }))
        }

        fn tracker(&self, call: &TrackerCall) -> Result<Value> {
            Ok(json!(call))
        }

        fn overlaps(&self, session: Option<&str>) -> Result<Value> {
            self.overlaps_of
                .borrow_mut()
                .push(session.map(str::to_string));
            Ok(json!({ "ok": true, "touched": ["src/a"], "overlaps": [] }))
        }

        fn search(&self, req: &SearchRequest) -> Result<Value> {
            self.searched.borrow_mut().push(req.clone());
            Ok(
                json!({ "ok": true, "index_ready": true, "indexed": 1, "total_files": 1, "total": 0, "conversations": [] }),
            )
        }

        fn transcript(&self, req: &TranscriptRequest) -> Result<Value> {
            self.transcripts.borrow_mut().push(req.clone());
            Ok(
                json!({ "ok": true, "kind": "claude", "session": req.session, "truncated": false, "has_earlier": false, "has_later": false, "messages": [] }),
            )
        }
    }

    fn ask(stub: &Stub, req: Value) -> Value {
        handle(stub, &req.to_string()).unwrap()
    }

    #[test]
    fn powershell_utf8_preamble_allows_the_first_tool_request() {
        let line = "\u{feff}{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n";
        let mut bytes = vec![];
        serve(&Stub::default(), line.as_bytes(), &mut bytes).unwrap();
        let response: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(response["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "berth_wait"));
    }

    #[test]
    fn lists_the_tools() {
        let r = ask(
            &Stub::default(),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        );
        let names: Vec<&str> = r["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "berth_sessions",
                "berth_attention",
                "berth_send",
                "berth_notes",
                "berth_post",
                "berth_start",
                "berth_resume",
                "berth_tracker",
                "berth_overlaps",
                "berth_search",
                "berth_transcript",
                "berth_inspect",
                "berth_wait",
                "berth_control",
                "berth_profiles",
                "berth_switch_profile",
                "berth_projects",
                "berth_worktrees",
                "berth_spawn"
            ]
        );
        let start = &r["result"]["tools"][5]["inputSchema"];
        assert_eq!(start["required"], json!(["project", "prompt"]));
        assert_eq!(
            start["properties"]["kind"]["enum"],
            json!(AgentKind::NATIVE.map(|k| k.as_str()))
        );
        let search_schema = &r["result"]["tools"][9]["inputSchema"];
        assert_eq!(
            search_schema["properties"]["kind"]["enum"],
            json!(SEARCHABLE_KINDS.map(|k| k.as_str()))
        );
        let transcript_schema = &r["result"]["tools"][10]["inputSchema"];
        assert_eq!(transcript_schema["required"], json!(["session"]));
        assert_eq!(
            transcript_schema["properties"]["kind"]["enum"],
            json!(SEARCHABLE_KINDS.map(|k| k.as_str()))
        );
    }

    #[test]
    fn berth_start_passes_project_worktree_kind_model_and_prompt_through() {
        let stub = Stub::default();
        let r = ask(
            &stub,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"berth_start","arguments":{"project":"demo-b","prompt":"list the files","worktree":"try-83","kind":"codex","model":"gpt-5","chat":true}}}),
        );
        assert_eq!(r["result"]["isError"], false);
        assert_eq!(
            *stub.started.borrow(),
            [StartRequest {
                creation_source: berth_core::SessionCreationSource::Agent,
                project: "demo-b".into(),
                prompt: "list the files".into(),
                worktree: Some("try-83".into()),
                kind: Some(AgentKind::Codex),
                model: Some("gpt-5".into()),
                backend: Some(berth_core::Backend::Chat),
                ..Default::default()
            }]
        );
        for args in [
            json!({"prompt":"x"}),
            json!({"project":"demo-b"}),
            json!({"project":"demo-b","prompt":"x","kind":"cursor"}),
        ] {
            let r = ask(
                &stub,
                json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"berth_start","arguments":args}}),
            );
            assert_eq!(r["error"]["code"], -32602, "{args}");
        }
        assert_eq!(stub.started.borrow().len(), 1);
    }

    #[test]
    fn berth_resume_passes_the_session_and_the_optional_prompt_through() {
        let stub = Stub::default();
        for args in [
            json!({"session":"fix"}),
            json!({"session":"01A","prompt":"go on"}),
        ] {
            let r = ask(
                &stub,
                json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"berth_resume","arguments":args}}),
            );
            assert_eq!(r["result"]["isError"], false);
        }
        let r = ask(
            &stub,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"berth_resume","arguments":{}}}),
        );
        assert_eq!(r["error"]["code"], -32602);
        assert_eq!(
            *stub.resumed.borrow(),
            [
                ("fix".to_string(), None),
                ("01A".to_string(), Some("go on".to_string()))
            ]
        );
    }

    #[test]
    fn berth_overlaps_asks_for_the_named_session_or_the_caller() {
        let stub = Stub::default();
        for args in [json!({"session":"ov-1"}), json!({})] {
            let r = ask(
                &stub,
                json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"berth_overlaps","arguments":args}}),
            );
            assert_eq!(r["result"]["isError"], false);
        }
        assert_eq!(*stub.overlaps_of.borrow(), [Some("ov-1".to_string()), None]);
    }

    #[test]
    fn initialize_echoes_the_protocol_and_notifications_get_no_reply() {
        let stub = Stub::default();
        let r = ask(
            &stub,
            json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}),
        );
        assert_eq!(r["result"]["protocolVersion"], "2024-11-05");
        assert!(r["result"]["capabilities"]["tools"].is_object());
        let note = json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string();
        assert!(handle(&stub, &note).is_none());
    }

    #[test]
    fn tools_call_round_trip_through_serve() {
        let stub = Stub::default();
        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"berth_attention"}}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"berth_send","arguments":{"session":"docs","text":"hi"}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"berth_send","arguments":{"session":"gone","text":"hi"}}}),
        ]
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n");
        let mut out = Vec::new();
        serve(&stub, input.as_bytes(), &mut out).unwrap();
        let replies: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(replies.len(), 3);
        let doc: Value =
            serde_json::from_str(replies[0]["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(doc["attention"], true);
        assert_eq!(replies[1]["result"]["isError"], false);
        assert_eq!(
            *stub.sent.borrow(),
            [("docs".to_string(), "hi".to_string(), true)]
        );
        assert_eq!(replies[2]["result"]["isError"], true);
        assert!(replies[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("no session"));
    }

    #[test]
    fn berth_post_passes_the_kind_options_and_channel_through() {
        let stub = Stub::default();
        let r = ask(
            &stub,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"berth_post","arguments":{"text":"Which?","kind":"question","options":["A","B"],"channel":"PROJ-1"}}}),
        );
        assert_eq!(r["result"]["isError"], false);
        let r = ask(
            &stub,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"berth_post","arguments":{"text":"done"}}}),
        );
        assert_eq!(r["result"]["isError"], false);
        assert_eq!(
            *stub.posted.borrow(),
            [
                (
                    "Which?".to_string(),
                    EntryKind::Question,
                    vec!["A".to_string(), "B".to_string()],
                    Some("PROJ-1".to_string())
                ),
                ("done".to_string(), EntryKind::Summary, vec![], None)
            ]
        );
        let r = ask(
            &stub,
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"berth_post","arguments":{"text":"x","kind":"poem"}}}),
        );
        assert_eq!(r["error"]["code"], -32602);
    }

    #[test]
    fn bad_input_is_a_json_rpc_error() {
        let stub = Stub::default();
        assert_eq!(handle(&stub, "{").unwrap()["error"]["code"], -32700);
        let r = ask(&stub, json!({"jsonrpc":"2.0","id":1,"method":"nope"}));
        assert_eq!(r["error"]["code"], -32601);
        let r = ask(
            &stub,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"berth_send","arguments":{}}}),
        );
        assert_eq!(r["error"]["code"], -32602);
    }

    #[test]
    fn berth_search_and_transcript_pass_filters_and_validate_kind() {
        let stub = Stub::default();
        let r = ask(
            &stub,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"berth_search","arguments":{"query":"lantern","kind":"acp","cwd":"/repo","branch":"main","since":"24h","limit":5}}}),
        );
        assert_eq!(r["result"]["isError"], false);
        assert_eq!(
            *stub.searched.borrow(),
            [SearchRequest {
                query: Some("lantern".into()),
                kind: Some(AgentKind::Acp),
                cwd: Some("/repo".into()),
                branch: Some("main".into()),
                session: None,
                since: Some("24h".into()),
                limit: Some(5),
            }]
        );

        let r = ask(
            &stub,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"berth_transcript","arguments":{"session":"s-1","kind":"codex","limit":20,"reach":"100:0"}}}),
        );
        assert_eq!(r["result"]["isError"], false);
        assert_eq!(
            *stub.transcripts.borrow(),
            [TranscriptRequest {
                last: false,
                session: "s-1".into(),
                kind: Some(AgentKind::Codex),
                limit: Some(20),
                reach: Some("100:0".into()),
                before: None,
            }]
        );

        for (name, args) in [
            ("berth_search", json!({"kind":"cursor"})),
            ("berth_transcript", json!({})),
            ("berth_transcript", json!({"session":"s-1","kind":"cursor"})),
        ] {
            let r = ask(
                &stub,
                json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":name,"arguments":args}}),
            );
            assert_eq!(r["error"]["code"], -32602, "{name} {args}");
        }
    }
}
