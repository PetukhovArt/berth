pub mod auto;
pub mod config;
pub mod detect;
pub mod handoff;
pub mod limit_book;
pub mod limit_continue;
mod profile_handoff;
pub mod rules;

use crate::agent;
use crate::not_found;
use crate::registry::Daemon;
use crate::role_run;
use crate::status::HookEvent;
use anyhow::{bail, Context, Result};
use berth_core::host_text;
use berth_core::protocol::SessionRef;
use berth_core::ProviderErrorKind;
use berth_core::{
    Agent, AgentId, AgentKind, AgentStatus, Backend, EntityId, ProviderError, RouteAction,
    RouteSuggestion, UsageWindow,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedError {
    pub kind: ProviderErrorKind,
    pub message: String,
    pub resets_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    TurnEnd,
    Screen,
}

type LoadedRules = (Option<SystemTime>, Arc<rules::RouterFile>);

#[derive(Default)]
pub struct ProviderErrors {
    errors: Mutex<HashMap<AgentId, (ProviderError, Source)>>,
    suggestions: Mutex<HashMap<AgentId, RouteSuggestion>>,
    rules: Mutex<Option<LoadedRules>>,
    auto: auto::AutoRoutes,
    limits: limit_book::LimitBook,
    handoff_prompts: Mutex<HashMap<AgentId, String>>,
    profile_handoff: tokio::sync::Mutex<()>,
    screen_quiet_since: Mutex<HashMap<AgentId, (u64, i64)>>,
}

impl ProviderErrors {
    #[cfg(test)]
    pub(crate) fn set_test_rules(&self, toml: &str) {
        let mtime = std::fs::metadata(router_path())
            .and_then(|m| m.modified())
            .ok();
        *self.rules.lock().unwrap() = Some((mtime, Arc::new(rules::parse(toml).unwrap())));
    }

    pub fn get(&self, id: &AgentId) -> Option<ProviderError> {
        self.errors.lock().unwrap().get(id).map(|(e, _)| e.clone())
    }

    fn suggestion(&self, id: &AgentId) -> Option<RouteSuggestion> {
        self.suggestions.lock().unwrap().get(id).cloned()
    }

    fn set_suggestion(&self, id: &AgentId, suggestion: Option<RouteSuggestion>) -> bool {
        let mut map = self.suggestions.lock().unwrap();
        if map.get(id) == suggestion.as_ref() {
            return false;
        }
        match suggestion {
            Some(s) => map.insert(id.clone(), s),
            None => map.remove(id),
        };
        true
    }

    fn set(
        &self,
        id: &AgentId,
        found: DetectedError,
        source: Source,
        window_reset: Option<i64>,
    ) -> bool {
        let mut map = self.errors.lock().unwrap();
        let since_ms = match map.get(id) {
            Some((old, _)) if old.kind == found.kind => {
                if old.message == found.message {
                    return false;
                }
                old.since_ms
            }
            _ => now_ms(),
        };
        let resets_at_ms = found.resets_at_ms.or(match found.kind {
            ProviderErrorKind::UsageLimit => window_reset,
            _ => None,
        });
        map.insert(
            id.clone(),
            (
                ProviderError {
                    kind: found.kind,
                    since_ms,
                    message: found.message,
                    resets_at_ms,
                },
                source,
            ),
        );
        true
    }

    fn restore(&self, id: &AgentId, error: ProviderError) -> bool {
        let mut map = self.errors.lock().unwrap();
        if map.contains_key(id) {
            return false;
        }
        map.insert(id.clone(), (error, Source::TurnEnd));
        true
    }

    fn clear(&self, id: &AgentId, only: Option<Source>) -> bool {
        let mut map = self.errors.lock().unwrap();
        match map.get(id) {
            Some((_, source)) if only.is_none_or(|o| o == *source) => {
                map.remove(id);
                true
            }
            _ => false,
        }
    }

    fn note_screen_end(&self, id: &AgentId, end_seq: u64, now_ms: i64) {
        let mut quiet = self.screen_quiet_since.lock().unwrap();
        match quiet.get(id) {
            Some((seen, _)) if *seen == end_seq => {}
            _ => {
                quiet.insert(id.clone(), (end_seq, now_ms));
            }
        }
    }

    fn screen_quiet_since(&self, id: &AgentId) -> Option<i64> {
        self.screen_quiet_since
            .lock()
            .unwrap()
            .get(id)
            .map(|(_, since)| *since)
    }

    fn router_file(&self) -> Arc<rules::RouterFile> {
        let path = router_path();
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let mut cache = self.rules.lock().unwrap();
        if let Some((at, file)) = cache.as_ref() {
            if *at == mtime {
                return file.clone();
            }
        }
        let file = Arc::new(load_router_file(&path));
        if file.is_auto() {
            tracing::info!("router mode is auto");
        }
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        *cache = Some((mtime, file.clone()));
        file
    }
}

pub fn router_path() -> PathBuf {
    berth_core::paths::config_path().with_file_name("router.toml")
}

fn load_router_file(path: &std::path::Path) -> rules::RouterFile {
    match std::fs::read_to_string(path) {
        Ok(text) => rules::parse(&text).unwrap_or_else(|err| {
            tracing::warn!("ignoring {}: {err}", path.display());
            rules::RouterFile::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let file = rules::RouterFile::default();
            if let Err(err) = rules::render(&file)
                .map_err(anyhow::Error::msg)
                .and_then(|text| Ok(std::fs::write(path, text)?))
            {
                tracing::warn!("could not write {}: {err}", path.display());
            }
            file
        }
        Err(err) => {
            tracing::warn!("could not read {}: {err}", path.display());
            rules::RouterFile::default()
        }
    }
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn kind_label(kind: ProviderErrorKind) -> &'static str {
    match kind {
        ProviderErrorKind::Overloaded => "provider overloaded",
        ProviderErrorKind::Server => "provider server error",
        ProviderErrorKind::Network => "network error",
        ProviderErrorKind::UsageLimit => "usage limit",
        ProviderErrorKind::Auth => "authentication error",
        ProviderErrorKind::Model => "model not available",
        ProviderErrorKind::Other => "API error",
    }
}

fn window_reset(windows: &[UsageWindow], kind: AgentKind) -> Option<i64> {
    windows
        .iter()
        .filter(|w| w.kind == kind && w.used_percent >= rules::FULL_PERCENT)
        .map(|w| w.resets_at_ms)
        .max()
}

fn may_route(status: AgentStatus, error: Option<&ProviderError>) -> bool {
    error.is_some() || matches!(status, AgentStatus::Finished | AgentStatus::NeedsFeedback)
}

fn stuck_long_enough(
    status: AgentStatus,
    error: Option<&ProviderError>,
    screen_quiet_since: Option<i64>,
    now_ms: i64,
) -> bool {
    let lasted = |since: i64| now_ms - since >= auto::STUCK_MS;
    status != AgentStatus::Running
        || (error.is_some_and(|e| lasted(e.since_ms)) && screen_quiet_since.is_some_and(lasted))
}

impl Daemon {
    pub(crate) fn decorate_route(&self, agent: &mut Agent) {
        agent.provider_error = self.provider_errors.get(&agent.id);
        agent.route_suggestion = self.provider_errors.suggestion(&agent.id);
        agent.routed_from = self.store.routed_from(&agent.id).ok().flatten();
    }

    fn route_windows(&self) -> Vec<UsageWindow> {
        let mut windows = crate::usage_limits::cached();
        windows.extend(self.provider_errors.limits.as_full_windows(now_ms()));
        windows
    }

    fn note_kind_limited(&self, agent: &Agent, error: &ProviderError) {
        if agent
            .acp_provider
            .as_deref()
            .is_some_and(berth_core::AgentKind::is_named_profile)
        {
            return;
        }
        if error.kind == ProviderErrorKind::UsageLimit {
            self.provider_errors
                .limits
                .note(agent.kind, error.resets_at_ms, now_ms());
        }
    }

    fn set_provider_error(&self, agent: &Agent, found: DetectedError, source: Source) {
        let reset = self.account_window_reset(agent);
        if self.provider_errors.set(&agent.id, found, source, reset) {
            if source == Source::TurnEnd {
                if let Some(error) = self.provider_errors.get(&agent.id) {
                    self.note_kind_limited(agent, &error);
                }
            }
            self.refresh_route_suggestion(agent);
            let _ = self.broadcast_agent(&agent.id);
        }
    }

    fn clear_provider_error(&self, id: &AgentId, only: Option<Source>) {
        if self.provider_errors.clear(id, only) {
            if let Ok(Some(agent)) = self.store.get_agent(id) {
                self.refresh_route_suggestion(&agent);
            }
            let _ = self.broadcast_agent(id);
        }
    }

    pub(crate) fn clear_chat_route_error(&self, id: &AgentId) {
        self.provider_errors.auto.turn_started(id);
        self.forget_limit_stop(id);
    }

    pub(crate) fn note_chat_usage_limit(self: &Arc<Self>, id: &AgentId, found: DetectedError) {
        let Ok(Some(agent)) = self.store.get_agent(id) else {
            return;
        };
        if !agent.is_ended()
            && !agent.archived
            && matches!(role_run::has_launch(&self.store, id), Ok(false))
        {
            self.set_provider_error(&agent, found, Source::TurnEnd);
            self.auto_route(&agent);
        }
    }

    fn chat_limit_can_route(&self, agent: &Agent, error: Option<&ProviderError>) -> bool {
        agent.status == AgentStatus::Finished
            && error.is_some_and(|error| error.kind == ProviderErrorKind::UsageLimit)
            && matches!(role_run::has_launch(&self.store, &agent.id), Ok(false))
    }

    pub(crate) fn note_chat_role_failure(
        self: &Arc<Self>,
        id: &AgentId,
        code: i64,
        message: &str,
    ) -> bool {
        if role_run::pending_launch(&self.store, id)
            .ok()
            .flatten()
            .is_none()
        {
            return false;
        }
        let Ok(Some(agent)) = self.store.get_agent(id) else {
            return false;
        };
        let Some(kind) = u64::try_from(code)
            .ok()
            .and_then(detect::classify_status)
            .or_else(|| detect::classify(message))
            .filter(|kind| !matches!(kind, ProviderErrorKind::Auth | ProviderErrorKind::Other))
        else {
            return false;
        };
        self.set_provider_error(
            &agent,
            DetectedError {
                kind,
                message: message.to_owned(),
                resets_at_ms: detect::retry_after_secs(message)
                    .map(|seconds| now_ms().saturating_add(seconds.saturating_mul(1000))),
            },
            Source::TurnEnd,
        );
        self.auto_route(&agent);
        true
    }

    fn screen_error(&self, agent: &Agent) -> Option<DetectedError> {
        self.screen_scan(agent).and_then(|(_, found)| found)
    }

    fn screen_scan(&self, agent: &Agent) -> Option<(u64, Option<DetectedError>)> {
        let session = self.session(&SessionRef::Agent(agent.id.clone()))?;
        let (base, bytes) = session.snapshot(None);
        let end_seq = base + bytes.len() as u64;
        Some((end_seq, self.unechoed_screen_error(agent, &bytes)))
    }

    fn unechoed_screen_error(&self, agent: &Agent, bytes: &[u8]) -> Option<DetectedError> {
        let found = detect::from_screen_text(agent.kind, &detect::screen_text(bytes))?;
        let echoed = self
            .provider_errors
            .handoff_prompts
            .lock()
            .unwrap()
            .get(&agent.id)
            .is_some_and(|prompt| detect::echoes(prompt, &found.message));
        (!echoed).then_some(found)
    }

    fn route_suggestion_for(&self, agent: &Agent) -> Option<RouteSuggestion> {
        if agent.archived
            || agent.is_ended()
            || self.store.was_routed_on(&agent.id).unwrap_or(false)
        {
            return None;
        }
        let error = self.provider_errors.get(&agent.id);
        if !may_route(agent.status, error.as_ref()) {
            return None;
        }
        let file = self.provider_errors.router_file();
        let windows = self.route_windows();
        let now = now_ms();
        let role = role_run::pending_launch(&self.store, &agent.id)
            .ok()
            .flatten();
        if (role.is_none()
            && agent.backend == Backend::Chat
            && !self.chat_limit_can_route(agent, error.as_ref()))
            || role.as_ref().is_some_and(|launch| {
                error.is_none()
                    || launch.is_provisional()
                    || launch.brief.is_none()
                    || !self.can_handoff_role(&agent.id)
            })
        {
            return None;
        }
        rules::pick_for(
            &file,
            &rules::Facts {
                kind: agent.kind,
                model: agent.model.as_deref(),
                status: agent.status,
                error: error.as_ref(),
                windows: &windows,
                now_ms: now,
            },
            role.as_ref().and_then(|launch| launch.run.stage.as_deref()),
            role.as_ref().map(|launch| launch.run.role.as_str()),
        )
        .map(|picked| picked.suggestion)
        .or_else(|| {
            let origin_free = |kind| {
                windows
                    .iter()
                    .all(|w| w.kind != kind || w.used_percent < rules::FULL_PERCENT)
            };
            error
                .is_none()
                .then(|| {
                    self.provider_errors.auto.due_return(
                        &agent.id,
                        agent.kind,
                        agent.model.as_deref(),
                        now,
                    )
                })
                .flatten()
                .filter(|s| match &s.action {
                    RouteAction::ContinueIn { kind, .. } => origin_free(*kind),
                    RouteAction::SwitchModel { .. } => origin_free(agent.kind),
                })
        })
    }

    fn route_depth(&self, id: &AgentId) -> u32 {
        let mut depth = 0;
        let mut at = id.clone();
        while let Ok(Some(from)) = self.store.routed_from(&at) {
            depth += 1;
            if depth >= 64 {
                break;
            }
            at = from;
        }
        depth
    }

    fn auto_route(self: &Arc<Self>, agent: &Agent) {
        let daemon = self.clone();
        let id = agent.id.clone();
        tokio::spawn(async move {
            if let Ok(Some(agent)) = daemon.store.get_agent(&id) {
                daemon.auto_route_live(&agent).await;
            }
        });
    }

    async fn auto_route_live(self: &Arc<Self>, agent: &Agent) {
        let file = self.provider_errors.router_file();
        if self.shutdown.is_cancelled()
            || !file.is_auto()
            || agent.archived
            || agent.is_ended()
            || self.store.was_routed_on(&agent.id).unwrap_or(false)
        {
            return;
        }
        let error = self.provider_errors.get(&agent.id);
        let now = now_ms();
        if !may_route(agent.status, error.as_ref())
            || !stuck_long_enough(
                agent.status,
                error.as_ref(),
                self.provider_errors.screen_quiet_since(&agent.id),
                now,
            )
        {
            return;
        }
        if let Some(error) = &error {
            self.note_kind_limited(agent, error);
        }
        let windows = self.route_windows();
        let role = role_run::pending_launch(&self.store, &agent.id)
            .ok()
            .flatten();
        if (role.is_some() && error.is_none())
            || (agent.backend == Backend::Chat
                && role.is_none()
                && !self.chat_limit_can_route(agent, error.as_ref()))
        {
            return;
        }
        let stage = role.as_ref().and_then(|launch| launch.run.stage.as_deref());
        let role_name = role.as_ref().map(|launch| launch.run.role.as_str());
        let facts = rules::Facts {
            kind: agent.kind,
            model: agent.model.as_deref(),
            status: agent.status,
            error: error.as_ref(),
            windows: &windows,
            now_ms: now,
        };
        let id = &agent.id;
        if role.as_ref().is_some_and(|launch| {
            launch.is_provisional() || launch.brief.is_none() || !self.can_handoff_role(id)
        }) {
            return;
        }
        let still_current = || {
            !self.shutdown.is_cancelled()
                && self.provider_errors.router_file().is_auto()
                && self.provider_errors.get(id).as_ref() == error.as_ref()
                && role.as_ref().is_none_or(|expected| {
                    role_run::pending_launch(&self.store, id)
                        .ok()
                        .flatten()
                        .is_some_and(|actual| {
                            actual.hub_key == expected.hub_key && actual.work == expected.work
                        })
                })
        };
        let mut unavailable = Vec::new();
        let mut rejected = Vec::<(AgentKind, Option<String>)>::new();
        let mut admission = false;
        let mut successor = None;
        while let Some(picked) =
            rules::pick_for_available(&file, &facts, stage, role_name, |kind, model| {
                !unavailable.contains(&kind)
                    && !rejected
                        .iter()
                        .any(|(k, m)| *k == kind && m.as_deref() == model)
            })
        {
            let action = picked.suggestion.action.clone();
            let (kind, model) = match &action {
                RouteAction::ContinueIn { kind, model } => (*kind, model.clone()),
                RouteAction::SwitchModel { model } => (agent.kind, model.clone()),
            };
            if kind != agent.kind && !self.cli_available(kind).await {
                unavailable.push(kind);
                continue;
            }
            if !still_current() {
                break;
            }
            if !admission {
                // Role replacements are bounded by the durable route depth.
                // A failed new provider must not spend the old source's cooldown.
                let cooldown_key = match &role {
                    Some(launch) => format!(
                        "factory/{}/{}/{id}/{}",
                        launch.hub_key, launch.work, picked.rule.id
                    ),
                    None => format!("{id}/{}", picked.rule.id),
                };
                let attempt = auto::Attempt {
                    agent: id,
                    rule_id: &cooldown_key,
                    cooldown_ms: picked.cooldown_ms(),
                    hops_before: self.route_depth(id),
                    hop_cap: file.hop_cap_for(stage, role_name),
                    now_ms: now,
                };
                if let Err(why) = self.provider_errors.auto.begin(&attempt) {
                    tracing::debug!(agent = %id, rule = %picked.rule.id, ?why, "auto route held back");
                    return;
                }
                admission = true;
            }
            tracing::info!(agent = %id, rule = %picked.rule.id, ?action, "auto route");
            let result = if role.is_none() && matches!(action, RouteAction::SwitchModel { .. }) {
                self.switch_agent_model_with_effort(id, model.clone(), picked.effort)
                    .await
                    .map(|_| None)
            } else {
                self.continue_agent_in_with_effort(id, kind, model.clone(), picked.effort, false)
                    .await
                    .map(|created| match created {
                        EntityId::Agent(new) => Some(new),
                        _ => None,
                    })
            };
            match result {
                Ok(new) => {
                    successor = new;
                    break;
                }
                Err(error) => {
                    tracing::warn!(agent = %id, "auto route failed: {error:#}");
                    // Trying another candidate is safe only while the older
                    // Agent demonstrably still owns the original work.
                    if role.is_none() || !still_current() {
                        break;
                    }
                    rejected.push((kind, model));
                }
            }
        }
        if admission {
            // A factory successor has a durable route edge and its own turn.
            // Do not re-mark it as switched if its start hook already ran.
            self.provider_errors.auto.finish(
                id,
                if role.is_none() {
                    successor.as_ref()
                } else {
                    None
                },
            );
        }
    }

    fn can_handoff_role(&self, id: &AgentId) -> bool {
        !crate::model_access::is_leased(&self.store, id)
            && crate::machine_work::isolation_of(&self.store, id)
                .is_none_or(|(isolation, _)| isolation == berth_core::machines::Isolation::Host)
            && self.role_process_group(id).is_some()
    }

    fn role_process_group(&self, id: &AgentId) -> Option<crate::pty::kill::ProcessGroup> {
        if self.is_acp_agent(id) {
            self.acp_role_process_group(id)
        } else {
            self.session(&SessionRef::Agent(id.clone()))
                .map(|session| session.role_process_group())
        }
        .filter(crate::pty::kill::ProcessGroup::supports_fence)
    }

    fn account_window_reset(&self, agent: &Agent) -> Option<i64> {
        if agent
            .acp_provider
            .as_deref()
            .is_some_and(berth_core::AgentKind::is_named_profile)
        {
            return None;
        }
        window_reset(&crate::usage_limits::cached(), agent.kind)
    }

    fn limit_reset_of(&self, agent: &Agent, error: Option<&ProviderError>) -> Option<i64> {
        if agent
            .acp_provider
            .as_deref()
            .is_some_and(berth_core::AgentKind::is_named_profile)
        {
            return error.and_then(|reported| reported.resets_at_ms);
        }
        error.and_then(|e| e.resets_at_ms).or_else(|| {
            let windows = crate::usage_limits::cached();
            window_reset(&windows, agent.kind)
        })
    }

    fn refresh_route_suggestion(&self, agent: &Agent) -> bool {
        let suggestion = self.route_suggestion_for(agent);
        self.provider_errors.set_suggestion(&agent.id, suggestion)
    }

    pub fn route_hook_event(
        self: &Arc<Self>,
        id: &AgentId,
        event: &HookEvent,
        reported: Option<DetectedError>,
    ) {
        match event {
            HookEvent::UserPromptSubmit => {
                self.provider_errors.auto.turn_started(id);
                self.forget_limit_stop(id);
            }
            HookEvent::SessionStart { .. } => self.clear_provider_error(id, None),
            HookEvent::Stop => {
                let Ok(Some(agent)) = self.store.get_agent(id) else {
                    return;
                };
                let found = reported
                    .or_else(|| {
                        agent::transcripts(agent.kind)
                            .then(|| self.transcript_path(id))
                            .flatten()
                            .and_then(|p| detect::from_transcript(&p))
                    })
                    .or_else(|| self.screen_error(&agent));
                match found {
                    Some(found) => {
                        tracing::info!(agent = %id, kind = ?found.kind, "provider error at turn end");
                        self.set_provider_error(&agent, found, Source::TurnEnd);
                    }
                    None => {
                        if self.provider_errors.limits.lift(agent.kind) {
                            tracing::info!(agent = %id, kind = ?agent.kind, "limit lifted by a clean turn");
                        }
                    }
                }
                if let Ok(Some(agent)) = self.store.get_agent(id) {
                    if self.refresh_route_suggestion(&agent) {
                        let _ = self.broadcast_agent(id);
                    }
                    self.auto_route(&agent);
                }
            }
            _ => {}
        }
    }

    pub fn scan_provider_errors(self: &Arc<Self>) {
        let Ok((_, _, agents, _)) = self.store.load_tree() else {
            return;
        };
        for agent in agents.iter().filter(|a| !a.archived && !a.is_ended()) {
            if agent.status == AgentStatus::Running {
                let Some((end_seq, found)) = self.screen_scan(agent) else {
                    continue;
                };
                self.provider_errors
                    .note_screen_end(&agent.id, end_seq, now_ms());
                match found {
                    Some(found) => {
                        if self.provider_errors.get(&agent.id).is_none() {
                            tracing::info!(agent = %agent.id, kind = ?found.kind, "provider error on screen");
                            self.recheck_after_stuck(agent);
                        }
                        self.set_provider_error(agent, found, Source::Screen)
                    }
                    None => self.clear_provider_error(&agent.id, Some(Source::Screen)),
                }
            }
            if self.refresh_route_suggestion(agent) {
                let _ = self.broadcast_agent(&agent.id);
            }
            self.auto_route(agent);
        }
    }

    fn recheck_after_stuck(self: &Arc<Self>, agent: &Agent) {
        let daemon = self.clone();
        let id = agent.id.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(
                auto::STUCK_MS as u64 + 500,
            ))
            .await;
            let Ok(Some(agent)) = daemon.store.get_agent(&id) else {
                return;
            };
            if let Some((end_seq, _)) = daemon.screen_scan(&agent) {
                daemon
                    .provider_errors
                    .note_screen_end(&id, end_seq, now_ms());
            }
            daemon.auto_route_live(&agent).await;
        });
    }

    pub async fn switch_agent_model(
        self: &Arc<Self>,
        id: &AgentId,
        model: Option<String>,
    ) -> Result<()> {
        if let Some(role) = role_run::pending_launch(&self.store, id)? {
            let agent = self.store.get_agent(id)?.with_context(not_found::agent)?;
            let effort = self.role_suggestion_effort(
                &agent,
                &role,
                &RouteAction::SwitchModel {
                    model: model.clone(),
                },
            );
            self.continue_agent_in_with_effort(id, agent.kind, model, effort, false)
                .await?;
            return Ok(());
        }
        if role_run::has_launch(&self.store, id)? {
            bail!("this role has already reported or stopped");
        }
        self.switch_agent_model_with_effort(id, model, None).await
    }

    async fn switch_agent_model_with_effort(
        self: &Arc<Self>,
        id: &AgentId,
        model: Option<String>,
        effort: Option<String>,
    ) -> Result<()> {
        let agent = self.store.get_agent(id)?.with_context(not_found::agent)?;
        if agent.session_id.is_none() {
            bail!(host_text!(
                "daemon.noConversationYet",
                "the agent has no conversation to resume yet"
            ));
        }
        let model = clean_model(model)?;
        crate::model_access::check_model(&self.store, id, model.as_deref())?;
        let error = self.provider_errors.get(id);
        self.provider_errors.auto.drop_return(id);
        if let Some(resets_at_ms) = error.as_ref().and_then(|e| e.resets_at_ms) {
            self.provider_errors.auto.offer_return(
                id,
                auto::ReturnOffer {
                    kind: agent.kind,
                    model: agent.model.clone(),
                    resets_at_ms,
                },
            );
        }
        self.store.set_agent_model(id, model.as_deref())?;
        if effort.is_some() {
            self.store.set_agent_effort(id, effort.as_deref())?;
        }
        limit_continue::forget(&self.store, id);
        self.provider_errors.clear(id, None);
        self.provider_errors.set_suggestion(id, None);
        tracing::info!(agent = %id, model = ?model, "switch agent model");
        self.restart_agent(id).await
    }

    pub async fn continue_agent_in(
        self: &Arc<Self>,
        id: &AgentId,
        kind: AgentKind,
        model: Option<String>,
    ) -> Result<EntityId> {
        let effort = if let Some(role) = role_run::pending_launch(&self.store, id)? {
            let agent = self.store.get_agent(id)?.with_context(not_found::agent)?;
            self.role_suggestion_effort(
                &agent,
                &role,
                &RouteAction::ContinueIn {
                    kind,
                    model: model.clone(),
                },
            )
        } else {
            None
        };
        self.continue_agent_in_with_effort(id, kind, model, effort, true)
            .await
    }

    fn role_suggestion_effort(
        &self,
        agent: &Agent,
        role: &role_run::RoleLaunch,
        action: &RouteAction,
    ) -> Option<String> {
        let error = self.provider_errors.get(&agent.id);
        let windows = self.route_windows();
        let file = self.provider_errors.router_file();
        rules::pick_for(
            &file,
            &rules::Facts {
                kind: agent.kind,
                model: agent.model.as_deref(),
                status: agent.status,
                error: error.as_ref(),
                windows: &windows,
                now_ms: now_ms(),
            },
            role.run.stage.as_deref(),
            Some(&role.run.role),
        )
        .filter(|picked| &picked.suggestion.action == action)
        .and_then(|picked| picked.effort)
    }

    async fn handoff_context(&self, old: &Agent, error: Option<&ProviderError>) -> Result<String> {
        let id = &old.id;
        let transcript = self.transcript_path(id);
        let chat = if old.backend == Backend::Chat {
            handoff::chat_conversation(self.acp_transcript(id, 0)?)
        } else {
            handoff::Conversation::default()
        };
        let conversation = if chat.first_prompt.is_none() && chat.recent.is_empty() {
            transcript
                .as_deref()
                .map(handoff::conversation)
                .unwrap_or_default()
        } else {
            chat
        };
        let git = match self.store.get_worktree(&old.worktree_id)? {
            Some(w) => handoff::git_state(&w.path).await,
            None => None,
        };
        let task_note = self.store.task_note_for_agent(id).ok();
        let reason = error.map_or("the user moved it to another agent", |error| {
            kind_label(error.kind)
        });
        Ok(handoff::handoff_prompt(&handoff::Handoff {
            old,
            task_note,
            conversation,
            git,
            transcript,
            error,
            reason,
        }))
    }

    async fn continue_agent_in_with_effort(
        self: &Arc<Self>,
        id: &AgentId,
        kind: AgentKind,
        model: Option<String>,
        effort: Option<String>,
        manual_switch: bool,
    ) -> Result<EntityId> {
        let old = self.store.get_agent(id)?.with_context(not_found::agent)?;
        let model = clean_model(model)?;
        let error = self.provider_errors.get(id);
        let handoff = self.handoff_context(&old, error.as_ref()).await?;
        let role = role_run::pending_launch(&self.store, id)?;
        if role.is_none() && role_run::has_launch(&self.store, id)? {
            bail!("this role has already reported or stopped");
        }
        if role.is_some() && !self.can_handoff_role(id) {
            bail!("this role needs its original Machine, process fence or model lease; handoff did not start");
        }
        if role.is_some()
            && cfg!(windows)
            && crate::acp::providers::default_chat(&crate::config::Config::load().providers, kind)
                .is_none()
        {
            bail!("the replacement would run in Windows ConPTY without a process fence");
        }
        let source_process = role
            .as_ref()
            .map(|_| {
                self.role_process_group(id)
                    .context("cannot verify the original role's process tree on this Machine")
            })
            .transpose()?;
        let prompt = match &role {
            Some(launch) => {
                let brief = launch.brief.as_deref().context(
                    "the role was started without a saved brief; refusing a partial handoff",
                )?;
                let attempt = AgentId::generate();
                format!(
                    "{brief}\n\n[berth] Attempt {attempt}. The preceding attempt did not finish. Check the existing worktree and evidence before acting; do not repeat completed side effects.\n\n{handoff}"
                )
            }
            None => handoff,
        };
        let mut spec = self.sibling_spec(id, Some(kind), &prompt, None)?;
        if manual_switch && role.is_none() && old.backend == Backend::Terminal {
            if let Some(terminal) = crate::agent::terminal(kind) {
                let worktree = self
                    .store
                    .get_worktree(&spec.worktree)?
                    .with_context(not_found::worktree)?;
                let dir = crate::workspace_worktree::launch_dir(&self.store, &worktree);
                if let Err(error) = (terminal.trust_dir)(&dir) {
                    tracing::warn!(%error, cwd = %dir.display(), "trusting the handoff folder failed");
                }
            }
        }
        if model.is_some() || role.is_some() {
            spec.model = model;
        }
        if effort.is_some() || role.is_some() {
            spec.effort = effort;
        }
        if role.is_some() {
            spec.definition = old.definition.clone();
        }
        let requested_model = spec.model.clone();
        let requested_effort = spec.effort.clone();
        let provisional = role.as_ref().map(|launch| {
            let mut next = launch.clone();
            let work = format!("handoff/{}", AgentId::generate().as_str());
            next.work = work.clone();
            spec.role = Some(next);
            // Do not dispatch a side-effectful prompt before the new Agent
            // owns the original work record.
            spec.starting_prompt = None;
            work
        });
        tracing::info!(agent = %id, to = ?kind, "continue agent in another kind");
        let created = if role.is_some() {
            self.create_agent_by_default(spec).await?
        } else {
            self.create_agent_with_backend(spec, Some(old.backend))
                .await?
        };
        if let EntityId::Agent(new_id) = &created {
            if let Some((launch, provisional)) = role.as_ref().zip(provisional.as_deref()) {
                if self.role_process_group(new_id).is_none() {
                    let _ = self.end_agent(new_id);
                    bail!("the replacement did not establish its own managed process tree");
                }
                if self.is_acp_agent(new_id) {
                    let readiness = tokio::time::timeout(
                        std::time::Duration::from_secs(30),
                        self.prepare_acp_route(
                            new_id,
                            requested_model.as_deref(),
                            requested_effort.as_deref(),
                        ),
                    )
                    .await
                    .context("the replacement did not become ready in 30 seconds")
                    .and_then(|result| result);
                    if let Err(error) = readiness {
                        let _ = self.end_agent(new_id);
                        return Err(error.context(
                            "the replacement did not accept its configured model and effort",
                        ));
                    }
                }
                let Some(source_process) = source_process.as_ref().filter(|original| {
                    self.role_process_group(id)
                        .is_some_and(|current| original.same_group(&current))
                }) else {
                    let _ = self.end_agent(new_id);
                    bail!("the original role's process changed before handoff");
                };
                match role_run::finish_handoff(
                    &self.store,
                    id,
                    new_id,
                    launch,
                    provisional,
                    &prompt,
                ) {
                    Ok(true) => {
                        if source_process.fence().await {
                            if let Err(error) = self.end_agent(id) {
                                tracing::warn!(agent = %id, %error, "ending the stopped role failed");
                            }
                            crate::role_dispatch::fence_confirmed(&self.store.conn(), new_id)?;
                        } else {
                            self.block_uncertain_dispatch(
                                new_id,
                                "could not confirm the replaced role's process tree was stopped",
                            );
                        }
                    }
                    Ok(false) => {
                        let _ = self.end_agent(new_id);
                        bail!("the original role already reported or was replaced");
                    }
                    Err(error) => {
                        let _ = self.end_agent(new_id);
                        return Err(error);
                    }
                }
            }
            if role.is_none() {
                self.provider_errors
                    .handoff_prompts
                    .lock()
                    .unwrap()
                    .insert(new_id.clone(), detect::echo_key(&prompt));
                self.store.set_routed_from(new_id, id)?;
                if let Err(error) = self.end_agent(id) {
                    tracing::warn!(agent = %id, %error, "ending the moved session failed");
                }
            }
            let limited = role.is_none()
                && error
                    .as_ref()
                    .is_none_or(|e| e.kind == ProviderErrorKind::UsageLimit);
            if let Some(resets_at_ms) = limited
                .then(|| self.limit_reset_of(&old, error.as_ref()))
                .flatten()
            {
                self.provider_errors.auto.offer_return(
                    new_id,
                    auto::ReturnOffer {
                        kind: old.kind,
                        model: old.model.clone(),
                        resets_at_ms,
                    },
                );
            }
            let _ = self.broadcast_agent(new_id);
        }
        self.provider_errors.set_suggestion(id, None);
        let _ = self.broadcast_agent(id);
        Ok(created)
    }

    pub fn router_config(&self) -> Result<(String, String)> {
        let path = router_path();
        let file = match std::fs::read_to_string(&path) {
            Ok(text) => rules::parse(&text)
                .map_err(anyhow::Error::msg)
                .with_context(|| format!("{} does not parse", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => rules::RouterFile::default(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        Ok((config::to_json(&file)?, path.display().to_string()))
    }

    pub(crate) async fn pick_routed_target(
        &self,
        stage: Option<&str>,
        role: Option<&str>,
    ) -> rules::RouteTarget {
        let file = self.provider_errors.router_file();
        let windows = self.route_windows();
        let mut installed = Vec::with_capacity(AgentKind::NATIVE.len());
        for kind in AgentKind::NATIVE {
            if self.cli_available(kind).await {
                installed.push(kind);
            }
        }
        rules::pick_start_for(&file, stage, role, &windows, |kind| {
            installed.contains(&kind)
        })
    }

    pub fn save_router_config(self: &Arc<Self>, json: &str) -> Result<(String, String)> {
        let (file, text) = config::from_json(json)?;
        let path = router_path();
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, &text).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &path).with_context(|| format!("replacing {}", path.display()))?;
        *self.provider_errors.rules.lock().unwrap() = None;
        tracing::info!(rules = file.rules.len(), mode = %file.mode, "router.toml saved");
        self.scan_provider_errors();
        Ok((config::to_json(&file)?, path.display().to_string()))
    }
}

fn clean_model(model: Option<String>) -> Result<Option<String>> {
    let model = model
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty());
    if let Some(m) = &model {
        if m.chars().any(|c| c.is_whitespace() || c.is_control()) || m.starts_with('-') {
            bail!(host_text!("daemon.invalidModelName", "invalid model name"));
        }
    }
    Ok(model)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(kind: ProviderErrorKind, message: &str) -> DetectedError {
        DetectedError {
            kind,
            message: message.into(),
            resets_at_ms: None,
        }
    }

    #[test]
    fn screen_errors_clear_only_themselves() {
        let errors = ProviderErrors::default();
        let id = AgentId("a".into());
        assert!(errors.set(
            &id,
            found(ProviderErrorKind::Overloaded, "x"),
            Source::TurnEnd,
            None
        ));
        assert!(!errors.set(
            &id,
            found(ProviderErrorKind::Overloaded, "x"),
            Source::TurnEnd,
            None
        ));
        assert!(!errors.clear(&id, Some(Source::Screen)));
        assert!(errors.get(&id).is_some());
        assert!(errors.clear(&id, None));
        assert!(errors.get(&id).is_none());
    }

    #[test]
    fn usage_limit_takes_the_full_window_reset() {
        let errors = ProviderErrors::default();
        let id = AgentId("a".into());
        errors.set(
            &id,
            found(ProviderErrorKind::UsageLimit, "You've hit your limit"),
            Source::TurnEnd,
            Some(42),
        );
        assert_eq!(errors.get(&id).unwrap().resets_at_ms, Some(42));
    }

    #[test]
    fn model_names_cannot_smuggle_flags() {
        assert!(clean_model(Some("--yolo".into())).is_err());
        assert!(clean_model(Some("a b".into())).is_err());
        assert_eq!(clean_model(Some("  ".into())).unwrap(), None);
        assert_eq!(
            clean_model(Some("sonnet".into())).unwrap().as_deref(),
            Some("sonnet")
        );
    }
}
