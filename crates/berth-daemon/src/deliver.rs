use std::path::Path;

use anyhow::{anyhow, Result};
use berth_core::rules::Via;
use berth_core::{AgentId, Worktree, WorktreeId};
use serde_json::{json, Value};

use crate::git::git;
use crate::store::Store;

const DELIVERED: &str = "delivered";
const DISCARDED: &str = "discarded";
const CONFLICT: &str = "conflict";
const CHECKS_FAILED: &str = "checks_failed";
const HELD: &str = "held";
const CI_GREEN: &str = "CI green";
const ORIGIN: &str = "origin";
const MAIN: &str = "main";
const TAIL: usize = 2000;

fn tail(text: &str) -> String {
    let start = text.len().saturating_sub(TAIL);
    let start = (start..text.len())
        .find(|i| text.is_char_boundary(*i))
        .unwrap_or(text.len());
    text[start..].trim().to_owned()
}

fn outcome(name: &str, detail: Value) -> Value {
    let mut out = json!({ "outcome": name });
    if let (Value::Object(out), Value::Object(detail)) = (&mut out, detail) {
        out.extend(detail);
    }
    out
}

fn rejected_as_behind(error: &str) -> bool {
    ["non-fast-forward", "fetch first", "[rejected]"]
        .iter()
        .any(|sign| error.contains(sign))
}

fn worktree_row(store: &Store, agent: &str) -> Result<Worktree> {
    let row = store
        .get_agent(&AgentId(agent.to_owned()))?
        .ok_or_else(|| anyhow!("no Agent `{agent}` on this Machine"))?;
    store
        .get_worktree(&WorktreeId(row.worktree_id.0.clone()))?
        .ok_or_else(|| anyhow!("the Agent `{agent}` has no Worktree"))
}

async fn base_of(store: &Store, worktree: &Worktree) -> Result<String> {
    let project = store
        .get_project(&worktree.project_id)?
        .ok_or_else(|| anyhow!("the Worktree `{}` has no Project", worktree.branch))?;
    let local = crate::git::list_branches(&project.repo_path)
        .await
        .unwrap_or_default();
    let configured = crate::config::Config::load().worktree_base;
    Ok(
        crate::worktree_base::base_branch(&project, &configured, &local)
            .unwrap_or_else(|| MAIN.to_owned()),
    )
}

