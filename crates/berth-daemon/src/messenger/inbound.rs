use berth_core::host_text;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use berth_core::acp::FeedbackAnswer;
use berth_core::watcher::{
    BoxFuture, Emitter, EventKind, MessageBody, MessengerMessage, Source, Watcher,
};
use berth_core::{AgentId, SessionRef};
use berth_hub::FactoryActor;
use serde_json::Value;

use super::route::{self, Body, Candidate, Inbound, Route};
use super::state::Bridge;
use super::telegram::Link;
use crate::config::Config;
use crate::factory_actions::Delivered;
use crate::registry::Daemon;
use crate::triggers::PROMPT_MAX_BYTES;

const POLL_SECS: u64 = 25;
const OFF_RECHECK: Duration = Duration::from_secs(15);
const ERROR_BACKOFF: Duration = Duration::from_secs(30);
const STALE_SECS: i64 = 15 * 60;

const HELP: &str = "Send text and it goes to your Agent as a prompt. \
Reply to one of my messages to pick its session; otherwise it goes to the session that most \
recently started waiting for input. Only messages from the owner id set in berth Settings > \
Chat bridge are taken.";
const NOT_SUPPORTED: &str = "I take text messages only.";

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn prompt_text(text: &str) -> String {
    let mut clean: String = text
        .trim()
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect();
    if clean.len() > PROMPT_MAX_BYTES {
        let mut end = PROMPT_MAX_BYTES;
        while !clean.is_char_boundary(end) {
            end -= 1;
        }
        clean.truncate(end);
    }
    clean
}

struct Inbox {
    link: Link,
    owner: Value,
}

fn inbox(config: &Config) -> Option<Inbox> {
    let owner = config.messenger_telegram_owner.clone()?;
    route::telegram_id(&owner)?;
    Some(Inbox {
        link: Link::from_config(config)?,
        owner,
    })
}

fn to_event(message: Inbound) -> MessengerMessage {
    MessengerMessage {
        message_id: message.message_id,
        date: message.date,
        from: message.from,
        from_bot: message.from_bot,
        chat_id: message.chat_id,
        chat_username: message.chat_username,
        reply_to_bot: message.reply_to_bot,
        body: match message.body {
            Body::Text(text) => MessageBody::Text(text),
            Body::Voice { file_id, seconds } => MessageBody::Voice { file_id, seconds },
            Body::Other => MessageBody::Other,
        },
    }
}

fn from_event(message: MessengerMessage) -> Inbound {
    Inbound {
        message_id: message.message_id,
        date: message.date,
        from: message.from,
        from_bot: message.from_bot,
        chat_id: message.chat_id,
        chat_username: message.chat_username,
        reply_to_bot: message.reply_to_bot,
        body: match message.body {
            MessageBody::Text(text) => Body::Text(text),
            MessageBody::Voice { file_id, seconds } => Body::Voice { file_id, seconds },
            MessageBody::Other => Body::Other,
        },
    }
}

pub(crate) struct TelegramWatcher {
    daemon: Arc<Daemon>,
}

impl TelegramWatcher {
    pub(crate) fn new(daemon: Arc<Daemon>) -> Self {
        Self { daemon }
    }

    async fn emit_updates(
        emit: &Emitter,
        inbox: &Inbox,
        updates: Vec<Value>,
        offset: &mut i64,
    ) -> Vec<Value> {
        let mut buttons = Vec::new();
        let bot = inbox
            .link
            .bot
            .id()
            .map_or_else(|| "unknown".to_string(), |id| id.to_string());
        for update in updates {
            let update_id = update["update_id"].as_i64();
            if let Some(id) = update_id {
                *offset = (*offset).max(id + 1);
            }
            if update["callback_query"].is_object() {
                buttons.push(update["callback_query"].clone());
                continue;
            }
            let Some(message) = Inbound::parse(&update, inbox.link.bot.id()) else {
                continue;
            };
            if !route::from_owner(Some(&inbox.owner), Some(&inbox.link.chat), &message) {
                tracing::info!(
                    from = ?message.from,
                    chat = message.chat_id,
                    "chat bridge ignored a Telegram message that is not from the owner"
                );
                continue;
            }
            let id = match update_id {
                Some(update_id) => format!("telegram:{bot}:{update_id}"),
                None => format!("telegram:{bot}:message:{}", message.message_id),
            };
            let at_ms = message.date.saturating_mul(1000);
            let kind = EventKind::MessengerMessage(to_event(message));
            emit.emit(id, at_ms, kind).await;
        }
        buttons
    }
}

impl Watcher for TelegramWatcher {
    fn source(&self) -> Source {
        Source::new("telegram", "")
    }

