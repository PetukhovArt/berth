use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{ensure, Context, Result};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::Router;
use berth_core::watcher::{
    BoxFuture, Emitter, EventKind, ScheduleDue, Source, Watcher, WebhookCalled,
};
use berth_core::{
    AgentId, NewTrigger, PromptTrigger, SessionRef, TriggerId, TriggerTarget, TriggerWhen,
};
use berth_hub::client::HubClient;
use subtle::ConstantTimeEq;

use crate::config::Config;
use crate::pty::{PtySession, DEFAULT_COLS, DEFAULT_ROWS};
use crate::registry::{CreateAgentSpec, Daemon};

pub const PROMPT_MAX_BYTES: usize = 16 * 1024;
pub const NAME_MAX_CHARS: usize = 80;
pub const MIN_REPEAT_SECS: u64 = 60;
const SCHEDULER_TICK: Duration = Duration::from_secs(5);
pub const BOOT_GRACE: Duration = Duration::from_secs(6);
pub const PASTE_GAP: Duration = Duration::from_millis(150);
const MIN_WEBHOOK_GAP: Duration = Duration::from_secs(5);
const DELIVERY_MEMORY: usize = 512;
const WEBHOOK_BODY_LIMIT: usize = 64 * 1024;

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn generate_secret() -> String {
    use rand::Rng;
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn next_run(run_at: i64, repeat_secs: Option<u64>, now: i64) -> Option<i64> {
    let period = i64::try_from(repeat_secs?).ok()?.checked_mul(1000)?;
    let periods_behind = (now - run_at).max(0) / period + 1;
    Some(run_at + periods_behind * period)
}

pub fn paste(prompt: &str) -> Vec<u8> {
    format!("\x1b[200~{prompt}\x1b[201~").into_bytes()
}

pub async fn type_prompt(session: &PtySession, prompt: &str) -> Result<()> {
    session.write_input(&paste(prompt))?;
    tokio::time::sleep(PASTE_GAP).await;
    session.write_input(b"\r")
}

impl Daemon {
    pub async fn create_trigger(&self, new: NewTrigger) -> Result<(PromptTrigger, Option<String>)> {
        let (trigger, secret) = self.new_trigger(new)?;
        let hub = crate::embedded_hub::client()?;
        crate::trigger_rules::publish(&self.store, &hub, &trigger, secret.as_deref()).await?;
        Ok((trigger, secret))
    }

    pub async fn list_triggers(&self) -> Result<Vec<PromptTrigger>> {
        let hub = crate::embedded_hub::client().ok();
        crate::trigger_rules::list(&self.store, hub).await
    }

    pub async fn delete_trigger(&self, id: &TriggerId) -> Result<()> {
        let hub = crate::embedded_hub::client;
        if crate::trigger_rules::delete(&self.store, hub, id).await? {
            return Ok(());
        }
        ensure!(self.store.delete_trigger(id)?, "trigger not found");
        Ok(())
    }

    fn new_trigger(&self, new: NewTrigger) -> Result<(PromptTrigger, Option<String>)> {
        let name = new.name.trim().to_string();
        ensure!(!name.is_empty(), "name is empty");
        ensure!(
            name.chars().count() <= NAME_MAX_CHARS,
            "name is longer than {NAME_MAX_CHARS} characters"
        );
        let prompt = new.prompt.trim().to_string();
        ensure!(!prompt.is_empty(), "prompt is empty");
        ensure!(
            prompt.len() <= PROMPT_MAX_BYTES,
            "prompt is longer than {PROMPT_MAX_BYTES} bytes"
        );
        ensure!(
            !prompt.contains(['\0', '\x1b']),
            "prompt cannot contain control escapes"
        );
        if let TriggerWhen::At {
            run_at,
            repeat_secs,
        } = &new.when
        {
            ensure!(*run_at > 0, "run time is not set");
            if let Some(secs) = repeat_secs {
                ensure!(
                    *secs >= MIN_REPEAT_SECS,
                    "a repeat shorter than {MIN_REPEAT_SECS} seconds is refused"
                );
            }
        }
        match &new.target {
            TriggerTarget::Agent(id) => {
                let agent = self.store.get_agent(id)?.context("agent not found")?;
                ensure!(!agent.archived, "agent is archived");
                ensure!(!agent.is_ended(), "agent is ended");
            }
            TriggerTarget::NewAgent { worktree, .. } => {
                self.store
                    .get_worktree(worktree)?
                    .context("worktree not found")?;
            }
        }
        let secret = matches!(new.when, TriggerWhen::Webhook).then(generate_secret);
        let trigger = PromptTrigger {
            id: TriggerId(ulid::Ulid::generate().to_string()),
            name,
            when: new.when,
            target: new.target,
            prompt,
            last_fired_at: None,
        };
        Ok((trigger, secret))
    }

    pub(crate) fn claim_due_triggers(&self, now: i64) -> Vec<PromptTrigger> {
        let due = match self.store.due_triggers(now) {
            Ok(due) => due,
            Err(e) => {
                tracing::warn!(error = %e, "reading due triggers failed");
                return Vec::new();
            }
        };
        due.into_iter()
            .filter(|trigger| {
                let TriggerWhen::At {
                    run_at,
                    repeat_secs,
                } = &trigger.when
                else {
                    return false;
                };
                let next = next_run(*run_at, *repeat_secs, now);
                self.store
                    .claim_due_trigger(&trigger.id, now, next)
                    .unwrap_or(false)
            })
            .collect()
    }

    pub(crate) async fn type_into_agent(
        self: &Arc<Self>,
        id: &AgentId,
        prompt: &str,
    ) -> Result<()> {
        self.ensure_not_ended(id)?;
        let sref = SessionRef::Agent(id.clone());
        let was_alive = self.is_alive(&sref);
        let session = self.ensure_session(&sref, DEFAULT_COLS, DEFAULT_ROWS)?;
        if !was_alive {
            tokio::time::sleep(BOOT_GRACE).await;
        }
        crate::questions_on_prompt::note_berth_prompt(id, prompt);
        let typed = type_prompt(&session, prompt).await;
        if typed.is_err() {
            crate::questions_on_prompt::typed_by_berth(id, Some(prompt));
        }
        typed
    }

    pub(crate) fn spawn_fire(self: &Arc<Self>, trigger: PromptTrigger) {
        let daemon = self.clone();
        tokio::spawn(async move {
            if let Err(e) = daemon.fire_trigger(&trigger).await {
                tracing::warn!(trigger = %trigger.id.0, error = %e, "prompt trigger failed");
            }
        });
    }

    async fn fire_trigger(self: &Arc<Self>, trigger: &PromptTrigger) -> Result<()> {
        self.fire_target(&trigger.target, &trigger.prompt).await
    }

    pub(crate) async fn fire_target(
        self: &Arc<Self>,
        target: &TriggerTarget,
        prompt: &str,
    ) -> Result<()> {
        match target {
            TriggerTarget::Agent(id) if self.is_acp_agent(id) => {
                let sent = self.acp_prompt(id, prompt).await;
                if let Err(error) = &sent {
                    self.acp_note_trigger_failed(id, error);
                }
                sent
            }
            TriggerTarget::Agent(id) => self.type_into_agent(id, prompt).await,
            TriggerTarget::NewAgent { worktree, kind } => {
                let (_, _, agents, _) = self.store.load_tree()?;
                let taken = agents
                    .iter()
                    .filter(|a| &a.worktree_id == worktree)
                    .map(|a| a.name.clone())
                    .collect::<Vec<_>>();
                self.create_agent_by_default(CreateAgentSpec {
                    creation_source: Some(berth_core::SessionCreationSource::Agent),
                    worktree: worktree.clone(),
                    name: crate::sibling::sibling_name(&taken),
                    kind: *kind,
                    model: None,
                    effort: None,
                    auto_title: true,
                    starting_prompt: Some(prompt.to_owned()),
                    definition: None,
                    access: None,
                    role: None,
                })
                .await
                .map(|_| ())
            }
        }
    }
}

pub(crate) struct ScheduleWatcher {
    daemon: Arc<Daemon>,
}

impl ScheduleWatcher {
    pub(crate) fn new(daemon: Arc<Daemon>) -> Self {
        Self { daemon }
    }

    async fn emit_due(&self, emit: &Emitter, now: i64) {
        for trigger in self.daemon.claim_due_triggers(now) {
            let run_at = match trigger.when {
                TriggerWhen::At { run_at, .. } => run_at,
                TriggerWhen::Webhook => now,
            };
            let id = format!("schedule:{}:{run_at}", trigger.id.0);
            let due = ScheduleDue { trigger, run_at };
            emit.emit(id, now, EventKind::ScheduleDue(due)).await;
        }
    }
}

impl Watcher for ScheduleWatcher {
    fn source(&self) -> Source {
        Source::new("schedule", "")
    }

    fn run(self: Box<Self>, emit: Emitter) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let mut interval = tokio::time::interval(SCHEDULER_TICK);
            loop {
                interval.tick().await;
                self.emit_due(&emit, now_ms()).await;
            }
        })
    }
}

