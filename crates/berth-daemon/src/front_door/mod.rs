mod route;

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use berth_core::apps::APP_TAG;
use berth_core::tracker::{TrackerBinding, TrackerCall};
use berth_core::watcher::{BoxFuture, Emitter, Source, Watcher};
use berth_core::{AgentId, AgentKind, EntityId, Project};
use berth_hub::client::HubClient;
use berth_hub::{
    Event, FactoryActor, EVENT_TAG, KIND_ANSWER, KIND_MESSAGE, KIND_REQUEST, KIND_SETTLED,
    MENTION_TAG, RULE_TAG,
};
use rusqlite::{params, OptionalExtension};

use crate::registry::{CreateAgentSpec, Daemon};
use crate::store::Store;
use route::Ask;

const POLL_EVERY: Duration = Duration::from_secs(3);
const FOREMAN_PAUSE_MS: i64 = 60 * 60 * 1000;
const FOREMAN_NAME: &str = "foreman";
const CREATE: &str = "create";
const CANCEL: &str = "cancel";

pub(crate) struct FrontDoor {
    daemon: Arc<Daemon>,
}

impl FrontDoor {
    pub(crate) fn new(daemon: Arc<Daemon>) -> Self {
        Self { daemon }
    }
}

impl Watcher for FrontDoor {
    fn source(&self) -> Source {
        Source::new("tracker", "channel")
    }

    fn run(self: Box<Self>, emit: Emitter) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            loop {
                if let Err(e) = self.pass(&emit).await {
                    tracing::debug!(error = %e, "reading the project Channels failed");
                }
                tokio::time::sleep(POLL_EVERY).await;
            }
        })
    }
}

struct Door<'a> {
    daemon: &'a Arc<Daemon>,
    hub: HubClient,
    hub_key: String,
    emit: &'a Emitter,
    project: Project,
    channel: String,
}

impl FrontDoor {
    async fn pass(&self, emit: &Emitter) -> Result<()> {
        let hub = crate::channels::hub()?;
        let hub_key = crate::channels::hub_key();
        let me = hub.me().await?.id;
        let (projects, _, _, _) = self.daemon.store.load_tree()?;
        for summary in hub.channels().await? {
            let store = &self.daemon.store;
            let project = projects.iter().find(|p| p.name == summary.key);
            let coordinator = match project {
                Some(_) => None,
                None => crate::coordinator::live_agent(store, &hub_key, &summary.key)?,
            };
            let after = cursor(store, &hub_key, &summary.key)?;
            if project.is_none() && coordinator.is_none() {
                if after.is_some_and(|after| summary.head > after) {
                    set_cursor(store, &hub_key, &summary.key, summary.head)?;
                }
                continue;
            }
            let Some(after) = after else {
                set_cursor(store, &hub_key, &summary.key, summary.head)?;
                continue;
            };
            if summary.head <= after {
                continue;
            }
            let door = match project {
                Some(project) => Some(Door {
                    daemon: &self.daemon,
                    hub: crate::channels::hub()?,
                    hub_key: hub_key.clone(),
                    emit,
                    project: project.clone(),
                    channel: summary.key.clone(),
                }),
                None => None,
            };
            for event in hub.read(&summary.key, after, None).await? {
                if event.author == me && !event.has_tag(APP_TAG) {
                    let done = match (&door, &coordinator) {
                        (Some(door), _) => door.handle(&event).await,
                        (None, Some(agent)) => to_coordinator(&self.daemon, agent, &event).await,
                        _ => Ok(()),
                    };
                    if let Err(e) = done {
                        let text = format!("That did not work: {e:#}");
                        let _ = hub.post_note(&summary.key, &text, None).await;
                    }
                }
                set_cursor(store, &hub_key, &summary.key, event.seq)?;
            }
        }
        Ok(())
    }
}

fn cursor(store: &Store, hub_key: &str, channel: &str) -> Result<Option<i64>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT seq FROM front_door_cursors WHERE hub_key = ?1 AND channel = ?2",
            params![hub_key, channel],
            |r| r.get(0),
        )
        .optional()?)
}