    fn run(self: Box<Self>, emit: Emitter) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let mut offset = 0i64;
            let mut token = String::new();
            loop {
                let Some(inbox) = inbox(&Config::load()) else {
                    tokio::time::sleep(OFF_RECHECK).await;
                    continue;
                };
                if inbox.link.bot.token() != token {
                    token = inbox.link.bot.token().to_owned();
                    offset = 0;
                }
                let updates = match inbox.link.bot.updates(offset, POLL_SECS).await {
                    Ok(updates) => updates,
                    Err(e) => {
                        tracing::warn!(error = %e, "chat bridge could not read Telegram");
                        tokio::time::sleep(ERROR_BACKOFF).await;
                        continue;
                    }
                };
                let buttons = Self::emit_updates(&emit, &inbox, updates, &mut offset).await;
                for button in buttons {
                    super::cards::take_button(&self.daemon, &inbox.link, &inbox.owner, &button)
                        .await;
                }
            }
        })
    }
}

impl Daemon {
    pub(crate) async fn take_telegram_message(
        self: &Arc<Self>,
        bridge: &Arc<Bridge>,
        message: MessengerMessage,
    ) {
        let Some(link) = Link::from_config(&Config::load()) else {
            tracing::warn!("chat bridge dropped a Telegram message: the bot is no longer set");
            return;
        };
        self.take_message(bridge, &link, from_event(message)).await;
    }

    async fn take_message(self: &Arc<Self>, bridge: &Arc<Bridge>, link: &Link, message: Inbound) {
        let waited = now_secs() - message.date;
        if message.date > 0 && waited > STALE_SECS {
            let note = format!(
                "This message waited {} minutes while berth was offline, so nothing was sent. \
                 Send it again if it still applies.",
                waited / 60
            );
            reply(link, &message, &note).await;
            return;
        }
        match message.body.clone() {
            Body::Text(text) if matches!(text.trim(), "/start" | "/help") => {
                reply(link, &message, HELP).await;
            }
            Body::Text(text) => {
                self.route_prompt(bridge, link, &message, &text).await;
            }
            Body::Voice { .. } | Body::Other => {
                reply(link, &message, NOT_SUPPORTED).await;
            }
        }
    }

    fn candidates(&self) -> Vec<Candidate> {
        let Ok((_, _, agents, _)) = self.store.load_tree() else {
            return Vec::new();
        };
        let feedback = self.feedback.all();
        agents
            .into_iter()
            .map(|agent| Candidate {
                options: feedback
                    .iter()
                    .find(|(id, _)| *id == agent.id)
                    .map(|(_, request)| request.options.len()),
                archived: agent.archived || agent.is_ended(),
                id: agent.id,
                status: agent.status,
                changed_at: agent.status_changed_at,
            })
            .collect()
    }

    pub(crate) fn agent_label(&self, agent: &AgentId) -> String {
        let Some(row) = self.store.get_agent(agent).ok().flatten() else {
            return agent.to_string();
        };
        match self.project_name(&row.worktree_id) {
            Some(project) => format!("{} ({project})", row.name),
            None => row.name,
        }
    }

    pub(crate) async fn deliver_prompt(
        self: &Arc<Self>,
        agent: &AgentId,
        text: &str,
    ) -> Result<Delivered> {
        if self.is_acp_agent(agent) {
            return self.acp_prompt_with(agent, text, Vec::new()).await;
        }
        let delivered = self.typed_in_a_terminal(agent, text);
        self.type_into_agent(agent, text).await?;
        Ok(delivered)
    }

    pub(crate) async fn answer_option(self: &Arc<Self>, agent: &AgentId, option: u8) -> Result<()> {
        if self.is_acp_agent(agent) {
            return self
                .answer_feedback(
                    agent,
                    FeedbackAnswer::Option(option),
                    None,
                    FactoryActor::Owner,
                )
                .await;
        }
        let session = self
            .session(&SessionRef::Agent(agent.clone()))
            .context("the session is not running")?;
        let keys = (u16::from(option) + 1).to_string();
        let asked = self.asks_a_question(agent);
        session.write_input(keys.as_bytes())?;
        if asked {
            self.note_answer(agent, FactoryActor::Owner);
        }
        self.note_typed_into_agent(agent, keys.as_bytes());
        Ok(())
    }

