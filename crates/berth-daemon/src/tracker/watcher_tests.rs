use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use berth_core::tracker::{Mirror, TaskLink, TrackerBinding, TrackerProject};
use berth_core::watcher::{BoxFuture, Dispatch, Emitter, Event, Source};
use serde_json::{json, Value};

use super::watcher::{poll, take};
use super::{labels_in, Github};
use crate::store::Store;

#[derive(Default)]
struct Forge {
    issues: Vec<Value>,
    labeler: HashMap<u64, String>,
}

type Shared = Arc<Mutex<Forge>>;

async fn mock() -> (String, Shared) {
    let forge: Shared = Arc::default();
    let issues = |State(forge): State<Shared>, Query(q): Query<HashMap<String, String>>| async move {
        let forge = forge.lock().unwrap();
        let found = forge
            .issues
            .iter()
            .filter(|i| match q.get("labels") {
                Some(label) => {
                    i["state"] == "open"
                        && i["labels"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|l| l["name"] == **label)
                }
                None => true,
            })
            .cloned()
            .collect::<Vec<_>>();
        Json(Value::Array(found))
    };
    let events = |State(forge): State<Shared>, Path((_, _, n)): Path<(String, String, u64)>| async move {
        let forge = forge.lock().unwrap();
        Json(
            json!([{ "event": "labeled", "label": { "name": "factory-inbox" },
                      "actor": { "login": forge.labeler.get(&n).cloned().unwrap_or_default() } }]),
        )
    };
    let label = |Path((_, repo, _)): Path<(String, String, String)>| async move {
        if repo == "app" {
            StatusCode::OK
        } else {
            StatusCode::NOT_FOUND
        }
    };
    let make_label = |Path((_, repo)): Path<(String, String)>| async move {
        if repo == "lib" {
            StatusCode::FORBIDDEN
        } else {
            StatusCode::CREATED
        }
    };
    let app = Router::new()
        .route("/user", get(|| async { Json(json!({ "login": "ann" })) }))
        .route("/repos/{owner}/{repo}/issues", get(issues))
        .route("/repos/{owner}/{repo}/issues/{n}/events", get(events))
        .route("/repos/{owner}/{repo}/issues/{n}", get(one_issue))
        .route(
            "/repos/{owner}/{repo}/issues/{n}/comments",
            get(|| async { Json(json!([])) }),
        )
        .route("/repos/{owner}/{repo}/labels/{name}", get(label))
        .route(
            "/repos/{owner}/{repo}/labels",
            axum::routing::post(make_label),
        )
        .with_state(forge.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, forge)
}

async fn one_issue(
    State(forge): State<Shared>,
    Path((_, _, n)): Path<(String, String, u64)>,
) -> Json<Value> {
    let forge = forge.lock().unwrap();
    let found = forge.issues.iter().find(|i| i["number"] == n).cloned();
    Json(found.unwrap_or_else(|| json!({ "number": n, "state": "open" })))
}

fn issue(n: u64, state: &str, labels: &[&str], body: &str, comments: u64, updated: &str) -> Value {
    json!({
        "id": 1000 + n, "number": n, "title": format!("issue {n}"), "state": state, "body": body,
        "html_url": format!("https://github.com/org/app/issues/{n}"),
        "labels": labels.iter().map(|l| json!({ "name": l })).collect::<Vec<_>>(),
        "comments": comments, "updated_at": updated
    })
}

#[derive(Default)]
struct Caught(Mutex<Vec<Event>>);

impl Dispatch for Caught {
    fn dispatch(&self, event: Event) -> BoxFuture<'_, ()> {
        self.0.lock().unwrap().push(event);
        Box::pin(async {})
    }
}

impl Caught {
    fn take(&self) -> Vec<(String, String)> {
        self.0
            .lock()
            .unwrap()
            .drain(..)
            .map(|e| (e.kind.name().to_owned(), e.id))
            .collect()
    }
}

fn binding() -> TrackerBinding {
    TrackerBinding {
        tracker: TrackerProject::parse("github:org/app").unwrap(),
        forges: vec![TrackerProject::parse("github:org/lib").unwrap()],
        link: TaskLink::KeyInBranch,
        mirror: Mirror::default(),
        allow: vec!["ann".into()],
        label: None,
    }
}

