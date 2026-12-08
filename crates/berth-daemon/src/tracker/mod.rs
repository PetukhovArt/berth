mod credentials;
mod driver;
pub(crate) mod forge_watch;
mod forge_watch_gitlab;
mod github;
pub(crate) mod gitlab;
mod jira;
mod mirror;
pub(crate) mod split;
pub(crate) mod watcher;
mod work_map;

use anyhow::{anyhow, bail, Context, Result};
use berth_core::tracker::{TrackerBinding, TrackerCall, TrackerKind, TrackerProject};
use berth_core::{AgentId, ServerEvent};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use crate::store::Store;
pub(crate) use driver::Driver;
pub(crate) use github::Github;
pub(crate) use gitlab::Gitlab;
pub(crate) use jira::Jira;

const GITHUB_HOST: &str = "github.com";

pub(crate) fn workspace_of(
    store: &Store,
    agent: Option<&AgentId>,
    workspace: Option<&str>,
) -> Result<String> {
    if let Some(agent) = agent {
        let found: Option<String> = store
            .conn()
            .query_row(
                "SELECT COALESCE(p.workspace_id, 'default') FROM agents a
                 JOIN worktrees w ON w.id = a.worktree_id JOIN projects p ON p.id = w.project_id
                 WHERE a.id = ?1",
                [agent.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(found) = found {
            return Ok(found);
        }
    }
    if let Some(named) = workspace {
        if store
            .get_workspace(&berth_core::WorkspaceId(named.to_owned()))?
            .is_some()
        {
            return Ok(named.to_owned());
        }
        return store
            .workspace_by_name(named)?
            .map(|id| id.0)
            .ok_or_else(|| anyhow!("no Workspace `{named}`"));
    }
    Ok(store.active_workspace_id()?.0)
}

pub(crate) fn binding(store: &Store, workspace: &str) -> Result<Option<TrackerBinding>> {
    let text: Option<String> = store
        .conn()
        .query_row(
            "SELECT binding FROM workspace_trackers WHERE workspace_id = ?1",
            [workspace],
            |r| r.get(0),
        )
        .optional()?;
    text.map(|t| serde_json::from_str(&t).context("the stored tracker binding is unreadable"))
        .transpose()
}

fn bind(store: &Store, workspace: &str, binding: &TrackerBinding) -> Result<()> {
    store.conn().execute(
        "INSERT OR REPLACE INTO workspace_trackers (workspace_id, binding, updated_at)
         VALUES (?1, ?2, ?3)",
        params![workspace, serde_json::to_string(binding)?, now_ms()],
    )?;
    Ok(())
}

pub(crate) fn key_of(binding: &TrackerBinding, key: &str) -> Result<(TrackerProject, u64)> {
    let bad = || anyhow!("`{key}` is not an issue key such as #12, owner/repo#12 or KEY-12");
    let (project, number) = match berth_core::tracker::split_issue_key(key) {
        Some(("", number)) => (binding.tracker.clone(), number),
        Some((project, number)) => (binding.tracker.in_project(project), number),
        None => (
            binding.tracker.clone(),
            key.trim().parse().map_err(|_| bad())?,
        ),
    };
    within(binding, &project)?;
    Ok((project, number))
}

fn within(binding: &TrackerBinding, project: &TrackerProject) -> Result<()> {
    if !binding.covers(project) {
        bail!(
            "`{project}` is outside the Workspace's tracker binding ({})",
            binding.tracker
        );
    }
    Ok(())
}

fn project_of(binding: &TrackerBinding, project: Option<&str>) -> Result<TrackerProject> {
    let project = match project {
        Some(name) => binding.tracker.in_project(name),
        None => binding.tracker.clone(),
    };
    within(binding, &project)?;
    Ok(project)
}

pub(crate) async fn run(
    binding: &TrackerBinding,
    call: &TrackerCall,
    hub: &Driver,
) -> Result<Value> {
    Ok(match call {
        TrackerCall::Get { key } => {
            let (project, number) = key_of(binding, key)?;
            json!(hub.issue(&project.project, number).await?)
        }
        TrackerCall::Search { query, project } => {
            let project = project_of(binding, project.as_deref())?;
            json!(hub.search(&project.project, query).await?)
        }
        TrackerCall::Create {
            title,
            body,
            project,
            parent,
            labels,
        } => {
            let project = project_of(binding, project.as_deref())?;
            let parent = parent.as_deref().map(|p| key_of(binding, p)).transpose()?;
            if !labels.is_empty() && !binding.mirror.labels {
                bail!("labels are off for this Workspace's tracker binding (mirror labels)");
            }
            let (issue, id) = hub.create(&project.project, title, body, labels).await?;
            if let Some((parent, number)) = parent {
                hub.link_made(
                    (&parent.project, number),
                    (&project.project, id),
                    berth_core::tracker::LinkKind::Parent,
                )
                .await
                .with_context(|| format!("{} was made, but not linked to its parent", issue.key))?;
            }
            json!(issue)
        }
        TrackerCall::Comment { key, body } => {
            if !binding.mirror.comments {
                bail!("comments are off for this Workspace's tracker binding (mirror comments)");
            }
            let (project, number) = key_of(binding, key)?;
            let body = mirror::signed(body);
            json!({ "url": hub.comment(&project.project, number, &body).await? })
        }
        TrackerCall::Label { key, add, remove } => {
            if !binding.mirror.labels {
                bail!("labels are off for this Workspace's tracker binding (mirror labels)");
            }
            let (project, number) = key_of(binding, key)?;
            json!({ "labels": hub.label(&project.project, number, add, remove).await? })
        }
        TrackerCall::Link { key, to, kind } => {
            let (project, number) = key_of(binding, key)?;
            let (other, other_number) = key_of(binding, to)?;
            hub.link(
                &project.project,
                number,
                (&other.project, other_number),
                *kind,
            )
            .await?;
            json!({ "ok": true })
        }
        TrackerCall::Bind { .. } | TrackerCall::Binding | TrackerCall::Map => {
            bail!("not a tracker call")
        }
    })
}

pub(crate) async fn labels_in(binding: &TrackerBinding, hub: &Driver) -> Vec<String> {
    let mut problems = Vec::new();
    for project in std::iter::once(&binding.tracker).chain(&binding.forges) {
        let mut labels = vec![binding.intake_label()];
        if binding.mirror.labels && *project == binding.tracker {
            labels.extend([mirror::WORKING, mirror::WAITING]);
        }
        for label in labels {
            if let Err(e) = hub.ensure_label(&project.project, label).await {
                problems.push(format!(
                    "the label `{label}` is missing in {project} and could not be made: {e:#}"
                ));
            }
        }
    }
    problems
}

pub(crate) fn binding_for(store: &Store, key: &str) -> Option<TrackerBinding> {
    watcher::bindings(store)
        .ok()?
        .into_iter()
        .map(|(_, binding)| binding)
        .find(|binding| key_of(binding, key).is_ok())
}

pub(crate) async fn create_children(store: &Store, parent: &str, slices: &Value) -> Result<Value> {
    let binding = binding_for(store, parent)
        .ok_or_else(|| anyhow!("no Workspace on this Machine binds the tracker of {parent}"))?;
    split::create(&binding, &driver(&binding).await?, parent, slices).await
}

pub(crate) async fn github_dotcom() -> Result<Github> {
    Github::dotcom(credentials::github_token(GITHUB_HOST).await?)
}

pub(crate) async fn gitlab_of(tracker: &TrackerProject) -> Result<Gitlab> {
    let (Some(api), Some(host)) = (tracker.api_base(), tracker.bare_host()) else {
        bail!("the GitLab binding {tracker} names no host");
    };
    Gitlab::new(&api, credentials::gitlab_token(host).await?)
}

async fn jira_of(tracker: &TrackerProject) -> Result<Jira> {
    let (Some(api), Some(host)) = (tracker.api_base(), tracker.bare_host()) else {
        bail!("the Jira binding {tracker} names no host");
    };
    Jira::new(&api, credentials::jira_auth(host).await?)
}

pub(crate) async fn driver(binding: &TrackerBinding) -> Result<Driver> {
    let tracker = &binding.tracker;
    Ok(match tracker.kind {
        TrackerKind::Github => {
            Github::dotcom(credentials::github_token(GITHUB_HOST).await?)?.into()
        }
        TrackerKind::Gitlab => gitlab_of(tracker).await?.into(),
        TrackerKind::Jira => jira_of(tracker).await?.into(),
    })
}

pub(crate) async fn handle(
    store: &Store,
    call_json: &str,
    agent: Option<AgentId>,
    workspace: Option<String>,
) -> Result<String> {
    let call: TrackerCall = serde_json::from_str(call_json).context("not a tracker call")?;
    let workspace = workspace_of(store, agent.as_ref(), workspace.as_deref())?;
    let reply = match call {
        TrackerCall::Bind { binding } => {
            bind(store, &workspace, &binding)?;
            let problems = match driver(&binding).await {
                Ok(hub) => labels_in(&binding, &hub).await,
                Err(e) => vec![format!("no intake label was checked: {e:#}")],
            };
            json!({ "workspace": workspace, "binding": binding, "problems": problems })
        }
        TrackerCall::Binding => {
            json!({ "workspace": workspace, "binding": binding(store, &workspace)? })
        }
        call => {
            let bound = binding(store, &workspace)?.ok_or_else(|| {
                anyhow!(
                    "Workspace `{workspace}` has no tracker: bind one with `berth tracker bind`"
                )
            })?;
            let hub = driver(&bound).await?;
            if call == TrackerCall::Map {
                let github = hub
                    .github()
                    .ok_or_else(|| anyhow!("the Work canvas reads a GitHub tracker only"))?;
                return Ok(serde_json::to_string(
                    &work_map::map(store, &bound, github).await?,
                )?);
            }
            let reply = match run(&bound, &call, &hub).await {
                Ok(reply) => reply,
                Err(e) => return Err(labels_off_when_hidden(store, &workspace, bound, e)),
            };
            log_own_write(store, &workspace, &bound, &call, &reply)?;
            reply
        }
    };
    Ok(serde_json::to_string(&reply)?)
}

fn labels_off_when_hidden(
    store: &Store,
    workspace: &str,
    mut binding: TrackerBinding,
    e: anyhow::Error,
) -> anyhow::Error {
    if !format!("{e:#}").contains(jira::LABELS_HIDDEN) {
        return e;
    }
    binding.mirror.labels = false;
    if let Err(stored) = bind(store, workspace, &binding) {
        return e.context(format!("turning labels off failed: {stored:#}"));
    }
    e.context("labels are now off for this Workspace's tracker binding (mirror labels)")
}

fn log_own_write(
    store: &Store,
    workspace: &str,
    binding: &TrackerBinding,
    call: &TrackerCall,
    reply: &Value,
) -> Result<()> {
    match call {
        TrackerCall::Comment { key, .. } => {
            let (project, number) = key_of(binding, key)?;
            let url = reply["url"].as_str().unwrap_or_default();
            mirror::log_comment(store, workspace, &project.issue_key(number), url)
        }
        TrackerCall::Label { key, add, remove } => {
            let (project, number) = key_of(binding, key)?;
            let change = format!("+{} -{}", add.join(","), remove.join(","));
            mirror::log_label(store, workspace, &project.issue_key(number), &change)
        }
        _ => Ok(()),
    }
}

pub(crate) fn reply(req_id: u64, result: Result<String>) -> ServerEvent {
    match result {
        Ok(json) => ServerEvent::Hub { req_id, json },
        Err(e) => ServerEvent::Error {
            req_id: Some(req_id),
            message: format!("{e:#}"),
        },
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod forge_watch_gitlab_tests;
#[cfg(test)]
mod forge_watch_tests;
#[cfg(test)]
mod gitlab_tests;
#[cfg(test)]
mod jira_tests;
#[cfg(test)]
mod mirror_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod watcher_tests;
