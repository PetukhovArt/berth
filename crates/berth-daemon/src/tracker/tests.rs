use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use berth_core::tracker::{Mirror, TaskLink, TrackerBinding, TrackerCall, TrackerProject};
use serde_json::{json, Value};

use super::{run, Github};

type Seen = Arc<Mutex<Vec<(String, Value)>>>;

async fn mock() -> (String, Seen) {
    let seen: Seen = Arc::default();
    let issue = |Path((owner, repo, n)): Path<(String, String, u64)>| async move {
        Json(json!({
            "id": 1000 + n, "number": n, "title": format!("issue {n} of {owner}/{repo}"),
            "state": "open", "body": "text", "html_url": format!("https://github.com/{owner}/{repo}/issues/{n}"),
            "labels": [{ "name": "factory" }]
        }))
    };
    let comments = |Path((_, _, _)): Path<(String, String, u64)>| async move {
        Json(
            json!([{ "user": { "login": "ann" }, "body": "first", "created_at": "2026-12-01T00:00:00Z" }]),
        )
    };
    let created = |State(seen): State<Seen>,
                   Path((owner, repo)): Path<(String, String)>,
                   Json(body): Json<Value>| async move {
        seen.lock()
            .unwrap()
            .push((format!("create {owner}/{repo}"), body.clone()));
        Json(json!({
            "id": 2000, "number": 7, "title": body["title"], "state": "open", "body": body["body"],
            "html_url": format!("https://github.com/{owner}/{repo}/issues/7"), "labels": []
        }))
    };
    let sub_issue = |State(seen): State<Seen>,
                     Path((owner, repo, n)): Path<(String, String, u64)>,
                     Json(body): Json<Value>| async move {
        seen.lock()
            .unwrap()
            .push((format!("sub_issue {owner}/{repo}#{n}"), body));
        Json(json!({}))
    };
    let app = Router::new()
        .route("/repos/{owner}/{repo}/issues/{n}", get(issue))
        .route("/repos/{owner}/{repo}/issues/{n}/comments", get(comments))
        .route("/repos/{owner}/{repo}/issues", post(created))
        .route(
            "/repos/{owner}/{repo}/issues/{n}/sub_issues",
            post(sub_issue),
        )
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, seen)
}

fn bound(mirror: Mirror) -> TrackerBinding {
    TrackerBinding {
        tracker: TrackerProject::parse("github:org/app").unwrap(),
        forges: vec![TrackerProject::parse("github:org/lib").unwrap()],
        link: TaskLink::KeyInBranch,
        mirror,
        allow: vec!["ann".into()],
        label: None,
    }
}

#[tokio::test]
async fn a_tracker_call_reads_and_links_issues_only_inside_the_workspace_binding() {
    let (url, seen) = mock().await;
    let hub = super::Driver::from(Github::new(&url, "token".into()).unwrap());
    let binding = bound(Mirror::default());

    let got = run(&binding, &TrackerCall::Get { key: "#12".into() }, &hub)
        .await
        .unwrap();
    assert_eq!(got["key"], "org/app#12");
    assert_eq!(got["comments"][0]["body"], "first");

    let create = TrackerCall::Create {
        title: "child".into(),
        body: String::new(),
        project: Some("org/lib".into()),
        parent: Some("#12".into()),
        labels: Vec::new(),
    };
    let child = run(&binding, &create, &hub).await.unwrap();
    assert_eq!(child["key"], "org/lib#7");
    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls[1].0, "sub_issue org/app#12");
    assert_eq!(calls[1].1, json!({ "sub_issue_id": 2000 }));

    let outside = TrackerCall::Get {
        key: "other/repo#1".into(),
    };
    let refused = run(&binding, &outside, &hub).await.unwrap_err().to_string();
    assert!(
        refused.contains("outside the Workspace's tracker binding"),
        "{refused}"
    );

    let label = TrackerCall::Label {
        key: "#12".into(),
        add: vec!["ready".into()],
        remove: Vec::new(),
    };
    let refused = run(&binding, &label, &hub).await.unwrap_err().to_string();
    assert!(refused.contains("labels are off"), "{refused}");
}

