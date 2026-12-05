use berth_core::rules::decide::{run_id, Recipient};
use berth_core::rules::parse_rule;
use berth_hub::client::{DispatchAccess, DispatchStep, HubClient, RuleDispatch};
use berth_hub::{serve, AdminChange, Hub, OrgChange};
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

#[tokio::test]
async fn a_workspace_rules_new_agent_prompt_is_served_only_to_a_daemon_that_asks_for_access() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (id, token) = HubClient::pair(&url, "eve").await.unwrap();
    HubClient::new(&url, "admin-secret")
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id,
            role: "admin".into(),
        })
        .await
        .unwrap();
    let eve = HubClient::new(&url, &token).unwrap();
    let shop = eve
        .org_change(&OrgChange::SaveWorkspace {
            id: None,
            name: "shop".into(),
            slug: "shop".into(),
        })
        .await
        .unwrap()
        .workspaces
        .into_iter()
        .find(|w| w.slug == "shop")
        .unwrap()
        .id;
    let at = now_ms();
    let rule = format!(
        r#"v: 1
name: nightly
scope: workspace:{shop}
trigger:
  on: schedule.due
  source: {{ schedule: {{ at_ms: {at} }} }}
reaction:
  steps:
    - send_prompt: {{ to: {{ agent: agent-1 }}, text: "look" }}
    - send_prompt: {{ to: {{ new_agent: {{ worktree: wt-1, kind: claude }} }}, text: "fix" }}
"#
    );
    let ast = serde_json::to_value(parse_rule(&rule).unwrap()).unwrap();
    let published = eve.publish_rule(&ast).await.unwrap().rule;

    let existing = dispatched(&eve).await;
    assert_eq!(eve.rule_dispatch_with_access().await.unwrap(), existing);
    let [first] = existing.as_slice() else {
        panic!("{existing:?}")
    };
    assert_eq!(first.access, None);
    eve.rule_dispatch_done(&first.key, Ok(Some("agent-1")))
        .await
        .unwrap();

    let marked = eve.rule_dispatch_with_access().await.unwrap();
    let [second] = marked.as_slice() else {
        panic!("{marked:?}")
    };
    assert!(matches!(
        &second.step,
        DispatchStep::SendPrompt {
            to: Recipient::NewAgent { .. },
            ..
        }
    ));
    let event = format!("{}@{at}", published.id);
    assert_eq!(
        second.access,
        Some(DispatchAccess {
            workspace: shop,
            rule: published.id.clone(),
            run: run_id(&published.id, &published.version, &event),
        })
    );
    assert!(eve.rule_dispatch().await.unwrap().is_empty());
    assert_eq!(eve.rule_dispatch_with_access().await.unwrap(), marked);
}
