use super::*;

pub(super) const FIX_RED_PIPELINE: &str = r#"v: 1
name: fix red pipeline
note: start the fixer and ask me when it stalls
trigger:
  on: forge.pipeline_failed
  source: { forge: { project: org/app } }
  filter: { all: [ { eq: [payload.label, "!7"] }, { not: { in: [payload.failed_jobs, ["lint"]] } } ] }
  min_interval: 10m
reaction:
  steps:
    - send_prompt:
        id: fix
        to: { agent_on_branch: "{{payload.merge_request.project}}" }
        text: "Pipeline {{payload.pipeline}} failed"
    - wait:
        id: green
        until: { on: forge.merged }
        timeout: 1h
    - if:
        cond: { eq: [steps.green.outcome, timeout] }
        then:
          - ask: { text: "Fixer stuck?", options: [retry, stop] }
  on_error: notify_owner
"#;

#[test]
fn the_design_example_parses_and_its_yaml_reads_back_as_the_same_rule() {
    let rule = parse_rule(FIX_RED_PIPELINE).expect("valid rule");
    assert_eq!(rule.reaction.steps.len(), 3);
    assert_eq!(rule.trigger.min_interval, Some(Span { secs: 600 }));
    let again = parse_rule(&to_yaml(&rule)).expect("regenerated YAML is valid");
    assert_eq!(again, rule);
}

#[test]
fn an_unknown_step_kind_is_rejected_with_its_line_and_the_kinds_there_are() {
    let text = FIX_RED_PIPELINE.replace("    - wait:\n", "    - run_shell:\n");
    let errors = parse_rule(&text).expect_err("run_shell is no step");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].line, 15, "{}", errors[0]);
    assert!(errors[0].message.contains("run_shell"), "{}", errors[0]);
    assert!(errors[0].message.contains("send_prompt"), "{}", errors[0]);
}

#[test]
fn a_misspelt_field_is_rejected_with_its_line() {
    let text = FIX_RED_PIPELINE.replace("  min_interval: 10m", "  min_intervall: 10m");
    let errors = parse_rule(&text).expect_err("unknown field");
    assert_eq!(errors[0].line, 8, "{}", errors[0]);
    assert!(errors[0].message.contains("min_intervall"), "{}", errors[0]);
}

#[test]
fn a_bad_span_is_rejected_with_its_line() {
    let text = FIX_RED_PIPELINE.replace("timeout: 1h", "timeout: an hour");
    let errors = parse_rule(&text).expect_err("bad span");
    assert_eq!(errors[0].line, 18, "{}", errors[0]);
    assert!(errors[0].message.contains("an hour"), "{}", errors[0]);
}

#[test]
fn rule_errors_past_the_schema_point_at_the_node_and_say_why() {
    let text = FIX_RED_PIPELINE
        .replace("        timeout: 1h\n", "")
        .replace("steps.green.outcome", "steps.red.outcome")
        .replace("  min_interval: 10m", "  min_interval: 1s");
    let errors = parse_rule(&text).expect_err("three problems");
    let found: Vec<(u64, &str, &str)> = errors
        .iter()
        .map(|e| (e.line, e.path.as_str(), e.message.as_str()))
        .collect();
    assert_eq!(
        found,
        vec![
            (
                8,
                "trigger.min_interval",
                "`min_interval` is 1s, below the floor of 5s"
            ),
            (
                16,
                "reaction.steps[1].wait",
                "a wait `until` an Event needs a `timeout`"
            ),
            (
                19,
                "reaction.steps[2].if.cond.eq",
                "no step before this one has the id `red`"
            ),
        ]
    );
}

#[test]
fn an_unknown_event_kind_names_the_kinds_there_are() {
    let text = FIX_RED_PIPELINE.replace("on: forge.merged", "on: forge.pipeline_passed");
    let errors = parse_rule(&text).expect_err("no such kind");
    assert_eq!(errors[0].line, 17, "{}", errors[0]);
    assert!(errors[0].message.contains("forge.merged"), "{}", errors[0]);
}

#[test]
fn check_names_the_canvas_node_of_a_problem_and_the_version_the_hub_would_store() {
    let rule = parse_rule(FIX_RED_PIPELINE).expect("valid rule");
    let checked = check(&serde_json::to_string(&rule).expect("json"));
    assert_eq!(checked.problems, Vec::new());
    assert_eq!(checked.version, decide::rule_version(&rule));
    assert_eq!(checked.yaml, to_yaml(&rule));

    let text = FIX_RED_PIPELINE.replace(
        "          - ask: { text: \"Fixer stuck?\", options: [retry, stop] }\n",
        "          - ask: { text: \"Fixer stuck?\", options: [retry, stop] }\n        else:\n          - post: { channel: ops, text: \"\" }\n",
    );
    let broken: Rule = serde_saphyr::from_str(&text).expect("the shape is a rule");
    let checked = check(&serde_json::to_string(&broken).expect("json"));
    assert_eq!(
        checked.problems,
        vec![NodeProblem {
            node: "2.else.0".to_owned(),
            field: "text".to_owned(),
            path: "reaction.steps[2].if.else[0].post.text".to_owned(),
            message: "the text is empty".to_owned(),
        }]
    );

    let not_a_rule = check("{\"v\": 1}");
    assert_eq!(not_a_rule.problems.len(), 1);
    assert_eq!(not_a_rule.problems[0].node, "rule");
}

#[test]
fn the_json_schema_in_docs_matches_the_rust_types() {
    let file =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/rules.schema.json");
    let schema = json_schema();
    if std::env::var_os("BERTH_SCHEMA_BLESS").is_some() {
        std::fs::write(&file, &schema).expect("write the schema");
    }
    let on_disk = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        on_disk == schema,
        "docs/rules.schema.json is stale: run the test with BERTH_SCHEMA_BLESS=1"
    );
}
