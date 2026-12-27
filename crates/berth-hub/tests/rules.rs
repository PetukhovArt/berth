use berth_core::rules::decide::rule_version;
use berth_core::rules::filter::RuleEvent;
use berth_core::rules::{parse_rule, Rule, StepState};
use berth_core::watcher::Source;
use berth_hub::client::{DispatchStep, HubClient};
use berth_hub::{
    serve, serve_with, AdminChange, AuditAction, Hub, Options, OrgChange, RuleCanvas,
    BERTH_VERSION, CAPABILITY_RULES, CAPABILITY_RULE_CANVAS, EVENT_TAG, HUB_PROTOCOL, KIND_ANSWER,
    KIND_REQUEST, PROTOCOL_HEADER, VERSION_HEADER,
};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const RULE: &str = r#"v: 1
name: fix red pipeline
trigger:
  on: forge.pipeline_failed
  source: { forge: { project: org/app } }
  min_interval: 600s
reaction:
  steps:
    - send_prompt:
        to: { agent_on_branch: "{{payload.merge_request.project}}" }
        text: "Pipeline {{payload.pipeline}} failed"
"#;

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

fn admin(url: &str) -> HubClient {
    HubClient::new(url, "admin-secret").unwrap()
}

async fn person(url: &str, name: &str, role: &str) -> (String, HubClient) {
    let (id, token) = HubClient::pair(url, name).await.unwrap();
    admin(url)
        .admin_change(&AdminChange::SetRole {
            member: id.clone(),
            role: role.into(),
        })
        .await
        .unwrap();
    (id, HubClient::new(url, &token).unwrap())
}

fn as_written() -> Value {
    let mut ast = serde_json::to_value(parse_rule(RULE).unwrap()).unwrap();
    ast["trigger"]["min_interval"] = json!("600s");
    ast
}

async fn audit_of(url: &str, target: &str) -> Vec<(AuditAction, String, Value)> {
    admin(url)
        .admin_view()
        .await
        .unwrap()
        .audit
        .into_iter()
        .filter(|e| e.target == target)
        .map(|e| (e.action, e.actor, e.detail))
        .collect()
}

#[tokio::test]
async fn a_guest_without_rules_write_is_refused_a_publish() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (_id, guest) = person(&url, "gus", "guest").await;

    let refused = guest
        .publish_rule(&as_written())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("(403)") && refused.contains("`rules.write`"),
        "{refused}"
    );
    assert!(guest.rules().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_publish_stores_the_canonical_ast_once_and_writes_one_audit_row() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (ann_id, ann) = person(&url, "ann", "member").await;
    let (_bob_id, bob) = person(&url, "bob", "member").await;
    let version = ann.hub_version().await.unwrap();
    assert!(version.capabilities.iter().any(|c| c == CAPABILITY_RULES));

    let published = ann.publish_rule(&as_written()).await.unwrap();
    assert!(published.changed);
    let canonical: Rule = serde_json::from_value(as_written()).unwrap();
    let listed = ann.rules().await.unwrap();
    assert_eq!(listed.len(), 1);
    let stored = &listed[0];
    assert_eq!(stored.id, published.rule.id);
    assert_eq!(stored.owner, ann_id);
    assert_eq!(stored.scope, "personal");
    assert_eq!(stored.ast, serde_json::to_value(&canonical).unwrap());
    assert_eq!(stored.ast["trigger"]["min_interval"], json!("10m"));
    assert_eq!(stored.version, rule_version(&canonical));
    assert!(bob.rules().await.unwrap().is_empty());

    let again = ann.publish_rule(&as_written()).await.unwrap();
    assert!(!again.changed);
    assert_eq!(again.rule.id, stored.id);
    let rows = audit_of(&url, &stored.id).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].0, AuditAction::RulePublished);
    assert_eq!(rows[0].1, ann_id);
    assert_eq!(rows[0].2["after"]["version"], json!(stored.version));

    let refused = bob.delete_rule(&stored.id).await.unwrap_err().to_string();
    assert!(refused.contains("(404)"), "{refused}");
    ann.delete_rule(&stored.id).await.unwrap();
    assert!(ann.rules().await.unwrap().is_empty());
    let rows = audit_of(&url, &stored.id).await;
    assert_eq!(rows[0].0, AuditAction::RuleDeleted);
}

#[tokio::test]
async fn an_invalid_rule_is_refused_with_the_reason_and_nothing_is_stored() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (_id, ann) = person(&url, "ann", "member").await;

    let mut ast = as_written();
    ast["trigger"]["on"] = json!("no.such_event");
    let refused = ann.publish_rule(&ast).await.unwrap_err().to_string();
    assert!(
        refused.contains("(400)") && refused.contains("trigger.on"),
        "{refused}"
    );
    assert!(ann.rules().await.unwrap().is_empty());
}

