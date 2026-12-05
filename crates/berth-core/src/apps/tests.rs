use super::*;

const REVIEW_QUEUE: &str = r#"v: 1
name: review-queue
title: Review queue
scope: personal
bridge: 1
permissions: [sessions.read, channels.read]
"#;

#[test]
fn a_good_manifest_round_trips_through_yaml_to_the_same_version() {
    let manifest = parse_app(REVIEW_QUEUE, Some("review-queue")).expect("valid");
    assert_eq!(manifest.scope, Scope::Personal);
    let again = parse_app(&to_yaml(&manifest), Some("review-queue")).expect("rendered YAML");
    assert_eq!(again, manifest);
    assert_eq!(
        app_version(&again, "<p>queue</p>"),
        app_version(&manifest, "<p>queue</p>")
    );
    assert_ne!(
        app_version(&manifest, "<p>queue</p>"),
        app_version(&manifest, "<p>other</p>")
    );
}

#[test]
fn a_bad_manifest_reports_each_problem_with_its_line() {
    let text = REVIEW_QUEUE
        .replace("bridge: 1", "bridge: 0")
        .replace("channels.read]", "secrets.read]");
    let errors = parse_app(&text, Some("queue")).expect_err("three problems");
    let found: Vec<(u64, &str)> = errors.iter().map(|e| (e.line, e.path.as_str())).collect();
    assert_eq!(
        found,
        vec![(2, "name"), (5, "bridge"), (6, "permissions[1]")]
    );
    assert!(errors[0].message.contains("`queue`"), "{}", errors[0]);
    assert!(errors[1].message.contains("App Bridge 1"), "{}", errors[1]);
    assert!(errors[2].message.contains("secrets.read"), "{}", errors[2]);

    let text = REVIEW_QUEUE.replace("title:", "titel:");
    let errors = parse_app(&text, None).expect_err("unknown field");
    assert_eq!(errors[0].line, 3, "{}", errors[0]);
    assert!(errors[0].message.contains("titel"), "{}", errors[0]);
}

#[test]
fn a_tool_is_refused_when_the_manifest_lacks_its_permission() {
    let manifest = parse_app(REVIEW_QUEUE, None).expect("valid");
    assert_eq!(allowed(&manifest, "channel_read"), Ok(()));
    let error = allowed(&manifest, "channel_post").expect_err("no channels.post");
    assert_eq!(
        error,
        "App `review-queue` may not post to Channels: its manifest does not list `channels.post`"
    );

    let mut reader = manifest.clone();
    reader.permissions = vec!["sessions.read".to_owned()];
    let error = allowed(&reader, "channel_read").expect_err("no channels.read");
    assert!(error.contains("`channels.read`"), "{error}");
    assert!(allowed(&manifest, "secrets_dump").is_err());
}

#[test]
fn every_tool_needs_a_known_permission() {
    for tool in &bridge::TOOLS {
        assert!(
            bridge::permission(tool.permission).is_some(),
            "{} needs `{}`, which is not an App permission",
            tool.name,
            tool.permission
        );
    }
}

fn blessed(file: &str, generated: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs")
        .join(file);
    if std::env::var_os("BERTH_SCHEMA_BLESS").is_some() {
        std::fs::write(&path, generated).expect("write the snapshot");
    }
    let on_disk = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        on_disk == generated,
        "docs/{file} is stale: run the test with BERTH_SCHEMA_BLESS=1"
    );
}

#[test]
fn the_json_schema_in_docs_matches_the_rust_types() {
    blessed("app.schema.json", &json_schema());
}

#[test]
fn the_app_bridge_in_docs_matches_the_tool_catalogue() {
    blessed("app-bridge.json", &bridge::catalogue_json());
}
