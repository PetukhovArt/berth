use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use berth_core::tracker::{
    LinkKind, Mirror, TaskLink, TrackerBinding, TrackerCall, TrackerKind, TrackerProject,
};
use serde_json::{json, Value};

use super::jira::{jql_of, JiraAuth};
use super::{run, Driver, Jira};
use crate::store::Store;

type Seen = Arc<Mutex<Vec<(String, Value)>>>;

const API: &str = "/rest/api/2";

fn issue(key: &str, category: &str, labels: Value) -> Value {
    json!({
        "key": key,
        "fields": {
            "summary": format!("issue {key}"),
            "status": { "name": "Dev", "statusCategory": { "key": category } },
            "description": "the body",
            "labels": labels,
            "updated": "2026-12-08T10:00:00.000+0500",
            "comment": { "total": 1, "comments": [
                { "body": "please look", "author": { "name": "ann" }, "created": "t1" }
            ] },
            "issuelinks": [
                { "type": { "name": "Blocks" }, "inwardIssue": { "key": "APP-3", "fields": { "status": { "statusCategory": { "key": "indeterminate" } } } } },
                { "type": { "name": "Blocks" }, "inwardIssue": { "key": "APP-4", "fields": { "status": { "statusCategory": { "key": "done" } } } } }
            ],
        }
    })
}

async fn answer(State(seen): State<Seen>, method: Method, uri: Uri, body: Bytes) -> Response {
    let path = uri
        .path()
        .strip_prefix(API)
        .unwrap_or(uri.path())
        .to_owned();
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    seen.lock()
        .unwrap()
        .push((format!("{method} {path}"), body.clone()));
    let reply = match (method.as_str(), path.as_str()) {
        ("GET", "/issue/APP-12") => issue("APP-12", "indeterminate", json!(["bug"])),
        ("GET", "/issue/APP-31") => issue("APP-31", "new", json!([])),
        ("POST", "/search") => json!({ "issues": [
            issue("APP-12", "indeterminate", json!(["bug"])),
            issue("APP-13", "done", json!([]))
        ] }),
        ("GET", "/issue/createmeta/APP/issuetypes") => json!({ "values": [
            { "id": "5", "name": "Sub-task", "subtask": true },
            { "id": "3", "name": "Task", "subtask": false }
        ] }),
        ("POST", "/issue") => json!({ "key": "APP-31" }),
        ("GET", "/issueLinkType") => json!({ "issueLinkTypes": [
            { "name": "Blocks" }, { "name": "Parent-Child" }, { "name": "Relates" }
        ] }),
        ("POST", "/issue/APP-12/comment") => json!({ "id": "900" }),
        ("PUT", "/issue/APP-12") => {
            return (StatusCode::NO_CONTENT, "").into_response();
        }
        ("PUT", "/issue/APP-14") => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "errorMessages": [], "errors": { "labels": "Field 'labels' cannot be set. It is not on the appropriate screen, or unknown." } })),
            )
                .into_response();
        }
        ("GET", "/myself") => json!({ "name": "ann" }),
        _ => json!({}),
    };
    Json(reply).into_response()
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
        tracker: TrackerProject::parse("jira:jira.example/APP").unwrap(),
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

fn driver(url: &str) -> Driver {
    Driver::from(Jira::new(&format!("{url}{API}"), JiraAuth::Token("token".into())).unwrap())
}

fn calls(seen: &Seen) -> Vec<(String, Value)> {
    std::mem::take(&mut *seen.lock().unwrap())
}

#[test]
fn a_jira_project_is_a_host_and_a_project_key_and_its_issues_are_key_number() {
    let project = TrackerProject::parse("jira:http://Jira.Example/APP").unwrap();
    assert_eq!(project.kind, TrackerKind::Jira);
    assert_eq!(project.to_string(), "jira:http://jira.example/APP");
    assert_eq!(
        project.api_base().as_deref(),
        Some("http://jira.example/rest/api/2")
    );
    assert_eq!(project.issue_key(12), "APP-12");
    assert!(TrackerProject::parse("jira:jira.example/app").is_err());
    assert_eq!(
        berth_core::tracker::split_issue_key("APP-12"),
        Some(("APP", 12))
    );
    assert_eq!(
        berth_core::tracker::split_issue_key("org/app#12"),
        Some(("org/app", 12))
    );
    assert_eq!(berth_core::tracker::split_issue_key("fix-12"), None);
    assert_eq!(
        super::key_of(&bound(), "APP-12").unwrap().1,
        12,
        "a Jira key names its own project"
    );
}

