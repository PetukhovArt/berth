use super::{read, Origin, Runner, SessionMode};
use crate::rules::Step;

const SHIPPED: &str = include_str!("../../tests/fixtures/jig-factory.blueprint.json");

#[test]
fn installed_blueprints_keep_tracker_and_forge_events_in_their_project() {
    use crate::rules::filter::{source_matches, RuleEvent};
    use serde_json::json;
    let source = read(SHIPPED, None).unwrap();
    let compile = |project: &str, repo: &str| {
        let mut runner = Runner::new(project);
        runner.session = Some(SessionMode::Single);
        runner.binding = Some(super::Binding {
            tracker: repo.into(),
            forge: repo.into(),
            workspace: project.into(),
        });
        source.compile(&runner).unwrap()
    };
    let first = compile("client", "org/client");
    let second = compile("service", "org/service");
    for (kind, payload) in [
        (
            "tracker.issue_taken",
            json!({"workspace":"client","issue":{"key":"org/client#8"}}),
        ),
        (
            "forge.returned",
            json!({"work_item":"org/client#8","merge_request":{"project":"org/client"}}),
        ),
    ] {
        let event =
            RuleEvent::from_json(json!({"id":"sample","kind":kind,"at_ms":1,"payload":payload}))
                .unwrap();
        let rule = first.iter().find(|r| r.trigger.on == kind).unwrap();
        assert!(source_matches(&rule.trigger, &event).is_ok());
        assert!(second.iter().all(
            |other| other.name != rule.name && source_matches(&other.trigger, &event).is_err()
        ));
        let mut wrong = event;
        wrong.payload["workspace"] = json!("service");
        wrong.payload["merge_request"]["project"] = json!("org/service");
        assert!(source_matches(&rule.trigger, &wrong).is_err());
    }
}

fn runner() -> Runner {
    Runner {
        session: Some(SessionMode::PerStage),
        ..Runner::new("berth")
    }
}

