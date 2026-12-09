use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use berth_core::tracker::{Mirror, TaskLink, TrackerBinding, TrackerProject};
use berth_core::watcher::{BoxFuture, Dispatch, Emitter, Event, Source};
use berth_hub::WorkItemView;
use serde_json::{json, Value};

use super::mirror::reconcile;
use super::watcher::poll;
use super::Github;
use crate::store::Store;

const KEY: &str = "org/app#7";

#[derive(Default)]
struct Issue {
    state: String,
    labels: Vec<String>,
    comments: Vec<String>,
    updated: u32,
}

type Shared = Arc<Mutex<Issue>>;

fn raw(issue: &Issue) -> Value {
    json!({
        "id": 1007, "number": 7, "title": "issue 7", "state": issue.state, "body": "text",
        "html_url": "https://github.com/org/app/issues/7",
        "labels": issue.labels.iter().map(|l| json!({ "name": l })).collect::<Vec<_>>(),
        "comments": issue.comments.len(),
        "updated_at": format!("2026-12-01T00:00:{:02}Z", issue.updated),
    })
}

async fn mock() -> (String, Shared) {
    let issue: Shared = Arc::new(Mutex::new(Issue {
        state: "open".into(),
        labels: vec!["factory-inbox".into()],
        ..Issue::default()
    }));
    let issues = |State(s): State<Shared>, Query(q): Query<HashMap<String, String>>| async move {
        let issue = s.lock().unwrap();
        let listed = match q.get("labels") {
            Some(label) => issue.state == "open" && issue.labels.contains(label),
            None => true,
        };
        Json(Value::Array(if listed {
            vec![raw(&issue)]
        } else {
            vec![]
        }))
    };
    let events = || async {
        Json(
            json!([{ "event": "labeled", "label": { "name": "factory-inbox" },
                      "actor": { "login": "ann" } }]),
        )
    };
    let add = |State(s): State<Shared>, Json(body): Json<Value>| async move {
        let mut issue = s.lock().unwrap();
        for label in body["labels"].as_array().unwrap() {
            issue.labels.push(label.as_str().unwrap().to_owned());
        }
        issue.updated += 1;
        Json(json!([]))
    };
    let remove = |State(s): State<Shared>,
                  Path((_, _, _, name)): Path<(String, String, u64, String)>| async move {
        let mut issue = s.lock().unwrap();
        let had = issue.labels.len();
        issue.labels.retain(|l| *l != name);
        issue.updated += 1;
        if issue.labels.len() < had {
            StatusCode::OK
        } else {
            StatusCode::NOT_FOUND
        }
    };
    let labels = |State(s): State<Shared>| async move {
        let issue = s.lock().unwrap();
        Json(json!(issue
            .labels
            .iter()
            .map(|l| json!({ "name": l }))
            .collect::<Vec<_>>()))
    };
    let comment = |State(s): State<Shared>, Json(body): Json<Value>| async move {
        let mut issue = s.lock().unwrap();
        issue
            .comments
            .push(body["body"].as_str().unwrap().to_owned());
        issue.updated += 1;
        let n = issue.comments.len();
        Json(json!({ "html_url": format!("https://github.com/org/app/issues/7#issuecomment-{n}") }))
    };
    let one = |State(s): State<Shared>| async move { Json(raw(&s.lock().unwrap())) };
    let said = |State(s): State<Shared>| async move {
        let issue = s.lock().unwrap();
        Json(json!(issue
            .comments
            .iter()
            .map(|c| json!({ "user": { "login": "ann" }, "body": c, "created_at": "2026-12-01T00:00:00Z" }))
            .collect::<Vec<_>>()))
    };
    let app = Router::new()
        .route("/user", get(|| async { Json(json!({ "login": "ann" })) }))
        .route("/repos/{owner}/{repo}/issues", get(issues))
        .route("/repos/{owner}/{repo}/issues/{n}", get(one))
        .route("/repos/{owner}/{repo}/issues/{n}/events", get(events))
        .route(
            "/repos/{owner}/{repo}/issues/{n}/labels",
            post(add).get(labels),
        )
        .route(
            "/repos/{owner}/{repo}/issues/{n}/labels/{name}",
            delete(remove),
        )
        .route(
            "/repos/{owner}/{repo}/issues/{n}/comments",
            post(comment).get(said),
        )
        .with_state(issue.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, issue)
}

#[derive(Default)]
struct Caught(Mutex<Vec<String>>);

impl Dispatch for Caught {
    fn dispatch(&self, event: Event) -> BoxFuture<'_, ()> {
        self.0.lock().unwrap().push(event.kind.name().to_owned());
        Box::pin(async {})
    }
}

impl Caught {
    fn take(&self) -> Vec<String> {
        self.0.lock().unwrap().drain(..).collect()
    }
}