type DeliveryKey = (String, String);
type HubOf = Arc<dyn Fn() -> Result<HubClient> + Send + Sync>;

struct WebhookState {
    daemon: Arc<Daemon>,
    emit: Emitter,
    hub: HubOf,
    seen: Mutex<(HashSet<DeliveryKey>, VecDeque<DeliveryKey>)>,
    last_fired: Mutex<HashMap<String, Instant>>,
}

enum Hook {
    Rule(String),
    Old(PromptTrigger),
}

impl WebhookState {
    fn find(&self, id: &str) -> Option<(Hook, String)> {
        if let Some((rule, secret)) = crate::trigger_rules::hook(&self.daemon.store, id)
            .ok()
            .flatten()
        {
            return Some((Hook::Rule(rule), secret));
        }
        let old = self
            .daemon
            .store
            .trigger_with_secret(&TriggerId(id.to_string()));
        old.ok()
            .flatten()
            .map(|(trigger, secret)| (Hook::Old(trigger), secret))
    }

    fn receive(
        &self,
        id: &str,
        presented: &str,
        delivery: Option<&str>,
    ) -> (StatusCode, &'static str) {
        let found = self.find(id);
        let expected = found
            .as_ref()
            .map_or_else(|| "0".repeat(64), |(_, secret)| secret.clone());
        let secret_ok: bool = presented.as_bytes().ct_eq(expected.as_bytes()).into();
        let Some((hook, _)) = found.filter(|_| secret_ok) else {
            return (StatusCode::UNAUTHORIZED, "unauthorized");
        };
        if let Some(delivery) = delivery {
            let key = (id.to_string(), delivery.to_string());
            if self.seen.lock().unwrap().0.contains(&key) {
                return (StatusCode::OK, "duplicate");
            }
        }
        {
            let mut last = self.last_fired.lock().unwrap();
            if last
                .get(id)
                .is_some_and(|at| at.elapsed() < MIN_WEBHOOK_GAP)
            {
                return (StatusCode::TOO_MANY_REQUESTS, "too many requests");
            }
            last.insert(id.to_string(), Instant::now());
        }
        if let Some(delivery) = delivery {
            let key = (id.to_string(), delivery.to_string());
            let mut seen = self.seen.lock().unwrap();
            if seen.0.insert(key.clone()) {
                seen.1.push_back(key);
                while seen.1.len() > DELIVERY_MEMORY {
                    if let Some(old) = seen.1.pop_front() {
                        seen.0.remove(&old);
                    }
                }
            }
        }
        let now = now_ms();
        let trigger = match hook {
            Hook::Rule(rule) => {
                let event = crate::trigger_rules::webhook_event(&rule, id, delivery, now);
                if let Err(e) = crate::rule_outbox::queue(&self.daemon.store, &event) {
                    tracing::warn!(rule = %rule, error = %e, "queueing a webhook for its rule failed");
                    return (StatusCode::INTERNAL_SERVER_ERROR, "not stored");
                }
                crate::rule_outbox::send_soon(
                    self.daemon.store.clone(),
                    crate::embedded_hub::KEY.to_owned(),
                    (self.hub)(),
                );
                return (StatusCode::ACCEPTED, "accepted");
            }
            Hook::Old(trigger) => trigger,
        };
        let _ = self.daemon.store.mark_trigger_fired(&trigger.id, now);
        let event_id = format!(
            "webhook:{}:{}",
            trigger.id.0,
            delivery.map_or_else(|| ulid::Ulid::generate().to_string(), str::to_string)
        );
        let called = WebhookCalled {
            trigger,
            delivery: delivery.map(str::to_string),
        };
        let emit = self.emit.clone();
        tokio::spawn(async move {
            emit.emit(event_id, now, EventKind::WebhookCalled(called))
                .await
        });
        (StatusCode::ACCEPTED, "accepted")
    }
}

