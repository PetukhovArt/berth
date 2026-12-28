use super::*;
use berth_core::blueprint::SessionMode;
use berth_hub::{
    FactoryActor, QueuedWork, RolePhase, RoleSignal, KIND_ANSWER, KIND_MESSAGE, KIND_REQUEST,
    RULE_TAG,
};
use std::path::PathBuf;

struct Stand {
    _dir: tempfile::TempDir,
    db: PathBuf,
    hub: Hub,
    client: HubClient,
    token: String,
    forge: &'static str,
    taken: Vec<String>,
    prompts_observed: Option<bool>,
}

const GITHUB: (&str, &str) = ("github.com", "github:org/app");
const GITLAB: (&str, &str) = ("lab.example.org", "gitlab:lab.example.org/org/app");

fn compiled(session: SessionMode) -> Vec<Value> {
    let mut source =
        blueprint::read(include_str!("../fixtures/first-path.blueprint.json"), None).unwrap();
    for event in [
        json!({"on":"mr.merged","in":["triage","spec","plan"],"to":"closed"}),
        json!({"on":"ticket.closed","to":"closed"}),
    ] {
        source
            .blueprint
            .events
            .push(serde_json::from_value(event).unwrap());
    }
    source.blueprint.extensions.insert(
        "x-execution".into(),
        json!({"profile":"night-shift","start":"triage"}),
    );
    let mut runner = blueprint::Runner::new("app");
    runner.session = Some(session);
    runner.binding = Some(blueprint::Binding {
        workspace: "default".into(),
        tracker: "org/app".into(),
        forge: "org/app".into(),
    });
    let rules = source.compile(&runner).unwrap();
    rules.into_iter().map(|rule| json!(rule)).collect()
}

fn usage(tokens: u64) -> Value {
    json!({"by_model":[{"model":"m","input":tokens,"output":0,"cache_read":0,
        "cache_write_5m":0,"cache_write_1h":0}]})
}

