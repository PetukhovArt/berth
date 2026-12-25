pub mod entry;
mod guide;
pub mod place;
pub mod read;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use anyhow::{bail, Context, Result};
use berth_core::platform;
use berth_core::{Project, ProjectId, WorkspaceId, Worktree, WorktreeId};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use crate::git;
use crate::not_found;
use crate::registry::Daemon;
use crate::store::Store;

pub const MARKER: &str = berth_core::paths::WORKSPACE_WORKTREE_MARKER;
const GENERATED: [&str; 3] = [MARKER, guide::FILES[0], guide::FILES[1]];
const CLAUDE_SETTINGS: &str = ".claude/settings.local.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Write,
    Read,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::Write => "write",
            Mode::Read => "read",
        }
    }

    fn parse(text: &str) -> Self {
        if text == "write" {
            Mode::Write
        } else {
            Mode::Read
        }
    }
}

struct Row {
    id: String,
    workspace: WorkspaceId,
    branch: String,
    dir: PathBuf,
}

struct EntryRow {
    project: ProjectId,
    name: String,
    mode: Mode,
    worktree: Option<WorktreeId>,
    position: i64,
}

pub struct OpenRequest {
    pub branch: String,
    pub write: Vec<ProjectId>,
    pub read: Vec<ProjectId>,
}

#[derive(Debug, Serialize)]
pub struct Opened {
    pub workspace_worktree: String,
    pub worktree: WorktreeId,
    pub dir: PathBuf,
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Listed {
    pub workspace_worktrees: Vec<ListedWorktree>,
    pub read_worktrees: Vec<ListedRead>,
}

#[derive(Debug, Serialize)]
pub struct ListedWorktree {
    pub id: String,
    pub workspace: WorkspaceId,
    pub branch: String,
    pub dir: PathBuf,
    pub entries: Vec<ListedEntry>,
}

#[derive(Debug, Serialize)]
pub struct ListedEntry {
    pub project: ProjectId,
    pub name: String,
    pub mode: Mode,
    pub worktree: Option<WorktreeId>,
    pub path: PathBuf,
    pub base: Option<String>,
    pub head: Option<String>,
    pub dirty: bool,
}

#[derive(Debug, Serialize)]
pub struct ListedRead {
    pub project: ProjectId,
    pub path: PathBuf,
    pub head: Option<String>,
    pub dirty: bool,
}

fn opens() -> &'static tokio::sync::Mutex<()> {
    static OPENS: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    OPENS.get_or_init(Default::default)
}

pub async fn open(
    daemon: &Arc<Daemon>,
    configured: &BTreeMap<String, String>,
    request: OpenRequest,
) -> Result<Opened> {
    let OpenRequest {
        branch,
        write,
        read,
    } = request;
    if write.is_empty() {
        bail!("a Workspace Worktree needs at least one project to write");
    }
    let wanted = write
        .iter()
        .map(|id| (id, Mode::Write))
        .chain(read.iter().map(|id| (id, Mode::Read)));
    let mut projects: Vec<(Project, Mode)> = Vec::new();
    for (id, mode) in wanted {
        if projects.iter().any(|(known, _)| &known.id == id) {
            continue;
        }
        let project = daemon
            .store
            .get_project(id)?
            .with_context(not_found::project)?;
        projects.push((project, mode));
    }
    let primary = projects[0].0.clone();
    if let Some((other, _)) = projects
        .iter()
        .find(|(project, _)| project.workspace_id != primary.workspace_id)
    {
        bail!(
            "{} is not in the workspace of {}: every project of a Workspace Worktree is in one workspace",
            other.name,
            primary.name
        );
    }
    let branch = match branch.trim() {
        "" => {
            let taken = git::list_branches(&primary.repo_path)
                .await
                .unwrap_or_default();
            berth_core::branch_name::random_name(&taken)
        }
        named => named.to_owned(),
    };

    let _open = opens().lock().await;
    let row = match find(&daemon.store, &primary.workspace_id, &branch)? {
        Some(row) => row,
        None => {
            let workspace_name = daemon
                .store
                .get_workspace(&primary.workspace_id)?
                .map(|workspace| workspace.name)
                .unwrap_or_else(|| primary.workspace_id.to_string());
            let row = Row {
                id: ulid::Ulid::generate().to_string(),
                workspace: primary.workspace_id.clone(),
                dir: dir_for(&primary, &workspace_name, &branch),
                branch: branch.clone(),
            };
            insert(&daemon.store, &row)?;
            row
        }
    };
    std::fs::create_dir_all(&row.dir)?;
    std::fs::write(row.dir.join(MARKER), "")?;

    let existing = entries(&daemon.store, &row.id)?;
    let mut names: Vec<String> = existing.iter().map(|entry| entry.name.clone()).collect();
    let mut position = existing
        .iter()
        .map(|entry| entry.position + 1)
        .max()
        .unwrap_or(0);
    let mut warnings = Vec::new();
    for (project, mode) in &projects {
        if let Some(entry) = existing.iter().find(|entry| entry.project == project.id) {
            if entry.mode != *mode {
                warnings.push(format!(
                    "{} stays {} in this Workspace Worktree",
                    project.name,
                    entry.mode.as_str()
                ));
            }
            continue;
        }
        let name = free_name(&names, &Project::folder_name(&project.repo_path));
        let at = entry_path(&row.dir, &name);
        let placed = match mode {
            Mode::Write => place_write(daemon, configured, project, &branch, &at).await,
            Mode::Read => place_read(configured, project, &at).await,
        };
        let worktree = match placed {
            Ok((worktree, mut said)) => {
                warnings.append(&mut said);
                worktree
            }
            Err(e) => {
                warnings.push(format!("{}: {e:#}", project.name));
                continue;
            }
        };
        insert_entry(
            &daemon.store,
            &row.id,
            &EntryRow {
                project: project.id.clone(),
                name: name.clone(),
                mode: *mode,
                worktree,
                position,
            },
        )?;
        names.push(name);
        position += 1;
    }

    let placed = entries(&daemon.store, &row.id)?;
    let Some(worktree) = placed.into_iter().find_map(|entry| entry.worktree) else {
        let placed = entries(&daemon.store, &row.id)?;
        close(&daemon.store, &row, &placed)?;
        bail!(
            "no project of {} could be opened to write: {}",
            row.branch,
            warnings.join("; ")
        );
    };
    guide::write(&daemon.store, &row);
    Ok(Opened {
        workspace_worktree: row.id,
        worktree,
        dir: row.dir,
        warnings,
    })
}

