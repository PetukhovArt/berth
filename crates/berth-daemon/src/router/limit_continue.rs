use super::{detect, now_ms, DetectedError, Source};
use crate::config::Config;
use crate::registry::Daemon;
use crate::store::Store;
use anyhow::Result;
use berth_core::acp::{AcpItem, ProviderDiagnosticCode, ProviderDiagnosticKind};
use berth_core::{Agent, AgentId, AgentStatus, Backend, ProviderError, ProviderErrorKind};
use rusqlite::{params, OptionalExtension};
use std::sync::Arc;

pub const PROVIDER_ROUNDS_RESET_MS: i64 = 60_000;
const CHAT_STOP_SEEN_WITHIN_MS: i64 = 5 * 60_000;
pub const PROMPT: &str = "Your usage limit has reset. Continue where you left off.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitStop {
    pub since_ms: i64,
    pub resets_at_ms: i64,
    pub message: String,
    pub chat_seq: Option<u64>,
}

pub fn get(store: &Store, id: &AgentId) -> Option<LimitStop> {
    store
        .conn()
        .query_row(
            "SELECT since_ms, resets_at_ms, message, chat_seq FROM limit_stops WHERE agent_id = ?1",
            params![id.as_str()],
            |r| {
                Ok(LimitStop {
                    since_ms: r.get(0)?,
                    resets_at_ms: r.get(1)?,
                    message: r.get(2)?,
                    chat_seq: r.get::<_, Option<i64>>(3)?.map(|s| s as u64),
                })
            },
        )
        .optional()
        .unwrap_or_else(|e| {
            tracing::warn!(agent = %id, error = %e, "reading limit stop failed");
            None
        })
}

fn put(store: &Store, id: &AgentId, stop: &LimitStop) {
    if let Err(e) = store.conn().execute(
        "INSERT OR REPLACE INTO limit_stops (agent_id, since_ms, resets_at_ms, message, chat_seq)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            id.as_str(),
            stop.since_ms,
            stop.resets_at_ms,
            stop.message,
            stop.chat_seq.map(|s| s as i64)
        ],
    ) {
        tracing::warn!(agent = %id, error = %e, "saving limit stop failed");
    }
}

pub fn forget(store: &Store, id: &AgentId) -> bool {
    store
        .conn()
        .execute(
            "DELETE FROM limit_stops WHERE agent_id = ?1",
            params![id.as_str()],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
}

fn last_chat_item(store: &Store, id: &AgentId) -> Option<(u64, AcpItem)> {
    let (seq, json) = store
        .conn()
        .query_row(
            "SELECT seq, item FROM acp_items WHERE agent_id = ?1 ORDER BY seq DESC LIMIT 1",
            params![id.as_str()],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, String>(1)?)),
        )
        .optional()
        .ok()??;
    Some((seq, serde_json::from_str(&json).ok()?))
}

fn prompted_in_chat_since(store: &Store, id: &AgentId, seq: u64) -> bool {
    let Ok(items) = store.acp_items_after(id, seq) else {
        return false;
    };
    items.iter().any(|(_, json)| {
        matches!(
            serde_json::from_str::<AcpItem>(json),
            Ok(AcpItem::User { .. })
        )
    })
}

#[derive(Debug, Clone, Copy)]
pub struct Facts {
    pub resets_at_ms: i64,
    pub now_ms: i64,
    pub continue_after_limit: bool,
    pub archived_ended_or_routed_on: bool,
    pub prompted_since_stop: bool,
    pub running_or_needs_feedback: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Wait,
    Continue,
    Offer,
    Forget,
}

pub fn next(f: &Facts) -> Next {
    if f.archived_ended_or_routed_on || f.prompted_since_stop {
        return Next::Forget;
    }
    if f.now_ms < f.resets_at_ms + PROVIDER_ROUNDS_RESET_MS || f.running_or_needs_feedback {
        return Next::Wait;
    }
    if f.continue_after_limit {
        Next::Continue
    } else {
        Next::Offer
    }
}

pub fn chat_stop(item: &AcpItem) -> Option<DetectedError> {
    let AcpItem::Notice { text, diagnostic } = item else {
        return None;
    };
    let retry_after_secs = if let Some(diagnostic) = diagnostic {
        if diagnostic.kind != ProviderDiagnosticKind::ProviderError
            || diagnostic.code != ProviderDiagnosticCode::UsageLimit
        {
            return None;
        }
        diagnostic.retry_after_secs
    } else {
        if !detect::explicit_usage_limit(text) {
            return None;
        }
        detect::retry_after_secs(text)
    };
    Some(DetectedError {
        kind: ProviderErrorKind::UsageLimit,
        message: text.clone(),
        resets_at_ms: retry_after_secs
            .map(|secs| now_ms().saturating_add(secs.saturating_mul(1000))),
    })
}

