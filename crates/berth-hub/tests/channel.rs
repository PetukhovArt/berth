use std::time::Duration;

use berth_core::rules::filter::RuleEvent;
use berth_core::watcher::Source;
use berth_hub::client::HubClient;
use berth_hub::{
    serve, AdminChange, Hub, MemberStatus, KIND_ANSWER, KIND_MESSAGE, KIND_REQUEST, KIND_SETTLED,
    RULE_TAG,
};
use serde_json::json;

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

async fn start(dir: &std::path::Path) -> (Hub, String) {
    let hub = serve(
        &dir.join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Some("admin-secret".into()),
        None,
    )
    .await
    .unwrap();
    let url = format!("http://{}", hub.addr);
    (hub, url)
}

async fn person(url: &str, name: &str, role: &str) -> (String, HubClient) {
    let (id, token) = HubClient::pair(url, name).await.unwrap();
    let admin = HubClient::new(url, "admin-secret").unwrap();
    admin
        .admin_change(&AdminChange::SetRole {
            member: id.clone(),
            role: role.into(),
        })
        .await
        .unwrap();
    (id, HubClient::new(url, &token).unwrap())
}

#[tokio::test]
async fn two_people_post_and_read_in_one_channel() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(dir.path()).await;
    let (_ann_id, ann) = person(&url, "ann", "member").await;
    let (bob_id, bob) = person(&url, "bob", "guest").await;

    ann.create_channel("PROJ-12").await.unwrap();
    assert!(bob.post("PROJ-12", "too early", None).await.is_err());
    ann.add_member("PROJ-12", &bob_id).await.unwrap();

    ann.post("PROJ-12", "contract: POST /orders", None)
        .await
        .unwrap();
    let reply = bob.post("PROJ-12", "ack", None).await.unwrap();
    assert_eq!(reply.author_name, "bob");
    assert_eq!(reply.kind, 1);

    let seen = ann.read("PROJ-12", 0, None).await.unwrap();
    let texts: Vec<_> = seen
        .iter()
        .map(|e| (e.author_name.as_str(), e.content.as_str()))
        .collect();
    assert_eq!(texts, [("ann", "contract: POST /orders"), ("bob", "ack")]);
    assert!(seen[0].seq < seen[1].seq);

    let after = bob.read("PROJ-12", seen[0].seq, None).await.unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].content, "ack");
}

#[tokio::test]
async fn a_device_whose_role_creates_channels_joins_an_existing_channel() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(dir.path()).await;
    let (_a, ann) = person(&url, "ann", "member").await;
    let (_b, bob) = person(&url, "bob", "member").await;
    let (_c, cy) = person(&url, "cy", "guest").await;
    ann.create_channel("PROJ-12").await.unwrap();
    ann.post("PROJ-12", "before bob", None).await.unwrap();
    assert!(bob.read("PROJ-12", 0, None).await.is_err());

    bob.create_channel("PROJ-12").await.unwrap();
    let seen = bob.read("PROJ-12", 0, None).await.unwrap();
    assert_eq!(seen[0].content, "before bob");
    bob.post("PROJ-12", "joined", None).await.unwrap();
    assert!(cy.create_channel("PROJ-12").await.is_err());
    assert!(cy.read("PROJ-12", 0, None).await.is_err());
}

#[tokio::test]
async fn unread_counts_follow_the_read_mark() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(dir.path()).await;
    let (_a, ann) = person(&url, "ann", "member").await;
    let (bob_id, bob) = person(&url, "bob", "guest").await;
    ann.create_channel("c").await.unwrap();
    ann.add_member("c", &bob_id).await.unwrap();
    ann.post("c", "one", None).await.unwrap();
    assert_eq!(bob.channels().await.unwrap()[0].unread, 1);
    bob.read("c", 0, None).await.unwrap();
    assert_eq!(bob.channels().await.unwrap()[0].unread, 0);
}

