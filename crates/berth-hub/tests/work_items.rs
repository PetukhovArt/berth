use berth_core::rules::filter::RuleEvent;
use berth_core::rules::parse_rule;
use berth_core::watcher::Source;
use berth_hub::client::HubClient;
use berth_hub::{serve, AdminChange, Hub};
use serde_json::json;
use std::path::Path;
use std::time::Duration;

async fn start(db: &Path) -> (Hub, String) {
    let hub = serve(
        db,
        "127.0.0.1:0".parse().unwrap(),
        Some("admin-secret".into()),
        None,
    )
    .await
    .unwrap();
    let url = format!("http://{}", hub.addr);
    (hub, url)
}

async fn member(url: &str) -> String {
    let (id, token) = HubClient::pair(url, "ann").await.unwrap();
    HubClient::new(url, "admin-secret")
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id,
            role: "member".into(),
        })
        .await
        .unwrap();
    token
}

async fn publish(hub: &HubClient, yaml: &str) {
    let ast = serde_json::to_value(parse_rule(yaml).unwrap()).unwrap();
    hub.publish_rule(&ast).await.unwrap();
}

fn about(id: &str, key: &str) -> RuleEvent {
    RuleEvent {
        id: id.into(),
        source: Source::new("app", "factory"),
        at_ms: 1,
        kind: "app.called".into(),
        payload: json!({ "key": key }),
    }
}

async fn state(hub: &HubClient, key: &str) -> String {
    hub.work_item(key).await.unwrap().item.state
}

async fn kinds(hub: &HubClient, key: &str) -> Vec<String> {
    let log = hub.work_item(key).await.unwrap().log;
    log.into_iter().map(|e| e.kind).collect()
}

async fn reaches(hub: &HubClient, key: &str, want: &str) {
    for _ in 0..100 {
        if state(hub, key).await == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("Work Item {key} never reached {want}");
}

const TRIAGE: &str = r#"v: 1
name: triage
trigger:
  on: app.called
  work_item: "{{payload.key}}"
  filter: { eq: [work_item.state, new] }
reaction:
  steps:
    - transition: { from: new, to: triage }
    - wait: { for: 3s }
    - transition: { from: triage, to: plan }
"#;

const ON_TRIAGE: &str = r#"v: 1
name: on triage
trigger:
  on: app.called
  work_item: "{{payload.key}}"
  filter: { eq: [work_item.state, triage] }
reaction:
  steps:
    - post: { channel: ops, text: "triage {{work_item.key}}" }
"#;

const ON_PLAN: &str = r#"v: 1
name: on plan
trigger:
  on: app.called
  work_item: "{{payload.key}}"
  filter: { eq: [work_item.state, plan] }
reaction:
  steps:
    - post: { channel: ops, text: "plan {{work_item.key}}" }
"#;

#[tokio::test]
async fn a_work_item_moves_by_its_rules_holds_one_live_run_and_keeps_its_state_over_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("hub.db");
    let (hub, url) = start(&db).await;
    let token = member(&url).await;
    let ann = HubClient::new(&url, &token).unwrap();
    for rule in [TRIAGE, ON_TRIAGE, ON_PLAN] {
        publish(&ann, rule).await;
    }

    assert_eq!(ann.rule_inbound(&about("e1", "K-1")).await.unwrap(), 1);
    assert_eq!(state(&ann, "K-1").await, "triage");
    assert_eq!(
        kinds(&ann, "K-1").await,
        ["created", "run_started", "moved"]
    );

    assert_eq!(ann.rule_inbound(&about("e2", "K-1")).await.unwrap(), 0);
    assert_eq!(kinds(&ann, "K-1").await.last().unwrap(), "run_refused");
    let live = ann.work_item("K-1").await.unwrap().item.live_run;
    assert!(live.is_some());

    hub.task.abort();
    let _ = hub.task.await;
    let (_hub, url) = start(&db).await;
    let ann = HubClient::new(&url, &token).unwrap();
    reaches(&ann, "K-1", "plan").await;
    for _ in 0..50 {
        if ann.work_item("K-1").await.unwrap().item.live_run.is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    assert_eq!(ann.rule_inbound(&about("e3", "K-1")).await.unwrap(), 1);
    let posts: Vec<String> = ann
        .read("ops", 0, None)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.content)
        .collect();
    assert_eq!(posts, ["plan K-1"]);
}