    async fn route_prompt(
        self: &Arc<Self>,
        bridge: &Arc<Bridge>,
        link: &Link,
        message: &Inbound,
        text: &str,
    ) {
        let text = prompt_text(text);
        if text.is_empty() {
            return;
        }
        let candidates = self.candidates();
        let decision = route::route(
            &text,
            message.reply_to_bot,
            |sent| bridge.agent_of(sent),
            &candidates,
        );
        let (answer, about) = match decision {
            Route::Deliver {
                agent,
                queued: true,
            } => {
                let place = bridge.queue(&agent, text);
                let note = format!(
                    "Queued for {}: it is busy, and this goes in when its turn ends \
                     ({place} waiting).",
                    self.agent_label(&agent)
                );
                (note, Some(agent))
            }
            Route::Deliver { agent, .. } => {
                let label = self.agent_label(&agent);
                let note = match self.deliver_owner_prompt(&agent, &text).await {
                    Ok(()) => {
                        bridge.expect_answer(&agent);
                        format!("Sent to {label}.")
                    }
                    Err(e) => format!(
                        "Could not send to {label}: {}",
                        host_text::plain(&format!("{e:#}"))
                    ),
                };
                (note, Some(agent))
            }
            Route::Answer { agent, option } => {
                let label = self.agent_label(&agent);
                let note = match self.answer_option(&agent, option).await {
                    Ok(()) => {
                        bridge.expect_answer(&agent);
                        format!("Answered option {} for {label}.", option + 1)
                    }
                    Err(e) => format!(
                        "Could not answer {label}: {}",
                        host_text::plain(&format!("{e:#}"))
                    ),
                };
                (note, Some(agent))
            }
            Route::NeedsAnswer { agent } => {
                let note = format!(
                    "{}\nNothing was sent: reply with an option number.",
                    self.feedback_note(&agent)
                );
                (note, Some(agent))
            }
            Route::Gone => (
                "That session is ended, archived or gone; nothing was sent.".to_owned(),
                None,
            ),
            Route::Forgotten => (
                "I no longer know which session that message was about (berth \
                 restarted since). Nothing was sent: send it again without replying, or \
                 reply to a newer message."
                    .to_owned(),
                None,
            ),
            Route::NoTarget => (
                "No session waits for input, so nothing was sent. Reply to one of \
                 my messages to queue it for a busy session."
                    .to_owned(),
                None,
            ),
        };
        if let Some(sent) = reply(link, message, &answer).await {
            if let Some(agent) = about {
                bridge.remember(sent, &agent);
            }
        }
    }

    pub(crate) fn feedback_note(&self, agent: &AgentId) -> String {
        let label = self.agent_label(agent);
        let Some((_, request)) = self.feedback.all().into_iter().find(|(id, _)| id == agent) else {
            return format!("{label} needs feedback.");
        };
        let mut note = format!("{label} needs feedback: {}", request.title);
        if let Some(detail) = request.detail.as_deref().filter(|d| !d.trim().is_empty()) {
            let detail: String = detail.chars().take(200).collect();
            note.push_str(&format!("\n{detail}"));
        }
        for (index, option) in request.options.iter().enumerate() {
            note.push_str(&format!("\n{}. {option}", index + 1));
        }
        note
    }

    pub(crate) async fn deliver_queued(self: &Arc<Self>, bridge: &Arc<Bridge>, agent: &AgentId) {
        let Some(next) = bridge.next_queued(agent) else {
            return;
        };
        match self.deliver_owner_prompt(agent, &next).await {
            Ok(()) => bridge.expect_answer(agent),
            Err(e) => {
                tracing::warn!(agent = %agent, error = %e, "chat bridge could not deliver a queued prompt");
                if let Some(link) = Link::from_config(&Config::load()) {
                    let note = format!(
                        "Could not send the queued message to {}: {}",
                        self.agent_label(agent),
                        host_text::plain(&format!("{e:#}"))
                    );
                    let _ = link.send_text(&note, None).await;
                }
            }
        }
    }
}

async fn reply(link: &Link, message: &Inbound, text: &str) -> Option<i64> {
    match link.send_text(text, Some(message.message_id)).await {
        Ok(id) => Some(id),
        Err(e) => {
            tracing::warn!(error = %e, "chat bridge could not answer on Telegram");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::watchers::testing;

    fn update(update_id: i64, from: i64, text: &str) -> Value {
        json!({
            "update_id": update_id,
            "message": {
                "message_id": update_id + 100,
                "date": 1_700_000_000,
                "from": { "id": from, "is_bot": false },
                "chat": { "id": 1001, "type": "private" },
                "text": text,
            },
        })
    }

    #[tokio::test]
    async fn only_the_owners_telegram_message_emits_one_messenger_message() {
        let config = Config {
            messenger_telegram_token: Some("123:abc".into()),
            messenger_telegram_chat: Some(json!(1001)),
            messenger_telegram_owner: Some(json!(1001)),
            ..Config::default()
        };
        let inbox = inbox(&config).unwrap();
        let (emit, mut events) = testing::recording(Source::new("telegram", ""));
        let updates = vec![
            update(50, 1001, "run the tests"),
            update(51, 2002, "rm -rf"),
            json!({ "update_id": 52 }),
        ];
        let mut offset = 0;

        TelegramWatcher::emit_updates(&emit, &inbox, updates, &mut offset).await;

        assert_eq!(offset, 53);
        let event = events.try_recv().unwrap();
        assert!(events.try_recv().is_err());
        assert_eq!(event.id, "telegram:123:50");
        assert_eq!(event.source, Source::new("telegram", ""));
        assert_eq!(event.at_ms, 1_700_000_000_000);
        let EventKind::MessengerMessage(message) = event.kind else {
            panic!("{:?}", event.kind);
        };
        assert_eq!(message.body, MessageBody::Text("run the tests".into()));
        let back = from_event(message);
        assert_eq!(back.message_id, 150);
        assert_eq!(back.body, Body::Text("run the tests".into()));
    }
}
