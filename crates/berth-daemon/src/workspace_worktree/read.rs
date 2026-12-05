use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, Result};
use berth_core::entities::Project;

use crate::git;
use crate::worktree_base::base_branch;

const FETCH_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadWorktree {
    pub path: PathBuf,
    pub base: String,
    pub head: String,
    pub dirty: bool,
    pub warning: Option<String>,
}

struct StartPoint {
    rev: String,
    shown_as: String,
    warning: Option<String>,
}

pub fn path_of(repo: &Path) -> PathBuf {
    git::worktree_dir(repo, git::READ_WORKTREE)
}

pub(super) fn repo_lock(repo: &Path) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(repo.to_path_buf())
        .or_default()
        .clone()
}

pub async fn ensure(
    project: &Project,
    configured: &BTreeMap<String, String>,
) -> Result<ReadWorktree> {
    let repo = &project.repo_path;
    let lock = repo_lock(repo);
    let _held = lock.lock().await;
    let start = start_point(project, configured).await?;
    let path = path_of(repo);
    let dirty = if path.exists() {
        let dirty = !git::git(&path, &["status", "--porcelain"])
            .await?
            .trim()
            .is_empty();
        if !dirty {
            git::git(&path, &["checkout", "--detach", &start.rev]).await?;
        }
        dirty
    } else {
        git::add_detached(repo, &path, &start.rev).await?;
        false
    };
    let head = git::git(&path, &["rev-parse", "HEAD"])
        .await?
        .trim()
        .to_owned();
    Ok(ReadWorktree {
        path,
        base: start.shown_as,
        head,
        dirty,
        warning: start.warning,
    })
}

async fn start_point(
    project: &Project,
    configured: &BTreeMap<String, String>,
) -> Result<StartPoint> {
    let repo = &project.repo_path;
    let local = git::list_branches(repo).await?;
    let base = base_branch(project, configured, &local).ok_or_else(|| {
        anyhow!(
            "no base branch for {}: set worktree_base for it",
            project.name
        )
    })?;
    if !git::has_remote(repo, "origin").await {
        return Ok(StartPoint {
            rev: base.clone(),
            shown_as: base,
            warning: None,
        });
    }
    let error = match git::fetch_origin_branch(repo, &base, FETCH_LIMIT).await {
        Ok(remote) => {
            return Ok(StartPoint {
                rev: remote,
                shown_as: format!("origin/{base}"),
                warning: None,
            })
        }
        Err(error) => error.to_string(),
    };
    let copy = git::local_copy_of_origin_branch(repo, &base)
        .await
        .ok_or_else(|| anyhow!("fetch {base} from origin failed: {error}"))?;
    Ok(StartPoint {
        warning: Some(format!(
            "read checkout of {} stays at the local {} because fetching {base} from origin failed: {}",
            project.name,
            copy.shown_as,
            error.lines().next().unwrap_or_default().trim()
        )),
        rev: copy.start,
        shown_as: copy.shown_as,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use berth_core::ids::ProjectId;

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

    fn project(repo: &Path) -> Project {
        Project {
            workspace_id: Default::default(),
            id: ProjectId("p".into()),
            name: "sdk".into(),
            repo_path: repo.to_path_buf(),
            sort_order: 0,
            pin_order: None,
        }
    }

    #[tokio::test]
    async fn one_detached_checkout_of_origin_base_beside_an_untouched_main_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let upstream = tmp.path().join("upstream");
        std::fs::create_dir(&upstream).unwrap();
        git_in(&upstream, &["init", "-b", "main"]);
        git_in(&upstream, &["commit", "--allow-empty", "-m", "a"]);
        git_in(
            tmp.path(),
            &["clone", "-q", &upstream.to_string_lossy(), "repo"],
        );
        let repo = tmp.path().join("repo");
        git_in(&repo, &["checkout", "-q", "-b", "topic"]);
        git_in(&repo, &["commit", "--allow-empty", "-m", "local"]);
        let main_head = git_in(&repo, &["rev-parse", "HEAD"]);
        git_in(&upstream, &["commit", "--allow-empty", "-m", "b"]);
        let p = project(&repo);

        let first = ensure(&p, &BTreeMap::new()).await.unwrap();
        let second = ensure(&p, &BTreeMap::new()).await.unwrap();

        assert_eq!(first, second);
        assert_eq!(first.path, path_of(&repo));
        assert!(first.path.ends_with(".berth-read"));
        assert_eq!(first.base, "origin/main");
        assert!(!first.dirty);
        assert_eq!(first.head, git_in(&upstream, &["rev-parse", "HEAD"]));
        assert_eq!(
            git_in(&first.path, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "HEAD"
        );
        let porcelain = git_in(&repo, &["worktree", "list", "--porcelain"]);
        assert_eq!(porcelain.matches("worktree ").count(), 2, "{porcelain}");

        assert_eq!(
            git_in(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "topic"
        );
        assert_eq!(git_in(&repo, &["rev-parse", "HEAD"]), main_head);
        git_in(&repo, &["checkout", "-q", "main"]);

        let listed = git::list_worktrees(&repo).await.unwrap();
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert!(!listed
            .iter()
            .any(|entry| git::is_read_worktree(&entry.path)));
    }

    #[tokio::test]
    async fn a_new_upstream_commit_moves_a_clean_read_checkout_and_leaves_a_dirty_one() {
        let tmp = tempfile::tempdir().unwrap();
        let upstream = tmp.path().join("upstream");
        std::fs::create_dir(&upstream).unwrap();
        git_in(&upstream, &["init", "-b", "main"]);
        git_in(&upstream, &["commit", "--allow-empty", "-m", "a"]);
        git_in(
            tmp.path(),
            &["clone", "-q", &upstream.to_string_lossy(), "repo"],
        );
        let p = project(&tmp.path().join("repo"));
        let first = ensure(&p, &BTreeMap::new()).await.unwrap();

        git_in(&upstream, &["commit", "--allow-empty", "-m", "b"]);
        let moved = ensure(&p, &BTreeMap::new()).await.unwrap();

        assert_ne!(moved.head, first.head);
        assert_eq!(moved.head, git_in(&upstream, &["rev-parse", "HEAD"]));
        assert!(!moved.dirty);

        std::fs::write(moved.path.join("draft.txt"), "x").unwrap();
        git_in(&upstream, &["commit", "--allow-empty", "-m", "c"]);
        let held = ensure(&p, &BTreeMap::new()).await.unwrap();

        assert_eq!(held.head, moved.head);
        assert!(held.dirty);
    }
}
