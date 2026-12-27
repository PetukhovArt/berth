use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::{Json, Router};
use berth_core::watcher::{BoxFuture, Dispatch, Emitter, Event, Source};
use serde_json::{json, Value};

use super::forge_watch_gitlab::poll;
use super::Gitlab;
use crate::store::Store;

#[derive(Default)]
struct Lab {
    open: bool,
    closed: bool,
    jobs_forbidden: bool,
    project_reads: usize,
}

type Shared = Arc<Mutex<Lab>>;

const MR: &str = "/projects/org%2Fapp/merge_requests/7";

async fn answer(State(lab): State<Shared>, uri: Uri) -> Result<Json<Value>, StatusCode> {
    let mut lab = lab.lock().unwrap();
    let open = lab.open;
    let path = uri.path();
    Ok(Json(match path {
        "/user" => json!({ "username": "ann" }),
        "/projects/org%2Fapp" => {
            lab.project_reads += 1;
            if open {
                json!({"id": 8, "path_with_namespace": "org/app", "default_branch": "trunk"})
            } else {
                Value::Null
            }
        }
        "/projects/org%2Fapp/merge_requests" if open => json!([{ "iid": 7 }]),
        "/projects/org%2Fapp/merge_requests" => json!([]),
        MR => json!({
            "iid": 7,
            "author": { "username": "ann" },
            "source_project_id": 8,
            "target_project_id": 8,
            "created_at": "2026-01-03T00:00:00Z",
            "merged_at": (!open && !lab.closed).then_some("2026-01-04T00:00:00Z"),
            "state": if open { "opened" } else if lab.closed { "closed" } else { "merged" },
            "source_branch": "factory/org/app#4",
            "target_branch": "main",
            "has_conflicts": false,
            "head_pipeline": { "id": 55, "status": "failed" },
        }),
        "/projects/org%2Fapp/pipelines/55/jobs" if lab.jobs_forbidden => {
            return Err(StatusCode::FORBIDDEN)
        }
        "/projects/org%2Fapp/pipelines/55/jobs" => json!([{ "name": "lint" }]),
        _ if path == format!("{MR}/discussions") => json!([
            { "id": "d1", "notes": [{ "resolvable": true, "resolved": false,
              "author": { "username": "bob" }, "body": "rename it",
              "position": { "new_path": "src/a.ts", "new_line": 3 } }] },
            { "id": "d2", "notes": [{ "resolvable": false, "author": { "username": "bob" }, "body": "ok" }] },
            { "id": "d3", "notes": [{ "resolvable": true, "resolved": false,
              "author": { "username": "ann" }, "body": "my own note" }] }
        ]),
        _ => json!({}),
    }))
}

async fn mock() -> (String, Shared) {
    let lab: Shared = Arc::default();
    lab.lock().unwrap().open = true;
    let app = Router::new().fallback(answer).with_state(lab.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, lab)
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
    fn take(&self) -> Vec<(String, Value)> {
        self.0
            .lock()
            .unwrap()
            .drain(..)
            .map(|e| {
                let payload = serde_json::to_value(&e.kind).unwrap();
                (e.kind.name().to_owned(), payload)
            })
            .collect()
    }
}

fn names(events: &[(String, Value)]) -> Vec<&str> {
    events.iter().map(|(name, _)| name.as_str()).collect()
}

#[tokio::test]
async fn only_this_hosts_observed_requests_survive_a_denied_jobs_read() {
    let (url, lab) = mock().await;
    let gitlab = Gitlab::new(&url, "token".into()).unwrap();
    let project = berth_core::tracker::TrackerProject::parse("gitlab:example.com/org/app").unwrap();
    let caught = Arc::new(Caught::default());
    let emit = Emitter::new(Source::new("forge", ""), caught.clone());
    let store = Store::open_in_memory().unwrap();
    store
        .conn()
        .execute(
            "INSERT INTO forge_merge_requests (key,project,number,memory)
         VALUES ('gitlab/org/app/7','org/app',7,'{}')",
            [],
        )
        .unwrap();
    lab.lock().unwrap().open = false;
    poll(&store, &project, &gitlab, None, &emit).await.unwrap();
    assert!(caught.take().is_empty(), "a hostless record proves nothing");
    lab.lock().unwrap().open = true;
    lab.lock().unwrap().jobs_forbidden = true;
    poll(&store, &project, &gitlab, None, &emit).await.unwrap();
    assert!(caught.take().is_empty());
    lab.lock().unwrap().open = false;
    poll(&store, &project, &gitlab, None, &emit).await.unwrap();
    assert_eq!(names(&caught.take()), ["forge.merge_request_merged"]);
}