#[tokio::test]
async fn posts_of_your_own_agents_are_not_unread_for_you() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(dir.path()).await;
    let (_a, ann) = person(&url, "ann", "member").await;
    let (bob_id, bob) = person(&url, "bob", "member").await;
    ann.create_channel("c").await.unwrap();
    ann.add_member("c", &bob_id).await.unwrap();
    let agent = ann.agent("agent-7").await.unwrap();
    ann.post("c", "turn summary", Some(&agent)).await.unwrap();
    assert_eq!(ann.channels().await.unwrap()[0].unread, 0);
    assert_eq!(bob.channels().await.unwrap()[0].unread, 1);
}

#[tokio::test]
async fn an_agent_posts_as_a_member_marked_with_its_owner() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(dir.path()).await;
    let (_a, ann) = person(&url, "ann", "member").await;
    let (_b, bob) = person(&url, "bob", "member").await;
    ann.create_channel("PROJ-12").await.unwrap();

    let agent = ann.agent("agent-7").await.unwrap();
    let event = ann
        .post("PROJ-12", "status: tests green", Some(&agent))
        .await
        .unwrap();
    assert_eq!(event.author, agent);
    assert_eq!(event.author_kind, "agent");

    assert!(bob.post("PROJ-12", "hijack", Some(&agent)).await.is_err());
    assert!(bob.read("PROJ-12", 0, None).await.is_err());
}

#[tokio::test]
async fn requests_without_approval_or_permission_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(dir.path()).await;
    let (_id, token) = HubClient::pair(&url, "eve").await.unwrap();
    let pending = HubClient::new(&url, &token).unwrap();
    assert!(pending.channels().await.is_err());
    assert!(HubClient::new(&url, "guess")
        .unwrap()
        .channels()
        .await
        .is_err());
    assert!(pending.admin_view().await.is_err());

    let (_ann, reader) = person(&url, "ann", "guest").await;
    assert!(reader.create_channel("x").await.is_err());
}

#[tokio::test]
async fn a_mention_reaches_only_the_owner_of_that_agent_and_counts_the_agent_chain() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(dir.path()).await;
    let (_a, ann) = person(&url, "ann", "member").await;
    let (bob_id, bob) = person(&url, "bob", "member").await;
    ann.create_channel("PROJ-12").await.unwrap();
    ann.add_member("PROJ-12", &bob_id).await.unwrap();
    let a = ann.agent("agent-a").await.unwrap();
    let b = bob.agent("agent-b").await.unwrap();

    bob.post("PROJ-12", "@agent-a please look", None)
        .await
        .unwrap();
    ann.post("PROJ-12", "@agent-a do it", None).await.unwrap();
    ann.post("PROJ-12", "nobody mentioned here", None)
        .await
        .unwrap();
    let seen = ann.mentions(0).await.unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(
        (seen[0].agent.as_str(), seen[0].from_owner, seen[0].chain),
        (a.as_str(), false, 0)
    );
    assert_eq!(
        (seen[1].agent_name.as_str(), seen[1].from_owner),
        ("agent-a", true)
    );
    assert!(bob.mentions(0).await.unwrap().is_empty());
    assert!(ann.mentions(seen[1].event.seq).await.unwrap().is_empty());

    bob.post("PROJ-12", "@agent-a from my agent", Some(&b))
        .await
        .unwrap();
    ann.post("PROJ-12", "@agent-b and back", Some(&a))
        .await
        .unwrap();
    bob.post("PROJ-12", "@agent-a again", Some(&b))
        .await
        .unwrap();
    let chains: Vec<u32> = ann
        .mentions(seen[1].event.seq)
        .await
        .unwrap()
        .iter()
        .map(|m| m.chain)
        .collect();
    assert_eq!(chains, [1, 3]);
    let back = bob.mentions(0).await.unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].chain, 2);

    ann.post("PROJ-12", "stop", None).await.unwrap();
    bob.post("PROJ-12", "@agent-a human again", None)
        .await
        .unwrap();
    assert_eq!(ann.mentions(0).await.unwrap().last().unwrap().chain, 0);
}

