use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use berth_core::machines::Isolation;
use berth_core::{AgentId, AgentKind, EntityId, ProjectId, WorktreeId};
use berth_hub::client::HubClient;
use berth_hub::{MachineWork, QueuedWork, Requester, WorkDone, WorkProject, KIND_MESSAGE};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::acp::ChatLaunch;
use crate::config::{Config, MACHINE_ACCEPT_TEAM};
use crate::registry::{CreateAgentSpec, Daemon};
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

const PULL_EVERY: Duration = Duration::from_secs(5);
static DELIVERING: std::sync::Mutex<std::collections::BTreeSet<String>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());
const PROJECTS_DIR: &str = "machine-projects";
const LOST_BY_AN_EARLIER_DAEMON: &str =
    "unknown: berth stopped while it started this Agent, so it is not started again";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Started {
    agent: String,
    channel: Option<String>,
}

type Outcome = std::result::Result<Started, String>;

fn stage_name(run: &berth_hub::RoleRun) -> Option<String> {
    let task = run
        .task
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())?;
    let stage = run
        .stage
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(format!("{} · {stage}", short_key(task)))
}

pub(crate) fn short_key(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or(key)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn take_before_start(store: &Store, hub_key: &str, id: &str) -> Result<Option<Outcome>> {
    let conn = store.conn();
    let before: Option<Option<String>> = conn
        .query_row(
            "SELECT outcome FROM machine_work_taken WHERE hub_key = ?1 AND id = ?2",
            params![hub_key, id],
            |r| r.get(0),
        )
        .optional()?;
    match before {
        Some(Some(outcome)) => Ok(Some(serde_json::from_str(&outcome)?)),
        Some(None) => Ok(Some(Err(LOST_BY_AN_EARLIER_DAEMON.to_owned()))),
        None => {
            conn.execute(
                "INSERT INTO machine_work_taken (hub_key, id, taken_at) VALUES (?1, ?2, ?3)",
                params![hub_key, id, now_ms()],
            )?;
            Ok(None)
        }
    }
}

fn recover_placed_role(
    store: &Store,
    hub_key: &str,
    id: &str,
    work: &MachineWork,
    outcome: Outcome,
) -> Result<Outcome> {
    let Err(error) = &outcome else {
        return Ok(outcome);
    };
    if error != LOST_BY_AN_EARLIER_DAEMON {
        return Ok(outcome);
    }
    let MachineWork::StartAgent {
        channel,
        role: Some(_),
        ..
    } = work
    else {
        return Ok(outcome);
    };
    let Some((agent, _)) = crate::role_run::reported_with_agent(store, hub_key, id)? else {
        return Ok(outcome);
    };
    // A restart between creating the role and settling the work must not start
    // a duplicate or discard a report already persisted by the role.
    let recovered = Ok(Started {
        agent: agent.0,
        channel: channel.clone(),
    });
    settle(store, hub_key, id, &recovered)?;
    Ok(recovered)
}

fn settle(store: &Store, hub_key: &str, id: &str, outcome: &Outcome) -> Result<()> {
    store.conn().execute(
        "UPDATE machine_work_taken SET outcome = ?3 WHERE hub_key = ?1 AND id = ?2",
        params![hub_key, id, serde_json::to_string(outcome)?],
    )?;
    Ok(())
}

fn forget(store: &Store, hub_key: &str, id: &str) -> Result<()> {
    store.conn().execute(
        "DELETE FROM machine_work_taken WHERE hub_key = ?1 AND id = ?2",
        params![hub_key, id],
    )?;
    Ok(())
}

fn local_project(store: &Store, hub_key: &str, hub_project: &str) -> Result<Option<ProjectId>> {
    let found: Option<String> = store
        .conn()
        .query_row(
            "SELECT h.project_id FROM hub_projects h JOIN projects p ON p.id = h.project_id
             WHERE h.hub_key = ?1 AND h.hub_project = ?2 ORDER BY p.sort_order LIMIT 1",
            params![hub_key, hub_project],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.map(ProjectId))
}

fn project_at(store: &Store, dir: &Path) -> Result<Option<ProjectId>> {
    let (projects, _, _, _) = store.load_tree()?;
    Ok(projects
        .into_iter()
        .find(|p| p.repo_path == dir)
        .map(|p| p.id))
}

fn projects_dir(config: &Config) -> PathBuf {
    match config.machine_projects_dir.as_deref().map(str::trim) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => berth_core::paths::data_dir().join(PROJECTS_DIR),
    }
}