impl Daemon {
    pub fn continue_after_limits(self: &Arc<Self>) {
        let Ok((_, _, agents, _)) = self.store.load_tree() else {
            return;
        };
        let now = now_ms();
        let continue_after_limit = Config::load().continue_after_limit;
        for agent in &agents {
            if !agent.archived && !agent.is_ended() {
                self.note_limit_stop(agent, now);
            }
            let Some(stop) = get(&self.store, &agent.id) else {
                continue;
            };
            let facts = Facts {
                resets_at_ms: stop.resets_at_ms,
                now_ms: now,
                continue_after_limit,
                archived_ended_or_routed_on: agent.archived
                    || agent.is_ended()
                    || self.store.was_routed_on(&agent.id).unwrap_or(false),
                prompted_since_stop: stop
                    .chat_seq
                    .is_some_and(|seq| prompted_in_chat_since(&self.store, &agent.id, seq)),
                running_or_needs_feedback: matches!(
                    agent.status,
                    AgentStatus::Running | AgentStatus::NeedsFeedback
                ),
            };
            match next(&facts) {
                Next::Forget => self.forget_limit_stop(&agent.id),
                Next::Continue => {
                    let daemon = self.clone();
                    let id = agent.id.clone();
                    tokio::spawn(async move {
                        if daemon.pending_ends.lock().unwrap().contains_key(&id) {
                            return;
                        }
                        tracing::info!(agent = %id, "continue after the usage limit reset");
                        if let Err(e) = daemon.continue_after_limit(&id).await {
                            tracing::warn!(agent = %id, "continue after limit failed: {e:#}");
                        }
                    });
                }
                Next::Wait | Next::Offer => self.restore_limit_error(&agent.id, &stop),
            }
        }
    }

    pub async fn continue_after_limit(self: &Arc<Self>, id: &AgentId) -> Result<()> {
        self.forget_limit_stop(id);
        if self.is_acp_agent(id) {
            self.acp_prompt(id, PROMPT).await
        } else {
            self.type_into_agent(id, PROMPT).await
        }
    }

    pub(crate) fn forget_limit_stop(&self, id: &AgentId) {
        forget(&self.store, id);
        self.clear_provider_error(id, None);
    }

    fn note_limit_stop(&self, agent: &Agent, now: i64) {
        if matches!(
            agent.status,
            AgentStatus::Running | AgentStatus::NeedsFeedback
        ) || get(&self.store, &agent.id).is_some()
        {
            return;
        }
        let chat = (agent.backend == Backend::Chat)
            .then(|| last_chat_item(&self.store, &agent.id))
            .flatten();
        let reported = self
            .provider_errors
            .get(&agent.id)
            .filter(|e| e.kind == ProviderErrorKind::UsageLimit);
        let stop = match reported {
            Some(error) => self
                .limit_reset_of(agent, Some(&error))
                .map(|resets_at_ms| LimitStop {
                    since_ms: error.since_ms,
                    resets_at_ms,
                    message: error.message,
                    chat_seq: chat.map(|(seq, _)| seq),
                }),
            None => self.chat_limit_stop(agent, chat, now),
        };
        if let Some(stop) = stop {
            tracing::info!(agent = %agent.id, resets_at_ms = stop.resets_at_ms, "stopped by the usage limit");
            put(&self.store, &agent.id, &stop);
        }
    }

    fn chat_limit_stop(
        &self,
        agent: &Agent,
        chat: Option<(u64, AcpItem)>,
        now: i64,
    ) -> Option<LimitStop> {
        if agent.status != AgentStatus::Finished
            || now - agent.status_changed_at > CHAT_STOP_SEEN_WITHIN_MS
        {
            return None;
        }
        let (seq, item) = chat?;
        let found = chat_stop(&item)?;
        let resets_at_ms = found
            .resets_at_ms
            .or_else(|| self.account_window_reset(agent))?;
        let message = found.message.clone();
        self.set_provider_error(
            agent,
            DetectedError {
                resets_at_ms: Some(resets_at_ms),
                ..found
            },
            Source::TurnEnd,
        );
        Some(LimitStop {
            since_ms: now,
            resets_at_ms,
            message,
            chat_seq: Some(seq),
        })
    }

