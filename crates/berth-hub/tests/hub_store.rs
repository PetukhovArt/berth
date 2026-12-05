use berth_hub::client::HubClient;
use berth_hub::{serve, AdminChange, AuditAction, StoreChange};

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

async fn member(url: &str, name: &str) -> (String, HubClient) {
    let (id, token) = HubClient::pair(url, name).await.unwrap();
    HubClient::new(url, "admin-secret")
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id.clone(),
            role: "member".into(),
        })
        .await
        .unwrap();
    (id, HubClient::new(url, &token).unwrap())
}

fn save(path: &str, content: &str) -> Vec<StoreChange> {
    vec![StoreChange {
        path: path.into(),
        content: Some(content.into()),
    }]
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
    let landed = mia
        .store_commit(&save(&own, "v: 1\nname: fixer\n"), None)
        .await
        .unwrap();
    let file = mia.store_file(&own).await.unwrap();
    assert_eq!(file.content, "v: 1\nname: fixer\n");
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