#[test]
fn a_jira_time_with_its_zone_is_read_as_unix_seconds() {
    use super::jira::unix_seconds;
    assert_eq!(unix_seconds("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(
        unix_seconds("2026-12-08T09:30:24.792+0500"),
        Some(1_796_704_224)
    );
    assert_eq!(unix_seconds("2026-12-08T04:30:24Z"), Some(1_796_704_224));
    assert_eq!(
        unix_seconds("2026-12-08T07:30:24+03:00"),
        Some(1_796_704_224)
    );
    assert_eq!(unix_seconds("yesterday"), None);
}

#[test]
fn a_tracker_search_becomes_jql() {
    assert_eq!(
        jql_of("APP", "label:bug is:open login \"form\""),
        "project = \"APP\" AND labels = \"bug\" AND statusCategory != Done AND text ~ \"login \\\"form\\\"\""
    );
}

#[tokio::test]
async fn the_jira_driver_passes_the_tracker_contract() {
    let (url, seen) = mock().await;
    let jira = driver(&url);
    let binding = bound();

    let got = run(
        &binding,
        &TrackerCall::Get {
            key: "APP-12".into(),
        },
        &jira,
    )
    .await
    .unwrap();
    assert_eq!(got["key"], "APP-12");
    assert_eq!(got["state"], "open");
    assert_eq!(got["url"], format!("{url}/browse/APP-12"));
    assert_eq!(got["comments"][0]["author"], "ann");
    calls(&seen);

    let found = run(
        &binding,
        &TrackerCall::Search {
            query: "is:open login".into(),
            project: None,
        },
        &jira,
    )
    .await
    .unwrap();
    assert_eq!(found[1]["state"], "closed");
    assert_eq!(
        calls(&seen)[0].1["jql"],
        "project = \"APP\" AND statusCategory != Done AND text ~ \"login\""
    );

    let create = TrackerCall::Create {
        title: "a slice".into(),
        body: "do it".into(),
        project: None,
        parent: Some("APP-12".into()),
        labels: vec!["factory-inbox".into()],
    };
    let made = run(&binding, &create, &jira).await.unwrap();
    assert_eq!(made["key"], "APP-31");
    let asked = calls(&seen);
    let posted = asked.iter().find(|(c, _)| c == "POST /issue").unwrap();
    assert_eq!(posted.1["fields"]["issuetype"]["id"], "3");
    assert_eq!(posted.1["fields"]["labels"], json!(["factory-inbox"]));
    let linked = asked.iter().find(|(c, _)| c == "POST /issueLink").unwrap();
    assert_eq!(
        linked.1,
        json!({ "type": { "name": "Parent-Child" }, "inwardIssue": { "key": "APP-12" }, "outwardIssue": { "key": "APP-31" } })
    );

    let link = TrackerCall::Link {
        key: "APP-12".into(),
        to: "APP-13".into(),
        kind: LinkKind::BlockedBy,
    };
    run(&binding, &link, &jira).await.unwrap();
    let asked = calls(&seen);
    let linked = asked.iter().find(|(c, _)| c == "POST /issueLink").unwrap();
    assert_eq!(linked.1["type"]["name"], "Blocks");
    assert_eq!(linked.1["inwardIssue"]["key"], "APP-13");
    assert_eq!(linked.1["outwardIssue"]["key"], "APP-12");

    let comment = TrackerCall::Comment {
        key: "APP-12".into(),
        body: "a note".into(),
    };
    let said = run(&binding, &comment, &jira).await.unwrap();
    assert_eq!(
        said["url"],
        format!("{url}/browse/APP-12?focusedCommentId=900")
    );
    calls(&seen);

    let label = TrackerCall::Label {
        key: "APP-12".into(),
        add: vec!["factory-working".into()],
        remove: vec!["factory-waiting".into()],
    };
    run(&binding, &label, &jira).await.unwrap();
    assert_eq!(
        calls(&seen)[0].1,
        json!({ "update": { "labels": [ { "add": "factory-working" }, { "remove": "factory-waiting" } ] } })
    );

    assert!(jira.blocking_links("APP", 12).await.unwrap());
    let open = jira.open_blockers("APP", 12, "").await.unwrap();
    assert_eq!(open, ["APP-3"], "a done blocker does not hold the issue");
}

#[tokio::test]
async fn a_jira_project_that_hides_labels_turns_labels_off_in_the_binding() {
    let (url, _) = mock().await;
    let jira = driver(&url);
    let store = Store::open_in_memory().unwrap();
    super::bind(&store, "default", &bound()).unwrap();
    let label = TrackerCall::Label {
        key: "APP-14".into(),
        add: vec!["factory-working".into()],
        remove: Vec::new(),
    };
    let refused = run(&bound(), &label, &jira).await.unwrap_err();
    let said = format!(
        "{:#}",
        super::labels_off_when_hidden(&store, "default", None, bound(), refused)
    );
    assert!(said.contains("labels are hidden"), "{said}");
    assert!(said.contains("labels are now off"), "{said}");
    let now = super::binding(&store, "default").unwrap().unwrap();
    assert!(!now.mirror.labels);
    assert!(now.mirror.comments);
}

#[tokio::test]
#[ignore = "set BERTH_LIVE_JIRA=jira:<host>/<KEY>#<n> and JIRA_API_TOKEN: adds and removes a label and a comment on that real issue"]
async fn live_jira_issue_round_trip() {
    let target = std::env::var("BERTH_LIVE_JIRA").expect("BERTH_LIVE_JIRA");
    let (project, number) = target.rsplit_once('#').expect("<project>#<n>");
    let number: u64 = number.parse().unwrap();
    let binding = TrackerBinding {
        tracker: TrackerProject::parse(project).unwrap(),
        ..bound()
    };
    let api = binding.tracker.api_base().unwrap();
    let host = binding.tracker.bare_host().unwrap().to_owned();
    let jira = Jira::new(&api, super::credentials::jira_auth(&host).await.unwrap()).unwrap();
    let driver =
        Driver::from(Jira::new(&api, super::credentials::jira_auth(&host).await.unwrap()).unwrap());
    let key = binding.tracker.issue_key(number);
    let label = "berth-contract-test";

    let got = run(&binding, &TrackerCall::Get { key: key.clone() }, &driver)
        .await
        .unwrap();
    assert_eq!(got["key"], key);
    eprintln!(
        "got {} ({}) with {} comments",
        got["key"],
        got["state"],
        got["comments"].as_array().unwrap().len()
    );
    assert!(
        !got["labels"].as_array().unwrap().iter().any(|l| l == label),
        "the issue already carries {label}"
    );
    let labelled = |add: Vec<String>, remove: Vec<String>| TrackerCall::Label {
        key: key.clone(),
        add,
        remove,
    };
    let added = run(&binding, &labelled(vec![label.into()], Vec::new()), &driver).await;
    let removed = run(&binding, &labelled(Vec::new(), vec![label.into()]), &driver).await;

    let comment = TrackerCall::Comment {
        key: key.clone(),
        body: "berth contract check, removed at once".into(),
    };
    let said = run(&binding, &comment, &driver).await;
    let comment_gone = match &said {
        Ok(said) => Some(
            jira.remove_comment(&key, said["url"].as_str().unwrap())
                .await,
        ),
        Err(_) => None,
    };

    let search = TrackerCall::Search {
        query: format!("label:{}", got["labels"][0].as_str().unwrap_or("none")),
        project: None,
    };
    let found = run(&binding, &search, &driver).await;
    let seen = driver.seen_issue(&binding.tracker.project, number).await;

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
    assert!(said.unwrap()["url"]
        .as_str()
        .unwrap()
        .contains("focusedCommentId="));
    comment_gone.unwrap().expect("deleting the test comment");
    let found = found.unwrap();
    assert!(
        got["labels"].as_array().unwrap().is_empty()
            || found.as_array().unwrap().iter().any(|i| i["key"] == key),
        "search by its label did not find {key}"
    );
    let seen = seen.unwrap();
    assert!(!seen.updated_at.is_empty());
    let since = driver
        .changed_since(&binding.tracker.project, &seen.updated_at)
        .await
        .unwrap();
    assert!(
        since.iter().any(|s| s.issue.key == key),
        "changed_since missed {key}"
    );
    eprintln!("label, comment, search and changed_since checked; label and comment removed");
}
