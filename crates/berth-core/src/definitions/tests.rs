use super::*;

const PIPELINE_FIXER: &str = r#"v: 1
name: pipeline-fixer
title: Pipeline fixer
note: fixes red pipelines on merge requests
scope: workspace:w-3f9a
harness: claude
model: opus
effort: high
instructions:
  before: You fix failing CI pipelines.
  after: Push once the pipeline is green.
setup: review-tools
"#;

#[test]
fn a_good_definition_round_trips_through_yaml_to_the_same_version() {
    let definition = parse_definition(PIPELINE_FIXER, Some("pipeline-fixer")).expect("valid");
    assert_eq!(definition.scope, Scope::Workspace("w-3f9a".to_owned()));
    let again =
        parse_definition(&to_yaml(&definition), Some("pipeline-fixer")).expect("rendered YAML");
    assert_eq!(again, definition);
    assert_eq!(definition_version(&again), definition_version(&definition));
}

#[test]
fn a_bad_definition_reports_the_line_and_the_reason() {
    let text = PIPELINE_FIXER.replace("harness: claude", "harness: clod");
    let errors = parse_definition(&text, Some("fixer")).expect_err("two problems");
    let found: Vec<(u64, &str)> = errors.iter().map(|e| (e.line, e.path.as_str())).collect();
    assert_eq!(found, vec![(2, "name"), (6, "harness")]);
    assert!(errors[0].message.contains("fixer.yaml"), "{}", errors[0]);
    assert!(errors[1].message.contains("clod"), "{}", errors[1]);
    assert!(errors[1].message.contains("`claude`"), "{}", errors[1]);

    let text = PIPELINE_FIXER.replace("model: opus", "modle: opus");
    let errors = parse_definition(&text, None).expect_err("unknown field");
    assert_eq!(errors[0].line, 7, "{}", errors[0]);
    assert!(errors[0].message.contains("modle"), "{}", errors[0]);
}

#[test]
fn the_json_schema_in_docs_matches_the_rust_types() {
    let file =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/definition.schema.json");
    let schema = json_schema();
    if std::env::var_os("BERTH_SCHEMA_BLESS").is_some() {
        std::fs::write(&file, &schema).expect("write the schema");
    }
    let on_disk = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        on_disk == schema,
        "docs/definition.schema.json is stale: run the test with BERTH_SCHEMA_BLESS=1"
    );
}

#[test]
fn bypass_on_the_host_is_refused_and_machine_labels_round_trip() {
    let text = format!(
        "{PIPELINE_FIXER}machine:\n  labels: [\"os:linux\", gpu]\nisolation: container\nunattended: bypass\n"
    );
    let definition = parse_definition(&text, Some("pipeline-fixer")).expect("valid");
    assert_eq!(
        definition.machine,
        Some(MachineNeeds {
            labels: vec!["os:linux".to_owned(), "gpu".to_owned()],
        })
    );
    assert_eq!(definition.isolation, Some(Isolation::Container));
    assert_eq!(definition.unattended, Some(Unattended::Bypass));
    let again =
        parse_definition(&to_yaml(&definition), Some("pipeline-fixer")).expect("rendered YAML");
    assert_eq!(again, definition);

    for isolation in ["isolation: host\n", ""] {
        let text = format!("{PIPELINE_FIXER}{isolation}unattended: bypass\n");
        let errors =
            parse_definition(&text, Some("pipeline-fixer")).expect_err("bypass on the host");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].path, "unattended", "{}", errors[0]);
    }

    let plain = parse_definition(PIPELINE_FIXER, Some("pipeline-fixer")).expect("valid");
    assert!(!to_yaml(&plain).contains("isolation"));
}

#[test]
fn a_sandbox_definition_parses_and_may_run_without_prompts() {
    let text = format!("{PIPELINE_FIXER}isolation: sandbox\nunattended: bypass\n");
    let definition = parse_definition(&text, Some("pipeline-fixer")).expect("valid");
    assert_eq!(definition.isolation, Some(Isolation::Sandbox));
    assert_eq!(definition.unattended, Some(Unattended::Bypass));
}

