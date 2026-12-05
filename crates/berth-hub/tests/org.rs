use berth_hub::client::HubClient;
use berth_hub::{
    from_forge_groups, reach, serve, AdminChange, AuditAction, MemberStatus, OrgChange, OrgView,
    ProposalStatus, CAPABILITY_ORG,
};
use serde_json::{json, Value};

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
    person(url, name, "member").await
}

async fn person(url: &str, name: &str, role: &str) -> HubClient {
    let (id, token) = HubClient::pair(url, name).await.unwrap();
    HubClient::new(url, "admin-secret")
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id,
            role: role.into(),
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

fn workspace(org: &OrgView, slug: &str) -> String {
    org.workspaces
        .iter()
        .find(|w| w.slug == slug)
        .map(|w| w.id.clone())
        .expect("the Workspace was saved")
}

fn save(name: &str, slug: &str) -> OrgChange {
    OrgChange::SaveWorkspace {
        id: None,
        name: name.into(),
        slug: slug.into(),
    }
}

async fn audit_of(url: &str, target: &str) -> Vec<(AuditAction, Value)> {
    HubClient::new(url, "admin-secret")
        .unwrap()
        .admin_view()
        .await
        .unwrap()
        .audit
        .into_iter()
        .filter(|e| e.target == target)
        .map(|e| (e.action, e.detail))
        .collect()
}

#[tokio::test]
async fn a_link_starts_without_read_or_work_and_only_workspaces_manage_turns_them_on() {
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let ann = person(&url, "ann", "admin").await;
    let bob = member(&url, "bob").await;

    ann.org_change(&save("Shop", "shop")).await.unwrap();
    ann.org_change(&save("Billing", "billing")).await.unwrap();
    let org = ann.org_change(&save("Search", "search")).await.unwrap();
    let (shop, billing, search) = (
        workspace(&org, "shop"),
        workspace(&org, "billing"),
        workspace(&org, "search"),
    );
    for consumer in [&billing, &search] {
        ann.org_change(&OrgChange::Link {
            provider: shop.clone(),
            consumer: consumer.clone(),
            read: false,
            work: false,
        })
        .await
        .unwrap();
    }
    let org = bob.org().await.unwrap();
    assert_eq!(org.links.len(), 2, "{org:?}");
    assert!(org.links.iter().all(|l| !l.read && !l.work), "{org:?}");

    let grant = OrgChange::Link {
        provider: shop.clone(),
        consumer: billing.clone(),
        read: true,
        work: false,
    };
    let target = format!("{shop}->{billing}");
    let before = audit_of(&url, &target).await.len();
    let refused = bob.org_change(&grant).await.unwrap_err().to_string();
    assert!(
        refused.contains("(403)") && refused.contains("`workspaces.manage`"),
        "{refused}"
    );
    assert_eq!(audit_of(&url, &target).await.len(), before);

    let org = ann.org_change(&grant).await.unwrap();
    let granted = org
        .links
        .iter()
        .find(|l| l.consumer == billing)
        .expect("the link stays");
    assert!(granted.read && !granted.work);
    let rows = audit_of(&url, &target).await;
    assert_eq!(rows.len(), before + 1, "{rows:?}");
    assert_eq!(rows[0].0, AuditAction::WorkspaceLinked);
    assert_eq!(rows[0].1["after"]["read"], json!(true));

    let db = rusqlite::Connection::open(dir.path().join("hub.db")).unwrap();
    let mut consumers = vec![billing.clone(), search.clone()];
    consumers.sort();
    assert_eq!(
        reach(&db, &shop).unwrap(),
        consumers,
        "a link carries Events with read and work off"
    );
    assert!(reach(&db, &billing).unwrap().is_empty());
}

#[tokio::test]
async fn nothing_changes_until_a_proposal_is_applied_and_an_edited_apply_wins() {
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let ann = person(&url, "ann", "admin").await;
    let bob = member(&url, "bob").await;
    bob.resolve_projects(&[
        "git@gitlab.example.com:acme/shop/api.git".into(),
        "https://gitlab.example.com/acme/shop/web".into(),
    ])
    .await
    .unwrap();
    let org = bob.org().await.unwrap();
    let changes = from_forge_groups(&org);
    assert_eq!(changes.len(), 3, "{changes:?}");

    let proposal = bob.propose_org(&changes).await.unwrap();
    assert_eq!(proposal.status, ProposalStatus::Open);
    assert_eq!(bob.org().await.unwrap(), org);
    let refused = bob
        .apply_org_proposal(&proposal.id, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("(403)") && refused.contains("`workspaces.manage`"),
        "{refused}"
    );
    assert_eq!(bob.org().await.unwrap(), org);

    let mut edited = changes.clone();
    edited[0] = save("Shop", "shop");
    for change in &mut edited[1..] {
        if let OrgChange::AssignProject { workspace, .. } = change {
            *workspace = Some("shop".into());
        }
    }
    let applied = ann
        .apply_org_proposal(&proposal.id, Some(&edited))
        .await
        .unwrap();
    let shop = workspace(&applied, "shop");
    assert_eq!(applied.workspaces.len(), 1, "{applied:?}");
    assert!(
        applied
            .projects
            .iter()
            .all(|p| p.workspace.as_deref() == Some(shop.as_str())),
        "{applied:?}"
    );
    let stored = ann.org_proposals().await.unwrap();
    assert_eq!(stored[0].status, ProposalStatus::Applied);
    assert_eq!(stored[0].changes, edited);
    assert_eq!(
        audit_of(&url, &shop).await[0].0,
        AuditAction::WorkspaceSaved
    );

    let again = ann
        .apply_org_proposal(&proposal.id, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(again.contains("(409)"), "{again}");
}

#[tokio::test]
async fn removing_a_workspace_frees_its_projects_and_links() {
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let ann = person(&url, "ann", "admin").await;
    let resolved = ann
        .resolve_projects(&["git@gitlab.example.com:acme/shop.git".into()])
        .await
        .unwrap();
    let project = resolved[0].project.clone().expect("a repo remote");
    ann.org_change(&save("Shop", "shop")).await.unwrap();
    let org = ann.org_change(&save("Billing", "billing")).await.unwrap();
    let (shop, billing) = (workspace(&org, "shop"), workspace(&org, "billing"));
    ann.org_change(&OrgChange::AssignProject {
        project: project.clone(),
        workspace: Some(shop.clone()),
    })
    .await
    .unwrap();
    for (provider, consumer) in [(&shop, &billing), (&billing, &shop)] {
        ann.org_change(&OrgChange::Link {
            provider: provider.clone(),
            consumer: consumer.clone(),
            read: true,
            work: false,
        })
        .await
        .unwrap();
    }

    let rule = berth_core::rules::parse_rule(&format!(
        "v: 1
name: shop rule
scope: workspace:{shop}
trigger: {{ on: hub.mention }}
reaction:
  steps:
    - send_prompt: {{ to: {{ agent: a }}, text: go }}
"
    ))
    .unwrap();
    let published = ann
        .publish_rule(&serde_json::to_value(rule).unwrap())
        .await
        .unwrap();
    let remove = OrgChange::RemoveWorkspace { id: "shop".into() };
    let refused = ann.org_change(&remove).await.unwrap_err().to_string();
    assert!(refused.contains("(409)"), "{refused}");
    assert_eq!(ann.org().await.unwrap().workspaces.len(), 2);

    ann.delete_rule(&published.rule.id).await.unwrap();
    let org = ann.org_change(&remove).await.unwrap();
    assert_eq!(
        org.workspaces
            .iter()
            .map(|w| w.id.as_str())
            .collect::<Vec<_>>(),
        vec![billing.as_str()]
    );
    assert!(org.links.is_empty(), "{org:?}");
    let freed = org.projects.iter().find(|p| p.id == project).unwrap();
    assert_eq!(freed.workspace, None);
    let rows = audit_of(&url, &shop).await;
    assert_eq!(rows[0].0, AuditAction::WorkspaceRemoved, "{rows:?}");
    assert_eq!(rows[0].1["before"]["projects"], json!([project]));
    assert_eq!(rows[0].1["before"]["links"], json!(2));

    let again = ann.org_change(&remove).await.unwrap_err().to_string();
    assert!(again.contains("(404)"), "{again}");
}

#[tokio::test]
async fn a_claimed_namespace_keeps_remotes_outside_it_off_the_hub() {
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let ann = person(&url, "ann", "admin").await;
    let bob = member(&url, "bob").await;
    let tools = "git@github.com:bob/tools.git".to_string();
    let old = "git@github.com:bob/old.git".to_string();
    let diary = "git@github.com:bob/diary.git".to_string();
    let shop = "git@gitlab.example.com:acme/shop.git".to_string();

    let before = bob
        .resolve_projects(&[tools.clone(), old.clone()])
        .await
        .unwrap();
    let tools_id = before[0].project.clone().expect("no namespace claimed");
    assert!(before[1].project.is_some(), "no namespace claimed");
    let org = bob.org().await.unwrap();
    assert!(org.namespaces.is_empty());
    assert_eq!(org.projects.len(), 2);
    ann.org_change(&save("Tools", "tools")).await.unwrap();
    ann.org_change(&OrgChange::AssignProject {
        project: tools_id.clone(),
        workspace: Some("tools".into()),
    })
    .await
    .unwrap();

    let claim = OrgChange::ClaimNamespace {
        namespace: "https://GitLab.example.com/Acme/".into(),
    };
    let refused = bob.org_change(&claim).await.unwrap_err().to_string();
    assert!(refused.contains("(403)"), "{refused}");
    let org = ann.org_change(&claim).await.unwrap();
    assert_eq!(org.namespaces, vec!["gitlab.example.com/acme".to_string()]);
    assert_eq!(
        org.projects.iter().map(|p| &p.id).collect::<Vec<_>>(),
        vec![&tools_id],
        "a Project outside the namespace stays listed only while it is in a Workspace"
    );
    let rows = audit_of(&url, "gitlab.example.com/acme").await;
    assert_eq!(rows[0].0, AuditAction::NamespaceClaimed, "{rows:?}");

    let resolved = bob
        .resolve_projects(&[shop.clone(), diary.clone(), old.clone(), tools.clone()])
        .await
        .unwrap();
    let shop_id = resolved[0].project.clone().expect("inside the namespace");
    assert_eq!(resolved[1].project, None);
    assert_eq!(resolved[2].project, None);
    assert_eq!(resolved[3].project.as_deref(), Some(tools_id.as_str()));
    let org = bob.org().await.unwrap();
    let remotes: Vec<&str> = org.projects.iter().map(|p| p.remote.as_str()).collect();
    assert_eq!(
        remotes,
        vec!["github.com/bob/tools", "gitlab.example.com/acme/shop"]
    );
    let again = ann
        .resolve_projects(&["https://gitlab.example.com/acme/shop".into()])
        .await
        .unwrap();
    assert_eq!(again[0].project.as_deref(), Some(shop_id.as_str()));

    ann.org_change(&OrgChange::ReleaseNamespace {
        namespace: "gitlab.example.com/acme".into(),
    })
    .await
    .unwrap();
    let org = bob.org().await.unwrap();
    assert!(org.namespaces.is_empty());
    assert_eq!(
        org.projects.len(),
        3,
        "with no namespace left the hub lists every Project again, and never stored the refused one"
    );
}

fn pre_organization_db(path: &std::path::Path) {
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(
        "CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
         CREATE TABLE members (
           id TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL,
           owner TEXT, token TEXT NOT NULL, status TEXT NOT NULL,
           role TEXT, created_at INTEGER NOT NULL, display TEXT);
         CREATE TABLE channels (key TEXT PRIMARY KEY, created_at INTEGER NOT NULL,
           shared INTEGER NOT NULL DEFAULT 0, owner TEXT);
         CREATE TABLE channel_members (
           channel TEXT NOT NULL, member TEXT NOT NULL, last_read INTEGER NOT NULL DEFAULT 0,
           PRIMARY KEY (channel, member));
         CREATE TABLE events (
           seq INTEGER PRIMARY KEY AUTOINCREMENT, kind INTEGER NOT NULL, author TEXT NOT NULL,
           channel TEXT NOT NULL, tags TEXT NOT NULL, content TEXT NOT NULL,
           created_at INTEGER NOT NULL);
         INSERT INTO meta (k, v) VALUES ('admin_token', 'old-admin');
         INSERT INTO members (id, name, kind, token, status, role, created_at)
           VALUES ('m-old', 'ann', 'person', 'old-device-token', 'approved', 'member', 1);
         INSERT INTO members (id, name, kind, token, status, role, created_at)
           VALUES ('m-pending', 'pat', 'person', 'pending-token', 'pending', NULL, 2);
         INSERT INTO members (id, name, kind, token, status, role, created_at)
           VALUES ('m-revoked', 'rex', 'person', 'revoked-token', 'revoked', NULL, 3);
         INSERT INTO channels (key, created_at, owner) VALUES ('OLD-1', 1, 'm-old');
         INSERT INTO channel_members (channel, member) VALUES ('OLD-1', 'm-old');
         INSERT INTO events (kind, author, channel, tags, content, created_at)
           VALUES (1, 'm-old', 'OLD-1', '[]', 'first words', 10);
         INSERT INTO events (kind, author, channel, tags, content, created_at)
           VALUES (1, 'm-old', 'OLD-1', '[]', 'second words', 11);",
    )
    .unwrap();
}

#[tokio::test]
async fn a_single_team_hub_upgrades_into_one_organization_with_its_history_members_and_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.db");
    pre_organization_db(&path);
    let mut first_read = None;
    for start_number in 0..2 {
        let hub = serve(&path, "127.0.0.1:0".parse().unwrap(), None, None)
            .await
            .unwrap();
        assert_eq!(hub.admin_token, "old-admin");
        let url = format!("http://{}", hub.addr);

        let ann = HubClient::new(&url, "old-device-token").unwrap();
        let events = ann.read("OLD-1", 0, None).await.unwrap();
        assert_eq!(events.len(), 2, "{events:?}");
        assert_eq!(
            events
                .iter()
                .map(|e| e.content.as_str())
                .collect::<Vec<_>>(),
            ["first words", "second words"]
        );
        assert!(events
            .iter()
            .all(|e| e.author == "m-old" && e.author_name == "ann"));
        let seqs: Vec<i64> = events.iter().map(|e| e.seq).collect();
        match &first_read {
            None => first_read = Some(seqs),
            Some(before) => assert_eq!(&seqs, before, "start {start_number}"),
        }

        let org = ann.org().await.unwrap();
        assert_eq!(org.organization.id, "org");
        assert!(org.workspaces.is_empty());

        let view = HubClient::new(&url, "old-admin")
            .unwrap()
            .admin_view()
            .await
            .unwrap();
        let listed: Vec<(&str, MemberStatus)> = view
            .members
            .iter()
            .map(|m| (m.name.as_str(), m.status))
            .collect();
        assert_eq!(
            listed,
            [
                ("ann", MemberStatus::Approved),
                ("pat", MemberStatus::Pending),
                ("rex", MemberStatus::Revoked),
            ]
        );
        for token in ["pending-token", "revoked-token"] {
            let refused = HubClient::new(&url, token)
                .unwrap()
                .channels()
                .await
                .unwrap_err()
                .to_string();
            assert!(refused.contains("(401)"), "{token}: {refused}");
        }
        hub.task.abort();
        let _ = hub.task.await;
    }
    let db = rusqlite::Connection::open(&path).unwrap();
    let count = |table: &str| -> i64 {
        db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(count("organization"), 1);
    assert_eq!(count("events"), 2);
}

async fn team_hub(dir: &tempfile::TempDir, name: &str, admin: &str) -> String {
    let hub = serve(
        &dir.path().join(format!("{name}.db")),
        "127.0.0.1:0".parse().unwrap(),
        Some(admin.into()),
        None,
    )
    .await
    .unwrap();
    format!("http://{}", hub.addr)
}

#[tokio::test]
async fn two_hubs_side_by_side_share_no_channel_member_or_event() {
    let dir = tempfile::tempdir().unwrap();
    let acme = team_hub(&dir, "acme", "acme-admin").await;
    let globex = team_hub(&dir, "globex", "admin-secret").await;

    let (id, token) = HubClient::pair(&acme, "ann").await.unwrap();
    HubClient::new(&acme, "acme-admin")
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id.clone(),
            role: "member".into(),
        })
        .await
        .unwrap();
    let ann = HubClient::new(&acme, &token).unwrap();
    ann.create_channel("general").await.unwrap();
    ann.post("general", "acme only", None).await.unwrap();
    assert_eq!(ann.read("general", 0, None).await.unwrap().len(), 1);

    let bob = person(&globex, "bob", "member").await;
    assert!(bob.channels().await.unwrap().is_empty());
    let refused = HubClient::new(&globex, &token)
        .unwrap()
        .channels()
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("(401)"), "{refused}");
    let refused = HubClient::new(&globex, "acme-admin")
        .unwrap()
        .admin_view()
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("(401)"), "{refused}");
    let view = HubClient::new(&globex, "admin-secret")
        .unwrap()
        .admin_view()
        .await
        .unwrap();
    assert!(
        view.members.iter().all(|m| m.id != id),
        "{:?}",
        view.members
    );
}
