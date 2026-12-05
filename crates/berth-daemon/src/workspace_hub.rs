use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Context, Result};
use berth_core::{
    crashlog, paths, Entity, EntityId, ProjectId, ServerEvent, Workspace, WorkspaceId,
    DEFAULT_WORKSPACE_ID,
};
use berth_hub::client::HubClient;
use berth_hub::{slug_of, OrgChange, OrgView};
use rusqlite::params;

use crate::embedded_hub::KEY;
use crate::hub_projects::{self, OrgHub};
use crate::registry::Daemon;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

const SLUG_TAIL: usize = 8;

static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) fn sync_soon(store: Arc<Store>) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    runtime.spawn(async move {
        let _turn = ONE_AT_A_TIME.lock().await;
        let hubs: Vec<(String, HubClient)> = RuleHubs::now()
            .reachable()
            .into_iter()
            .map(|(key, hub)| (key.to_owned(), hub.clone()))
            .collect();
        for (key, hub) in hubs {
            let outcome = if key == KEY {
                sync(&store, &hub).await.map(drop)
            } else {
                hub_projects::register(&store, &key, &hub).await.map(drop)
            };
            if let Err(e) = outcome {
                tracing::debug!(hub = %key, error = %e, "could not bring the hub up to date");
            }
        }
    });
}

pub(crate) async fn launched(daemon: &Daemon, hub: &HubClient) {
    let store = &daemon.store;
    let _turn = ONE_AT_A_TIME.lock().await;
    let first = mapped(store).is_ok_and(|mapped| mapped.is_empty());
    match hub.org().await {
        Ok(view) => pull(daemon, &view),
        Err(e) => {
            tracing::warn!(error = %e, "the hub on this machine did not show its Organization");
            return;
        }
    }
    if let Err(e) = sync(store, hub).await {
        tracing::warn!(error = %e, "the Workspaces of this machine did not reach its hub");
        return;
    }
    let copied = mapped(store).map_or(0, |mapped| mapped.len());
    if first && copied > 0 {
        crashlog::append(
            &paths::log_dir().join("migration.log"),
            &format!("copied {copied} Workspaces into the hub on this machine"),
        );
    }
}

pub(crate) async fn applied(daemon: &Daemon, view: &OrgView) {
    let _turn = ONE_AT_A_TIME.lock().await;
    pull(daemon, view);
}

fn pull(daemon: &Daemon, view: &OrgView) {
    match take(&daemon.store, view) {
        Ok(events) => events.into_iter().for_each(|event| daemon.broadcast(event)),
        Err(e) => {
            tracing::warn!(error = %e, "the hub's Workspaces on this machine did not reach the tree")
        }
    }
}

