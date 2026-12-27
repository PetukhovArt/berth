use berth_core::rules::filter::RuleEvent;
use berth_core::rules::parse_rule;
use berth_core::watcher::Source;
use berth_hub::client::HubClient;
use berth_hub::{
    serve, AdminChange, FactoryActor, MachineRegistration, MachineWork, QueuedWork, RoleRun,
    WorkDone,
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

async fn start_panel(ann: &HubClient, project: &str) -> Vec<QueuedWork> {
    ann.publish_rule(&json!({
        "v": 1, "name": "triage",
        "trigger": {"on":"app.called","work_item":"{{payload.key}}"},
        "reaction": {"steps":[
            {"transition":{"from":"new","to":"reviewing"}},
            {"run_agent":{
                "id":"panel","project":project,"prompt":"Review only",
                "role":"jig:review-runner","stage":"panel",
                "collector":{"field":"verdict","pass":"clean","revise":"act-on","findings":"actOn","optional":"consider"},
                "reviewers":[
                    {"role":"jig:review-runner","harness":"codex"},
                    {"role":"jig:lite-reviewer","harness":"claude"},
                    {"role":"jig:review-runner","harness":"grok"}
                ],
                "fallback":{"harness":"codex","model":"spare"}
            }},
            {"if":{"cond":{"eq":["steps.panel.report.verdict","act-on"]},"then":[
                {"transition":{"from":"reviewing","to":"fix"}}
            ]}}
        ]}
    })).await.unwrap();
    ann.publish_rule(&json!({
        "v": 1, "name": "fix",
        "trigger": {
            "on": "work_item.entered", "work_item": "{{payload.work_item}}",
            "filter": {"eq":["payload.to","fix"]}
        },
        "reaction": {"steps":[
            {"run_agent":{"project":project,"role":"jig:fixer","prompt":"Fix {{payload.reports.panel.text}}"}}
        ]}
    })).await.unwrap();
    ann.rule_inbound(&about("panel", "R-1")).await.unwrap();
    reviewers(ann).await
}

async fn reviewers(ann: &HubClient) -> Vec<QueuedWork> {
    let mut ids = Vec::new();
    let mut jobs = Vec::new();
    for _ in 0..3 {
        let job = next_work(ann, &ids).await;
        ids.push(job.id.clone());
        jobs.push(job);
    }
    jobs.sort_by_key(|job| role_of(job).0.stage);
    assert_ne!(role_of(&jobs[0]).0.stage, role_of(&jobs[1]).0.stage);
    jobs
}

#[tokio::test]
async fn a_failed_collection_retries_the_panel_after_a_transition() {
    let dir = tempfile::tempdir().unwrap();
    let (ann, project) = setup(dir.path()).await;
    let jobs = start_panel(&ann, &project).await;
    for job in &jobs {
        done(
            &ann,
            job,
            Some(json!({"status":"done","verdict":"unknown"})),
        )
        .await;
    }
    ann.retry_work_item("R-1", FactoryActor::Unknown)
        .await
        .unwrap();
    let retried = reviewers(&ann).await;
    for (old, new) in jobs.iter().zip(&retried) {
        assert_ne!(old.id, new.id, "the daemon caches reports by work id");
    }
    let clean = json!({"status":"done","verdict":"clean"});
    for job in &retried[1..] {
        done(&ann, job, Some(clean.clone())).await;
    }
    let mut ids = retried.iter().map(|job| job.id.clone()).collect::<Vec<_>>();
    done(&ann, &retried[0], None).await;
    let second = next_work(&ann, &ids).await;
    ids.push(second.id.clone());
    done(&ann, &second, None).await;
    let third = next_work(&ann, &ids).await;
    done(&ann, &third, Some(clean)).await;
    assert!(ann.work_item("R-1").await.unwrap().item.live_run.is_none());
}

#[tokio::test]
async fn parallel_reviews_wait_for_all_reports_and_feed_one_deduplicated_findings_list() {
    let dir = tempfile::tempdir().unwrap();
    let (ann, project) = setup(dir.path()).await;
    let jobs = start_panel(&ann, &project).await;
    let mut ids = jobs.iter().map(|job| job.id.clone()).collect::<Vec<_>>();
    let findings = json!({"status":"done","verdict":"act-on","actOn":["wrong state"]});
    done(&ann, &jobs[2], Some(findings.clone())).await;
    done(&ann, &jobs[0], Some(findings)).await;
    assert_eq!(ann.machine_work(MACHINE).await.unwrap().len(), 1);
    done(&ann, &jobs[1], None).await;
    let retry = next_work(&ann, &ids).await;
    ids.push(retry.id.clone());
    assert!(
        matches!(&retry.work, MachineWork::StartAgent {model:Some(model), ..} if model == "spare")
    );
    done(
        &ann,
        &retry,
        Some(json!({"status":"done","verdict":"clean","actOn":[]})),
    )
    .await;
    let fixer = next_work(&ann, &ids).await;
    assert_eq!(role_of(&fixer).0.role, "jig:fixer");
    let prompt = role_of(&fixer).1;
    assert_eq!(prompt.matches("wrong state").count(), 1, "{prompt}");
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

#[tokio::test]
async fn a_role_receipt_is_retryable_if_the_hub_cannot_store_its_report() {
    let dir = tempfile::tempdir().unwrap();
    let (ann, _) = setup(dir.path()).await;
    ann.rule_inbound(&about("e-rollback", "TX-1"))
        .await
        .unwrap();
    let work = next_work(&ann, &[]).await;
    let db = rusqlite::Connection::open(dir.path().join("hub.db")).unwrap();
    // Fail after the report row was inserted, simulating interruption part
    // way through committing the receipt. No partial result may survive.
    db.execute_batch(
        "CREATE TRIGGER reject_test_decision BEFORE INSERT ON work_item_log
         WHEN NEW.key = 'TX-1' AND NEW.kind = 'decision'
         BEGIN SELECT RAISE(ABORT, 'injected commit interruption'); END;",
    )
    .unwrap();
    let receipt = WorkDone {
        id: work.id.clone(),
        agent: Some("agent-1".into()),
        report: Some(json!({
            "status": "done",
            "summary": "done",
            "evidence": [],
            "decisions": [{ "decision": "accept", "by": "agent" }],
            "exit": "implement"
        })),
        ..WorkDone::default()
    };
    assert!(ann.machine_work_done(&receipt).await.is_err());
    assert!(ann
        .machine_work(MACHINE)
        .await
        .unwrap()
        .iter()
        .any(|w| w.id == work.id));
    let pending = ann.work_item("TX-1").await.unwrap();
    assert_eq!(pending.item.state, "new");
    assert!(pending.log.iter().all(|entry| entry.kind != "reported"));

    db.execute_batch("DROP TRIGGER reject_test_decision")
        .unwrap();
    ann.machine_work_done(&receipt).await.unwrap();
    ann.machine_work_done(&receipt).await.unwrap();
    let item = ann.work_item("TX-1").await.unwrap();
    assert_eq!(item.item.state, "review");
    assert_eq!(
        item.log
            .iter()
            .filter(|entry| entry.kind == "reported")
            .count(),
        1
    );
    assert_eq!(
        item.log
            .iter()
            .filter(|entry| entry.kind == "decision")
            .count(),
        1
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
    let MachineWork::Deliver { agent, to, .. } = &ship.work else {
        panic!("{:?}", ship.work)
    };
    assert_eq!((agent.as_str(), to.as_deref()), ("agent-1", None));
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

#[tokio::test]
async fn factory_counts_retries_once_per_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let (ann, _) = setup(dir.path()).await;
    ann.rule_inbound(&about("e1", "R-1")).await.unwrap();
    let first = next_work(&ann, &[]).await;
    done(&ann, &first, None).await;
    done(&ann, &first, None).await;
    let second = next_work(&ann, std::slice::from_ref(&first.id)).await;
    let failure = WorkDone {
        id: second.id.clone(),
        error: Some("private error".into()),
        ..Default::default()
    };
    ann.machine_work_done(&failure).await.unwrap();
    ann.machine_work_done(&failure).await.unwrap();
    let third = next_work(&ann, &[first.id, second.id]).await;
    for _ in 0..2 {
        done(
            &ann,
            &third,
            Some(json!({"status":"done","exit":"implement"})),
        )
        .await;
    }
    let view = ann.factory().await.unwrap();
    assert_eq!(view.roles[0].runs, 3);
    let item = ann.work_item("R-1").await.unwrap();
    let failures = item
        .log
        .iter()
        .filter(|e| e.kind == "role_failed")
        .collect::<Vec<_>>();
    assert_eq!(failures.len(), 2);
    assert_eq!(failures[0].detail["outcome"], "missing");
    assert_eq!(failures[1].detail["outcome"], "failed");
    assert!(!failures[1].detail.to_string().contains("private"));
    assert_eq!(view.roles[0].median_tokens, None);
    assert_eq!(view.items[0].item.state, "review");
}
