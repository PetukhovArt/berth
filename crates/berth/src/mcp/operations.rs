use crate::{
    control::{self, Action},
    monitor, routing, triggers,
};
use serde_json::{json, Value};
use std::time::Duration;

pub(super) enum Operation {
    ReadOrChange {
        session: String,
        action: Action,
        dry_run: bool,
    },
    Wait(Vec<String>, bool, Option<Duration>),
    Profiles,
    Spawn {
        task: String,
        kind: Option<berth_core::AgentKind>,
        profile: Option<String>,
        worktree: Option<String>,
        base: Option<String>,
    },
    Switch {
        session: String,
        profile: String,
        model: Option<String>,
        effort: Option<String>,
    },
    Projects,
    Worktrees(Option<String>),
}

impl Operation {
    pub(super) async fn execute(self) -> anyhow::Result<Value> {
        match self {
            Self::ReadOrChange {
                session,
                action,
                dry_run,
            } => control::execute(&session, action, dry_run).await,
            Self::Wait(names, any, timeout) => monitor::wait(&names, any, timeout).await,
            Self::Profiles => Ok(json!({"ok":true,"profiles":routing::profiles().await?})),
            Self::Spawn {
                task,
                kind,
                profile,
                worktree,
                base,
            } => {
                let (id, _) = crate::client::spawn_sibling_for_current_agent(
                    &task, kind, profile, worktree, base,
                )
                .await?;
                Ok(json!({"ok":true,"session":{"id":id}}))
            }
            Self::Switch {
                session,
                profile,
                model,
                effort,
            } => routing::switch_profile(session, profile, model, effort).await,
            Self::Projects => control::inventory(None, false).await,
            Self::Worktrees(project) => control::inventory(project.as_deref(), true).await,
        }
    }
}

pub(super) fn tools() -> Vec<Value> {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name":name, "description":description, "inputSchema":{
                "type":"object","properties":properties,"required":required,"additionalProperties":false
            }
        })
    };
    let text = json!({"type":"string","minLength":1});
    let session = json!({"type":"string","minLength":1,"description":"Session ID, unique prefix or exact name. Prefer IDs from berth_start."});
    vec![
        tool("berth_inspect","Read session state without starting the agent. Select queue for queued messages or diff for the whole worktree.",
            json!({"session":session,"view":{"type":"string","enum":["session","subagents","queue","checkpoints","diff"]}}),&["session"]),
        tool("berth_wait","Wait for all named sessions or any of them to finish, fail or require input. Default timeout 15m. Read replies with berth_transcript last=true.",
            json!({"sessions":{"type":"array","items":session,"minItems":1},"any":{"type":"boolean"},"timeout":text}),&["sessions"]),
        tool("berth_control","Manage one session. stop cancels a chat turn and clears its queue. end waits for turn completion. end_now, restart and archive interrupt work. Use value for rename, model, effort, queue_add or queue_edit. queue_add submits text after the current turn. Other queue actions require queue_id.",
            json!({"session":session,"action":{"type":"string","enum":["stop","end","end_now","restart","archive","unarchive","rename","model","effort","compact","queue_add","queue_edit","queue_remove","queue_send_now"]},
            "value":text,"queue_id":{"type":"integer","minimum":0},"dry_run":{"type":"boolean"}}),&["session","action"]),
        tool("berth_profiles","List enabled chat profiles by ID, name and agent kind.",json!({}),&[]),
        tool("berth_switch_profile","Send handoff context from an idle personal chat to a new chat on another account. The original chat stays unchanged.",
            json!({"session":session,"profile":text,"model":text,"effort":text}),&["session","profile"]),
        tool("berth_projects","List registered projects.",json!({}),&[]),
        tool("berth_worktrees","List worktrees and open sessions, optionally for a single project.",json!({"project":text}),&[]),
        tool("berth_spawn","Start a sibling session from a Berth agent. Omit kind and profile to inherit the calling chat profile. Returns the new session id.",json!({"task":text,"kind":{"type":"string","enum":berth_core::AgentKind::NATIVE.map(|k|k.as_str())},"profile":text,"worktree":text,"base":text}),&["task"])
    ]
}

fn nonempty(v: &Value, key: &str) -> Result<String, String> {
    v.as_str()
        .filter(|s| !s.trim().is_empty())
        .map(String::from)
        .ok_or_else(|| format!("{key} must be a non-empty string"))
}

pub(super) fn optional(args: &Value, key: &str) -> Result<Option<String>, String> {
    args.get(key).map(|v| nonempty(v, key)).transpose()
}

