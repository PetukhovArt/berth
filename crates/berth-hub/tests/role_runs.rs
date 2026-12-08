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
        let MachineWork::StartAgent { channel, .. } = &work.work else {
            unreachable!()
        };
        assert_eq!(
            channel.as_deref(),
            Some("K-1"),
            "a stage posts in its Work Item's Channel"
        );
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

async fn factory_hub(dir: &std::path::Path) -> HubClient {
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
    ann.resolve_projects(&["git@example.com:org/berth.git".into()])
        .await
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
    let rules = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../factory/rules");
    for file in ["triage.yaml", "closed.yaml", "answered.yaml", "replan.yaml"] {
        let text = std::fs::read_to_string(rules.join(file)).unwrap();
        let ast = serde_json::to_value(parse_rule(&text).unwrap()).unwrap();
        ann.publish_rule(&ast).await.unwrap();
    }
    ann
}

fn taken(key: &str) -> RuleEvent {
    RuleEvent {
        id: format!("{key}:tracker.issue_taken@1"),
        source: Source::new("tracker", ""),
        at_ms: 1,
        kind: "tracker.issue_taken".into(),
        payload: json!({ "workspace": "default", "issue": { "key": key, "title": "a bug" } }),
    }
}

async fn settles(ann: &HubClient, key: &str, want: &str) {
    for _ in 0..100 {
        if ann.work_item(key).await.unwrap().item.state == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{key} never reached {want}");
}

async fn posts(ann: &HubClient, channel: &str) -> Vec<String> {
    ann.read(channel, 0, None)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.content)
        .collect()
}

#[tokio::test]
async fn the_factory_rules_move_a_handed_over_issue_by_its_triage_report() {
    let dir = tempfile::tempdir().unwrap();
    let ann = factory_hub(dir.path()).await;

    ann.rule_inbound(&taken("org/berth#1")).await.unwrap();
    let work = next_work(&ann, &[]).await;
    let (role, _) = role_of(&work);
    assert_eq!(role.role, "jig:triage");
    let report = json!({
        "status": "done", "summary": "one merge request", "evidence": [], "notChecked": [],
        "questions": [], "decisions": [], "exit": "implement", "goal": "login works",
        "doneWhen": "the login test passes", "repositories": ["org/berth"], "found": [],
        "designDepth": "none"
    });
    done(&ann, &work, Some(report)).await;
    settles(&ann, "org/berth#1", "spec").await;
    let said = posts(&ann, "org/berth#1").await;
    assert!(
        said[0].starts_with("Triage: implement. Goal: login works."),
        "{said:?}"
    );

    let plan = next_work(&ann, std::slice::from_ref(&work.id)).await;
    assert_eq!(
        role_of(&plan).0.role,
        "jig:planner",
        "a ready issue is planned before it is built"
    );

    ann.rule_inbound(&taken("org/berth#2")).await.unwrap();
    let work = next_work(&ann, &[work.id, plan.id]).await;
    let report = json!({
        "status": "blocked", "summary": "the issue cannot be read", "evidence": [],
        "notChecked": [], "questions": [], "decisions": []
    });
    done(&ann, &work, Some(report)).await;
    settles(&ann, "org/berth#2", "blocked").await;
    let mut asked = Vec::new();
    for _ in 0..50 {
        asked = posts(&ann, "rules").await;
        if !asked.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        asked
            .iter()
            .any(|a| a.contains("is blocked") && a.contains("the issue cannot be read")),
        "the Inbox shows why: {asked:?}"
    );
}

fn commented(key: &str, body: &str) -> RuleEvent {
    RuleEvent {
        id: format!("{key}:tracker.issue_commented@2"),
        source: Source::new("tracker", ""),
        at_ms: 2,
        kind: "tracker.issue_commented".into(),
        payload: json!({
            "workspace": "default", "issue": { "key": key, "title": "a bug" },
            "actor": "ann", "allowed": true,
            "comment": { "author": "ann", "body": body, "at": "2026-12-07T00:00:00Z" }
        }),
    }
}