async fn place_write(
    daemon: &Arc<Daemon>,
    configured: &BTreeMap<String, String>,
    project: &Project,
    branch: &str,
    at: &Path,
) -> Result<(Option<WorktreeId>, Vec<String>)> {
    let chosen = crate::worktree_base::choose(None, project, branch, configured).await;
    let worktree = place::create_at(
        daemon,
        &project.id,
        branch,
        chosen.base.as_deref(),
        Some(at),
        None,
    )
    .await?;
    Ok((Some(worktree.id), chosen.warning.into_iter().collect()))
}

async fn place_read(
    configured: &BTreeMap<String, String>,
    project: &Project,
    at: &Path,
) -> Result<(Option<WorktreeId>, Vec<String>)> {
    let checkout = read::ensure(project, configured).await?;
    let mut warnings: Vec<String> = checkout.warning.into_iter().collect();
    if checkout.dirty {
        warnings.push(format!(
            "the read checkout of {} has uncommitted changes, so it stays at {}",
            project.name, checkout.head
        ));
    }
    platform::link_dir(&checkout.path, at)
        .with_context(|| format!("link {} to {}", at.display(), checkout.path.display()))?;
    Ok((None, warnings))
}

pub async fn list(store: &Store, configured: &BTreeMap<String, String>) -> Result<Listed> {
    {
        let _open = opens().lock().await;
        sweep(store);
    }
    let mut workspace_worktrees = Vec::new();
    for row in all(store)? {
        let mut listed = Vec::new();
        for entry in entries(store, &row.id)? {
            let Some(project) = store.get_project(&entry.project)? else {
                continue;
            };
            let (path, base) = match &entry.worktree {
                Some(id) => match store.get_worktree(id)? {
                    Some(worktree) => (worktree.path, None),
                    None => continue,
                },
                None => (
                    read::path_of(&project.repo_path),
                    read_base(&project, configured).await,
                ),
            };
            let (head, dirty) = state_of(&path).await;
            listed.push(ListedEntry {
                project: entry.project,
                name: entry.name,
                mode: entry.mode,
                worktree: entry.worktree,
                path,
                base,
                head,
                dirty,
            });
        }
        workspace_worktrees.push(ListedWorktree {
            id: row.id,
            workspace: row.workspace,
            branch: row.branch,
            dir: row.dir,
            entries: listed,
        });
    }
    let (projects, _, _, _) = store.load_tree()?;
    let mut read_worktrees: Vec<ListedRead> = Vec::new();
    for project in projects {
        let path = read::path_of(&project.repo_path);
        if !path.exists() || read_worktrees.iter().any(|known| known.path == path) {
            continue;
        }
        let (head, dirty) = state_of(&path).await;
        read_worktrees.push(ListedRead {
            project: project.id,
            path,
            head,
            dirty,
        });
    }
    Ok(Listed {
        workspace_worktrees,
        read_worktrees,
    })
}