fn second_version() -> Value {
    let text = RULE.replace("failed\"", "failed again\"");
    serde_json::to_value(parse_rule(&text).unwrap()).unwrap()
}

async fn status_of(hub: &HubClient, id: &str) -> (String, String) {
    let rule = hub
        .rules()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.id == id)
        .expect("the rule is listed");
    (rule.status, rule.version)
}

async fn answer(hub: &HubClient, channel: &str, request: i64, verdict: &str) {
    let tags = [vec![EVENT_TAG.to_string(), request.to_string()]];
    hub.publish(channel, KIND_ANSWER, verdict, &tags, None)
        .await
        .unwrap();
}

async fn detail_of(hub: &HubClient, channel: &str, request: i64) -> (String, String) {
    let asked = hub
        .read(channel, request - 1, None)
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.seq == request)
        .expect("the request is in the channel");
    assert_eq!(asked.kind, KIND_REQUEST);
    let detail = asked
        .tags
        .iter()
        .find(|t| t.len() == 2 && t[0] == "detail")
        .map(|t| t[1].clone())
        .unwrap_or_default();
    (asked.author, detail)
}

async fn until_live(hub: &HubClient, id: &str, version: &str) {
    for _ in 0..100 {
        if status_of(hub, id).await == ("live".to_string(), version.to_string()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("version {version} of {id} did not go live within 10 s");
}

#[tokio::test]
async fn a_version_an_agent_writes_stays_off_until_its_owner_allows_it() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (ann_id, ann) = person(&url, "ann", "member").await;
    let agent = ann.agent("agent-1").await.unwrap();

    let published = ann
        .publish_rule_as(&as_written(), Some(&agent))
        .await
        .unwrap();
    let request = published.approval.expect("the version waits for approval");
    let id = published.rule.id.clone();
    let version = published.rule.version.clone();
    assert_eq!(
        status_of(&ann, &id).await,
        ("pending".into(), version.clone())
    );
    let (author, detail) = detail_of(&ann, &request.channel, request.seq).await;
    assert_eq!(author, agent);
    assert!(detail.contains("+ name: fix red pipeline"), "{detail}");

    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(status_of(&ann, &id).await.0, "pending");

    answer(&ann, &request.channel, request.seq, "allow").await;
    until_live(&ann, &id, &version).await;
    let rows = audit_of(&url, &id).await;
    assert_eq!(rows[0].0, AuditAction::RuleApproved, "{rows:?}");
    assert_eq!(rows[0].1, ann_id);
    assert_eq!(rows[0].2["after"]["version"], json!(version));
}

#[tokio::test]
async fn a_denied_version_leaves_the_live_one_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (_ann_id, ann) = person(&url, "ann", "member").await;
    let agent = ann.agent("agent-1").await.unwrap();
    let live = ann.publish_rule(&as_written()).await.unwrap().rule;

    let published = ann
        .publish_rule_as(&second_version(), Some(&agent))
        .await
        .unwrap();
    let request = published.approval.expect("the version waits for approval");
    assert_eq!(published.rule.version, live.version);
    let (_, detail) = detail_of(&ann, &request.channel, request.seq).await;
    assert!(
        detail.contains("- ") && detail.contains("+ ") && detail.contains("failed again"),
        "{detail}"
    );

    answer(&ann, &request.channel, request.seq, "deny").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    answer(&ann, &request.channel, request.seq, "allow").await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(
        status_of(&ann, &live.id).await,
        ("live".into(), live.version.clone())
    );
}

#[tokio::test]
async fn a_person_or_an_agent_with_autopublish_goes_live_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (ann_id, ann) = person(&url, "ann", "member").await;

    let by_person = ann.publish_rule(&as_written()).await.unwrap();
    assert!(by_person.approval.is_none());
    assert_eq!(by_person.rule.status, "live");

    admin(&url)
        .admin_change(&AdminChange::SaveRole {
            id: None,
            name: "trusted".into(),
            permissions: ["rules.write", "rules.autopublish", "agents.join"]
                .map(String::from)
                .to_vec(),
        })
        .await
        .unwrap();
    let trusted = admin(&url)
        .admin_view()
        .await
        .unwrap()
        .roles
        .into_iter()
        .find(|r| r.name == "trusted")
        .unwrap()
        .id;
    admin(&url)
        .admin_change(&AdminChange::SetRole {
            member: ann_id,
            role: trusted,
        })
        .await
        .unwrap();
    let agent = ann.agent("agent-1").await.unwrap();
    let by_agent = ann
        .publish_rule_as(&second_version(), Some(&agent))
        .await
        .unwrap();
    assert!(by_agent.approval.is_none());
    assert_eq!(by_agent.rule.status, "live");
    assert_ne!(by_agent.rule.version, by_person.rule.version);
}

