//! `berth enter <dir>` from inside an agent session: the session moves into
//! another project's checkout the way `berth worktree` moves it into a
//! sibling worktree — the row at once, the live CLI at its turn end. A repo
//! the agent's workspace does not hold yet is added to it first.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use berth_core::{paths, Agent, AgentId, Backend, EnterOutcome, WorkspaceId, Worktree};

use crate::agent;
use crate::git;
use crate::registry::Daemon;

/// What berth appends to Claude's system prompt so "go to that project" is
/// one `berth enter` call. Claude only, like the worktree guidance.
pub const CLAUDE_ENTER_GUIDANCE: &str = "[berth] When the user asks you to move this session to \
another project or repository (\"go there\", \"switch to that project\", \"continue in <dir>\"), \
run this shell command exactly once:\n\n  berth enter <dir>\n\nwhere <dir> is that repository's \
directory. berth adds the project when it is not in berth yet, associates this session with it, \
and relocates the session there once your current turn ends, with the conversation resumed. So \
when the command succeeds, end your turn at once: tell the user in one line that the session is \
moving, and make no further tool calls or edits. If the command fails, report the error and stay \
where you are.";

impl Daemon {
    pub async fn enter_project(
        self: &Arc<Self>,
        id: &AgentId,
        path: &Path,
    ) -> Result<(Worktree, EnterOutcome)> {
        let agent = self.store.get_agent(id)?.context("agent not found")?;
        if agent.archived {
            bail!("agent is archived");
        }
        let current = self
            .store
            .get_worktree(&agent.worktree_id)?
            .context("worktree not found")?;
        let workspace = self
            .store
            .get_project(&current.project_id)?
            .context("project not found")?
            .workspace_id;
        let checkout = git::repo_toplevel(path)
            .await
            .with_context(|| format!("{} is not a git repository", path.display()))?;
        let checkout = paths::canonical_or_raw(&checkout);
        crate::acp::providers::ensure_agent_git_scope(&agent, &checkout)?;
        let target = match self.checkout_row(&checkout, &workspace)? {
            Some(row) => row,
            None => {
                self.add_project(path, None, false, Some(workspace.clone()))
                    .await?;
                self.checkout_row(&checkout, &workspace)?
                    .with_context(|| format!("berth has no row for {}", checkout.display()))?
            }
        };
        if target.id == current.id {
            return Ok((target, EnterOutcome::AlreadyThere));
        }
        let outcome = self.relocate_agent(id, &target)?;
        if outcome == EnterOutcome::NextLaunch {
            self.carry_claude_transcript(&agent, &target);
        }
        Ok((target, outcome))
    }

    /// The worktree row at `checkout` under a project of `workspace`.
    fn checkout_row(&self, checkout: &Path, workspace: &WorkspaceId) -> Result<Option<Worktree>> {
        let (projects, worktrees, _, _) = self.store.load_tree()?;
        Ok(worktrees.into_iter().find(|w| {
            paths::canonical_or_raw(&w.path) == checkout
                && projects
                    .iter()
                    .any(|p| p.id == w.project_id && &p.workspace_id == workspace)
        }))
    }

