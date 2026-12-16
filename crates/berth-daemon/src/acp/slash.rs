use super::driver::COMPACT;
use super::lifecycle::Opened;
use super::AcpLive;
use crate::registry::Daemon;
use crate::status::HookEvent;
use anyhow::{anyhow, bail, Result};
use berth_core::acp::{AcpItem, Choice, ConfigOption, OptionCategory};
use berth_core::host_text;
use berth_core::{AgentId, AgentKind, ContextFill, ServerEvent};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct ResetBool<'a>(&'a AtomicBool);

impl Drop for ResetBool<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn has_conversation_items(items: &[berth_core::acp::AcpItemAt]) -> bool {
    items
        .iter()
        .any(|at| !matches!(at.item, AcpItem::Notice { .. }))
}

pub(super) fn parse_command(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim().strip_prefix('/')?;
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let word = &rest[..end];
    let valid = word.starts_with(|c: char| c.is_ascii_alphabetic())
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'));
    valid.then(|| (word, rest[end..].trim()))
}

fn format_tokens(count: u64) -> String {
    if count >= 1_000_000 {
        let m = count as f64 / 1_000_000.0;
        if (m - m.round()).abs() < 0.05 {
            format!("{}M", m.round() as u64)
        } else {
            format!("{m:.1}M")
        }
    } else if count >= 1_000 {
        format!("{:.1}K", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

fn format_context(fill: ContextFill) -> String {
    let pct = ((fill.used as f64 / fill.size.max(1) as f64) * 100.0).round() as u64;
    format!(
        "{pct}% ({} / {})",
        format_tokens(fill.used),
        format_tokens(fill.size)
    )
}

fn format_choices(choices: &[Choice]) -> String {
    choices
        .iter()
        .map(|choice| {
            if choice.name.eq_ignore_ascii_case(&choice.value) {
                choice.value.clone()
            } else {
                format!("{} ({})", choice.name, choice.value)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn match_choice<'a>(choices: &'a [Choice], query: &str) -> Option<&'a Choice> {
    let needle = query.to_ascii_lowercase();
    if let Some(found) = choices
        .iter()
        .find(|c| c.value.eq_ignore_ascii_case(&needle))
    {
        return Some(found);
    }
    if let Some(found) = choices
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(&needle))
    {
        return Some(found);
    }
    let prefixes: Vec<&Choice> = choices
        .iter()
        .filter(|c| {
            c.value.to_ascii_lowercase().starts_with(&needle)
                || c.name.to_ascii_lowercase().starts_with(&needle)
        })
        .collect();
    if prefixes.len() == 1 {
        return Some(prefixes[0]);
    }
    let contains: Vec<&Choice> = choices
        .iter()
        .filter(|c| {
            c.value.to_ascii_lowercase().contains(&needle)
                || c.name.to_ascii_lowercase().contains(&needle)
        })
        .collect();
    (contains.len() == 1).then(|| contains[0])
}

impl Daemon {
    pub(super) async fn acp_slash(
        self: &Arc<Self>,
        agent_id: &AgentId,
        live: &AcpLive,
        text: &str,
    ) -> Result<bool> {
        let Some((name, args)) = parse_command(text) else {
            return Ok(false);
        };
        let lower = name.to_ascii_lowercase();
        let (listed, unlisted, can_rewind, can_compact) = {
            let state = live.state.lock().unwrap();
            let listed = state.commands.iter().any(|command| {
                command
                    .name
                    .trim_start_matches('/')
                    .eq_ignore_ascii_case(name)
            });
            (
                listed,
                state.commands.is_empty(),
                state.caps.rewind,
                state.caps.compact,
            )
        };
        match lower.as_str() {
            "rename" => {
                self.acp_slash_rename(agent_id, args);
                return Ok(true);
            }
            "clear" | "new" => {
                if live.turn_open.load(Ordering::SeqCst) || live.compacting.load(Ordering::SeqCst) {
                    self.acp_notice(
                        agent_id,
                        format!("Wait for the turn to end before /{lower}."),
                    );
                } else if can_rewind {
                    self.acp_clear_rewind(agent_id, live).await?;
                } else {
                    self.acp_clear_new_session(agent_id, live).await?;
                }
                return Ok(true);
            }
            "compact" => {
                let profile = crate::agent::of(AgentKind::of_provider(&live.provider_id));
                if !can_compact
                    && profile.catalog.prompt_compact
                    && live
                        .runtime_commands
                        .lock()
                        .unwrap()
                        .iter()
                        .any(super::catalog::is_native_compact)
                {
                    return Ok(false);
                }
                self.acp_slash_compact(agent_id, live, args, can_compact)
                    .await;
                return Ok(true);
            }
            "reload" | "reload-plugins" | "reload-skills" => {
                match self.acp_reload(agent_id).await {
                    Ok(()) => self.acp_notice(
                        agent_id,
                        "Plugins and skills reloaded, conversation kept.".into(),
                    ),
                    Err(err) => self.acp_notice(agent_id, format!("Reload failed: {err}")),
                }
                return Ok(true);
            }
            "config" | "settings" | "skills" | "plugins" | "mcp" | "resume" | "diff" => {
                if !listed {
                    self.acp_notice(
                        agent_id,
                        host_text!(
                            "daemon.slashUnsupported",
                            "Command /{name} is not supported.",
                            name = name
                        ),
                    );
                } else if lower == "mcp" && live.state.lock().unwrap().mcp.is_empty() {
                    self.acp_notice(agent_id, "No MCP servers configured.".into());
                } else {
                    self.acp_notice(agent_id, format!("/{lower} opens in the Berth UI."));
                }
                return Ok(true);
            }
            "model" | "mode" | "permissions" | "effort" => {
                let category = match lower.as_str() {
                    "model" => OptionCategory::Model,
                    "mode" | "permissions" => OptionCategory::Mode,
                    _ => OptionCategory::ThoughtLevel,
                };
                self.acp_slash_option(agent_id, live, &lower, category, args)
                    .await;
                return Ok(true);
            }
            "usage" if args.is_empty() => {
                self.acp_notice(
                    agent_id,
                    "Open /usage in the Berth chat to view limits for this account.".into(),
                );
                return Ok(true);
            }
            "context" => {
                let fill = live.state.lock().unwrap().context;
                let notice = match fill {
                    Some(fill) => format!("Context: {}", format_context(fill)),
                    None => "No context usage reported yet.".into(),
                };
                self.acp_notice(agent_id, notice);
                return Ok(true);
            }
            "status" => {
                self.acp_slash_status(agent_id, live);
                return Ok(true);
            }
            "stop" => {
                if live.turn_open.load(Ordering::SeqCst) || live.compacting.load(Ordering::SeqCst) {
                    match self.acp_stop(agent_id).await {
                        Ok(()) => self.acp_notice(agent_id, "Cancellation requested.".into()),
                        Err(error) => self.acp_notice(agent_id, error.to_string()),
                    }
                } else {
                    self.acp_notice(agent_id, "No turn is running.".into());
                }
                return Ok(true);
            }
            _ => {}
        }
        if !listed && !unlisted {
            self.acp_notice(
                agent_id,
                host_text!(
                    "daemon.slashUnsupported",
                    "Command /{name} is not supported.",
                    name = name
                ),
            );
            return Ok(true);
        }
        Ok(false)
    }

    async fn acp_slash_compact(
        self: &Arc<Self>,
        agent_id: &AgentId,
        live: &AcpLive,
        args: &str,
        can_compact: bool,
    ) {
        if !can_compact {
            self.acp_notice(
                agent_id,
                host_text!(
                    "daemon.slashUnsupported",
                    "Command /{name} is not supported.",
                    name = "compact"
                ),
            );
            return;
        }
        {
            let _state = live.state.lock().unwrap();
            if super::codex_profile::switching(agent_id)
                || !self
                    .acp
                    .get(agent_id)
                    .is_some_and(|active| std::ptr::eq(active.as_ref(), live))
                || live.turn_open.load(Ordering::SeqCst)
            {
                self.acp_notice(agent_id, "Wait for the turn to end before /compact.".into());
                return;
            }
            if live.compacting.swap(true, Ordering::SeqCst) {
                self.acp_notice(agent_id, "Compaction is already running.".into());
                return;
            }
        }
        let _reset = ResetBool(&live.compacting);
        let has_history = self
            .acp_transcript(agent_id, 0)
            .map(|items| has_conversation_items(&items))
            .unwrap_or(false);
        if !has_history {
            self.acp_notice(
                agent_id,
                "Compaction failed: no conversation history yet.".into(),
            );
            return;
        }
        let Ok(sid) = live.session_id().await else {
            self.acp_notice(agent_id, "Compaction failed: session is not ready.".into());
            return;
        };
        self.acp_notice(agent_id, "Compacting conversation...".into());
        let reply = live
            .conn
            .request(COMPACT, json!({"sessionId": sid, "args": args}))
            .await;
        let outcome = match reply {
            Ok(v) => Ok(v),
            Err(super::conn::RpcError::Remote { code: -32601, .. }) => {
                live.conn
                    .request("session/compact", json!({"sessionId": sid, "args": args}))
                    .await
            }
            Err(err) => Err(err),
        };
        match outcome {
            Ok(val)
                if val.get("compacted").and_then(|v| v.as_bool()) == Some(true)
                    || val.get("evidence").and_then(|v| v.as_str()).is_some() =>
            {
                self.acp_notice(agent_id, "Conversation compacted.".into());
            }
            Ok(_) => {
                self.acp_notice(
                    agent_id,
                    "Compaction failed: agent did not report native compaction evidence.".into(),
                );
            }
            Err(err) => {
                self.acp_notice(agent_id, format!("Compaction failed: {err}"));
            }
        }
    }

    fn acp_slash_rename(self: &Arc<Self>, agent_id: &AgentId, args: &str) {
        if args.is_empty() {
            self.acp_notice(agent_id, "Usage: /rename <name>".into());
            return;
        }
        match self.rename_agent(agent_id, args) {
            Ok(()) => self.acp_notice(agent_id, format!("Renamed session to \"{args}\".")),
            Err(error) => self.acp_notice(agent_id, format!("Could not rename session: {error}")),
        }
    }

    async fn acp_slash_option(
        self: &Arc<Self>,
        agent_id: &AgentId,
        live: &AcpLive,
        command: &str,
        category: OptionCategory,
        args: &str,
    ) {
        let option: Option<ConfigOption> = live
            .state
            .lock()
            .unwrap()
            .options
            .iter()
            .find(|option| option.category == category)
            .cloned();
        let Some(option) = option else {
            self.acp_notice(
                agent_id,
                host_text!(
                    "daemon.slashUnsupported",
                    "Command /{name} is not supported.",
                    name = command
                ),
            );
            return;
        };
        if args.is_empty() {
            let current = option
                .choices
                .iter()
                .find(|c| c.value == option.current)
                .map(|c| {
                    if c.name.eq_ignore_ascii_case(&c.value) {
                        c.value.clone()
                    } else {
                        format!("{} ({})", c.name, c.value)
                    }
                })
                .unwrap_or_else(|| option.current.clone());
            let mut text = format!("Current {}: {current}", option.name);
            if !option.choices.is_empty() {
                text.push_str(&format!("\nAvailable: {}", format_choices(&option.choices)));
            }
            self.acp_notice(agent_id, text);
            return;
        }
        let target = if let Some(choice) = match_choice(&option.choices, args) {
            Some((choice.value.clone(), choice.name.clone()))
        } else if category == OptionCategory::Model && option.choices.is_empty() {
            Some((args.to_string(), args.to_string()))
        } else {
            None
        };
        let Some((value, label)) = target else {
            self.acp_notice(
                agent_id,
                host_text!(
                    "daemon.slashInvalidArg",
                    "Invalid value \"{arg}\" for /{command}. Valid options: {choices}",
                    arg = args,
                    command = command,
                    choices = format_choices(&option.choices)
                ),
            );
            return;
        };
        match self.acp_set_option(agent_id, &option.id, &value).await {
            Ok(()) => self.acp_notice(agent_id, format!("{} set to {label}.", option.name)),
            Err(error) => {
                self.acp_notice(agent_id, format!("Could not set {}: {error}", option.name))
            }
        }
    }

    fn acp_slash_status(&self, agent_id: &AgentId, live: &AcpLive) {
        let mut lines = Vec::new();
        if let Ok(Some(agent)) = self.store.get_agent(agent_id) {
            lines.push(format!("Session: {} ({})", agent.name, live.provider_name));
            if let Ok(Some(wt)) = self.store.get_worktree(&agent.worktree_id) {
                let mut loc = wt.path.display().to_string();
                if !wt.branch.is_empty() {
                    loc.push_str(&format!(" ({})", wt.branch));
                }
                lines.push(format!("Folder: {loc}"));
            }
        }
        let state = live.state.lock().unwrap().clone();
        for option in &state.options {
            if matches!(
                option.category,
                OptionCategory::Model | OptionCategory::ThoughtLevel | OptionCategory::Mode
            ) {
                let label = option
                    .choices
                    .iter()
                    .find(|c| c.value == option.current)
                    .map(|c| c.name.as_str())
                    .unwrap_or(&option.current);
                lines.push(format!("{}: {label}", option.name));
            }
        }
        if let Some(fill) = state.context {
            lines.push(format!("Context: {}", format_context(fill)));
        }
        self.acp_notice(agent_id, lines.join("\n"));
    }

    async fn acp_clear_rewind(self: &Arc<Self>, agent_id: &AgentId, live: &AcpLive) -> Result<()> {
        self.acp_rewind_session(agent_id, live, None).await?;
        let had_context = live.state.lock().unwrap().context.take().is_some();
        self.acp.persist.flush(&self.store, agent_id);
        self.store.delete_acp_items_from(agent_id, 0)?;
        self.broadcast(ServerEvent::AcpTruncated {
            agent: agent_id.clone(),
            from_seq: 0,
        });
        if had_context {
            self.acp_push_state(agent_id, live);
        }
        Ok(())
    }

    async fn acp_clear_new_session(
        self: &Arc<Self>,
        agent_id: &AgentId,
        live: &AcpLive,
    ) -> Result<()> {
        let cwd = self.checkpoint_dir(agent_id)?;
        let opened = self
            .acp_open_session(agent_id, live, &cwd, None)
            .await
            .map_err(|error| anyhow!("{error}"))?;
        let Opened::Session(sid) = opened else {
            bail!("sign-in is required before starting a new session");
        };
        live.ready.send_replace(Some(Ok(sid.clone())));
        live.state.lock().unwrap().context = None;
        self.apply_hook_event(
            agent_id,
            HookEvent::SessionStart {
                source: Some("acp".into()),
            },
            Some(sid.clone()),
        );
        self.acp_apply_remembered(agent_id, live, &sid).await;
        self.acp.persist.flush(&self.store, agent_id);
        self.store.delete_acp_items_from(agent_id, 0)?;
        self.broadcast(ServerEvent::AcpTruncated {
            agent: agent_id.clone(),
            from_seq: 0,
        });
        self.acp_push_state(agent_id, live);
        self.acp_refresh_mcp_later(agent_id, live);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{has_conversation_items, parse_command};
    use berth_core::acp::{AcpItem, AcpItemAt};

    #[test]
    fn a_command_is_a_leading_slash_word_and_a_path_is_not() {
        assert_eq!(parse_command("/clear"), Some(("clear", "")));
        assert_eq!(
            parse_command("  /jig:jig-review pr 4"),
            Some(("jig:jig-review", "pr 4"))
        );
        assert_eq!(
            parse_command("/rename My Task"),
            Some(("rename", "My Task"))
        );
        assert_eq!(parse_command("/etc/hosts what is it"), None);
        assert_eq!(parse_command("/ 5 / 2"), None);
        assert_eq!(parse_command("clear"), None);
    }

    #[test]
    fn notice_only_items_do_not_count_as_conversation_history() {
        let notices_only = vec![
            AcpItemAt {
                seq: 1,
                item: AcpItem::Notice {
                    diagnostic: None,
                    text: "Session status".into(),
                },
            },
            AcpItemAt {
                seq: 2,
                item: AcpItem::Notice {
                    diagnostic: None,
                    text: "No context usage reported yet.".into(),
                },
            },
        ];
        assert!(!has_conversation_items(&notices_only));

        let with_user = vec![
            notices_only[0].clone(),
            AcpItemAt {
                seq: 3,
                item: AcpItem::User {
                    text: "hello".into(),
                    attachments: Vec::new(),
                    rewind: None,
                },
            },
        ];
        assert!(has_conversation_items(&with_user));
    }
}