async fn read_base(project: &Project, configured: &BTreeMap<String, String>) -> Option<String> {
    let local = git::list_branches(&project.repo_path)
        .await
        .unwrap_or_default();
    crate::worktree_base::base_branch(project, configured, &local)
}

async fn state_of(path: &Path) -> (Option<String>, bool) {
    let head = git::git(path, &["rev-parse", "HEAD"])
        .await
        .ok()
        .map(|head| head.trim().to_owned());
    let dirty = git::git(path, &["status", "--porcelain"])
        .await
        .map(|status| !status.trim().is_empty())
        .unwrap_or(false);
    (head, dirty)
}

pub fn launch_dir(store: &Store, worktree: &Worktree) -> PathBuf {
    match primary_of(store, &worktree.id) {
        Ok(Some(dir)) if dir.is_dir() => dir,
        Ok(_) => worktree.path.clone(),
        Err(e) => {
            tracing::warn!(worktree = %worktree.id, error = %format!("{e:#}"), "Workspace Worktree lookup failed");
            worktree.path.clone()
        }
    }
}

pub fn transcript_reach(
    store: &Store,
    worktree: &Worktree,
    checkouts: Vec<PathBuf>,
) -> (Vec<PathBuf>, PathBuf) {
    let dir = launch_dir(store, worktree);
    if dir == worktree.path {
        (checkouts, dir)
    } else {
        (vec![dir.clone()], dir)
    }
}

fn primary_of(store: &Store, worktree: &WorktreeId) -> Result<Option<PathBuf>> {
    let dir = store
        .conn()
        .query_row(
            "SELECT w.dir FROM workspace_worktree_entries e
             JOIN workspace_worktrees w ON w.id = e.workspace_worktree
             WHERE e.worktree_id = ?1 AND e.mode = 'write'
               AND e.position = (SELECT MIN(p.position) FROM workspace_worktree_entries p
                                 WHERE p.workspace_worktree = e.workspace_worktree
                                   AND p.mode = 'write')",
            params![worktree.as_str()],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    Ok(dir.map(PathBuf::from))
}

pub fn sweep(store: &Store) {
    if let Err(e) = sweep_closed(store) {
        tracing::warn!(error = %e, "sweeping Workspace Worktrees failed");
    }
}

fn sweep_closed(store: &Store) -> Result<()> {
    for row in all(store)? {
        let entries = entries(store, &row.id)?;
        if entries.iter().any(|entry| entry.mode == Mode::Write) {
            continue;
        }
        close(store, &row, &entries)?;
    }
    Ok(())
}

fn close(store: &Store, row: &Row, entries: &[EntryRow]) -> Result<()> {
    for entry in entries {
        let at = entry_path(&row.dir, &entry.name);
        let linked = std::fs::symlink_metadata(&at).is_ok_and(|meta| platform::is_link(&meta));
        if !linked {
            continue;
        }
        if let Err(e) = platform::unlink_dir(&at) {
            tracing::warn!(entry = %at.display(), error = %e, "removing a read entry failed");
        }
    }
    for name in GENERATED.into_iter().chain([CLAUDE_SETTINGS]) {
        let _ = std::fs::remove_file(row.dir.join(name));
    }
    let _ = std::fs::remove_dir(row.dir.join(".claude"));
    if let Err(e) = std::fs::remove_dir(&row.dir) {
        tracing::debug!(dir = %row.dir.display(), error = %e, "Workspace Worktree folder kept");
    }
    store.conn().execute(
        "DELETE FROM workspace_worktrees WHERE id = ?1",
        params![row.id],
    )?;
    Ok(())
}

fn dir_for(primary: &Project, workspace_name: &str, branch: &str) -> PathBuf {
    let beside = primary
        .repo_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let slug: String = workspace_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();
    git::worktree_dir(&beside.join(format!("{slug}-workspace")), branch)
}

fn entry_path(dir: &Path, name: &str) -> PathBuf {
    PathBuf::from(format!("{}/{name}", dir.to_string_lossy()))
}

fn free_name(taken: &[String], wanted: &str) -> String {
    if !taken.iter().any(|name| name == wanted) {
        return wanted.to_owned();
    }
    (2..)
        .map(|n| format!("{wanted}-{n}"))
        .find(|name| !taken.contains(name))
        .unwrap_or_else(|| wanted.to_owned())
}

fn row_of(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row {
        id: r.get(0)?,
        workspace: WorkspaceId(r.get(1)?),
        branch: r.get(2)?,
        dir: PathBuf::from(r.get::<_, String>(3)?),
    })
}

fn find(store: &Store, workspace: &WorkspaceId, branch: &str) -> Result<Option<Row>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT id, workspace_id, branch, dir FROM workspace_worktrees
             WHERE workspace_id = ?1 AND branch = ?2",
            params![workspace.as_str(), branch],
            row_of,
        )
        .optional()?)
}