    /// Bring a stopped Claude session's transcript to where `claude
    /// --resume` in `target` looks for it. A move between worktrees of one
    /// project finds it already in reach and leaves it alone.
    pub(crate) fn carry_claude_transcript(&self, agent: &Agent, target: &Worktree) {
        if agent.backend != Backend::Chat && !agent::transcripts(agent.kind) {
            return;
        }
        let Some(session_id) = agent.session_id.as_deref() else {
            return;
        };
        let checkouts: Vec<PathBuf> = match self.store.load_tree() {
            Ok((_, worktrees, _, _)) => worktrees
                .into_iter()
                .filter(|w| w.project_id == target.project_id)
                .map(|w| w.path)
                .collect(),
            Err(e) => {
                tracing::warn!(agent = %agent.id, error = %e, "transcript carry skipped");
                return;
            }
        };
        let (checkouts, to) =
            crate::workspace_worktree::transcript_reach(&self.store, target, checkouts);
        let Some(projects) = crate::orphans::projects_dir(agent.acp_provider.as_deref()) else {
            return;
        };
        if let Err(e) = crate::orphans::carry_transcript(&projects, session_id, &checkouts, &to) {
            tracing::warn!(agent = %agent.id, error = %e, "transcript carry failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::HookEnv;
    use crate::store::Store;
    use berth_core::{AgentKind, AgentStatus, Backend, EntityId};

    fn git_init(repo: &Path) {
        std::fs::create_dir_all(repo).unwrap();
        for args in [
            &["init", "-b", "main"][..],
            &["commit", "--allow-empty", "-m", "init"][..],
        ] {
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
            assert!(out.status.success(), "git {args:?} failed");
        }
    }

    #[tokio::test]
    async fn scoped_profile_enter_denial_leaves_project_row_and_transcript_untouched() {
        const PROFILE: &str = "claude-profile-00000000000000000000000001";
        const SESSION: &str = "00000000-0000-4000-8000-000000000001";
        const FIXTURE: &str = "BERTH_TEST_SCOPED_ENTER_FIXTURE";
        let root = match std::env::var_os(FIXTURE) {
            Some(path) => PathBuf::from(path),
            None => {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path();
                let data = root.join("data");
                std::fs::create_dir_all(&data).unwrap();
                std::fs::write(
                    data.join("config.json"),
                    serde_json::json!({"providers":{
                        "claude_profiles": {(PROFILE): "Work"},
                        "claude_profile_git_hosts": {(PROFILE): ["gitlab.example.com/Group/*"]}
                    }})
                    .to_string(),
                )
                .unwrap();
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "enter_project::tests::scoped_profile_enter_denial_leaves_project_row_and_transcript_untouched", "--nocapture"])
                    .env(FIXTURE, root)
                    .env("BERTH_DATA_DIR", &data)
                    .env("BERTH_RUNTIME_DIR", root.join("runtime"))
                    .env("CLAUDE_CONFIG_DIR", root.join("claude"))
                    .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .output().unwrap();
                println!("{}", String::from_utf8_lossy(&output.stdout));
                assert!(
                    output.status.success(),
                    "{}\n{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                return;
            }
        };
        assert_eq!(paths::data_dir(), root.join("data"));
        assert_eq!(
            crate::orphans::claude_projects_dir(),
            Some(root.join("claude/projects"))
        );
        let (here, there) = (
            paths::canonical_or_raw(&root).join("here"),
            paths::canonical_or_raw(&root).join("there"),
        );
        for (dir, url) in [
            (&here, "https://gitlab.example.com/Group/Repo.git"),
            (&there, "https://gitlab.example.com/Group-Other/Repo.git"),
        ] {
            git_init(dir);
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["remote", "add", "origin", url])
                .output()
                .unwrap();
            assert!(output.status.success());
        }
        let daemon = Daemon::new(
            Arc::new(Store::open_in_memory().unwrap()),
            HookEnv {
                port: 0,
                token: String::new(),
            },
        );
        let EntityId::Project(home) = daemon.add_project(&here, None, false, None).await.unwrap()
        else {
            panic!("expected a project id")
        };
        let (_, worktrees, _, _) = daemon.store.load_tree().unwrap();
        let start = worktrees.iter().find(|w| w.project_id == home).unwrap();
        let id = AgentId("scoped-enter".into());
        daemon
            .store
            .insert_acp_agent(&id, &start.id, "scoped enter", PROFILE, false, None)
            .unwrap();
        daemon
            .store
            .set_agent_session_id(&id, Some(SESSION))
            .unwrap();
        assert_eq!(
            daemon.store.agent_acp_provider(&id).unwrap().as_deref(),
            Some(PROFILE)
        );
        let config = crate::config::Config::load();
        assert_eq!(
            config
                .providers
                .claude_profiles
                .get(PROFILE)
                .map(String::as_str),
            Some("Work")
        );
        assert_eq!(
            config.providers.claude_profile_git_hosts[PROFILE],
            ["gitlab.example.com/Group/*"]
        );
        let transcript_root = crate::orphans::projects_dir(Some(PROFILE)).unwrap();
        let old_dir = transcript_root.join(crate::orphans::slug(&here));
        std::fs::create_dir_all(&old_dir).unwrap();
        let old_file = old_dir.join(format!("{SESSION}.jsonl"));
        let new_file = transcript_root
            .join(crate::orphans::slug(&there))
            .join(format!("{SESSION}.jsonl"));
        std::fs::write(&old_file, b"synthetic conversation\n").unwrap();
        let before = serde_json::to_value(daemon.store.get_agent(&id).unwrap()).unwrap();
        let result = daemon.enter_project(&id, &there).await;
        let after = serde_json::to_value(daemon.store.get_agent(&id).unwrap()).unwrap();
        let (projects, _, _, _) = daemon.store.load_tree().unwrap();
        println!(
            "denied={} row_unchanged={} projects={} source_exists={} target_exists={}",
            result.is_err(),
            before == after,
            projects.len(),
            old_file.exists(),
            new_file.exists()
        );
        assert!(result.is_err());
        assert_eq!(before, after);
        assert_eq!(projects.len(), 1);
        assert_eq!(
            std::fs::read(&old_file).unwrap(),
            b"synthetic conversation\n"
        );
        assert!(!new_file.exists());

        let permitted = paths::canonical_or_raw(&root).join("permitted");
        git_init(&permitted);
        assert!(std::process::Command::new("git")
            .arg("-C")
            .arg(&permitted)
            .args([
                "remote",
                "add",
                "origin",
                "https://gitlab.example.com/Group/Future.git"
            ])
            .output()
            .unwrap()
            .status
            .success());
        let (target, outcome) = daemon.enter_project(&id, &permitted).await.unwrap();
        assert_eq!(outcome, EnterOutcome::NextLaunch);
        assert_eq!(
            daemon.store.get_agent(&id).unwrap().unwrap().worktree_id,
            target.id
        );
        let permitted_file = transcript_root
            .join(crate::orphans::slug(&permitted))
            .join(format!("{SESSION}.jsonl"));
        assert_eq!(
            std::fs::read(&permitted_file).unwrap(),
            b"synthetic conversation\n"
        );
        assert!(!old_file.exists());
        assert!(!new_file.exists());
        println!("permitted future repository entered; original transcript preserved at permitted destination");
    }

    #[tokio::test]
    async fn enter_adds_the_repo_to_the_agents_workspace_and_moves_the_row() {
        let tmp = tempfile::tempdir().unwrap();
        let root = paths::canonical_or_raw(tmp.path());
        let (here, there) = (root.join("here"), root.join("there"));
        git_init(&here);
        git_init(&there);
        let daemon = Daemon::new(
            Arc::new(Store::open_in_memory().unwrap()),
            HookEnv {
                port: 0,
                token: String::new(),
            },
        );
        let EntityId::Project(home) = daemon.add_project(&here, None, false, None).await.unwrap()
        else {
            panic!("expected a project id");
        };
        let (_, worktrees, _, _) = daemon.store.load_tree().unwrap();
        let start = worktrees.iter().find(|w| w.project_id == home).unwrap();
        let id = AgentId("a1".into());
        daemon
            .store
            .insert_agent(&Agent {
                creation_source: None,
                id: id.clone(),
                worktree_id: start.id.clone(),
                name: "a1".into(),
                status: AgentStatus::Running,
                archived: false,
                archived_at: 0,
                ended_at: 0,
                unseen: false,
                kind: AgentKind::Claude,
                model: None,
                effort: None,
                session_id: None,
                sort_order: 0,
                status_changed_at: 0,
                alive: false,
                suggested_prompt: None,
                provider_error: None,
                routed_from: None,
                route_suggestion: None,
                resume_failure: None,
                work_item: None,
                stage: None,
                definition: None,
                acp_provider: None,
                backend: Backend::Terminal,
            })
            .unwrap();

        let (target, outcome) = daemon.enter_project(&id, &there).await.unwrap();
        assert_eq!(outcome, EnterOutcome::NextLaunch);
        assert_eq!(paths::canonical_or_raw(&target.path), there);
        let project = daemon
            .store
            .get_project(&target.project_id)
            .unwrap()
            .unwrap();
        assert_ne!(project.id, home, "the other repo became its own project");
        let agent = daemon.store.get_agent(&id).unwrap().unwrap();
        assert_eq!(agent.worktree_id, target.id);

        let (again, outcome) = daemon.enter_project(&id, &there).await.unwrap();
        assert_eq!(again.id, target.id, "no second project for the same repo");
        assert_eq!(outcome, EnterOutcome::AlreadyThere);
    }
}
