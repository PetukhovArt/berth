use berth_core::agent::AgentKind;
use berth_core::model_access::{
    AccessKind, AccessPolicy, EffectivePolicy, ModelAccount, ModelApi, ModelRate, ModelRates,
    PolicyScope, WorkspaceRef,
};
use berth_core::protocol::ModelTokens;
use berth_core::rules::parse_rule;
use berth_hub::client::HubClient;
use berth_hub::{
    serve, serve_with, AccountStatus, AdminChange, AuditAction, AuthConfig, LeaseAsk, ModelChange,
    Options, OrgChange, UsageGroup, UsageQuery, UsageReport, UsageView, CAPABILITY_MODEL_ACCESS,
    HUB_PROTOCOL, LEASE_TTL_MS, PROTOCOL_HEADER,
};
use std::path::Path;
use std::time::Duration;

const ADMIN: &str = "admin-secret";

async fn keyed_hub(dir: &Path) -> String {
    std::fs::write(dir.join("hub.key"), format!("{}=", "A".repeat(43))).unwrap();
    let auth = AuthConfig::parse("[secrets]\nkey_file = \"hub.key\"\n", dir).unwrap();
    let hub = serve_with(
        &dir.join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Options {
            admin_token: Some(ADMIN.into()),
            auth: Some(auth),
            ..Options::default()
        },
    )
    .await
    .unwrap();
    format!("http://{}", hub.addr)
}

async fn person(url: &str, name: &str, role: &str) -> (String, HubClient) {
    let (id, token) = HubClient::pair(url, name).await.unwrap();
    HubClient::new(url, ADMIN)
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id,
            role: role.into(),
        })
        .await
        .unwrap();
    (token.clone(), HubClient::new(url, &token).unwrap())
}

async fn workspace(admin: &HubClient, slug: &str) -> String {
    let org = admin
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

fn policy(scope: PolicyScope, kinds: &[AccessKind]) -> ModelChange {
    ModelChange::SetPolicy(AccessPolicy {
        scope,
        kinds: kinds.to_vec(),
        default_account: None,
    })
}

fn gateway(name: &str, base_url: Option<&str>) -> ModelChange {
    ModelChange::SaveAccount {
        id: None,
        account: ModelAccount {
            name: name.into(),
            kind: AccessKind::Gateway,
            api: ModelApi::Anthropic,
            models: Vec::new(),
            workspaces: Vec::new(),
            rates: Default::default(),
        },
        base_url: base_url.map(String::from),
    }
}

#[tokio::test]
async fn a_workspace_policy_narrows_the_organizations_and_only_models_manage_sets_it() {
    let dir = tempfile::tempdir().unwrap();
    let url = keyed_hub(dir.path()).await;
    let (_, eve) = person(&url, "eve", "admin").await;
    let (_, ann) = person(&url, "ann", "member").await;
    let shop = workspace(&eve, "shop").await;

    let refused = ann
        .models_change(&policy(PolicyScope::Org, &[AccessKind::Gateway]))
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(refused.contains("models.manage"), "{refused}");

    eve.models_change(&policy(PolicyScope::Org, &AccessKind::ALL))
        .await
        .unwrap();
    eve.models_change(&policy(
        PolicyScope::Workspace(shop.clone()),
        &[AccessKind::Gateway, AccessKind::ServiceAccount],
    ))
    .await
    .unwrap();
    let unknown = eve
        .models_change(&policy(
            PolicyScope::Workspace("w-missing".into()),
            &[AccessKind::Gateway],
        ))
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(unknown.contains("no Workspace `w-missing`"), "{unknown}");

    let view = ann.models().await.unwrap();
    assert!(view.mine.use_accounts);
    assert!(!view.mine.service);
    let in_shop = EffectivePolicy::of(
        &view.policies,
        Some(&WorkspaceRef {
            id: shop.clone(),
            name: "shop".into(),
        }),
    );
    assert_eq!(
        in_shop.kinds,
        [AccessKind::Gateway, AccessKind::ServiceAccount]
    );
    assert_eq!(
        EffectivePolicy::of(&view.policies, None).kinds,
        AccessKind::ALL
    );

    let audit = HubClient::new(&url, ADMIN)
        .unwrap()
        .admin_view()
        .await
        .unwrap()
        .audit;
    let target = format!("workspace:{shop}");
    assert!(audit.iter().any(|e| e.action == AuditAction::ModelPolicySet
        && e.target == target
        && e.actor_name == "eve"));

    let version = ann.hub_version().await.unwrap();
    assert!(version
        .capabilities
        .iter()
        .any(|c| c == CAPABILITY_MODEL_ACCESS));
}

#[tokio::test]
async fn a_model_account_named_personal_or_a_gateway_without_a_url_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let url = keyed_hub(dir.path()).await;
    let (_, eve) = person(&url, "eve", "admin").await;

    let named = eve
        .models_change(&gateway("personal", Some("http://127.0.0.1:9")))
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(named.contains("`personal`"), "{named}");
    let no_url = eve
        .models_change(&gateway("corp-gateway", None))
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(no_url.contains("needs a URL"), "{no_url}");
    assert!(eve.models().await.unwrap().accounts.is_empty());
}

