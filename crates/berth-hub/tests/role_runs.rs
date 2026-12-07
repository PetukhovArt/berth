use berth_core::rules::filter::RuleEvent;
use berth_core::rules::parse_rule;
use berth_core::watcher::Source;
use berth_hub::client::HubClient;
use berth_hub::{
    serve, AdminChange, MachineRegistration, MachineWork, QueuedWork, RoleRun, WorkDone,
};
use serde_json::json;
use std::time::Duration;

const MACHINE: &str = "mc-annbox00001";

async fn setup(dir: &std::path::Path) -> (HubClient, String) {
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
    ann.register_machine(&MachineRegistration {
        id: MACHINE.into(),
        name: "ann-box".into(),
        labels: vec!["os:linux".into(), "isolation:host".into()],
        facts: json!({ "capacity": { "max": 4, "running": 0 } }),
        accepts: vec!["own".into()],
    })
    .await
    .unwrap();
    let rule = format!(
        r#"v: 1
name: triage
trigger:
  on: app.called
  work_item: "{{{{payload.key}}}}"
  filter: {{ in: [work_item.state, [new, review]] }}
reaction:
  steps:
    - run_agent:
        id: triage
        project: {project}
        prompt: "triage {{{{work_item.key}}}}"
        role: "jig:triage"
        stage: triage
    - if:
        cond: {{ eq: [steps.triage.report.exit, implement] }}
        then:
          - transition: {{ from: new, to: review }}
"#
    );
    let ast = serde_json::to_value(parse_rule(&rule).unwrap()).unwrap();
    ann.publish_rule(&ast).await.unwrap();
    (ann, project)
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

async fn next_work(ann: &HubClient, seen: &[String]) -> QueuedWork {
    for _ in 0..100 {
        let work = ann.machine_work(MACHINE).await.unwrap();
        if let Some(fresh) = work.into_iter().find(|w| !seen.contains(&w.id)) {
            return fresh;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no new work reached the Machine");
}

fn role_of(work: &QueuedWork) -> (RoleRun, String) {
    let MachineWork::StartAgent { role, prompt, .. } = &work.work else {
        panic!("{:?}", work.work)
    };
    (role.clone().expect("a role run"), prompt.clone())
}

async fn done(ann: &HubClient, work: &QueuedWork, report: Option<serde_json::Value>) {
    ann.machine_work_done(&WorkDone {
        id: work.id.clone(),
        agent: Some("agent-1".into()),
        report,
        ..WorkDone::default()
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_role_run_waits_for_its_report_retries_twice_and_resumes_its_stage() {
    let dir = tempfile::tempdir().unwrap();
    let (ann, _) = setup(dir.path()).await;

    ann.rule_inbound(&about("e1", "K-1")).await.unwrap();
    let mut seen = Vec::new();
    for attempt in 1..=3 {
        let work = next_work(&ann, &seen).await;
        let (role, _) = role_of(&work);
        assert_eq!(role.role, "jig:triage");
        assert_eq!(role.task.as_deref(), Some("K-1"));
        if attempt > 1 {
            assert_eq!(role.resume, None, "a retry starts a new session");
        }
        done(&ann, &work, None).await;
        seen.push(work.id);
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(ann.machine_work(MACHINE).await.unwrap().is_empty());
    let item = ann.work_item("K-1").await.unwrap();
    assert_eq!(item.item.state, "new", "a failed role run moves nothing");
    assert_eq!(item.item.live_run, None);

    ann.rule_inbound(&about("e2", "K-2")).await.unwrap();
    let work = next_work(&ann, &seen).await;
    seen.push(work.id.clone());
    let report = json!({
        "status": "done", "summary": "a bug", "evidence": [], "notChecked": [], "questions": [],
        "decisions": [{ "decision": "treat it as a bug", "why": "it breaks login", "reversible": true, "by": "agent" }],
        "exit": "implement"
    });
    done(&ann, &work, Some(report)).await;
    for _ in 0..50 {
        if ann.work_item("K-2").await.unwrap().item.state == "review" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let item = ann.work_item("K-2").await.unwrap();
    assert_eq!(
        item.item.state, "review",
        "the next step read the report's exit"
    );
    assert!(item.log.iter().any(|e| e.kind == "decision"));

    ann.rule_inbound(&about("e3", "K-2")).await.unwrap();
    let again = next_work(&ann, &seen).await;
    let (role, prompt) = role_of(&again);
    assert_eq!(
        role.resume.as_deref(),
        Some("agent-1"),
        "the same stage resumes its session"
    );
    assert!(
        prompt.contains("treat it as a bug (why: it breaks login; by agent)"),
        "{prompt}"
    );
}
