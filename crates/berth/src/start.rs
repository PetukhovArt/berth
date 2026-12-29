use crate::client::{await_created, connect_or_spawn, local_dir, Connection};
use crate::sessions::{finish, session_json, snapshot, Snapshot};
use anyhow::{bail, Context, Result};
use berth_core::codec::{read_frame, write_frame};
use berth_core::host_text::plain;
use berth_core::paths::{canonical_or_raw, contains};
use berth_core::{
    Agent, AgentKind, Backend, Branch, ClientRequest, EntityId, Project, ProjectId, ServerEvent,
    Workspace, Worktree, WorktreeId,
};
use serde_json::{json, Value};
use std::path::Path;

const BRANCHES_REQ: u64 = 1;
const WORKTREE_REQ: u64 = 2;
const AGENT_REQ: u64 = 3;

pub(crate) fn parse_agent_kind(s: &str) -> Result<AgentKind, String> {
    AgentKind::parse(s)
        .filter(|kind| AgentKind::NATIVE.contains(kind))
        .ok_or_else(|| {
            format!(
                "unknown harness `{s}` — expected one of {}",
                AgentKind::NATIVE
                    .iter()
                    .map(|k| k.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartRequest {
    pub creation_source: berth_core::SessionCreationSource,
    pub project: String,
    pub prompt: String,
    pub worktree: Option<String>,
    pub base: Option<String>,
    pub kind: Option<AgentKind>,
    pub profile: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub backend: Option<Backend>,
    pub name: Option<String>,
    pub definition: Option<String>,
    pub access: Option<String>,
    pub write: Vec<String>,
    pub read: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub project: ProjectId,
    pub worktree: Option<WorktreeId>,
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let (a, b) = (canonical_or_raw(a), canonical_or_raw(b));
    contains(&a, &b) && contains(&b, &a)
}

pub(crate) fn resolve_project(
    query: &str,
    dir: Option<&Path>,
    workspaces: &[Workspace],
    projects: &[Project],
    worktrees: &[Worktree],
) -> Result<Target> {
    if let Some(dir) = dir {
        if let Some(w) = worktrees.iter().find(|w| same_dir(&w.path, dir)) {
            return Ok(Target {
                project: w.project_id.clone(),
                worktree: Some(w.id.clone()),
            });
        }
        if let Some(p) = projects.iter().find(|p| same_dir(&p.repo_path, dir)) {
            return Ok(Target {
                project: p.id.clone(),
                worktree: None,
            });
        }
    }
    let named: Vec<&Project> = projects
        .iter()
        .filter(|p| p.name.eq_ignore_ascii_case(query.trim()))
        .collect();
    match named.as_slice() {
        [one] => Ok(Target {
            project: one.id.clone(),
            worktree: None,
        }),
        [] => {
            let mut names: Vec<&str> = projects.iter().map(|p| p.name.as_str()).collect();
            names.sort_unstable();
            names.dedup();
            bail!(
                "no project `{query}`; the projects are: {} (add a repo with `berth add <dir>`)",
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            )
        }
        many => {
            let places: Vec<String> = many
                .iter()
                .map(|p| {
                    let workspace = workspaces
                        .iter()
                        .find(|w| w.id == p.workspace_id)
                        .map_or("?", |w| w.name.as_str());
                    format!("{} in workspace {workspace}", p.repo_path.display())
                })
                .collect();
            bail!(
                "project `{query}` is ambiguous: {}; name it by its directory",
                places.join(", ")
            )
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    UseCheckout(WorktreeId),
    CreateWorktree,
}

pub(crate) fn plan(branches: &[Branch], branch: &str) -> Plan {
    match branches
        .iter()
        .find(|b| b.name == branch)
        .and_then(|b| b.worktree.clone())
    {
        Some(worktree) => Plan::UseCheckout(worktree),
        None => Plan::CreateWorktree,
    }
}

pub(crate) fn default_name(agents: &[Agent], worktree: &WorktreeId) -> String {
    let taken: Vec<String> = agents
        .iter()
        .filter(|a| &a.worktree_id == worktree)
        .map(|a| a.name.clone())
        .collect();
    berth_daemon::sibling::sibling_name(&taken)
}

fn calling_session_kind_or_default(agents: &[Agent]) -> AgentKind {
    let caller = berth_core::env::non_empty(berth_core::env::AGENT_ID)
        .or_else(|| berth_core::env::non_empty(berth_core::legacy::AGENT_ID));
    caller
        .and_then(|id| agents.iter().find(|a| a.id.as_str() == id))
        .map(|a| a.kind)
        .unwrap_or_default()
}

async fn list_branches(conn: &mut Connection, project: &ProjectId) -> Result<Vec<Branch>> {
    write_frame(
        &mut conn.stream,
        &ClientRequest::ListBranches {
            req_id: BRANCHES_REQ,
            project: project.clone(),
        },
    )
    .await?;
    loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::Branches { req_id, branches }) if req_id == BRANCHES_REQ => {
                return Ok(branches)
            }
            Some(ServerEvent::Error {
                req_id: Some(r),
                message,
            }) if r == BRANCHES_REQ => bail!("{}", plain(&message)),
            Some(_) => continue,
            None => bail!("daemon closed the connection before replying"),
        }
    }
}

struct Place {
    worktree: WorktreeId,
    created_branch: Option<String>,
    warning: Option<String>,
}

async fn place(
    conn: &mut Connection,
    req: &StartRequest,
    project: &Project,
    target: &Target,
    s: &Snapshot,
) -> Result<Place> {
    if !req.write.is_empty() || !req.read.is_empty() {
        return open_workspace_worktree(conn, req, project, s).await;
    }
    let Some(name) = &req.worktree else {
        if req.base.is_some() {
            bail!("`base` needs `worktree`: it is the start point of the new worktree's branch");
        }
        let worktree = match &target.worktree {
            Some(w) => w.clone(),
            None => s
                .worktrees
                .iter()
                .find(|w| w.project_id == project.id && w.is_main)
                .map(|w| w.id.clone())
                .with_context(|| format!("project `{}` has no root worktree", project.name))?,
        };
        return Ok(Place {
            worktree,
            created_branch: None,
            warning: None,
        });
    };
    let branch = berth_core::branch_name::slugify(name);
    if branch.is_empty() {
        bail!("`worktree` needs a branch name");
    }
    let branches = list_branches(conn, &project.id).await?;
    if let Plan::UseCheckout(worktree) = plan(&branches, &branch) {
        let warning = req
            .base
            .as_ref()
            .map(|_| format!("the branch {branch} already has a worktree, so `base` was not used"));
        return Ok(Place {
            worktree,
            created_branch: None,
            warning,
        });
    }
    let configured = berth_daemon::config::Config::load().worktree_base;
    let chosen =
        berth_daemon::worktree_base::choose(req.base.as_deref(), project, &branch, &configured)
            .await;
    write_frame(
        &mut conn.stream,
        &ClientRequest::CreateWorktree {
            req_id: WORKTREE_REQ,
            project: project.id.clone(),
            branch: branch.clone(),
            base: chosen.base,
        },
    )
    .await?;
    let Some(EntityId::Worktree(worktree)) = await_created(conn, WORKTREE_REQ).await? else {
        bail!("the daemon created no worktree for {branch}");
    };
    Ok(Place {
        worktree,
        created_branch: Some(branch),
        warning: chosen.warning.map(|w| format!("the worktree was {w}")),
    })
}

async fn open_workspace_worktree(
    conn: &mut Connection,
    req: &StartRequest,
    project: &Project,
    s: &Snapshot,
) -> Result<Place> {
    if req.base.is_some() {
        bail!("`base` does not go with `write` or `read`: each project's worktree starts from that project's base branch");
    }
    let branch = req
        .worktree
        .as_deref()
        .map(berth_core::branch_name::slugify)
        .unwrap_or_default();
    let ids = |names: &[String]| -> Result<Vec<ProjectId>> {
        names
            .iter()
            .map(|name| {
                let dir = local_dir(name).ok();
                resolve_project(
                    name,
                    dir.as_deref(),
                    &s.workspaces,
                    &s.projects,
                    &s.worktrees,
                )
                .map(|target| target.project)
            })
            .collect()
    };
    let mut write = vec![project.id.clone()];
    write.extend(ids(&req.write)?);
    let read = ids(&req.read)?;
    write_frame(
        &mut conn.stream,
        &ClientRequest::OpenWorkspaceWorktree {
            req_id: WORKTREE_REQ,
            branch,
            write,
            read,
        },
    )
    .await?;
    let opened: Value = loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::Hub { req_id, json }) if req_id == WORKTREE_REQ => {
                break serde_json::from_str(&json)?
            }
            Some(ServerEvent::Error {
                req_id: Some(r),
                message,
            }) if r == WORKTREE_REQ => bail!("{}", plain(&message)),
            Some(_) => continue,
            None => bail!("daemon closed the connection before replying"),
        }
    };
    let worktree = opened["worktree"]
        .as_str()
        .map(|id| WorktreeId(id.to_owned()))
        .context("the daemon opened no Workspace Worktree")?;
    let warnings: Vec<&str> = opened["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    Ok(Place {
        worktree,
        created_branch: opened["dir"].as_str().map(str::to_owned),
        warning: (!warnings.is_empty()).then(|| warnings.join("; ")),
    })
}

