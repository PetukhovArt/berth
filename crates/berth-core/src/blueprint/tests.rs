use super::{read, Origin, Runner, SessionMode};
use crate::rules::Step;

const SHIPPED: &str = include_str!("../../tests/fixtures/jig-factory.blueprint.json");

fn runner() -> Runner {
    Runner {
        session: Some(SessionMode::PerStage),
        ..Runner::new("berth")
    }
}

#[test]
fn the_blueprint_the_harness_ships_compiles_without_problems() {
    let source = read(SHIPPED, None).unwrap();
    assert_eq!(source.check(None), vec![]);
    let rules = source.compile(&runner()).unwrap();
    let names: Vec<&str> = rules.iter().map(|r| r.name.as_str()).collect();
    assert!(
        names.contains(&"jig factory: ticket.taken in new"),
        "{names:?}"
    );
    assert!(
        names.contains(&"jig factory: gate plan-review"),
        "{names:?}"
    );
    assert!(
        names.contains(&"jig factory: answer to triage in triage"),
        "{names:?}"
    );
    assert!(
        names.contains(&"jig factory: mr.review_requested"),
        "{names:?}"
    );
}

#[test]
fn with_to_the_factory_merge_request_targets_that_branch() {
    let source = read(SHIPPED, None).unwrap();
    let team = Runner {
        team_review: true,
        to: Some("develop".into()),
        ..runner()
    };
    let rules = source.compile(&team).unwrap();
    let gate = rules
        .iter()
        .find(|r| r.name == "jig factory: gate review")
        .unwrap();
    let text = serde_json::to_string(gate).unwrap();
    assert!(text.contains(r#""to":"develop""#), "{text}");
}

#[test]
fn with_team_review_the_shipped_blueprint_opens_and_hands_back_at_its_review_gate() {
    let source = read(SHIPPED, None).unwrap();
    let team = Runner {
        team_review: true,
        ..runner()
    };
    let rules = source.compile(&team).unwrap();
    let text = |name: &str| {
        let rule = rules.iter().find(|r| r.name == name).unwrap();
        serde_json::to_string(rule).unwrap()
    };
    let gate_review = text("jig factory: gate review");
    assert!(gate_review.contains(r#""via":"open""#));
    assert!(
        gate_review.contains("report.commits.0.subject"),
        "MR title should use the commit subject, not the long summary: {gate_review}"
    );
    assert!(text("jig factory: answer at gate review").contains(r#""via":"hand_back""#));
    assert!(!text("jig factory: gate merge").contains(r#""card""#));
    assert!(text("jig factory: mr.returned in review").contains(r#""reply_threads""#));
    assert!(rules
        .iter()
        .any(|r| r.name == "jig factory: drafts of mr-watching in review"));
}

fn line_of(text: &str, needle: &str) -> u64 {
    text.lines().position(|l| l.contains(needle)).unwrap() as u64 + 1
}

#[test]
fn an_exit_to_an_unknown_state_is_reported_at_its_line() {
    let text = SHIPPED.replace(
        r#"{ "when": { "field": "exit", "in": ["spec"] }, "to": "spec" }"#,
        r#"{ "when": { "field": "exit", "in": ["spec"] }, "to": "specc" }"#,
    );
    let problems = read(&text, None).unwrap().check(None);
    assert_eq!(problems.len(), 1, "{problems:?}");
    let problem = &problems[0].diagnostic;
    assert_eq!(problem.line, line_of(&text, r#""to": "specc""#));
    assert_eq!(problem.path, "stages[0].exits[2].to");
    assert!(
        problem.message.contains("`specc` is no state"),
        "{problem:?}"
    );
}

#[test]
fn a_role_without_its_report_schema_in_the_repository_is_reported() {
    let repository = tempfile::tempdir().unwrap();
    let reports = repository.path().join("schema/reports");
    std::fs::create_dir_all(&reports).unwrap();
    let source = read(SHIPPED, None).unwrap();
    for stage in &source.blueprint.stages {
        if stage.role != "jig:splitter" {
            std::fs::write(repository.path().join(&stage.report), "{}").unwrap();
        }
    }
    let problems = source.check(Some(repository.path()));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].diagnostic.path, "stages[1].role");
    assert_eq!(
        problems[0].diagnostic.line,
        line_of(SHIPPED, r#""role": "jig:splitter""#)
    );
}

#[test]
fn a_blueprint_of_another_version_is_refused() {
    let text = SHIPPED.replace(r#""blueprint": 1"#, r#""blueprint": 2"#);
    let problems = read(&text, None).unwrap().check(None);
    assert!(
        problems[0].diagnostic.message.contains("version 2"),
        "{problems:?}"
    );
}

#[test]
fn a_project_override_of_one_stage_changes_only_that_stage() {
    let base = read(SHIPPED, None).unwrap().compile(&runner()).unwrap();
    let overlay = r#"{
  "stages": [
    {
      "id": "verify", "state": "verify", "role": "jig:verifier",
      "report": "schema/reports/verifier.schema.json",
      "description": "Run the stand checks too.",
      "inputs": ["ticket", "plan", "examine", "implement", "worktree"],
      "exits": [
        { "when": { "field": "status", "in": ["issues", "blocked", "question"] }, "ask": true },
        { "when": { "field": "verdict", "in": ["FAIL"] }, "to": "implement", "rounds": 3 },
        { "when": { "field": "verdict", "in": ["PASS", "PASS+NOTES"] }, "to": "review" }
      ]
    }
  ]
}"#;
    let source = read(SHIPPED, Some(overlay)).unwrap();
    assert_eq!(source.check(None), vec![]);
    let changed = source.compile(&runner()).unwrap();
    assert_eq!(base.len(), changed.len());
    let differing: Vec<&str> = base
        .iter()
        .zip(&changed)
        .filter(|(before, after)| before != after)
        .map(|(before, _)| before.name.as_str())
        .collect();
    assert_eq!(
        differing,
        [
            "jig factory: verify",
            "jig factory: answer to verify in verify"
        ]
    );
}

#[test]
fn a_problem_in_an_override_is_reported_in_the_override() {
    let overlay = "stages:\n  - id: plan\n    state: spec\n    role: jig:planner\n    report: schema/reports/planner.schema.json\n    inputs: [ticket]\n    exits:\n      - to: nowhere\n";
    let problems = read(SHIPPED, Some(overlay)).unwrap().check(None);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].origin, Origin::Override);
    assert_eq!(problems[0].diagnostic.line, 8);
}

#[test]
fn a_failed_verification_goes_back_to_implementation_until_its_rounds_are_spent() {
    let rules = read(SHIPPED, None).unwrap().compile(&runner()).unwrap();
    let verify = rules
        .iter()
        .find(|r| r.name == "jig factory: verify")
        .unwrap();
    let Step::If(asked) = &verify.reaction.steps[1] else {
        panic!("{:?}", verify.reaction.steps)
    };
    let Step::If(failed) = &asked.otherwise[0] else {
        panic!("{asked:?}")
    };
    let rounds = serde_json::to_value(&failed.then[0]).unwrap();
    assert_eq!(
        rounds["if"]["cond"]["any"][1],
        serde_json::json!({ "lt": ["payload.moves.verify.implement", 3.0] })
    );
    assert_eq!(rounds["if"]["then"][0]["transition"]["to"], "implement");
    assert!(rounds["if"]["else"][0]["card"].is_object());
}

#[test]
fn session_mode_is_accepted_and_unknown_values_are_rejected() {
    let single = read(SHIPPED, None).unwrap();
    assert_eq!(single.blueprint.session, Some(SessionMode::Single));

    let per_stage_text = SHIPPED.replace(r#""session": "single""#, r#""session": "per-stage""#);
    let per_stage = read(&per_stage_text, None).unwrap();
    assert_eq!(per_stage.blueprint.session, Some(SessionMode::PerStage));
    assert_eq!(per_stage.check(None), vec![]);

    let omitted_text: String = SHIPPED
        .lines()
        .filter(|line| !line.contains(r#""session":"#))
        .collect::<Vec<_>>()
        .join("\n");
    let omitted = read(&omitted_text, None).unwrap();
    assert_eq!(omitted.blueprint.session, None);
    assert_eq!(omitted.check(None), vec![]);

    let invalid_text = SHIPPED.replace(r#""session": "single""#, r#""session": "unknown""#);
    let err = read(&invalid_text, None).err().unwrap();
    assert_eq!(err.len(), 1, "{err:?}");
    assert_eq!(err[0].origin, Origin::Blueprint);
}

#[test]
fn single_session_blueprint_compiles_to_one_coordinator_session_rule() {
    let source = read(SHIPPED, None).unwrap();
    let rules = source.compile(&Runner::new("berth")).unwrap();
    let names: Vec<&str> = rules.iter().map(|r| r.name.as_str()).collect();
    assert!(
        names.contains(&"jig factory: ticket.taken in new"),
        "{names:?}"
    );
    assert!(
        names.contains(&"jig factory: mr.review_requested"),
        "{names:?}"
    );
    assert!(
        !names.contains(&"jig factory: implement"),
        "single-session mode should not generate per-stage implement rules: {names:?}"
    );
    assert!(
        !names.contains(&"jig factory: gate plan-review"),
        "single-session mode should not generate per-stage gate rules: {names:?}"
    );
    let taken = rules
        .iter()
        .find(|r| r.name == "jig factory: ticket.taken in new")
        .unwrap();
    assert!(
        matches!(taken.reaction.steps.first(), Some(Step::Transition(_))),
        "transition must happen before run_agent so ticket.closed fires while running: {:?}",
        taken.reaction.steps
    );
    assert!(
        matches!(taken.reaction.steps.get(1), Some(Step::RunAgent(_))),
        "{:?}",
        taken.reaction.steps
    );
    let text = serde_json::to_string(taken).unwrap();
    assert!(text.contains("single-session coordinator"), "{text}");
    assert!(text.contains("role subagent"), "{text}");
    assert!(text.contains("flows/factory.md"), "{text}");
    assert!(text.contains("blueprints/factory.json"), "{text}");
    assert!(text.contains("Hidden scenarios isolation"), "{text}");
    assert!(!text.contains(r#""role":"#), "{text}");

    let edited = rules
        .iter()
        .find(|r| r.name == "jig factory: ticket.edited")
        .expect("ticket.edited rule");
    let edited_text = serde_json::to_string(edited).unwrap();
    assert!(edited_text.contains("agent_on_branch"), "{edited_text}");

    let returned = rules
        .iter()
        .find(|r| r.name == "jig factory: mr.returned")
        .expect("mr.returned rule");
    let returned_text = serde_json::to_string(returned).unwrap();
    assert!(returned_text.contains("agent_on_branch"), "{returned_text}");
    assert!(returned_text.contains("jig:fixer"), "{returned_text}");

    assert!(
        names.contains(&"jig factory: mr.merged in triage"),
        "mr.merged must match while the single-session coordinator stays in triage: {names:?}"
    );
}
