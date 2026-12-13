use crate::channels::issue_key_in;
use crate::registry::Daemon;
use crate::store::Store;
use anyhow::{anyhow, Result};
use berth_core::AgentId;
use rusqlite::OptionalExtension;

pub fn channel_key(project: &str, branch: &str, texts: &[&str]) -> String {
    issue_key_in(branch)
        .or_else(|| texts.iter().find_map(|text| issue_key_in(text)))
        .unwrap_or_else(|| format!("{project}/{branch}"))
}

fn is_issue_key(key: &str) -> bool {
    issue_key_in(key).is_some_and(|found| found.eq_ignore_ascii_case(key))
}

pub fn names_agent(key: &str, agent_key: &str, branch_and_note: &str) -> bool {
    if is_issue_key(key) {
        branch_and_note.to_lowercase().contains(&key.to_lowercase())
    } else {
        key.eq_ignore_ascii_case(agent_key)
    }
}

fn role_task(store: &Store, agent: &AgentId) -> Result<Option<String>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT task FROM agent_roles WHERE agent_id = ?1
             UNION ALL SELECT work_item FROM coordinators WHERE agent_id = ?1",
            [agent.as_str()],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten()
        .filter(|task| !task.trim().is_empty()))
}

impl Daemon {
    pub fn agent_channel_key(&self, agent: &AgentId) -> Result<String> {
        let agent = self
            .store
            .get_agent(agent)?
            .ok_or_else(|| anyhow!("unknown agent"))?;
        if let Some(channel) = crate::front_door::foreman_channel(&self.store, &agent.id)? {
            return Ok(channel);
        }
        if let Some(task) = role_task(&self.store, &agent.id)? {
            return Ok(task);
        }
        let worktree = self
            .store
            .get_worktree(&agent.worktree_id)?
            .ok_or_else(|| anyhow!("the agent has no worktree"))?;
        let project = self
            .store
            .get_project(&worktree.project_id)?
            .ok_or_else(|| anyhow!("the agent has no project"))?;
        if !crate::turn_summary::has_branch(&worktree.branch) {
            return Ok(project.name);
        }
        Ok(channel_key(&project.name, &worktree.branch, &[]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_issue_key_in_the_branch_names_the_channel() {
        assert_eq!(
            channel_key("shop", "feature/proj-12-orders", &[]),
            "PROJ-12"
        );
        assert_eq!(channel_key("shop", "fix", &["ABC-3 retry"]), "ABC-3");
    }

    #[test]
    fn a_branch_without_a_key_is_named_by_project_and_branch() {
        assert_eq!(channel_key("shop", "main", &[]), "shop/main");
        assert_eq!(channel_key("api", "main", &["no key"]), "api/main");
        assert_ne!(
            channel_key("shop", "main", &[]),
            channel_key("api", "main", &[])
        );
    }

    #[test]
    fn an_agent_belongs_to_the_channel_its_own_key_names() {
        assert!(names_agent("shop/main", "shop/main", "main\n"));
        assert!(!names_agent("api/main", "shop/main", "main\n"));
        assert!(!names_agent("main", "shop/main", "main\n"));
        assert!(names_agent(
            "PROJ-7",
            "shop/main",
            "main\nfinish proj-7 first"
        ));
        assert!(!names_agent("PROJ-8", "PROJ-7", "feature/PROJ-7"));
    }

    #[test]
    fn a_role_run_with_a_task_posts_in_its_work_item_channel() {
        use crate::registry::tests::{seed_agent, seed_projects, seed_worktree, test_daemon};
        use crate::role_run::{remember, RoleLaunch};
        use berth_hub::RoleRun;

        let daemon = test_daemon();
        seed_projects(&daemon, &["frontend"]);
        seed_worktree(&daemon, "frontend", "planning", "/tmp/frontend-813", false);
        seed_agent(&daemon, "agent-plan", "planning", None);
        seed_agent(&daemon, "agent-hand", "planning", None);
        let launch = |task: Option<&str>| RoleLaunch {
            hub_key: "team".into(),
            work: "mw-1".into(),
            brief: None,
            run: RoleRun {
                role: "jig:planner".into(),
                stage: Some("plan".into()),
                task: task.map(str::to_owned),
                resume: None,
            },
        };
        let plan = AgentId("agent-plan".into());
        remember(
            &daemon.store,
            &plan,
            &launch(Some("TIK/scada2_group/frontend#813")),
        )
        .unwrap();
        let hand = AgentId("agent-hand".into());
        remember(&daemon.store, &hand, &launch(None)).unwrap();

        assert_eq!(
            daemon.agent_channel_key(&plan).unwrap(),
            "TIK/scada2_group/frontend#813"
        );
        assert_eq!(
            daemon.agent_channel_key(&hand).unwrap(),
            "frontend/planning"
        );
    }
}