#[tokio::test]
async fn a_plan_card_answered_in_the_issue_moves_the_work_item_and_a_later_inbox_answer_is_late() {
    let dir = tempfile::tempdir().unwrap();
    let ann = factory_hub(dir.path()).await;
    let key = "org/berth#3";
    ann.rule_inbound(&taken(key)).await.unwrap();
    let triage = next_work(&ann, &[]).await;
    let report = json!({
        "status": "done", "summary": "needs a spec", "evidence": [], "notChecked": [],
        "questions": [], "decisions": [], "exit": "spec", "goal": "labels show progress",
        "doneWhen": "the label test passes", "repositories": ["org/berth"], "found": [],
        "designDepth": "module"
    });
    done(&ann, &triage, Some(report)).await;
    let plan = next_work(&ann, std::slice::from_ref(&triage.id)).await;
    assert_eq!(role_of(&plan).0.role, "jig:planner");
    let card = json!({
        "status": "question", "summary": "one choice is open", "evidence": [], "notChecked": [],
        "decisions": [{ "decision": "keep the old label names", "why": "scripts read them",
                        "reversible": true, "by": "agent" }],
        "questions": [{ "question": "Which colour?", "options": ["green", "blue"],
                        "recommendation": "green", "askBecause": "low-confidence" }],
        "card": "questions", "goal": "labels show progress", "doneWhen": "the label test passes",
        "validation": [{ "kind": "HP", "id": "HP-1", "scenario": "a label appears" }]
    });
    done(&ann, &plan, Some(card)).await;
    settles(&ann, key, "plan").await;
    let item = ann.work_item(key).await.unwrap().item;
    assert!(item.waiting);
    let shown = item.card.expect("an open card");
    assert!(shown.text.contains("Q1. Which colour?"), "{}", shown.text);
    let message = ann
        .read(key, 0, None)
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.seq == shown.seq)
        .expect("the card message");
    let form = message
        .tags
        .iter()
        .find(|t| t.len() == 2 && t[0] == "form")
        .expect("a form tag");
    let form: serde_json::Value = serde_json::from_str(&form[1]).unwrap();
    assert_eq!(form["questions"][0]["options"], json!(["green", "blue"]));
    assert_eq!(form["questions"][0]["recommendation"], "green");
    assert_eq!(form["decisions"][0]["decision"], "keep the old label names");

    ann.rule_inbound(&commented(key, "approve\nD1: rename the labels"))
        .await
        .unwrap();
    settles(&ann, key, "examine").await;
    let log = ann.work_item(key).await.unwrap().log;
    assert!(
        log.iter().any(|e| e.kind == "decision"
            && e.detail["by"] == "human"
            && e.detail["decision"] == "rename the labels"),
        "the override is in the decision log: {log:?}"
    );

    ann.publish(
        key,
        berth_hub::KIND_ANSWER,
        "approve",
        &[vec!["e".into(), shown.seq.to_string()]],
        None,
    )
    .await
    .unwrap();
    for _ in 0..50 {
        if posts(&ann, key)
            .await
            .iter()
            .any(|p| p.contains("later answer"))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!(
        "the late Inbox answer is shown: {:?}",
        posts(&ann, key).await
    );
}

#[tokio::test]
async fn a_plain_reply_in_the_work_item_channel_sends_the_plan_back_to_the_planner() {
    let dir = tempfile::tempdir().unwrap();
    let ann = factory_hub(dir.path()).await;
    let key = "org/berth#4";
    ann.rule_inbound(&taken(key)).await.unwrap();
    let triage = next_work(&ann, &[]).await;
    let report = json!({
        "status": "done", "summary": "needs a spec", "evidence": [], "notChecked": [],
        "questions": [], "decisions": [], "exit": "spec", "goal": "labels show progress",
        "doneWhen": "the label test passes", "repositories": ["org/berth"], "found": [],
        "designDepth": "module"
    });
    done(&ann, &triage, Some(report)).await;
    let plan = next_work(&ann, std::slice::from_ref(&triage.id)).await;
    let card = json!({
        "status": "question", "summary": "two choices are open", "evidence": [], "notChecked": [],
        "decisions": [],
        "questions": [
            { "question": "Which colour?", "options": ["green", "blue"],
              "recommendation": "green", "askBecause": "low-confidence" },
            { "question": "How many?", "options": ["one", "two"],
              "recommendation": "one", "askBecause": "low-confidence" }
        ],
        "card": "questions", "goal": "labels show progress", "doneWhen": "the label test passes",
        "validation": [{ "kind": "HP", "id": "HP-1", "scenario": "a label appears" }]
    });
    done(&ann, &plan, Some(card)).await;
    settles(&ann, key, "plan").await;

    ann.publish(
        key,
        berth_hub::KIND_MESSAGE,
        "q1 blue\nq2 why is one enough?",
        &[],
        None,
    )
    .await
    .unwrap();
    let replan = next_work(&ann, &[triage.id.clone(), plan.id.clone()]).await;
    let (role, prompt) = role_of(&replan);
    assert_eq!(role.role, "jig:planner");
    assert!(prompt.contains("why is one enough?"), "{prompt}");
    let log = ann.work_item(key).await.unwrap().log;
    let answered = log
        .iter()
        .find(|e| e.kind == "answered")
        .expect("the reply answered the card");
    assert_eq!(answered.detail["approved"], false);
    assert_eq!(answered.detail["source"], "Channel");
    assert_eq!(answered.detail["answers"][0]["answer"], "blue");
}

