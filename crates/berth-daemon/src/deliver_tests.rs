use std::path::{Path, PathBuf};

use crate::hub_projects::tests::git_in;

use super::push;

fn out(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn commit(dir: &Path, file: &str, text: &str) {
    std::fs::write(dir.join(file), text).unwrap();
    git_in(dir, &["add", file]);
    git_in(dir, &["commit", "-q", "-m", text]);
}

fn clone(root: &Path, origin: &Path, name: &str) -> PathBuf {
    let dir = root.join(name);
    git_in(
        root,
        &[
            "clone",
            "-q",
            origin.to_str().unwrap(),
            dir.to_str().unwrap(),
        ],
    );
    git_in(&dir, &["config", "user.email", "factory@example.com"]);
    git_in(&dir, &["config", "user.name", "factory"]);
    dir
}

struct Trunk {
    _root: tempfile::TempDir,
    origin: PathBuf,
    work: PathBuf,
    other: PathBuf,
}

fn trunk() -> Trunk {
    let root = tempfile::tempdir().unwrap();
    let origin = root.path().join("origin.git");
    git_in(
        root.path(),
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            origin.to_str().unwrap(),
        ],
    );
    let seed = clone(root.path(), &origin, "seed");
    git_in(&seed, &["checkout", "-q", "-b", "main"]);
    commit(&seed, "a.txt", "base");
    git_in(&seed, &["push", "-q", "origin", "main"]);
    let work = clone(root.path(), &origin, "work");
    let other = clone(root.path(), &origin, "other");
    git_in(&work, &["checkout", "-q", "-b", "factory/k-1"]);
    commit(&work, "b.txt", "the change");
    Trunk {
        origin,
        work,
        other,
        _root: root,
    }
}

fn main_of(origin: &Path) -> String {
    out(origin, &["log", "--format=%s", "main"])
}

#[tokio::test]
async fn a_trunk_delivery_lands_fast_forward_on_main_and_drops_the_branch() {
    let t = trunk();
    commit(&t.other, "c.txt", "someone else");
    git_in(&t.other, &["push", "-q", "origin", "main"]);

    let done = push(&t.work, Some("factory/k-1"), "main").await.unwrap();

    assert_eq!(done["outcome"], "delivered", "{done}");
    assert_eq!(main_of(&t.origin), "the change\nsomeone else\nbase");
    assert_eq!(out(&t.work, &["branch", "--list", "factory/k-1"]), "");
}

#[tokio::test]
async fn a_rebase_that_conflicts_pushes_nothing() {
    let t = trunk();
    commit(&t.other, "b.txt", "a clash");
    git_in(&t.other, &["push", "-q", "origin", "main"]);

    let done = push(&t.work, Some("factory/k-1"), "main").await.unwrap();

    assert_eq!(done["outcome"], "conflict", "{done}");
    assert_eq!(main_of(&t.origin), "a clash\nbase");
    assert_eq!(out(&t.work, &["status", "--porcelain"]), "");
}

#[tokio::test]
async fn failing_pre_push_checks_push_nothing() {
    let t = trunk();
    let hook = t.work.join(".git/hooks/pre-push");
    std::fs::write(&hook, "#!/bin/sh\necho checks are red >&2\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let done = push(&t.work, Some("factory/k-1"), "main").await.unwrap();

    assert_eq!(done["outcome"], "checks_failed", "{done}");
    assert!(
        done["error"].as_str().unwrap().contains("checks are red"),
        "{done}"
    );
    assert_eq!(main_of(&t.origin), "base");
}
