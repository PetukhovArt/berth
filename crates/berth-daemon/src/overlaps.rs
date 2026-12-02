use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use berth_core::{
    AgentId, ChannelTouching, Overlap, ProjectId, Worktree, WorktreeId, WorktreeOverlaps,
};
use tokio::task::JoinSet;

use crate::channel_key::{channel_key, names_agent};
use crate::channels::{channel_touched, hub};
use crate::registry::Daemon;
use crate::team_overlaps::touched_modules;

pub struct Member {
    pub agent: AgentId,
    pub name: String,
    pub worktree: WorktreeId,
    pub project: ProjectId,
    pub branch: String,
}

#[derive(Clone)]
pub struct Target {
    pub worktree: WorktreeId,
    pub project: ProjectId,
    pub key: String,
    pub branch_and_note: String,
}

fn shared(mine: &[String], theirs: &[String]) -> Vec<String> {
    let theirs: BTreeSet<&String> = theirs.iter().collect();
    mine.iter()
        .filter(|m| theirs.contains(m))
        .cloned()
        .collect()
}

pub fn find_overlaps(
    targets: &[Target],
    members: &[Member],
    touched: &HashMap<WorktreeId, Vec<String>>,
    team: &[(String, Vec<ChannelTouching>)],
) -> Vec<WorktreeOverlaps> {
    targets
        .iter()
        .map(|target| {
            let mine = touched.get(&target.worktree).cloned().unwrap_or_default();
            let local = members
                .iter()
                .filter(|m| m.project == target.project && m.worktree != target.worktree)
                .filter_map(|m| {
                    let theirs = touched.get(&m.worktree)?;
                    let modules = shared(&mine, theirs);
                    (!modules.is_empty()).then(|| Overlap {
                        agent: m.name.clone(),
                        agent_id: Some(m.agent.clone()),
                        worktree: Some(m.worktree.clone()),
                        branch: Some(m.branch.clone()),
                        member: None,
                        modules,
                    })
                });
            let remote = team
                .iter()
                .filter(|(key, _)| names_agent(key, &target.key, &target.branch_and_note))
                .flat_map(|(_, list)| list)
                .filter_map(|t| {
                    let modules = shared(&mine, &t.modules);
                    (!modules.is_empty()).then(|| Overlap {
                        agent: t.agent.clone(),
                        agent_id: None,
                        worktree: None,
                        branch: None,
                        member: Some(t.name.clone()),
                        modules,
                    })
                });
            let overlaps = local.chain(remote).collect();
            WorktreeOverlaps {
                worktree: target.worktree.clone(),
                touched: mine,
                overlaps,
            }
        })
        .collect()
}

async fn team_touched(targets: &[Target]) -> Result<Vec<(String, Vec<ChannelTouching>)>> {
    let keys: Vec<String> = hub()?
        .channels()
        .await?
        .into_iter()
        .map(|c| c.key)
        .filter(|key| {
            targets
                .iter()
                .any(|t| names_agent(key, &t.key, &t.branch_and_note))
        })
        .collect();
    let mut team = Vec::new();
    for key in keys {
        let touched = channel_touched(&key).await?;
        team.push((key, touched));
    }
    Ok(team)
}