async fn current_branch(dir: &Path) -> Result<String> {
    Ok(git(dir, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await?
        .trim()
        .to_owned())
}

pub(crate) async fn push(dir: &Path, branch: Option<&str>, to: &str) -> Result<Value> {
    let branch = match branch {
        Some(branch) => branch.to_owned(),
        None => current_branch(dir).await?,
    };
    let mut attempts = 0;
    loop {
        attempts += 1;
        git(dir, &["fetch", ORIGIN, to]).await?;
        let upstream = format!("{ORIGIN}/{to}");
        if let Err(e) = git(dir, &["rebase", &upstream]).await {
            let _ = git(dir, &["rebase", "--abort"]).await;
            return Ok(outcome(CONFLICT, json!({ "error": tail(&e.to_string()) })));
        }
        let pushed = git(dir, &["push", ORIGIN, &format!("HEAD:refs/heads/{to}")]).await;
        match pushed {
            Ok(_) => break,
            Err(e) if rejected_as_behind(&e.to_string()) && attempts < 3 => continue,
            Err(e) => {
                return Ok(outcome(
                    CHECKS_FAILED,
                    json!({ "error": tail(&e.to_string()) }),
                ))
            }
        }
    }
    let head = git(dir, &["rev-parse", "HEAD"]).await?.trim().to_owned();
    if branch != to && branch != "HEAD" {
        let _ = git(dir, &["checkout", "--detach"]).await;
        let _ = git(dir, &["branch", "-D", &branch]).await;
        let remote_ref = format!("refs/remotes/{ORIGIN}/{branch}");
        if git(dir, &["rev-parse", "--verify", "--quiet", &remote_ref])
            .await
            .is_ok()
        {
            let _ = git(dir, &["push", "--no-verify", ORIGIN, "--delete", &branch]).await;
        }
    }
    Ok(outcome(
        DELIVERED,
        json!({ "head": head, "to": to, "branch": branch }),
    ))
}

fn github_project(remote: &str) -> Option<String> {
    let rest = remote
        .trim()
        .strip_suffix(".git")
        .unwrap_or(remote.trim())
        .split_once("github.com")?
        .1;
    let project = rest.trim_start_matches([':', '/']);
    (project.split('/').count() == 2).then(|| project.to_owned())
}

pub(crate) async fn merge_request(dir: &Path, branch: Option<&str>, to: &str) -> Result<Value> {
    let branch = match branch {
        Some(branch) => branch.to_owned(),
        None => current_branch(dir).await?,
    };
    let remote = git(dir, &["remote", "get-url", ORIGIN]).await?;
    let project = github_project(&remote)
        .ok_or_else(|| anyhow!("`{}` is not a GitHub repository", remote.trim()))?;
    let hub = crate::tracker::github_dotcom().await?;
    let Some((number, sha)) = hub.open_pull(&project, &branch, to).await? else {
        return Ok(outcome(
            HELD,
            json!({ "failed": [format!("an open pull request of `{branch}` into `{to}`")] }),
        ));
    };
    if let Some(why) = hub.checks_not_green(&project, &sha).await? {
        return Ok(outcome(HELD, json!({ "failed": [CI_GREEN], "why": why })));
    }
    hub.merge_pull(&project, number).await?;
    hub.delete_branch(&project, &branch).await?;
    Ok(outcome(
        DELIVERED,
        json!({ "head": sha, "to": to, "branch": branch, "merge_request": number }),
    ))
}

pub(crate) async fn deliver(
    store: &Store,
    agent: &str,
    to: Option<&str>,
    (via, title, body): (Via, Option<&str>, Option<&str>),
) -> Result<Value> {
    let worktree = worktree_row(store, agent)?;
    let to = match to {
        Some(to) => to.to_owned(),
        None => base_of(store, &worktree).await?,
    };
    let (dir, branch, to) = (worktree.path, None, to.as_str());
    match via {
        Via::Push => push(&dir, branch, to).await,
        Via::MergeRequest => merge_request(&dir, branch, to).await,
        Via::Open => crate::merge_request::open(&dir, branch, to, (title, body)).await,
        Via::HandBack => crate::merge_request::hand_back(&dir, branch, to).await,
        Via::Discard => Ok(outcome(DISCARDED, json!({}))),
    }
}

pub(crate) fn leaves_no_worktree(via: Via, report: &Value) -> bool {
    match via {
        Via::Discard => true,
        Via::Push => report["outcome"] == DELIVERED,
        Via::MergeRequest | Via::Open | Via::HandBack => false,
    }
}

pub(crate) async fn remove_worktree(
    daemon: &std::sync::Arc<crate::registry::Daemon>,
    agent: &str,
    branch: Option<&str>,
) -> Result<()> {
    let id = AgentId(agent.to_owned());
    if !crate::factory_priority::started_by_the_factory(&daemon.store, &id) {
        return Ok(());
    }
    let row = daemon
        .store
        .get_agent(&id)?
        .ok_or_else(|| anyhow!("no Agent `{agent}` on this Machine"))?;
    let worktree_id = WorktreeId(row.worktree_id.0.clone());
    let Some(worktree) = daemon.store.get_worktree(&worktree_id)? else {
        return Ok(());
    };
    if worktree.is_main {
        return Ok(());
    }
    let repo = daemon
        .store
        .get_project(&worktree.project_id)?
        .map(|p| p.repo_path)
        .ok_or_else(|| anyhow!("the Worktree of `{agent}` has no Project"))?;
    let branch = branch.map(str::to_owned).unwrap_or(worktree.branch.clone());
    daemon.delete_worktree(&worktree_id, true).await?;
    let _ = git(&repo, &["branch", "-D", &branch]).await;
    Ok(())
}

#[cfg(test)]
#[path = "deliver_tests.rs"]
mod tests;
