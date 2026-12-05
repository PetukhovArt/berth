use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use berth_core::{env, AgentId, AgentStatus, EntryKind, ServerEvent, WorktreeId};
use berth_hub::client::HubClient;
use tokio::sync::broadcast::error::RecvError;

use crate::registry::{epoch_ms, Daemon};

const FINISHED_SETTLE: Duration = Duration::from_secs(10);
const BEFORE_DEADLINE_MS: i64 = 120_000;
const PUSH_TIMEOUT: Duration = Duration::from_secs(120);
const ENDED_RETRY: Duration = Duration::from_secs(5);
const NO_DEADLINE_MS: i64 = 24 * 60 * 60 * 1000;

pub(crate) struct Mode {
    pub(crate) machine: String,
    deadline_ms: i64,
}

static MODE: LazyLock<Option<Mode>> = LazyLock::new(|| {
    env::non_empty(env::SANDBOX)?;
    Some(Mode {
        machine: env::non_empty(env::MACHINE_ID)?,
        deadline_ms: env::non_empty(env::SANDBOX_DEADLINE)
            .and_then(|at| at.parse().ok())
            .unwrap_or_else(|| epoch_ms() + NO_DEADLINE_MS),
    })
});

pub(crate) fn mode() -> Option<&'static Mode> {
    MODE.as_ref()
}

fn without_userinfo(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c == '/' || c.is_whitespace())
            .unwrap_or(tail.len());
        match tail[..end].rfind('@') {
            Some(user_end) => {
                out.push_str("<redacted>");
                rest = &tail[user_end..];
            }
            None => rest = tail,
        }
    }
    out.push_str(rest);
    out
}

async fn push(dir: &Path, branch: &str) -> String {
    let refspec = format!("HEAD:refs/heads/{branch}");
    let pushed = tokio::time::timeout(
        PUSH_TIMEOUT,
        crate::git::git(dir, &["push", "origin", &refspec]),
    )
    .await;
    let commit = crate::git::git(dir, &["rev-parse", "--short", "HEAD"])
        .await
        .map(|c| c.trim().to_owned())
        .unwrap_or_default();
    match pushed {
        Ok(Ok(_)) => format!("Branch `{branch}` at {commit}: pushed."),
        Ok(Err(e)) => {
            let uncommitted = crate::git::git(dir, &["status", "--porcelain"])
                .await
                .map(|s| s.lines().count())
                .unwrap_or(0);
            format!(
                "Branch `{branch}` at {commit}: not pushed, {uncommitted} uncommitted files are lost with the sandbox. {}",
                without_userinfo(&format!("{e:#}"))
            )
        }
        Err(_) => format!("Branch `{branch}` at {commit}: not pushed, the push ran past 120 s."),
    }
}

impl Daemon {
    pub(crate) fn follow_sandbox_run(
        self: &Arc<Self>,
        hub: HubClient,
        agent: AgentId,
        worktree: WorktreeId,
        work: String,
        channel: Option<String>,
    ) {
        let Some(mode) = mode() else {
            return;
        };
        let daemon = self.clone();
        let deadline = mode.deadline_ms - BEFORE_DEADLINE_MS;
        tokio::spawn(async move {
            let mut events = daemon.events.subscribe();
            let before = daemon
                .store
                .get_agent(&agent)
                .ok()
                .flatten()
                .map(|a| a.status);
            let mut quiet_since = (before == Some(AgentStatus::Finished)).then(Instant::now);
            let outcome = loop {
                if before == Some(AgentStatus::Terminated) {
                    break "failed";
                }
                let left = Duration::from_millis(u64::try_from(deadline - epoch_ms()).unwrap_or(0));
                let wait = match quiet_since {
                    Some(at) => FINISHED_SETTLE.saturating_sub(at.elapsed()).min(left),
                    None => left,
                };
                tokio::select! {
                    _ = daemon.shutdown.cancelled() => return,
                    _ = tokio::time::sleep(wait) => {
                        if epoch_ms() >= deadline {
                            break "time_limit";
                        }
                        if quiet_since.is_some_and(|at| at.elapsed() >= FINISHED_SETTLE) {
                            break "finished";
                        }
                    }
                    event = events.recv() => match event {
                        Ok(ServerEvent::StatusChanged { agent: changed, status, .. }) if changed == agent => {
                            match status {
                                AgentStatus::Finished => quiet_since = Some(Instant::now()),
                                AgentStatus::Terminated => break "failed",
                                _ => quiet_since = None,
                            }
                        }
                        Err(RecvError::Closed) => return,
                        _ => {}
                    },
                }
            };
            daemon
                .end_sandbox_run(&hub, &agent, &worktree, &work, channel, outcome)
                .await;
        });
    }

    async fn end_sandbox_run(
        &self,
        hub: &HubClient,
        agent: &AgentId,
        worktree: &WorktreeId,
        work: &str,
        channel: Option<String>,
        outcome: &str,
    ) {
        let pushed = match self.store.get_worktree(worktree).ok().flatten() {
            Some(w) => push(&w.path, &w.branch).await,
            None => "The Worktree is gone: nothing was pushed.".to_owned(),
        };
        let answer = self
            .store
            .get_agent(agent)
            .ok()
            .flatten()
            .and_then(|row| self.last_answer(&row))
            .map(|last| crate::messenger::answer::summary(&last))
            .unwrap_or_default();
        let text = format!("Sandbox run {outcome}. {pushed}\n\n{answer}");
        if let Err(e) = self
            .post_entry(
                channel,
                EntryKind::Result,
                text,
                vec![],
                Some(agent.clone()),
            )
            .await
        {
            tracing::warn!(agent = %agent.0, error = %e, "posting the sandbox result failed");
        }
        loop {
            match hub.sandbox_ended(work, outcome).await {
                Ok(()) => return,
                Err(e) => {
                    tracing::warn!(work = %work, error = %e, "telling the hub the sandbox run ended failed")
                }
            }
            tokio::select! {
                _ = self.shutdown.cancelled() => return,
                _ = tokio::time::sleep(ENDED_RETRY) => {}
            }
        }
    }
}