#[test]
fn installed_coordinator_inherits_defaults_and_keeps_delivery_local() {
    let installation: super::Installation = serde_json::from_value(serde_json::json!({
        "coordinator":{"harness":"codex","effort":"high"},
        "projects":[
            {"project":"api","workspace":"one","tracker":"github:org/api"},
            {"project":"ui","workspace":"two","tracker":"gitlab:git.example.org/org/ui",
             "team_review":true,"to":"develop","coordinator":{"harness":"claude","model":"opus"}}
        ]
    }))
    .unwrap();
    let source = read(SHIPPED, None).unwrap();
    for (project, harness, base) in [
        (&installation.projects[0], "codex", None),
        (&installation.projects[1], "claude", Some("develop")),
    ] {
        let runner = project.runner(installation.coordinator.as_ref()).unwrap();
        let rules = source.compile(&runner).unwrap();
        let rule = rules
            .iter()
            .find(|r| r.trigger.on == "tracker.issue_taken")
            .unwrap();
        let run = &serde_json::json!(rule)["reaction"]["steps"][1]["run_agent"];
        assert_eq!(run["project"], project.project);
        assert_eq!(run["harness"], harness);
        assert_eq!(run["base"].as_str(), base);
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

    let mut source = read(SHIPPED, None).unwrap();
    let verify = source
        .blueprint
        .stages
        .iter_mut()
        .find(|s| s.id == "verify")
        .unwrap();
    verify.exits[1].extensions.insert(
        "x-berth".into(),
        serde_json::json!({"on_exhausted":"closed"}),
    );
    let rules = source.compile(&runner()).unwrap();
    let verify = rules
        .iter()
        .find(|r| r.name == "jig factory: verify")
        .unwrap();
    let steps = serde_json::to_value(&verify.reaction.steps).unwrap();
    assert_eq!(
        steps[1]["if"]["else"][0]["if"]["then"][0]["if"]["else"][0]["transition"]["to"],
        "closed"
    );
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
    let Some(Step::RunAgent(run)) = taken.reaction.steps.get(1) else {
        unreachable!()
    };
    assert!(run.role.is_none(), "{text}");
    let installed: super::Blueprint =
        serde_json::from_str(run.prompt.0.lines().last().unwrap()).unwrap();
    assert_eq!(installed, source.blueprint);
    let follow = run.follow_roles.as_ref().expect("follow_roles");
    assert_eq!(follow.started("jig:planner", "triage"), Some("spec"));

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

#[test]
fn single_coordinator_can_use_a_profile_specific_flow_without_changing_rule_names() {
    let full = read(SHIPPED, None).unwrap();
    let runner = Runner::new("berth");
    let mut profile = read(SHIPPED, None).unwrap();
    profile.blueprint.extensions.insert("x-coordinator".into(), serde_json::json!({"flow":"flows/factory-lite.md","blueprint":"blueprints/factory-lite.json"}));
    let original = full.compile(&runner).unwrap();
    let updated = profile.compile(&runner).unwrap();
    assert_eq!(
        original.iter().map(|r| &r.name).collect::<Vec<_>>(),
        updated.iter().map(|r| &r.name).collect::<Vec<_>>()
    );
    let encoded = serde_json::to_string(&updated).unwrap();
    assert!(encoded.contains("flows/factory-lite.md"));
    assert!(encoded.contains("blueprints/factory-lite.json"));
    profile.blueprint.extensions.insert("x-coordinator".into(), serde_json::json!({"flow":"flows/../outside.md","blueprint":"blueprints/factory-lite.json"}));
    assert!(profile.compile(&runner).is_err());
}

#[test]
fn x_extensions_are_accepted_everywhere_and_merged_via_overlay() {
    let mut base: serde_json::Value = serde_json::from_str(SHIPPED).unwrap();
    base["x-vendor"] = serde_json::json!({ "owner": "team-a" });
    base["x-keep"] = serde_json::json!(true);
    base["states"][0]["x-state-meta"] = serde_json::json!("alpha");
    base["stages"][0]["x-keep-stage"] = serde_json::json!(1);
    base["stages"][0]["x-override-stage"] = serde_json::json!("old");
    base["stages"][0]["exits"][0]["x-exit-meta"] = serde_json::json!(true);
    base["stages"][0]["exits"][0]["when"]["x-when-meta"] = serde_json::json!(42);
    base["gates"][0]["x-keep-gate"] = serde_json::json!("base");
    base["gates"][0]["x-override-gate"] = serde_json::json!("old");
    base["events"][0]["x-event-meta"] = serde_json::json!("ev");

    let base_text = serde_json::to_string_pretty(&base).unwrap();
    let source = read(&base_text, None).unwrap();
    assert_eq!(source.check(None), vec![]);
    assert_eq!(
        source.blueprint.extensions.get("x-vendor"),
        Some(&serde_json::json!({ "owner": "team-a" }))
    );

    let overlay = serde_json::json!({
        "x-vendor": { "owner": "team-b" },
        "x-added": "yes",
        "stages": [{
            "id": "triage",
            "state": "triage",
            "role": "jig:triage",
            "report": "schema/reports/triage.schema.json",
            "inputs": ["ticket", "answers"],
            "exits": [{ "to": "spec" }],
            "x-override-stage": "new",
            "x-new-stage": 2
        }],
        "gates": [{
            "state": "split-review",
            "shows": ["split"],
            "approve": "split-done",
            "reject": "split",
            "x-override-gate": "new"
        }]
    })
    .to_string();

    let merged = read(&base_text, Some(&overlay)).unwrap();
    assert_eq!(merged.check(None), vec![]);
    assert_eq!(
        merged.blueprint.extensions.get("x-vendor"),
        Some(&serde_json::json!({ "owner": "team-b" }))
    );
    assert_eq!(
        merged.blueprint.extensions.get("x-keep"),
        Some(&serde_json::json!(true))
    );
    assert_eq!(
        merged.blueprint.extensions.get("x-added"),
        Some(&serde_json::json!("yes"))
    );

    let triage = merged
        .blueprint
        .stages
        .iter()
        .find(|s| s.id == "triage")
        .unwrap();
    assert_eq!(
        triage.extensions.get("x-keep-stage"),
        Some(&serde_json::json!(1))
    );
    assert_eq!(
        triage.extensions.get("x-override-stage"),
        Some(&serde_json::json!("new"))
    );
    assert_eq!(
        triage.extensions.get("x-new-stage"),
        Some(&serde_json::json!(2))
    );

    let split_gate = merged
        .blueprint
        .gates
        .iter()
        .find(|g| g.state == "split-review")
        .unwrap();
    assert_eq!(
        split_gate.extensions.get("x-keep-gate"),
        Some(&serde_json::json!("base"))
    );
    assert_eq!(
        split_gate.extensions.get("x-override-gate"),
        Some(&serde_json::json!("new"))
    );
}

#[test]
fn non_x_unknown_fields_are_rejected_with_diagnostics() {
    let mut base: serde_json::Value = serde_json::from_str(SHIPPED).unwrap();
    base["rogue"] = serde_json::json!(1);
    base["stages"][0]["bogus"] = serde_json::json!(true);
    base["gates"][0]["oops"] = serde_json::json!("bad");
    let text = serde_json::to_string_pretty(&base).unwrap();

    let problems = read(&text, None).unwrap().check(None);
    assert_eq!(problems.len(), 3, "{problems:?}");
    let paths: Vec<&str> = problems
        .iter()
        .map(|p| p.diagnostic.path.as_str())
        .collect();
    assert!(paths.contains(&"rogue"), "{problems:?}");
    assert!(paths.contains(&"stages[0].bogus"), "{problems:?}");
    assert!(paths.contains(&"gates[0].oops"), "{problems:?}");
    for p in &problems {
        assert!(p.diagnostic.message.contains("x-"), "{p:?}");
        assert!(p.diagnostic.line > 0, "{p:?}");
    }

    let overlay = "rogue_root: 123\n";
    let overlay_problems = read(SHIPPED, Some(overlay)).unwrap().check(None);
    assert_eq!(overlay_problems.len(), 1, "{overlay_problems:?}");
    assert_eq!(overlay_problems[0].origin, Origin::Override);
    assert_eq!(overlay_problems[0].diagnostic.path, "rogue_root");
    assert_eq!(overlay_problems[0].diagnostic.line, 1);
}

#[test]
fn gate_when_validates_and_compiles_regardless_of_skip_gates() {
    let mut missing_stage: serde_json::Value = serde_json::from_str(SHIPPED).unwrap();
    missing_stage["gates"][0]["when"] = serde_json::json!({
        "field": "risk.level",
        "in": ["high"]
    });
    let problems = read(&serde_json::to_string_pretty(&missing_stage).unwrap(), None)
        .unwrap()
        .check(None);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].diagnostic.path, "gates[0].when.stage");

    let mut unknown_stage: serde_json::Value = serde_json::from_str(SHIPPED).unwrap();
    unknown_stage["gates"][0]["when"] = serde_json::json!({
        "stage": "ghost",
        "field": "risk.level",
        "in": ["high"]
    });
    let problems = read(&serde_json::to_string_pretty(&unknown_stage).unwrap(), None)
        .unwrap()
        .check(None);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].diagnostic.path, "gates[0].when.stage");
    assert!(problems[0].diagnostic.message.contains("ghost"));

    let mut both: serde_json::Value = serde_json::from_str(SHIPPED).unwrap();
    both["gates"][3]["when"] = serde_json::json!({
        "stage": "implement",
        "field": "risk.level",
        "in": ["high"]
    });
    let problems = read(&serde_json::to_string_pretty(&both).unwrap(), None)
        .unwrap()
        .check(None);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].diagnostic.path, "gates[3].when");
    assert!(problems[0].diagnostic.message.contains("skip"));

    let mut valid: serde_json::Value = serde_json::from_str(SHIPPED).unwrap();
    valid["gates"][3].as_object_mut().unwrap().remove("skip");
    valid["gates"][3]["when"] = serde_json::json!({
        "stage": "implement",
        "field": "risk.level",
        "in": ["medium", "high"]
    });
    let source = read(&serde_json::to_string_pretty(&valid).unwrap(), None).unwrap();
    assert_eq!(source.check(None), vec![]);

    let strict_runner = Runner {
        skip_gates: false,
        ..runner()
    };
    let rules = source.compile(&strict_runner).unwrap();
    let merge_gate = rules
        .iter()
        .find(|r| r.name == "jig factory: gate merge")
        .expect("merge gate rule");
    let step = serde_json::to_value(&merge_gate.reaction.steps[0]).unwrap();
    assert_eq!(
        step["if"]["cond"],
        serde_json::json!({ "in": ["payload.reports.implement.report.risk.level", ["medium", "high"]] })
    );
    assert!(step["if"]["then"][0]["card"].is_object(), "{step}");
    assert_eq!(
        step["if"]["else"][0]["transition"],
        serde_json::json!({ "from": "merge", "to": "done" })
    );
    valid["gates"][2]["shows"] = serde_json::json!(["plan"]);
    valid["gates"][2]["when"] = valid["gates"][3]["when"].clone();
    let team = Runner {
        team_review: true,
        ..runner()
    };
    let rules = read(&valid.to_string(), None)
        .unwrap()
        .compile(&team)
        .unwrap();
    let first = |name| {
        let rule = rules.iter().find(|r| r.name == name).unwrap();
        serde_json::to_value(&rule.reaction.steps[0]).unwrap()
    };
    assert_eq!(
        first("jig factory: gate review")["deliver"]["from"],
        "payload.reports.implement"
    );
    assert!(first("jig factory: gate merge")["if"].is_null());
}

