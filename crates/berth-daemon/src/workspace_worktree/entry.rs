use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use berth_core::paths::canonical_or_raw;
use berth_core::platform;
use berth_core::{AgentId, Project, ProjectId, WorktreeId};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use super::{
    entries, entry_path, free_name, guide, insert_entry, opens, place_read, place_write, read,
    row_of, EntryRow, Mode, Row,
};
use crate::git;
use crate::not_found;
use crate::registry::Daemon;
use crate::store::Store;

const STASH_IDENT: [&str; 4] = ["-c", "user.name=berth", "-c", "user.email=berth@localhost"];

pub struct SetEntry {
    pub agent: Option<AgentId>,
    pub workspace_worktree: Option<String>,
    pub project: String,
    pub write: bool,
}

#[derive(Debug, Serialize)]
pub struct EntrySet {
    pub workspace_worktree: String,
    pub project: ProjectId,
    pub name: String,
    pub mode: Mode,
    pub worktree: Option<WorktreeId>,
    pub path: PathBuf,
    pub note: String,
    pub warnings: Vec<String>,
}

pub struct Refresh {
    pub agent: Option<AgentId>,
    pub workspace_worktree: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Refreshed {
    pub workspace_worktree: String,
    pub projects: Vec<RefreshedProject>,
}

#[derive(Debug, Serialize)]
pub struct RefreshedProject {
    pub project: ProjectId,
    pub name: String,
    pub head: Option<String>,
    pub moved: bool,
    pub dirty: bool,
    pub error: Option<String>,
}

fn changeable_by(store: &Store, agent: Option<&AgentId>, id: Option<&str>) -> Result<Row> {
    let Some(agent) = agent else {
        let Some(id) = id else {
            bail!("name the session or the Workspace Worktree to change");
        };
        return store
            .conn()
            .query_row(
                "SELECT id, workspace_id, branch, dir FROM workspace_worktrees WHERE id = ?1",
                params![id],
                row_of,
            )
            .optional()?
            .with_context(|| format!("no Workspace Worktree {id}"));
    };
    let agent = store.get_agent(agent)?.with_context(not_found::agent)?;
    let row = store
        .conn()
        .query_row(
            "SELECT w.id, w.workspace_id, w.branch, w.dir FROM workspace_worktrees w
             JOIN workspace_worktree_entries e ON e.workspace_worktree = w.id
             WHERE e.worktree_id = ?1",
            params![agent.worktree_id.as_str()],
            row_of,
        )
        .optional()?
        .context("this session works in one project, not in a Workspace Worktree")?;
    if id.is_some_and(|id| id != row.id) {
        bail!("a session may change only the Workspace Worktree it works in");
    }
    Ok(row)
}

fn project_in_workspace_of(store: &Store, row: &Row, named: &str) -> Result<Project> {
    let wanted = named.trim();
    let as_dir = Path::new(wanted)
        .is_absolute()
        .then(|| canonical_or_raw(Path::new(wanted)));
    let (projects, _, _, _) = store.load_tree()?;
    let mut found: Vec<Project> = projects
        .into_iter()
        .filter(|project| project.workspace_id == row.workspace)
        .filter(|project| {
            project.name == wanted
                || project.id.as_str() == wanted
                || Project::folder_name(&project.repo_path) == wanted
                || as_dir
                    .as_ref()
                    .is_some_and(|dir| *dir == canonical_or_raw(&project.repo_path))
        })
        .collect();
    match found.len() {
        0 => bail!("no project `{wanted}` in the workspace of this Workspace Worktree"),
        1 => Ok(found.remove(0)),
        n => bail!("`{wanted}` names {n} projects of this workspace: give its directory"),
    }
}

pub async fn set_entry(
    daemon: &Arc<Daemon>,
    configured: &BTreeMap<String, String>,
    request: SetEntry,
) -> Result<EntrySet> {
    let _open = opens().lock().await;
    let row = changeable_by(
        &daemon.store,
        request.agent.as_ref(),
        request.workspace_worktree.as_deref(),
    )?;
    let project = project_in_workspace_of(&daemon.store, &row, &request.project)?;
    let existing = entries(&daemon.store, &row.id)?;
    let Some(entry) = existing.iter().find(|entry| entry.project == project.id) else {
        let mode = if request.write {
            Mode::Write
        } else {
            Mode::Read
        };
        let added = add(daemon, configured, &row, &existing, &project, mode).await?;
        guide::write(&daemon.store, &row);
        return Ok(added);
    };
    match (entry.mode, request.write) {
        (Mode::Read, true) => {
            let promoted = promote(daemon, configured, &row, entry, &project).await?;
            guide::write(&daemon.store, &row);
            Ok(promoted)
        }
        (Mode::Write, false) => bail!(
            "{} is writable in this session and cannot go back to read: delete its worktree to drop it",
            project.name
        ),
        (mode, _) => Ok(set_of(
            &row,
            entry,
            entry.worktree.clone(),
            format!(
                "{} is already {} in this session",
                project.name,
                mode.as_str()
            ),
            Vec::new(),
        )),
    }
}

async fn add(
    daemon: &Arc<Daemon>,
    configured: &BTreeMap<String, String>,
    row: &Row,
    existing: &[EntryRow],
    project: &Project,
    mode: Mode,
) -> Result<EntrySet> {
    let names: Vec<String> = existing.iter().map(|entry| entry.name.clone()).collect();
    let position = existing
        .iter()
        .map(|entry| entry.position + 1)
        .max()
        .unwrap_or(0);
    let name = free_name(&names, &Project::folder_name(&project.repo_path));
    let at = entry_path(&row.dir, &name);
    let (worktree, warnings) = match mode {
        Mode::Write => place_write(daemon, configured, project, &row.branch, &at).await?,
        Mode::Read => place_read(configured, project, &at).await?,
    };
    let entry = EntryRow {
        project: project.id.clone(),
        name,
        mode,
        worktree,
        position,
    };
    insert_entry(&daemon.store, &row.id, &entry)?;
    let note = match mode {
        Mode::Write => format!(
            "{} is writable in this session at {}, on branch {}",
            project.name,
            at.display(),
            row.branch
        ),
        Mode::Read => format!(
            "{} is in this session to read at {}",
            project.name,
            at.display()
        ),
    };
    Ok(set_of(row, &entry, entry.worktree.clone(), note, warnings))
}

async fn promote(
    daemon: &Arc<Daemon>,
    configured: &BTreeMap<String, String>,
    row: &Row,
    entry: &EntryRow,
    project: &Project,
) -> Result<EntrySet> {
    let at = entry_path(&row.dir, &entry.name);
    let checkout = read::path_of(&project.repo_path);
    let lock = read::repo_lock(&project.repo_path);
    let _held = lock.lock().await;
    let stashed = stash_changes(&checkout).await?;
    if let Err(e) = unlink_read_entry(&at) {
        if stashed {
            let _ = git::git(&checkout, &["stash", "pop"]).await;
        }
        return Err(e);
    }
    let (worktree, mut warnings) = match place_write(daemon, configured, project, &row.branch, &at)
        .await
    {
        Ok(placed) => placed,
        Err(e) => {
            if let Err(link) = platform::link_dir(&checkout, &at) {
                tracing::warn!(entry = %at.display(), error = %link, "putting a read entry back failed");
            }
            if stashed {
                let _ = git::git(&checkout, &["stash", "pop"]).await;
            }
            return Err(e.context(format!("{} stays read", project.name)));
        }
    };
    if stashed {
        if let Err(e) = git::git(&at, &["stash", "pop"]).await {
            warnings.push(format!(
                "the uncommitted changes of {}'s read checkout stay in its git stash: `git stash pop` in {} failed: {e:#}",
                project.name,
                at.display()
            ));
        }
    }
    daemon.store.conn().execute(
        "UPDATE workspace_worktree_entries SET mode = ?1, worktree_id = ?2
         WHERE workspace_worktree = ?3 AND project_id = ?4",
        params![
            Mode::Write.as_str(),
            worktree.as_ref().map(|id| id.as_str()),
            row.id,
            project.id.as_str()
        ],
    )?;
    let note = format!(
        "{} is writable in this session at {}, on branch {}",
        project.name,
        at.display(),
        row.branch
    );
    let promoted = EntryRow {
        project: entry.project.clone(),
        name: entry.name.clone(),
        mode: Mode::Write,
        worktree: worktree.clone(),
        position: entry.position,
    };
    Ok(set_of(row, &promoted, worktree, note, warnings))
}

async fn stash_changes(checkout: &Path) -> Result<bool> {
    let status = git::git(checkout, &["status", "--porcelain"]).await?;
    if status.trim().is_empty() {
        return Ok(false);
    }
    let mut args = STASH_IDENT.to_vec();
    args.extend([
        "stash",
        "push",
        "-u",
        "-m",
        "berth: carried to a write worktree",
    ]);
    git::git(checkout, &args).await?;
    Ok(true)
}

fn unlink_read_entry(at: &Path) -> Result<()> {
    let meta = std::fs::symlink_metadata(at).with_context(|| format!("read {}", at.display()))?;
    if !platform::is_link(&meta) {
        bail!("{} is not a link to a read checkout", at.display());
    }
    platform::unlink_dir(at).with_context(|| format!("remove the link {}", at.display()))
}

fn set_of(
    row: &Row,
    entry: &EntryRow,
    worktree: Option<WorktreeId>,
    note: String,
    warnings: Vec<String>,
) -> EntrySet {
    EntrySet {
        workspace_worktree: row.id.clone(),
        project: entry.project.clone(),
        name: entry.name.clone(),
        mode: entry.mode,
        worktree,
        path: entry_path(&row.dir, &entry.name),
        note,
        warnings,
    }
}

pub async fn refresh(
    store: &Store,
    configured: &BTreeMap<String, String>,
    request: Refresh,
) -> Result<Refreshed> {
    let row = changeable_by(
        store,
        request.agent.as_ref(),
        request.workspace_worktree.as_deref(),
    )?;
    let mut projects = Vec::new();
    for entry in entries(store, &row.id)? {
        if entry.mode != Mode::Read {
            continue;
        }
        let Some(project) = store.get_project(&entry.project)? else {
            continue;
        };
        let before = git::git(&read::path_of(&project.repo_path), &["rev-parse", "HEAD"])
            .await
            .ok()
            .map(|head| head.trim().to_owned());
        let refreshed = match read::ensure(&project, configured).await {
            Ok(checkout) => RefreshedProject {
                moved: before.as_deref() != Some(checkout.head.as_str()),
                head: Some(checkout.head),
                dirty: checkout.dirty,
                error: checkout.warning,
                project: project.id,
                name: project.name,
            },
            Err(e) => RefreshedProject {
                head: before,
                moved: false,
                dirty: false,
                error: Some(format!("{e:#}")),
                project: project.id,
                name: project.name,
            },
        };
        projects.push(refreshed);
    }
    Ok(Refreshed {
        workspace_worktree: row.id,
        projects,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{open, OpenRequest};
    use super::*;

    fn git_in(repo: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    fn repo(store: &Store, root: &Path, name: &str) -> Project {
        let repo_path = root.join(name);
        std::fs::create_dir(&repo_path).unwrap();
        git_in(&repo_path, &["init", "-b", "main"]);
        git_in(&repo_path, &["commit", "--allow-empty", "-m", "a"]);
        let project = Project {
            workspace_id: Default::default(),
            id: ProjectId(format!("p-{name}")),
            name: name.into(),
            repo_path,
            sort_order: 0,
            pin_order: None,
        };
        store.insert_project(&project).unwrap();
        project
    }

    #[tokio::test]
    async fn making_a_read_project_writable_carries_its_changes_into_a_worktree_on_the_session_branch(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let daemon = crate::registry::tests::test_daemon();
        let store = &daemon.store;
        let api = repo(store, tmp.path(), "api");
        let sdk = repo(store, tmp.path(), "sdk");
        let configured = BTreeMap::new();
        let opened = open(
            &daemon,
            &configured,
            OpenRequest {
                branch: "feat-x".into(),
                write: vec![api.id.clone()],
                read: vec![sdk.id.clone()],
            },
        )
        .await
        .unwrap();
        let other = open(
            &daemon,
            &configured,
            OpenRequest {
                branch: "feat-y".into(),
                write: vec![api.id.clone()],
                read: vec![sdk.id.clone()],
            },
        )
        .await
        .unwrap();
        let shared = read::path_of(&sdk.repo_path);
        std::fs::write(shared.join("note.txt"), "draft").unwrap();

        let set = set_entry(
            &daemon,
            &configured,
            SetEntry {
                agent: None,
                workspace_worktree: Some(opened.workspace_worktree.clone()),
                project: "sdk".into(),
                write: true,
            },
        )
        .await
        .unwrap();

        assert!(set.warnings.is_empty(), "{:?}", set.warnings);
        assert_eq!(set.mode, Mode::Write);
        let at = entry_path(&opened.dir, "sdk");
        let meta = std::fs::symlink_metadata(&at).unwrap();
        assert!(meta.is_dir() && !platform::is_link(&meta));
        assert_eq!(
            git_in(&at, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "feat-x"
        );
        let worktree = store
            .get_worktree(set.worktree.as_ref().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(worktree.project_id, sdk.id);
        assert_eq!(
            std::fs::read_to_string(at.join("note.txt")).unwrap(),
            "draft"
        );
        assert_eq!(git_in(&shared, &["status", "--porcelain"]), "");
        let still_linked = entry_path(&other.dir, "sdk");
        assert!(platform::is_link(
            &std::fs::symlink_metadata(&still_linked).unwrap()
        ));
        assert_eq!(canonical_or_raw(&still_linked), canonical_or_raw(&shared));
    }
}
