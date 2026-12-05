use super::*;
use crate::protocol::{ModelTokens, TokenUsage};

fn payments() -> WorkspaceRef {
    WorkspaceRef {
        id: "w-pay".to_owned(),
        name: "payments".to_owned(),
    }
}

fn policy(scope: PolicyScope, kinds: &[AccessKind], default_account: Option<&str>) -> AccessPolicy {
    AccessPolicy {
        scope,
        kinds: kinds.to_vec(),
        default_account: default_account.map(str::to_owned),
    }
}

fn gateway(name: &str) -> ModelAccount {
    ModelAccount {
        name: name.to_owned(),
        kind: AccessKind::Gateway,
        api: ModelApi::Anthropic,
        models: Vec::new(),
        workspaces: Vec::new(),
        rates: ModelRates::new(),
    }
}

fn ask(started_by: StartedBy, access: Option<Requested>) -> Ask {
    Ask {
        agent_kind: AgentKind::Claude,
        model: None,
        access,
        started_by,
    }
}

#[test]
fn a_workspace_rules_new_agent_never_gets_personal_even_when_people_may_use_it() {
    let effective = EffectivePolicy::of(&[], Some(&payments()));
    assert!(effective.allows(AccessKind::Personal));
    assert_eq!(
        decide(&effective, &[], &ask(StartedBy::Person, None)),
        Ok(Choice::Personal)
    );

    let refused = decide(
        &effective,
        &[],
        &ask(StartedBy::WorkspaceRule, Some(Requested::Personal)),
    )
    .expect_err("a workspace rule asked for personal");
    assert!(matches!(
        refused.reason,
        RefusalReason::PersonalForWorkspaceRule { .. }
    ));
    assert!(refused.to_string().contains("`payments`"), "{refused}");

    let corp = gateway("corp-gateway");
    assert_eq!(
        decide(
            &effective,
            std::slice::from_ref(&corp),
            &ask(StartedBy::WorkspaceRule, None)
        ),
        Ok(Choice::Account(corp))
    );
}

#[test]
fn a_workspace_policy_narrows_the_organizations() {
    let rows = [
        policy(
            PolicyScope::Org,
            &[AccessKind::Personal, AccessKind::Gateway],
            None,
        ),
        policy(
            PolicyScope::Workspace("w-pay".to_owned()),
            &[AccessKind::Gateway, AccessKind::ServiceAccount],
            None,
        ),
        policy(PolicyScope::Workspace("w-other".to_owned()), &[], None),
    ];
    assert_eq!(
        EffectivePolicy::of(&rows, Some(&payments())).kinds,
        vec![AccessKind::Gateway]
    );
    assert_eq!(
        EffectivePolicy::of(&rows, None).kinds,
        vec![AccessKind::Personal, AccessKind::Gateway]
    );
    assert_eq!(
        EffectivePolicy::of(&[], Some(&payments())).kinds,
        AccessKind::ALL.to_vec()
    );
}

#[test]
fn an_ask_that_names_nobody_takes_the_default_account() {
    let rows = [
        policy(PolicyScope::Org, &AccessKind::ALL, Some("org-gateway")),
        policy(
            PolicyScope::Workspace("w-pay".to_owned()),
            &AccessKind::ALL,
            Some("pay-gateway"),
        ),
    ];
    let accounts = [gateway("org-gateway"), gateway("pay-gateway")];
    let effective = EffectivePolicy::of(&rows, Some(&payments()));
    assert_eq!(
        decide(&effective, &accounts, &ask(StartedBy::Person, None)),
        Ok(Choice::Account(accounts[1].clone()))
    );
    assert_eq!(
        decide(
            &effective,
            &accounts,
            &ask(StartedBy::Person, Some(Requested::Personal))
        ),
        Ok(Choice::Personal)
    );
}

#[test]
fn cost_is_none_when_one_model_has_no_rate() {
    let rates = ModelRates::from([(
        "claude-sonnet".to_owned(),
        ModelRate {
            input: 3.0,
            output: 15.0,
            cache_read: None,
            cache_write_5m: None,
            cache_write_1h: None,
        },
    )]);
    let spent = |model: &str| ModelTokens {
        model: model.to_owned(),
        input: 1_000_000,
        output: 1_000_000,
        ..Default::default()
    };
    let priced = TokenUsage {
        by_model: vec![spent("claude-sonnet-4-5")],
    };
    assert_eq!(cost(&priced, &rates), Some(18.0));

    let mixed = TokenUsage {
        by_model: vec![spent("claude-sonnet-4-5"), spent("claude-opus-5")],
    };
    assert_eq!(cost(&mixed, &rates), None);
}

#[test]
fn a_definition_preferring_gateway_gets_the_workspaces_gateway_until_the_policy_drops_it() {
    let corp = gateway("corp-gateway");
    let prefer = [AccessKind::Gateway, AccessKind::Personal];
    let open = EffectivePolicy::of(&[], Some(&payments()));
    assert_eq!(
        preferred(
            &open,
            std::slice::from_ref(&corp),
            AgentKind::Claude,
            &prefer
        ),
        Ok(Some(Requested::Account("corp-gateway".to_owned())))
    );
    assert_eq!(
        preferred(&open, std::slice::from_ref(&corp), AgentKind::Claude, &[]),
        Ok(None)
    );

    let no_gateway = EffectivePolicy::of(
        &[policy(
            PolicyScope::Workspace("w-pay".to_owned()),
            &[AccessKind::Personal],
            None,
        )],
        Some(&payments()),
    );
    let refused = preferred(
        &no_gateway,
        std::slice::from_ref(&corp),
        AgentKind::Claude,
        &[AccessKind::Gateway],
    )
    .expect_err("the Workspace allows no gateway");
    assert!(matches!(
        refused.reason,
        RefusalReason::PreferenceNotAllowed { .. }
    ));
    assert!(refused.to_string().contains("`payments`"), "{refused}");
    assert!(refused.to_string().contains("`gateway`"), "{refused}");
}