#[tokio::test]
async fn a_display_name_mentions_the_agent_and_prefers_the_authors_own() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(dir.path()).await;
    let (_a, ann) = person(&url, "ann", "member").await;
    let (bob_id, bob) = person(&url, "bob", "member").await;
    ann.create_channel("PROJ-12").await.unwrap();
    ann.add_member("PROJ-12", &bob_id).await.unwrap();
    let a = ann
        .register_agent("01JANN", Some("Fix Login Redirect"))
        .await
        .unwrap();
    let ann_one = ann
        .register_agent("01JANN1", Some("agent-1"))
        .await
        .unwrap();
    let bob_one = bob
        .register_agent("01JBOB1", Some("agent-1"))
        .await
        .unwrap();

    let posted = ann
        .post("PROJ-12", "@fix-login-redirect /compact", None)
        .await
        .unwrap();
    assert_eq!(posted.tags, [vec!["p".to_string(), a.clone()]]);
    let seen = ann.mentions(0).await.unwrap();
    assert_eq!(seen[0].agent_name, "01JANN");

    let by_ann = ann.post("PROJ-12", "@Agent-1 go", None).await.unwrap();
    assert_eq!(by_ann.tags, [vec!["p".to_string(), ann_one]]);
    let by_bob = bob.post("PROJ-12", "@agent-1 go", None).await.unwrap();
    assert_eq!(by_bob.tags, [vec!["p".to_string(), bob_one.clone()]]);

    let reply = bob.post("PROJ-12", "done", Some(&bob_one)).await.unwrap();
    assert_eq!(reply.author_name, "agent-1");
}

#[tokio::test]
async fn presence_shows_who_runs_sessions_on_a_task_and_expires() {
    let dir = tempfile::tempdir().unwrap();
    let hub = berth_hub::serve_with_ttl(
        &dir.path().join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Some("admin-secret".into()),
        std::time::Duration::from_millis(400),
    )
    .await
    .unwrap();
    let url = format!("http://{}", hub.addr);
    let (_a, ann) = person(&url, "ann", "member").await;
    let (bob_id, bob) = person(&url, "bob", "guest").await;
    let (_c, carol) = person(&url, "carol", "guest").await;
    ann.create_channel("PROJ-12").await.unwrap();
    ann.add_member("PROJ-12", &bob_id).await.unwrap();

    let on = |agents: &[&str]| {
        std::collections::HashMap::from([(
            "PROJ-12".to_string(),
            agents.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
        )])
    };
    ann.report_presence(&on(&["agent-1", "agent-2"]))
        .await
        .unwrap();
    carol.report_presence(&on(&["agent-9"])).await.unwrap();

    let here = bob.presence("PROJ-12").await.unwrap();
    assert_eq!(here.len(), 1);
    assert_eq!(here[0].name, "ann");
    assert_eq!(here[0].agents, ["agent-1", "agent-2"]);
    assert!(carol.presence("PROJ-12").await.is_err());

    ann.report_presence(&on(&[])).await.unwrap();
    let here = bob.presence("PROJ-12").await.unwrap();
    assert_eq!(here.len(), 1);
    assert!(here[0].agents.is_empty());

    ann.report_presence(&std::collections::HashMap::new())
        .await
        .unwrap();
    assert!(bob.presence("PROJ-12").await.unwrap().is_empty());

    ann.report_presence(&on(&["agent-1"])).await.unwrap();
    assert_eq!(bob.presence("PROJ-12").await.unwrap().len(), 1);
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert!(bob.presence("PROJ-12").await.unwrap().is_empty());
}