fn team_rule(name: &str, workspace: &str) -> Value {
    mention_rule(name, &format!("workspace:{workspace}"))
}

fn mention_rule(name: &str, scope: &str) -> Value {
    let text = format!(
        "v: 1
name: {name}
scope: {scope}
trigger: {{ on: hub.mention }}
reaction:
  steps:
    - send_prompt: {{ to: {{ agent: a }}, text: go }}
"
    );
    serde_json::to_value(parse_rule(&text).unwrap()).unwrap()
}

async fn workspace(by: &HubClient, slug: &str) -> String {
    let org = by
        .org_change(&OrgChange::SaveWorkspace {
            id: None,
            name: slug.into(),
            slug: slug.into(),
        })
        .await
        .unwrap();
    org.workspaces
        .into_iter()
        .find(|w| w.slug == slug)
        .unwrap()
        .id
}

async fn link(by: &HubClient, provider: &str, consumer: &str, read: bool, work: bool) {
    by.org_change(&OrgChange::Link {
        provider: provider.into(),
        consumer: consumer.into(),
        read,
        work,
    })
    .await
    .unwrap();
}

async fn inbound(url: &str, token: &str, id: &str, project: &str) -> u64 {
    let event = json!({
        "id": id,
        "source": { "watcher": "hub", "instance": "" },
        "at_ms": 1,
        "kind": "hub.mention",
        "payload": {},
        "project": project,
    });
    let reply = reqwest::Client::new()
        .post(format!("{url}/rules/inbound"))
        .bearer_auth(token)
        .header(PROTOCOL_HEADER, HUB_PROTOCOL.to_string())
        .header(VERSION_HEADER, BERTH_VERSION)
        .json(&event)
        .send()
        .await
        .unwrap();
    let status = reply.status();
    let body: Value = reply.json().await.unwrap();
    assert!(status.is_success(), "{body}");
    body["taken"].as_u64().unwrap()
}

async fn ran(hub: &HubClient, name: &str) -> bool {
    hub.rules()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.name == name)
        .expect("the rule is listed")
        .last_run_at
        .is_some()
}

#[tokio::test]
async fn a_workspace_rule_needs_rules_team_and_then_goes_live() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (_ann_id, ann) = person(&url, "ann", "member").await;
    let (_eve_id, eve) = person(&url, "eve", "admin").await;
    let shop = workspace(&eve, "shop").await;

    let refused = ann
        .publish_rule(&team_rule("team", &shop))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("(403)") && refused.contains("`rules.team`"),
        "{refused}"
    );
    assert!(ann.rules().await.unwrap().is_empty());

    let missing = eve
        .publish_rule(&team_rule("team", "w-none"))
        .await
        .unwrap_err()
        .to_string();
    assert!(missing.contains("w-none"), "{missing}");

    let published = eve.publish_rule(&team_rule("team", &shop)).await.unwrap();
    assert_eq!(published.rule.status, "live");
    assert_eq!(published.rule.scope, format!("workspace:{shop}"));
}

#[tokio::test]
async fn an_event_of_a_project_starts_the_rules_of_its_workspace_and_of_those_it_reaches() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (eve_id, token) = HubClient::pair(&url, "eve").await.unwrap();
    admin(&url)
        .admin_change(&AdminChange::SetRole {
            member: eve_id,
            role: "admin".into(),
        })
        .await
        .unwrap();
    let eve = HubClient::new(&url, &token).unwrap();
    let a = workspace(&eve, "a").await;
    let b = workspace(&eve, "b").await;
    let c = workspace(&eve, "c").await;
    let d = workspace(&eve, "d").await;
    let project = eve
        .resolve_projects(&["git@example.com:org/app.git".into()])
        .await
        .unwrap()[0]
        .project
        .clone()
        .unwrap();
    eve.org_change(&OrgChange::AssignProject {
        project: project.clone(),
        workspace: Some(a.clone()),
    })
    .await
    .unwrap();
    link(&eve, &a, &c, false, false).await;
    link(&eve, &a, &d, false, true).await;
    for (name, w) in [("of a", &a), ("of b", &b), ("of c", &c), ("of d", &d)] {
        eve.publish_rule(&team_rule(name, w)).await.unwrap();
    }

    assert_eq!(inbound(&url, &token, "e1", &project).await, 3);
    assert!(ran(&eve, "of a").await);
    assert!(!ran(&eve, "of b").await, "b has no link from a");
    assert!(
        ran(&eve, "of c").await,
        "a link carries Events with no grant"
    );
    assert!(ran(&eve, "of d").await);
    assert_eq!(
        eve.rule_dispatch().await.unwrap().len(),
        2,
        "a's own prompt and d's, whose link a->d has work on"
    );

    let canvas = eve.rule_canvas().await.unwrap();
    let runs_of = |name: &str| {
        canvas
            .rules
            .iter()
            .find(|r| r.rule.name == name)
            .expect("the rule is on the canvas")
            .runs
            .clone()
    };
    let refused = runs_of("of c");
    assert_eq!(refused.len(), 1, "{refused:?}");
    let of_c = &canvas
        .rules
        .iter()
        .find(|r| r.rule.name == "of c")
        .expect("the rule is on the canvas")
        .rule;
    assert_eq!(of_c.status, "live", "a failed step leaves the rule live");
    assert_eq!(of_c.disabled_by, None);
    assert_eq!(refused[0].status, "failed");
    let reason = refused[0].reason.as_deref().unwrap_or_default();
    assert!(
        reason.contains(&format!("the link {a}->{c} has work off")),
        "{reason}"
    );
    assert_ne!(runs_of("of d")[0].status, "failed");
}

