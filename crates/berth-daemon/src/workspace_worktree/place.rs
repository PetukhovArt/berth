use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use berth_core::{Agent, Entity, ProjectId, ServerEvent, Worktree, WorktreeId};

use crate::git;
use crate::not_found;
use crate::registry::Daemon;

pub(crate) async fn create_at(
    daemon: &Arc<Daemon>,
    project_id: &ProjectId,
    branch: &str,
    base: Option<&str>,
    at: Option<&Path>,
    agent: Option<&Agent>,
) -> Result<Worktree> {
    let _ops = daemon.worktree_ops.lock().await;
    let project = daemon
        .store
        .get_project(project_id)?
        .with_context(not_found::project)?;
    if let Some(agent) = agent {
        crate::acp::providers::ensure_agent_git_scope(agent, &project.repo_path)?;
    }
    let branch = &match branch.trim() {
        "" => {
            let taken = git::list_branches(&project.repo_path)
                .await
                .unwrap_or_default();
            berth_core::branch_name::random_name(&taken)
        }
        named => named.to_string(),
    };
    let path = match at {
        Some(at) => {
            git::add_worktree_at(&project.repo_path, at, branch, base).await?;
            at.to_path_buf()
        }
        None => git::add_worktree(&project.repo_path, branch, base).await?,
    };
    if let Some(agent) = agent {
        if let Err(error) = crate::acp::providers::ensure_agent_git_scope(agent, &path) {
            if let Err(cleanup) = git::remove_worktree(&project.repo_path, &path, false).await {
                let message = format!(
                    "{error}: could not remove new worktree {}: {cleanup}",
                    path.display()
                );
                return Err(error.context(message));
            }
            if path.exists() {
                let message = format!(
                    "{error}: new worktree directory retained at {}",
                    path.display()
                );
                return Err(error.context(message));
            }
            return Err(error);
        }
    }
    crate::worktree_seed::seed(&project.repo_path, &path).await;
    crate::shared_setup::sync_checkout(&daemon.store, &project, &path);
    let worktree = Worktree {
        id: WorktreeId::generate(),
        project_id: project_id.clone(),
        path,
        branch: branch.to_string(),
        is_main: false,
        sort_order: 0,
    };
    daemon.store.insert_worktree(&worktree)?;
    daemon.broadcast(ServerEvent::EntityUpserted {
        entity: Entity::Worktree(worktree.clone()),
    });
    daemon.run_project_setup(&worktree);
    Ok(worktree)
}