fn folder_of(hub_project: &str) -> String {
    hub_project
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

async fn clone_into(remote: &str, dir: &Path) -> Result<()> {
    let parent = dir
        .parent()
        .ok_or_else(|| anyhow!("no folder above {}", dir.display()))?;
    tokio::fs::create_dir_all(parent)
        .await
        .with_context(|| format!("create {}", parent.display()))?;
    let target = dir.to_string_lossy().into_owned();
    crate::git::git(parent, &["clone", "--quiet", "--", remote, &target])
        .await
        .with_context(|| {
            format!(
                "cloning {remote} on this Machine failed: clone it by hand and add it with `berth add`"
            )
        })?;
    Ok(())
}

pub(crate) fn remember_placement(
    store: &Store,
    agent: &AgentId,
    hub_key: &str,
    work: &str,
    requester: &Requester,
    isolation: Isolation,
) -> Result<()> {
    store.conn().execute(
        "INSERT OR REPLACE INTO agent_placements
           (agent_id, hub_key, work, requester, requester_name, isolation, prompts_observed)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1)",
        params![
            agent.as_str(),
            hub_key,
            work,
            requester.member,
            requester.name,
            isolation.as_str()
        ],
    )?;
    Ok(())
}

fn mark_unattended(store: &Store, agent: &AgentId) -> Result<()> {
    store.conn().execute(
        "UPDATE agent_placements SET unattended = 1 WHERE agent_id = ?1",
        [agent.as_str()],
    )?;
    Ok(())
}

fn forget_placement(store: &Store, agent: &AgentId) -> Result<()> {
    store.conn().execute(
        "DELETE FROM agent_placements WHERE agent_id = ?1",
        [agent.as_str()],
    )?;
    Ok(())
}