#[tokio::test]
async fn a_hub_one_protocol_newer_serves_a_daemon_one_protocol_older() {
    let dir = tempfile::tempdir().unwrap();
    let hub = serve_with(
        &dir.path().join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Options {
            admin_token: Some("admin-secret".into()),
            protocol: HUB_PROTOCOL + 1,
            ..Options::default()
        },
    )
    .await
    .unwrap();
    let url = format!("http://{}", hub.addr);
    let (_eve_id, eve) = person(&url, "eve", "admin").await;
    let shop = workspace(&eve, "shop").await;
    eve.publish_rule(&team_rule("team", &shop)).await.unwrap();

    eve.publish_rule(&mention_rule("mine", "personal"))
        .await
        .unwrap();
    assert_eq!(eve.rules().await.unwrap().len(), 2);

    let event = RuleEvent {
        id: "from-an-older-daemon".into(),
        source: Source::new("hub", ""),
        at_ms: 1,
        kind: "hub.mention".into(),
        payload: json!({}),
    };
    assert_eq!(eve.rule_inbound(&event).await.unwrap(), 1);
    let taken = eve.rule_dispatch().await.unwrap();
    assert_eq!(taken.len(), 1);
    assert!(matches!(taken[0].step, DispatchStep::SendPrompt { .. }));
    eve.rule_dispatch_done(&taken[0].key, Ok(Some("agent-1")))
        .await
        .unwrap();
    assert!(eve.rule_dispatch().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_guest_posting_an_event_of_a_project_starts_no_team_rule() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let mut tokens = Vec::new();
    for (name, role) in [("eve", "admin"), ("gus", "guest")] {
        let (id, token) = HubClient::pair(&url, name).await.unwrap();
        admin(&url)
            .admin_change(&AdminChange::SetRole {
                member: id,
                role: role.into(),
            })
            .await
            .unwrap();
        tokens.push(token);
    }
    let eve = HubClient::new(&url, &tokens[0]).unwrap();
    let shop = workspace(&eve, "shop").await;
    let project = eve
        .resolve_projects(&["git@example.com:org/app.git".into()])
        .await
        .unwrap()[0]
        .project
        .clone()
        .unwrap();
    eve.org_change(&OrgChange::AssignProject {
        project: project.clone(),
        workspace: Some(shop.clone()),
    })
    .await
    .unwrap();
    eve.publish_rule(&team_rule("team", &shop)).await.unwrap();

    assert_eq!(inbound(&url, &tokens[1], "from-gus", &project).await, 0);
    assert!(!ran(&eve, "team").await, "a Guest started a team rule");

    assert_eq!(inbound(&url, &tokens[0], "from-eve", &project).await, 1);
    assert!(ran(&eve, "team").await);
}

fn watched_rule(name: &str, scope: &str) -> Value {
    let text = format!(
        "v: 1
name: {name}
scope: {scope}
trigger: {{ on: hub.mention }}
reaction:
  steps:
    - send_prompt: {{ to: {{ agent: a }}, text: go }}
    - post: {{ channel: ci, text: sent }}
"
    );
    serde_json::to_value(parse_rule(&text).unwrap()).unwrap()
}

fn names(canvas: &RuleCanvas) -> Vec<&str> {
    canvas.rules.iter().map(|r| r.rule.name.as_str()).collect()
}

#[tokio::test]
async fn the_canvas_shows_workspace_rules_with_their_runs_and_only_the_callers_personal_rules() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (eve_id, token) = HubClient::pair(&url, "eve").await.unwrap();
    admin(&url)
        .admin_change(&AdminChange::SetRole {
            member: eve_id,
            role: "admin".into(),
        })
        .await
        .unwrap();
    let eve = HubClient::new(&url, &token).unwrap();
    let (_ann_id, ann) = person(&url, "ann", "member").await;
    let (_gus_id, gus) = person(&url, "gus", "guest").await;
    let version = ann.hub_version().await.unwrap();
    assert!(version
        .capabilities
        .iter()
        .any(|c| c == CAPABILITY_RULE_CANVAS));

    let shop = workspace(&eve, "shop").await;
    let project = eve
        .resolve_projects(&["git@example.com:org/app.git".into()])
        .await
        .unwrap()[0]
        .project
        .clone()
        .unwrap();
    eve.org_change(&OrgChange::AssignProject {
        project: project.clone(),
        workspace: Some(shop.clone()),
    })
    .await
    .unwrap();
    eve.publish_rule(&watched_rule("team", &format!("workspace:{shop}")))
        .await
        .unwrap();
    eve.publish_rule(&watched_rule("eve's own", "personal"))
        .await
        .unwrap();
    ann.publish_rule(&watched_rule("ann's own", "personal"))
        .await
        .unwrap();
    assert_eq!(
        inbound(&url, &token, "e1", &project).await,
        2,
        "eve's own rule and the team rule"
    );

    let canvas = ann.rule_canvas().await.unwrap();
    assert_eq!(names(&canvas), ["ann's own", "team"]);
    assert!(canvas.org.workspaces.iter().any(|w| w.id == shop));
    let team = &canvas.rules[1];
    assert!(team.yaml.contains("name: team"), "{}", team.yaml);
    assert_eq!(team.runs.len(), 1);
    let run = &team.runs[0];
    assert_eq!(run.status, "live");
    assert_eq!(run.workspace.as_deref(), Some(shop.as_str()));
    assert_eq!(
        run.event.as_ref().map(|e| e.kind.as_str()),
        Some("hub.mention")
    );
    let steps: Vec<(&str, StepState)> = run
        .steps
        .iter()
        .map(|s| (s.path.as_str(), s.state))
        .collect();
    assert_eq!(
        steps,
        [("0", StepState::Waiting), ("1", StepState::Pending)]
    );
    assert!(canvas.rules[0].runs.is_empty());

    let canvas = gus.rule_canvas().await.unwrap();
    assert!(canvas.rules.is_empty(), "{:?}", names(&canvas));
    assert!(canvas.org.workspaces.iter().any(|w| w.id == shop));

    let canvas = eve.rule_canvas().await.unwrap();
    assert_eq!(names(&canvas), ["eve's own", "team"]);
}