const DELIVER_RULE: &str = r#"v: 1
name: ship
trigger:
  on: app.called
  work_item: "{{payload.key}}"
  filter: { eq: [work_item.state, new] }
reaction:
  steps:
    - transition: { from: new, to: implement }
    - run_agent:
        id: build
        project: PROJECT
        prompt: "build {{work_item.key}}"
        role: "jig:implementer"
        stage: implement
    - transition: { from: implement, to: verify }
    - deliver:
        id: ship
        from: build
        require:
          - name: risk low
            cond: { eq: [steps.build.report.risk.level, low] }
    - if:
        cond: { eq: [steps.ship.outcome, delivered] }
        then:
          - transition: { from: verify, to: done }
        else:
          - if:
              cond: { eq: [steps.ship.outcome, held] }
              then:
                - ask:
                    text: "Not delivered: {{steps.ship.failed}}"
                    options: [deliver, back]
              else:
                - transition: { from: verify, to: implement }
"#;

fn built(level: &str) -> serde_json::Value {
    json!({
        "status": "done", "summary": "built", "evidence": [], "notChecked": [], "questions": [],
        "decisions": [], "branch": "factory/K-1", "commits": [], "validation": [],
        "risk": { "level": level }
    })
}

async fn delivery_for(
    ann: &HubClient,
    key: &str,
    level: &str,
    seen: &mut Vec<String>,
) -> Option<QueuedWork> {
    ann.rule_inbound(&about(&format!("{key}-e"), key))
        .await
        .unwrap();
    let build = next_work(ann, seen).await;
    seen.push(build.id.clone());
    done(ann, &build, Some(built(level))).await;
    settles(ann, key, "verify").await;
    for _ in 0..30 {
        let work = ann.machine_work(MACHINE).await.unwrap();
        if let Some(fresh) = work.into_iter().find(|w| !seen.contains(&w.id)) {
            seen.push(fresh.id.clone());
            return Some(fresh);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

#[tokio::test]
async fn a_delivery_runs_on_the_agents_machine_only_when_every_condition_holds() {
    let dir = tempfile::tempdir().unwrap();
    let (ann, project) = setup(dir.path()).await;
    let rule = DELIVER_RULE.replace("PROJECT", &project);
    let ast = serde_json::to_value(parse_rule(&rule).unwrap()).unwrap();
    ann.publish_rule(&ast).await.unwrap();
    let mut seen = Vec::new();

    let ship = delivery_for(&ann, "K-1", "low", &mut seen)
        .await
        .expect("a delivery");
    let MachineWork::Deliver {
        agent, branch, to, ..
    } = &ship.work
    else {
        panic!("{:?}", ship.work)
    };
    assert_eq!(
        (agent.as_str(), branch.as_deref(), to.as_str()),
        ("agent-1", Some("factory/K-1"), "main")
    );
    done(
        &ann,
        &ship,
        Some(json!({ "outcome": "delivered", "head": "abc" })),
    )
    .await;
    settles(&ann, "K-1", "done").await;

    let held = delivery_for(&ann, "K-2", "medium", &mut seen).await;
    assert!(held.is_none(), "nothing is delivered: {held:?}");
    for _ in 0..50 {
        if ann.work_item("K-2").await.unwrap().item.waiting {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let item = ann.work_item("K-2").await.unwrap().item;
    assert!(item.waiting, "the Work Item waits for the owner");
    assert!(
        posts(&ann, "rules")
            .await
            .iter()
            .any(|p| p.contains("risk low")),
        "the failed condition is named: {:?}",
        posts(&ann, "rules").await
    );

    let ship = delivery_for(&ann, "K-3", "low", &mut seen)
        .await
        .expect("a delivery");
    done(
        &ann,
        &ship,
        Some(json!({ "outcome": "conflict", "error": "CONFLICT (content)" })),
    )
    .await;
    settles(&ann, "K-3", "implement").await;
}