#[tokio::test]
async fn closing_a_request_cannot_forget_a_merge_on_another_host() {
    let (url_a, a) = mock().await;
    let (url_b, b) = mock().await;
    let lab_a = Gitlab::new(&url_a, "token".into()).unwrap();
    let lab_b = Gitlab::new(&url_b, "token".into()).unwrap();
    let project_a = berth_core::tracker::TrackerProject::parse("gitlab:a.example/org/app").unwrap();
    let project_b = berth_core::tracker::TrackerProject::parse("gitlab:b.example/org/app").unwrap();
    let caught = Arc::new(Caught::default());
    let emit = Emitter::new(Source::new("forge", ""), caught.clone());
    let store = Store::open_in_memory().unwrap();
    poll(&store, &project_a, &lab_a, None, &emit).await.unwrap();
    poll(&store, &project_b, &lab_b, None, &emit).await.unwrap();
    caught.take();
    a.lock().unwrap().open = false;
    a.lock().unwrap().closed = true;
    poll(&store, &project_a, &lab_a, None, &emit).await.unwrap();
    assert!(caught.take().is_empty());
    b.lock().unwrap().open = false;
    poll(&store, &project_b, &lab_b, None, &emit).await.unwrap();
    assert_eq!(names(&caught.take()), ["forge.merge_request_merged"]);
}

#[tokio::test]
async fn the_owners_gitlab_merge_requests_become_events_with_their_work_item() {
    let (url, lab) = mock().await;
    let gitlab = Gitlab::new(&url, "token".into()).unwrap();
    let caught = Arc::new(Caught::default());
    let emit = Emitter::new(Source::new("forge", ""), caught.clone());
    let store = Store::open_in_memory().unwrap();
    let project = berth_core::tracker::TrackerProject::parse("gitlab:example.com/org/app").unwrap();
    let waiting = json!([{ "iid": 7, "returned": false, "rounds": 0 }]);

    poll(&store, &project, &gitlab, Some(&waiting), &emit)
        .await
        .unwrap();
    let first = caught.take();
    assert_eq!(lab.lock().unwrap().project_reads, 1);
    assert_eq!(
        names(&first),
        ["forge.pipeline_failed", "forge.thread_opened"],
        "{first:?}"
    );
    let failed = serde_json::to_string(&first[0].1).unwrap();
    assert!(failed.contains("lint"), "{failed}");
    let thread = serde_json::to_string(&first[1].1).unwrap();
    assert!(
        thread.contains("d1") && thread.contains("src/a.ts"),
        "{thread}"
    );

    poll(&store, &project, &gitlab, Some(&waiting), &emit)
        .await
        .unwrap();
    assert!(caught.take().is_empty(), "nothing new, no Event");

    let returned = json!([{ "iid": 7, "returned": true, "rounds": 1, "refs": "APP-4" }]);
    poll(&store, &project, &gitlab, Some(&returned), &emit)
        .await
        .unwrap();
    let back = caught.take();
    assert_eq!(names(&back), ["forge.returned"]);
    let payload = serde_json::to_string(&back[0].1).unwrap();
    assert!(payload.contains("\"work_item\":\"org/app#4\""), "{payload}");
    poll(&store, &project, &gitlab, Some(&returned), &emit)
        .await
        .unwrap();
    assert!(caught.take().is_empty(), "one Event per round");

    poll(&store, &project, &gitlab, None, &emit).await.unwrap();
    assert!(caught.take().is_empty(), "no review process, no return");

    lab.lock().unwrap().open = false;
    let before = lab.lock().unwrap().project_reads;
    poll(&store, &project, &gitlab, None, &emit).await.unwrap();
    assert_eq!(lab.lock().unwrap().project_reads, before + 1);
    let merged = caught.take();
    assert_eq!(names(&merged), ["forge.merge_request_merged"]);
    let payload = serde_json::to_string(&merged[0].1).unwrap();
    assert!(payload.contains("\"work_item\":\"org/app#4\""), "{payload}");
}