#[tokio::test]
async fn the_canvas_shows_a_waiting_agent_version_with_its_diff_the_next_run_and_open_proposals() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (_ann_id, ann) = person(&url, "ann", "member").await;
    let (_bob_id, bob) = person(&url, "bob", "member").await;
    let agent = ann.agent("agent-1").await.unwrap();
    let live = ann.publish_rule(&as_written()).await.unwrap().rule;
    let request = ann
        .publish_rule_as(&second_version(), Some(&agent))
        .await
        .unwrap()
        .approval
        .expect("the agent's version waits for approval");
    let at = 4_102_444_800_000;
    ann.publish_rule(&scheduled_rule("nightly", at))
        .await
        .unwrap();
    let proposal = bob
        .propose_org(&[OrgChange::SaveWorkspace {
            id: None,
            name: "Shop".into(),
            slug: "shop".into(),
        }])
        .await
        .unwrap();

    let canvas = ann.rule_canvas().await.unwrap();
    assert_eq!(names(&canvas), ["fix red pipeline", "nightly"]);
    let changed = &canvas.rules[0];
    assert_eq!(changed.rule.version, live.version, "the live version runs");
    let waiting = changed.waiting.as_ref().expect("the agent's version shows");
    let wanted: Rule = serde_json::from_value(second_version()).unwrap();
    assert_eq!(waiting.version, rule_version(&wanted));
    assert_eq!(waiting.agent, agent);
    assert_eq!(
        (waiting.channel.as_str(), waiting.seq),
        (request.channel.as_str(), request.seq)
    );
    assert!(
        waiting
            .diff
            .lines()
            .any(|l| l.starts_with("+ ") && l.contains("failed again")),
        "{}",
        waiting.diff
    );
    assert_eq!(changed.rule.next_run_at, None);
    assert_eq!(canvas.rules[1].rule.next_run_at, Some(at));
    assert!(canvas.rules[1].waiting.is_none());
    let open: Vec<&str> = canvas.proposals.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(open, [proposal.id.as_str()]);

    let canvas = bob.rule_canvas().await.unwrap();
    assert!(canvas.rules.is_empty(), "{:?}", names(&canvas));
    assert_eq!(canvas.proposals.len(), 1, "any signed member reads them");
}

fn mention_event(id: &str) -> RuleEvent {
    RuleEvent {
        id: id.into(),
        source: Source::new("hub", ""),
        at_ms: 1,
        kind: "hub.mention".into(),
        payload: json!({}),
    }
}