fn all(store: &Store) -> Result<Vec<Row>> {
    let conn = store.conn();
    let mut st = conn.prepare(
        "SELECT id, workspace_id, branch, dir FROM workspace_worktrees ORDER BY created_at",
    )?;
    let rows = st.query_map([], row_of)?.collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

fn insert(store: &Store, row: &Row) -> Result<()> {
    let created_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    store.conn().execute(
        "INSERT INTO workspace_worktrees (id, workspace_id, branch, dir, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            row.id,
            row.workspace.as_str(),
            row.branch,
            row.dir.to_string_lossy(),
            created_at
        ],
    )?;
    Ok(())
}

fn entries(store: &Store, workspace_worktree: &str) -> Result<Vec<EntryRow>> {
    let conn = store.conn();
    let mut st = conn.prepare(
        "SELECT project_id, name, mode, worktree_id, position FROM workspace_worktree_entries
         WHERE workspace_worktree = ?1 ORDER BY position",
    )?;
    let rows = st
        .query_map(params![workspace_worktree], |r| {
            Ok(EntryRow {
                project: ProjectId(r.get(0)?),
                name: r.get(1)?,
                mode: Mode::parse(&r.get::<_, String>(2)?),
                worktree: r.get::<_, Option<String>>(3)?.map(WorktreeId),
                position: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

fn insert_entry(store: &Store, workspace_worktree: &str, entry: &EntryRow) -> Result<()> {
    store.conn().execute(
        "INSERT INTO workspace_worktree_entries
         (workspace_worktree, project_id, name, mode, worktree_id, position)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            workspace_worktree,
            entry.project.as_str(),
            entry.name,
            entry.mode.as_str(),
            entry.worktree.as_ref().map(|id| id.as_str()),
            entry.position
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use berth_core::paths::canonical_or_raw;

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

    fn same_dir(a: &Path, b: &Path) -> bool {
        canonical_or_raw(a) == canonical_or_raw(b)
    }

    #[tokio::test]
    async fn two_write_and_two_read_projects_share_one_folder_and_one_read_checkout_each() {
        let tmp = tempfile::tempdir().unwrap();
        let daemon = crate::registry::tests::test_daemon();
        let store = &daemon.store;
        let api = repo(store, tmp.path(), "api");
        let web = repo(store, tmp.path(), "web");
        let sdk = repo(store, tmp.path(), "sdk");
        let types = repo(store, tmp.path(), "types");
        let configured = BTreeMap::new();

        let opened = open(
            &daemon,
            &configured,
            OpenRequest {
                branch: "feat-x".into(),
                write: vec![api.id.clone(), web.id.clone()],
                read: vec![sdk.id.clone(), types.id.clone()],
            },
        )
        .await
        .unwrap();

        assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
        assert!(opened.dir.join(MARKER).exists());
        let primary = store.get_worktree(&opened.worktree).unwrap().unwrap();
        assert_eq!(primary.project_id, api.id);
        for project in [&api, &web] {
            let at = entry_path(&opened.dir, &Project::folder_name(&project.repo_path));
            let meta = std::fs::symlink_metadata(&at).unwrap();
            assert!(meta.is_dir() && !platform::is_link(&meta));
            assert_eq!(
                git_in(&at, &["rev-parse", "--abbrev-ref", "HEAD"]),
                "feat-x"
            );
            let (_, worktrees, _, _) = store.load_tree().unwrap();
            assert!(worktrees
                .iter()
                .any(|w| w.project_id == project.id && same_dir(&w.path, &at)));
        }
        for project in [&sdk, &types] {
            let at = entry_path(&opened.dir, &Project::folder_name(&project.repo_path));
            assert!(platform::is_link(&std::fs::symlink_metadata(&at).unwrap()));
            assert!(same_dir(&at, &read::path_of(&project.repo_path)));
            assert!(!same_dir(&at, &project.repo_path));
        }

        let again = open(
            &daemon,
            &configured,
            OpenRequest {
                branch: "feat-y".into(),
                write: vec![api.id.clone()],
                read: vec![sdk.id.clone(), types.id.clone()],
            },
        )
        .await
        .unwrap();

        assert_ne!(again.dir, opened.dir);
        for project in [&sdk, &types] {
            let name = Project::folder_name(&project.repo_path);
            assert!(same_dir(
                &entry_path(&again.dir, &name),
                &entry_path(&opened.dir, &name)
            ));
        }
        let listed = list(store, &configured).await.unwrap();
        assert_eq!(listed.workspace_worktrees.len(), 2);
        let first = listed
            .workspace_worktrees
            .iter()
            .find(|listed| listed.branch == "feat-x")
            .unwrap();
        assert_eq!(first.entries.len(), 4);
        assert_eq!(listed.read_worktrees.len(), 2);
    }
}