#[tokio::test]
async fn no_route_returns_a_secret_and_the_database_does_not_hold_it_in_plain_text() {
    let dir = tempfile::tempdir().unwrap();
    let url = keyed_hub(dir.path()).await;
    let (token, eve) = person(&url, "eve", "admin").await;
    let secret = ["fixture", "gateway", "value", "0042"].join("-");

    eve.models_change(&gateway("corp-gateway", Some("http://127.0.0.1:9")))
        .await
        .unwrap();
    let view = eve
        .models_change(&ModelChange::SetSecret {
            account: "corp-gateway".into(),
            secret: secret.clone(),
        })
        .await
        .unwrap();
    let account = &view.accounts[0];
    assert!(account.has_secret);
    assert_eq!(account.secret_tail.as_deref(), Some("0042"));
    assert!(view.keeps_secrets);

    let http = reqwest::Client::new();
    for path in ["/models", "/admin"] {
        let body = http
            .get(format!("{url}{path}"))
            .bearer_auth(&token)
            .header(PROTOCOL_HEADER, HUB_PROTOCOL.to_string())
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(!body.contains(&secret), "{path} returned the secret");
    }
    for file in ["hub.db", "hub.db-wal"] {
        let Ok(bytes) = std::fs::read(dir.path().join(file)) else {
            continue;
        };
        assert!(
            !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
            "{file} holds the secret in plain text"
        );
    }
    let audit = eve.admin_view().await.unwrap().audit;
    assert!(audit
        .iter()
        .any(|e| e.action == AuditAction::ModelAccountRotated && e.target == account.id));
}

#[tokio::test]
async fn a_hub_without_a_secrets_key_refuses_to_store_a_secret_and_names_the_setting() {
    let dir = tempfile::tempdir().unwrap();
    let hub = serve(
        &dir.path().join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Some(ADMIN.into()),
        None,
    )
    .await
    .unwrap();
    let url = format!("http://{}", hub.addr);
    let (_, eve) = person(&url, "eve", "admin").await;
    eve.models_change(&gateway("corp-gateway", Some("http://127.0.0.1:9")))
        .await
        .unwrap();
    let refused = eve
        .models_change(&ModelChange::SetSecret {
            account: "corp-gateway".into(),
            secret: "x".repeat(12),
        })
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(refused.contains("[secrets]"), "{refused}");
    assert!(!eve.models().await.unwrap().keeps_secrets);
}

fn fixture_secret(tail: &str) -> String {
    ["fixture", "lease", "value", tail].join("-")
}

fn set_secret(account: &str, secret: &str) -> ModelChange {
    ModelChange::SetSecret {
        account: account.into(),
        secret: secret.into(),
    }
}