fn validate_start(req: &StartRequest) -> Result<&str> {
    let prompt = req.prompt.trim();
    if prompt.is_empty() {
        bail!("the prompt is empty: the new session needs a task to start on");
    }
    if let Some(profile) = &req.profile {
        if profile.trim().is_empty() {
            bail!("a profile ID or name is required");
        }
        if req.backend == Some(Backend::Terminal) || req.definition.is_some() {
            bail!("a profile requires a chat without a Definition");
        }
        if req
            .access
            .as_deref()
            .is_some_and(|access| access != "personal")
        {
            bail!("an explicit profile requires personal access");
        }
    }
    let overrides =
        req.kind.is_some() || req.model.is_some() || req.effort.is_some() || req.backend.is_some();
    if req.definition.is_some() && overrides {
        bail!("a Definition sets the harness, model and effort: leave out kind, model, effort, chat and terminal");
    }
    if req.definition.is_some() && req.access.is_some() {
        bail!("a session started from a Definition takes the Workspace's default account: leave out access");
    }
    Ok(prompt)
}

pub(crate) async fn start(req: &StartRequest) -> Result<Value> {
    let prompt = validate_start(req)?;
    let mut conn = connect_or_spawn().await?;
    let provider = match &req.profile {
        Some(profile) => Some(crate::routing::launch_profile(&mut conn, profile, req.kind).await?),
        None => None,
    };
    let s = snapshot(&mut conn).await?;
    let dir = local_dir(&req.project).ok();
    let target = resolve_project(
        &req.project,
        dir.as_deref(),
        &s.workspaces,
        &s.projects,
        &s.worktrees,
    )?;
    let project = s
        .projects
        .iter()
        .find(|p| p.id == target.project)
        .context("project not found")?
        .clone();
    let place = place(&mut conn, req, &project, &target, &s).await?;
    let kind = req
        .kind
        .unwrap_or_else(|| calling_session_kind_or_default(&s.agents));
    let (name, auto_title) = match req.name.as_deref().map(str::trim) {
        Some(name) if !name.is_empty() => (name.to_string(), false),
        _ => (default_name(&s.agents, &place.worktree), true),
    };
    let starting_prompt = Some(prompt.to_string());
    let request = if let Some(definition) = &req.definition {
        ClientRequest::CreateAgentFromDefinition {
            creation_source: req.creation_source,
            req_id: AGENT_REQ,
            worktree: place.worktree.clone(),
            name,
            definition: definition.clone(),
            prompt: starting_prompt,
            auto_title,
        }
    } else if provider.is_some() || req.backend == Some(Backend::Chat) {
        ClientRequest::CreateAcpAgent {
            creation_source: req.creation_source,
            req_id: AGENT_REQ,
            worktree: place.worktree.clone(),
            name,
            provider: provider.unwrap_or_else(|| kind.as_str().to_string()),
            auto_title,
            model: req.model.clone(),
            effort: req.effort.clone(),
            starting_prompt,
            access: req
                .profile
                .as_ref()
                .map(|_| "personal".to_owned())
                .or_else(|| req.access.clone()),
        }
    } else {
        ClientRequest::CreateAgent {
            creation_source: req.creation_source,
            req_id: AGENT_REQ,
            worktree: place.worktree.clone(),
            name,
            kind,
            model: req.model.clone(),
            effort: req.effort.clone(),
            auto_title,
            starting_prompt,
            access: req.access.clone(),
            backend: req.backend,
        }
    };
    berth_core::codec::write_request(&mut conn.stream, &request).await?;
    let created = match (
        await_created(&mut conn, AGENT_REQ).await,
        &place.created_branch,
    ) {
        (Err(err), Some(branch)) => {
            return Err(err.context(format!(
                "the session did not start; the worktree {branch} was created and stays"
            )))
        }
        (result, _) => result?,
    };
    let Some(EntityId::Agent(agent)) = created else {
        bail!("the daemon started no session");
    };
    drop(conn);
    let mut conn = connect_or_spawn().await?;
    let s = snapshot(&mut conn).await?;
    let row = s
        .agents
        .iter()
        .find(|a| a.id == agent)
        .map(|a| session_json(a, &s.workspaces, &s.projects, &s.worktrees))
        .with_context(|| format!("session {} started but is not listed", agent.as_str()))?;
    Ok(json!({
        "ok": true,
        "session": row,
        "worktree_created": place.created_branch.is_some(),
        "warning": place.warning,
    }))
}