#[test]
fn stage_x_berth_hints_override_isolation_and_extend_semaphores() {
    let mut bp: serde_json::Value = serde_json::from_str(SHIPPED).unwrap();
    let implement = bp["stages"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["id"] == "implement")
        .unwrap();
    implement["x-berth"] = serde_json::json!({
        "isolation": "container",
        "machine": "worker-a",
        "semaphores": ["gpu", "cargo"]
    });
    let plan = bp["stages"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["id"] == "plan")
        .unwrap();
    plan["x-berth"] = serde_json::json!({
        "isolation": "sandbox",
        "agent": {"harness": "codex", "model": "requested", "effort": "high"},
        "fallback": {"harness": "claude"},
        "semaphores": ["planner-slot"]
    });

    let source = read(&serde_json::to_string_pretty(&bp).unwrap(), None).unwrap();
    assert_eq!(source.check(None), vec![]);
    let run_cfg = Runner {
        semaphores: vec!["cargo".into()],
        ..runner()
    };
    let rules = source.compile(&run_cfg).unwrap();

    let impl_rule = rules
        .iter()
        .find(|r| r.name == "jig factory: implement")
        .unwrap();
    let impl_step = serde_json::to_value(&impl_rule.reaction.steps[0]).unwrap();
    assert_eq!(impl_step["run_agent"]["isolation"], "container");
    assert_eq!(
        impl_step["run_agent"]["semaphores"],
        serde_json::json!(["cargo", "gpu"])
    );

    let plan_rule = rules
        .iter()
        .find(|r| r.name == "jig factory: plan")
        .unwrap();
    let plan_step = serde_json::to_value(&plan_rule.reaction.steps[0]).unwrap();
    assert_eq!(plan_step["run_agent"]["isolation"], "sandbox");
    let verify = rules
        .iter()
        .find(|r| r.name == "jig factory: verify")
        .unwrap();
    let verify_step = serde_json::to_value(&verify.reaction.steps[0]).unwrap();
    assert_eq!(verify_step["run_agent"]["on"]["machine"], "worker-a");
    let review = bp["stages"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["id"] == "verify")
        .unwrap();
    review["x-berth"] = serde_json::json!({"machine":"worker-b"});
    assert!(read(&bp.to_string(), None)
        .unwrap()
        .compile(&run_cfg)
        .is_err());
    assert_eq!(plan_step["run_agent"]["harness"], "codex");
    assert_eq!(plan_step["run_agent"]["model"], "requested");
    assert_eq!(plan_step["run_agent"]["effort"], "high");
    assert_eq!(plan_step["run_agent"]["fallback"]["harness"], "claude");
    assert_eq!(
        plan_step["run_agent"]["semaphores"],
        serde_json::json!(["planner-slot"])
    );

    let mut bad: serde_json::Value = serde_json::from_str(SHIPPED).unwrap();
    bad["stages"][0]["x-berth"] = serde_json::json!({
        "isolation": "vm",
        "semaphores": [""]
    });
    let problems = read(&serde_json::to_string_pretty(&bad).unwrap(), None)
        .unwrap()
        .check(None);
    assert_eq!(problems.len(), 2, "{problems:?}");
    let paths: Vec<&str> = problems
        .iter()
        .map(|p| p.diagnostic.path.as_str())
        .collect();
    assert!(
        paths.contains(&"stages[0].x-berth.isolation"),
        "{problems:?}"
    );
    assert!(
        paths.contains(&"stages[0].x-berth.semaphores[0]"),
        "{problems:?}"
    );
}