pub(crate) fn take(store: &Store, view: &OrgView) -> Result<Vec<ServerEvent>> {
    let mut events = Vec::new();
    let mut mapping = mapped(store)?;
    let hub_recreated = !mapping.is_empty() && !mapping.values().any(|hub_id| on_hub(view, hub_id));
    if hub_recreated {
        for local in mapping.keys() {
            unmap(store, local)?;
        }
        return Ok(events);
    }
    let locals: HashMap<String, String> = store
        .load_workspaces()?
        .into_iter()
        .map(|w| (w.id.0, w.name))
        .collect();

    let gone: Vec<String> = mapping
        .iter()
        .filter(|(local, hub_id)| locals.contains_key(*local) && !on_hub(view, hub_id))
        .map(|(local, _)| local.clone())
        .collect();
    for local in gone {
        let id = WorkspaceId(local.clone());
        if store.count_workspace_projects(&id)? > 0 {
            continue;
        }
        mapping.remove(&local);
        unmap(store, &local)?;
        if store.count_workspaces()? <= 1 {
            continue;
        }
        if store.active_workspace_id()? == id {
            if let Some(survivor) = store.load_workspaces()?.into_iter().find(|w| w.id != id) {
                store.set_active_workspace(&survivor.id)?;
            }
        }
        store.delete_workspace(&id)?;
        events.push(ServerEvent::EntityRemoved {
            id: EntityId::Workspace(id),
        });
    }

    for there in &view.workspaces {
        if mapping.values().any(|hub_id| *hub_id == there.id) {
            continue;
        }
        let id = match store.workspace_by_name(&there.name)? {
            Some(local) if !mapping.contains_key(local.as_str()) => local,
            Some(_) => {
                tracing::debug!(workspace = %there.id, "a local Workspace has the name of this hub Workspace");
                continue;
            }
            None => {
                let workspace = Workspace {
                    id: WorkspaceId::generate(),
                    name: there.name.clone(),
                };
                store.insert_workspace(&workspace)?;
                let id = workspace.id.clone();
                events.push(ServerEvent::EntityUpserted {
                    entity: Entity::Workspace(workspace),
                });
                id
            }
        };
        map(store, id.as_str(), &there.id)?;
        mapping.insert(id.0, there.id.clone());
    }

    for (local, hub_id) in &mapping {
        let (Some(name), Some(there)) = (
            locals.get(local),
            view.workspaces.iter().find(|w| &w.id == hub_id),
        ) else {
            continue;
        };
        if *name == there.name || store.workspace_by_name(&there.name)?.is_some() {
            continue;
        }
        let id = WorkspaceId(local.clone());
        store.rename_workspace(&id, &there.name)?;
        events.push(ServerEvent::EntityUpserted {
            entity: Entity::Workspace(Workspace {
                id,
                name: there.name.clone(),
            }),
        });
    }

    let existing: HashSet<String> = store
        .load_workspaces()?
        .into_iter()
        .map(|w| w.id.0)
        .collect();
    let local_of: HashMap<&str, &str> = mapping
        .iter()
        .filter(|(local, _)| existing.contains(*local))
        .map(|(local, hub_id)| (hub_id.as_str(), local.as_str()))
        .collect();
    for project in &view.projects {
        let Some(target) = project.workspace.as_deref().and_then(|w| local_of.get(w)) else {
            continue;
        };
        let rows = rows_of(store, &project.id)?;
        let [row] = rows.as_slice() else {
            continue;
        };
        let Some(mut local) = store.get_project(row)? else {
            continue;
        };
        if local.workspace_id.as_str() == *target {
            continue;
        }
        let target = WorkspaceId((*target).to_string());
        if store
            .project_in_workspace(&local.repo_path, &target)?
            .is_some()
        {
            continue;
        }
        store.conn().execute(
            "UPDATE projects SET workspace_id = ?1 WHERE id = ?2",
            params![target.as_str(), local.id.as_str()],
        )?;
        local.workspace_id = target;
        events.push(ServerEvent::EntityUpserted {
            entity: Entity::Project(local),
        });
    }
    Ok(events)
}