#[tokio::test]
async fn an_admin_lists_members_and_revokes_devices() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(dir.path()).await;
    let admin = HubClient::new(&url, "admin-secret").unwrap();
    let (_ann_id, ann) = person(&url, "ann", "member").await;
    let (bob_id, bob) = person(&url, "bob", "member").await;
    let (_eve_id, _) = HubClient::pair(&url, "eve").await.unwrap();
    assert!(ann.admin_view().await.is_err());
    let listed: Vec<_> = admin
        .admin_view()
        .await
        .unwrap()
        .members
        .into_iter()
        .map(|m| (m.name, m.status, m.role))
        .collect();
    assert_eq!(
        listed,
        [
            ("ann".into(), MemberStatus::Approved, Some("member".into())),
            ("bob".into(), MemberStatus::Approved, Some("member".into())),
            ("eve".into(), MemberStatus::Pending, None),
        ]
    );

    ann.create_channel("c").await.unwrap();
    ann.add_member("c", &bob_id).await.unwrap();
    let agent = bob.agent("agent-b").await.unwrap();
    bob.post("c", "hello", None).await.unwrap();

    admin
        .admin_change(&AdminChange::Revoke {
            member: bob_id.clone(),
        })
        .await
        .unwrap();
    assert!(bob.read("c", 0, None).await.is_err());
    assert!(bob.post("c", "again", Some(&agent)).await.is_err());
    assert!(admin
        .admin_change(&AdminChange::SetRole {
            member: bob_id.clone(),
            role: "member".into(),
        })
        .await
        .is_err());
    assert!(admin
        .admin_change(&AdminChange::Revoke {
            member: "m-nobody".into(),
        })
        .await
        .is_err());
    assert!(ann
        .post("c", "@agent-b still there?", None)
        .await
        .unwrap()
        .tags
        .is_empty());
    assert_eq!(ann.read("c", 0, None).await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_channel_counts_as_written_by_people_only_after_a_person_posts_as_themselves() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(dir.path()).await;
    let (_a, ann) = person(&url, "ann", "member").await;
    let (bob_id, bob) = person(&url, "bob", "member").await;
    ann.create_channel("c").await.unwrap();
    ann.add_member("c", &bob_id).await.unwrap();
    let agent = ann.agent("agent-7").await.unwrap();
    let summary = vec![vec!["post".to_string(), "summary".to_string()]];
    ann.publish("c", KIND_MESSAGE, "turn summary", &summary, Some(&agent))
        .await
        .unwrap();
    assert!(!bob.channels().await.unwrap()[0].people_wrote);

    posted_by_a_rule(&ann, "c", "nightly report").await;
    assert!(!bob.channels().await.unwrap()[0].people_wrote);

    ann.post("c", "looks good", None).await.unwrap();
    assert!(bob.channels().await.unwrap()[0].people_wrote);
    assert!(ann.channels().await.unwrap()[0].people_wrote);
}

#[tokio::test]
async fn a_member_cannot_post_under_the_tag_of_the_hubs_own_rules() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(dir.path()).await;
    let (_a, ann) = person(&url, "ann", "member").await;
    ann.create_channel("c").await.unwrap();
    let agent = ann.agent("agent-7").await.unwrap();
    let other = vec!["post".to_owned(), "summary".to_owned()];
    let forged = [
        other.clone(),
        vec![RULE_TAG.to_owned(), "run-1/failed".to_owned()],
    ];
    for (kind, as_agent) in [
        (KIND_MESSAGE, None),
        (KIND_ANSWER, None),
        (KIND_MESSAGE, Some(agent.as_str())),
        (KIND_REQUEST, Some(agent.as_str())),
        (KIND_SETTLED, Some(agent.as_str())),
    ] {
        let post = |tags| ann.publish("c", kind, "use blue", tags, as_agent);
        let refused = post(&forged[..]).await.unwrap_err().to_string();
        assert!(refused.contains("(400)"), "{refused}");
        post(&forged[..1]).await.unwrap();
    }
    let kept = ann.read("c", 0, None).await.unwrap();
    assert_eq!(kept.len(), 5);
    assert!(kept.iter().all(|post| post.tags == [other.clone()]));
}
