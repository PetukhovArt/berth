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

use std::collections::BTreeMap;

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

fn agent_context(store: &Store, agent: &AgentId) -> Result<Option<(String, String)>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT COALESCE(p.workspace_id, 'default'), p.name FROM agents a
             JOIN worktrees w ON w.id = a.worktree_id JOIN projects p ON p.id = w.project_id
             WHERE a.id = ?1",
            [agent.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

pub(crate) fn workspace_of(
    store: &Store,
    agent: Option<&AgentId>,
    workspace: Option<&str>,
) -> Result<String> {
    if let Some(agent) = agent {
        if let Some((found, _)) = agent_context(store, agent)? {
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

pub(crate) fn project_binding(
    store: &Store,
    workspace: &str,
    project: &str,
) -> Result<Option<TrackerBinding>> {
    let text: Option<String> = store
        .conn()
        .query_row(
            "SELECT binding FROM project_trackers WHERE workspace_id = ?1 AND project_name = ?2",
            params![workspace, project],
            |r| r.get(0),
        )
        .optional()?;
    text.map(|t| serde_json::from_str(&t).context("the stored tracker binding is unreadable"))
        .transpose()
}

pub(crate) fn project_bindings(
    store: &Store,
    workspace: &str,
) -> Result<BTreeMap<String, TrackerBinding>> {
    let conn = store.conn();
    let mut st = conn.prepare(
        "SELECT project_name, binding FROM project_trackers WHERE workspace_id = ?1 ORDER BY project_name",
    )?;
    let rows = st
        .query_map([workspace], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = BTreeMap::new();
    for (name, text) in rows {
        let parsed: TrackerBinding =
            serde_json::from_str(&text).context("the stored tracker binding is unreadable")?;
        out.insert(name, parsed);
    }
    Ok(out)
}

pub(crate) fn binding_for_project(
    store: &Store,
    workspace: &str,
    project: Option<&str>,
) -> Result<Option<TrackerBinding>> {
    if let Some(name) = project {
        if let Some(found) = project_binding(store, workspace, name)? {
            return Ok(Some(found));
        }
    }
    binding(store, workspace)
}

fn bind(store: &Store, workspace: &str, binding: &TrackerBinding) -> Result<()> {
    store.conn().execute(
        "INSERT OR REPLACE INTO workspace_trackers (workspace_id, binding, updated_at)
         VALUES (?1, ?2, ?3)",
        params![workspace, serde_json::to_string(binding)?, now_ms()],
    )?;
    Ok(())
}

fn bind_project(
    store: &Store,
    workspace: &str,
    project: &str,
    binding: &TrackerBinding,
) -> Result<()> {
    store.conn().execute(
        "INSERT OR REPLACE INTO project_trackers (workspace_id, project_name, binding, updated_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            workspace,
            project,
            serde_json::to_string(binding)?,
            now_ms()
        ],
    )?;
    Ok(())
}

fn unbind(store: &Store, workspace: &str) -> Result<bool> {
    let deleted = store.conn().execute(
        "DELETE FROM workspace_trackers WHERE workspace_id = ?1",
        [workspace],
    )?;
    Ok(deleted > 0)
}

fn unbind_project(store: &Store, workspace: &str, project: &str) -> Result<bool> {
    let deleted = store.conn().execute(
        "DELETE FROM project_trackers WHERE workspace_id = ?1 AND project_name = ?2",
        params![workspace, project],
    )?;
    Ok(deleted > 0)
}

fn call_matches_binding(call: &TrackerCall, binding: &TrackerBinding) -> bool {
    match call {
        TrackerCall::Get { key }
        | TrackerCall::Comment { key, .. }
        | TrackerCall::Label { key, .. }
        | TrackerCall::Link { key, .. } => {
            berth_core::tracker::split_issue_key(key)
                .is_some_and(|(project, _)| !project.is_empty())
                && key_of(binding, key).is_ok()
        }
        TrackerCall::Search {
            project: Some(project),
            ..
        }
        | TrackerCall::Create {
            project: Some(project),
            ..
        } => binding.covers(&binding.tracker.in_project(project)),
        TrackerCall::Create {
            project: None,
            parent: Some(parent),
            ..
        } => {
            berth_core::tracker::split_issue_key(parent)
                .is_some_and(|(project, _)| !project.is_empty())
                && key_of(binding, parent).is_ok()
        }
        _ => false,
    }
}

fn resolve_binding(
    store: &Store,
    workspace: &str,
    agent_project: Option<&str>,
    call: &TrackerCall,
) -> Result<Option<(Option<String>, TrackerBinding)>> {
    if let Some(name) = agent_project {
        if let Some(bound) = project_binding(store, workspace, name)? {
            return Ok(Some((Some(name.to_owned()), bound)));
        }
    }
    let workspace_default = binding(store, workspace)?;
    let by_project = project_bindings(store, workspace)?;
    if let Some(ref bound) = workspace_default {
        if call_matches_binding(call, bound) {
            return Ok(Some((None, bound.clone())));
        }
    }
    for (name, bound) in &by_project {
        if call_matches_binding(call, bound) {
            return Ok(Some((Some(name.clone()), bound.clone())));
        }
    }
    if let Some(bound) = workspace_default {
        return Ok(Some((None, bound)));
    }
    if by_project.len() == 1 {
        let (name, bound) = by_project.into_iter().next().unwrap();
        return Ok(Some((Some(name), bound)));
    }
    Ok(None)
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
        TrackerCall::Bind { .. }
        | TrackerCall::Unbind { .. }
        | TrackerCall::Binding { .. }
        | TrackerCall::Map => {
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
    let agent_project = match agent.as_ref() {
        Some(id) => agent_context(store, id)?.map(|(_, project)| project),
        None => None,
    };
    let workspace = workspace_of(store, agent.as_ref(), workspace.as_deref())?;
    let reply = match call {
        TrackerCall::Bind { binding, project } => {
            if let Some(ref project) = project {
                bind_project(store, &workspace, project, &binding)?;
            } else {
                bind(store, &workspace, &binding)?;
            }
            let problems = match driver(&binding).await {
                Ok(hub) => labels_in(&binding, &hub).await,
                Err(e) => vec![format!("no intake label was checked: {e:#}")],
            };
            match project {
                Some(project) => json!({
                    "workspace": workspace,
                    "project": project,
                    "binding": binding,
                    "problems": problems,
                }),
                None => json!({
                    "workspace": workspace,
                    "binding": binding,
                    "problems": problems,
                }),
            }
        }
        TrackerCall::Unbind { project } => match project {
            Some(project) => json!({
                "workspace": workspace,
                "project": project,
                "removed": unbind_project(store, &workspace, &project)?,
            }),
            None => json!({
                "workspace": workspace,
                "removed": unbind(store, &workspace)?,
            }),
        },
        TrackerCall::Binding { project } => match project {
            Some(project) => json!({
                "workspace": workspace,
                "project": project,
                "binding": binding_for_project(store, &workspace, Some(&project))?,
            }),
            None => json!({
                "workspace": workspace,
                "binding": binding(store, &workspace)?,
                "projects": project_bindings(store, &workspace)?,
            }),
        },
        call => {
            let (bound_project, bound) =
                resolve_binding(store, &workspace, agent_project.as_deref(), &call)?.ok_or_else(
                    || {
                        anyhow!(
                    "Workspace `{workspace}` has no tracker: bind one with `berth tracker bind`"
                )
                    },
                )?;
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
                Err(e) => {
                    return Err(labels_off_when_hidden(
                        store,
                        &workspace,
                        bound_project.as_deref(),
                        bound,
                        e,
                    ))
                }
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
    project: Option<&str>,
    mut binding: TrackerBinding,
    e: anyhow::Error,
) -> anyhow::Error {
    if !format!("{e:#}").contains(jira::LABELS_HIDDEN) {
        return e;
    }
    binding.mirror.labels = false;
    let stored = match project {
        Some(project) => bind_project(store, workspace, project, &binding),
        None => bind(store, workspace, &binding),
    };
    if let Err(stored) = stored {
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