async fn posted_by_a_rule(client: &HubClient, channel: &str, text: &str) -> berth_hub::Event {
    let rule = json!({"v":1,"name":"says","trigger":{"on":"app.called"},
        "reaction":{"steps":[{"post":{"channel":channel,"text":text}}]}});
    client.publish_rule(&rule).await.unwrap();
    let called = RuleEvent {
        id: "said".into(),
        source: Source::new("app", ""),
        at_ms: 1,
        kind: "app.called".into(),
        payload: json!({}),
    };
    client.rule_inbound(&called).await.unwrap();
    for _ in 0..100 {
        let posts = client.read(channel, 0, None).await.unwrap();
        if let Some(post) = posts.into_iter().find(|p| p.has_tag(RULE_TAG)) {
            return post;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the rule did not post");
}

impl Stand {
    async fn new(session: SessionMode, (host, forge): (&str, &'static str), own: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("hub.db");
        let (hub, client, token) = setup(&db, host, own).await;
        for rule in compiled(session) {
            client.publish_rule(&rule).await.unwrap();
        }
        Self {
            _dir: dir,
            db,
            hub,
            client,
            token,
            forge,
            taken: Vec::new(),
            prompts_observed: None,
        }
    }

    async fn event(&self, kind: &str, key: &str, id: &str, more: Value) {
        let mut payload = json!({"workspace":"default","issue":{"key":key},"work_item":key});
        payload
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let event = RuleEvent {
            id: format!("{key}:{kind}@{id}"),
            source: Source::new(kind.split('.').next().unwrap(), ""),
            at_ms: 1,
            kind: kind.into(),
            payload,
        };
        self.client.rule_inbound(&event).await.unwrap();
    }

    async fn work(&mut self) -> QueuedWork {
        for _ in 0..100 {
            let queued = self.client.machine_work(MACHINE).await.unwrap();
            if let Some(work) = queued.into_iter().find(|w| !self.taken.contains(&w.id)) {
                self.taken.push(work.id.clone());
                return work;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("no work came: {:?}", self.view().await);
    }

    async fn take(&mut self, key: &str, id: &str) -> QueuedWork {
        self.event("tracker.issue_taken", key, id, json!({})).await;
        self.work().await
    }

    async fn receipt(&self, work: &QueuedWork, agent: &str, report: Option<Value>, tokens: u64) {
        let done = json!({"id":work.id,"agent":agent,"report":report,
            "prompts_observed":self.prompts_observed,
            "spent":{"duration_ms":1,"tokens":usage(tokens)}});
        self.client
            .machine_work_done(&serde_json::from_value(done).unwrap())
            .await
            .unwrap();
    }

    async fn action(&self, id: &str, about: Value, kind: &str, actor: &str) {
        let mut payload = json!({"kind":kind,"actor":actor,"session":"agent-1"});
        payload
            .as_object_mut()
            .unwrap()
            .extend(about.as_object().unwrap().clone());
        let event = RuleEvent {
            id: id.into(),
            source: Source::new("factory", ""),
            at_ms: 7,
            kind: "factory.action".into(),
            payload,
        };
        self.client.rule_inbound(&event).await.unwrap();
    }

    async fn role(&self, work: &QueuedWork, role: &str, phase: RolePhase, report: Option<Value>) {
        let signal = RoleSignal {
            work: work.id.clone(),
            role: role.into(),
            phase,
            report,
        };
        self.client.role_signal(&signal).await.unwrap();
    }

    async fn walk_single(&mut self, key: &str, id: &str) -> QueuedWork {
        let work = self.take(key, id).await;
        self.receipt(&work, &format!("lead-{key}-{id}"), None, 1)
            .await;
        self.role(&work, "jig:triage", RolePhase::Ended, Some(ready()))
            .await;
        self.role(&work, "jig:planner", RolePhase::Ended, Some(planned()))
            .await;
        work
    }

    async fn walk_per_stage(&mut self, key: &str, id: &str) {
        let triage = self.take(key, id).await;
        self.receipt(&triage, &format!("triage-{key}-{id}"), Some(ready()), 100)
            .await;
        let plan = self.work().await;
        self.receipt(&plan, &format!("plan-{key}-{id}"), Some(planned()), 20)
            .await;
        self.settles(key, "plan").await;
    }

    async fn settles(&self, key: &str, state: &str) {
        for _ in 0..100 {
            if self.client.work_item(key).await.unwrap().item.state == state {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{key} never reached {state}: {:?}", self.view().await);
    }

    async fn answer(&self, key: &str, text: &str) {
        let card = self.client.work_item(key).await.unwrap().item.card;
        let seq = card.expect("an open card").seq.to_string();
        self.client
            .publish(key, KIND_ANSWER, text, &[vec!["e".into(), seq]], None)
            .await
            .unwrap();
    }

    fn observe(&self, key: &str, number: u64, merged: bool) -> bool {
        let project = TrackerProject::parse(self.forge).unwrap();
        let created = now(&self.db);
        let open = FactoryWatch {
            key,
            number,
            ..open_request(&project, &created)
        };
        let seen = self.hub.observe_factory_mr(&self.token, open).unwrap();
        if !merged {
            return seen;
        }
        let watch = FactoryWatch {
            merged_at: Some(&created),
            ..open
        };
        self.hub.observe_factory_mr(&self.token, watch).unwrap()
    }

    fn sql(&self, sql: &str) {
        Connection::open(&self.db)
            .unwrap()
            .execute_batch(sql)
            .unwrap();
    }

    async fn view(&self) -> Value {
        json!(self.client.factory().await.unwrap())
    }

    async fn deliveries(&self, key: &str) -> Vec<Value> {
        let view = self.view().await;
        let all = view["deliveries"]
            .as_array()
            .expect("the hub reports deliveries");
        all.iter().filter(|d| d["key"] == key).cloned().collect()
    }

    async fn delivery(&self, key: &str) -> Value {
        let mut found = self.deliveries(key).await;
        assert_eq!(found.len(), 1, "{found:?}");
        found.remove(0)
    }
}

fn ready() -> Value {
    json!({"status":"done","exit":"spec"})
}

fn planned() -> Value {
    json!({"status":"done","card":"plan","goal":"g"})
}

fn assert_facts(delivery: &Value, facts: Value) {
    for (name, want) in facts.as_object().unwrap() {
        assert_eq!(&delivery[name], want, "{name} in {delivery}");
    }
}

#[tokio::test]
async fn a_clean_merge_is_a_first_pass_in_both_modes_on_both_forges() {
    for forge in [GITHUB, GITLAB] {
        let mut s = Stand::new(SessionMode::Single, forge, true).await;
        s.prompts_observed = Some(true);
        s.walk_single(KEY, "1").await;
        assert!(s.observe(KEY, 42, true));
        let d = s.delivery(KEY).await;
        assert_facts(
            &d,
            json!({"mode":"single","first_pass":true,"first_pass_gap":null,"rework":0,
                "failed_stages":[],"tokens":null,"owner_answers":0,"automatic_retries":0,
                "state":"plan"}),
        );
        assert!(d["merged_at"].as_i64() >= d["started_at"].as_i64());

        let mut s = Stand::new(SessionMode::PerStage, forge, true).await;
        s.prompts_observed = Some(true);
        s.walk_per_stage(KEY, "1").await;
        s.answer(KEY, "approve").await;
        s.settles(KEY, "examine").await;
        assert!(s.observe(KEY, 42, true));
        assert_facts(
            &s.delivery(KEY).await,
            json!({"mode":"per_stage","first_pass":true,"rework":0,"tokens":120,
                "owner_answers":1,"state":"examine"}),
        );
    }
}

#[tokio::test]
async fn any_return_to_the_factory_ends_the_first_pass() {
    let mut s = Stand::new(SessionMode::PerStage, GITHUB, true).await;
    s.prompts_observed = Some(true);
    s.walk_per_stage(KEY, "1").await;
    s.answer(KEY, "reject").await;
    let again = s.work().await;
    s.receipt(&again, &format!("plan-{KEY}-1"), Some(planned()), 50)
        .await;
    s.settles(KEY, "plan").await;
    assert_eq!(s.delivery(KEY).await["rework"], 1);
    s.answer(KEY, "reject").await;
    let again = s.work().await;
    s.receipt(&again, &format!("plan-{KEY}-1"), Some(planned()), 60)
        .await;
    s.settles(KEY, "plan").await;
    assert!(s.observe(KEY, 42, true));
    assert_facts(
        &s.delivery(KEY).await,
        json!({"first_pass":false,"first_pass_gap":null,"rework":2,"tokens":null,"owner_answers":2}),
    );

    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    let work = s.walk_single(KEY, "1").await;
    s.role(&work, "jig:planner", RolePhase::Started, None).await;
    let verdict = json!({"status":"issues"});
    s.role(&work, "jig:planner", RolePhase::Ended, Some(verdict))
        .await;
    assert!(s.observe(KEY, 42, true));
    assert_facts(
        &s.delivery(KEY).await,
        json!({"first_pass":false,"rework":1,
            "failed_stages":[{"stage":"spec","role":"jig:planner","count":1}]}),
    );
}

#[tokio::test]
async fn a_merge_request_sent_back_by_a_reviewer_is_not_a_first_pass() {
    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    s.walk_single(KEY, "1").await;
    let returned = json!({"v":1,"name":"returned",
        "trigger":{"on":"forge.returned","work_item":"{{payload.work_item}}"},
        "reaction":{"steps":[{"post":{"channel":"{{work_item.key}}","text":"returned"}}]}});
    s.client.publish_rule(&returned).await.unwrap();
    s.event("forge.returned", KEY, "1", json!({})).await;
    assert!(s.observe(KEY, 42, true));
    assert_facts(
        &s.delivery(KEY).await,
        json!({"first_pass":false,"rework":0}),
    );
}

#[tokio::test]
async fn missing_role_evidence_leaves_the_first_pass_unknown() {
    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    let work = s.walk_single(KEY, "1").await;
    assert_facts(
        &s.delivery(KEY).await,
        json!({"merged_at":null,"first_pass":null,"first_pass_gap":"not_merged"}),
    );
    assert!(s.observe(KEY, 42, true));
    s.role(&work, "jig:other", RolePhase::Started, None).await;
    assert_eq!(s.delivery(KEY).await["first_pass"], true);
    s.sql(&format!(
        "INSERT INTO work_item_log (key,n,at,kind,run,detail)
         SELECT key,max(n)+1,max(at),'role_started',
           (SELECT run FROM work_item_log WHERE key='{KEY}' AND kind='run_started' LIMIT 1),
           '{{\"role\":\"jig:planner\"}}' FROM work_item_log WHERE key='{KEY}'"
    ));
    assert_facts(
        &s.delivery(KEY).await,
        json!({"first_pass":null,"first_pass_gap":"role_unfinished"}),
    );

    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    let work = s.take(KEY, "1").await;
    s.receipt(&work, "lead", None, 1).await;
    assert!(s.observe(KEY, 42, true));
    let gap = |code: &str| json!({"first_pass":null,"first_pass_gap":code});
    assert_facts(&s.delivery(KEY).await, gap("no_role_reports"));
    s.role(&work, "jig:triage", RolePhase::Ended, None).await;
    assert_facts(&s.delivery(KEY).await, gap("role_report_missing"));
    s.role(&work, "jig:triage", RolePhase::Ended, Some(ready()))
        .await;
    assert_eq!(s.delivery(KEY).await["first_pass"], true);
}

#[tokio::test]
async fn a_second_intake_is_a_delivery_of_its_own() {
    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    s.walk_single(KEY, "1").await;
    assert!(s.observe(KEY, 42, true));
    s.event("tracker.issue_closed", KEY, "1", json!({})).await;
    s.settles(KEY, "closed").await;
    let first = s.delivery(KEY).await;
    let work = s.take(KEY, "2").await;
    s.receipt(&work, "lead-2", None, 1).await;
    let both = s.deliveries(KEY).await;
    assert_eq!(both.len(), 2, "{both:?}");
    let (old, new): (Vec<&Value>, Vec<&Value>) =
        both.iter().partition(|d| d["run"] == first["run"]);
    assert_eq!(old, [&first]);
    assert_facts(
        new[0],
        json!({"merged_at":null,"state":"triage","rework":0,"first_pass_gap":"not_merged"}),
    );
    assert!(s.view().await["items"][0]["merged"].is_null());
}

#[tokio::test]
async fn a_member_sees_only_the_deliveries_of_their_own_runs() {
    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    s.walk_single(KEY, "1").await;
    assert!(s.observe(KEY, 42, true));
    let url = format!("http://{}", s.hub.addr);
    let (member, token) = HubClient::pair(&url, "bob").await.unwrap();
    let admin = HubClient::new(&url, &s.hub.admin_token).unwrap();
    let role = AdminChange::SetRole {
        member,
        role: "admin".into(),
    };
    admin.admin_change(&role).await.unwrap();
    let bob = HubClient::new(&url, &token).unwrap();
    assert_eq!(json!(bob.factory().await.unwrap())["deliveries"], json!([]));
    bob.publish_rule(&json!({"v":1,"name":"mine",
        "trigger":{"on":"tracker.issue_taken","work_item":"{{payload.issue.key}}"},
        "reaction":{"steps":[{"post":{"channel":"rules","text":"taken"}}]}}))
        .await
        .unwrap();
    let theirs = std::mem::replace(&mut s.client, bob);
    s.event("tracker.issue_taken", "org/app#9", "1", json!({}))
        .await;
    let view = s.view().await;
    assert_eq!(view["deliveries"].as_array().unwrap().len(), 1);
    assert_eq!(view["deliveries"][0]["key"], "org/app#9");
    assert_facts(
        &view["deliveries"][0],
        json!({"mode":null,"profile":null,"rework":null,"tokens":null,"owner_answers":null}),
    );
    s.client = theirs;
    assert_eq!(s.delivery(KEY).await["first_pass"], true);
    assert!(s.deliveries("org/app#9").await.is_empty());
}

#[tokio::test]
async fn a_deleted_rule_leaves_its_facts_and_nulls_only_what_it_took_away() {
    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    s.walk_single(KEY, "1").await;
    assert!(s.observe(KEY, 42, true));
    let taken = s.take("org/app#5", "1").await;
    s.receipt(&taken, "lead-5", None, 1).await;
    let before = s.delivery(KEY).await;
    assert_eq!(s.delivery("org/app#5").await["mode"], "single");
    for rule in s.client.rules().await.unwrap() {
        s.client.delete_rule(&rule.id).await.unwrap();
    }
    assert_eq!(s.delivery(KEY).await, before);
    assert_eq!(before["profile"], "night-shift");
    s.sql(
        "UPDATE work_item_log SET detail=json_remove(detail,'$.mode','$.profile')
         WHERE kind='run_started'",
    );
    assert_facts(
        &s.delivery("org/app#5").await,
        json!({"mode":null,"profile":null}),
    );
}

#[tokio::test]
async fn answers_late_answers_and_retries_are_separate_facts() {
    let mut s = Stand::new(SessionMode::PerStage, GITHUB, true).await;
    s.prompts_observed = Some(true);
    let first = s.take(KEY, "1").await;
    s.receipt(&first, "a", None, 1).await;
    let second = s.work().await;
    s.receipt(&second, "b", Some(ready()), 1).await;
    let plan = s.work().await;
    s.receipt(&plan, "c", Some(planned()), 1).await;
    s.settles(KEY, "plan").await;
    let seq = s
        .client
        .work_item(KEY)
        .await
        .unwrap()
        .item
        .card
        .unwrap()
        .seq;
    s.answer(KEY, "approve").await;
    s.settles(KEY, "examine").await;
    let late = [vec!["e".into(), seq.to_string()]];
    s.client
        .publish(KEY, KIND_ANSWER, "reject", &late, None)
        .await
        .unwrap();
    for _ in 0..100 {
        let log = s.client.work_item(KEY).await.unwrap().log;
        if log.iter().any(|e| e.kind == "late_answer") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(s.observe(KEY, 42, true));
    assert_facts(
        &s.delivery(KEY).await,
        json!({"owner_answers":1,"automatic_retries":1,"first_pass":true,"tokens":null}),
    );
    let posts = s.client.read(KEY, 0, None).await.unwrap();
    let late = posts.iter().find(|p| p.content.contains("later answer"));
    assert!(late.expect("the late note").has_tag(RULE_TAG));
}

#[tokio::test]
async fn a_manual_retry_is_not_an_automatic_one() {
    let mut s = Stand::new(SessionMode::PerStage, GITHUB, true).await;
    s.prompts_observed = Some(true);
    let mut work = s.take(KEY, "1").await;
    for _ in 0..2 {
        s.receipt(&work, "a", None, 1).await;
        work = s.work().await;
    }
    s.receipt(&work, "a", None, 1).await;
    let counts = |interventions: i64| json!({"automatic_retries":2,"interventions":interventions});
    assert_facts(&s.delivery(KEY).await, counts(0));
    s.client
        .retry_work_item(KEY, FactoryActor::Owner)
        .await
        .unwrap();
    let work = s.work().await;
    s.receipt(&work, "b", Some(ready()), 1).await;
    let plan = s.work().await;
    s.receipt(&plan, "c", Some(planned()), 1).await;
    s.settles(KEY, "plan").await;
    assert_facts(&s.delivery(KEY).await, counts(1));
}

#[tokio::test]
async fn interventions_count_only_owner_actions_of_a_fully_observed_delivery() {
    for session in [SessionMode::Single, SessionMode::PerStage] {
        let mut s = Stand::new(session, GITHUB, true).await;
        s.prompts_observed = Some(true);
        let work = match session {
            SessionMode::Single => s.walk_single(KEY, "1").await.id,
            SessionMode::PerStage => {
                s.walk_per_stage(KEY, "1").await;
                s.taken[0].clone()
            }
        };
        assert!(s.observe(KEY, 42, true));
        let counts =
            |n: i64| json!({"interventions":n,"interventions_gap":null,"recorded_interventions":n});
        assert_facts(&s.delivery(KEY).await, counts(0));
        let of_work = json!({"work":work});
        for _ in 0..2 {
            s.action("a1", of_work.clone(), "message", "owner").await;
        }
        s.action("a2", json!({"work_item":KEY}), "message", "owner")
            .await;
        let answers = s.delivery(KEY).await["owner_answers"].as_i64().unwrap();
        s.action("a3", of_work.clone(), "answer", "owner").await;
        assert_eq!(s.delivery(KEY).await["owner_answers"], answers + 1);
        s.action("a4", of_work.clone(), "message", "agent").await;
        s.action("a5", of_work.clone(), "message", "other").await;
        s.action("a6", json!({"work":"mw-unknown"}), "message", "owner")
            .await;
        assert_facts(&s.delivery(KEY).await, counts(2));
        s.action("a7", of_work, "message", "unknown").await;
        assert_facts(
            &s.delivery(KEY).await,
            json!({"interventions":null,"interventions_gap":"actor_unknown",
                "recorded_interventions":2,"first_pass":true}),
        );
        let log = s.client.work_item(KEY).await.unwrap().log;
        let kept = log.iter().find(|e| e.kind == "action").unwrap();
        assert_eq!(
            kept.detail,
            json!({"event":"a1","kind":"message","actor":"owner","session":"agent-1","at":7})
        );
    }
}

#[tokio::test]
async fn a_session_that_cannot_observe_prompts_leaves_interventions_unknown() {
    for (observed, gap) in [
        (None, "not_recorded"),
        (Some(false), "session_unobservable"),
    ] {
        let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
        s.prompts_observed = observed;
        let work = s.walk_single(KEY, "1").await;
        s.action("a1", json!({"work":work.id}), "message", "owner")
            .await;
        s.action("a2", json!({"work":work.id}), "answer", "owner")
            .await;
        assert_facts(
            &s.delivery(KEY).await,
            json!({"interventions":null,"interventions_gap":gap,"recorded_interventions":1,
                "owner_answers":null}),
        );
    }
    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    s.prompts_observed = Some(true);
    let work = s.walk_single(KEY, "1").await;
    s.action("a1", json!({"work":work.id}), "unobserved", "unknown")
        .await;
    assert_eq!(
        s.delivery(KEY).await["interventions_gap"],
        "session_unobservable"
    );
}

#[tokio::test]
async fn a_retry_or_a_decision_without_a_known_author_is_not_an_owner_action() {
    let mut s = Stand::new(SessionMode::PerStage, GITHUB, true).await;
    s.prompts_observed = Some(true);
    let mut work = s.take(KEY, "1").await;
    for _ in 0..2 {
        s.receipt(&work, "a", None, 1).await;
        work = s.work().await;
    }
    s.receipt(&work, "a", None, 1).await;
    let unknown = json!({"interventions":null,"interventions_gap":"actor_unknown",
        "recorded_interventions":0});
    assert_eq!(s.delivery(KEY).await["interventions"], 0);
    s.client
        .retry_work_item(KEY, FactoryActor::Unknown)
        .await
        .unwrap();
    let work = s.work().await;
    s.receipt(&work, "b", Some(ready()), 1).await;
    let plan = s.work().await;
    s.receipt(&plan, "c", Some(planned()), 1).await;
    s.settles(KEY, "plan").await;
    assert_facts(&s.delivery(KEY).await, unknown.clone());

    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    s.prompts_observed = Some(true);
    s.walk_single(KEY, "1").await;
    assert_eq!(s.delivery(KEY).await["interventions"], 0);
    let decide = |by| s.client.decide_work_item(KEY, "use blue", by);
    decide(FactoryActor::Agent).await.unwrap();
    decide(FactoryActor::Automatic).await.unwrap();
    assert_eq!(s.delivery(KEY).await["interventions"], 0);
    decide(FactoryActor::Owner).await.unwrap();
    assert_eq!(s.delivery(KEY).await["interventions"], 1);
    decide(FactoryActor::Unknown).await.unwrap();
    assert_facts(
        &s.delivery(KEY).await,
        json!({"interventions":null,"interventions_gap":"actor_unknown",
            "recorded_interventions":1}),
    );
}

#[tokio::test]
async fn another_member_cannot_add_actions_to_a_delivery() {
    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    s.prompts_observed = Some(true);
    let work = s.walk_single(KEY, "1").await;
    let url = format!("http://{}", s.hub.addr);
    let (member, token) = HubClient::pair(&url, "bob").await.unwrap();
    let admin = HubClient::new(&url, &s.hub.admin_token).unwrap();
    let role = AdminChange::SetRole {
        member,
        role: "admin".into(),
    };
    admin.admin_change(&role).await.unwrap();
    let bob = HubClient::new(&url, &token).unwrap();
    let ann = std::mem::replace(&mut s.client, bob);
    s.action("b1", json!({"work":work.id}), "message", "owner")
        .await;
    s.action("b2", json!({"work_item":KEY}), "message", "owner")
        .await;
    s.client = ann;
    assert_eq!(s.delivery(KEY).await["interventions"], 0);
}

#[tokio::test]
async fn an_owner_message_on_a_teammates_machine_counts_only_when_the_hub_finds_it() {
    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    s.prompts_observed = Some(true);
    let work = s.walk_single(KEY, "1").await;
    let cards = s.delivery(KEY).await["owner_answers"].as_i64().unwrap();
    let url = format!("http://{}", s.hub.addr);
    let (member, token) = HubClient::pair(&url, "bob").await.unwrap();
    let admin = HubClient::new(&url, &s.hub.admin_token).unwrap();
    let role = AdminChange::SetRole {
        member: member.clone(),
        role: "admin".into(),
    };
    admin.admin_change(&role).await.unwrap();
    let bob = HubClient::new(&url, &token).unwrap();
    let agent = bob.register_agent("agent-1", None).await.unwrap();
    s.sql(&format!(
        "UPDATE machines SET member='{member}' WHERE id='{MACHINE}'"
    ));
    s.client.create_channel("notes").await.unwrap();
    s.client.add_member("notes", &member).await.unwrap();
    let mut seqs = Vec::new();
    let to_agent = vec!["p".to_owned(), agent.clone()];
    for tags in [vec![to_agent.clone()], Vec::new()] {
        let posted = s
            .client
            .publish("notes", KIND_MESSAGE, "use blue", &tags, None)
            .await
            .unwrap();
        seqs.push(posted.seq);
    }
    let by_rule = posted_by_a_rule(&s.client, "notes", "@agent-1 use blue").await;
    assert!(by_rule.tags.contains(&to_agent), "{by_rule:?}");
    seqs.push(by_rule.seq);
    let about = |seq: i64| json!({"work":work.id,"message":{"channel":"notes","seq":seq}});
    let asked = bob
        .publish("notes", KIND_REQUEST, "Which colour?", &[], Some(&agent))
        .await
        .unwrap();
    let to_it = [vec!["e".to_owned(), asked.seq.to_string()]];
    let answer = s
        .client
        .publish("notes", KIND_ANSWER, "1", &to_it, None)
        .await
        .unwrap();
    let ann = std::mem::replace(&mut s.client, bob);
    s.action("q1", about(answer.seq), "answer", "other").await;
    s.action("b1", about(seqs[0]), "message", "other").await;
    s.action("b2", about(seqs[0]), "message", "owner").await;
    s.action("b3", json!({"work":work.id}), "message", "owner")
        .await;
    s.action("b5", about(seqs[2]), "message", "owner").await;
    let bob = std::mem::replace(&mut s.client, ann);
    assert_facts(
        &s.delivery(KEY).await,
        json!({"interventions":1,"recorded_interventions":1,"owner_answers":cards + 1}),
    );
    let ann = std::mem::replace(&mut s.client, bob);
    s.action("b4", about(seqs[1]), "message", "owner").await;
    s.action("q2", json!({"work":work.id}), "answer", "other")
        .await;
    s.client = ann;
    assert_facts(
        &s.delivery(KEY).await,
        json!({"interventions":null,"interventions_gap":"actor_unknown",
            "recorded_interventions":1,"owner_answers":null}),
    );
}

#[tokio::test]
async fn an_action_that_fits_two_intakes_leaves_both_unknown() {
    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    s.prompts_observed = Some(true);
    let first = s.walk_single(KEY, "1").await;
    assert!(s.observe(KEY, 42, true));
    s.event("tracker.issue_closed", KEY, "1", json!({})).await;
    s.settles(KEY, "closed").await;
    let work = s.take(KEY, "2").await;
    s.receipt(&work, "lead-2", None, 1).await;
    s.action("late", json!({"work":first.id}), "message", "owner")
        .await;
    let counts = |all: Vec<Value>| -> Vec<(bool, Value)> {
        all.iter()
            .map(|d| (d["merged_at"].is_null(), d["interventions"].clone()))
            .collect()
    };
    let mut both = counts(s.deliveries(KEY).await);
    both.sort_by_key(|(open, _)| *open);
    assert_eq!(both, [(false, json!(1)), (true, json!(0))]);
    s.action("by-agent", json!({"work_item":KEY}), "message", "agent")
        .await;
    assert_eq!(counts(s.deliveries(KEY).await).len(), 2);
    s.action("whose", json!({"work_item":KEY}), "answer", "owner")
        .await;
    for delivery in s.deliveries(KEY).await {
        let unknown = json!({"owner_answers":null,"interventions_gap":null});
        assert_facts(&delivery, unknown);
    }
    s.action("lost", json!({"work_item":KEY}), "message", "owner")
        .await;
    for delivery in s.deliveries(KEY).await {
        assert_facts(
            &delivery,
            json!({"interventions":null,"interventions_gap":"session_unobservable"}),
        );
    }
}

#[tokio::test]
async fn an_intake_older_than_the_recording_is_never_exact() {
    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    s.prompts_observed = Some(true);
    s.walk_single(KEY, "1").await;
    assert_eq!(s.delivery(KEY).await["interventions"], 0);
    s.sql("UPDATE work_item_log SET at=at-100000 WHERE kind='run_started'");
    assert_facts(
        &s.delivery(KEY).await,
        json!({"interventions":null,"interventions_gap":"not_recorded"}),
    );
}

#[tokio::test]
async fn a_team_hub_says_that_it_cannot_observe_merges() {
    let mut s = Stand::new(SessionMode::Single, GITHUB, false).await;
    s.walk_single(KEY, "1").await;
    assert!(!s.observe(KEY, 42, true));
    assert_facts(
        &s.delivery(KEY).await,
        json!({"merged_at":null,"first_pass":null,"first_pass_gap":"merge_not_observable"}),
    );
}

#[tokio::test]
async fn an_older_hub_does_not_look_like_a_hub_without_deliveries() {
    let older: berth_hub::FactoryView =
        serde_json::from_value(json!({"items":[],"roles":[],"outliers":[]})).unwrap();
    assert!(json!(older).get("deliveries").is_none());
}

#[tokio::test]
async fn a_period_of_mixed_deliveries_reads_the_same_twice() {
    let mut s = Stand::new(SessionMode::Single, GITHUB, true).await;
    s.prompts_observed = Some(true);
    s.walk_single("org/app#1", "1").await;
    assert!(s.observe("org/app#1", 41, true));
    let work = s.walk_single("org/app#2", "1").await;
    s.action("m1", json!({"work":work.id}), "message", "owner")
        .await;
    s.role(&work, "jig:planner", RolePhase::Started, None).await;
    s.role(&work, "jig:planner", RolePhase::Ended, Some(planned()))
        .await;
    assert!(s.observe("org/app#2", 42, true));
    s.prompts_observed = Some(false);
    let work = s.take("org/app#3", "1").await;
    s.receipt(&work, "lead-3", None, 1).await;
    s.prompts_observed = Some(true);
    s.role(&work, "jig:triage", RolePhase::Ended, None).await;
    assert!(s.observe("org/app#3", 43, true));
    s.walk_single("org/app#4", "1").await;
    let steered = s.walk_single("org/app#6", "1").await;
    for id in ["c1", "c2"] {
        s.action(id, json!({"work":steered.id}), "message", "owner")
            .await;
    }
    assert!(s.observe("org/app#6", 46, true));
    s.walk_single("org/app#5", "1").await;
    assert!(s.observe("org/app#5", 45, true));
    let month = 30 * 24 * 60 * 60 * 1000i64;
    s.sql(&format!(
        "UPDATE work_item_log SET at=at-{month}, detail=CASE kind WHEN 'forge_merged'
           THEN json_set(detail,'$.merged_at',json_extract(detail,'$.merged_at')-{month})
           ELSE detail END WHERE key='org/app#5';
         UPDATE meta SET v=v-{month} WHERE k='factory_actions_since'"
    ));
    let view = s.view().await;
    println!("SAMPLE {view}");
    let keys: Vec<&str> = view["deliveries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys.last(), Some(&"org/app#5"));
    assert_eq!(keys.len(), 6);
    assert_eq!(s.view().await, view);
}
