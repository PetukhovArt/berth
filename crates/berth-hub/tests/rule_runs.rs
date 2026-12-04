use berth_core::rules::decide::Recipient;
use berth_core::rules::parse_rule;
use berth_hub::client::{DispatchStep, HubClient, RuleDispatch};
use berth_hub::{serve, AdminChange, Hub};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

async fn dispatched(hub: &HubClient) -> Vec<RuleDispatch> {
    for _ in 0..100 {
        let rows = hub.rule_dispatch().await.unwrap();
        if !rows.is_empty() {
            return rows;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no prompt was dispatched within 10 s");
}

async fn posts(hub: &HubClient) -> Vec<String> {
    hub.read("ops", 0, None)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.content)
        .collect()
}

#[tokio::test]
async fn a_run_resumes_at_its_second_step_after_a_hub_restart_and_never_repeats_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("hub.db");
    let (hub, url) = start(&db).await;
    let (id, token) = HubClient::pair(&url, "ann").await.unwrap();
    HubClient::new(&url, "admin-secret")
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id,
            role: "member".into(),
        })
        .await
        .unwrap();
    let ann = HubClient::new(&url, &token).unwrap();
    let rule = format!(
        r#"v: 1
name: nightly
trigger:
  on: schedule.due
  source: {{ schedule: {{ at_ms: {} }} }}
reaction:
  steps:
    - post: {{ channel: ops, text: "fixing" }}
    - send_prompt: {{ to: {{ agent: agent-1 }}, text: "go" }}
"#,
        now_ms()
    );
    let ast = serde_json::to_value(parse_rule(&rule).unwrap()).unwrap();
    ann.publish_rule(&ast).await.unwrap();

    let before = dispatched(&ann).await;
    assert_eq!(posts(&ann).await, ["fixing"]);

    hub.task.abort();
    let _ = hub.task.await;
    let (_hub, url) = start(&db).await;
    let ann = HubClient::new(&url, &token).unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let after = dispatched(&ann).await;
    assert_eq!(after, before);
    let [one] = after.as_slice() else {
        panic!("{after:?}")
    };
    assert_eq!(
        one.step,
        DispatchStep::SendPrompt {
            to: Recipient::Agent("agent-1".into()),
            text: "go".into(),
        }
    );
    assert_eq!(posts(&ann).await, ["fixing"]);

    ann.rule_dispatch_done(&one.key, Ok(Some("agent-1")))
        .await
        .unwrap();
    assert!(ann.rule_dispatch().await.unwrap().is_empty());
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(posts(&ann).await, ["fixing"]);
}