pub fn run_start(req: StartRequest) -> Result<()> {
    finish(crate::client::runtime()?.block_on(start(&req)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use berth_core::{AgentId, AgentStatus, Backend, WorkspaceId};
    use std::path::PathBuf;

    #[test]
    fn profile_flags_require_local_chat_and_preserve_spawn_json() {
        use clap::Parser;
        let start = ["berth", "start", "repo", "task", "--profile", "Work"];
        for extra in [
            &["--terminal"][..],
            &["--definition", "personal/fixer"],
            &["--on", "other"],
            &["--label", "gpu"],
            &["--isolation", "sandbox"],
        ] {
            let result = crate::Cli::try_parse_from(start.into_iter().chain(extra.iter().copied()));
            assert!(
                matches!(result, Err(error) if error.kind() == clap::error::ErrorKind::ArgumentConflict)
            );
        }
        let cli =
            crate::Cli::try_parse_from(start.into_iter().chain(["--kind", "claude", "--chat"]))
                .unwrap();
        let Some(crate::Command::Start(args)) = cli.command else {
            panic!("expected start");
        };
        assert_eq!(args.profile.as_deref(), Some("Work"));
        assert_eq!(args.kind, Some(AgentKind::Claude));
        assert!(args.chat);
        let cli = crate::Cli::try_parse_from([
            "berth",
            "spawn",
            "task",
            "--profile",
            "Work",
            "--kind",
            "claude",
            "--json",
        ])
        .unwrap();
        assert!(cli.json);
        assert!(matches!(cli.command, Some(crate::Command::Spawn {
            profile: Some(name), kind: Some(AgentKind::Claude), ..
        }) if name == "Work"));
    }

    #[test]
    fn incompatible_profile_access_is_rejected_before_worktree_creation() {
        let request = StartRequest {
            prompt: "task".into(),
            profile: Some("Work".into()),
            worktree: Some("feature".into()),
            access: Some("shared-account".into()),
            ..Default::default()
        };
        assert!(validate_start(&request)
            .unwrap_err()
            .to_string()
            .contains("personal access"));
    }

    fn workspace(id: &str, name: &str) -> Workspace {
        Workspace {
            id: WorkspaceId(id.into()),
            name: name.into(),
        }
    }

    fn project(id: &str, name: &str, workspace: &str, repo: &str) -> Project {
        Project {
            id: ProjectId(id.into()),
            name: name.into(),
            workspace_id: WorkspaceId(workspace.into()),
            repo_path: PathBuf::from(repo),
            sort_order: 0,
            pin_order: None,
        }
    }

    fn worktree(id: &str, project: &str, path: &str, branch: &str, is_main: bool) -> Worktree {
        Worktree {
            id: WorktreeId(id.into()),
            project_id: ProjectId(project.into()),
            path: PathBuf::from(path),
            branch: branch.into(),
            is_main,
            sort_order: 0,
        }
    }

    fn world() -> (Vec<Workspace>, Vec<Project>, Vec<Worktree>) {
        (
            vec![workspace("default", "Main"), workspace("w2", "Side")],
            vec![
                project("p1", "api", "default", "/no/such/api"),
                project("p2", "Web", "default", "/no/such/web"),
                project("p3", "web", "w2", "/no/such/web-copy"),
            ],
            vec![
                worktree("t1", "p1", "/no/such/api", "main", true),
                worktree("t2", "p1", "/no/such/api-wt/fix", "fix", false),
            ],
        )
    }

    #[test]
    fn a_project_resolves_by_name_case_ignored_or_by_directory() {
        let (ws, ps, wts) = world();
        let by_name = resolve_project("API", None, &ws, &ps, &wts).unwrap();
        assert_eq!(
            by_name,
            Target {
                project: ProjectId("p1".into()),
                worktree: None
            }
        );
        let by_worktree_dir =
            resolve_project("x", Some(Path::new("/no/such/api-wt/fix")), &ws, &ps, &wts).unwrap();
        assert_eq!(
            by_worktree_dir,
            Target {
                project: ProjectId("p1".into()),
                worktree: Some(WorktreeId("t2".into()))
            }
        );
        let by_repo =
            resolve_project("x", Some(Path::new("/no/such/web-copy")), &ws, &ps, &wts).unwrap();
        assert_eq!(by_repo.project, ProjectId("p3".into()));
    }

    #[test]
    fn an_unknown_or_ambiguous_project_is_an_error_that_names_the_choices() {
        let (ws, ps, wts) = world();
        let err = resolve_project("nope", None, &ws, &ps, &wts)
            .unwrap_err()
            .to_string();
        assert!(err.contains("Web, api, web"), "{err}");
        let err = resolve_project("web", None, &ws, &ps, &wts)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("workspace Main") && err.contains("workspace Side"),
            "{err}"
        );
    }

    #[test]
    fn a_branch_with_a_checkout_is_used_and_any_other_gets_a_new_worktree() {
        let branches = vec![
            Branch {
                name: "fix".into(),
                worktree: Some(WorktreeId("t2".into())),
            },
            Branch {
                name: "old".into(),
                worktree: None,
            },
        ];
        assert_eq!(
            plan(&branches, "fix"),
            Plan::UseCheckout(WorktreeId("t2".into()))
        );
        assert_eq!(plan(&branches, "old"), Plan::CreateWorktree);
        assert_eq!(plan(&branches, "new"), Plan::CreateWorktree);
    }

    fn agent(id: &str, worktree: &str, name: &str) -> Agent {
        Agent {
            creation_source: None,
            id: AgentId(id.into()),
            worktree_id: WorktreeId(worktree.into()),
            name: name.into(),
            status: AgentStatus::Fresh,
            archived: false,
            archived_at: 0,
            ended_at: 0,
            unseen: false,
            status_changed_at: 0,
            kind: AgentKind::default(),
            model: None,
            effort: None,
            session_id: None,
            sort_order: 0,
            alive: true,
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
        }
    }

    #[test]
    fn the_default_name_is_the_first_free_agent_n_in_that_worktree() {
        let agents = vec![
            agent("a1", "t1", "agent-1"),
            agent("a2", "t1", "agent-3"),
            agent("a3", "t2", "agent-2"),
        ];
        assert_eq!(default_name(&agents, &WorktreeId("t1".into())), "agent-2");
        assert_eq!(default_name(&agents, &WorktreeId("t9".into())), "agent-1");
    }

    #[test]
    fn the_kind_takes_only_the_native_harnesses() {
        for kind in AgentKind::NATIVE {
            assert_eq!(parse_agent_kind(kind.as_str()), Ok(kind));
        }
        assert!(parse_agent_kind("cursor").unwrap_err().contains("expected"));
    }
}