#[test]
fn network_policy_required_repos_secrets_and_role_kind_parse_and_validate() {
    let text = format!(
        "{PIPELINE_FIXER}\
role_kind: scorer
network_policy: {{}}
required_repos:
  - owner: acme
    name: core
    forge: github.com
  - owner: acme
    name: docs
    deferred: true
secrets:
  - CI_TOKEN
  - NPM_TOKEN
"
    );
    let definition = parse_definition(&text, Some("pipeline-fixer")).expect("valid");
    assert_eq!(definition.role_kind, Some(RoleKind::Scorer));
    assert_eq!(definition.network_policy, Some(NetworkPolicy::default()));
    assert_eq!(definition.required_repos.len(), 2);
    assert!(!definition.required_repos[0].deferred);
    assert!(definition.required_repos[1].deferred);
    assert_eq!(definition.secrets, vec!["CI_TOKEN", "NPM_TOKEN"]);

    let again =
        parse_definition(&to_yaml(&definition), Some("pipeline-fixer")).expect("rendered YAML");
    assert_eq!(again, definition);

    let invalid = format!(
        "{PIPELINE_FIXER}\
network_policy:
  allowed_hosts: [\"api.example.com\", \"bad host\", \"https://evil.test\"]
  denied_hosts: [\"\"]
required_repos:
  - owner: \"\"
    name: \"bad name\"
    forge: \" \"
secrets:
  - \"GOOD_KEY\"
  - \"SECRET=value\"
  - \"has space\"
"
    );
    let errors = parse_definition(&invalid, Some("pipeline-fixer")).expect_err("invalid fields");
    let paths: Vec<&str> = errors.iter().map(|e| e.path.as_str()).collect();
    assert!(
        paths.contains(&"network_policy.allowed_hosts[1]"),
        "{errors:?}"
    );
    assert!(
        paths.contains(&"network_policy.allowed_hosts[2]"),
        "{errors:?}"
    );
    assert!(
        paths.contains(&"network_policy.denied_hosts[0]"),
        "{errors:?}"
    );
    assert!(paths.contains(&"required_repos[0].owner"), "{errors:?}");
    assert!(paths.contains(&"required_repos[0].name"), "{errors:?}");
    assert!(paths.contains(&"required_repos[0].forge"), "{errors:?}");
    assert!(paths.contains(&"secrets[1]"), "{errors:?}");
    assert!(paths.contains(&"secrets[2]"), "{errors:?}");
}

#[test]
fn override_three_state_deserializes_omitted_null_and_value_in_yaml_and_json() {
    let yaml_omitted: RuleOverride = serde_saphyr::from_str("{}").unwrap();
    assert_eq!(yaml_omitted.model, Override::Inherit);
    assert_eq!(yaml_omitted.effort, Override::Inherit);
    assert_eq!(yaml_omitted.network_policy, Override::Inherit);
    assert_eq!(yaml_omitted.secrets, Override::Inherit);

    let yaml_mixed: RuleOverride =
        serde_saphyr::from_str("model: null\neffort: low\nnetwork_policy: null\nsecrets: []\n")
            .unwrap();
    assert_eq!(yaml_mixed.model, Override::Clear);
    assert_eq!(yaml_mixed.effort, Override::Set("low".to_owned()));
    assert_eq!(yaml_mixed.network_policy, Override::Clear);
    assert_eq!(yaml_mixed.secrets, Override::Set(vec![]));

    let json_mixed: RuleOverride = serde_json::from_str(
        r#"{"model":null,"effort":"medium","network_policy":{},"secrets":["A"]}"#,
    )
    .unwrap();
    assert_eq!(json_mixed.model, Override::Clear);
    assert_eq!(json_mixed.effort, Override::Set("medium".to_owned()));
    assert_eq!(
        json_mixed.network_policy,
        Override::Set(NetworkPolicy::default())
    );
    assert_eq!(json_mixed.secrets, Override::Set(vec!["A".to_owned()]));
}

#[test]
fn cascade_isolates_worker_defaults_from_scorer_defaults() {
    let defaults = Defaults {
        worker_defaults: RoleDefaults {
            model: Some("opus".to_owned()),
            effort: Some("high".to_owned()),
            isolation: Some(Isolation::Container),
            network_policy: Some(NetworkPolicy {
                allowed_hosts: vec!["api.github.com".to_owned()],
                denied_hosts: vec![],
            }),
            secrets: vec!["WORKER_KEY".to_owned()],
            required_repos: vec![RepositoryRef {
                owner: "acme".to_owned(),
                name: "shared".to_owned(),
                forge: None,
                deferred: true,
            }],
        },
        scorer_defaults: RoleDefaults {
            model: Some("sonnet".to_owned()),
            effort: None,
            isolation: Some(Isolation::Sandbox),
            network_policy: Some(NetworkPolicy::default()),
            secrets: vec!["SCORER_KEY".to_owned()],
            required_repos: vec![],
        },
    };

    let minimal_worker = parse_definition(
        "v: 1\nname: builder\nscope: personal\nharness: claude\n",
        Some("builder"),
    )
    .unwrap();
    let worker_resolved = resolve(&defaults, &minimal_worker, &RuleOverride::default());
    assert_eq!(worker_resolved.role_kind, RoleKind::Worker);
    assert_eq!(worker_resolved.model.as_deref(), Some("opus"));
    assert_eq!(worker_resolved.effort.as_deref(), Some("high"));
    assert_eq!(worker_resolved.isolation, Some(Isolation::Container));
    assert_eq!(worker_resolved.secrets, vec!["WORKER_KEY"]);
    assert_eq!(worker_resolved.required_repos.len(), 1);

    let minimal_scorer = parse_definition(
        "v: 1\nname: grader\nscope: personal\nharness: claude\nrole_kind: scorer\n",
        Some("grader"),
    )
    .unwrap();
    let scorer_resolved = resolve(&defaults, &minimal_scorer, &RuleOverride::default());
    assert_eq!(scorer_resolved.role_kind, RoleKind::Scorer);
    assert_eq!(scorer_resolved.model.as_deref(), Some("sonnet"));
    assert_eq!(scorer_resolved.effort, None);
    assert_eq!(scorer_resolved.isolation, Some(Isolation::Sandbox));
    assert_eq!(
        scorer_resolved.network_policy,
        Some(NetworkPolicy::default())
    );
    assert_eq!(scorer_resolved.secrets, vec!["SCORER_KEY"]);
    assert!(scorer_resolved.required_repos.is_empty());

    let empty_scorer_defaults = Defaults {
        worker_defaults: defaults.worker_defaults.clone(),
        scorer_defaults: RoleDefaults::default(),
    };
    let isolated = resolve(
        &empty_scorer_defaults,
        &minimal_scorer,
        &RuleOverride::default(),
    );
    assert_eq!(isolated.model, None);
    assert_eq!(isolated.effort, None);
    assert_eq!(isolated.isolation, None);
    assert_eq!(isolated.network_policy, None);
    assert!(isolated.secrets.is_empty());
    assert!(isolated.required_repos.is_empty());
}

#[test]
fn cascade_handles_clear_replace_and_additive_dedup_repos() {
    let defaults = Defaults {
        worker_defaults: RoleDefaults {
            model: Some("opus".to_owned()),
            effort: Some("high".to_owned()),
            isolation: Some(Isolation::Container),
            network_policy: Some(NetworkPolicy {
                allowed_hosts: vec!["registry.npmjs.org".to_owned()],
                denied_hosts: vec![],
            }),
            secrets: vec!["BASE_SECRET".to_owned()],
            required_repos: vec![RepositoryRef {
                owner: "acme".to_owned(),
                name: "base-lib".to_owned(),
                forge: Some("github.com".to_owned()),
                deferred: true,
            }],
        },
        scorer_defaults: RoleDefaults::default(),
    };

    let definition = parse_definition(
        "v: 1\nname: impl\nscope: personal\nharness: claude\nsecrets:\n  - DEF_SECRET\nrequired_repos:\n  - owner: acme\n    name: app\n    forge: github.com\n",
        Some("impl"),
    )
    .unwrap();

    let clearing_rule: RuleOverride = serde_saphyr::from_str(
        "model: null\neffort: null\nnetwork_policy: null\nsecrets: []\nrequired_repos:\n  - owner: acme\n    name: base-lib\n    forge: github.com\n    deferred: false\n  - owner: acme\n    name: extra\n    deferred: true\n",
    )
    .unwrap();
    let cleared = resolve(&defaults, &definition, &clearing_rule);
    assert_eq!(cleared.model, None);
    assert_eq!(cleared.effort, None);
    assert_eq!(cleared.isolation, Some(Isolation::Container));
    assert_eq!(cleared.network_policy, None);
    assert!(cleared.secrets.is_empty());
    assert_eq!(
        cleared.required_repos,
        vec![
            RepositoryRef {
                owner: "acme".to_owned(),
                name: "base-lib".to_owned(),
                forge: Some("github.com".to_owned()),
                deferred: false,
            },
            RepositoryRef {
                owner: "acme".to_owned(),
                name: "app".to_owned(),
                forge: Some("github.com".to_owned()),
                deferred: false,
            },
            RepositoryRef {
                owner: "acme".to_owned(),
                name: "extra".to_owned(),
                forge: None,
                deferred: true,
            },
        ]
    );

    let replacing_rule: RuleOverride =
        serde_saphyr::from_str("model: haiku\nsecrets:\n  - RULE_ONLY\n").unwrap();
    let replaced = resolve(&defaults, &definition, &replacing_rule);
    assert_eq!(replaced.model.as_deref(), Some("haiku"));
    assert_eq!(replaced.effort.as_deref(), Some("high"));
    assert_eq!(replaced.secrets, vec!["RULE_ONLY"]);

    let inherit_rule = RuleOverride::default();
    let inherited = resolve(&defaults, &definition, &inherit_rule);
    assert_eq!(inherited.secrets, vec!["DEF_SECRET"]);
}
