use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{Method, Uri};
use axum::{Json, Router};
use berth_core::tracker::{
    LinkKind, Mirror, TaskLink, TrackerBinding, TrackerCall, TrackerKind, TrackerProject,
};
use serde_json::{json, Value};

use super::{run, Driver, Gitlab};

type Seen = Arc<Mutex<Vec<(String, Value)>>>;

const APP: &str = "/projects/org%2Fapp";

fn issue(iid: u64, state: &str) -> Value {
    json!({
        "iid": iid,
        "title": format!("issue {iid}"),
        "state": state,
        "description": "the body",
        "web_url": format!("https://git.example/org/app/-/issues/{iid}"),
        "labels": ["bug"],
        "user_notes_count": 1,
        "updated_at": "2026-12-08T10:00:00Z",
    })
}

async fn answer(State(seen): State<Seen>, method: Method, uri: Uri, body: Bytes) -> Json<Value> {
    let path = uri.path().to_owned();
    let call = match uri.query() {
        Some(query) => format!("{method} {path}?{query}"),
        None => format!("{method} {path}"),
    };
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    seen.lock().unwrap().push((call, body.clone()));
    let tail = path.strip_prefix(APP).unwrap_or(&path);
    Json(match (method.as_str(), tail) {
        ("GET", "/issues/12") => issue(12, "opened"),
        ("GET", "/issues/12/notes") => json!([
            { "body": "please look", "author": { "username": "ann" }, "created_at": "t1", "system": false },
            { "body": "added ~bug label", "author": { "username": "ann" }, "created_at": "t2", "system": true },
        ]),
        ("GET", "/issues") => json!([issue(12, "opened"), issue(13, "closed")]),
        ("POST", "/issues") => issue(31, "opened"),
        ("POST", "/issues/12/notes") => json!({ "id": 9 }),
        ("PUT", "/issues/12") => {
            let mut now = issue(12, "opened");
            now["labels"] = json!(["bug", body["add_labels"]]);
            now
        }
        ("GET", "/user") => json!({ "username": "ann" }),
        _ => json!({}),
    })
}

async fn mock() -> (String, Seen) {
    let seen: Seen = Arc::default();
    let app = Router::new().fallback(answer).with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, seen)
}

fn bound() -> TrackerBinding {
    TrackerBinding {
        tracker: TrackerProject::parse("gitlab:git.example/org/app").unwrap(),
        forges: Vec::new(),
        link: TaskLink::KeyInBranch,
        mirror: Mirror {
            labels: true,
            comments: true,
        },
        allow: Vec::new(),
        label: None,
    }
}

fn calls(seen: &Seen) -> Vec<(String, Value)> {
    std::mem::take(&mut *seen.lock().unwrap())
}

#[test]
fn a_gitlab_project_names_its_host_and_its_full_path() {
    let project = TrackerProject::parse("gitlab:Git.Example/org/sub/app").unwrap();
    assert_eq!(project.kind, TrackerKind::Gitlab);
    assert_eq!(project.host.as_deref(), Some("git.example"));
    assert_eq!(project.project, "org/sub/app");
    assert_eq!(project.to_string(), "gitlab:git.example/org/sub/app");
    assert!(TrackerProject::parse("gitlab:git.example/app").is_err());
    assert_eq!(
        project.api_base().as_deref(),
        Some("https://git.example/api/v4")
    );
    let plain = TrackerProject::parse("gitlab:http://git.example/org/app").unwrap();
    assert_eq!(plain.to_string(), "gitlab:http://git.example/org/app");
    assert_eq!(
        plain.api_base().as_deref(),
        Some("http://git.example/api/v4")
    );
    assert_eq!(plain.bare_host(), Some("git.example"));
    assert!(TrackerProject::parse("github:http://org/app").is_err());
    assert_eq!(
        bound().tracker.in_project("org/lib").to_string(),
        "gitlab:git.example/org/lib"
    );
}

#[tokio::test]
async fn the_gitlab_driver_passes_the_tracker_contract() {
    let (url, seen) = mock().await;
    let lab = Driver::from(Gitlab::new(&url, "token".into()).unwrap());
    let binding = bound();

    let got = run(&binding, &TrackerCall::Get { key: "#12".into() }, &lab)
        .await
        .unwrap();
    assert_eq!(got["key"], "org/app#12");
    assert_eq!(got["state"], "open");
    assert_eq!(
        got["comments"].as_array().unwrap().len(),
        1,
        "system notes are not comments"
    );
    assert_eq!(got["comments"][0]["author"], "ann");
    calls(&seen);

    let search = TrackerCall::Search {
        query: "label:bug is:open login form".into(),
        project: None,
    };
    let found = run(&binding, &search, &lab).await.unwrap();
    assert_eq!(found.as_array().unwrap().len(), 2);
    assert_eq!(found[1]["state"], "closed");
    assert_eq!(
        calls(&seen)[0].0,
        format!("GET {APP}/issues?per_page=50&state=opened&labels=bug&search=login+form")
    );

    let create = TrackerCall::Create {
        title: "a slice".into(),
        body: "do it".into(),
        project: None,
        parent: Some("#12".into()),
        labels: vec!["factory-inbox".into()],
    };
    let made = run(&binding, &create, &lab).await.unwrap();
    assert_eq!(made["key"], "org/app#31");
    let asked = calls(&seen);
    assert_eq!(asked[0].0, format!("POST {APP}/issues"));
    assert_eq!(asked[0].1["description"], "do it");
    assert_eq!(asked[0].1["labels"], "factory-inbox");
    assert_eq!(asked[1].0, format!("POST {APP}/issues/12/links"));
    assert_eq!(
        asked[1].1,
        json!({ "target_project_id": "org/app", "target_issue_iid": 31, "link_type": "relates_to" })
    );

    let link = TrackerCall::Link {
        key: "#12".into(),
        to: "#13".into(),
        kind: LinkKind::BlockedBy,
    };
    run(&binding, &link, &lab).await.unwrap();
    assert_eq!(calls(&seen)[0].1["link_type"], "is_blocked_by");

    let comment = TrackerCall::Comment {
        key: "#12".into(),
        body: "a note".into(),
    };
    let said = run(&binding, &comment, &lab).await.unwrap();
    assert_eq!(
        said["url"],
        "https://git.example/org/app/-/issues/12#note_9"
    );
    assert!(calls(&seen)[0].1["body"]
        .as_str()
        .unwrap()
        .starts_with("a note"));

    let label = TrackerCall::Label {
        key: "#12".into(),
        add: vec!["factory-working".into()],
        remove: vec!["factory-waiting".into()],
    };
    let labels = run(&binding, &label, &lab).await.unwrap();
    assert_eq!(labels["labels"], json!(["bug", "factory-working"]));
    let asked = calls(&seen);
    assert_eq!(asked[0].0, format!("PUT {APP}/issues/12"));
    assert_eq!(
        asked[0].1,
        json!({ "add_labels": "factory-working", "remove_labels": "factory-waiting" })
    );
}

