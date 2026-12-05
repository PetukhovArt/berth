use berth_hub::client::HubClient;
use berth_hub::{AdminChange, AuditAction};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};

const ADMIN_TOKEN: &str = "admin-secret";

fn require_git() {
    let found = Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());
    assert!(
        found,
        "the Hub Store tests run the real `git`, and none is on PATH: install git 2.38 or newer"
    );
}

struct Hub {
    child: Child,
    _stdout: BufReader<ChildStdout>,
    url: String,
}

impl Drop for Hub {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn serve(dir: &Path) -> Hub {
    let mut child = Command::new(env!("CARGO_BIN_EXE_berth"))
        .args([
            "hub",
            "serve",
            "--bind",
            "127.0.0.1:0",
            "--admin-token",
            ADMIN_TOKEN,
            "--db",
        ])
        .arg(dir.join("hub.db"))
        .env(berth_core::env::RUNTIME_DIR, dir.join("rt"))
        .env(berth_core::env::DATA_DIR, dir.join("data"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut printed = String::new();
    loop {
        let mut line = String::new();
        assert!(
            stdout.read_line(&mut line).unwrap() > 0,
            "`berth hub serve` exited before printing its address: {printed}"
        );
        printed.push_str(&line);
        if line.trim_end() == "}" {
            break;
        }
    }
    let printed: serde_json::Value = serde_json::from_str(&printed).unwrap();
    Hub {
        child,
        _stdout: stdout,
        url: printed["url"].as_str().unwrap().to_string(),
    }
}

async fn member(url: &str, name: &str) -> (String, String) {
    let (id, token) = HubClient::pair(url, name).await.unwrap();
    HubClient::new(url, ADMIN_TOKEN)
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id.clone(),
            role: "member".into(),
        })
        .await
        .unwrap();
    (id, token)
}

fn git(dir: &Path, cwd: &Path, args: &[&str]) -> std::process::Output {
    let empty = dir.join("empty.gitconfig");
    std::fs::write(&empty, "").unwrap();
    Command::new("git")
        .args([
            "-c",
            "credential.helper=",
            "-c",
            "user.name=mia",
            "-c",
            "user.email=mia@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &empty)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_ASKPASS")
        .env_remove("SSH_ASKPASS")
        .output()
        .unwrap()
}

fn git_ok(dir: &Path, cwd: &Path, args: &[&str]) -> String {
    let out = git(dir, cwd, args);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn commit_file(dir: &Path, clone: &Path, path: &str, text: &str) {
    let file = clone.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, text).unwrap();
    git_ok(dir, clone, &["add", "--", path]);
    git_ok(
        dir,
        clone,
        &["commit", "--quiet", "-m", &format!("save {path}")],
    );
}

#[tokio::test]
async fn a_member_pushes_to_their_own_folder_and_is_refused_a_team_folder() {
    require_git();
    let dir = tempfile::tempdir().unwrap();
    let hub = serve(dir.path());
    let (mia_id, mia_token) = member(&hub.url, "mia").await;
    let remote = format!(
        "{}/store/org.git",
        hub.url
            .replacen("http://", &format!("http://mia:{mia_token}@"), 1)
    );
    let clone = dir.path().join("clone");
    git_ok(
        dir.path(),
        dir.path(),
        &["clone", "--quiet", &remote, clone.to_str().unwrap()],
    );

    let own = format!("members/{mia_id}/setup/tools/notes.md");
    commit_file(dir.path(), &clone, &own, "first notes\n");
    git_ok(
        dir.path(),
        &clone,
        &["push", "--quiet", "origin", "HEAD:refs/heads/main"],
    );
    let main = git_ok(
        dir.path(),
        &clone,
        &["ls-remote", "origin", "refs/heads/main"],
    );
    let pushed = git_ok(dir.path(), &clone, &["rev-parse", "HEAD"]);
    assert!(main.starts_with(pushed.trim()), "{main}");

    let pushes: Vec<_> = HubClient::new(&hub.url, ADMIN_TOKEN)
        .unwrap()
        .admin_view()
        .await
        .unwrap()
        .audit
        .into_iter()
        .filter(|e| e.action == AuditAction::StorePushed)
        .collect();
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].actor, mia_id);
    assert_eq!(pushes[0].target, "refs/heads/main");
    assert_eq!(pushes[0].detail["after"], pushed.trim());
    assert_eq!(pushes[0].detail["paths"], serde_json::json!([own]));

    commit_file(
        dir.path(),
        &clone,
        "workspaces/w-1/setup/tools/notes.md",
        "team notes\n",
    );
    let refused = git(
        dir.path(),
        &clone,
        &["push", "origin", "HEAD:refs/heads/main"],
    );
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success(), "{stderr}");
    assert!(stderr.contains("`store.team`"), "{stderr}");
    assert_eq!(
        git_ok(
            dir.path(),
            &clone,
            &["ls-remote", "origin", "refs/heads/main"]
        ),
        main
    );
}