fn presented_secret(headers: &HeaderMap) -> String {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    header("x-berth-secret")
        .or_else(|| header("authorization").and_then(|v| v.strip_prefix("Bearer ")))
        .unwrap_or_default()
        .trim()
        .to_string()
}

async fn receive_webhook(
    State(state): State<Arc<WebhookState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> (StatusCode, &'static str) {
    let delivery = headers
        .get("x-berth-delivery")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty() && v.len() <= 128);
    state.receive(&id, &presented_secret(&headers), delivery)
}

pub(crate) struct WebhookWatcher {
    daemon: Arc<Daemon>,
    listener: tokio::net::TcpListener,
}

impl WebhookWatcher {
    pub(crate) async fn bind(daemon: Arc<Daemon>, config: &Config) -> Result<Option<Self>> {
        if !config.webhooks {
            return Ok(None);
        }
        let host = if config.webhook_expose {
            "0.0.0.0"
        } else {
            "127.0.0.1"
        };
        let listener = tokio::net::TcpListener::bind((host, config.webhook_port))
            .await
            .with_context(|| format!("webhook listener on {host}:{}", config.webhook_port))?;
        tracing::info!(addr = %listener.local_addr()?, "webhook listener up");
        Ok(Some(Self { daemon, listener }))
    }
}

