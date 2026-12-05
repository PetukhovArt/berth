use berth_core::rules::filter::RuleEvent;
use berth_core::rules::{parse_rule, StepState};
use berth_core::watcher::Source;
use berth_hub::client::HubClient;
use berth_hub::{
    serve, AdminChange, Event, Next, RuleFrame, RuleNext, RuleSubscription, Subscription,
};
use serde_json::{json, Value};

async fn person(url: &str, name: &str) -> (String, HubClient) {
    let (id, token) = HubClient::pair(url, name).await.unwrap();
    let admin = HubClient::new(url, "admin-secret").unwrap();
    admin
        .admin_change(&AdminChange::SetRole {
            member: id.clone(),
            role: "member".into(),
        })
        .await
        .unwrap();
    (id, HubClient::new(url, &token).unwrap())
}

async fn event(subscription: &mut Subscription) -> Event {
    match subscription.next().await.unwrap() {
        Next::Event(event) => event,
        other => panic!("expected an event, got {other:?}"),
    }
}

#[tokio::test]
async fn a_subscriber_gets_new_events_live_and_catches_up_after_a_reconnect() {
    let dir = tempfile::tempdir().unwrap();
    let hub = serve(
        &dir.path().join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Some("admin-secret".into()),
        None,
    )
    .await
    .unwrap();
    let url = format!("http://{}", hub.addr);
    let (_a, ann) = person(&url, "ann").await;
    let (bob_id, bob) = person(&url, "bob").await;
    ann.create_channel("PROJ-1").await.unwrap();
    ann.create_channel("SECRET").await.unwrap();
    ann.add_member("PROJ-1", &bob_id).await.unwrap();
    let before = ann.post("PROJ-1", "before", None).await.unwrap();

    let mut live = bob.subscribe(None).await.unwrap();
    ann.post("SECRET", "not for bob", None).await.unwrap();
    let first = ann.post("PROJ-1", "one", None).await.unwrap();
    let got = event(&mut live).await;
    assert_eq!((got.seq, got.content.as_str()), (first.seq, "one"));
    drop(live);

    ann.post("PROJ-1", "two", None).await.unwrap();
    ann.post("SECRET", "still not", None).await.unwrap();
    let mut again = bob.subscribe(Some(before.seq)).await.unwrap();
    let mut seen = Vec::new();
    for _ in 0..2 {
        seen.push(event(&mut again).await.content);
    }
    ann.post("PROJ-1", "three", None).await.unwrap();
    seen.push(event(&mut again).await.content);
    assert_eq!(seen, ["one", "two", "three"]);

    let stranger = HubClient::new(&url, "guess").unwrap();
    assert!(stranger.subscribe(None).await.is_err());
}

fn mention_rule(name: &str) -> Value {
    let text = format!(
        "v: 1
name: {name}
trigger: {{ on: hub.mention }}
reaction:
  steps:
    - send_prompt: {{ to: {{ agent: a }}, text: go }}
    - post: {{ channel: ci, text: sent }}
"
    );
    serde_json::to_value(parse_rule(&text).unwrap()).unwrap()
}

fn mention(id: &str) -> RuleEvent {
    RuleEvent {
        id: id.into(),
        source: Source::new("hub", ""),
        at_ms: 1,
        kind: "hub.mention".into(),
        payload: json!({}),
    }
}

async fn frame(live: &mut RuleSubscription) -> RuleFrame {
    loop {
        match live.next().await.unwrap() {
            RuleNext::Frame(frame) => return frame,
            RuleNext::Event(_) => {}
            other => panic!("the rule stream ended: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_stream_that_asks_for_rule_frames_follows_its_own_runs_and_others_get_events_only() {
    let dir = tempfile::tempdir().unwrap();
    let hub = serve(
        &dir.path().join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Some("admin-secret".into()),
        None,
    )
    .await
    .unwrap();
    let url = format!("http://{}", hub.addr);
    let (_ann_id, ann) = person(&url, "ann").await;
    let (_bob_id, bob) = person(&url, "bob").await;
    let mine = ann
        .publish_rule(&mention_rule("ann's"))
        .await
        .unwrap()
        .rule
        .id;
    bob.publish_rule(&mention_rule("bob's")).await.unwrap();
    bob.create_channel("BOB").await.unwrap();

    let mut ann_live = ann.subscribe_rules().await.unwrap();
    let mut bob_plain = bob.subscribe(None).await.unwrap();
    assert_eq!(bob.rule_inbound(&mention("from-bob")).await.unwrap(), 1);
    assert_eq!(ann.rule_inbound(&mention("from-ann")).await.unwrap(), 1);

    let mut frames = vec![frame(&mut ann_live).await];
    assert_eq!(frames[0], RuleFrame::RuleDispatch);
    let prompts = ann.rule_dispatch().await.unwrap();
    assert_eq!(prompts.len(), 1);
    ann.rule_dispatch_done(&prompts[0].key, Ok(Some("agent-1")))
        .await
        .unwrap();
    loop {
        let next = frame(&mut ann_live).await;
        let ended = matches!(&next, RuleFrame::RuleRun { run, .. } if run.status != "live");
        frames.push(next);
        if ended {
            break;
        }
    }

    let dispatches = frames
        .iter()
        .filter(|f| **f == RuleFrame::RuleDispatch)
        .count();
    assert_eq!(dispatches, 1, "bob's prompt reached ann: {frames:?}");
    let mut waiting: Vec<String> = Vec::new();
    let mut last = None;
    for f in &frames[1..] {
        let RuleFrame::RuleRun { rule, run } = f else {
            panic!("only run frames follow the dispatch: {frames:?}");
        };
        assert_eq!(rule, &mine, "another member's run reached ann");
        let at = run.steps.iter().find(|s| s.state == StepState::Waiting);
        if let Some(step) = at.filter(|s| waiting.last() != Some(&s.path)) {
            waiting.push(step.path.clone());
        }
        last = Some(run);
    }
    assert_eq!(waiting, ["0", "1"], "{frames:?}");
    let last = last.expect("run frames came");
    assert_eq!(last.status, "done");
    assert!(last.steps.iter().all(|s| s.state == StepState::Done));

    let posted = bob.post("BOB", "after the runs", None).await.unwrap();
    let got = event(&mut bob_plain).await;
    assert_eq!(got.seq, posted.seq, "a stream that did not ask got a frame");
}
