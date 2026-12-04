use berth_core::rules::decide::rule_version;
use berth_core::rules::{parse_rule, Rule};
use berth_hub::client::HubClient;
use berth_hub::{serve, AdminChange, AuditAction, Hub, CAPABILITY_RULES};
use serde_json::{json, Value};
use std::path::Path;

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