impl Daemon {
    pub async fn overlaps(
        self: &Arc<Self>,
        worktree: Option<&WorktreeId>,
    ) -> Result<Vec<WorktreeOverlaps>> {
        let (projects, worktrees, agents, _) = self.store.load_tree()?;
        let by_id: HashMap<&WorktreeId, &Worktree> = worktrees.iter().map(|w| (&w.id, w)).collect();
        let members: Vec<Member> = agents
            .iter()
            .filter(|a| !(a.archived || a.is_ended()))
            .filter_map(|a| {
                let w = by_id.get(&a.worktree_id)?;
                Some(Member {
                    agent: a.id.clone(),
                    name: a.name.clone(),
                    worktree: w.id.clone(),
                    project: w.project_id.clone(),
                    branch: w.branch.clone(),
                })
            })
            .collect();
        let target_ids: BTreeSet<&WorktreeId> = match worktree {
            Some(id) => {
                by_id.get(id).ok_or_else(|| anyhow!("unknown worktree"))?;
                BTreeSet::from([id])
            }
            None => members.iter().map(|m| &m.worktree).collect(),
        };
        let targets: Vec<Target> = target_ids
            .iter()
            .map(|id| {
                let w = by_id[id];
                let project = projects.iter().find(|p| p.id == w.project_id);
                let note = self.store.task_note(&w.id).unwrap_or_default();
                Target {
                    worktree: w.id.clone(),
                    project: w.project_id.clone(),
                    key: channel_key(project.map_or("", |p| p.name.as_str()), &w.branch, &[]),
                    branch_and_note: format!("{}\n{note}", w.branch),
                }
            })
            .collect();
        let scanned: BTreeSet<&WorktreeId> = target_ids
            .iter()
            .copied()
            .chain(
                members
                    .iter()
                    .filter(|m| targets.iter().any(|t| t.project == m.project))
                    .map(|m| &m.worktree),
            )
            .collect();
        let mut jobs = JoinSet::new();
        for id in scanned {
            let (id, path) = (id.clone(), by_id[id].path.clone());
            jobs.spawn(async move { (id, touched_modules(&path).await) });
        }
        let mut touched = HashMap::new();
        while let Some(done) = jobs.join_next().await {
            let (id, modules) = done?;
            touched.insert(id, modules);
        }
        let changed: Vec<Target> = targets
            .iter()
            .filter(|t| touched.get(&t.worktree).is_some_and(|m| !m.is_empty()))
            .cloned()
            .collect();
        let team = if changed.is_empty() {
            Vec::new()
        } else {
            team_touched(&changed).await.unwrap_or_else(|error| {
                tracing::debug!(error = %error, "overlaps without the hub");
                Vec::new()
            })
        };
        Ok(find_overlaps(&targets, &members, &touched, &team))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn member(agent: &str, worktree: &str, project: &str) -> Member {
        Member {
            agent: AgentId(agent.into()),
            name: format!("{agent}-name"),
            worktree: WorktreeId(worktree.into()),
            project: ProjectId(project.into()),
            branch: format!("{worktree}-branch"),
        }
    }

    fn target(worktree: &str, project: &str, branch: &str) -> Target {
        Target {
            worktree: WorktreeId(worktree.into()),
            project: ProjectId(project.into()),
            key: channel_key(project, branch, &[]),
            branch_and_note: format!("{branch}\n"),
        }
    }

    fn touched(list: &[(&str, &[&str])]) -> HashMap<WorktreeId, Vec<String>> {
        list.iter()
            .map(|(w, m)| {
                (
                    WorktreeId((*w).into()),
                    m.iter().map(|s| s.to_string()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn a_worktree_overlaps_live_agents_of_other_worktrees_in_its_project_on_shared_modules() {
        let members = [
            member("a1", "w1", "p"),
            member("a2", "w2", "p"),
            member("a3", "w3", "p"),
            member("a4", "w4", "other"),
            member("a5", "w1", "p"),
        ];
        let modules = touched(&[
            ("w1", &["docs", "src/a"]),
            ("w2", &["src/a", "src/b"]),
            ("w3", &["src/b"]),
            ("w4", &["src/a"]),
        ]);
        let found = find_overlaps(&[target("w1", "p", "w1-branch")], &members, &modules, &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].touched, ["docs", "src/a"]);
        assert_eq!(
            found[0].overlaps,
            [Overlap {
                agent: "a2-name".into(),
                agent_id: Some(AgentId("a2".into())),
                worktree: Some(WorktreeId("w2".into())),
                branch: Some("w2-branch".into()),
                member: None,
                modules: vec!["src/a".into()],
            }]
        );
    }

    #[test]
    fn a_team_agent_overlaps_only_on_a_channel_that_names_the_worktree() {
        let modules = touched(&[("w1", &["src/a"])]);
        let colleague = |agent: &str| ChannelTouching {
            member: "m1".into(),
            name: "Ann".into(),
            agent: agent.into(),
            modules: vec!["src/a".into(), "src/z".into()],
        };
        let team = [
            ("PROJ-7".to_string(), vec![colleague("fixer")]),
            ("PROJ-70".to_string(), vec![colleague("stranger")]),
            ("p/main".to_string(), vec![colleague("on-main")]),
        ];
        let found = find_overlaps(
            &[target("w1", "p", "feature/proj-7-x")],
            &[],
            &modules,
            &team,
        );
        let names: Vec<(&str, Option<&str>)> = found[0]
            .overlaps
            .iter()
            .map(|o| (o.agent.as_str(), o.member.as_deref()))
            .collect();
        assert_eq!(names, [("fixer", Some("Ann"))]);
        assert_eq!(found[0].overlaps[0].modules, ["src/a"]);
    }

    #[test]
    fn an_untouched_worktree_has_no_overlaps() {
        let members = [member("a1", "w1", "p"), member("a2", "w2", "p")];
        let modules = touched(&[("w2", &["src/a"])]);
        let found = find_overlaps(&[target("w1", "p", "main")], &members, &modules, &[]);
        assert!(found[0].touched.is_empty());
        assert!(found[0].overlaps.is_empty());
    }

    fn git_in(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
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
    }

    #[tokio::test]
    async fn touched_modules_count_changed_and_new_files_but_not_the_hook_file_berth_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        git_in(repo, &["init", "-b", "main"]);
        std::fs::create_dir_all(repo.join("docs")).unwrap();
        std::fs::write(repo.join("docs/a.md"), "a").unwrap();
        git_in(repo, &["add", "."]);
        git_in(repo, &["commit", "-m", "init"]);
        std::fs::write(repo.join("docs/a.md"), "b").unwrap();
        std::fs::create_dir_all(repo.join("src/a")).unwrap();
        std::fs::write(repo.join("src/a/one.txt"), "x").unwrap();
        std::fs::create_dir_all(repo.join(".claude")).unwrap();
        std::fs::write(repo.join(".claude/settings.local.json"), "{}").unwrap();
        assert_eq!(touched_modules(repo).await, ["docs", "src/a"]);
    }
}