impl Watcher for WebhookWatcher {
    fn source(&self) -> Source {
        Source::new("webhook", "")
    }

    fn run(self: Box<Self>, emit: Emitter) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let state = Arc::new(WebhookState {
                daemon: self.daemon,
                emit,
                hub: Arc::new(crate::embedded_hub::client),
                seen: Mutex::default(),
                last_fired: Mutex::default(),
            });
            let app = Router::new()
                .route("/hooks/{id}", post(receive_webhook))
                .layer(DefaultBodyLimit::max(WEBHOOK_BODY_LIMIT))
                .with_state(state);
            if let Err(e) = axum::serve(self.listener, app).await {
                tracing::error!(error = %e, "webhook listener died");
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use berth_core::watcher::Event;
    use berth_core::{AgentId, AgentKind, Project, ProjectId, Worktree, WorktreeId};
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::*;
    use crate::hooks::HookEnv;
    use crate::store::Store;
    use crate::watchers::testing;

    fn daemon() -> Arc<Daemon> {
        let daemon = Daemon::new(
            Arc::new(Store::open_in_memory().unwrap()),
            HookEnv {
                port: 0,
                token: String::new(),
            },
        );
        daemon
            .store
            .insert_project(&Project {
                workspace_id: Default::default(),
                id: ProjectId("p".into()),
                name: "p".into(),
                repo_path: "/berth-test/p".into(),
                sort_order: 0,
                pin_order: None,
            })
            .unwrap();
        daemon
            .store
            .insert_worktree(&Worktree {
                id: WorktreeId("w".into()),
                project_id: ProjectId("p".into()),
                path: "/berth-test/p".into(),
                branch: "main".into(),
                is_main: true,
                sort_order: 0,
            })
            .unwrap();
        daemon
    }

    fn new_trigger(when: TriggerWhen) -> NewTrigger {
        NewTrigger {
            name: "nightly".into(),
            when,
            target: TriggerTarget::NewAgent {
                worktree: WorktreeId("w".into()),
                kind: AgentKind::Claude,
            },
            prompt: "run the checks".into(),
        }
    }

    #[test]
    fn a_scheduled_prompt_fires_once() {
        let daemon = daemon();
        let at = TriggerWhen::At {
            run_at: 1_000,
            repeat_secs: None,
        };
        old_trigger(&daemon, new_trigger(at));
        assert!(daemon.claim_due_triggers(999).is_empty());
        assert_eq!(daemon.claim_due_triggers(1_000).len(), 1);
        assert!(daemon.claim_due_triggers(2_000).is_empty());
        assert!(daemon.store.list_triggers().unwrap().is_empty());
    }

    #[test]
    fn a_repeating_prompt_missed_while_down_runs_once_and_rearms_ahead() {
        let daemon = daemon();
        let at = TriggerWhen::At {
            run_at: 1_000,
            repeat_secs: Some(60),
        };
        old_trigger(&daemon, new_trigger(at));
        let now = 1_000 + 10 * 60_000 + 5;
        assert_eq!(daemon.claim_due_triggers(now).len(), 1);
        assert!(daemon.claim_due_triggers(now).is_empty());
        let [kept] = daemon.store.list_triggers().unwrap().try_into().unwrap();
        assert_eq!(
            kept.when,
            TriggerWhen::At {
                run_at: 1_000 + 11 * 60_000,
                repeat_secs: Some(60)
            }
        );
        assert_eq!(kept.last_fired_at, Some(now));
    }

    #[test]
    fn a_schedule_survives_reopening_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("berth.db");
        let id = {
            let store = Store::open(&path).unwrap();
            let daemon = Daemon::new(
                Arc::new(store),
                HookEnv {
                    port: 0,
                    token: String::new(),
                },
            );
            daemon
                .store
                .insert_project(&Project {
                    workspace_id: Default::default(),
                    id: ProjectId("p".into()),
                    name: "p".into(),
                    repo_path: "/berth-test/p".into(),
                    sort_order: 0,
                    pin_order: None,
                })
                .unwrap();
            daemon
                .store
                .insert_worktree(&Worktree {
                    id: WorktreeId("w".into()),
                    project_id: ProjectId("p".into()),
                    path: "/berth-test/p".into(),
                    branch: "main".into(),
                    is_main: true,
                    sort_order: 0,
                })
                .unwrap();
            let at = TriggerWhen::At {
                run_at: 5,
                repeat_secs: None,
            };
            old_trigger(&daemon, new_trigger(at)).0.id
        };
        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.due_triggers(10).unwrap()[0].id, id);
    }

    #[test]
    fn invalid_triggers_are_refused() {
        let daemon = daemon();
        let mut bad = new_trigger(TriggerWhen::Webhook);
        bad.prompt = "  ".into();
        assert!(daemon.new_trigger(bad).is_err());
        let mut bad = new_trigger(TriggerWhen::Webhook);
        bad.prompt = "x\x1b[201~y".into();
        assert!(daemon.new_trigger(bad).is_err());
        let mut bad = new_trigger(TriggerWhen::Webhook);
        bad.target = TriggerTarget::Agent(AgentId("ghost".into()));
        assert!(daemon.new_trigger(bad).is_err());
        let fast = TriggerWhen::At {
            run_at: 1,
            repeat_secs: Some(1),
        };
        assert!(daemon.new_trigger(new_trigger(fast)).is_err());
    }

    #[tokio::test]
    async fn a_prompt_aimed_at_an_ended_agent_is_refused_and_leaves_it_ended() {
        let daemon = daemon();
        crate::registry::tests::seed_agent(&daemon, "a1", "w", None);
        let id = AgentId("a1".into());
        let mut aimed = new_trigger(TriggerWhen::Webhook);
        aimed.target = TriggerTarget::Agent(id.clone());
        let (trigger, _) = old_trigger(&daemon, aimed.clone());
        daemon.end_agent(&id).unwrap();

        let error = daemon.fire_trigger(&trigger).await.unwrap_err();
        assert!(error.to_string().contains("ended"), "{error}");
        let agent = daemon.store.get_agent(&id).unwrap().unwrap();
        assert!(agent.is_ended(), "firing did not pull it out of Ended");
        assert!(!daemon.is_alive(&SessionRef::Agent(id)));
        assert!(daemon.new_trigger(aimed).is_err());
    }

    #[tokio::test]
    async fn a_webhook_needs_its_own_secret_and_dedupes_deliveries() {
        let daemon = daemon();
        let (hook, secret) = old_trigger(&daemon, new_trigger(TriggerWhen::Webhook));
        let (_, other_secret) = old_trigger(&daemon, new_trigger(TriggerWhen::Webhook));
        let (hook, secret, other_secret) = (hook.id.0, secret.unwrap(), other_secret.unwrap());
        let state = webhook_state(&daemon).0;

        assert_eq!(state.receive(&hook, "", None).0, StatusCode::UNAUTHORIZED);
        assert_eq!(
            state.receive(&hook, "wrong", None).0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            state.receive(&hook, &other_secret, None).0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            state.receive("missing", &secret, None).0,
            StatusCode::UNAUTHORIZED
        );
        assert!(daemon.store.list_triggers().unwrap()[0]
            .last_fired_at
            .is_none());

        assert_eq!(
            state.receive(&hook, &secret, Some("d1")).0,
            StatusCode::ACCEPTED
        );
        assert_eq!(
            state.receive(&hook, &secret, Some("d1")),
            (StatusCode::OK, "duplicate")
        );
        assert_eq!(
            state.receive(&hook, &secret, Some("d2")).0,
            StatusCode::TOO_MANY_REQUESTS
        );
    }

    fn webhook_state(daemon: &Arc<Daemon>) -> (WebhookState, UnboundedReceiver<Event>) {
        let (emit, events) = testing::recording(Source::new("webhook", ""));
        let state = WebhookState {
            daemon: daemon.clone(),
            emit,
            hub: Arc::new(|| anyhow::bail!("no hub in this test")),
            seen: Mutex::default(),
            last_fired: Mutex::default(),
        };
        (state, events)
    }

    fn old_trigger(daemon: &Arc<Daemon>, new: NewTrigger) -> (PromptTrigger, Option<String>) {
        let (trigger, secret) = daemon.new_trigger(new).unwrap();
        daemon
            .store
            .insert_trigger(&trigger, secret.as_deref())
            .unwrap();
        (trigger, secret)
    }

    async fn hub_for(daemon: &Arc<Daemon>) -> (tempfile::TempDir, HubClient) {
        let dir = tempfile::tempdir().unwrap();
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let hub = berth_hub::serve(&dir.path().join("hub.db"), addr, None, None)
            .await
            .unwrap();
        let client = crate::embedded_hub::owner(&daemon.store, &hub)
            .await
            .unwrap();
        (dir, client)
    }

    async fn first_dispatch(hub: &HubClient) -> (i64, berth_hub::client::RuleDispatch) {
        for _ in 0..150 {
            if let Some(row) = hub.rule_dispatch().await.unwrap().into_iter().next() {
                return (now_ms(), row);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("no rule handed a prompt to the daemon");
    }

    fn prompt_step(trigger: &PromptTrigger) -> berth_hub::client::DispatchStep {
        berth_hub::client::DispatchStep::SendPrompt {
            to: berth_core::rules::decide::Recipient::NewAgent {
                worktree: "w".into(),
                kind: Some("claude".into()),
            },
            text: trigger.prompt.clone(),
        }
    }

    #[tokio::test]
    async fn a_migrated_schedule_fires_at_its_run_at_on_the_hub_only() {
        let daemon = daemon();
        let (_dir, hub) = hub_for(&daemon).await;
        let run_at = now_ms() + 2_000;
        let at = TriggerWhen::At {
            run_at,
            repeat_secs: None,
        };
        let (old, _) = old_trigger(&daemon, new_trigger(at));

        crate::trigger_rules::migrate(&daemon.store, &hub).await;
        crate::trigger_rules::migrate(&daemon.store, &hub).await;

        assert_eq!(hub.rules().await.unwrap().len(), 1);
        assert!(daemon.claim_due_triggers(run_at + 60_000).is_empty());
        assert_eq!(daemon.store.list_triggers().unwrap(), vec![old.clone()]);
        let (seen_at, row) = first_dispatch(&hub).await;
        assert!(seen_at >= run_at, "fired {} ms early", run_at - seen_at);
        assert_eq!(row.step, prompt_step(&old));
    }

    #[tokio::test]
    async fn the_old_webhook_url_and_secret_start_a_run_of_the_migrated_rule() {
        let daemon = daemon();
        let (_dir, hub) = hub_for(&daemon).await;
        let (old, secret) = old_trigger(&daemon, new_trigger(TriggerWhen::Webhook));
        let secret = secret.unwrap();
        crate::trigger_rules::migrate(&daemon.store, &hub).await;
        let (mut state, mut events) = webhook_state(&daemon);
        state.hub = Arc::new(move || Ok(hub.clone()));
        let hub = (state.hub)().unwrap();

        assert_eq!(
            state.receive(&old.id.0, "wrong", None).0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            state.receive(&old.id.0, &secret, Some("d1")).0,
            StatusCode::ACCEPTED
        );

        let (_, row) = first_dispatch(&hub).await;
        assert_eq!(row.step, prompt_step(&old));
        testing::settle().await;
        assert!(events.try_recv().is_err(), "the old path fired too");
    }

    #[tokio::test]
    async fn a_due_schedule_emits_one_schedule_due_event() {
        let daemon = daemon();
        let at = TriggerWhen::At {
            run_at: 1_000,
            repeat_secs: None,
        };
        let (trigger, _) = old_trigger(&daemon, new_trigger(at));
        let watcher = ScheduleWatcher::new(daemon.clone());
        let (emit, mut events) = testing::recording(Source::new("schedule", ""));

        watcher.emit_due(&emit, 999).await;
        assert!(events.try_recv().is_err());
        watcher.emit_due(&emit, 1_000).await;
        watcher.emit_due(&emit, 2_000).await;

        let event = events.try_recv().unwrap();
        assert_eq!(event.id, format!("schedule:{}:1000", trigger.id.0));
        assert_eq!(event.source, Source::new("schedule", ""));
        assert_eq!(event.at_ms, 1_000);
        assert_eq!(
            event.kind,
            EventKind::ScheduleDue(ScheduleDue {
                trigger,
                run_at: 1_000
            })
        );
        assert!(events.try_recv().is_err());
        assert!(daemon.store.list_triggers().unwrap().is_empty());
    }

    #[tokio::test]
    async fn only_an_accepted_webhook_emits() {
        let daemon = daemon();
        let (hook, secret) = old_trigger(&daemon, new_trigger(TriggerWhen::Webhook));
        let secret = secret.unwrap();
        let (state, mut events) = webhook_state(&daemon);

        state.receive(&hook.id.0, "wrong", Some("d0"));
        let accepted = state.receive(&hook.id.0, &secret, Some("d1"));
        state.receive(&hook.id.0, &secret, Some("d1"));
        state.receive(&hook.id.0, &secret, Some("d2"));
        assert_eq!(accepted.0, StatusCode::ACCEPTED);
        testing::settle().await;

        let event = events.try_recv().unwrap();
        assert_eq!(event.id, format!("webhook:{}:d1", hook.id.0));
        assert_eq!(event.source, Source::new("webhook", ""));
        let EventKind::WebhookCalled(called) = event.kind else {
            panic!("{:?}", event.kind);
        };
        assert_eq!(called.trigger.id, hook.id);
        assert_eq!(called.delivery.as_deref(), Some("d1"));
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn the_secret_is_read_from_either_header() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer abc".parse().unwrap());
        assert_eq!(presented_secret(&headers), "abc");
        headers.insert("x-berth-secret", "def".parse().unwrap());
        assert_eq!(presented_secret(&headers), "def");
        assert_eq!(presented_secret(&HeaderMap::new()), "");
    }
}