fn rows_of(store: &Store, hub_project: &str) -> Result<Vec<ProjectId>> {
    let conn = store.conn();
    let rows = conn
        .prepare("SELECT project_id FROM hub_projects WHERE hub_key = ?1 AND hub_project = ?2")?
        .query_map(params![KEY, hub_project], |r| {
            Ok(ProjectId(r.get::<_, String>(0)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub(crate) async fn sync(store: &Store, hub: &impl OrgHub) -> Result<usize> {
    let view = hub.org().await?;
    forget_gone_projects(store, &view)?;
    let mut view = match hub_projects::register(store, KEY, hub).await? {
        0 => view,
        _ => hub.org().await?,
    };
    let mut changes = 0;
    let workspaces = store.load_workspaces()?;
    let mut mapping = mapped(store)?;

    for workspace in &workspaces {
        let local = workspace.id.as_str();
        if mapping.contains_key(local) {
            continue;
        }
        let adopted = {
            let taken: HashSet<&str> = mapping.values().map(String::as_str).collect();
            view.workspaces
                .iter()
                .filter(|w| w.name == workspace.name && !taken.contains(w.id.as_str()))
                .min_by_key(|w| (w.created_at, w.id.clone()))
                .map(|w| w.id.clone())
        };
        let hub_id = match adopted {
            Some(id) => id,
            None => {
                let slug = free_slug(&view, &workspace.name, local);
                view = hub
                    .change(&OrgChange::SaveWorkspace {
                        id: None,
                        name: workspace.name.clone(),
                        slug: slug.clone(),
                    })
                    .await?;
                changes += 1;
                view.workspaces
                    .iter()
                    .find(|w| w.slug == slug)
                    .map(|w| w.id.clone())
                    .with_context(|| format!("the hub did not save the Workspace `{slug}`"))?
            }
        };
        map(store, local, &hub_id)?;
        mapping.insert(local.to_string(), hub_id);
    }

    for workspace in &workspaces {
        let Some(hub_id) = mapping.get(workspace.id.as_str()) else {
            continue;
        };
        let Some(there) = view.workspaces.iter().find(|w| &w.id == hub_id) else {
            continue;
        };
        if there.name == workspace.name {
            continue;
        }
        let rename = OrgChange::SaveWorkspace {
            id: Some(there.id.clone()),
            name: workspace.name.clone(),
            slug: there.slug.clone(),
        };
        view = hub.change(&rename).await?;
        changes += 1;
    }

    for (hub_project, locals) in local_rows(store)? {
        let homes: Vec<&String> = locals
            .iter()
            .filter_map(|w| mapping.get(w))
            .filter(|hub_id| on_hub(&view, hub_id))
            .collect();
        let Some(oldest) = homes.first() else {
            continue;
        };
        let Some(project) = view.projects.iter().find(|p| p.id == hub_project) else {
            continue;
        };
        if project
            .workspace
            .as_ref()
            .is_some_and(|w| homes.contains(&w))
        {
            continue;
        }
        let assign = OrgChange::AssignProject {
            project: project.id.clone(),
            workspace: Some((*oldest).clone()),
        };
        view = hub.change(&assign).await?;
        changes += 1;
    }

    let locals: HashSet<&str> = workspaces.iter().map(|w| w.id.as_str()).collect();
    for (local, hub_id) in &mapping {
        if locals.contains(local.as_str()) {
            continue;
        }
        if on_hub(&view, hub_id) {
            match hub
                .change(&OrgChange::RemoveWorkspace { id: hub_id.clone() })
                .await
            {
                Ok(next) => {
                    view = next;
                    changes += 1;
                }
                Err(e) => {
                    tracing::debug!(workspace = %hub_id, error = %e, "the hub kept a Workspace deleted here");
                    continue;
                }
            }
        }
        unmap(store, local)?;
    }
    Ok(changes)
}

fn on_hub(view: &OrgView, hub_id: &str) -> bool {
    view.workspaces.iter().any(|w| w.id == hub_id)
}

fn free_slug(view: &OrgView, name: &str, local: &str) -> String {
    let taken = |slug: &str| view.workspaces.iter().any(|w| w.slug == slug);
    let slug = slug_of(name);
    if !slug.is_empty() && !taken(&slug) {
        return slug;
    }
    let tail: String = local
        .to_ascii_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let tail = &tail[tail.len().saturating_sub(SLUG_TAIL)..];
    let base = if slug.is_empty() { "w" } else { slug.as_str() };
    format!("{base}-{tail}")
}

pub(crate) fn mapped(store: &Store) -> Result<HashMap<String, String>> {
    let conn = store.conn();
    let mapping: HashMap<String, String> = conn
        .prepare("SELECT workspace_id, hub_workspace FROM hub_workspaces WHERE hub_key = ?1")?
        .query_map([KEY], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(mapping)
}

fn map(store: &Store, local: &str, hub_id: &str) -> Result<()> {
    store.conn().execute(
        "INSERT OR REPLACE INTO hub_workspaces (workspace_id, hub_key, hub_workspace)
         VALUES (?1, ?2, ?3)",
        params![local, KEY, hub_id],
    )?;
    Ok(())
}

fn unmap(store: &Store, local: &str) -> Result<()> {
    store.conn().execute(
        "DELETE FROM hub_workspaces WHERE workspace_id = ?1 AND hub_key = ?2",
        params![local, KEY],
    )?;
    Ok(())
}

fn forget_gone_projects(store: &Store, view: &OrgView) -> Result<()> {
    let known: HashSet<&str> = view.projects.iter().map(|p| p.id.as_str()).collect();
    let conn = store.conn();
    let rows: Vec<(String, String)> = conn
        .prepare("SELECT project_id, hub_project FROM hub_projects WHERE hub_key = ?1")?
        .query_map([KEY], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (project, hub_project) in rows {
        if !known.contains(hub_project.as_str()) {
            conn.execute(
                "DELETE FROM hub_projects WHERE project_id = ?1 AND hub_key = ?2",
                params![project, KEY],
            )?;
        }
    }
    Ok(())
}

fn local_rows(store: &Store) -> Result<Vec<(String, Vec<String>)>> {
    let conn = store.conn();
    let rows: Vec<(String, String)> = conn
        .prepare(
            "SELECT h.hub_project, COALESCE(p.workspace_id, ?2) FROM projects p
             JOIN hub_projects h ON h.project_id = p.id AND h.hub_key = ?1
             ORDER BY p.created_at, p.id",
        )?
        .query_map(params![KEY, DEFAULT_WORKSPACE_ID], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut grouped: Vec<(String, Vec<String>)> = Vec::new();
    for (hub_project, workspace) in rows {
        match grouped.iter_mut().find(|(p, _)| *p == hub_project) {
            Some((_, locals)) => locals.push(workspace),
            None => grouped.push((hub_project, vec![workspace])),
        }
    }
    Ok(grouped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub_projects::tests::{real_hub_as, repo, Counting};
    use berth_core::{Project, ProjectId, Workspace, WorkspaceId, Worktree, WorktreeId};
    use std::path::Path;
    use std::sync::atomic::Ordering;

    fn workspace(store: &Store, id: &str, name: &str) -> WorkspaceId {
        let id = WorkspaceId(id.into());
        store
            .insert_workspace(&Workspace {
                id: id.clone(),
                name: name.into(),
            })
            .unwrap();
        id
    }

    fn project(store: &Store, id: &str, workspace: &WorkspaceId, repo: &Path) {
        store
            .insert_project(&Project {
                id: ProjectId(id.into()),
                name: id.into(),
                workspace_id: workspace.clone(),
                repo_path: repo.to_path_buf(),
                sort_order: 0,
                pin_order: None,
            })
            .unwrap();
    }

    fn local_state(store: &Store) -> String {
        format!(
            "{:?} {:?}",
            store.load_workspaces().unwrap(),
            store.load_tree().unwrap()
        )
    }

    fn hub_workspace(org: &OrgView, name: &str) -> Option<String> {
        org.workspaces
            .iter()
            .find(|w| w.name == name)
            .map(|w| w.id.clone())
    }

    fn workspace_of(org: &OrgView, remote: &str) -> Option<String> {
        org.projects
            .iter()
            .find(|p| p.remote == remote)
            .and_then(|p| p.workspace.clone())
    }

    #[tokio::test]
    async fn local_workspaces_land_in_the_hub_once_and_local_rows_stay() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let default = WorkspaceId::default();
        let client = workspace(&store, "client", "Client");
        let spare = workspace(&store, "spare", "Spare");
        let shop = repo(
            tmp.path(),
            "shop",
            &[("origin", "git@gitlab.example.com:acme/shop.git")],
        );
        let web = repo(
            tmp.path(),
            "web",
            &[("origin", "https://gitlab.example.com/acme/web")],
        );
        let bare = repo(tmp.path(), "bare", &[]);
        project(&store, "a-shop", &default, &shop);
        project(&store, "b-shop", &client, &shop);
        project(&store, "web", &client, &web);
        project(&store, "bare", &default, &bare);
        store.set_project_pins(&[ProjectId("web".into())]).unwrap();
        let before = local_state(&store);
        let hub = Counting::new(real_hub_as(tmp.path(), "admin").await);

        sync(&store, &hub).await.unwrap();
        let org = hub.hub.org().await.unwrap();
        let mut names: Vec<&str> = org.workspaces.iter().map(|w| w.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["Client", "Spare", "default"]);
        assert_eq!(org.projects.len(), 2, "{org:?}");
        assert_eq!(
            workspace_of(&org, "gitlab.example.com/acme/shop"),
            hub_workspace(&org, "default"),
            "a repo in two Workspaces belongs to the Workspace of its oldest row"
        );
        assert_eq!(
            workspace_of(&org, "gitlab.example.com/acme/web"),
            hub_workspace(&org, "Client")
        );
        let made = hub.changes.load(Ordering::SeqCst);
        assert_eq!(made, 5, "three Workspaces saved and two Projects assigned");

        sync(&store, &hub).await.unwrap();
        assert_eq!(hub.changes.load(Ordering::SeqCst), made);
        assert_eq!(local_state(&store), before);

        let client_on_hub = hub_workspace(&org, "Client");
        store.rename_workspace(&client, "Clients").unwrap();
        store.delete_workspace(&spare).unwrap();
        sync(&store, &hub).await.unwrap();
        let org = hub.hub.org().await.unwrap();
        assert_eq!(hub_workspace(&org, "Clients"), client_on_hub);
        assert_eq!(hub_workspace(&org, "Spare"), None);
        assert!(!mapped(&store).unwrap().contains_key("spare"));
    }

    #[tokio::test]
    async fn an_applied_proposal_regroups_the_tree_and_keeps_pins_and_worktrees() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let default = WorkspaceId::default();
        let shop = repo(
            tmp.path(),
            "shop",
            &[("origin", "git@gitlab.example.com:acme/shop.git")],
        );
        project(&store, "shop", &default, &shop);
        let worktree = Worktree {
            id: WorktreeId("shop-main".into()),
            project_id: ProjectId("shop".into()),
            path: shop.clone(),
            branch: "main".into(),
            is_main: true,
            sort_order: 0,
        };
        store.insert_worktree(&worktree).unwrap();
        store.set_project_pins(&[ProjectId("shop".into())]).unwrap();
        let hub = Counting::new(real_hub_as(tmp.path(), "admin").await);
        sync(&store, &hub).await.unwrap();
        let org = hub.hub.org().await.unwrap();
        let home = org.workspaces[0].clone();
        let on_hub = org.projects[0].id.clone();

        let proposal = hub
            .hub
            .propose_org(&[
                OrgChange::SaveWorkspace {
                    id: Some(home.id.clone()),
                    name: "Home".into(),
                    slug: home.slug.clone(),
                },
                OrgChange::SaveWorkspace {
                    id: None,
                    name: "Shop".into(),
                    slug: "shop".into(),
                },
                OrgChange::AssignProject {
                    project: on_hub,
                    workspace: Some("shop".into()),
                },
            ])
            .await
            .unwrap();
        let applied = hub
            .hub
            .apply_org_proposal(&proposal.id, None)
            .await
            .unwrap();
        let events = take(&store, &applied).unwrap();
        assert_eq!(
            events.len(),
            3,
            "a new Workspace, a rename, a moved Project"
        );

        let workspaces = store.load_workspaces().unwrap();
        assert_eq!(
            workspaces.iter().find(|w| w.id == default).unwrap().name,
            "Home"
        );
        let shop_here = workspaces
            .iter()
            .find(|w| w.name == "Shop")
            .expect("the proposal's Workspace has a local row")
            .id
            .clone();
        let (projects, worktrees, _, _) = store.load_tree().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].workspace_id, shop_here);
        assert_eq!(projects[0].pin_order, Some(0));
        assert_eq!(worktrees.len(), 1);
        assert_eq!(worktrees[0].id, worktree.id);
        assert_eq!(worktrees[0].project_id, projects[0].id);

        let made = hub.changes.load(Ordering::SeqCst);
        sync(&store, &hub).await.unwrap();
        assert_eq!(
            hub.changes.load(Ordering::SeqCst),
            made,
            "the next sync pushes nothing back over the applied proposal"
        );
        assert!(take(&store, &hub.hub.org().await.unwrap())
            .unwrap()
            .is_empty());
    }
}
