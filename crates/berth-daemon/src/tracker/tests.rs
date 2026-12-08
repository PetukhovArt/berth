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