fn binding(labels: bool) -> TrackerBinding {
    TrackerBinding {
        tracker: TrackerProject::parse("github:org/app").unwrap(),
        forges: vec![],
        link: TaskLink::ClosingReference,
        mirror: Mirror {
            labels,
            comments: true,
        },
        allow: vec![],
        label: None,
    }
}

fn item(waiting: bool) -> WorkItemView {
    WorkItemView {
        key: KEY.into(),
        state: "triage".into(),
        created_at: 1,
        updated_at: 1,
        live_run: Some("run-1".into()),
        waiting,
        waiting_for: None,
        card: None,
        parent: None,
        children: Vec::new(),
    }
}

struct Bench {
    store: Store,
    hub: super::Driver,
    issue: Shared,
    caught: Arc<Caught>,
    emit: Emitter,
    binding: TrackerBinding,
}

impl Bench {
    async fn new(labels: bool) -> Bench {
        let (url, issue) = mock().await;
        let caught = Arc::new(Caught::default());
        Bench {
            store: Store::open_in_memory().unwrap(),
            hub: super::Driver::from(Github::new(&url, "token".into()).unwrap()),
            issue,
            emit: Emitter::new(Source::new("tracker", ""), caught.clone()),
            caught,
            binding: binding(labels),
        }
    }

    async fn pass(&self, items: &[WorkItemView]) -> Vec<String> {
        poll(&self.store, "w", &self.binding, &self.hub, &self.emit)
            .await
            .unwrap();
        reconcile(&self.store, "w", &self.binding, &self.hub, items)
            .await
            .unwrap();
        self.caught.take()
    }

    fn labels(&self) -> Vec<String> {
        self.issue.lock().unwrap().labels.clone()
    }

    fn comments(&self) -> Vec<String> {
        self.issue.lock().unwrap().comments.clone()
    }
}

#[tokio::test]
async fn the_issue_shows_whether_its_work_item_waits_and_the_factorys_comments_are_no_answer() {
    let bench = Bench::new(true).await;

    assert_eq!(bench.pass(&[item(false)]).await, ["tracker.issue_taken"]);
    assert_eq!(bench.labels(), ["factory-inbox", "factory-working"]);
    let comments = bench.comments();
    assert_eq!(comments.len(), 1);
    assert!(comments[0].contains("Channel `org/app#7`"), "{comments:?}");
    assert!(comments[0].ends_with("<sub>Posted by the berth factory</sub>"));

    assert!(
        bench.pass(&[item(true)]).await.is_empty(),
        "the factory's own comment is not read as the owner's answer"
    );
    assert_eq!(bench.labels(), ["factory-inbox", "factory-waiting"]);

    bench.issue.lock().unwrap().comments.push("go ahead".into());
    bench.issue.lock().unwrap().updated += 1;
    assert_eq!(bench.pass(&[item(true)]).await, ["tracker.issue_commented"]);
}

#[tokio::test]
async fn with_labels_off_the_factory_only_comments() {
    let bench = Bench::new(false).await;

    bench.pass(&[item(true)]).await;

    assert_eq!(bench.labels(), ["factory-inbox"]);
    assert_eq!(bench.comments().len(), 1);
}

#[tokio::test]
async fn a_closed_issue_loses_the_factory_labels_without_a_comment() {
    let bench = Bench::new(true).await;
    bench.pass(&[item(false)]).await;
    {
        let mut issue = bench.issue.lock().unwrap();
        issue.state = "closed".into();
        issue.updated += 1;
    }

    assert_eq!(bench.pass(&[item(false)]).await, ["tracker.issue_closed"]);

    assert_eq!(bench.labels(), ["factory-inbox"]);
    assert_eq!(bench.comments().len(), 1, "no comment on a closed issue");
}

#[tokio::test]
async fn an_issue_handed_back_gets_a_stopped_comment() {
    let bench = Bench::new(true).await;
    bench.pass(&[item(false)]).await;
    {
        let mut issue = bench.issue.lock().unwrap();
        issue.labels.retain(|l| l != "factory-inbox");
        issue.updated += 1;
    }

    assert_eq!(bench.pass(&[item(false)]).await, ["tracker.issue_released"]);

    assert!(bench.labels().is_empty());
    let comments = bench.comments();
    assert!(
        comments[1].starts_with("The berth factory stopped"),
        "{comments:?}"
    );
}

#[tokio::test]
async fn an_open_plan_card_is_posted_to_the_issue_once() {
    let bench = Bench::new(false).await;
    let mut with_card = item(true);
    with_card.card = Some(berth_hub::CardView {
        seq: 4,
        text: "Plan for org/app#7".into(),
        channel: String::new(),
    });

    bench.pass(std::slice::from_ref(&with_card)).await;
    bench.pass(std::slice::from_ref(&with_card)).await;

    let comments = bench.comments();
    assert_eq!(
        comments
            .iter()
            .filter(|c| c.starts_with("Plan for org/app#7"))
            .count(),
        1,
        "{comments:?}"
    );
}