pub(crate) fn isolation_of(store: &Store, agent: &AgentId) -> Option<(Isolation, bool)> {
    let (isolation, unattended): (String, bool) = store
        .conn()
        .query_row(
            "SELECT isolation, unattended FROM agent_placements WHERE agent_id = ?1",
            [agent.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten()?;
    let isolation = serde_json::from_value(serde_json::Value::String(isolation)).ok()?;
    Some((isolation, unattended))
}

pub(crate) fn requester_of(store: &Store, agent: &AgentId) -> Option<String> {
    store
        .conn()
        .query_row(
            "SELECT requester FROM agent_placements WHERE agent_id = ?1",
            [agent.as_str()],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
        .filter(|member| !member.is_empty())
}

async fn accepts(hub: &HubClient, config: &Config, requester: &Requester) -> Result<()> {
    if config
        .machine_accept
        .iter()
        .any(|a| a == MACHINE_ACCEPT_TEAM || a == &requester.member)
    {
        return Ok(());
    }
    if hub.me().await?.id == requester.member {
        return Ok(());
    }
    bail!(
        "this Machine takes no work from {}: its owner lists who may in `machine_accept`",
        requester.name
    )
}

impl Daemon {
    pub(crate) async fn run_machine_work(self: Arc<Self>) {
        loop {
            match crate::machines::machine_id(&self.store) {
                Ok(machine) => {
                    let hubs = RuleHubs::now();
                    for (hub_key, hub) in hubs.reachable() {
                        self.pull_machine_work(&machine, hub_key, hub).await;
                        self.check_coordinators(hub_key, hub).await;
                    }
                }
                Err(e) => tracing::warn!(error = %e, "reading this Machine's id failed"),
            }
            tokio::select! {
                _ = self.shutdown.cancelled() => break,
                _ = tokio::time::sleep(PULL_EVERY) => {}
            }
        }
    }

    pub(crate) async fn pull_machine_work(
        self: &Arc<Self>,
        machine: &str,
        hub_key: &str,
        hub: &HubClient,
    ) {
        match hub.machine_work(machine).await {
            Ok(items) => {
                for item in items {
                    self.take_machine_work(hub_key, hub, item).await;
                }
            }
            Err(e) => {
                tracing::debug!(hub = hub_key, error = %e, "reading the work placed on this Machine failed")
            }
        }
    }

    async fn take_machine_work(self: &Arc<Self>, hub_key: &str, hub: &HubClient, item: QueuedWork) {
        if let MachineWork::Deliver {
            agent,
            to,
            via,
            title,
            body,
            ..
        } = &item.work
        {
            if !DELIVERING.lock().unwrap().insert(item.id.clone()) {
                return;
            }
            let daemon = self.clone();
            let hub = hub.clone();
            let (agent, to, via) = (agent.clone(), to.clone(), *via);
            let (title, body) = (title.clone(), body.clone());
            tokio::spawn(async move {
                let how = (via, title.as_deref(), body.as_deref());
                let delivered =
                    crate::deliver::deliver(&daemon.store, &agent, to.as_deref(), how).await;
                if let Ok(report) = &delivered {
                    if crate::deliver::leaves_no_worktree(via, report) {
                        let branch = report["branch"]
                            .as_str()
                            .filter(|b| *b != "HEAD" && report["to"] != *b);
                        if let Err(e) =
                            crate::deliver::remove_worktree(&daemon, &agent, branch).await
                        {
                            tracing::warn!(agent = %agent, error = %e, "removing a delivered Worktree failed");
                        }
                    }
                }
                let done = match delivered {
                    Ok(report) => WorkDone {
                        id: item.id.clone(),
                        report: Some(report),
                        ..WorkDone::default()
                    },
                    Err(e) => WorkDone {
                        id: item.id.clone(),
                        error: Some(format!("{e:#}")),
                        ..WorkDone::default()
                    },
                };
                if let Err(e) = hub.machine_work_done(&done).await {
                    tracing::debug!(work = %item.id, error = %e, "reporting a delivery failed");
                }
                DELIVERING.lock().unwrap().remove(&item.id);
            });
            return;
        }
        let outcome = match take_before_start(&self.store, hub_key, &item.id) {
            Ok(Some(outcome)) => {
                match recover_placed_role(&self.store, hub_key, &item.id, &item.work, outcome) {
                    Ok(recovered) => recovered,
                    Err(error) => {
                        tracing::warn!(work = %item.id, %error, "recovering placed role failed");
                        return;
                    }
                }
            }
            Ok(None) => {
                let outcome = self
                    .start_placed(hub_key, hub, &item.id, &item.work)
                    .await
                    .map_err(|e| format!("{e:#}"));
                if let Err(e) = settle(&self.store, hub_key, &item.id, &outcome) {
                    tracing::warn!(work = %item.id, error = %e, "recording placed work failed");
                }
                outcome
            }
            Err(e) => {
                tracing::warn!(work = %item.id, error = %e, "taking placed work failed");
                return;
            }
        };
        let mut done = match outcome {
            Ok(started) => WorkDone {
                id: item.id.clone(),
                agent: Some(started.agent),
                channel: started.channel,
                ..WorkDone::default()
            },
            Err(error) => WorkDone {
                id: item.id.clone(),
                error: Some(error),
                ..WorkDone::default()
            },
        };
        if done.error.is_none() {
            match crate::role_run::reported_with_agent(&self.store, hub_key, &item.id) {
                Ok(None) => {
                    let agent = done.agent.clone().map(berth_core::AgentId);
                    done.prompts_observed = agent.and_then(|agent| {
                        crate::factory_actions::prompts_observed(&self.store, &agent)
                    });
                }
                Ok(Some((agent, crate::role_run::Reported::Waiting))) => {
                    if let MachineWork::StartAgent {
                        isolation: Isolation::Host,
                        ..
                    } = &item.work
                    {
                        if let Err(error) = self.recover_waiting_role(&agent).await {
                            tracing::warn!(work = %item.id, %error, "resuming an interrupted role failed");
                        }
                    }
                    return;
                }
                Ok(Some((agent, crate::role_run::Reported::Report(report)))) => {
                    done.report = Some(report);
                    done.spent = crate::role_spent::spent(self, &agent).await;
                    done.prompts_observed =
                        crate::factory_actions::prompts_observed(&self.store, &agent);
                    done.agent = Some(agent.0);
                }
                Ok(Some((agent, crate::role_run::Reported::Failed(error)))) => {
                    done.error = Some(error);
                    done.prompts_observed =
                        crate::factory_actions::prompts_observed(&self.store, &agent);
                    done.agent = Some(agent.0);
                }
                Err(e) => {
                    tracing::warn!(work = %item.id, error = %e, "reading a role report failed");
                    return;
                }
            }
        }
        if done.prompts_observed.is_some() {
            crate::rule_outbox::flush(&self.store, hub_key, hub).await;
        }
        match hub.machine_work_done(&done).await {
            Ok(()) => {
                if let Err(e) = forget(&self.store, hub_key, &item.id) {
                    tracing::warn!(work = %item.id, error = %e, "forgetting placed work failed");
                }
            }
            Err(e) => tracing::debug!(work = %item.id, error = %e, "reporting placed work failed"),
        }
    }

    async fn start_placed(
        self: &Arc<Self>,
        hub_key: &str,
        hub: &HubClient,
        work_id: &str,
        work: &MachineWork,
    ) -> Result<Started> {
        let MachineWork::StartAgent {
            creation_source,
            project,
            branch,
            base,
            harness,
            profile,
            model,
            effort,
            prompt,
            isolation,
            unattended,
            requester,
            channel,
            role,
            ..
        } = work
        else {
            bail!("this Machine runs a berth too old for this work: update berth on it");
        };
        let role = role.clone().map(|run| crate::role_run::RoleLaunch {
            hub_key: hub_key.to_owned(),
            work: work_id.to_owned(),
            run,
            brief: Some(prompt.clone()),
        });
        let config = Config::load();
        if let Some(id) = profile {
            anyhow::ensure!(
                role.is_some()
                    && *isolation == Isolation::Host
                    && hub.me().await?.id == requester.member,
                "a named role account requires personal work on the owner's host"
            );
            anyhow::ensure!(
                AgentKind::is_named_profile(id)
                    && harness.as_deref() == Some(AgentKind::of_provider(id).as_str())
                    && !config.providers.archived_subscription_profiles.contains(id),
                "choose an active profile for the specified harness"
            );
        }
        let assigned =
            harness.is_some() || model.is_some() || effort.is_some() || profile.is_some();
        if let Some(launch) = role.as_ref().filter(|_| !assigned) {
            if let Some(earlier) = launch.run.resume.clone().map(AgentId) {
                if self.resume_role(&earlier, launch, prompt).await? {
                    let key = launch.run.task.as_deref().filter(|k| !k.trim().is_empty());
                    let worktree = self.store.get_agent(&earlier)?.map(|a| a.worktree_id);
                    if let (Some(key), Some(worktree)) = (key, worktree) {
                        if let Err(e) = self
                            .start_coordinator(hub_key, hub, key, work_id, worktree)
                            .await
                        {
                            tracing::warn!(work_item = %key, error = %e, "starting the coordinator failed");
                        }
                    }
                    return Ok(Started {
                        agent: earlier.0,
                        channel: channel.clone(),
                    });
                }
            }
        }
        match isolation {
            Isolation::Host => {}
            Isolation::Container => {
                crate::container::offer(&config)
                    .map_err(|why| anyhow!("this Machine runs no container Agents: {why}"))?;
            }
            Isolation::Sandbox => {
                if crate::sandbox_run::mode().is_none() {
                    bail!("this Machine runs no Agents in `sandbox` isolation");
                }
                if let Err(e) = crate::hub_projects::register(&self.store, hub_key, hub).await {
                    tracing::warn!(error = %e, "matching the sandbox's repos to hub Projects failed");
                }
            }
        }
        let in_sandbox = *isolation == Isolation::Sandbox;
        if !in_sandbox {
            accepts(hub, &config, requester).await?;
        }
        let (kind, routed_model, routed_effort) =
            match harness.as_deref().filter(|h| !h.trim().is_empty()) {
                Some(name) => (
                    AgentKind::parse(name)
                        .filter(|kind| AgentKind::NATIVE.contains(kind))
                        .ok_or_else(|| anyhow!("no harness `{name}` in berth"))?,
                    None,
                    None,
                ),
                None => {
                    let stage = role.as_ref().and_then(|launch| launch.run.stage.as_deref());
                    let role_name = role.as_ref().map(|launch| launch.run.role.as_str());
                    let picked = self.pick_routed_target(stage, role_name).await;
                    (picked.kind, picked.model, picked.effort)
                }
            };
        let effective_model = model.clone().or(routed_model);
        let effective_effort = effort.clone().or(routed_effort);
        let project_id = self.project_for(hub_key, project, &config).await?;
        if *isolation == Isolation::Container && role.is_some() {
            bail!(
                "a role run starts on the host or in a sandbox; containers do not report roles yet"
            );
        }
        if *isolation == Isolation::Container {
            let agent = AgentId::generate();
            let name = crate::sibling::sibling_name(&[]);
            remember_placement(&self.store, &agent, hub_key, work_id, requester, *isolation)?;
            if *unattended {
                mark_unattended(&self.store, &agent)?;
            }
            let from = crate::container::CheckoutFrom {
                project: &project_id,
                remote: &project.remote,
                branch: branch.as_deref(),
                base: base.as_deref(),
            };
            let launch = ChatLaunch {
                creation_source: *creation_source,
                model: effective_model.clone(),
                effort: effective_effort.clone(),
                prompt: Some(prompt.clone()),
                definition: None,
                access: None,
                role: None,
            };
            if let Err(e) = self
                .start_contained(agent.clone(), from, name.clone(), kind, launch)
                .await
            {
                let _ = forget_placement(&self.store, &agent);
                return Err(e);
            }
            return self
                .tell_requester(hub, &config, agent, &name, channel.as_deref(), requester)
                .await;
        }
        let worktree = self
            .worktree_for(&project_id, branch.as_deref(), base.as_deref())
            .await?;
        let (_, _, agents, _) = self.store.load_tree()?;
        let taken = agents
            .iter()
            .filter(|a| a.worktree_id == worktree)
            .map(|a| a.name.clone())
            .collect::<Vec<_>>();
        let staged = role.as_ref().and_then(|launch| {
            let name = stage_name(&launch.run)?;
            match crate::role_run::same_stage_sessions(&self.store, launch).unwrap_or(0) {
                0 => Some(name),
                earlier => Some(format!("{name} · {}", earlier + 1)),
            }
        });
        let auto_title = staged.is_none();
        let work_item = role.as_ref().and_then(|launch| launch.run.task.clone());
        let name = staged.unwrap_or_else(|| crate::sibling::sibling_name(&taken));
        let start = async {
            if let Some(profile) = profile {
                let launch = ChatLaunch {
                    creation_source: *creation_source,
                    model: effective_model,
                    effort: effective_effort,
                    prompt: Some(prompt.clone()),
                    definition: None,
                    access: Some("personal".into()),
                    role,
                };
                return self
                    .create_acp_agent(worktree.clone(), name.clone(), profile, auto_title, launch)
                    .await;
            }
            self.create_agent_by_default(CreateAgentSpec {
                creation_source: *creation_source,
                worktree: worktree.clone(),
                name: name.clone(),
                kind,
                model: effective_model,
                effort: effective_effort,
                auto_title,
                starting_prompt: Some(prompt.clone()),
                definition: None,
                access: None,
                role,
            })
            .await
        };
        let created = if in_sandbox {
            crate::model_access::leased_by_work(hub_key, hub, work_id, start).await?
        } else {
            start.await?
        };
        let EntityId::Agent(agent) = created else {
            bail!("starting the Agent returned no Agent");
        };
        if let Err(e) =
            remember_placement(&self.store, &agent, hub_key, work_id, requester, *isolation)
        {
            tracing::warn!(agent = %agent, error = %e, "recording who placed the Agent failed");
        }
        crate::factory_priority::lower_live(self, &agent);
        if let Some(key) = work_item.filter(|k| !k.trim().is_empty()) {
            if let Err(e) = self
                .start_coordinator(hub_key, hub, &key, work_id, worktree.clone())
                .await
            {
                tracing::warn!(work_item = %key, error = %e, "starting the coordinator failed");
            }
        }
        let started = self
            .tell_requester(
                hub,
                &config,
                agent.clone(),
                &name,
                channel.as_deref(),
                requester,
            )
            .await?;
        if in_sandbox {
            self.follow_sandbox_run(
                hub.clone(),
                agent,
                worktree,
                work_id.to_owned(),
                started.channel.clone(),
            );
        }
        Ok(started)
    }

    async fn tell_requester(
        &self,
        hub: &HubClient,
        config: &Config,
        agent: AgentId,
        name: &str,
        channel: Option<&str>,
        requester: &Requester,
    ) -> Result<Started> {
        let machine = crate::machines::machine_name(config);
        let channel = match self
            .announce_placed(hub, &agent, name, channel, requester, &machine)
            .await
        {
            Ok(key) => {
                if !requester.member.is_empty() {
                    if let Err(e) = crate::team_access::insert_grant(
                        &self.store,
                        &key,
                        &agent,
                        &requester.member,
                        &requester.name,
                    ) {
                        tracing::warn!(agent = %agent, error = %e, "granting the requester failed");
                    }
                }
                Some(key)
            }
            Err(e) => {
                tracing::warn!(agent = %agent, error = %e, "telling the requester in a Channel failed");
                None
            }
        };
        Ok(Started {
            agent: agent.0,
            channel,
        })
    }

    async fn project_for(
        self: &Arc<Self>,
        hub_key: &str,
        project: &WorkProject,
        config: &Config,
    ) -> Result<ProjectId> {
        if let Some(id) = local_project(&self.store, hub_key, &project.id)? {
            return Ok(id);
        }
        let dir = projects_dir(config).join(folder_of(&project.id));
        let id = match project_at(&self.store, &dir)? {
            Some(id) => id,
            None => {
                if !dir.exists() {
                    if project.remote.trim().is_empty() {
                        bail!(
                            "this Machine has no checkout of `{}` and the work names no remote to clone",
                            project.name
                        );
                    }
                    clone_into(&project.remote, &dir).await?;
                }
                let name = Some(project.name.trim().to_owned()).filter(|n| !n.is_empty());
                let EntityId::Project(id) = self.add_project(&dir, name, false, None).await? else {
                    bail!("adding the clone returned no Project");
                };
                id
            }
        };
        self.store.conn().execute(
            "INSERT OR REPLACE INTO hub_projects (project_id, hub_key, hub_project)
             VALUES (?1, ?2, ?3)",
            params![id.0, hub_key, project.id],
        )?;
        Ok(id)
    }

    async fn worktree_for(
        self: &Arc<Self>,
        project: &ProjectId,
        branch: Option<&str>,
        base: Option<&str>,
    ) -> Result<WorktreeId> {
        let (_, worktrees, _, _) = self.store.load_tree()?;
        let of_project: Vec<_> = worktrees
            .iter()
            .filter(|w| &w.project_id == project)
            .collect();
        let Some(branch) = branch.map(str::trim).filter(|b| !b.is_empty()) else {
            return of_project
                .iter()
                .find(|w| w.is_main)
                .map(|w| w.id.clone())
                .ok_or_else(|| anyhow!("the Project has no root worktree on this Machine"));
        };
        if let Some(w) = of_project.iter().find(|w| w.branch == branch) {
            return Ok(w.id.clone());
        }
        let (worktree, warning) = match base.map(str::trim).filter(|b| !b.is_empty()) {
            Some(target) => self.create_worktree_toward(project, branch, target).await?,
            None => {
                self.create_worktree_from_base(project, branch, None)
                    .await?
            }
        };
        if let Some(warning) = warning {
            tracing::info!(branch = %branch, warning = %warning, "placed work: the worktree was made with a warning");
        }
        Ok(worktree.id)
    }

    async fn announce_placed(
        &self,
        hub: &HubClient,
        agent: &AgentId,
        name: &str,
        channel: Option<&str>,
        requester: &Requester,
        machine: &str,
    ) -> Result<String> {
        let key = match channel {
            Some(key) => key.to_owned(),
            None => self.agent_channel_key(agent)?,
        };
        let member = hub.register_agent(agent.as_str(), Some(name)).await?;
        hub.create_channel(&key).await?;
        if !requester.member.is_empty() {
            hub.add_member(&key, &requester.member).await?;
        }
        let text = format!("Started on {machine} for {}.", requester.name);
        hub.publish(&key, KIND_MESSAGE, &text, &[], Some(member.as_str()))
            .await?;
        Ok(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub_projects::tests::git_in;
    use crate::hub_rules::tests::{test_hub, TEAM};
    use crate::registry::tests::test_daemon;
    use berth_hub::{MachineRegistration, PlaceTarget, Placement, WorkStatus};
    use serde_json::json;

    #[test]
    fn a_stage_session_is_named_by_its_work_item_and_stage() {
        let run = |task: Option<&str>, stage: Option<&str>| berth_hub::RoleRun {
            role: "jig:planner".into(),
            stage: stage.map(str::to_owned),
            task: task.map(str::to_owned),
            resume: None,
        };
        assert_eq!(
            stage_name(&run(Some("ACME/platform/frontend#813"), Some("plan"))).as_deref(),
            Some("frontend#813 · plan")
        );
        assert_eq!(
            stage_name(&run(Some("ABC-12"), Some("triage"))).as_deref(),
            Some("ABC-12 · triage")
        );
        assert_eq!(stage_name(&run(None, Some("plan"))), None);
        assert_eq!(stage_name(&run(Some("ABC-12"), None)), None);
    }

    fn bare_repo_with_a_commit(root: &Path) -> PathBuf {
        let seed = root.join("seed");
        std::fs::create_dir(&seed).unwrap();
        git_in(&seed, &["init", "-q", "-b", "main"]);
        std::fs::write(seed.join("README.md"), "shop").unwrap();
        git_in(&seed, &["add", "README.md"]);
        git_in(
            &seed,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-q",
                "-m",
                "seed",
            ],
        );
        let bare = root.join("shop.git");
        git_in(
            root,
            &[
                "clone",
                "-q",
                "--bare",
                &seed.to_string_lossy(),
                &bare.to_string_lossy(),
            ],
        );
        bare
    }

    #[tokio::test]
    async fn a_placed_agents_worktree_and_branch_go_once_its_work_is_delivered() {
        let dir = tempfile::tempdir().unwrap();
        let remote = bare_repo_with_a_commit(dir.path());
        let daemon = test_daemon();
        let config = Config {
            machine_projects_dir: Some(dir.path().join("machines").to_string_lossy().into_owned()),
            ..Config::default()
        };
        let project = WorkProject {
            id: "hp-shop".into(),
            remote: remote.to_string_lossy().into_owned(),
            name: "shop".into(),
        };
        let checkout = daemon.project_for(TEAM, &project, &config).await.unwrap();
        let placed = daemon
            .worktree_for(&checkout, Some("factory/K-1"), None)
            .await
            .unwrap();
        let own = daemon
            .worktree_for(&checkout, Some("by-hand"), None)
            .await
            .unwrap();
        crate::registry::tests::seed_agent(&daemon, "agent-placed", &placed.0, None);
        crate::registry::tests::seed_agent(&daemon, "agent-own", &own.0, None);
        let requester = Requester {
            member: "ann".into(),
            name: "ann".into(),
        };
        let agent = AgentId("agent-placed".into());
        remember_placement(
            &daemon.store,
            &agent,
            TEAM,
            "mw-1",
            &requester,
            Isolation::Host,
        )
        .unwrap();
        let placed_dir = daemon.store.get_worktree(&placed).unwrap().unwrap().path;
        let own_dir = daemon.store.get_worktree(&own).unwrap().unwrap().path;
        let repo = daemon
            .store
            .get_project(&checkout)
            .unwrap()
            .unwrap()
            .repo_path;

        crate::deliver::remove_worktree(&daemon, "agent-own", None)
            .await
            .unwrap();
        crate::deliver::remove_worktree(&daemon, "agent-placed", None)
            .await
            .unwrap();

        assert!(!placed_dir.exists(), "the placed Agent's Worktree is gone");
        assert!(daemon.store.get_worktree(&placed).unwrap().is_none());
        assert!(own_dir.exists(), "a Worktree no rule made stays");
        let branches = crate::git::list_branches(&repo).await.unwrap();
        assert!(!branches.iter().any(|b| b == "factory/K-1"), "{branches:?}");
        assert!(branches.iter().any(|b| b == "by-hand"), "{branches:?}");
    }

    #[tokio::test]
    async fn work_for_a_repo_this_machine_lacks_is_cloned_once_and_never_started_twice() {
        let dir = tempfile::tempdir().unwrap();
        let remote = bare_repo_with_a_commit(dir.path());
        let daemon = test_daemon();
        let clones = dir.path().join("machines");
        let config = Config {
            machine_projects_dir: Some(clones.to_string_lossy().into_owned()),
            ..Config::default()
        };
        let project = WorkProject {
            id: "hp-shop".into(),
            remote: remote.to_string_lossy().into_owned(),
            name: "shop".into(),
        };

        let first = daemon.project_for(TEAM, &project, &config).await.unwrap();
        let again = daemon.project_for(TEAM, &project, &config).await.unwrap();
        assert_eq!(first, again, "the second work reuses the clone");
        assert!(clones.join("hp-shop").join("README.md").exists());
        let worktree = daemon
            .worktree_for(&first, Some("fix-login"), None)
            .await
            .unwrap();
        let made = daemon.store.get_worktree(&worktree).unwrap().unwrap();
        assert_eq!(made.branch, "fix-login");
        assert_eq!(
            daemon
                .worktree_for(&first, Some("fix-login"), None)
                .await
                .unwrap(),
            worktree
        );

        let (_hub, team) = test_hub(dir.path(), "team").await;
        let machine = crate::machines::machine_id(&daemon.store).unwrap();
        team.register_machine(&MachineRegistration {
            id: machine.clone(),
            name: "box".into(),
            labels: vec!["isolation:host".into()],
            facts: json!({}),
            accepts: vec!["own".into()],
        })
        .await
        .unwrap();
        let placed = team
            .place(&Placement {
                on: PlaceTarget::Machine("box".into()),
                needs: vec![],
                work: MachineWork::StartAgent {
                    creation_source: None,
                    project: project.clone(),
                    branch: Some("fix-login".into()),
                    base: None,
                    definition: None,
                    harness: Some("claude".into()),
                    profile: None,
                    model: None,
                    effort: None,
                    prompt: "fix the login page".into(),
                    isolation: Isolation::Host,
                    unattended: false,
                    requester: Requester::default(),
                    channel: None,
                    role: None,
                    semaphores: Vec::new(),
                    reaches: Vec::new(),
                },
            })
            .await
            .unwrap();
        daemon
            .store
            .conn()
            .execute(
                "INSERT INTO machine_work_taken (hub_key, id, taken_at) VALUES (?1, ?2, 0)",
                params![TEAM, placed.id],
            )
            .unwrap();

        daemon.pull_machine_work(&machine, TEAM, &team).await;

        assert!(team.machine_work(&machine).await.unwrap().is_empty());
        let mine = team.placed().await.unwrap();
        assert_eq!(mine[0].status, WorkStatus::Failed);
        let error = mine[0].result.as_ref().unwrap()["error"].to_string();
        assert!(error.contains(LOST_BY_AN_EARLIER_DAEMON), "{error}");
        assert!(
            daemon.store.load_tree().unwrap().2.is_empty(),
            "work taken before a crash started an Agent again"
        );
    }
}