#[tokio::test]
async fn the_watcher_takes_labelled_issues_once_and_reports_their_changes() {
    let (url, forge) = mock().await;
    let hub = super::Driver::from(Github::new(&url, "token".into()).unwrap());
    let binding = binding();
    let caught = Arc::new(Caught::default());
    let emit = Emitter::new(Source::new("tracker", ""), caught.clone());
    let store = Store::open_in_memory().unwrap();
    let other = Store::open_in_memory().unwrap();
    {
        let mut f = forge.lock().unwrap();
        f.issues = vec![
            issue(
                1,
                "open",
                &["factory-inbox"],
                "text",
                0,
                "2026-12-01T00:00:00Z",
            ),
            issue(
                2,
                "open",
                &["factory-inbox"],
                "text",
                0,
                "2026-12-01T00:00:01Z",
            ),
            issue(3, "open", &[], "text", 0, "2026-12-01T00:00:02Z"),
        ];
        f.labeler.insert(1, "ann".into());
        f.labeler.insert(2, "bob".into());
    }

    poll(&store, "w", &binding, &hub, &emit).await.unwrap();
    let first = caught.take();
    assert_eq!(
        first.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
        ["tracker.issue_taken", "tracker.issue_offered"]
    );
    poll(&store, "w", &binding, &hub, &emit).await.unwrap();
    assert!(
        caught.take().is_empty(),
        "a label seen twice makes no second Event"
    );
    poll(&other, "w", &binding, &hub, &emit).await.unwrap();
    assert_eq!(
        caught.take(),
        first,
        "a second daemon makes the same Event ids"
    );

    forge.lock().unwrap().issues[0] = issue(
        1,
        "open",
        &["factory-inbox"],
        "new text",
        1,
        "2026-12-02T00:00:00Z",
    );
    poll(&store, "w", &binding, &hub, &emit).await.unwrap();
    let kinds: Vec<_> = caught.take().into_iter().map(|(k, _)| k).collect();
    assert_eq!(kinds, ["tracker.issue_edited", "tracker.issue_commented"]);

    forge.lock().unwrap().issues[0] = issue(
        1,
        "closed",
        &["factory-inbox"],
        "new text",
        1,
        "2026-12-03T00:00:00Z",
    );
    poll(&store, "w", &binding, &hub, &emit).await.unwrap();
    let closed = caught.take();
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].0, "tracker.issue_closed");
    assert_eq!(
        closed[0].1,
        "org/app#1:tracker.issue_closed@2026-12-03T00:00:00Z"
    );
}

#[tokio::test]
async fn binding_makes_the_intake_label_and_reports_a_repository_where_it_cannot() {
    let (url, _) = mock().await;
    let hub = super::Driver::from(Github::new(&url, "token".into()).unwrap());
    let problems = labels_in(&binding(), &hub).await;
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("org/lib"), "{}", problems[0]);
}

#[tokio::test]
async fn take_hands_over_an_issue_without_its_label_once_and_follows_it() {
    let (url, forge) = mock().await;
    let hub = super::Driver::from(Github::new(&url, "token".into()).unwrap());
    let binding = binding();
    let caught = Arc::new(Caught::default());
    let emit = Emitter::new(Source::new("tracker", "channel"), caught.clone());
    let store = Store::open_in_memory().unwrap();
    forge.lock().unwrap().issues = vec![issue(4, "open", &[], "text", 0, "2026-12-01T00:00:00Z")];

    let (fresh, key) = take(&store, "w", &binding, &hub, &emit, "#4")
        .await
        .unwrap();
    assert!(fresh);
    assert_eq!(key, "org/app#4");
    assert_eq!(caught.take()[0].0, "tracker.issue_taken");
    let (again, _) = take(&store, "w", &binding, &hub, &emit, "org/app#4")
        .await
        .unwrap();
    assert!(!again, "a taken issue is not taken twice");
    assert!(caught.take().is_empty());
    assert!(
        take(&store, "w", &binding, &hub, &emit, "org/lib#1")
            .await
            .is_err(),
        "only the tracker the factory reads"
    );

    poll(&store, "w", &binding, &hub, &emit).await.unwrap();
    assert!(caught.take().is_empty(), "no label is no release");
    forge.lock().unwrap().issues[0] = issue(4, "closed", &[], "text", 0, "2026-12-02T00:00:00Z");
    poll(&store, "w", &binding, &hub, &emit).await.unwrap();
    let kinds: Vec<_> = caught.take().into_iter().map(|(k, _)| k).collect();
    assert_eq!(kinds, ["tracker.issue_closed"]);
}

#[tokio::test]
async fn two_trackers_in_one_workspace_keep_independent_poll_cursors() {
    let (url, forge) = mock().await;
    let hub = super::Driver::from(Github::new(&url, "token".into()).unwrap());
    let first = binding();
    let second = TrackerBinding {
        tracker: TrackerProject::parse("github:org/other").unwrap(),
        forges: Vec::new(),
        link: TaskLink::KeyInBranch,
        mirror: Mirror::default(),
        allow: vec!["ann".into()],
        label: None,
    };
    let caught = Arc::new(Caught::default());
    let emit = Emitter::new(Source::new("tracker", ""), caught.clone());
    let store = Store::open_in_memory().unwrap();

    {
        let mut f = forge.lock().unwrap();
        f.issues = vec![issue(
            1,
            "open",
            &["factory-inbox"],
            "first",
            0,
            "2026-12-05T00:00:00Z",
        )];
        f.labeler.insert(1, "ann".into());
    }
    poll(&store, "w", &first, &hub, &emit).await.unwrap();
    assert_eq!(
        super::watcher::since(&store, "w", &first)
            .unwrap()
            .as_deref(),
        Some("2026-12-05T00:00:00Z")
    );
    assert_eq!(
        super::watcher::since(&store, "w", &second).unwrap(),
        None,
        "polling one tracker must not advance another tracker's cursor in the same workspace"
    );

    {
        let mut f = forge.lock().unwrap();
        f.issues = vec![issue(
            2,
            "open",
            &["factory-inbox"],
            "second",
            0,
            "2026-12-02T00:00:00Z",
        )];
        f.labeler.insert(2, "ann".into());
    }
    poll(&store, "w", &second, &hub, &emit).await.unwrap();
    assert_eq!(
        super::watcher::since(&store, "w", &second)
            .unwrap()
            .as_deref(),
        Some("2026-12-02T00:00:00Z")
    );
    assert_eq!(
        super::watcher::since(&store, "w", &first)
            .unwrap()
            .as_deref(),
        Some("2026-12-05T00:00:00Z")
    );
}