#[tokio::test]
async fn multiple_projects_in_one_workspace_keep_separate_tracker_bindings() {
    use berth_core::AgentId;

    let store = crate::store::Store::open_in_memory().unwrap();
    store
        .conn()
        .execute_batch(
            "INSERT INTO projects (id, name, repo_path, sort_order, created_at, workspace_id)
               VALUES ('p-berth', 'berth', '/tmp/berth', 0, 1, 'default'),
                      ('p-front', 'frontend', '/tmp/frontend', 1, 1, 'default');
             INSERT INTO worktrees (id, project_id, branch, path, is_main, created_at)
               VALUES ('w-berth', 'p-berth', 'main', '/tmp/berth', 1, 1),
                      ('w-front', 'p-front', 'develop', '/tmp/frontend', 1, 1);
             INSERT INTO agents (id, worktree_id, kind, name, status, sort_order, created_at, status_changed_at)
               VALUES ('a-berth', 'w-berth', 'codex', 'berth-agent', 'running', 0, 1, 1),
                      ('a-front', 'w-front', 'codex', 'front-agent', 'running', 1, 1, 1);",
        )
        .unwrap();

    let berth_binding = TrackerBinding {
        tracker: TrackerProject::parse("github:org/berth").unwrap(),
        forges: Vec::new(),
        link: TaskLink::KeyInBranch,
        mirror: Mirror::default(),
        allow: Vec::new(),
        label: None,
    };
    let front_binding = TrackerBinding {
        tracker: TrackerProject::parse("gitlab:http://git.local/group/frontend").unwrap(),
        forges: Vec::new(),
        link: TaskLink::KeyInBranch,
        mirror: Mirror::default(),
        allow: Vec::new(),
        label: Some("factory-inbox".into()),
    };

    super::bind(&store, "default", &berth_binding).unwrap();
    super::bind_project(&store, "default", "frontend", &front_binding).unwrap();

    let all: Value = serde_json::from_str(
        &super::handle(
            &store,
            &serde_json::to_string(&TrackerCall::Binding { project: None }).unwrap(),
            None,
            Some("default".into()),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(all["binding"]["tracker"]["project"], "org/berth");
    assert_eq!(
        all["projects"]["frontend"]["tracker"]["project"],
        "group/frontend"
    );

    let one: Value = serde_json::from_str(
        &super::handle(
            &store,
            &serde_json::to_string(&TrackerCall::Binding {
                project: Some("frontend".into()),
            })
            .unwrap(),
            None,
            Some("default".into()),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(one["binding"]["tracker"]["project"], "group/frontend");

    let bare = TrackerCall::Get { key: "#833".into() };
    let (_, front_ctx) = super::agent_context(&store, &AgentId("a-front".into()))
        .unwrap()
        .unwrap();
    let (front_proj, resolved_front) =
        super::resolve_binding(&store, "default", Some(&front_ctx), &bare)
            .unwrap()
            .unwrap();
    assert_eq!(front_proj.as_deref(), Some("frontend"));
    assert_eq!(resolved_front.tracker, front_binding.tracker);

    let (_, berth_ctx) = super::agent_context(&store, &AgentId("a-berth".into()))
        .unwrap()
        .unwrap();
    let (berth_proj, resolved_berth) =
        super::resolve_binding(&store, "default", Some(&berth_ctx), &bare)
            .unwrap()
            .unwrap();
    assert_eq!(berth_proj, None);
    assert_eq!(resolved_berth.tracker, berth_binding.tracker);

    let qualified = TrackerCall::Get {
        key: "group/frontend#833".into(),
    };
    let (shell_proj, resolved_shell) = super::resolve_binding(&store, "default", None, &qualified)
        .unwrap()
        .unwrap();
    assert_eq!(shell_proj.as_deref(), Some("frontend"));
    assert_eq!(resolved_shell.tracker, front_binding.tracker);

    let watched = super::watcher::bindings(&store).unwrap();
    assert_eq!(watched.len(), 2);
    assert!(super::binding_for(&store, "org/berth#1").is_some());
    assert!(super::binding_for(&store, "group/frontend#833").is_some());

    let removed_front: Value = serde_json::from_str(
        &super::handle(
            &store,
            &serde_json::to_string(&TrackerCall::Unbind {
                project: Some("frontend".into()),
            })
            .unwrap(),
            None,
            Some("default".into()),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(removed_front["removed"], true);
    assert!(super::project_binding(&store, "default", "frontend")
        .unwrap()
        .is_none());
    assert!(super::binding(&store, "default").unwrap().is_some());

    let removed_ws: Value = serde_json::from_str(
        &super::handle(
            &store,
            &serde_json::to_string(&TrackerCall::Unbind { project: None }).unwrap(),
            None,
            Some("default".into()),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(removed_ws["removed"], true);
    assert!(super::binding(&store, "default").unwrap().is_none());
}