    fn restore_limit_error(&self, id: &AgentId, stop: &LimitStop) {
        let restored = self.provider_errors.restore(
            id,
            ProviderError {
                kind: ProviderErrorKind::UsageLimit,
                since_ms: stop.since_ms,
                message: stop.message.clone(),
                resets_at_ms: Some(stop.resets_at_ms),
            },
        );
        if restored {
            let _ = self.broadcast_agent(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_chat_throttles_do_not_schedule_quota_continuation() {
        use berth_core::acp::ProviderDiagnostic;

        let notice = |text: &str, diagnostic| AcpItem::Notice {
            text: text.into(),
            diagnostic,
        };
        let diagnostic = |kind, code| {
            Some(ProviderDiagnostic {
                kind,
                code,
                retry_after_secs: Some(5),
            })
        };
        let throttled = diagnostic(
            ProviderDiagnosticKind::ProviderError,
            ProviderDiagnosticCode::RateLimit,
        );
        let quota = diagnostic(
            ProviderDiagnosticKind::ProviderError,
            ProviderDiagnosticCode::UsageLimit,
        );
        let retry = diagnostic(
            ProviderDiagnosticKind::ProviderRetry,
            ProviderDiagnosticCode::UsageLimit,
        );
        assert!(chat_stop(&notice("Temporary throttle", throttled)).is_none());
        assert!(chat_stop(&notice("API error 429: too many requests", None)).is_none());
        assert!(chat_stop(&notice("Provider is retrying", retry)).is_none());
        assert!(chat_stop(&notice("Weekly limit reached", quota)).is_some());
        assert!(chat_stop(&notice("Weekly limit reached", None)).is_some());
    }

    const RESET: i64 = 1_000_000;

    fn facts(now_ms: i64) -> Facts {
        Facts {
            resets_at_ms: RESET,
            now_ms,
            continue_after_limit: true,
            archived_ended_or_routed_on: false,
            prompted_since_stop: false,
            running_or_needs_feedback: false,
        }
    }

    #[test]
    fn waits_until_the_reset_and_its_rounding_pass() {
        assert_eq!(next(&facts(RESET - 1)), Next::Wait);
        assert_eq!(
            next(&facts(RESET + PROVIDER_ROUNDS_RESET_MS - 1)),
            Next::Wait
        );
        assert_eq!(
            next(&facts(RESET + PROVIDER_ROUNDS_RESET_MS)),
            Next::Continue
        );
    }

    #[test]
    fn offers_instead_of_continuing_when_the_setting_is_off() {
        let f = Facts {
            continue_after_limit: false,
            ..facts(RESET + PROVIDER_ROUNDS_RESET_MS)
        };
        assert_eq!(next(&f), Next::Offer);
    }

    #[test]
    fn a_prompt_after_the_stop_or_leaving_forgets_it_even_before_the_reset() {
        let prompted = Facts {
            prompted_since_stop: true,
            ..facts(RESET - 1)
        };
        let left = Facts {
            archived_ended_or_routed_on: true,
            ..facts(RESET + PROVIDER_ROUNDS_RESET_MS)
        };
        assert_eq!(next(&prompted), Next::Forget);
        assert_eq!(next(&left), Next::Forget);
    }

    #[test]
    fn a_busy_agent_is_not_typed_into() {
        let f = Facts {
            running_or_needs_feedback: true,
            ..facts(RESET + PROVIDER_ROUNDS_RESET_MS)
        };
        assert_eq!(next(&f), Next::Wait);
    }

    #[test]
    fn only_a_usage_limit_notice_is_a_chat_stop() {
        let notice = |text: &str| AcpItem::Notice {
            text: text.into(),
            diagnostic: None,
        };
        let found = chat_stop(&notice(
            "The turn failed: You've hit your limit, try again in 2 hours",
        ))
        .unwrap();
        assert_eq!(found.kind, ProviderErrorKind::UsageLimit);
        assert!(found.resets_at_ms.is_some());
        assert!(chat_stop(&notice("The turn hit the token limit.")).is_none());
        assert!(chat_stop(&notice("The turn failed: overloaded")).is_none());
        assert!(chat_stop(&AcpItem::Assistant {
            text: "you've hit your limit".into()
        })
        .is_none());
    }
}