#[tokio::test]
async fn of_two_transitions_from_one_state_the_second_is_refused_and_logged() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let ann = HubClient::new(&url, &member(&url).await).unwrap();
    publish(
        &ann,
        r#"v: 1
name: race
trigger: { on: app.called, work_item: "{{payload.key}}" }
reaction:
  steps:
    - transition: { from: new, to: triage }
    - transition: { from: new, to: done }
"#,
    )
    .await;

    assert_eq!(ann.rule_inbound(&about("e1", "K-2")).await.unwrap(), 1);
    let item = ann.work_item("K-2").await.unwrap();
    assert_eq!(item.item.state, "triage");
    assert_eq!(item.item.live_run, None);
    let [.., refused, failed] = item.log.as_slice() else {
        panic!("the log holds too few entries: {:?}", item.log);
    };
    assert_eq!(failed.kind, "run_failed");
    assert_eq!(refused.kind, "refused");
    assert_eq!(
        (refused.from.as_deref(), refused.to.as_deref()),
        (Some("new"), Some("done"))
    );
    assert_eq!(refused.detail["state"], "triage");
    let posts = ann.read("K-2", 0, None).await.unwrap();
    let told = posts.iter().find(|p| p.content.contains("factory retry"));
    assert!(told.expect("the failure post").has_tag(berth_hub::RULE_TAG));
}

#[tokio::test]
async fn a_closed_issue_stops_the_live_run_of_its_work_item() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let ann = HubClient::new(&url, &member(&url).await).unwrap();
    publish(&ann, &TRIAGE.replace("3s", "1h")).await;
    publish(
        &ann,
        r#"v: 1
name: closed
trigger:
  on: tracker.issue_closed
  work_item: "{{payload.issue.key}}"
reaction:
  steps:
    - transition: { from: triage, to: closed }
"#,
    )
    .await;

    assert_eq!(
        ann.rule_inbound(&about("e1", "org/app#1")).await.unwrap(),
        1
    );
    let live = ann.work_item("org/app#1").await.unwrap().item.live_run;
    assert!(live.is_some());
    let closed = RuleEvent {
        id: "org/app#1:tracker.issue_closed@2026-12-03T00:00:00Z".into(),
        source: Source::new("tracker", ""),
        at_ms: 2,
        kind: "tracker.issue_closed".into(),
        payload: json!({ "workspace": "w", "issue": { "key": "org/app#1" } }),
    };
    assert_eq!(ann.rule_inbound(&closed).await.unwrap(), 1);
    reaches(&ann, "org/app#1", "closed").await;
    let item = ann.work_item("org/app#1").await.unwrap();
    assert_ne!(item.item.live_run, live);
    assert!(item
        .log
        .iter()
        .any(|e| e.kind == "run_stopped" && e.run == live));
}

#[tokio::test]
async fn a_work_item_whose_run_asks_the_owner_is_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let ann = HubClient::new(&url, &member(&url).await).unwrap();
    publish(
        &ann,
        r#"v: 1
name: blocked
trigger:
  on: app.called
  work_item: "{{payload.key}}"
reaction:
  steps:
    - transition: { from: new, to: blocked }
    - ask: { id: unblock, text: "unblock?", options: [retry, close] }
"#,
    )
    .await;

    assert_eq!(ann.rule_inbound(&about("e1", "K-9")).await.unwrap(), 1);

    let items = ann.work_items().await.unwrap();
    assert_eq!(items.len(), 1);
    assert!(items[0].waiting, "{items:?}");
}

#[tokio::test]
async fn the_factory_view_lists_the_waiting_work_item_and_the_dashboard_copy_refuses_writes() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let ann = HubClient::new(&url, &member(&url).await).unwrap();
    publish(
        &ann,
        r#"v: 1
name: blocked
trigger:
  on: app.called
  work_item: "{{payload.key}}"
reaction:
  steps:
    - transition: { from: new, to: blocked }
    - ask: { id: unblock, text: "unblock?", options: [retry, close] }
"#,
    )
    .await;
    assert_eq!(ann.rule_inbound(&about("e1", "K-9")).await.unwrap(), 1);

    let view = ann.factory().await.unwrap();
    assert_eq!(view.items.len(), 1);
    assert!(view.items[0].item.waiting, "{view:?}");
    assert_eq!(view.items[0].item.state, "blocked");
    assert_eq!(view.items[0].moves["new"]["blocked"], 1);

    let copy = dir.path().join("hub.factory.db");
    for _ in 0..50 {
        if copy.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let db = rusqlite::Connection::open(&copy).unwrap();
    let contract: String = db
        .query_row("SELECT value FROM meta WHERE key = 'contract'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(contract, "1");
    let wrote = db.execute("DELETE FROM meta", []);
    assert!(wrote.is_err(), "the dashboard copy took a write");
}