#[tokio::test]
async fn the_gitlab_driver_reads_what_the_tracker_watcher_needs() {
    let (url, seen) = mock().await;
    let lab = Driver::from(Gitlab::new(&url, "token".into()).unwrap());
    assert_eq!(lab.login().await.unwrap(), "ann");
    let handed = lab.labeled("org/app", "factory-inbox").await.unwrap();
    assert_eq!(handed[0].issue.key, "org/app#12");
    assert_eq!(handed[0].comments, 1);
    assert_eq!(handed[0].updated_at, "2026-12-08T10:00:00Z");
    lab.changed_since("org/app", "2026-12-08T09:00:00Z")
        .await
        .unwrap();
    assert!(!lab.blocking_links("org/app", 12).await.unwrap());
    let asked: Vec<String> = calls(&seen).into_iter().map(|(call, _)| call).collect();
    assert_eq!(
        asked[1..],
        [
            format!("GET {APP}/issues?labels=factory-inbox&state=opened&per_page=100"),
            format!(
                "GET {APP}/issues?updated_after=2026-12-08T09%3A00%3A00Z&state=all&per_page=100"
            ),
        ]
    );
}

#[tokio::test]
#[ignore = "set BERTH_LIVE_GITLAB=gitlab:<host>/<path>#<iid>: adds and removes a label and a comment on that real issue"]
async fn live_gitlab_issue_round_trip() {
    let target = std::env::var("BERTH_LIVE_GITLAB").expect("BERTH_LIVE_GITLAB");
    let (project, number) = target.rsplit_once('#').expect("<project>#<iid>");
    let number: u64 = number.parse().unwrap();
    let binding = TrackerBinding {
        tracker: TrackerProject::parse(project).unwrap(),
        ..bound()
    };
    let path = binding.tracker.project.clone();
    let lab = super::gitlab_of(&binding.tracker).await.unwrap();
    let driver = Driver::from(super::gitlab_of(&binding.tracker).await.unwrap());
    let key = format!("#{number}");
    let label = "berth-contract-test";

    let got = run(&binding, &TrackerCall::Get { key: key.clone() }, &driver)
        .await
        .unwrap();
    assert_eq!(got["key"], format!("{path}#{number}"));
    let title_word = got["title"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .max_by_key(|w| w.chars().count())
        .unwrap()
        .to_owned();
    eprintln!(
        "got {} with {} comments",
        got["key"],
        got["comments"].as_array().unwrap().len()
    );
    assert!(
        !got["labels"].as_array().unwrap().iter().any(|l| l == label),
        "the issue already carries {label}"
    );

    let label_was_there = lab.has_label(&path, label).await;
    let labelled = |add: Vec<String>, remove: Vec<String>| TrackerCall::Label {
        key: key.clone(),
        add,
        remove,
    };
    let added = run(&binding, &labelled(vec![label.into()], Vec::new()), &driver).await;
    let removed = run(&binding, &labelled(Vec::new(), vec![label.into()]), &driver).await;
    let label_gone = match label_was_there {
        true => Ok(()),
        false => lab.remove_label(&path, label).await,
    };

    let comment = TrackerCall::Comment {
        key: key.clone(),
        body: "berth contract check, removed at once".into(),
    };
    let said = run(&binding, &comment, &driver).await;
    let note_gone = match &said {
        Ok(said) => Some(
            lab.remove_note(&path, number, said["url"].as_str().unwrap())
                .await,
        ),
        Err(_) => None,
    };

    let search = TrackerCall::Search {
        query: title_word.clone(),
        project: None,
    };
    let found = run(&binding, &search, &driver).await;

    assert!(added.unwrap()["labels"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l == label));
    assert!(!removed.unwrap()["labels"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l == label));
    label_gone.expect("deleting the test label");
    assert!(said.unwrap()["url"].as_str().unwrap().contains("#note_"));
    note_gone.unwrap().expect("deleting the test comment");
    assert!(
        found
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["key"] == got["key"]),
        "search for `{title_word}` did not find {}",
        got["key"]
    );
    eprintln!("label, comment and search checked; label and comment removed");
}