fn set_cursor(store: &Store, hub_key: &str, channel: &str, seq: i64) -> Result<()> {
    store.conn().execute(
        "INSERT INTO front_door_cursors (hub_key, channel, seq) VALUES (?1, ?2, ?3)
         ON CONFLICT (hub_key, channel) DO UPDATE SET seq = MAX(seq, ?3)",
        params![hub_key, channel, seq],
    )?;
    Ok(())
}

#[derive(Clone, Copy)]
struct Writer {
    name: &'static str,
    actor: FactoryActor,
}

fn writer(event: &Event) -> Writer {
    if event.has_tag(RULE_TAG) {
        Writer {
            name: "A Berth rule, not the owner,",
            actor: FactoryActor::Automatic,
        }
    } else {
        Writer {
            name: "The owner",
            actor: FactoryActor::Owner,
        }
    }
}

fn asked(event: &Event) -> Ask {
    if event.has_tag(RULE_TAG) {
        Ask::Talk
    } else {
        route::ask(&event.content)
    }
}

fn is_plain(event: &Event) -> bool {
    event.kind == KIND_MESSAGE
        && !event.has_tag(MENTION_TAG)
        && !event.content.trim_start().starts_with('/')
}

pub(crate) async fn to_coordinator(
    daemon: &Arc<Daemon>,
    agent: &AgentId,
    event: &Event,
) -> Result<()> {
    if !is_plain(event) {
        return Ok(());
    }
    let Writer { name, actor } = writer(event);
    let text = format!("{name} wrote in {}: {}", event.channel, event.content);
    daemon.deliver_prompt_by(actor, agent, &text).await
}

fn answered_seq(event: &Event) -> Option<i64> {
    event
        .tags
        .iter()
        .find(|t| t.len() >= 2 && t[0] == EVENT_TAG)
        .and_then(|t| t[1].parse().ok())
}