#[tokio::test]
async fn an_event_inside_min_interval_starts_no_run_and_the_rule_shows_why() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (_id, ann) = person(&url, "ann", "member").await;
    ann.publish_rule(&mention_rule("mine", "personal"))
        .await
        .unwrap();
    assert_eq!(ann.rule_inbound(&mention_event("e1")).await.unwrap(), 1);
    let taken = ann.rule_dispatch().await.unwrap();
    ann.rule_dispatch_done(&taken[0].key, Ok(Some("agent-1")))
        .await
        .unwrap();
    assert!(ann.rules().await.unwrap()[0].last_skip.is_none());

    assert_eq!(ann.rule_inbound(&mention_event("e2")).await.unwrap(), 0);
    assert_eq!(
        ann.rule_inbound(&mention_event("e1")).await.unwrap(),
        0,
        "a repeated Event"
    );

    let skip = ann.rules().await.unwrap()[0]
        .last_skip
        .clone()
        .expect("the skipped Event is recorded");
    assert_eq!(skip.event, "e2", "a repeated Event is not a skip");
    assert!(skip.reason.contains("min_interval"), "{}", skip.reason);
}

const WAITS_FOR_ITS_OWN_KIND: &str = "v: 1
name: waits for an answer
trigger: { on: hub.mention, min_interval: 5s }
reaction:
  steps:
    - wait: { until: { on: hub.mention }, timeout: 1h }
";

#[tokio::test]
async fn the_event_that_answers_a_waiting_run_does_not_also_start_its_rule() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (_id, ann) = person(&url, "ann", "member").await;
    let rule = serde_json::to_value(parse_rule(WAITS_FOR_ITS_OWN_KIND).unwrap()).unwrap();
    ann.publish_rule(&rule).await.unwrap();

    assert_eq!(ann.rule_inbound(&mention_event("ask")).await.unwrap(), 1);
    tokio::time::sleep(Duration::from_millis(5200)).await;
    assert_eq!(
        ann.rule_inbound(&mention_event("answer")).await.unwrap(),
        0,
        "the answer started a run of the rule it answered"
    );

    let canvas = ann.rule_canvas().await.unwrap();
    let runs = &canvas.rules[0].runs;
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_ne!(runs[0].status, "live");
}

const MENTIONS_AN_AGENT: &str = r#"v: 1
name: mentions back
trigger: { on: hub.mention }
reaction:
  steps:
    - post: { channel: ci, text: "@agent-1 look" }
"#;

#[tokio::test]
async fn a_rule_post_mentions_an_agent_and_that_mention_does_not_start_the_rule_again() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (_id, ann) = person(&url, "ann", "member").await;
    let agent = ann.agent("agent-1").await.unwrap();
    let rule = serde_json::to_value(parse_rule(MENTIONS_AN_AGENT).unwrap()).unwrap();
    ann.publish_rule(&rule).await.unwrap();

    assert_eq!(ann.rule_inbound(&mention_event("e1")).await.unwrap(), 1);
    let mentions = ann.mentions(0).await.unwrap();
    assert_eq!(mentions.len(), 1, "the rule's post mentions no Agent");
    assert_eq!(mentions[0].agent, agent);
    assert!(mentions[0].from_owner);

    let echo = RuleEvent {
        payload: json!({ "hub": "embedded", "mention": mentions[0] }),
        ..mention_event("e2")
    };
    assert_eq!(ann.rule_inbound(&echo).await.unwrap(), 0);
    let skip = ann.rules().await.unwrap()[0]
        .last_skip
        .clone()
        .expect("the refusal is recorded");
    assert_eq!(skip.event, "e2");
    assert!(
        skip.reason.contains("does not start itself"),
        "{}",
        skip.reason
    );

    let deep = RuleEvent {
        payload: json!({ "mention": { "event": {
            "tags": [["rule-run", "run-x", "rule-other", "3"]]
        } } }),
        ..mention_event("e3")
    };
    assert_eq!(ann.rule_inbound(&deep).await.unwrap(), 0);
    let skip = ann.rules().await.unwrap()[0].last_skip.clone().unwrap();
    assert_eq!(skip.event, "e3");
    assert!(skip.reason.contains("chain"), "{}", skip.reason);
}

