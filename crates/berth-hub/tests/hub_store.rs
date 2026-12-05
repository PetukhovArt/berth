use berth_hub::client::HubClient;
use berth_hub::{serve, AdminChange, AuditAction, StoreChange};

const FIXER: &str = "v: 1\nname: fixer\nscope: personal\nharness: claude\n";

fn require_git() {
    let found = std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());
    assert!(
        found,
        "the Hub Store tests run the real `git`, and none is on PATH: install git 2.38 or newer"
    );
}

async fn start(dir: &tempfile::TempDir) -> String {
    let hub = serve(
        &dir.path().join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Some("admin-secret".into()),
        None,
    )
    .await
    .unwrap();
    format!("http://{}", hub.addr)
}

async fn person(url: &str, name: &str, role: &str) -> (String, String) {
    let (id, token) = HubClient::pair(url, name).await.unwrap();
    HubClient::new(url, "admin-secret")
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id.clone(),
            role: role.into(),
        })
        .await
        .unwrap();
    (id, token)
}

async fn member(url: &str, name: &str) -> (String, HubClient) {
    let (id, token) = person(url, name, "member").await;
    (id, HubClient::new(url, &token).unwrap())
}

fn save(path: &str, content: &str) -> Vec<StoreChange> {
    vec![StoreChange {
        path: path.into(),
        content: Some(content.into()),
    }]
}

async fn git_clone(dir: &std::path::Path, remote: &str, into: &std::path::Path) {
    let empty = dir.join("empty.gitconfig");
    std::fs::write(&empty, "").unwrap();
    let out = tokio::process::Command::new("git")
        .args(["-c", "credential.helper=", "clone", "--quiet", remote])
        .arg(into)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &empty)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_ASKPASS")
        .env_remove("SSH_ASKPASS")
        .output()
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "git clone failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test]
async fn a_member_clones_the_store_and_a_guest_or_a_stranger_cannot() {
    require_git();
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let (mia_id, mia_token) = person(&url, "mia", "member").await;
    let remote = format!(
        "{}/store/org.git",
        url.replacen("http://", &format!("http://mia:{mia_token}@"), 1)
    );

    git_clone(dir.path(), &remote, &dir.path().join("empty")).await;
    assert!(dir.path().join("empty").join(".git").is_dir());

    let own = format!("members/{mia_id}/definitions/fixer.yaml");
    HubClient::new(&url, &mia_token)
        .unwrap()
        .store_commit(&save(&own, FIXER), None)
        .await
        .unwrap();
    let clone = dir.path().join("clone");
    git_clone(dir.path(), &remote, &clone).await;
    assert_eq!(std::fs::read_to_string(clone.join(&own)).unwrap(), FIXER);

    let refs = format!("{url}/store/org.git/info/refs?service=git-upload-pack");
    let http = reqwest::Client::new();
    let stranger = http.get(&refs).send().await.unwrap();
    assert_eq!(stranger.status(), reqwest::StatusCode::UNAUTHORIZED);
    assert!(stranger
        .headers()
        .get("www-authenticate")
        .is_some_and(|v| v.to_str().unwrap().starts_with("Basic")));

    let (_, gus_token) = person(&url, "gus", "guest").await;
    let guest = http
        .get(&refs)
        .basic_auth("gus", Some(&gus_token))
        .send()
        .await
        .unwrap();
    assert_eq!(guest.status(), reqwest::StatusCode::FORBIDDEN);
    let refused = guest.text().await.unwrap();
    assert!(refused.contains("`store.read`"), "{refused}");

    let push = http
        .get(format!(
            "{url}/store/org.git/info/refs?service=git-receive-pack"
        ))
        .basic_auth("mia", Some(&mia_token))
        .send()
        .await
        .unwrap();
    assert_eq!(push.status(), reqwest::StatusCode::OK);

    let unchecked = http
        .post(format!("{url}/store/org.git/git-receive-pack"))
        .basic_auth("mia", Some(&mia_token))
        .header("content-type", "application/x-git-receive-pack-request")
        .body(Vec::<u8>::new())
        .send()
        .await
        .unwrap();
    assert_eq!(
        unchecked.status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE,
        "a hub that is not the `berth` program cannot run the push check, so it takes no push"
    );
}

#[tokio::test]
async fn a_member_writes_their_own_folder_and_is_refused_a_team_folder() {
    require_git();
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let (mia_id, mia) = member(&url, "mia").await;

    let refused = mia
        .store_commit(
            &save("workspaces/w-1/definitions/fixer.yaml", "v: 1\n"),
            None,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("(403)") && refused.contains("`store.team`"),
        "{refused}"
    );

    let own = format!("members/{mia_id}/definitions/fixer.yaml");
    let landed = mia.store_commit(&save(&own, FIXER), None).await.unwrap();
    let file = mia.store_file(&own).await.unwrap();
    assert_eq!(file.content, FIXER);
    assert_eq!(file.commit, landed.commit);

    let committed: Vec<_> = HubClient::new(&url, "admin-secret")
        .unwrap()
        .admin_view()
        .await
        .unwrap()
        .audit
        .into_iter()
        .filter(|e| e.action == AuditAction::StoreCommitted)
        .collect();
    assert_eq!(committed.len(), 1);
    assert_eq!(committed[0].actor, mia_id);
}

#[tokio::test]
async fn an_invalid_definition_is_refused_on_commit_with_its_line_and_reason() {
    require_git();
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let (mia_id, mia) = member(&url, "mia").await;
    let own = format!("members/{mia_id}/definitions/fixer.yaml");

    let bad_harness = FIXER.replace("harness: claude", "harness: clod");
    let refused = mia
        .store_commit(&save(&own, &bad_harness), None)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("(400)") && refused.contains("4:") && refused.contains("`clod`"),
        "{refused}"
    );

    let team_scope = FIXER.replace("scope: personal", "scope: org");
    let refused = mia
        .store_commit(&save(&own, &team_scope), None)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("scope `org`"), "{refused}");

    assert!(mia.store_file(&own).await.is_err());
}