fn ask(account: &str, project: Option<&str>) -> LeaseAsk {
    LeaseAsk {
        account: Some(account.into()),
        project: project.map(String::from),
        agent_kind: AgentKind::Claude,
        model: None,
        dispatch: None,
        work: None,
    }
}

async fn project_in(admin: &HubClient, workspace: &str) -> String {
    let project = admin
        .resolve_projects(&["git@example.com:org/app.git".into()])
        .await
        .unwrap()[0]
        .project
        .clone()
        .unwrap();
    admin
        .org_change(&OrgChange::AssignProject {
            project: project.clone(),
            workspace: Some(workspace.into()),
        })
        .await
        .unwrap();
    project
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[tokio::test]
async fn a_member_leases_a_gateway_open_to_the_workspace_until_its_policy_drops_gateways() {
    let dir = tempfile::tempdir().unwrap();
    let url = keyed_hub(dir.path()).await;
    let (_, eve) = person(&url, "eve", "admin").await;
    let (_, ann) = person(&url, "ann", "member").await;
    let shop = workspace(&eve, "shop").await;
    let project = project_in(&eve, &shop).await;
    let secret = fixture_secret("0007");
    eve.models_change(&gateway("corp-gateway", Some("http://127.0.0.1:9")))
        .await
        .unwrap();
    eve.models_change(&set_secret("corp-gateway", &secret))
        .await
        .unwrap();
    eve.models_change(&policy(
        PolicyScope::Workspace(shop.clone()),
        &[AccessKind::Personal, AccessKind::Gateway],
    ))
    .await
    .unwrap();

    let before = now_ms();
    let lease = ann
        .models_lease(&ask("corp-gateway", Some(&project)))
        .await
        .unwrap();
    assert_eq!(lease.secret, secret);
    assert_eq!(lease.kind, AccessKind::Gateway);
    assert_eq!(lease.base_url.as_deref(), Some("http://127.0.0.1:9"));
    assert!(lease.expires_at >= before + LEASE_TTL_MS);
    assert!(!format!("{lease:?}").contains(&secret));

    eve.models_change(&policy(
        PolicyScope::Workspace(shop.clone()),
        &[AccessKind::Personal, AccessKind::ServiceAccount],
    ))
    .await
    .unwrap();
    let refused = ann
        .models_lease(&ask("corp-gateway", Some(&project)))
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(refused.contains("`shop`"), "{refused}");
    assert!(refused.contains("`corp-gateway`"), "{refused}");
    assert!(!refused.contains(&secret), "{refused}");
}

#[tokio::test]
async fn a_service_account_key_is_leased_only_to_a_holder_of_models_service() {
    let dir = tempfile::tempdir().unwrap();
    let url = keyed_hub(dir.path()).await;
    let (_, eve) = person(&url, "eve", "admin").await;
    let (_, ann) = person(&url, "ann", "member").await;
    let secret = fixture_secret("0011");
    eve.models_change(&ModelChange::SaveAccount {
        id: None,
        account: ModelAccount {
            name: "corp-key".into(),
            kind: AccessKind::ServiceAccount,
            api: ModelApi::Anthropic,
            models: Vec::new(),
            workspaces: Vec::new(),
            rates: Default::default(),
        },
        base_url: None,
    })
    .await
    .unwrap();
    eve.models_change(&set_secret("corp-key", &secret))
        .await
        .unwrap();

    let refused = ann
        .models_lease(&ask("corp-key", None))
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(refused.contains("models.service"), "{refused}");
    let lease = eve.models_lease(&ask("corp-key", None)).await.unwrap();
    assert_eq!(lease.secret, secret);
    assert_eq!(lease.kind, AccessKind::ServiceAccount);
}

#[tokio::test]
async fn an_account_that_is_off_and_a_revoked_member_get_no_secret() {
    let dir = tempfile::tempdir().unwrap();
    let url = keyed_hub(dir.path()).await;
    let (_, eve) = person(&url, "eve", "admin").await;
    let (ann_id, ann_token) = HubClient::pair(&url, "ann").await.unwrap();
    let operator = HubClient::new(&url, ADMIN).unwrap();
    operator
        .admin_change(&AdminChange::SetRole {
            member: ann_id.clone(),
            role: "member".into(),
        })
        .await
        .unwrap();
    let ann = HubClient::new(&url, &ann_token).unwrap();
    let secret = fixture_secret("0013");
    eve.models_change(&gateway("corp-gateway", Some("http://127.0.0.1:9")))
        .await
        .unwrap();
    eve.models_change(&set_secret("corp-gateway", &secret))
        .await
        .unwrap();
    ann.models_lease(&ask("corp-gateway", None)).await.unwrap();

    eve.models_change(&ModelChange::SetAccountStatus {
        account: "corp-gateway".into(),
        status: AccountStatus::Off,
    })
    .await
    .unwrap();
    let off = ann
        .models_lease(&ask("corp-gateway", None))
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(off.contains("is off"), "{off}");
    eve.models_change(&ModelChange::SetAccountStatus {
        account: "corp-gateway".into(),
        status: AccountStatus::On,
    })
    .await
    .unwrap();

    operator
        .admin_change(&AdminChange::Revoke { member: ann_id })
        .await
        .unwrap();
    assert!(ann.models_lease(&ask("corp-gateway", None)).await.is_err());
    assert!(eve.models().await.unwrap().accounts[0].leased_to_revoked);

    eve.models_change(&set_secret("corp-gateway", &fixture_secret("0017")))
        .await
        .unwrap();
    assert!(!eve.models().await.unwrap().accounts[0].leased_to_revoked);
}

fn priced_gateway(name: &str, rates: ModelRates) -> ModelChange {
    ModelChange::SaveAccount {
        id: None,
        account: ModelAccount {
            name: name.into(),
            kind: AccessKind::Gateway,
            api: ModelApi::Anthropic,
            models: Vec::new(),
            workspaces: Vec::new(),
            rates,
        },
        base_url: Some("http://127.0.0.1:9".into()),
    }
}

fn sonnet(input: u64, output: u64) -> ModelTokens {
    ModelTokens {
        model: "claude-sonnet-4-5".into(),
        input,
        output,
        ..Default::default()
    }
}

fn report(lease: &str, session: &str, tokens: ModelTokens) -> UsageReport {
    UsageReport {
        lease: lease.into(),
        session: session.repeat(16),
        by_model: vec![tokens],
    }
}

fn grouped(group: UsageGroup) -> UsageQuery {
    UsageQuery {
        group,
        ..Default::default()
    }
}

fn input_of(view: &UsageView, name: Option<&str>) -> u64 {
    view.rows
        .iter()
        .find(|row| row.name.as_deref() == name)
        .unwrap_or_else(|| panic!("no row {name:?} in {view:?}"))
        .by_model
        .iter()
        .map(|m| m.input)
        .sum()
}

async fn dispatched_key(hub: &HubClient) -> String {
    for _ in 0..100 {
        if let Some(row) = hub.rule_dispatch().await.unwrap().into_iter().next() {
            return row.key;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no prompt was dispatched within 10 s");
}

#[tokio::test]
async fn a_repeated_usage_report_counts_once_and_the_view_groups_by_rule_and_by_account() {
    let dir = tempfile::tempdir().unwrap();
    let url = keyed_hub(dir.path()).await;
    let (_, eve) = person(&url, "eve", "admin").await;
    let (_, ann) = person(&url, "ann", "member").await;
    let (_, bob) = person(&url, "bob", "member").await;
    let rates = ModelRates::from([(
        "claude-".to_owned(),
        ModelRate {
            input: 3.0,
            output: 15.0,
            cache_read: None,
            cache_write_5m: None,
            cache_write_1h: None,
        },
    )]);
    eve.models_change(&priced_gateway("corp-gateway", rates))
        .await
        .unwrap();
    eve.models_change(&set_secret("corp-gateway", &fixture_secret("0019")))
        .await
        .unwrap();
    eve.models_change(&priced_gateway("side-gateway", ModelRates::new()))
        .await
        .unwrap();
    eve.models_change(&set_secret("side-gateway", &fixture_secret("0023")))
        .await
        .unwrap();

    let rule = format!(
        r#"v: 1
name: nightly
trigger:
  on: schedule.due
  source: {{ schedule: {{ at_ms: {} }} }}
reaction:
  steps:
    - send_prompt: {{ to: {{ agent: agent-1 }}, text: "go" }}
"#,
        now_ms()
    );
    let ast = serde_json::to_value(parse_rule(&rule).unwrap()).unwrap();
    ann.publish_rule(&ast).await.unwrap();
    let by_rule = LeaseAsk {
        dispatch: Some(dispatched_key(&ann).await),
        ..ask("corp-gateway", None)
    };
    let ruled = ann.models_lease(&by_rule).await.unwrap().lease;
    let own = ann
        .models_lease(&ask("corp-gateway", None))
        .await
        .unwrap()
        .lease;
    let bobs = bob
        .models_lease(&ask("side-gateway", None))
        .await
        .unwrap()
        .lease;

    ann.models_usage_report(&report(&ruled, "a1", sonnet(100, 10)))
        .await
        .unwrap();
    ann.models_usage_report(&report(&ruled, "a1", sonnet(100, 10)))
        .await
        .unwrap();
    ann.models_usage_report(&report(&ruled, "a1", sonnet(40, 4)))
        .await
        .unwrap();
    ann.models_usage_report(&report(&own, "b2", sonnet(50, 5)))
        .await
        .unwrap();
    bob.models_usage_report(&report(&bobs, "c3", sonnet(7, 0)))
        .await
        .unwrap();
    let refused = ann
        .models_usage_report(&report(&bobs, "d4", sonnet(1, 1)))
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(refused.contains("not your lease"), "{refused}");
    let named = ann
        .models_usage_report(&UsageReport {
            session: "fix the login page".into(),
            ..report(&own, "e5", sonnet(1, 1))
        })
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(named.contains("hex digits"), "{named}");

    let accounts = eve
        .models_usage(&grouped(UsageGroup::Account))
        .await
        .unwrap();
    assert!(!accounts.mine);
    assert_eq!(accounts.rows.len(), 2, "{accounts:?}");
    assert_eq!(input_of(&accounts, Some("corp-gateway")), 150);
    assert_eq!(input_of(&accounts, Some("side-gateway")), 7);
    let corp = accounts
        .rows
        .iter()
        .find(|row| row.name.as_deref() == Some("corp-gateway"))
        .unwrap();
    let expected = (150.0 * 3.0 + 15.0 * 15.0) / 1_000_000.0;
    assert!((corp.cost.unwrap() - expected).abs() < 1e-12, "{corp:?}");
    let side = accounts
        .rows
        .iter()
        .find(|row| row.name.as_deref() == Some("side-gateway"))
        .unwrap();
    assert_eq!(side.cost, None);

    let rules = eve.models_usage(&grouped(UsageGroup::Rule)).await.unwrap();
    assert_eq!(rules.rows.len(), 2, "{rules:?}");
    assert_eq!(input_of(&rules, Some("nightly")), 100);
    assert_eq!(input_of(&rules, None), 57);

    let anns = ann
        .models_usage(&grouped(UsageGroup::Member))
        .await
        .unwrap();
    assert!(anns.mine);
    assert_eq!(anns.rows.len(), 1, "{anns:?}");
    assert_eq!(input_of(&anns, Some("ann")), 150);
    let anns_accounts = ann
        .models_usage(&grouped(UsageGroup::Account))
        .await
        .unwrap();
    assert_eq!(anns_accounts.rows.len(), 1, "{anns_accounts:?}");
    assert_eq!(input_of(&anns_accounts, Some("corp-gateway")), 150);
}