#[tokio::test]
async fn an_edit_by_id_meets_the_yaml_publish_refuses_a_stale_base_and_supersedes_an_agent_version()
{
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (_ann_id, ann) = person(&url, "ann", "member").await;
    let agent = ann.agent("agent-1").await.unwrap();
    let from_yaml = ann.publish_rule(&as_written()).await.unwrap().rule;

    let by_agent = serde_json::to_value(
        parse_rule(&RULE.replace("failed\"", "failed, says the agent\"")).unwrap(),
    )
    .unwrap();
    let request = ann
        .publish_rule_as(&by_agent, Some(&agent))
        .await
        .unwrap()
        .approval
        .expect("the agent's version waits for approval");

    let stored = &from_yaml.ast;
    let canvas: Value = serde_json::from_str(&format!(
        r#"{{"reaction": {{"steps": {}}},
            "trigger": {{"min_interval": "600s", "source": {}, "on": {}}},
            "name": {}, "v": 1}}"#,
        stored["reaction"]["steps"],
        stored["trigger"]["source"],
        stored["trigger"]["on"],
        stored["name"],
    ))
    .unwrap();
    let same = ann
        .publish_rule_edit(&canvas, &from_yaml.id, Some(from_yaml.version.as_str()))
        .await
        .unwrap();
    assert!(!same.changed);
    assert_eq!(same.rule.version, from_yaml.version);

    let mut renamed = second_version();
    renamed["name"] = json!("fix red pipeline again");
    let edited = ann
        .publish_rule_edit(&renamed, &from_yaml.id, Some(from_yaml.version.as_str()))
        .await
        .unwrap();
    assert!(edited.changed);
    assert_eq!(edited.rule.id, from_yaml.id);
    assert_eq!(edited.rule.name, "fix red pipeline again");

    let mut stale = second_version();
    stale["name"] = json!("fix red pipeline thrice");
    let refused = ann
        .publish_rule_edit(&stale, &from_yaml.id, Some(from_yaml.version.as_str()))
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("(409)"), "{refused}");
    let listed = ann.rules().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "fix red pipeline again");
    assert_eq!(listed[0].version, edited.rule.version);

    answer(&ann, &request.channel, request.seq, "allow").await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(
        status_of(&ann, &from_yaml.id).await,
        ("live".into(), edited.rule.version.clone())
    );
}

#[tokio::test]
async fn a_workspace_rule_is_turned_off_or_deleted_by_its_owner_or_a_rules_team_holder_only() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    admin(&url)
        .admin_change(&AdminChange::SaveRole {
            id: None,
            name: "lead".into(),
            permissions: ["rules.write", "rules.team"].map(String::from).to_vec(),
        })
        .await
        .unwrap();
    let lead_role = admin(&url)
        .admin_view()
        .await
        .unwrap()
        .roles
        .into_iter()
        .find(|r| r.name == "lead")
        .unwrap()
        .id;
    let (lee_id, lee) = person(&url, "lee", &lead_role).await;
    let (eve_id, eve) = person(&url, "eve", "admin").await;
    let (_ann_id, ann) = person(&url, "ann", "member").await;
    let shop = workspace(&eve, "shop").await;
    let rule = lee
        .publish_rule(&team_rule("team", &shop))
        .await
        .unwrap()
        .rule;

    for refused in [
        ann.set_rule_status(&rule.id, false).await.unwrap_err(),
        ann.delete_rule(&rule.id).await.unwrap_err(),
    ] {
        let refused = refused.to_string();
        assert!(
            refused.contains("(403)") && refused.contains("`rules.team`"),
            "{refused}"
        );
    }

    let off = lee.set_rule_status(&rule.id, false).await.unwrap();
    assert_eq!(off.status, "disabled");
    assert_eq!(off.disabled_reason.as_deref(), Some("turned off by lee"));
    assert_eq!(
        off.disabled_by
            .as_ref()
            .map(|by| (by.id.as_str(), by.name.as_str())),
        Some((lee_id.as_str(), "lee"))
    );
    let on = eve.set_rule_status(&rule.id, true).await.unwrap();
    assert_eq!(on.status, "live");
    assert_eq!(on.disabled_reason, None);
    assert_eq!(on.disabled_by, None);
    let rows = audit_of(&url, &rule.id).await;
    assert_eq!(rows[0].0, AuditAction::RuleEnabled, "{rows:?}");
    assert_eq!(rows[0].1, eve_id);
    assert_eq!(rows[1].0, AuditAction::RuleDisabled, "{rows:?}");

    eve.delete_rule(&rule.id).await.unwrap();
    assert!(lee.rules().await.unwrap().is_empty());
    assert_eq!(
        audit_of(&url, &rule.id).await[0].0,
        AuditAction::RuleDeleted
    );
}

fn scheduled_rule(name: &str, at_ms: i64) -> Value {
    let text = format!(
        "v: 1
name: {name}
trigger: {{ on: schedule.due, source: {{ schedule: {{ at_ms: {at_ms} }} }} }}
reaction:
  steps:
    - send_prompt: {{ to: {{ agent: a }}, text: go }}
"
    );
    serde_json::to_value(parse_rule(&text).unwrap()).unwrap()
}

