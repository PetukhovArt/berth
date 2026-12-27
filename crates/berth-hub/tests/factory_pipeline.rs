use berth_core::blueprint;
use berth_core::rules::filter::RuleEvent;
use berth_core::rules::parse_rule;
use berth_core::rules::Via;
use berth_core::watcher::Source;
use berth_hub::client::{DispatchStep, HubClient};
use berth_hub::{
    serve, AdminChange, Hub, MachineRegistration, MachineWork, QueuedWork, WorkDone, EVENT_TAG,
    KIND_ANSWER, KIND_REQUEST,
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MACHINE: &str = "mc-annbox00001";
const KEY: &str = "org/berth#4";

struct Factory {
    db: PathBuf,
    hub: Hub,
    token: String,
    ann: HubClient,
    seen: Vec<String>,
}

async fn start(db: &Path) -> Hub {
    serve(
        db,
        "127.0.0.1:0".parse().unwrap(),
        Some("admin-secret".into()),
        None,
    )
    .await
    .unwrap()
}

impl Factory {
    async fn new(dir: &Path) -> Self {
        let rules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../factory/rules");
        let hand_written = [
            "triage.yaml",
            "closed.yaml",
            "answered.yaml",
            "replan.yaml",
            "split.yaml",
        ]
        .iter()
        .map(|file| {
            let text = std::fs::read_to_string(rules.join(file)).unwrap();
            serde_json::to_value(parse_rule(&text).unwrap()).unwrap()
        })
        .collect();
        Self::with_rules(dir, hand_written).await
    }

    async fn with_rules(dir: &Path, rules: Vec<Value>) -> Self {
        let db = dir.join("hub.db");
        let hub = start(&db).await;
        let url = format!("http://{}", hub.addr);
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
        for ast in &rules {
            ann.publish_rule(ast).await.unwrap();
        }
        Self {
            db,
            hub,
            token,
            ann,
            seen: Vec::new(),
        }
    }

    async fn restart(&mut self) {
        self.hub.task.abort();
        let _ = (&mut self.hub.task).await;
        self.hub = start(&self.db).await;
        let url = format!("http://{}", self.hub.addr);
        self.ann = HubClient::new(&url, &self.token).unwrap();
        self.ann
            .register_machine(&MachineRegistration {
                id: MACHINE.into(),
                name: "ann-box".into(),
                labels: vec!["os:linux".into(), "isolation:host".into()],
                facts: json!({ "capacity": { "max": 4, "running": 0 } }),
                accepts: vec!["own".into()],
            })
            .await
            .unwrap();
    }

    async fn next(&mut self) -> QueuedWork {
        for _ in 0..150 {
            let work = self.ann.machine_work(MACHINE).await.unwrap();
            if let Some(fresh) = work.into_iter().find(|w| !self.seen.contains(&w.id)) {
                self.seen.push(fresh.id.clone());
                return fresh;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!(
            "no new work reached the Machine; the Work Item: {:?}",
            self.ann.work_item(KEY).await.unwrap().item
        );
    }

    async fn role(&mut self, want: &str) -> (QueuedWork, String, Option<String>) {
        let work = self.next().await;
        let MachineWork::StartAgent {
            role,
            prompt,
            branch,
            ..
        } = &work.work
        else {
            panic!("{:?}", work.work)
        };
        assert_eq!(role.as_ref().map(|r| r.role.as_str()), Some(want));
        let (prompt, branch) = (prompt.clone(), branch.clone());
        (work, prompt, branch)
    }

    async fn done(&self, work: &QueuedWork, report: Value) {
        self.ann
            .machine_work_done(&WorkDone {
                id: work.id.clone(),
                agent: Some("agent-1".into()),
                report: Some(report),
                ..WorkDone::default()
            })
            .await
            .unwrap();
    }

    async fn settles(&self, want: &str) {
        for _ in 0..100 {
            if self.ann.work_item(KEY).await.unwrap().item.state == want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!(
            "{KEY} never reached {want}: {:?}",
            self.ann.work_item(KEY).await.unwrap().item.state
        );
    }

    async fn said(&self, channel: &str) -> Vec<String> {
        self.ann
            .read(channel, 0, None)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.content)
            .collect()
    }

    async fn answer_ask(&self, about: &str, option: &str) {
        for _ in 0..100 {
            let asked = self
                .ann
                .read("rules", 0, None)
                .await
                .unwrap()
                .into_iter()
                .find(|e| e.kind == KIND_REQUEST && e.content.contains(about));
            if let Some(asked) = asked {
                let tags = [vec![EVENT_TAG.to_string(), asked.seq.to_string()]];
                self.ann
                    .publish("rules", KIND_ANSWER, option, &tags, None)
                    .await
                    .unwrap();
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("no question about `{about}` in the Inbox");
    }
}

fn event(kind: &str, at: i64, payload: Value) -> RuleEvent {
    RuleEvent {
        id: format!("{KEY}:{kind}@{at}"),
        source: Source::new("tracker", ""),
        at_ms: at,
        kind: kind.into(),
        payload,
    }
}

fn report(extra: Value) -> Value {
    let mut base = json!({
        "status": "done", "summary": "done", "evidence": [], "notChecked": [],
        "questions": [], "decisions": []
    });
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

fn built(level: &str) -> Value {
    report(json!({
        "branch": format!("factory/{KEY}"),
        "commits": [{ "sha": "0123456789ab", "subject": "fix: the login" }],
        "risk": { "level": level, "axes": {}, "why": "touches one module", "closed": [],
                  "open": [], "floor": [] },
        "validation": [{ "id": "HP-1", "result": "passed" }]
    }))
}

fn checked(verdict: &str) -> Value {
    let result = if verdict == "FAIL" {
        "failed"
    } else {
        "passed"
    };
    report(json!({
        "verdict": verdict,
        "items": [
            { "item": "HP-1", "set": "visible", "check": "the login test", "result": "passed" },
            { "item": "HID-1", "set": "hidden", "check": "an empty password", "result": result },
            { "item": "HID-2", "set": "hidden", "check": "a slow network", "result": "not checked" }
        ]
    }))
}

async fn to_plan_card(f: &mut Factory) {
    let taken = json!({ "workspace": "default", "issue": { "key": KEY, "title": "a bug" } });
    f.ann
        .rule_inbound(&event("tracker.issue_taken", 1, taken))
        .await
        .unwrap();
    let (triage, _, _) = f.role("jig:triage").await;
    let exit = report(json!({
        "exit": "implement", "goal": "login works", "doneWhen": "the login test passes",
        "repositories": ["org/berth"], "found": [], "designDepth": "none"
    }));
    f.done(&triage, exit).await;
    let (plan, _, _) = f.role("jig:planner").await;
    let card = report(json!({
        "card": "ready", "goal": "login works", "doneWhen": "the login test passes",
        "validation": [{ "kind": "HP", "id": "HP-1", "scenario": "a user logs in" }]
    }));
    f.done(&plan, card).await;
    f.settles("plan").await;
}

async fn approve(f: &Factory) {
    let comment = json!({
        "workspace": "default", "issue": { "key": KEY, "title": "a bug" },
        "actor": "ann", "allowed": true,
        "comment": { "author": "ann", "body": "approve", "at": "2026-12-07T00:00:00Z" }
    });
    f.ann
        .rule_inbound(&event("tracker.issue_commented", 2, comment))
        .await
        .unwrap();
}

#[tokio::test]
async fn an_approved_plan_is_built_verified_twice_and_delivered_over_hub_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let mut f = Factory::new(dir.path()).await;
    to_plan_card(&mut f).await;
    approve(&f).await;

    let (examine, prompt, _) = f.role("jig:examiner").await;
    assert!(
        prompt.contains("a user logs in"),
        "the examiner reads the plan: {prompt}"
    );
    f.restart().await;
    let hidden = report(json!({ "scenarios": [
        { "id": "HID-1", "scenario": "an empty password is refused", "basis": "the ticket" }
    ] }));
    f.done(&examine, hidden).await;

    let (build, prompt, branch) = f.role("jig:implementer").await;
    assert_eq!(branch.as_deref(), Some("factory/org/berth#4"));
    assert!(
        !prompt.contains("HID-"),
        "the implementer never sees hidden scenarios: {prompt}"
    );
    assert!(prompt.contains("a user logs in"), "{prompt}");
    f.done(&build, built("medium")).await;

    let (check, prompt, branch) = f.role("jig:verifier").await;
    assert_eq!(branch.as_deref(), Some("factory/org/berth#4"));
    assert!(
        prompt.contains("HID-1: an empty password is refused"),
        "{prompt}"
    );
    f.restart().await;
    f.done(&check, checked("FAIL")).await;

    let (fix, prompt, _) = f.role("jig:implementer").await;
    assert!(
        prompt.contains("Verification: FAIL") && !prompt.contains("HID-"),
        "the findings go back without the hidden ones: {prompt}"
    );
    assert!(
        prompt.contains("2 mentions of hidden scenarios were left out"),
        "{prompt}"
    );
    f.done(&fix, built("medium")).await;
    let (recheck, _, _) = f.role("jig:verifier").await;
    f.restart().await;
    f.done(&recheck, checked("PASS")).await;

    f.answer_ask("passed verification with risk", "deliver")
        .await;
    let ship = f.next().await;
    let MachineWork::Deliver { agent, via, .. } = &ship.work else {
        panic!("{:?}", ship.work)
    };
    assert_eq!((agent.as_str(), *via), ("agent-1", Via::Push));
    f.restart().await;
    f.done(
        &ship,
        json!({ "outcome": "delivered", "head": "abc123", "to": "main" }),
    )
    .await;
    f.settles("done").await;

    let said = f.said(KEY).await;
    let ready = said
        .iter()
        .find(|s| s.starts_with("Ready to deliver"))
        .expect("the delivery is shown");
    assert!(
        ready.contains("Evidence:\n- HP-1 (visible): the login test"),
        "{ready}"
    );
    assert!(
        ready.contains("Not checked:\n- HID-2 (hidden): a slow network"),
        "{ready}"
    );
    assert!(
        ready.contains("Risk: medium (touches one module)"),
        "{ready}"
    );
    assert!(
        said.iter().any(|s| s.contains("Verification failed")),
        "{said:?}"
    );
    assert!(
        said.iter().any(|s| s == "Delivered to main at abc123."),
        "{said:?}"
    );
}

#[tokio::test]
async fn a_refused_push_goes_back_to_the_implementer_and_two_refusals_drop_the_branch() {
    let dir = tempfile::tempdir().unwrap();
    let mut f = Factory::new(dir.path()).await;
    to_plan_card(&mut f).await;
    approve(&f).await;
    let (examine, _, _) = f.role("jig:examiner").await;
    f.done(&examine, report(json!({ "scenarios": [] }))).await;
    let (build, _, _) = f.role("jig:implementer").await;
    f.done(&build, built("low")).await;
    let (check, _, _) = f.role("jig:verifier").await;
    f.done(&check, checked("PASS")).await;

    let ship = f.next().await;
    assert!(matches!(
        ship.work,
        MachineWork::Deliver { via: Via::Push, .. }
    ));
    let refused = json!({ "outcome": "checks_failed", "error": "pre-push: clippy failed" });
    f.done(&ship, refused.clone()).await;
    let (fix, prompt, _) = f.role("jig:implementer").await;
    assert!(prompt.contains("pre-push: clippy failed"), "{prompt}");
    f.done(&fix, built("low")).await;
    let (recheck, _, _) = f.role("jig:verifier").await;
    f.done(&recheck, checked("PASS")).await;
    let ship2 = f.next().await;
    f.done(&ship2, refused).await;

    let drop = f.next().await;
    assert!(matches!(
        drop.work,
        MachineWork::Deliver {
            via: Via::Discard,
            ..
        }
    ));
    f.done(&drop, json!({ "outcome": "discarded" })).await;
    f.settles("blocked").await;
}

#[tokio::test]
async fn an_approved_split_card_with_a_changed_mark_creates_the_child_issues() {
    let dir = tempfile::tempdir().unwrap();
    let mut f = Factory::new(dir.path()).await;
    let taken = json!({ "workspace": "default", "issue": { "key": KEY, "title": "an epic" } });
    f.ann
        .rule_inbound(&event("tracker.issue_taken", 1, taken))
        .await
        .unwrap();
    let (triage, _, _) = f.role("jig:triage").await;
    let exit = report(json!({
        "exit": "split", "goal": "a wizard", "doneWhen": "it ships", "repositories": ["org/berth"],
        "found": [], "designDepth": "none", "parts": [{ "title": "a", "goal": "b" }]
    }));
    f.done(&triage, exit).await;
    let (split, _, _) = f.role("jig:splitter").await;
    let slices = json!([
        { "n": 1, "title": "the model", "body": "b1", "acceptance": [], "blockedBy": [],
          "for": "factory", "why": "" },
        { "n": 2, "title": "the screens", "body": "b2", "acceptance": [], "blockedBy": [1],
          "for": "factory", "why": "" },
        { "n": 3, "title": "the copy", "body": "b3", "acceptance": [], "blockedBy": [2],
          "for": "person", "why": "needs the brand voice" }
    ]);
    f.done(&split, report(json!({ "slices": slices }))).await;
    f.settles("split_review").await;
    let card = f
        .ann
        .work_item(KEY)
        .await
        .unwrap()
        .item
        .card
        .expect("a split card");
    assert!(
        card.text.contains("S2. the screens [factory, after S1]"),
        "{}",
        card.text
    );
    assert!(
        card.text.contains("S3. the copy [person, after S2]"),
        "{}",
        card.text
    );

    let comment = json!({
        "workspace": "default", "issue": { "key": KEY, "title": "an epic" },
        "actor": "ann", "allowed": true,
        "comment": { "author": "ann", "body": "approve\nS2: person", "at": "2026-12-07T00:00:00Z" }
    });
    f.ann
        .rule_inbound(&event("tracker.issue_commented", 2, comment))
        .await
        .unwrap();
    let mut asked = None;
    for _ in 0..100 {
        asked = f
            .ann
            .rule_dispatch()
            .await
            .unwrap()
            .into_iter()
            .find(|d| matches!(d.step, DispatchStep::CreateIssues { .. }));
        if asked.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let asked = asked.expect("the split goes to the tracker");
    let DispatchStep::CreateIssues { parent, slices } = &asked.step else {
        unreachable!()
    };
    assert_eq!(parent, KEY);
    let marks: Vec<&str> = slices
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["for"].as_str().unwrap())
        .collect();
    assert_eq!(
        marks,
        ["factory", "person", "person"],
        "the owner's mark wins"
    );

    let made = json!({ "outcome": "created", "text": "S1 -> org/berth#5 (factory)" });
    f.ann
        .rule_dispatch_output(&asked.key, Ok(made))
        .await
        .unwrap();
    f.settles("split_done").await;
    let said = f.said(KEY).await;
    assert!(
        said.iter()
            .any(|s| s.contains("S1 -> org/berth#5 (factory)")),
        "{said:?}"
    );
}

fn compiled_first_path() -> Vec<Value> {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/first-path.blueprint.json");
    let source = blueprint::read(&std::fs::read_to_string(fixture).unwrap(), None).unwrap();
    assert_eq!(source.check(None), vec![]);
    source
        .compile(&blueprint::Runner::new("berth"))
        .unwrap()
        .iter()
        .map(|rule| serde_json::to_value(rule).unwrap())
        .collect()
}

#[tokio::test]
async fn role_reports_stop_at_the_installed_round_limit() {
    let dir = tempfile::tempdir().unwrap();
    let mut source =
        blueprint::read(include_str!("fixtures/first-path.blueprint.json"), None).unwrap();
    let exit = source.blueprint.stages[1].exits.last_mut().unwrap();
    exit.to = Some("triage".into());
    exit.rounds = Some(1);
    let mut runner = blueprint::Runner::new("berth");
    runner.session = Some(blueprint::SessionMode::Single);
    let rules = source
        .compile(&runner)
        .unwrap()
        .iter()
        .map(|r| json!(r))
        .collect();
    let mut f = Factory::with_rules(dir.path(), rules).await;
    let payload = json!({"workspace":"default","issue":{"key":KEY}});
    f.ann
        .rule_inbound(&event("tracker.issue_taken", 1, payload))
        .await
        .unwrap();
    let work = f.next().await.id;
    for (role, moved) in [
        ("jig:triage", Some("spec")),
        ("jig:planner", Some("triage")),
        ("jig:triage", Some("spec")),
        ("jig:planner", None),
    ] {
        let reply = f
            .ann
            .role_signal(&berth_hub::RoleSignal {
                work: work.clone(),
                role: role.into(),
                phase: berth_hub::RolePhase::Ended,
                report: Some(json!({"exit":"spec","status":"done"})),
            })
            .await
            .unwrap();
        assert_eq!(reply["moved"].as_str(), moved);
    }
    assert_eq!(f.ann.work_item(KEY).await.unwrap().item.state, "spec");
}

#[tokio::test]
async fn role_reports_follow_the_installed_version_that_started_each_ticket() {
    let dir = tempfile::tempdir().unwrap();
    let mut f = Factory::with_rules(dir.path(), Vec::new()).await;
    let mut source =
        blueprint::read(include_str!("fixtures/first-path.blueprint.json"), None).unwrap();
    let mut runner = blueprint::Runner::new("berth");
    runner.session = Some(blueprint::SessionMode::Single);
    runner.binding = Some(blueprint::Binding {
        workspace: "default".into(),
        tracker: "org/berth".into(),
        forge: "org/berth".into(),
    });
    let mut runs = Vec::new();
    for (number, target, closed) in [(4, "plan", "closed"), (5, "spec", "close")] {
        source.blueprint.events.truncate(1);
        source
            .blueprint
            .events
            .push(serde_json::from_value(json!({"on":"ticket.closed","to":closed})).unwrap());
        source.blueprint.stages[1].exits.last_mut().unwrap().to = Some(target.into());
        for rule in source.compile(&runner).unwrap() {
            f.ann.publish_rule(&json!(rule)).await.unwrap();
        }
        let payload = json!({"workspace":"default","issue":{"key":format!("org/berth#{number}")}});
        f.ann
            .rule_inbound(&event("tracker.issue_taken", number, payload))
            .await
            .unwrap();
        runs.push((f.next().await.id, number, target, closed));
    }
    for (work, number, target, closed) in runs {
        let result = f
            .ann
            .role_signal(&berth_hub::RoleSignal {
                work,
                role: "jig:planner".into(),
                phase: berth_hub::RolePhase::Ended,
                report: Some(json!({"status":"done"})),
            })
            .await
            .unwrap();
        assert_eq!(result["moved"], target);
        let key = format!("org/berth#{number}");
        let payload = json!({"workspace":"default","issue":{"key":key}});
        let count = f
            .ann
            .rule_inbound(&event("tracker.issue_closed", number + 10, payload))
            .await
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(f.ann.work_item(&key).await.unwrap().item.state, closed);
    }
}

async fn comment(f: &Factory, at: i64, body: &str) {
    let comment = json!({
        "workspace": "default", "issue": { "key": KEY, "title": "a bug" },
        "actor": "ann", "allowed": true,
        "comment": { "author": "ann", "body": body, "at": "2026-12-07T00:00:00Z" }
    });
    f.ann
        .rule_inbound(&event("tracker.issue_commented", at, comment))
        .await
        .unwrap();
}

async fn walk_first_path(mut f: Factory, exit: &str) -> Vec<String> {
    let mut seen = Vec::new();
    let taken = json!({ "workspace": "default", "issue": { "key": KEY, "title": "a bug" } });
    f.ann
        .rule_inbound(&event("tracker.issue_taken", 1, taken))
        .await
        .unwrap();
    let (triage, prompt, _) = f.role("jig:triage").await;
    assert!(prompt.contains(KEY), "{prompt}");
    seen.push("jig:triage".to_owned());
    let triaged = report(json!({
        "exit": exit, "goal": "login works", "doneWhen": "the login test passes",
        "repositories": ["org/berth"], "found": [], "designDepth": "none"
    }));
    f.done(&triage, triaged).await;
    if exit != "implement" {
        f.settles(exit).await;
        seen.push(f.ann.work_item(KEY).await.unwrap().item.state);
        return seen;
    }
    let card = report(json!({
        "card": "ready", "goal": "login works", "doneWhen": "the login test passes",
        "validation": [{ "kind": "HP", "id": "HP-1", "scenario": "a user logs in" }]
    }));
    for (round, answer) in [(2, "reject, split the login form first"), (3, "approve")] {
        let (plan, _, _) = f.role("jig:planner").await;
        seen.push("jig:planner".to_owned());
        f.done(&plan, card.clone()).await;
        f.settles("plan").await;
        let item = f.ann.work_item(KEY).await.unwrap().item;
        seen.push(format!("{} card {}", item.state, item.card.is_some()));
        if answer == "approve" {
            return seen;
        }
        comment(&f, round, answer).await;
    }
    seen
}

#[tokio::test]
async fn a_compiled_first_path_blueprint_runs_like_the_hand_written_rules() {
    for exit in ["implement", "close", "answer"] {
        let hand = tempfile::tempdir().unwrap();
        let by_hand = walk_first_path(Factory::new(hand.path()).await, exit).await;
        let compiled = tempfile::tempdir().unwrap();
        let rules = compiled_first_path();
        let by_blueprint =
            walk_first_path(Factory::with_rules(compiled.path(), rules).await, exit).await;
        assert_eq!(by_blueprint, by_hand, "triage exit {exit}");
    }
}

fn compiled_team_review() -> Vec<Value> {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/team-review.blueprint.json");
    let source = blueprint::read(&std::fs::read_to_string(fixture).unwrap(), None).unwrap();
    assert_eq!(source.check(None), vec![]);
    let runner = blueprint::Runner {
        team_review: true,
        ..blueprint::Runner::new("berth")
    };
    source
        .compile(&runner)
        .unwrap()
        .iter()
        .map(|rule| serde_json::to_value(rule).unwrap())
        .collect()
}

const MR_URL: &str = "https://git.example.com/org/berth/-/merge_requests/7";

async fn to_merge_request_card(f: &mut Factory) {
    let taken = json!({ "workspace": "default", "issue": { "key": KEY, "title": "a bug" } });
    f.ann
        .rule_inbound(&event("tracker.issue_taken", 1, taken))
        .await
        .unwrap();
    let (build, _, _) = f.role("jig:implementer").await;
    f.done(&build, built("medium")).await;
    let (check, _, _) = f.role("jig:verifier").await;
    f.done(&check, checked("PASS")).await;
    let open = f.next().await;
    let MachineWork::Deliver {
        via: Via::Open,
        title,
        ..
    } = &open.work
    else {
        panic!("the merge request is opened first: {:?}", open.work)
    };
    assert!(
        title.as_deref().unwrap_or_default().contains(KEY),
        "{title:?}"
    );
    let opened = json!({ "outcome": "opened", "merge_request": {
        "forge": "gitlab", "project": "org/berth", "iid": 7, "url": MR_URL } });
    f.done(&open, opened).await;
    f.settles("review").await;
}

async fn reply_dispatch(f: &Factory, seen: &[String]) -> (String, Vec<Value>, usize) {
    for _ in 0..100 {
        let found = f.ann.rule_dispatch().await.unwrap().into_iter().find(|d| {
            matches!(d.step, DispatchStep::ReplyThreads { .. }) && !seen.contains(&d.key)
        });
        if let Some(found) = found {
            let DispatchStep::ReplyThreads {
                threads, waiting, ..
            } = found.step
            else {
                unreachable!()
            };
            return (found.key, threads, waiting);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no replies went to the owner's daemon");
}

#[tokio::test]
async fn a_team_merge_request_is_handed_back_and_a_draft_waits_for_the_owner() {
    let dir = tempfile::tempdir().unwrap();
    let mut f = Factory::with_rules(dir.path(), compiled_team_review()).await;
    to_merge_request_card(&mut f).await;
    let card = f
        .ann
        .work_item(KEY)
        .await
        .unwrap()
        .item
        .card
        .expect("a merge request card");
    assert!(card.text.contains(MR_URL), "{}", card.text);
    assert!(
        card.text.contains("hand it back for review"),
        "{}",
        card.text
    );

    comment(&f, 2, "approve").await;
    let back = f.next().await;
    assert!(
        matches!(
            back.work,
            MachineWork::Deliver {
                via: Via::HandBack,
                ..
            }
        ),
        "{:?}",
        back.work
    );
    let handed = json!({ "outcome": "handed_back", "iid": 7, "output": "handed back, round 1" });
    f.done(&back, handed).await;
    f.settles("merge").await;

    let returned = json!({ "work_item": KEY,
        "merge_request": { "project": "org/berth", "number": 7 } });
    f.ann
        .rule_inbound(&event("forge.returned", 3, returned))
        .await
        .unwrap();
    let (fix, prompt, branch) = f.role("jig:fixer").await;
    assert_eq!(branch.as_deref(), Some("factory/org/berth#4"), "{prompt}");
    let threads = json!([
        { "thread": "d-1", "decision": "fix", "detail": "a typo", "reply": "Fixed.", "draft": false },
        { "thread": "d-2", "decision": "decline", "detail": "rename the module",
          "reply": "The name follows the glossary.", "draft": true }
    ]);
    let mr = json!({ "forge": "gitlab", "project": "org/berth", "iid": 7 });
    f.done(&fix, report(json!({ "mr": mr, "threads": threads })))
        .await;

    let (key, posted, waiting) = reply_dispatch(&f, &[]).await;
    let ids: Vec<&str> = posted
        .iter()
        .map(|t| t["thread"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        ["d-1"],
        "a draft is not posted before the owner sends it"
    );
    assert_eq!(waiting, 1);
    f.ann
        .rule_dispatch_output(
            &key,
            Ok(json!({ "outcome": "replied", "posted": 1, "waiting": 1 })),
        )
        .await
        .unwrap();
    let mut card = None;
    for _ in 0..100 {
        card = f.ann.work_item(KEY).await.unwrap().item.card;
        if card.as_ref().is_some_and(|c| c.text.contains("T1.")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let card = card.expect("a draft card");
    assert!(
        card.text.contains("The name follows the glossary."),
        "{}",
        card.text
    );

    comment(
        &f,
        4,
        "approve\nT1: The name follows the glossary, see its entry.",
    )
    .await;
    let (_, sent, _) = reply_dispatch(&f, &[key]).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["thread"], "d-2");
    assert_eq!(
        sent[0]["reply"],
        "The name follows the glossary, see its entry."
    );
}

#[tokio::test]
async fn a_merge_request_the_owner_returns_goes_back_to_implement_with_the_note() {
    let dir = tempfile::tempdir().unwrap();
    let mut f = Factory::with_rules(dir.path(), compiled_team_review()).await;
    to_merge_request_card(&mut f).await;
    comment(&f, 2, "reject, the button label is wrong").await;
    let (_, prompt, _) = f.role("jig:implementer").await;
    assert!(prompt.contains("the button label is wrong"), "{prompt}");
    assert_eq!(f.ann.work_item(KEY).await.unwrap().item.state, "implement");
}

async fn answer_card(f: &Factory, option: &str) {
    let card = f
        .ann
        .read(KEY, 0, None)
        .await
        .unwrap()
        .into_iter()
        .rfind(|e| e.kind == KIND_REQUEST)
        .expect("the plan card in the Work Item's Channel");
    let tags = [vec![EVENT_TAG.to_string(), card.seq.to_string()]];
    f.ann
        .publish(KEY, KIND_ANSWER, option, &tags, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_first_option_of_a_plan_card_approves_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut f = Factory::new(dir.path()).await;
    to_plan_card(&mut f).await;
    answer_card(&f, "1").await;
    let (examine, _, _) = f.role("jig:examiner").await;
    assert!(!examine.id.is_empty());
}

#[tokio::test]
async fn factory_counts_subagents_with_and_without_reports() {
    use berth_hub::{RolePhase, RoleSignal};
    let dir = tempfile::tempdir().unwrap();
    let source = blueprint::read(
        include_str!("../../berth-core/tests/fixtures/jig-factory.blueprint.json"),
        None,
    )
    .unwrap();
    let rules = source
        .compile(&blueprint::Runner::new("berth"))
        .unwrap()
        .iter()
        .map(|r| json!(r))
        .collect();
    let mut f = Factory::with_rules(dir.path(), rules).await;
    let report = report(json!({"exit":"implement"}));
    for (number, outcome) in [(4, Some(report)), (5, None)] {
        let key = format!("org/berth#{number}");
        let payload = json!({"workspace":"default","issue":{"key":key}});
        let count = f
            .ann
            .rule_inbound(&event("tracker.issue_taken", number, payload))
            .await
            .unwrap();
        assert_eq!(count, 1);
        let work = f.next().await;
        assert!(
            matches!(&work.work, MachineWork::StartAgent{role:None,prompt,..} if prompt.contains("single-session coordinator"))
        );
        f.ann
            .machine_work_done(&WorkDone {
                id: work.id.clone(),
                agent: Some(format!("synthetic-{number}")),
                ..Default::default()
            })
            .await
            .unwrap();
        for phase in [RolePhase::Started, RolePhase::Ended] {
            let report = if phase == RolePhase::Ended {
                outcome.clone()
            } else {
                None
            };
            let signal = RoleSignal {
                work: work.id.clone(),
                role: "jig:triage".into(),
                phase,
                report,
            };
            let reply = f.ann.role_signal(&signal).await.unwrap();
            assert_eq!(reply["followed"], true);
            if phase == RolePhase::Ended {
                assert!(f.ann.role_signal(&signal).await.unwrap()["moved"].is_null());
            }
        }
        let item = f.ann.work_item(&key).await.unwrap();
        assert_eq!(
            item.item.state,
            if number == 4 { "implement" } else { "triage" }
        );
    }
    let before = f.ann.factory().await.unwrap();
    assert_eq!(before.roles.iter().map(|r| r.runs).sum::<usize>(), 2);
    assert_eq!(before.roles[0].median_tokens, None);
    f.restart().await;
    assert_eq!(f.ann.factory().await.unwrap().roles, before.roles);
    let db = rusqlite::Connection::open_with_flags(
        dir.path().join("hub.factory.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let counts: (i64, i64, i64) = db
        .query_row(
            "SELECT COUNT(*),COUNT(r.status),COUNT(tokens) FROM role_runs r
             JOIN rule_runs u ON u.id = r.run AND u.work_item = r.key
             WHERE r.role='jig:triage' AND stage_state='triage' AND stage IS NULL
               AND parent_agent = 'synthetic-' || substr(r.key,-1) AND agent IS NULL
               AND machine_id=?1 AND machine='ann-box' AND duration_ms IS NULL AND attempt=1
               AND outcome = CASE WHEN r.key = ?2 THEN 'reported' ELSE 'missing' END",
            [MACHINE, KEY],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(counts, (2, 1, 0));
}

async fn single_session(dir: &Path, on_close: &str) -> (Factory, String) {
    let mut source =
        blueprint::read(include_str!("fixtures/first-path.blueprint.json"), None).unwrap();
    source
        .blueprint
        .events
        .push(serde_json::from_value(json!({"on":"ticket.closed","to":on_close})).unwrap());
    let mut runner = blueprint::Runner::new("berth");
    runner.session = Some(blueprint::SessionMode::Single);
    let rules = source
        .compile(&runner)
        .unwrap()
        .iter()
        .map(|r| json!(r))
        .collect();
    let mut f = Factory::with_rules(dir, rules).await;
    let payload = json!({"workspace":"default","issue":{"key":KEY}});
    f.ann
        .rule_inbound(&event("tracker.issue_taken", 1, payload))
        .await
        .unwrap();
    let work = f.next().await.id;
    (f, work)
}

fn triage(work: &str, phase: berth_hub::RolePhase, report: Option<Value>) -> berth_hub::RoleSignal {
    berth_hub::RoleSignal {
        work: work.to_owned(),
        role: "jig:triage".into(),
        phase,
        report,
    }
}

fn triage_attempts(dir: &Path) -> Vec<(i64, String, String)> {
    let copy = rusqlite::Connection::open_with_flags(
        dir.join("hub.factory.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let mut rows = copy
        .prepare(
            "SELECT attempt, subagent, COALESCE(status,outcome) FROM role_runs
         WHERE stage_state='triage' ORDER BY attempt",
        )
        .unwrap();
    rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[tokio::test]
async fn factory_mixed_child_ids_keep_retries_separate() {
    use berth_hub::RolePhase::*;
    for id_on_start in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (mut f, work) = single_session(dir.path(), "closed").await;
        let start = triage(&work, Started, None);
        let a = "a".repeat(32);
        let b = "b".repeat(32);
        for (child, report) in [
            (&a, json!({"status":"issues"})),
            (&b, json!({"status":"done","exit":"spec"})),
        ] {
            f.ann
                .subagent_signal(&start, id_on_start.then_some(child.as_str()))
                .await
                .unwrap();
            let end = triage(&work, Ended, Some(report));
            f.ann
                .subagent_signal(&end, (!id_on_start).then_some(child.as_str()))
                .await
                .unwrap();
        }
        assert_eq!(f.ann.work_item(KEY).await.unwrap().item.state, "spec");
        let replay = triage(&work, Ended, Some(json!({"status":"issues"})));
        f.ann.subagent_signal(&replay, Some(&a)).await.unwrap();
        f.restart().await;
        assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 2);
        assert_eq!(
            triage_attempts(dir.path()),
            [(1, a, "issues".into()), (2, b, "done".into())]
        );
    }
}

#[tokio::test]
async fn factory_anonymous_replay_of_a_retry_preserves_the_previous_outcome() {
    use berth_hub::RolePhase::*;
    let a = "a".repeat(32);
    let b = "b".repeat(32);
    for (first, retry, outcome, status, state) in [
        (None, None, "missing", "done", "spec"),
        (
            Some(a.as_str()),
            Some(b.as_str()),
            "invalid",
            "issues",
            "triage",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (mut f, work) = single_session(dir.path(), "closed").await;
        let start = triage(&work, Started, None);
        let invalid = first.map(|_| json!({"status":"invalid"}));
        let incomplete = triage(&work, Ended, invalid);
        let exit = (status == "done").then_some("spec");
        let report = triage(&work, Ended, Some(json!({"status":status,"exit":exit})));
        for (signal, child) in [
            (&start, first),
            (&incomplete, first),
            (&start, retry),
            (&report, retry),
        ] {
            f.ann.subagent_signal(signal, child).await.unwrap();
        }
        let before = f.ann.work_item(KEY).await.unwrap();
        assert_eq!(before.item.state, state);
        f.ann.role_signal(&report).await.unwrap();
        f.restart().await;
        let copy = rusqlite::Connection::open_with_flags(
            dir.path().join("hub.factory.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let count: i64 = copy
            .query_row(
                "SELECT COUNT(*) FROM role_runs WHERE work=?1 AND stage_state='triage' AND
                 ((attempt=1 AND subagent IS ?2 AND outcome=?3 AND status IS NULL)
                  OR (attempt=2 AND subagent IS ?4 AND status=?5))",
                rusqlite::params![work, first, outcome, retry, status],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 2, "{outcome} then {status}");
        assert_eq!(
            f.ann.work_item(KEY).await.unwrap().log.len(),
            before.log.len()
        );
    }
}

#[tokio::test]
async fn factory_mixed_child_ids_correct_one_attempt_across_restart() {
    use berth_hub::RolePhase::*;
    let child = "c".repeat(32);
    let id = Some(child.as_str());
    for (started, stopped, corrected) in [
        (id, None, None),
        (None, id, None),
        (None, None, id),
        (id, id, None),
        (id, None, id),
        (None, id, id),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (mut f, work) = single_session(dir.path(), "closed").await;
        let invalid = stopped.map(|_| json!({"status":"invalid"}));
        f.ann
            .subagent_signal(&triage(&work, Started, None), started)
            .await
            .unwrap();
        f.ann
            .subagent_signal(&triage(&work, Ended, invalid), stopped)
            .await
            .unwrap();
        f.restart().await;
        let valid = triage(&work, Ended, Some(json!({"status":"done","exit":"spec"})));
        let reply = f.ann.subagent_signal(&valid, corrected).await.unwrap();
        assert_eq!(reply["moved"], "spec");
        assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 1);
        f.ann.subagent_signal(&valid, id).await.unwrap();
        assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 1);
        f.restart().await;
        assert_eq!(
            triage_attempts(dir.path()),
            [(1, child.clone(), "done".into())]
        );
    }
}

#[tokio::test]
async fn factory_mixed_child_ids_count_a_repeated_missing_stop_once() {
    use berth_hub::RolePhase::*;
    let dir = tempfile::tempdir().unwrap();
    let (f, work) = single_session(dir.path(), "closed").await;
    let id = "c".repeat(32);
    let missing = triage(&work, Ended, None);
    f.ann
        .role_signal(&triage(&work, Started, None))
        .await
        .unwrap();
    f.ann.role_signal(&missing).await.unwrap();
    f.ann.subagent_signal(&missing, Some(&id)).await.unwrap();
    assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 1);
    let valid = triage(&work, Ended, Some(json!({"status":"done","exit":"spec"})));
    f.ann.subagent_signal(&valid, Some(&id)).await.unwrap();
    assert_eq!(f.ann.work_item(KEY).await.unwrap().item.state, "spec");
    assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 1);
}

#[tokio::test]
async fn factory_lineage_does_not_assign_identified_stops_to_concurrent_anonymous_starts() {
    use berth_hub::RolePhase::*;
    let dir = tempfile::tempdir().unwrap();
    let (f, work) = single_session(dir.path(), "closed").await;
    for _ in 0..2 {
        f.ann
            .role_signal(&triage(&work, Started, None))
            .await
            .unwrap();
    }
    let end = triage(&work, Ended, Some(json!({"status":"done","exit":"spec"})));
    for id in ["a".repeat(32), "b".repeat(32)] {
        f.ann.subagent_signal(&end, Some(&id)).await.unwrap();
    }
    let item = f.ann.work_item(KEY).await.unwrap();
    assert_eq!(item.item.state, "triage");
    let mut ends = item.log.iter().filter(|e| e.kind == "role_ended");
    for id in ["a".repeat(32), "b".repeat(32)] {
        let detail = &ends.next().unwrap().detail;
        assert_eq!(detail["subagent"], id);
        assert!(detail["started"].is_null());
        assert!(detail["stage_state"].is_null());
        assert_eq!(detail["ambiguous"], true);
    }
    assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 2);
}

#[tokio::test]
async fn factory_lineage_preserves_a_missing_stop_across_an_anonymous_retry() {
    use berth_hub::RolePhase::*;
    let dir = tempfile::tempdir().unwrap();
    let (mut f, work) = single_session(dir.path(), "closed").await;
    let a = "a".repeat(32);
    let b = "b".repeat(32);
    let done = triage(&work, Ended, Some(json!({"status":"done","exit":"spec"})));
    for phase in [Started, Ended, Started] {
        f.ann
            .role_signal(&triage(&work, phase, None))
            .await
            .unwrap();
    }
    assert_eq!(
        f.ann.subagent_signal(&done, Some(&b)).await.unwrap()["moved"],
        "spec"
    );
    f.ann
        .subagent_signal(&triage(&work, Started, None), Some(&"c".repeat(32)))
        .await
        .unwrap();
    f.ann.subagent_signal(&done, Some(&a)).await.unwrap();
    let item = f.ann.work_item(KEY).await.unwrap();
    assert_eq!(item.item.state, "triage");
    let ends: Vec<_> = item.log.iter().filter(|e| e.kind == "role_ended").collect();
    assert_eq!(ends[2].detail["replaces"], ends[0].n);
    assert_eq!(ends[2].detail["left_stage"], true);
    f.restart().await;
    assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 2);
    assert_eq!(
        triage_attempts(dir.path()),
        [(1, a, "done".into()), (2, b, "done".into())]
    );
}

#[tokio::test]
async fn factory_lineage_remembers_a_replayed_missing_stops_id_across_roles() {
    use berth_hub::RolePhase::*;
    for replay_first in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (mut f, work) = single_session(dir.path(), "closed").await;
        let a = "a".repeat(32);
        let b = "b".repeat(32);
        let start = triage(&work, Started, None);
        let missing = triage(&work, Ended, None);
        f.ann.role_signal(&start).await.unwrap();
        f.ann.role_signal(&missing).await.unwrap();
        if replay_first {
            f.ann.subagent_signal(&missing, Some(&a)).await.unwrap();
        }
        let mut planner = start.clone();
        planner.role = "jig:planner".into();
        f.ann.role_signal(&planner).await.unwrap();
        f.ann.subagent_signal(&missing, Some(&a)).await.unwrap();
        assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 1);
        f.restart().await;
        assert_eq!(
            triage_attempts(dir.path()),
            [(1, a.clone(), "missing".into())]
        );
        f.ann.role_signal(&start).await.unwrap();
        let done = triage(&work, Ended, Some(json!({"status":"done","exit":"spec"})));
        f.ann.subagent_signal(&done, Some(&a)).await.unwrap();
        assert_eq!(f.ann.work_item(KEY).await.unwrap().item.state, "triage");
        let issues = triage(&work, Ended, Some(json!({"status":"issues"})));
        f.ann.subagent_signal(&issues, Some(&b)).await.unwrap();
        f.restart().await;
        assert_eq!(
            triage_attempts(dir.path()),
            [(1, a, "done".into()), (2, b, "issues".into())]
        );
    }
}

#[tokio::test]
async fn factory_anonymous_retry_after_a_lost_stop_still_advances() {
    use berth_hub::RolePhase::*;
    let dir = tempfile::tempdir().unwrap();
    let (f, work) = single_session(dir.path(), "closed").await;
    for _ in 0..2 {
        f.ann
            .role_signal(&triage(&work, Started, None))
            .await
            .unwrap();
    }
    let valid = triage(&work, Ended, Some(json!({"status":"done","exit":"spec"})));
    f.ann.role_signal(&valid).await.unwrap();
    assert_eq!(f.ann.work_item(KEY).await.unwrap().item.state, "spec");
    assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 1);
}

#[tokio::test]
async fn factory_mixed_child_ids_cannot_reopen_a_stage() {
    use berth_hub::{RolePhase, RoleSignal};
    let child = "c".repeat(32);
    let id = Some(child.as_str());
    for (started, ended) in [(None, id), (id, None)] {
        let dir = tempfile::tempdir().unwrap();
        let (f, work) = single_session(dir.path(), "plan").await;
        f.ann
            .machine_work_done(&WorkDone {
                id: work.clone(),
                agent: Some("parent".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        let mut signal = RoleSignal {
            work,
            role: "jig:triage".into(),
            phase: RolePhase::Started,
            report: None,
        };
        f.ann.subagent_signal(&signal, started).await.unwrap();
        let payload = json!({"workspace":"default","issue":{"key":KEY}});
        f.ann
            .rule_inbound(&event("tracker.issue_closed", 2, payload))
            .await
            .unwrap();
        signal.phase = RolePhase::Ended;
        signal.report = Some(json!({"status":"done","exit":"spec"}));
        f.ann.subagent_signal(&signal, ended).await.unwrap();
        let item = f.ann.work_item(KEY).await.unwrap();
        assert_eq!(item.item.state, "plan");
        let end = &item
            .log
            .iter()
            .find(|e| e.kind == "role_ended")
            .unwrap()
            .detail;
        assert_eq!(end["stage_state"], "triage");
        assert_eq!(end["subagent"], json!(ended));
        assert_eq!(end["left_stage"], true);
    }
}

#[tokio::test]
async fn factory_mixed_child_ids_allow_current_and_end_only_reports() {
    use berth_hub::{RolePhase, RoleSignal};
    let child = "c".repeat(32);
    let id = Some(child.as_str());
    for (started, ended) in [(Some(None), id), (Some(id), None), (None, id)] {
        let dir = tempfile::tempdir().unwrap();
        let (f, work) = single_session(dir.path(), "closed").await;
        let mut signal = RoleSignal {
            work,
            role: "jig:triage".into(),
            phase: RolePhase::Started,
            report: None,
        };
        if let Some(started) = started {
            f.ann.subagent_signal(&signal, started).await.unwrap();
        }
        signal.phase = RolePhase::Ended;
        signal.report = Some(json!({"status":"done","exit":"spec"}));
        f.ann.subagent_signal(&signal, ended).await.unwrap();
        assert_eq!(f.ann.work_item(KEY).await.unwrap().item.state, "spec");
        assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 1);
    }
}

#[tokio::test]
async fn factory_mixed_child_ids_do_not_guess_between_concurrent_starts() {
    use berth_hub::{RolePhase, RoleSignal};
    let dir = tempfile::tempdir().unwrap();
    let (f, work) = single_session(dir.path(), "closed").await;
    let mut signal = RoleSignal {
        work,
        role: "jig:triage".into(),
        phase: RolePhase::Started,
        report: None,
    };
    let a = "a".repeat(32);
    let b = "b".repeat(32);
    for child in [&a, &b] {
        f.ann.subagent_signal(&signal, Some(child)).await.unwrap();
    }
    signal.phase = RolePhase::Ended;
    signal.report = Some(json!({"status":"done","exit":"spec"}));
    f.ann.role_signal(&signal).await.unwrap();
    let item = f.ann.work_item(KEY).await.unwrap();
    assert_eq!(item.item.state, "triage");
    let end = &item
        .log
        .iter()
        .find(|e| e.kind == "role_ended")
        .unwrap()
        .detail;
    assert!(end["subagent"].is_null());
    assert!(end["stage_state"].is_null());
    let reply = f.ann.subagent_signal(&signal, Some(&a)).await.unwrap();
    assert_eq!(reply["moved"], "spec");
}

#[tokio::test]
async fn factory_upgrades_a_missing_report_across_another_childs_attempt() {
    use berth_hub::{RolePhase, RoleSignal};
    let dir = tempfile::tempdir().unwrap();
    let (mut f, work) = single_session(dir.path(), "closed").await;
    let a = "a".repeat(32);
    let b = "b".repeat(32);
    for (child, phase, report, moved) in [
        (&a, RolePhase::Started, None, None),
        (&a, RolePhase::Ended, None, None),
        (&b, RolePhase::Started, None, None),
        (
            &b,
            RolePhase::Ended,
            Some(json!({"status":"blocked"})),
            None,
        ),
        (
            &a,
            RolePhase::Ended,
            Some(json!({"status":"done","exit":"spec"})),
            Some("spec"),
        ),
    ] {
        let signal = RoleSignal {
            work: work.clone(),
            role: "jig:triage".into(),
            phase,
            report,
        };
        let reply = f.ann.subagent_signal(&signal, Some(child)).await.unwrap();
        assert_eq!(reply["moved"].as_str(), moved);
    }
    f.restart().await;
    assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 2);
    let copy = rusqlite::Connection::open_with_flags(
        dir.path().join("hub.factory.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let count: i64 = copy
        .query_row(
            "SELECT COUNT(*) FROM role_runs WHERE work=?1 AND stage_state='triage' AND
         ((attempt=1 AND subagent=?2 AND status='done')
          OR (attempt=2 AND subagent=?3 AND status='blocked'))",
            [&work, &a, &b],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn factory_requires_a_recognized_status_even_on_unconditional_exits() {
    use berth_hub::{RolePhase, RoleSignal};
    let dir = tempfile::tempdir().unwrap();
    let (f, work) = single_session(dir.path(), "closed").await;
    for (phase, report, moved) in [
        (RolePhase::Started, None, Some("spec")),
        (RolePhase::Ended, Some(json!({"status":"private"})), None),
        (
            RolePhase::Ended,
            Some(json!({"status":"done"})),
            Some("plan"),
        ),
    ] {
        let signal = RoleSignal {
            work: work.clone(),
            role: "jig:planner".into(),
            phase,
            report,
        };
        assert_eq!(
            f.ann.role_signal(&signal).await.unwrap()["moved"].as_str(),
            moved
        );
    }
    assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 1);
}

#[tokio::test]
async fn factory_keeps_the_stage_of_a_corrected_attempt_without_reopening_it() {
    use berth_hub::{RolePhase, RoleSignal};
    for (next, reenter, omit_id) in [
        ("plan", false, false),
        ("closed", false, false),
        ("plan", true, false),
        ("plan", true, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (f, work) = single_session(dir.path(), next).await;
        let child = "c".repeat(32);
        f.ann
            .machine_work_done(&WorkDone {
                id: work.clone(),
                agent: Some("parent".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        let signal = |phase, report| RoleSignal {
            work: work.clone(),
            role: "jig:triage".into(),
            phase,
            report,
        };
        for phase in [RolePhase::Started, RolePhase::Ended] {
            let id = (phase == RolePhase::Started || !omit_id).then_some(child.as_str());
            f.ann
                .subagent_signal(&signal(phase, None), id)
                .await
                .unwrap();
        }
        let payload = json!({"workspace":"default","issue":{"key":KEY}});
        f.ann
            .rule_inbound(&event("tracker.issue_closed", 2, payload))
            .await
            .unwrap();
        if reenter {
            let retry = signal(RolePhase::Started, None);
            f.ann
                .subagent_signal(&retry, Some(&"d".repeat(32)))
                .await
                .unwrap();
        }
        let done = signal(
            RolePhase::Ended,
            Some(json!({"status":"done","exit":"spec"})),
        );
        assert_eq!(
            f.ann.subagent_signal(&done, Some(&child)).await.unwrap()["followed"],
            true
        );
        let item = f.ann.work_item(KEY).await.unwrap();
        assert_eq!(item.item.state, if reenter { "triage" } else { next });
        let correction = &item
            .log
            .iter()
            .rev()
            .find(|e| e.kind == "role_ended")
            .unwrap()
            .detail;
        assert_eq!(correction["status"], "done");
        assert_eq!(correction["stage_state"], "triage");
        assert_eq!(f.ann.factory().await.unwrap().roles[0].runs, 1);
    }
}

#[tokio::test]
async fn factory_deduplicates_an_owned_child_across_retries_and_restart() {
    use berth_hub::{RolePhase, RoleSignal};
    let dir = tempfile::tempdir().unwrap();
    let (mut f, work) = single_session(dir.path(), "closed").await;
    let signal = |phase, report| RoleSignal {
        work: work.clone(),
        role: "jig:triage".to_owned(),
        phase,
        report,
    };
    let start = signal(RolePhase::Started, None);
    let invalid = signal(
        RolePhase::Ended,
        Some(json!({"status":"private","summary":"private"})),
    );
    let valid = signal(RolePhase::Ended, Some(report(json!({"exit":"spec"}))));
    let url = format!("http://{}", f.hub.addr);
    let (id, token) = HubClient::pair(&url, "guest").await.unwrap();
    HubClient::new(&url, "admin-secret")
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id,
            role: "guest".into(),
        })
        .await
        .unwrap();
    let guest = HubClient::new(&url, &token).unwrap();
    assert!(guest.factory().await.is_err());
    assert_eq!(guest.role_signal(&valid).await.unwrap()["followed"], false);
    let unknown = RoleSignal {
        role: "unknown".into(),
        ..valid.clone()
    };
    assert_eq!(
        f.ann.role_signal(&unknown).await.unwrap()["followed"],
        false
    );
    assert!(f.ann.factory().await.unwrap().roles.is_empty());
    let first = "a".repeat(32);
    let second = "b".repeat(32);
    for event in [&start, &invalid] {
        f.ann.subagent_signal(event, Some(&first)).await.unwrap();
    }
    let missing = signal(RolePhase::Ended, None);
    for event in [&start, &missing, &valid] {
        f.ann.subagent_signal(event, Some(&second)).await.unwrap();
    }
    f.ann
        .machine_work_done(&WorkDone {
            id: work.clone(),
            agent: Some("parent".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    f.restart().await;
    for (event, child) in [
        (&start, &first),
        (&invalid, &first),
        (&valid, &second),
        (&missing, &second),
    ] {
        f.ann.subagent_signal(event, Some(child)).await.unwrap();
    }
    let item = f.ann.work_item(KEY).await.unwrap();
    assert_eq!(item.item.state, "spec");
    assert!(!json!(item.log).to_string().contains("private"));
    let view = f.ann.factory().await.unwrap();
    assert_eq!(view.roles[0].runs, 2);
    let db = rusqlite::Connection::open_with_flags(
        dir.path().join("hub.factory.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM role_runs WHERE parent_agent='parent' AND work=?1 AND
         ((attempt=1 AND subagent=?2 AND outcome='invalid' AND status IS NULL)
          OR (attempt=2 AND subagent=?3 AND outcome='reported' AND status='done'))",
            [&work, &first, &second],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 2);
}
