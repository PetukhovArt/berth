use berth_core::{
    env, paths, Agent, AgentId, AgentKind, AgentStatus, Backend, Project, ProjectId, SessionRef,
    WorktreeId,
};
use berth_daemon::hooks::HookEnv;
use berth_daemon::registry::Daemon;
use berth_daemon::store::Store;
use berth_daemon::workspace_worktree::{list, open, Mode, OpenRequest};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

fn git(repo: &Path, args: &[&str]) {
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
    assert!(out.status.success(), "git {args:?}: {:?}", out.stderr);
}

fn repo(store: &Store, base: &Path, name: &str) -> Project {
    let repo = base.join(name);
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]);
    std::fs::write(repo.join("README.md"), name).unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-m", "init"]);
    let project = Project {
        id: ProjectId::generate(),
        name: name.into(),
        workspace_id: Default::default(),
        repo_path: repo,
        sort_order: 0,
        pin_order: None,
    };
    store.insert_project(&project).unwrap();
    project
}

fn agent_in(store: &Store, worktree: &WorktreeId, id: &str) -> AgentId {
    store
        .insert_agent(&Agent {
            creation_source: None,
            id: AgentId(id.into()),
            worktree_id: worktree.clone(),
            name: id.into(),
            status: AgentStatus::Fresh,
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
    AgentId(id.into())
}

fn stub_that_writes_its_cwd(base: &Path) -> PathBuf {
    if cfg!(windows) {
        let stub = base.join("stub.cmd");
        std::fs::write(
            &stub,
            format!(
                "@echo off\r\necho %CD%> \"{}\\cwd-%{}%.txt\"\r\n",
                base.display(),
                env::AGENT_ID
            ),
        )
        .unwrap();
        stub
    } else {
        let stub = base.join("stub.sh");
        std::fs::write(
            &stub,
            format!(
                "#!/bin/sh\npwd > \"{}/cwd-${}.txt\"\n",
                base.display(),
                env::AGENT_ID
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        stub
    }
}

async fn cwd_of(base: &Path, agent: &AgentId) -> PathBuf {
    let file = base.join(format!("cwd-{}.txt", agent.as_str()));
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(&file) {
            if !text.trim().is_empty() {
                return paths::canonical_or_raw(Path::new(text.trim()));
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the stub never wrote {}", file.display());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_primary_agent_starts_in_the_folder_and_another_write_entry_agent_in_its_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    let base = paths::canonical_or_raw(tmp.path());
    assert!(
        !base.to_string_lossy().contains(' '),
        "BERTH_AGENT_CMD is split on whitespace"
    );
    std::env::set_var(env::DATA_DIR, base.join("data"));
    std::env::set_var(env::AGENT_CMD, stub_that_writes_its_cwd(&base));

    let store = Arc::new(Store::open_in_memory().unwrap());
    let api = repo(&store, &base, "api");
    let web = repo(&store, &base, "web");
    let sdk = repo(&store, &base, "sdk");
    let daemon = Daemon::new(
        store.clone(),
        HookEnv {
            port: 0,
            token: String::new(),
        },
    );
    let configured = BTreeMap::new();

    let opened = open(
        &daemon,
        &configured,
        OpenRequest {
            branch: "feat-x".into(),
            write: vec![api.id.clone(), web.id.clone()],
            read: vec![sdk.id.clone()],
        },
    )
    .await
    .unwrap();
    let listed = list(&store, &configured).await.unwrap();
    let web_entry = listed.workspace_worktrees[0]
        .entries
        .iter()
        .find(|entry| entry.project == web.id && entry.mode == Mode::Write)
        .expect("web is a write entry");
    let web_worktree = web_entry.worktree.clone().unwrap();

    let in_primary = agent_in(&store, &opened.worktree, "in-primary");
    let in_web = agent_in(&store, &web_worktree, "in-web");
    daemon
        .ensure_session(&SessionRef::Agent(in_primary.clone()), 80, 24)
        .unwrap();
    daemon
        .ensure_session(&SessionRef::Agent(in_web.clone()), 80, 24)
        .unwrap();

    assert_eq!(
        cwd_of(&base, &in_primary).await,
        paths::canonical_or_raw(&opened.dir)
    );
    assert_eq!(
        cwd_of(&base, &in_web).await,
        paths::canonical_or_raw(&web_entry.path)
    );
    let guide = std::fs::read_to_string(opened.dir.join("CLAUDE.md")).unwrap();
    assert!(guide.contains("`sdk/`"), "{guide}");
}
