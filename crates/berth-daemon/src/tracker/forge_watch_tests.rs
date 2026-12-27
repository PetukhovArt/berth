use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use berth_core::watcher::{BoxFuture, Dispatch, Emitter, Event, Source};
use serde_json::{json, Value};

use super::forge_watch::poll;
use super::Github;
use crate::store::Store;

#[derive(Default)]
struct Forge {
    authored: Vec<u64>,
    merged: bool,
    checks_forbidden: bool,
}

type Shared = Arc<Mutex<Forge>>;

fn item(n: u64) -> Value {
    json!({ "number": n, "title": format!("pr {n}"), "repository_url": "https://api.github.com/repos/org/app",
            "user": { "login": if n == 2 { "bob" } else { "ann" } },
            "html_url": format!("https://github.com/org/app/pull/{n}") })
}

async fn mock() -> (String, Shared) {
    let forge: Shared = Arc::default();
    let search = |State(forge): State<Shared>, Query(q): Query<HashMap<String, String>>| async move {
        let query = &q["q"];
        assert!(query.contains("repo:org/app"), "{query}");
        let items: Vec<Value> = if query.contains("review-requested:ann") {
            vec![item(2)]
        } else {
            forge
                .lock()
                .unwrap()
                .authored
                .iter()
                .map(|n| item(*n))
                .collect()
        };
        Json(json!({ "items": items }))
    };
    let pull = |State(forge): State<Shared>, Path((_, _, n)): Path<(String, String, u64)>| async move {
        let merged = forge.lock().unwrap().merged;
        Json(json!({ "number": n, "merged": merged, "mergeable": true,
            "state": if merged { "closed" } else { "open" }, "user": { "login": "ann" },
            "created_at": "2026-01-03T00:00:00Z",
            "merged_at": merged.then_some("2026-01-04T00:00:00Z"),
            "head": { "sha": "abc123", "ref": "factory/org/app#4", "repo": {"full_name":"org/app"} },
            "base": { "ref": "main", "repo": {"full_name":"org/app","default_branch":"main"} }
        }))
    };
    let checks = |State(forge): State<Shared>| async move {
        if forge.lock().unwrap().checks_forbidden {
            return Err(axum::http::StatusCode::FORBIDDEN);
        }
        Ok(Json(
            json!({ "check_runs": [{ "name": "test", "conclusion": "failure" }, { "name": "lint", "conclusion": "success" }] }),
        ))
    };
    let comments = || async {
        Json(json!([
            { "id": 11, "in_reply_to_id": null, "user": { "login": "bob" }, "body": "why?", "path": "a.rs", "line": 3 },
            { "id": 12, "in_reply_to_id": 11, "user": { "login": "ann" }, "body": "because" },
            { "id": 13, "in_reply_to_id": null, "user": { "login": "ann" }, "body": "note to self" }
        ]))
    };
    let reviews = || async {
        Json(
            json!([{ "id": 21, "state": "CHANGES_REQUESTED", "user": { "login": "bob" }, "body": "please fix" },
                    { "id": 22, "state": "COMMENTED", "user": { "login": "bob" }, "body": "" }]),
        )
    };
    let app = Router::new()
        .route("/user", get(|| async { Json(json!({ "login": "ann" })) }))
        .route("/search/issues", get(search))
        .route("/repos/{owner}/{repo}/pulls/{n}", get(pull))
        .route(
            "/repos/{owner}/{repo}/commits/{sha}/check-runs",
            get(checks),
        )
        .route("/repos/{owner}/{repo}/pulls/{n}/comments", get(comments))
        .route("/repos/{owner}/{repo}/pulls/{n}/reviews", get(reviews))
        .with_state(forge.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, forge)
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

#[tokio::test]
async fn a_denied_checks_read_does_not_lose_the_merge() {
    let (url, forge) = mock().await;
    forge.lock().unwrap().authored = vec![1];
    forge.lock().unwrap().checks_forbidden = true;
    let hub = Github::new(&url, "token".into()).unwrap();
    let caught = Arc::new(Caught::default());
    let emit = Emitter::new(Source::new("forge", ""), caught.clone());
    let store = Store::open_in_memory().unwrap();
    let projects = vec!["org/app".to_owned()];
    poll(&store, &projects, &hub, &emit).await.unwrap();
    caught.take();
    forge.lock().unwrap().authored.clear();
    forge.lock().unwrap().merged = true;
    poll(&store, &projects, &hub, &emit).await.unwrap();
    assert_eq!(
        caught.take(),
        [(
            "forge.merge_request_merged".into(),
            "forge:github/org/app/1:merge_request_merged".into()
        )]
    );
}

#[tokio::test]
async fn the_daemon_turns_the_owners_merge_requests_into_events_once() {
    let (url, forge) = mock().await;
    forge.lock().unwrap().authored = vec![1];
    let hub = Github::new(&url, "token".into()).unwrap();
    let caught = Arc::new(Caught::default());
    let emit = Emitter::new(Source::new("forge", ""), caught.clone());
    let store = Store::open_in_memory().unwrap();
    let projects = vec!["org/app".to_owned()];

    poll(&store, &projects, &hub, &emit).await.unwrap();
    let first = caught.take();
    assert_eq!(
        first,
        [
            (
                "forge.pipeline_failed".into(),
                "forge:github/org/app/1:pipeline:abc123".into()
            ),
            (
                "forge.thread_opened".into(),
                "forge:github/org/app/1:thread:11".into()
            ),
            (
                "forge.returned".into(),
                "forge:github/org/app/1:returned:21".into()
            ),
            (
                "forge.review_requested".into(),
                "forge:github/org/app/2:review_requested:abc123".into()
            ),
        ]
    );
    poll(&store, &projects, &hub, &emit).await.unwrap();
    assert!(caught.take().is_empty(), "nothing new, no Event");

    {
        let mut f = forge.lock().unwrap();
        f.authored.clear();
        f.merged = true;
    }
    poll(&store, &projects, &hub, &emit).await.unwrap();
    assert_eq!(
        caught.take(),
        [(
            "forge.merge_request_merged".into(),
            "forge:github/org/app/1:merge_request_merged".into()
        )]
    );
}
