use berth_core::rules::filter::RuleEvent;
use berth_core::rules::parse_rule;
use berth_core::watcher::Source;
use berth_hub::client::HubClient;
use berth_hub::{serve, AdminChange, MachineRegistration, QueuedWork, WorkDone};
use serde_json::{json, Value};
use std::time::Duration;

const LOADED: &str = "mc-loaded00001";
const ROOMY: &str = "mc-roomy000001";

async fn register(ann: &HubClient, id: &str, name: &str, load: Value, semaphores: Value) {
    ann.register_machine(&MachineRegistration {
        id: id.into(),
        name: name.into(),
        labels: vec!["os:linux".into(), "isolation:host".into()],
        facts: json!({
            "capacity": { "max": 4, "running": 0 },
            "load": load,
            "semaphores": semaphores,
        }),
        accepts: vec!["own".into()],
    })
    .await
    .unwrap();
}

fn load(free_mb: u64, cpu: u8) -> Value {
    json!({ "memory_free_mb": free_mb, "memory_total_mb": 32000, "cpu_percent": cpu })
}

async fn setup(dir: &std::path::Path) -> HubClient {
    let hub = serve(
        &dir.join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Some("admin-secret".into()),
        None,
    )
    .await
    .unwrap();
    let url = format!("http://{}", hub.addr);
    std::mem::forget(hub);
    let (id, token) = HubClient::pair(&url, "ann").await.unwrap();
    HubClient::new(&url, "admin-secret")
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id,
            role: "admin".into(),
        })
        .await
        .unwrap();
    let ann = HubClient::new(&url, &token).unwrap();
    let project = ann
        .resolve_projects(&["git@example.com:org/app.git".into()])
        .await
        .unwrap()[0]
        .project
        .clone()
        .unwrap();
    register(&ann, LOADED, "loaded-box", load(400, 20), json!({})).await;
    register(
        &ann,
        ROOMY,
        "roomy-box",
        load(16000, 10),
        json!({ "cargo": 1 }),
    )
    .await;
    let rule = format!(
        r#"v: 1
name: build
trigger:
  on: app.called
  work_item: "{{{{payload.key}}}}"
reaction:
  steps:
    - run_agent:
        project: {project}
        prompt: "build {{{{work_item.key}}}}"
        semaphores: [cargo]
"#
    );
    let ast = serde_json::to_value(parse_rule(&rule).unwrap()).unwrap();
    ann.publish_rule(&ast).await.unwrap();
    ann
}

fn about(key: &str) -> RuleEvent {
    RuleEvent {
        id: format!("e-{key}"),
        source: Source::new("app", "factory"),
        at_ms: 1,
        kind: "app.called".into(),
        payload: json!({ "key": key }),
    }
}

async fn work_on(ann: &HubClient, machine: &str) -> Vec<QueuedWork> {
    ann.machine_work(machine).await.unwrap()
}

async fn waiting_for(ann: &HubClient, key: &str) -> Option<String> {
    for _ in 0..60 {
        let item = ann.work_item(key).await.unwrap().item;
        if let Some(why) = item.waiting_for {
            assert!(item.waiting);
            return Some(why);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

#[tokio::test]
async fn placement_skips_a_loaded_machine_and_a_run_waits_for_a_permit() {
    let dir = tempfile::tempdir().unwrap();
    let ann = setup(dir.path()).await;

    ann.rule_inbound(&about("K-1")).await.unwrap();
    let mut first = Vec::new();
    for _ in 0..60 {
        first = work_on(&ann, ROOMY).await;
        if !first.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(first.len(), 1, "the run went to the Machine with room");
    assert!(work_on(&ann, LOADED).await.is_empty());

    ann.rule_inbound(&about("K-2")).await.unwrap();
    let why = waiting_for(&ann, "K-2")
        .await
        .expect("K-2 waits for a permit");
    assert!(why.contains("`cargo` permits taken"), "{why}");
    assert!(why.contains("400 MB of memory free"), "{why}");
    assert_eq!(work_on(&ann, ROOMY).await.len(), 1);

    ann.machine_work_done(&WorkDone {
        id: first[0].id.clone(),
        agent: Some("agent-1".into()),
        ..WorkDone::default()
    })
    .await
    .unwrap();
    let mut second = Vec::new();
    for _ in 0..60 {
        second = work_on(&ann, ROOMY).await;
        if !second.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(second.len(), 1, "K-2 runs once the permit is free");
    assert_ne!(second[0].id, first[0].id);

    register(&ann, ROOMY, "roomy-box", load(16000, 99), json!({})).await;
    ann.rule_inbound(&about("K-3")).await.unwrap();
    let why = waiting_for(&ann, "K-3")
        .await
        .expect("every Machine is loaded: K-3 waits");
    assert!(why.contains("is 99% busy"), "{why}");
}

async fn register_reaching(ann: &HubClient, id: &str, reaches: Value) -> Vec<String> {
    ann.register_machine(&MachineRegistration {
        id: id.into(),
        name: format!("box-{id}"),
        labels: vec!["os:linux".into(), "isolation:host".into()],
        facts: json!({
            "capacity": { "max": 4, "running": 0 },
            "load": load(16000, 10),
            "reaches": reaches,
        }),
        accepts: vec!["own".into()],
    })
    .await
    .unwrap()
    .probe
}

#[tokio::test]
async fn a_run_goes_only_to_a_machine_that_reaches_the_project_host() {
    let dir = tempfile::tempdir().unwrap();
    let ann = setup(dir.path()).await;
    let off_vpn = json!({ "example.com:443": false });

    let probe = register_reaching(&ann, LOADED, off_vpn.clone()).await;
    assert_eq!(
        probe,
        vec!["example.com:443".to_owned()],
        "the hub asks for the Project's host"
    );
    register_reaching(&ann, ROOMY, off_vpn).await;

    ann.rule_inbound(&about("K-1")).await.unwrap();
    let why = waiting_for(&ann, "K-1")
        .await
        .expect("no Machine reaches the host: K-1 waits");
    assert!(why.contains("does not reach example.com:443"), "{why}");

    register_reaching(&ann, ROOMY, json!({ "example.com:443": true })).await;
    let mut placed = Vec::new();
    for _ in 0..60 {
        placed = work_on(&ann, ROOMY).await;
        if !placed.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(placed.len(), 1, "K-1 runs on the Machine on the VPN");
    assert!(work_on(&ann, LOADED).await.is_empty());
}