#[tokio::test]
async fn a_schedule_rule_turned_off_starts_no_run_and_starts_again_when_turned_on() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (_id, ann) = person(&url, "ann", "member").await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let due = now + 2500;
    let kept = ann
        .publish_rule(&scheduled_rule("kept off", due))
        .await
        .unwrap()
        .rule;
    let back = ann
        .publish_rule(&scheduled_rule("back on", due))
        .await
        .unwrap()
        .rule;
    ann.set_rule_status(&kept.id, false).await.unwrap();
    ann.set_rule_status(&back.id, false).await.unwrap();
    ann.set_rule_status(&back.id, true).await.unwrap();

    for _ in 0..60 {
        if ran(&ann, "back on").await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        ran(&ann, "back on").await,
        "turned on again, it ran at its time"
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        !ran(&ann, "kept off").await,
        "a rule turned off started a run"
    );
}

fn run_agent_rule(name: &str, workspace: &str, project: &str, isolation: &str) -> Value {
    let text = format!(
        "v: 1
name: {name}
scope: workspace:{workspace}
trigger: {{ on: hub.mention }}
reaction:
  steps:
    - run_agent:
        id: build
        project: {project}
        branch: try-box
        prompt: fix the login page
        on: {{ label: [gpu] }}{isolation}
"
    );
    serde_json::to_value(parse_rule(&text).unwrap()).unwrap()
}

#[tokio::test]
async fn a_workspace_rule_starts_its_agent_in_a_container_on_a_team_machine_with_the_publisher_offline(
) {
    use berth_core::machines::Isolation;
    use berth_hub::{MachineChange, MachineRegistration, MachineWork, WorkDone};

    let dir = tempfile::tempdir().unwrap();
    let (_hub, url) = start(&dir.path().join("hub.db")).await;
    let (_eve_id, eve) = person(&url, "eve", "admin").await;
    let (bob_id, bob_token) = HubClient::pair(&url, "bob").await.unwrap();
    admin(&url)
        .admin_change(&AdminChange::SetRole {
            member: bob_id,
            role: "member".into(),
        })
        .await
        .unwrap();
    let bob = HubClient::new(&url, &bob_token).unwrap();
    let shop = workspace(&eve, "shop").await;
    let project = eve
        .resolve_projects(&["git@example.com:org/app.git".into()])
        .await
        .unwrap()[0]
        .project
        .clone()
        .unwrap();
    eve.org_change(&OrgChange::AssignProject {
        project: project.clone(),
        workspace: Some(shop.clone()),
    })
    .await
    .unwrap();
    let machine = "mc-bobbox00001";
    bob.register_machine(&MachineRegistration {
        id: machine.into(),
        name: "bob-box".into(),
        labels: ["os:linux", "gpu", "isolation:host", "isolation:container"]
            .iter()
            .map(|l| l.to_string())
            .collect(),
        facts: json!({ "capacity": { "max": 4, "running": 0 } }),
        accepts: vec!["own".into(), "team".into()],
    })
    .await
    .unwrap();
    eve.machine_change(&MachineChange::SetTeam {
        machine: "bob-box".into(),
        team: true,
    })
    .await
    .unwrap();

    let on_the_host = eve
        .publish_rule(&run_agent_rule(
            "on the host",
            &shop,
            &project,
            "\n        isolation: host",
        ))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        on_the_host.contains("`machines.host_unattended`"),
        "{on_the_host}"
    );
    eve.publish_rule(&run_agent_rule("build", &shop, &project, ""))
        .await
        .unwrap();

    assert_eq!(inbound(&url, &bob_token, "e1", &project).await, 1);
    let mut work = Vec::new();
    for _ in 0..50 {
        work = bob.machine_work(machine).await.unwrap();
        if !work.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(work.len(), 1, "the rule's Agent reached the team Machine");
    let MachineWork::StartAgent {
        project: placed_project,
        isolation,
        requester,
        branch,
        ..
    } = &work[0].work
    else {
        panic!("{:?}", work[0].work);
    };
    assert_eq!(
        *isolation,
        Isolation::Container,
        "a workspace rule's Agent is walled off"
    );
    assert_eq!(
        requester.name, "eve",
        "the publisher places it, offline or not"
    );
    assert_eq!(placed_project.id, project);
    assert_eq!(branch.as_deref(), Some("try-box"));

    bob.machine_work_done(&WorkDone {
        id: work[0].id.clone(),
        agent: Some("agent-7".into()),
        channel: Some("app/try-box".into()),
        error: None,
        report: None,
        spent: None,
        prompts_observed: None,
    })
    .await
    .unwrap();

    let mut status = String::new();
    for _ in 0..50 {
        let canvas = eve.rule_canvas().await.unwrap();
        status = canvas
            .rules
            .iter()
            .find(|r| r.rule.name == "build")
            .and_then(|r| r.runs.first())
            .map(|run| run.status.clone())
            .unwrap_or_default();
        if status == "done" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(status, "done", "the run goes on once the Agent started");
}