fn flag(args: &Value, key: &str) -> Result<bool, String> {
    match args.get(key) {
        None => Ok(false),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| format!("{key} must be a boolean")),
    }
}

pub(super) fn parse(name: &str, args: &Value) -> Result<Operation, String> {
    let spec = tools()
        .into_iter()
        .find(|tool| tool["name"] == name)
        .ok_or_else(|| format!("unknown tool `{name}`"))?;
    if let Some(fields) = args.as_object() {
        let allowed = &spec["inputSchema"]["properties"];
        if let Some(key) = fields.keys().find(|key| allowed.get(*key).is_none()) {
            return Err(format!("unknown argument `{key}` for {name}"));
        }
    } else if !args.is_null() {
        return Err("expected an object for tool arguments".into());
    }
    let required = |key: &str| nonempty(&args[key], key);
    let queue_id = || {
        args["queue_id"]
            .as_u64()
            .ok_or("queue_id must be an unsigned integer")
    };
    let session = || required("session");
    Ok(match name {
        "berth_inspect" => Operation::ReadOrChange {
            session: session()?,
            dry_run: false,
            action: match optional(args, "view")?.as_deref().unwrap_or("session") {
                "session" => Action::Inspect,
                "queue" => Action::Queue,
                "subagents" => Action::Subagents,
                "diff" => Action::Diff,
                "checkpoints" => Action::Checkpoints,
                _ => return Err("unknown view".into()),
            },
        },
        "berth_control" => {
            let action = match required("action")?.as_str() {
                "stop" => Action::Stop,
                "restart" => Action::Restart,
                "end" => Action::End { now: false },
                "end_now" => Action::End { now: true },
                "archive" => Action::Archive,
                "unarchive" => Action::Unarchive,
                "compact" => Action::Compact,
                "model" => Action::Model(required("value")?),
                "effort" => Action::Effort(required("value")?),
                "rename" => Action::Rename(required("value")?),
                "queue_add" => Action::Add(required("value")?),
                "queue_remove" => Action::Remove(queue_id()?),
                "queue_send_now" => Action::SendNow(queue_id()?),
                "queue_edit" => Action::Edit(queue_id()?, required("value")?),
                _ => return Err("unknown session action".into()),
            };
            Operation::ReadOrChange {
                session: session()?,
                action,
                dry_run: flag(args, "dry_run")?,
            }
        }
        "berth_wait" => {
            let sessions = args["sessions"]
                .as_array()
                .filter(|s| !s.is_empty())
                .ok_or("expected non-empty sessions")?
                .iter()
                .map(|s| nonempty(s, "session"))
                .collect::<Result<_, _>>()?;
            Operation::Wait(
                sessions,
                flag(args, "any")?,
                optional(args, "timeout")?
                    .as_deref()
                    .map(triggers::parse_span)
                    .transpose()?,
            )
        }
        "berth_profiles" => Operation::Profiles,
        "berth_spawn" => Operation::Spawn {
            task: required("task")?,
            kind: optional(args, "kind")?
                .as_deref()
                .map(crate::start::parse_agent_kind)
                .transpose()?,
            profile: optional(args, "profile")?,
            worktree: optional(args, "worktree")?,
            base: optional(args, "base")?,
        },
        "berth_switch_profile" => Operation::Switch {
            session: session()?,
            profile: required("profile")?,
            model: optional(args, "model")?,
            effort: optional(args, "effort")?,
        },
        "berth_projects" => Operation::Projects,
        "berth_worktrees" => Operation::Worktrees(optional(args, "project")?),
        _ => return Err(format!("unknown tool `{name}`")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_invalid_targets_and_ambiguous_intent() {
        for args in [
            json!({"session":"","action":"end_now"}),
            json!({"session":"a","action":"archive","dry_run":"true"}),
            json!({"session":"a","action":"archive","dryRun":true}),
            json!({"session":"a","action":"queue_remove"}),
            json!({"session":"a","action":"queue_edit","queue_id":1}),
            json!({"session":"a","action":"model","value":false}),
        ] {
            assert!(parse("berth_control", &args).is_err());
        }
        assert!(parse("berth_wait", &json!({"sessions":["a",null]})).is_err());
        assert!(matches!(
            parse(
                "berth_control",
                &json!({"session":"a","action":"end","dry_run":true})
            ),
            Ok(Operation::ReadOrChange {
                action: Action::End { now: false },
                dry_run: true,
                ..
            })
        ));
    }
}
