use super::{AcpLive, Daemon};
use berth_core::acp::{AcpSessionState, OptionCategory};
use berth_core::{Agent, AgentId, AgentKind, ContextFill};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
enum SampleModel {
    #[default]
    Unconfirmed,
    Confirmed(String),
    Invalidated,
}

#[derive(Default)]
pub(super) struct Observation {
    pub(super) options_session: Option<String>,
    sample: SampleModel,
}

pub(super) struct ModelChange<'a>(&'a AtomicU64);

impl<'a> ModelChange<'a> {
    pub(super) fn begin(live: &'a AcpLive, option: &str) -> Option<Self> {
        if !is_durable(&live.provider_id) {
            return None;
        }
        let state = live.state.lock().unwrap();
        let is_model = state
            .options
            .iter()
            .any(|entry| entry.id == option && entry.category == OptionCategory::Model);
        if !is_model {
            return None;
        }
        live.changing_model.fetch_add(1, Ordering::SeqCst);
        Some(Self(&live.changing_model))
    }
}

impl Drop for ModelChange<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(super) fn is_durable(provider: &str) -> bool {
    AgentKind::of_provider(provider) == AgentKind::Antigravity
}

pub(super) fn model(state: &AcpSessionState) -> Option<&str> {
    let mut options = state
        .options
        .iter()
        .filter(|option| option.category == OptionCategory::Model);
    let option = options.next()?;
    let id = option.current.as_str();
    (options.next().is_none() && !matches!(id, "" | "default" | "auto")).then_some(id)
}

impl Daemon {
    // Keep ownership through the database operation: an old connection may
    // still have queued work with the same provider and native session id.
    fn with_context_owner<T>(
        &self,
        agent: &AgentId,
        live: &AcpLive,
        f: impl FnOnce() -> T,
    ) -> Option<T> {
        let sessions = self.acp.live.lock().unwrap();
        sessions
            .get(agent)
            .is_some_and(|active| ptr::eq(active.as_ref(), live))
            .then(f)
    }

    pub(super) fn acp_record_context(
        &self,
        agent: &AgentId,
        live: &AcpLive,
        session: Option<&str>,
        fill: ContextFill,
    ) {
        if !is_durable(&live.provider_id) {
            if live.state.lock().unwrap().context.replace(fill) != Some(fill) {
                self.acp_flush_tail(agent, live);
                self.acp_push_state(agent, live);
            }
            return;
        }
        let Some(sid) = live
            .current_session_id()
            .filter(|id| Some(id.as_str()) == session)
        else {
            return;
        };
        let changed = {
            let mut state = live.state.lock().unwrap();
            if live.changing_model.load(Ordering::SeqCst) != 0 {
                return;
            }
            let observation = live.context_observation.lock().unwrap();
            match &observation.sample {
                SampleModel::Confirmed(id)
                    if observation.options_session.as_deref() == Some(sid.as_str())
                        && model(&state) == Some(id.as_str()) =>
                {
                    let Some(saved) = self.with_context_owner(agent, live, || {
                        self.store
                            .remember_acp_context(agent, &live.provider_id, &sid, id, fill)
                    }) else {
                        return;
                    };
                    if let Err(error) = saved {
                        tracing::debug!(agent = %agent, %error, "chat context was not remembered");
                    }
                }
                SampleModel::Unconfirmed => {}
                SampleModel::Confirmed(_) | SampleModel::Invalidated => return,
            }
            state.context.replace(fill) != Some(fill)
        };
        if changed {
            self.acp_flush_tail(agent, live);
            self.acp_push_state(agent, live);
        }
    }

    pub(super) fn acp_reset_context(
        &self,
        agent: &AgentId,
        live: &AcpLive,
        state: &mut AcpSessionState,
    ) -> bool {
        let was_visible = state.context.take().is_some();
        // The previous turn may still report usage. Only a new prompt with
        // confirmed options can identify its replacement after a reset.
        if let Some(sid) = live
            .current_session_id()
            .filter(|_| is_durable(&live.provider_id))
        {
            live.context_observation.lock().unwrap().sample = SampleModel::Invalidated;
            self.acp_forget_context(agent, live, &sid);
        }
        was_visible
    }

    fn acp_forget_context(&self, agent: &AgentId, live: &AcpLive, sid: &str) {
        if let Some(Err(error)) = self.with_context_owner(agent, live, || {
            self.store.forget_acp_context(agent, &live.provider_id, sid)
        }) {
            tracing::debug!(agent = %agent, %error, "chat context was not cleared");
        }
    }

    pub(super) fn acp_restore_context(&self, agent: &AgentId, live: &AcpLive, sid: &str) {
        if !is_durable(&live.provider_id) {
            return;
        }
        let mut state = live.state.lock().unwrap();
        if live
            .context_observation
            .lock()
            .unwrap()
            .options_session
            .as_deref()
            == Some(sid)
        {
            if let Some(model) = model(&state) {
                state.context = self.stored_acp_context(agent, &live.provider_id, sid, Some(model));
            }
        }
    }

    pub(super) fn acp_context_prompt(&self, agent: &AgentId, live: &AcpLive, sid: &str) {
        if !is_durable(&live.provider_id) {
            return;
        }
        let state = live.state.lock().unwrap();
        let mut observation = live.context_observation.lock().unwrap();
        let reading = (live.changing_model.load(Ordering::SeqCst) == 0
            && observation.options_session.as_deref() == Some(sid))
        .then(|| model(&state))
        .flatten();
        observation.sample = if let Some(model) = reading {
            SampleModel::Confirmed(model.to_owned())
        } else {
            // A new call with no confirmed model must not restore a saved
            // reading from a previous model later on.
            self.acp_forget_context(agent, live, sid);
            SampleModel::Unconfirmed
        };
    }

    pub(super) fn acp_context_offline(&self, agent: &Agent) -> Option<ContextFill> {
        // With no explicit model, this is the last observed call's reading,
        // not an estimate for whatever the provider now defaults to.
        let provider = agent.acp_provider.as_deref().filter(|id| is_durable(id))?;
        self.stored_acp_context(
            &agent.id,
            provider,
            agent.session_id.as_deref()?,
            agent.model.as_deref(),
        )
    }

    fn stored_acp_context(
        &self,
        agent: &AgentId,
        provider: &str,
        sid: &str,
        model: Option<&str>,
    ) -> Option<ContextFill> {
        match self.store.acp_context(agent, provider, sid, model) {
            Ok(fill) => fill,
            Err(error) => {
                tracing::debug!(agent = %agent, %error, "chat context was not restored");
                None
            }
        }
    }
}