impl Door<'_> {
    fn store(&self) -> &Store {
        &self.daemon.store
    }

    fn workspace(&self) -> String {
        self.project.workspace_id.0.clone()
    }

    fn binding(&self) -> Result<Option<TrackerBinding>> {
        crate::tracker::binding_for_project(
            self.store(),
            &self.workspace(),
            Some(&self.project.name),
        )
    }

    async fn note(&self, text: &str) -> Result<()> {
        self.hub.post_note(&self.channel, text, None).await?;
        Ok(())
    }

    async fn handle(&self, event: &Event) -> Result<()> {
        match event.kind {
            KIND_ANSWER => self.answered(event).await,
            KIND_MESSAGE if !event.has_tag(MENTION_TAG) => self.message(event).await,
            _ => Ok(()),
        }
    }

    async fn message(&self, event: &Event) -> Result<()> {
        match asked(event) {
            Ask::Help => self.note(route::HELP).await,
            Ask::Reset => {
                self.reset_foreman()?;
                self.note("The foreman starts afresh with your next message.")
                    .await
            }
            Ask::Take(key) => self.take(&key).await,
            Ask::Issue(text) => self.draft(&text).await,
            Ask::Talk => self.talk(&event.content, writer(event)).await,
        }
    }

    async fn talk(&self, text: &str, by: Writer) -> Result<()> {
        let binding = self.binding()?;
        let tracker = binding
            .as_ref()
            .map(|b| b.tracker.project.clone())
            .unwrap_or_default();
        let named = route::named_keys(text, &tracker);
        let live = live_work_items().await;
        let running = named.iter().find_map(|key| {
            live.iter()
                .filter(|item| &item.key == key)
                .max_by_key(|item| item.hub_key == self.hub_key)
        });
        if let Some(item) = running {
            return self.to_run(item, text, by).await;
        }
        let guess = named.first().map(|key| {
            format!("{key} has no run, so the foreman takes this message; send /take {key} to hand it to the factory.")
        });
        if let Some(guess) = guess {
            self.note(&guess).await?;
        }
        self.to_foreman(text, by).await
    }

    async fn to_run(&self, item: &LiveItem, text: &str, by: Writer) -> Result<()> {
        let LiveItem { hub_key, hub, key } = item;
        let quoted = format!("{} wrote in the Channel {}: {text}", by.name, self.channel);
        hub.post_note(key, &quoted, None).await?;
        let coordinator = crate::coordinator::live_agent(self.store(), hub_key, key)?;
        match coordinator.map_or_else(|| run_agent(self.store(), hub_key, key), |a| Ok(Some(a)))? {
            Some(agent) => {
                self.daemon
                    .deliver_prompt_by(by.actor, &agent, &quoted)
                    .await?;
                self.note(&format!("Sent to the run of {key}.")).await
            }
            None => {
                self.note(&format!(
                    "Posted in the Channel of {key}: no Agent of its run is working now."
                ))
                .await
            }
        }
    }

    async fn take(&self, key: &str) -> Result<()> {
        let binding = self.binding()?.ok_or_else(|| {
            anyhow!("this Workspace has no tracker bound: run berth tracker bind")
        })?;
        let github = crate::tracker::driver(&binding).await?;
        let (fresh, key) = crate::tracker::watcher::take(
            self.store(),
            &self.workspace(),
            &binding,
            &github,
            self.emit,
            key,
        )
        .await?;
        let text = if fresh {
            format!("{key} is handed to the factory.")
        } else {
            format!("{key} is with the factory already.")
        };
        self.note(&text).await
    }

    async fn draft(&self, text: &str) -> Result<()> {
        let binding = self.binding()?.ok_or_else(|| {
            anyhow!("this Workspace has no tracker bound: run berth tracker bind")
        })?;
        let candidates: Vec<String> = std::iter::once(&binding.tracker)
            .chain(&binding.forges)
            .map(|p| p.project.clone())
            .collect();
        let title = route::title_of(text);
        let (question, content, options, project) =
            match route::project_for(&self.project.name, &candidates) {
                Some((project, why)) => (
                    format!("Create the issue in {project}?"),
                    format!("Project: {project}\nWhy this project: {why}\nTitle: {title}\n\n{text}"),
                    vec![CREATE.to_owned(), CANCEL.to_owned()],
                    Some(project.to_owned()),
                ),
                None => (
                    "Which project does the issue go to?".to_owned(),
                    format!(
                        "The project is unclear: this Channel's project is none of the tracker's. Candidates: {}\nTitle: {title}\n\n{text}",
                        candidates.join(", ")
                    ),
                    candidates.iter().cloned().chain([CANCEL.to_owned()]).collect(),
                    None,
                ),
            };
        let mut tags = vec![
            vec!["request".to_owned(), "question".to_owned()],
            vec!["post".to_owned(), "question".to_owned()],
            vec!["title".to_owned(), question],
        ];
        tags.extend(options.iter().map(|o| vec!["option".to_owned(), o.clone()]));
        let foreman = self.foreman_with(None).await?;
        let poster = self.hub.agent(foreman.as_str()).await?;
        let card = self
            .hub
            .publish(&self.channel, KIND_REQUEST, &content, &tags, Some(&poster))
            .await?;
        self.store().conn().execute(
            "INSERT OR REPLACE INTO front_door_cards
               (hub_key, channel, seq, workspace_id, text, project, poster, options)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                self.hub_key,
                self.channel,
                card.seq,
                self.workspace(),
                text,
                project,
                poster,
                serde_json::to_string(&options)?
            ],
        )?;
        Ok(())
    }

    async fn answered(&self, event: &Event) -> Result<()> {
        let Some(seq) = answered_seq(event) else {
            return Ok(());
        };
        let card: Option<(String, Option<String>, String, String)> = self
            .store()
            .conn()
            .query_row(
                "SELECT text, project, poster, options FROM front_door_cards
                 WHERE hub_key = ?1 AND channel = ?2 AND seq = ?3",
                params![self.hub_key, self.channel, seq],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((text, project, poster, options)) = card else {
            return Ok(());
        };
        let options: Vec<String> = serde_json::from_str(&options)?;
        let Some((_, chosen)) = crate::channel_posts::resolve_answer(&options, &event.content)
            .or_else(|| {
                let text = event.content.trim();
                options
                    .iter()
                    .find(|o| o.eq_ignore_ascii_case(text))
                    .map(|o| (String::new(), o.clone()))
            })
        else {
            return Ok(());
        };
        self.store().conn().execute(
            "DELETE FROM front_door_cards WHERE hub_key = ?1 AND channel = ?2 AND seq = ?3",
            params![self.hub_key, self.channel, seq],
        )?;
        let answer = chosen.as_str();
        let project = match (answer, project) {
            (a, _) if a.eq_ignore_ascii_case(CANCEL) => None,
            (a, Some(project)) if a.eq_ignore_ascii_case(CREATE) => Some(project),
            (a, None) => Some(a.to_owned()),
            _ => None,
        };
        let settled = match project {
            None => "Not created.".to_owned(),
            Some(project) => {
                let binding = self
                    .binding()?
                    .ok_or_else(|| anyhow!("this Workspace has no tracker bound"))?;
                let github = crate::tracker::driver(&binding).await?;
                let call = TrackerCall::Create {
                    title: route::title_of(&text),
                    body: text.clone(),
                    project: Some(project),
                    parent: None,
                    labels: Vec::new(),
                };
                let made = crate::tracker::run(&binding, &call, &github).await?;
                format!(
                    "Created {}: {}",
                    made["key"].as_str().unwrap_or_default(),
                    made["url"].as_str().unwrap_or_default()
                )
            }
        };
        let tags = vec![
            vec![EVENT_TAG.to_owned(), seq.to_string()],
            vec!["answer".to_owned(), answer.to_owned()],
        ];
        self.hub
            .publish(&self.channel, KIND_SETTLED, &settled, &tags, Some(&poster))
            .await?;
        self.note(&settled).await
    }

    fn reset_foreman(&self) -> Result<()> {
        let workspace = self.workspace();
        let old: Option<String> = self
            .store()
            .conn()
            .query_row(
                "SELECT agent_id FROM foremen WHERE workspace_id = ?1",
                [&workspace],
                |r| r.get(0),
            )
            .optional()?;
        self.store()
            .conn()
            .execute("DELETE FROM foremen WHERE workspace_id = ?1", [&workspace])?;
        if let Some(old) = old {
            let id = AgentId(old);
            if self.store().get_agent(&id)?.is_some_and(|a| !a.archived) {
                self.daemon.archive_agent(&id)?;
            }
        }
        Ok(())
    }

    fn foreman(&self) -> Result<Option<AgentId>> {
        let found: Option<(String, i64)> = self
            .store()
            .conn()
            .query_row(
                "SELECT agent_id, last_at FROM foremen WHERE workspace_id = ?1",
                [self.workspace()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((agent, last_at)) = found else {
            return Ok(None);
        };
        let agent = AgentId(agent);
        let live = self
            .store()
            .get_agent(&agent)?
            .is_some_and(|a| !a.archived && !a.is_ended());
        if !live || crate::triggers::now_ms() - last_at > FOREMAN_PAUSE_MS {
            self.reset_foreman()?;
            return Ok(None);
        }
        Ok(Some(agent))
    }

    fn framing(&self) -> String {
        format!(
            "You are the foreman of the berth Workspace of the project {project}. The owner talks to you in the berth Channel `{channel}`, and the last message of each of your turns is posted there as your answer, so end every turn with a short answer to the owner. You answer questions about the code and the work, and draft issues: to draft one, write its text and tell the owner to send `/issue <text>` in the Channel, which shows a card before the issue is made. Do not change files or run anything that writes.",
            project = self.project.name,
            channel = self.channel
        )
    }

    async fn to_foreman(&self, text: &str, by: Writer) -> Result<()> {
        let message = format!("{} wrote in `{}`: {text}", by.name, self.channel);
        self.foreman_with(Some(&message)).await?;
        Ok(())
    }

    async fn foreman_with(&self, message: Option<&str>) -> Result<AgentId> {
        let agent = match self.foreman()? {
            Some(agent) => {
                if let Some(message) = message {
                    self.daemon.deliver_prompt(&agent, message).await?;
                }
                agent
            }
            None => {
                let worktree = main_worktree(self.store(), &self.project)?;
                let first = match message {
                    Some(message) => format!("{}\n\n{message}", self.framing()),
                    None => format!(
                        "{}\n\nNo message yet: answer only \"Ready.\" and wait.",
                        self.framing()
                    ),
                };
                let made = self
                    .daemon
                    .create_agent(CreateAgentSpec {
                        creation_source: Some(berth_core::SessionCreationSource::Agent),
                        worktree,
                        name: FOREMAN_NAME.to_owned(),
                        kind: AgentKind::default(),
                        model: None,
                        effort: None,
                        auto_title: false,
                        starting_prompt: Some(first),
                        definition: None,
                        access: None,
                        role: None,
                    })
                    .await?;
                let EntityId::Agent(agent) = made else {
                    return Err(anyhow!("the foreman did not start as an Agent"));
                };
                agent
            }
        };
        self.store().conn().execute(
            "INSERT OR REPLACE INTO foremen (workspace_id, agent_id, channel, last_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                self.workspace(),
                agent.0,
                self.channel,
                crate::triggers::now_ms()
            ],
        )?;
        Ok(agent)
    }
}

pub(crate) fn foreman_channel(store: &Store, agent: &AgentId) -> Result<Option<String>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT channel FROM foremen WHERE agent_id = ?1",
            [agent.as_str()],
            |r| r.get(0),
        )
        .optional()?)
}

