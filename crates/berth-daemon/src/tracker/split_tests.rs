use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use berth_core::tracker::{Mirror, TaskLink, TrackerBinding, TrackerProject};
use serde_json::{json, Value};

use super::create;
use crate::tracker::Github;

#[derive(Default)]
struct Tracker {
    links: bool,
    next: u64,
    calls: Vec<(String, Value)>,
}

type Shared = Arc<Mutex<Tracker>>;

async fn mock(links: bool) -> (String, Shared) {
    let shared: Shared = Arc::new(Mutex::new(Tracker {
        links,
        next: 10,
        calls: Vec::new(),
    }));
    let blocked_by = |State(s): State<Shared>, Path((_, _, _)): Path<(String, String, u64)>| async move {
        match s.lock().unwrap().links {
            true => Ok(Json(json!([]))),
            false => Err(StatusCode::NOT_FOUND),
        }
    };
    let block = |State(s): State<Shared>,
                 Path((_, _, n)): Path<(String, String, u64)>,
                 Json(body): Json<Value>| async move {
        s.lock()
            .unwrap()
            .calls
            .push((format!("blocked_by #{n}"), body));
        Json(json!({}))
    };
    let created = |State(s): State<Shared>,
                   Path((owner, repo)): Path<(String, String)>,
                   Json(body): Json<Value>| async move {
        let mut s = s.lock().unwrap();
        s.next += 1;
        let n = s.next;
        s.calls.push((format!("create #{n}"), body.clone()));
        Json(json!({
            "id": 1000 + n, "number": n, "title": body["title"], "state": "open",
            "body": body["body"], "labels": [],
            "html_url": format!("https://github.com/{owner}/{repo}/issues/{n}")
        }))
    };
    let issue = |Path((_, _, n)): Path<(String, String, u64)>| async move {
        Json(json!({ "id": 1000 + n, "number": n, "state": "open" }))
    };
    let sub_issue = |State(s): State<Shared>,
                     Path((_, _, n)): Path<(String, String, u64)>,
                     Json(body): Json<Value>| async move {
        s.lock()
            .unwrap()
            .calls
            .push((format!("sub_issue #{n}"), body));
        Json(json!({}))
    };
    let app = Router::new()
        .route("/repos/{owner}/{repo}/issues", post(created))
        .route("/repos/{owner}/{repo}/issues/{n}", get(issue))
        .route(
            "/repos/{owner}/{repo}/issues/{n}/sub_issues",
            post(sub_issue),
        )
        .route(
            "/repos/{owner}/{repo}/issues/{n}/dependencies/blocked_by",
            get(blocked_by).post(block),
        )
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, shared)
}

fn bound() -> TrackerBinding {
    TrackerBinding {
        tracker: TrackerProject::parse("github:org/app").unwrap(),
        forges: vec![],
        link: TaskLink::KeyInBranch,
        mirror: Mirror::default(),
        allow: vec!["ann".into()],
        label: None,
    }
}

fn slices() -> Value {
    json!([
        { "n": 1, "title": "prefactor", "body": "b1", "blockedBy": [], "for": "factory" },
        { "n": 2, "title": "the feature", "body": "b2", "blockedBy": [1], "for": "person" },
        { "n": 3, "title": "the cleanup", "body": "b3", "blockedBy": [1, 2], "for": "factory" }
    ])
}

fn calls(shared: &Shared, what: &str) -> Vec<Value> {
    shared
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|(name, _)| name.starts_with(what))
        .map(|(_, body)| body.clone())
        .collect()
}

#[tokio::test]
async fn a_split_becomes_linked_child_issues_and_only_factory_slices_get_the_label() {
    let (url, shared) = mock(true).await;
    let hub = super::Driver::from(Github::new(&url, "token".into()).unwrap());

    let made = create(&bound(), &hub, "org/app#5", &slices())
        .await
        .unwrap();

    let keys: Vec<&str> = made["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["org/app#11", "org/app#12", "org/app#13"]);
    assert_eq!(made["order_in_body"], false);
    let created = calls(&shared, "create");
    let labels: Vec<&Value> = created.iter().map(|c| &c["labels"]).collect();
    assert_eq!(
        labels,
        [
            &json!(["factory-inbox"]),
            &json!([]),
            &json!(["factory-inbox"])
        ]
    );
    assert!(created
        .iter()
        .all(|c| !c["body"].as_str().unwrap().contains("Blocked by")));
    assert_eq!(
        calls(&shared, "sub_issue #5").len(),
        3,
        "every child is linked to the parent"
    );
    assert_eq!(
        calls(&shared, "blocked_by #12"),
        [json!({ "issue_id": 1011 })]
    );
    assert_eq!(
        calls(&shared, "blocked_by #13"),
        [json!({ "issue_id": 1011 }), json!({ "issue_id": 1012 })]
    );
}

#[tokio::test]
async fn a_tracker_without_blocking_links_gets_the_order_in_each_body() {
    let (url, shared) = mock(false).await;
    let hub = super::Driver::from(Github::new(&url, "token".into()).unwrap());

    let made = create(&bound(), &hub, "org/app#5", &slices())
        .await
        .unwrap();

    assert_eq!(made["order_in_body"], true);
    assert!(made["text"].as_str().unwrap().contains("no blocking link"));
    let bodies: Vec<String> = calls(&shared, "create")
        .iter()
        .map(|c| c["body"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(bodies[0], "b1");
    assert_eq!(bodies[2], "b3\n\nBlocked by: org/app#11, org/app#12");
    assert!(calls(&shared, "blocked_by").is_empty());
    let open = hub.open_blockers("org/app", 13, &bodies[2]).await.unwrap();
    assert_eq!(
        open,
        ["org/app#11", "org/app#12"],
        "the Watcher reads the order back"
    );
}
