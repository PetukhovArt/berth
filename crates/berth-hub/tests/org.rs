use berth_hub::client::HubClient;
use berth_hub::{serve, AdminChange, CAPABILITY_ORG};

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

async fn member(url: &str, name: &str) -> HubClient {
    let (id, token) = HubClient::pair(url, name).await.unwrap();
    HubClient::new(url, "admin-secret")
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id,
            role: "member".into(),
        })
        .await
        .unwrap();
    HubClient::new(url, &token).unwrap()
}

#[tokio::test]
async fn two_members_clones_of_one_repo_resolve_to_one_project() {
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let ann = member(&url, "ann").await;
    let bob = member(&url, "bob").await;

    let anns = ann
        .resolve_projects(&[
            "git@GitLab.example.com:group/Shop-API.git".into(),
            "C:/src/no-remote".into(),
        ])
        .await
        .unwrap();
    let bobs = bob
        .resolve_projects(&["https://bob@gitlab.example.com/group/shop-api\n".into()])
        .await
        .unwrap();
    let id = anns[0].project.clone().expect("the git@ form names a repo");
    assert_eq!(bobs[0].project.as_deref(), Some(id.as_str()));
    assert_eq!(anns[1].project, None);

    let org = bob.org().await.unwrap();
    assert_eq!(org.organization.id, "org");
    assert!(org.workspaces.is_empty());
    assert_eq!(org.projects.len(), 1);
    let project = &org.projects[0];
    assert_eq!(project.id, id);
    assert_eq!(project.remote, "gitlab.example.com/group/shop-api");
    assert_eq!(project.name, "Shop-API");
    assert_eq!(project.workspace, None);

    let version = ann.hub_version().await.unwrap();
    assert!(version.capabilities.iter().any(|c| c == CAPABILITY_ORG));
}

#[tokio::test]
async fn a_device_nobody_approved_is_refused_the_org() {
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let (_id, token) = HubClient::pair(&url, "eve").await.unwrap();
    let eve = HubClient::new(&url, &token).unwrap();

    let refused = eve.org().await.unwrap_err().to_string();
    assert!(refused.contains("(401)"), "{refused}");
    let refused = eve
        .resolve_projects(&["git@host.com:group/repo.git".into()])
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("(401)"), "{refused}");
}