fn main_worktree(store: &Store, project: &Project) -> Result<berth_core::WorktreeId> {
    let (_, worktrees, _, _) = store.load_tree()?;
    worktrees
        .into_iter()
        .filter(|w| w.project_id == project.id)
        .max_by_key(|w| w.is_main)
        .map(|w| w.id)
        .ok_or_else(|| anyhow!("the project {} has no Worktree", project.name))
}

pub(crate) fn run_agent(store: &Store, hub_key: &str, key: &str) -> Result<Option<AgentId>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT r.agent_id FROM agent_roles r JOIN agents a ON a.id = r.agent_id
             WHERE r.task = ?1 AND r.hub_key = ?2 AND a.archived = 0 AND a.ended_at = 0
             ORDER BY a.rowid DESC LIMIT 1",
            [key, hub_key],
            |r| r.get(0),
        )
        .optional()?
        .map(AgentId))
}

struct LiveItem {
    hub_key: String,
    hub: HubClient,
    key: String,
}

async fn live_work_items() -> Vec<LiveItem> {
    let mut live = Vec::new();
    for (hub_key, hub) in crate::rule_hubs::RuleHubs::now().reachable() {
        if let Ok(items) = hub.work_items().await {
            live.extend(items.into_iter().map(|item| LiveItem {
                hub_key: hub_key.to_owned(),
                hub: hub.clone(),
                key: item.key,
            }));
        }
    }
    live
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_owner_gives_the_front_door_commands() {
        let written = |content: &str, tags: Vec<Vec<String>>| Event {
            seq: 1,
            kind: KIND_MESSAGE,
            author: "ann".into(),
            author_name: "ann".into(),
            author_kind: "person".into(),
            channel: "app".into(),
            tags,
            content: content.into(),
            created_at: 1,
        };
        for command in ["/help", "/new", "/take org/app#1", "/issue fix it"] {
            let rule = vec![RULE_TAG.to_owned(), "run-1/post".to_owned()];
            assert_eq!(asked(&written(command, vec![rule])), Ask::Talk, "{command}");
            assert_ne!(asked(&written(command, Vec::new())), Ask::Talk, "{command}");
        }
    }
}
