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
