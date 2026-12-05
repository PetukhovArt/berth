use berth_core::{env, paths, Project, ProjectId};
use berth_daemon::hooks::HookEnv;
use berth_daemon::registry::Daemon;
use berth_daemon::store::Store;
use std::path::Path;
use std::sync::Arc;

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

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_made_with_plain_git_gets_the_shared_setup_when_berth_adopts_it() {
    let tmp = tempfile::tempdir().unwrap();
    let base = paths::canonical_or_raw(tmp.path());
    let data = base.join("data");
    std::env::set_var(env::DATA_DIR, &data);
    let codex_home_not_the_users = base.join("codex-home");
    std::env::set_var("CODEX_HOME", &codex_home_not_the_users);

    let source = base.join("setup");
    write(
        &source.join("berth-setup.toml"),
        "[[set]]\nkinds = [\"claude\"]\nskills = [\"review\"]\n",
    );
    write(&source.join("skills/review/SKILL.md"), "review v1");
    write(
        &data.join("config.json"),
        &serde_json::json!({ "shared_setup": source }).to_string(),
    );

    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]);
    write(&repo.join("README.md"), "shop\n");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-m", "init"]);

    let store = Arc::new(Store::open_in_memory().unwrap());
    let project = Project {
        id: ProjectId::generate(),
        name: "repo".into(),
        workspace_id: Default::default(),
        repo_path: repo.clone(),
        sort_order: 0,
        pin_order: None,
    };
    store.insert_project(&project).unwrap();
    let daemon = Daemon::new(
        store.clone(),
        HookEnv {
            port: 0,
            token: String::new(),
        },
    );

    let checkout = base.join("feature");
    let checkout_arg = checkout.to_string_lossy().into_owned();
    git(&repo, &["worktree", "add", "-b", "feature", &checkout_arg]);
    assert!(!checkout.join(".claude/skills/review/SKILL.md").exists());

    daemon.sync_project_worktrees(&project).await.unwrap();

    assert_eq!(
        std::fs::read_to_string(checkout.join(".claude/skills/review/SKILL.md")).unwrap(),
        "review v1"
    );
}
