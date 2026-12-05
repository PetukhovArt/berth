use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Context, Result};
use berth_core::{crashlog, paths, DEFAULT_WORKSPACE_ID};
use berth_hub::client::HubClient;
use berth_hub::{slug_of, OrgChange, OrgView};
use rusqlite::params;

use crate::embedded_hub::KEY;
use crate::hub_projects::{self, OrgHub};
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

pub(crate) async fn launched(store: &Store, hub: &HubClient) {
    let _turn = ONE_AT_A_TIME.lock().await;
    let first = mapped(store).is_ok_and(|mapped| mapped.is_empty());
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
        if mapping
            .get(local)
            .is_some_and(|hub_id| on_hub(&view, hub_id))
        {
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
        let homes: Vec<&String> = locals.iter().filter_map(|w| mapping.get(w)).collect();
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
    use berth_core::{Project, ProjectId, Workspace, WorkspaceId};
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
}
