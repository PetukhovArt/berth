use super::*;
use std::fs;

fn source(home: &Path, kind: AgentKind) -> AgentTranscript {
    AgentTranscript {
        agent: AgentId("a1".into()),
        kind,
        home: home.to_owned(),
        profile: None,
        session_id: Some("session".into()),
        hinted: None,
        cwd: home.join("project"),
    }
}

fn save(home: &Path, name: &str, data: &str) -> PathBuf {
    let path = home.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, data).unwrap();
    path
}

fn read(tailer: &mut UsageTailer, agent: &AgentTranscript) -> Vec<(String, u64, u64, u64)> {
    tailer.sweep(std::slice::from_ref(agent)).tokens[&agent.agent]
        .by_model
        .iter()
        .map(|m| (m.model.clone(), m.input, m.output, m.cache_read))
        .collect()
}

const FIRST: &str = r#"{"type":"turn_context","payload":{"model":"a","effort":"high"}}
{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2,"reasoning_output_tokens":1,"total_tokens":12},"last_token_usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2,"reasoning_output_tokens":1,"total_tokens":12}}}}
"#;
const SECOND: &str = r#"{"type":"turn_context","payload":{"model":"b"}}
{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":25,"cached_input_tokens":16,"output_tokens":5,"reasoning_output_tokens":2,"total_tokens":30},"last_token_usage":{"input_tokens":15,"cached_input_tokens":12,"output_tokens":3,"reasoning_output_tokens":1,"total_tokens":18}}}}
"#;
const ROLLOUT: &str = "sessions/2026/01/01/rollout-2026-01-01-session.jsonl";

fn seeded_daemon(db: &Path) -> std::sync::Arc<crate::registry::Daemon> {
    use crate::{
        hooks::HookEnv,
        registry::{
            tests::{seed_agent, seed_projects, seed_worktree},
            Daemon,
        },
        store::Store,
    };
    let daemon = Daemon::new(
        std::sync::Arc::new(Store::open(db).unwrap()),
        HookEnv {
            port: 0,
            token: String::new(),
        },
    );
    seed_projects(&daemon, &["p"]);
    seed_worktree(&daemon, "p", "w", "/tmp/p", true);
    seed_agent(&daemon, "a1", "w", Some("session"));
    daemon
}

#[test]
fn codex_endpoints_survive_warm_sweeps_and_sqlite_replay() {
    use crate::{store::Store, usage_store};
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Codex);
    let path = save(d.path(), ROLLOUT, FIRST);
    let mut t = UsageTailer::default();
    assert_eq!(read(&mut t, &a), [("a".into(), 6, 2, 4)]);
    fs::write(path, format!("{FIRST}{FIRST}{SECOND}")).unwrap();
    let expected = [("a".into(), 6, 2, 4), ("b".into(), 3, 3, 12)];
    assert_eq!(read(&mut t, &a), expected);
    assert_eq!(read(&mut t, &a), expected);
    let db = d.path().join("store.db");
    {
        let daemon = seeded_daemon(&db);
        for mut sampler in [t, UsageTailer::default()] {
            usage_store::record(&daemon.store, &sampler.sweep(std::slice::from_ref(&a))).unwrap();
        }
    }
    let store = Store::open(&db).unwrap();
    let usage = usage_store::read(&store, Some(&a.agent)).unwrap();
    assert_eq!(
        usage[0]
            .tokens
            .by_model
            .iter()
            .map(|m| (m.model.clone(), m.input, m.output, m.cache_read))
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn agy_steps_keep_read_cache_separate_and_ignore_content() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Antigravity);
    let step = r#"{"type":"PLANNER_RESPONSE","step_index":2,"status":"DONE","created_at":"2026-01-01T10:00:00Z","model":"test","input_tokens":2,"cache_read_tokens":8,"output_tokens":3,"content":"private"}"#;
    let path = save(
        d.path(),
        "brain/session/.system_generated/logs/transcript_full.jsonl",
        &format!("{step}\n{step}\n"),
    );
    let mut t = UsageTailer::default();
    assert_eq!(read(&mut t, &a), [("test".into(), 2, 3, 8)]);
    fs::write(
        path,
        format!("{step}\n{step}\n").replace("tokens\":2", "tokens\":7"),
    )
    .unwrap();
    assert_eq!(read(&mut t, &a), [("test".into(), 7, 3, 8)]);
}

#[test]
fn agy_damaged_planner_counts_make_only_completed_responses_incomplete() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Antigravity);
    let valid = r#"{"type":"PLANNER_RESPONSE","step_index":1,"status":"DONE","model":"a","input_tokens":2,"cache_read_tokens":8,"output_tokens":3}"#;
    let invalid = r#"{"type":"PLANNER_RESPONSE","step_index":2,"status":"DONE","model":"a","input_tokens":"2","cache_read_tokens":8,"output_tokens":3}"#;
    for (line, damaged) in [
        (invalid.replace("PLANNER_RESPONSE", "USER_INPUT"), false),
        (invalid.replace("DONE", "PENDING"), false),
        (invalid.to_owned(), true),
    ] {
        save(d.path(), AGY_LOG, &format!("{valid}\n{line}\n"));
        let sweep = UsageTailer::default().sweep(std::slice::from_ref(&a));
        assert_eq!(sweep.tokens[&a.agent].by_model[0].input, 2);
        assert_eq!(sweep.incomplete.contains(&a.agent), damaged);
        assert_eq!(sweep.partial.contains(&a.agent), damaged);
    }
}

#[test]
fn grok_counts_turns_once_and_replaces_the_snapshot() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Grok);
    let data = r#"{"sessionId":"session","session":{"inputTokens":25,"cachedReadTokens":16,"outputTokens":5,"reasoningTokens":2,"totalTokens":30},"turns":[{"turnNumber":1,"primaryModelId":"a","inputTokens":10,"cachedReadTokens":4,"outputTokens":2,"reasoningTokens":1,"totalTokens":12},{"turnNumber":2,"primaryModelId":"b","inputTokens":15,"cachedReadTokens":12,"outputTokens":3,"reasoningTokens":1,"totalTokens":18}]}"#;
    let path = save(d.path(), "sessions/project/session/usage.json", data);
    let mut t = UsageTailer::default();
    let expected = [("a".into(), 6, 2, 4), ("b".into(), 3, 3, 12)];
    assert_eq!(read(&mut t, &a), expected);
    assert_eq!(read(&mut t, &a), expected);
    fs::write(&path, data.replace("\"b\"", "\"a\"")).unwrap();
    assert_eq!(read(&mut t, &a), [("a".into(), 9, 5, 16)]);
    fs::write(&path, data.replace("totalTokens\":30", "totalTokens\":33")).unwrap();
    assert!(t.sweep(std::slice::from_ref(&a)).tokens.is_empty());
    fs::write(&path,r#"{"sessionId":"session","session":{"inputTokens":25,"cachedReadTokens":16,"outputTokens":5,"reasoningTokens":2,"totalTokens":30}}"#).unwrap();
    assert_eq!(read(&mut t, &a), [("unknown".into(), 9, 5, 16)]);
    fs::write(
        path,
        data.replace("sessionId\":\"session", "sessionId\":\"other"),
    )
    .unwrap();
    assert!(t.sweep(&[a]).tokens.is_empty());
}

#[test]
fn hints_cannot_cross_profiles_or_unlock_external_acp() {
    let d = tempfile::tempdir().unwrap();
    let mut a = source(d.path(), AgentKind::Claude);
    let other = tempfile::tempdir().unwrap();
    let line =
        r#"{"type":"assistant","message":{"model":"m","id":"id","usage":{"input_tokens":2}}}"#;
    a.hinted = Some(save(
        other.path(),
        "projects/project/session.jsonl",
        &format!("{line}\n"),
    ));
    let mut t = UsageTailer::default();
    assert!(t.sweep(std::slice::from_ref(&a)).tokens.is_empty());
    save(
        d.path(),
        "projects/project/session.jsonl",
        &format!("{line}\n"),
    );
    assert_eq!(read(&mut t, &a), [("m".into(), 2, 0, 0)]);
    a.home = other.path().to_owned();
    save(
        other.path(),
        "projects/project/session.jsonl",
        &format!("{line}\n")
            .replace("\"m\"", "\"sk-secret\"")
            .replace("tokens\":2", "tokens\":3"),
    );
    assert_eq!(read(&mut t, &a), [("unknown".into(), 3, 0, 0)]);
    a.kind = AgentKind::Acp;
    assert!(t.sweep(&[a]).tokens.is_empty());
}

#[test]
fn ambiguous_codex_prefix_is_excluded_and_replay_does_not_inflate_it() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Codex);
    let path = save(d.path(), ROLLOUT, &format!("{SECOND}{FIRST}{SECOND}"));
    let mut t = UsageTailer::default();
    let sweep = t.sweep(std::slice::from_ref(&a));
    assert!(sweep.partial.contains(&a.agent));
    assert_eq!(read(&mut t, &a), [("b".into(), 3, 3, 12)]);
    fs::write(
        &path,
        FIRST.replace("cached_input_tokens\":4", "cached_input_tokens\":40"),
    )
    .unwrap();
    assert!(t.sweep(&[a]).tokens.is_empty());
}

#[test]
fn cannot_escape_source_through_session_id_or_linked_folder() {
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let mut a = source(d.path(), AgentKind::Claude);
    let line =
        r#"{"type":"assistant","message":{"model":"m","id":"id","usage":{"input_tokens":2}}}"#;
    save(
        outside.path(),
        "project/session.jsonl",
        &format!("{line}\n"),
    );
    fs::create_dir(d.path().join("projects")).unwrap();
    berth_core::platform::link_dir(
        &outside.path().join("project"),
        &d.path().join("projects/project"),
    )
    .unwrap();
    let mut t = UsageTailer::default();
    assert!(t.sweep(std::slice::from_ref(&a)).tokens.is_empty());
    a.session_id = Some("../project/session".into());
    a.hinted = Some(outside.path().join("project/session.jsonl"));
    assert!(t.sweep(&[a]).tokens.is_empty());
}

#[test]
fn meter_rejects_mismatched_or_invalid_profiles() {
    for (kind, id) in [
        (AgentKind::Claude, berth_core::claude_profiles::new_id()),
        (AgentKind::Codex, berth_core::codex_profiles::new_id()),
        (
            AgentKind::Grok,
            berth_core::cli_profiles::new_id(AgentKind::Grok),
        ),
        (
            AgentKind::Antigravity,
            berth_core::cli_profiles::new_id(AgentKind::Antigravity),
        ),
    ] {
        let meter = agent::of(kind).meter.unwrap();
        let home = meter.home(kind, Some(&id)).unwrap();
        assert!(home.components().any(|c| c.as_os_str() == id.as_str()));
        assert!(meter.home(kind, Some("external")).is_none());
        assert!(meter.home(kind, Some(&format!("{id}.."))).is_none());
        assert!(meter
            .home(
                kind,
                Some(&berth_core::cli_profiles::new_id(
                    if kind == AgentKind::Grok {
                        AgentKind::Antigravity
                    } else {
                        AgentKind::Grok
                    }
                ))
            )
            .is_none());
    }
}

#[test]
fn default_history_roots_can_be_linked_but_their_session_files_cannot() {
    for (kind,root,relative,data,count) in [
        (AgentKind::Codex,"sessions",ROLLOUT.strip_prefix("sessions/").unwrap(),FIRST,6),
        (AgentKind::Antigravity,"brain","session/.system_generated/logs/transcript_full.jsonl","{\"type\":\"PLANNER_RESPONSE\",\"step_index\":1,\"model\":\"a\",\"input_tokens\":2,\"cache_read_tokens\":8,\"output_tokens\":3}\n",2),
        (AgentKind::Grok,"sessions/slug","session/usage.json",r#"{"sessionId":"session","session":{"inputTokens":25,"cachedReadTokens":16,"outputTokens":5}}"#,9),
    ] {
        let home=tempfile::tempdir().unwrap();
        let other=tempfile::tempdir().unwrap();
        save(other.path(),relative,data);
        let link=home.path().join(root);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        berth_core::platform::link_dir(other.path(),&link).unwrap();
        let a=source(home.path(),kind);
        let mut t=UsageTailer::default();
        assert_eq!(read(&mut t,&a)[0].1,count);
        let (first,rest)=relative.split_once('/').unwrap();
        let foreign=tempfile::tempdir().unwrap();
        save(foreign.path(),rest,data);
        let nested=other.path().join(first);
        fs::rename(&nested,other.path().join("old")).unwrap();
        berth_core::platform::link_dir(foreign.path(),&nested).unwrap();
        assert!(t.sweep(&[a]).tokens.is_empty());
    }
}

const AGY_LOG: &str = "brain/session/.system_generated/logs/transcript_full.jsonl";
const GROK_USAGE: &str = "sessions/project/session/usage.json";

#[test]
fn explicit_zero_counters_are_rows_but_do_not_reserve_an_id() {
    for (kind, path, data) in [
        (
            AgentKind::Claude,
            "projects/project/session.jsonl",
            r#"{"type":"assistant","message":{"id":"m","model":"a","usage":{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#,
        ),
        (
            AgentKind::Codex,
            ROLLOUT,
            r#"{"type":"turn_context","payload":{"model":"a"}}
{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":0,"cached_input_tokens":0,"output_tokens":0}}}}"#,
        ),
        (
            AgentKind::Antigravity,
            AGY_LOG,
            r#"{"type":"PLANNER_RESPONSE","step_index":1,"model":"a","input_tokens":0,"cache_read_tokens":0,"output_tokens":0}"#,
        ),
        (
            AgentKind::Grok,
            GROK_USAGE,
            r#"{"sessionId":"session","session":{"inputTokens":0,"cachedReadTokens":0,"outputTokens":0},"turns":[{"turnNumber":1,"primaryModelId":"a","inputTokens":0,"cachedReadTokens":0,"outputTokens":0}]}"#,
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let a = source(d.path(), kind);
        let file = save(d.path(), path, &format!("{data}\n"));
        let mut t = UsageTailer::default();
        assert_eq!(read(&mut t, &a), [("a".into(), 0, 0, 0)], "{kind:?}");
        let db = d.path().join("store.db");
        let daemon = seeded_daemon(&db);
        let sweep = t.sweep(std::slice::from_ref(&a));
        crate::usage_store::record(&daemon.store, &sweep).unwrap();
        drop(daemon);
        let store = crate::store::Store::open(&db).unwrap();
        let rows = crate::usage_store::read(&store, Some(&a.agent)).unwrap();
        assert_eq!(rows[0].tokens, sweep.tokens[&a.agent]);
        if kind == AgentKind::Claude || kind == AgentKind::Antigravity {
            let paid = data.replacen("input_tokens\":0", "input_tokens\":2", 1);
            fs::write(file, format!("{data}\n{paid}\n{paid}\n")).unwrap();
            assert_eq!(read(&mut t, &a), [("a".into(), 2, 0, 0)]);
        }
    }
}

#[test]
fn missing_cache_marks_partial_and_does_not_invent_uncached_input() {
    for (kind, path, data) in [
        (
            AgentKind::Codex,
            ROLLOUT,
            r#"{"type":"event_msg","timestamp":"t","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":25,"output_tokens":5,"total_tokens":30}}}}"#,
        ),
        (
            AgentKind::Antigravity,
            AGY_LOG,
            r#"{"type":"PLANNER_RESPONSE","created_at":"t","step_index":1,"model":"a","input_tokens":25,"output_tokens":5}"#,
        ),
        (
            AgentKind::Grok,
            GROK_USAGE,
            r#"{"sessionId":"session","session":{"inputTokens":25,"outputTokens":5,"totalTokens":30},"turns":[{"turnNumber":1,"endedAt":"t","primaryModelId":"a","inputTokens":25,"outputTokens":5,"totalTokens":30}]}"#,
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let a = source(d.path(), kind);
        save(d.path(), path, &format!("{data}\n"));
        let mut t = UsageTailer::default();
        let sweep = t.sweep(std::slice::from_ref(&a));
        assert!(sweep.partial.contains(&a.agent), "{kind:?}");
        if kind != AgentKind::Antigravity {
            assert!(sweep.tokens.is_empty());
        } else {
            assert_eq!(read(&mut t, &a), [("unknown".into(), 25, 5, 0)]);
        }
    }
}

#[test]
fn codex_holds_incomplete_endpoints_until_a_proven_delta() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Codex);
    let mut t = UsageTailer::default();
    for endpoint in [
        "",
        r#""total_token_usage":null,"#,
        r#""total_token_usage":{"total_tokens":12},"#,
    ] {
        let row = format!(
            r#"{{"type":"event_msg","payload":{{"type":"token_count","info":{{{endpoint}"last_token_usage":{{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2}}}}}}}}"#
        );
        save(d.path(), ROLLOUT, &format!("{row}\n"));
        let sweep = t.sweep(std::slice::from_ref(&a));
        assert!(sweep.tokens.is_empty());
        assert!(sweep.partial.contains(&a.agent));
    }
}

#[test]
fn codex_recovers_unattributed_growth_once_after_a_gap() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Codex);
    let gap = r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":19}}}}"#;
    let end = SECOND
        .replace("25,", "30,")
        .replace("16,", "18,")
        .replace("5,\"reasoning", "7,\"reasoning")
        .replace("30}", "37}");
    let file = save(d.path(), ROLLOUT, &format!("{FIRST}{gap}\n"));
    let mut t = UsageTailer::default();
    assert_eq!(read(&mut t, &a), [("a".into(), 6, 2, 4)]);
    fs::write(file, format!("{FIRST}{gap}\n{end}{end}")).unwrap();
    let expected = [
        ("a".into(), 6, 2, 4),
        ("unknown".into(), 3, 2, 2),
        ("b".into(), 3, 3, 12),
    ];
    assert_eq!(read(&mut t, &a), expected);
    assert_eq!(read(&mut UsageTailer::default(), &a), expected);
}

const GROK_TURN: &str = r#"{"sessionId":"session","session":{"inputTokens":10,"cachedReadTokens":4,"outputTokens":2,"reasoningTokens":1,"totalTokens":12},"turns":[{"turnNumber":1,"primaryModelId":"a","endedAt":"t","inputTokens":10,"cachedReadTokens":4,"outputTokens":2,"totalTokens":12}]}"#;

#[test]
fn grok_keeps_session_totals_if_turn_detail_is_incomplete() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Grok);
    let file = save(d.path(), GROK_USAGE, GROK_TURN);
    let mut t = UsageTailer::default();
    assert_eq!(read(&mut t, &a), [("a".into(), 6, 2, 4)]);
    assert!(t.sweep(std::slice::from_ref(&a)).partial.contains(&a.agent));
    fs::write(
        file,
        GROK_TURN.replace(
            "\"t\",\"inputTokens\":10,\"cachedReadTokens\":4",
            "\"t\",\"inputTokens\":10",
        ),
    )
    .unwrap();
    assert_eq!(read(&mut t, &a), [("unknown".into(), 6, 2, 4)]);
}

#[test]
fn grok_rejects_more_reasoning_in_a_turn_than_in_the_session() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Grok);
    save(
        d.path(),
        GROK_USAGE,
        &GROK_TURN.replace("\"turnNumber\":1", "\"turnNumber\":1,\"reasoningTokens\":2"),
    );
    assert!(UsageTailer::default().sweep(&[a]).tokens.is_empty());
}

#[test]
fn agy_default_and_named_homes_never_share_history() {
    let Some(dir) = std::env::var_os("BERTH_TEST_AGY_ROOT") else {
        let d = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "usage::native_tests::agy_default_and_named_homes_never_share_history",
            ])
            .env("BERTH_TEST_AGY_ROOT", d.path())
            .env("BERTH_DATA_DIR", d.path().join("data"))
            .env("GEMINI_HOME", d.path().join("default"))
            .status()
            .unwrap();
        assert!(status.success());
        return;
    };
    let kind = AgentKind::Antigravity;
    let home = PathBuf::from(dir).join("default/antigravity-cli");
    assert_eq!(ANTIGRAVITY.home(kind, None), Some(home.clone()));
    let step = r#"{"type":"PLANNER_RESPONSE","step_index":1,"model":"a","input_tokens":25,"cache_read_tokens":4,"output_tokens":5}"#;
    let mut a = source(&home, kind);
    a.hinted = Some(save(&home, AGY_LOG, &format!("{step}\n")));
    let mut t = UsageTailer::default();
    assert_eq!(read(&mut t, &a), [("a".into(), 25, 5, 4)]);
    a.profile = Some(berth_core::cli_profiles::new_id(kind));
    a.home = ANTIGRAVITY.home(kind, a.profile.as_deref()).unwrap();
    assert!(t.sweep(std::slice::from_ref(&a)).tokens.is_empty());
    save(&a.home, AGY_LOG, &format!("{step}\n").replace("25", "15"));
    assert_eq!(read(&mut t, &a), [("a".into(), 15, 5, 4)]);
}

#[test]
fn grok_metadata_replaces_only_the_measured_session_and_keeps_its_lease() {
    use crate::{store::Store, usage_store};
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Grok);
    let db = d.path().join("store.db");
    let daemon = seeded_daemon(&db);
    let path = save(
        d.path(),
        GROK_USAGE,
        &GROK_TURN.replace("\"primaryModelId\":\"a\",", ""),
    );
    let mut t = UsageTailer::default();
    let mut measure =
        || usage_store::record(&daemon.store, &t.sweep(std::slice::from_ref(&a))).unwrap();
    measure();
    let response: serde_json::Value =
        serde_json::from_str(&usage_store::get(&daemon.store, None, &Default::default()).unwrap())
            .unwrap();
    let saved = &response["agents"][0];
    assert_eq!(saved["partial"], true);
    assert_eq!(saved["total_known"], true);
    assert_eq!(saved["by_model"][0]["model"], "unknown");
    daemon
        .store
        .conn()
        .execute_batch(
            "UPDATE agent_usage SET lease='first';
         INSERT INTO agent_usage (agent_id, session, model, input, updated_at)
         VALUES ('a1','other','b',3,1);",
        )
        .unwrap();
    let ready = GROK_TURN.replace("\"endedAt\":\"t\"", "\"reasoningTokens\":1");
    fs::write(&path, &ready).unwrap();
    measure();
    measure();
    fs::write(&path, "{}").unwrap();
    measure();
    drop(daemon);
    let store = Store::open(&db).unwrap();
    let rows = usage_store::read(&store, Some(&a.agent)).unwrap();
    assert_eq!(rows[0].tokens.by_model.len(), 2);
    let input: u64 = rows[0].tokens.by_model.iter().map(|m| m.input).sum();
    assert_eq!(input, 9);
    let lease: String = store
        .conn()
        .query_row(
            "SELECT lease FROM agent_usage WHERE session='session' AND model='a'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(lease, "first");
    let response: serde_json::Value =
        serde_json::from_str(&usage_store::get(&store, None, &Default::default()).unwrap())
            .unwrap();
    assert_eq!(response["agents"][0]["partial"], false);
}

#[test]
fn incomplete_tail_survives_restart_without_a_price_or_lost_history() {
    use crate::{store::Store, usage_store};
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Codex);
    let db = d.path().join("store.db");
    let daemon = seeded_daemon(&db);
    let mut t = UsageTailer::default();
    for data in [
        format!("{FIRST}{SECOND}"),
        format!(
            "{FIRST}{}\n",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":19}}}}"#
        ),
    ] {
        save(d.path(), ROLLOUT, &data);
        usage_store::record(&daemon.store, &t.sweep(std::slice::from_ref(&a))).unwrap();
    }
    drop(daemon);
    let store = Store::open(&db).unwrap();
    let rates =
        serde_json::from_str(r#"{"a":{"input":1,"output":2},"b":{"input":1,"output":2}}"#).unwrap();
    let response: serde_json::Value =
        serde_json::from_str(&usage_store::get(&store, None, &rates).unwrap()).unwrap();
    let saved = &response["agents"][0];
    assert_eq!(saved["by_model"].as_array().unwrap().len(), 2);
    assert!(saved["cost"].is_null());
    assert_eq!(saved["partial"], true);
    assert_eq!(saved["total_known"], false);
}

#[test]
fn codex_without_last_turn_only_counts_growth_from_a_known_baseline() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Codex);
    let baseline = FIRST.replace("last_token_usage", "missing");
    let path = save(d.path(), ROLLOUT, &baseline);
    let mut t = UsageTailer::default();
    assert!(t.sweep(std::slice::from_ref(&a)).tokens.is_empty());
    let growth = SECOND.replace("last_token_usage", "missing");
    fs::write(path, format!("{baseline}{growth}{growth}")).unwrap();
    assert_eq!(read(&mut t, &a), [("unknown".into(), 3, 3, 12)]);
}

#[test]
fn codex_preserves_reasoning_bounds_across_sparse_counters() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Codex);
    let sparse = SECOND
        .replace("\"reasoning_output_tokens\":2,", "")
        .replace("\"reasoning_output_tokens\":1,", "");
    let impossible = SECOND
        .replace("25,", "40,")
        .replace("16,", "28,")
        .replace("5,\"reasoning", "8,\"reasoning")
        .replace("30}", "48}")
        .replace("reasoning_output_tokens\":2", "reasoning_output_tokens\":0")
        .replace("reasoning_output_tokens\":1", "reasoning_output_tokens\":0");
    let prev = FIRST.replace("\"reasoning_output_tokens\":1,", "");
    let last = SECOND
        .replace("reasoning_output_tokens\":2", "reasoning_output_tokens\":5")
        .replace("reasoning_output_tokens\":1", "reasoning_output_tokens\":0");
    for data in [
        format!("{FIRST}{sparse}{impossible}"),
        format!("{prev}{last}"),
    ] {
        save(d.path(), ROLLOUT, &data);
        let mut t = UsageTailer::default();
        let rows = read(&mut t, &a);
        assert!(
            rows.iter()
                .any(|(m, i, o, c)| m == "unknown" && (*i, *o, *c) == (3, 3, 12)),
            "{rows:?}"
        );
    }
}

#[test]
fn grok_rejects_impossible_partial_breakdowns() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Grok);
    for (summary, first, second) in [
        (
            r#""reasoningTokens":5,"cachedReadTokens":4"#,
            r#""outputTokens":2,"reasoningTokens":5"#,
            r#""inputTokens":10,"outputTokens":3,"cachedReadTokens":4"#,
        ),
        (
            r#""cachedReadTokens":4"#,
            r#""outputTokens":5,"reasoningTokens":2"#,
            r#""inputTokens":10,"reasoningTokens":4,"cachedReadTokens":4"#,
        ),
        (
            r#""reasoningTokens":3,"cachedReadTokens":4"#,
            r#""inputTokens":5,"cachedReadTokens":2"#,
            r#""inputTokens":5,"cachedReadTokens":2,"outputTokens":4,"reasoningTokens":0"#,
        ),
        (
            r#""cachedReadTokens":6,"cacheCreationTokens":4"#,
            r#""inputTokens":6,"outputTokens":1,"cacheCreationTokens":4"#,
            r#""inputTokens":4,"cachedReadTokens":0,"outputTokens":4"#,
        ),
    ] {
        let data = format!(
            r#"{{"sessionId":"session","session":{{"inputTokens":10,"outputTokens":5,{summary}}},"turns":[{{"turnNumber":1,{first}}},{{"turnNumber":2,{second}}}]}}"#
        );
        save(d.path(), GROK_USAGE, &data);
        assert!(
            UsageTailer::default()
                .sweep(std::slice::from_ref(&a))
                .tokens
                .is_empty(),
            "{data}"
        );
    }
}

#[test]
fn grok_without_turn_identity_uses_a_verified_summary_once() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Grok);
    save(
        d.path(),
        GROK_USAGE,
        &GROK_TURN.replace("\"turnNumber\":1,", ""),
    );
    let mut t = UsageTailer::default();
    assert_eq!(read(&mut t, &a), [("unknown".into(), 6, 2, 4)]);
    assert!(t.sweep(std::slice::from_ref(&a)).partial.contains(&a.agent));
}

#[test]
fn claude_rewritten_history_replaces_partial_counts_before_adding_the_next_session() {
    use crate::{store::Store, usage_store};
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("store.db");
    let mut a = source(d.path(), AgentKind::Claude);
    let mut t = UsageTailer::default();
    let daemon = seeded_daemon(&db);
    let old =
        r#"{"type":"assistant","message":{"id":"first","model":"a","usage":{"input_tokens":38}}}"#;
    let new =
        r#"{"type":"assistant","message":{"id":"next","model":"a","usage":{"input_tokens":5}}}"#;
    let path = save(
        d.path(),
        "projects/project/session.jsonl",
        &format!("{old}\n"),
    );
    let check = |store: &Store, t: &mut UsageTailer, a: &AgentTranscript, expected: u64| {
        let sweep = t.sweep(std::slice::from_ref(a));
        assert!(sweep.incomplete.contains(&a.agent));
        usage_store::record(store, &sweep).unwrap();
        let rates = serde_json::from_str(r#"{"a":{"input":1,"output":2}}"#).unwrap();
        let response: serde_json::Value =
            serde_json::from_str(&usage_store::get(store, None, &rates).unwrap()).unwrap();
        let saved = &response["agents"][0];
        assert_eq!(saved["by_model"][0]["input"], expected);
        assert_eq!(saved["partial"], true);
        assert_eq!(saved["total_known"], false);
        assert!(saved["cost"].is_null());
    };
    check(&daemon.store, &mut t, &a, 38);
    fs::write(&path, format!("{new}\n")).unwrap();
    check(&daemon.store, &mut t, &a, 5);
    fs::write(&path, format!("{old}\n")).unwrap();
    check(&daemon.store, &mut t, &a, 38);
    drop(daemon);
    let store = Store::open(&db).unwrap();
    let mut t = UsageTailer::default();
    let anonymous = r#"{"type":"assistant","message":{"model":"a","usage":{"input_tokens":5}}}"#;
    fs::write(path, format!("{anonymous}\n")).unwrap();
    check(&store, &mut t, &a, 5);
    a.session_id = Some("resumed".into());
    save(
        d.path(),
        "projects/project/resumed.jsonl",
        &format!("{new}\n"),
    );
    check(&store, &mut t, &a, 10);
}

#[test]
fn claude_damaged_rereads_keep_previous_counts() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Claude);
    let daemon = seeded_daemon(&d.path().join("store.db"));
    let old = r#"{"type":"assistant","message":{"id":"a","model":"a","usage":{"input_tokens":38,"output_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#;
    let new = r#"{"type":"assistant","message":{"id":"a","model":"a","usage":{"input_tokens":5}}}"#;
    let invalid =
        r#"{"type":"assistant","message":{"id":"b","model":"a","usage":{"input_tokens":null}}}"#;
    for data in [
        format!("{old}\n"),
        format!("{new}\n{{"),
        format!("{new}\n{{\n"),
        format!("{new}\n{invalid}\n"),
    ] {
        save(d.path(), "projects/project/session.jsonl", &data);
        let sweep = UsageTailer::default().sweep(std::slice::from_ref(&a));
        crate::usage_store::record(&daemon.store, &sweep).unwrap();
        let saved = crate::usage_store::read(&daemon.store, None).unwrap();
        assert_eq!(saved[0].tokens.by_model[0].input, 38, "{data}");
    }
}

#[test]
fn claude_cache_omission_blocks_pricing_but_missing_time_does_not() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Claude);
    let daemon = seeded_daemon(&d.path().join("store.db"));
    let rates = serde_json::from_str(r#"{"a":{"input":1,"output":2}}"#).unwrap();
    for (fields, exact) in [
        ("", false),
        (
            r#","cache_read_input_tokens":0,"cache_creation_input_tokens":0,"cache_creation":{"ephemeral_5m_input_tokens":0}"#,
            false,
        ),
        (
            r#","cache_read_input_tokens":0,"cache_creation_input_tokens":5,"cache_creation":{"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":0}"#,
            false,
        ),
        (
            r#","cache_read_input_tokens":0,"cache_creation_input_tokens":0"#,
            true,
        ),
    ] {
        let data = format!(
            r#"{{"type":"assistant","message":{{"id":"m","model":"a","usage":{{"input_tokens":100,"output_tokens":5{fields}}}}}}}"#
        );
        save(
            d.path(),
            "projects/project/session.jsonl",
            &format!("{data}\n"),
        );
        crate::usage_store::record(
            &daemon.store,
            &UsageTailer::default().sweep(std::slice::from_ref(&a)),
        )
        .unwrap();
        let response: serde_json::Value =
            serde_json::from_str(&crate::usage_store::get(&daemon.store, None, &rates).unwrap())
                .unwrap();
        let saved = &response["agents"][0];
        assert_eq!(saved["by_model"][0]["input"], 100);
        assert_eq!(saved["by_model"][0]["output"], 5);
        assert_eq!(saved["cost"].is_number(), exact, "{fields}");
        assert_eq!(saved["total_known"], exact);
        assert_eq!(saved["partial"], !exact);
    }
}

#[test]
fn codex_rate_updates_preserve_the_last_measurement_across_sweeps_and_replay() {
    use crate::usage_store;
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Codex);
    let daemon = seeded_daemon(&d.path().join("store.db"));
    let rates = serde_json::from_str(r#"{"a":{"input":1000000,"output":1000000,"cache_read":1000000},"b":{"input":1000000,"output":1000000,"cache_read":1000000}}"#).unwrap();
    let mut t = UsageTailer::default();
    let mut data = String::new();
    for (row, total) in [
        (LIMITS, 0),
        (FIRST, 12),
        (LIMITS, 12),
        (FIRST, 12),
        (SECOND, 30),
    ] {
        data.push_str(row);
        save(d.path(), ROLLOUT, &data);
        for sweep in [
            t.sweep(std::slice::from_ref(&a)),
            UsageTailer::default().sweep(std::slice::from_ref(&a)),
        ] {
            if total == 0 {
                assert!(sweep.tokens.is_empty());
                continue;
            }
            usage_store::record(&daemon.store, &sweep).unwrap();
            let response: serde_json::Value =
                serde_json::from_str(&usage_store::get(&daemon.store, None, &rates).unwrap())
                    .unwrap();
            let saved = &response["agents"][0];
            assert_eq!(saved["partial"], false, "{data}");
            assert_eq!(saved["total_known"], true);
            assert_eq!(saved["cost"].as_f64(), Some(total as f64));
            assert_eq!(
                sweep.tokens[&a.agent]
                    .by_model
                    .iter()
                    .map(|m| m.input + m.cache_read + m.output)
                    .sum::<u64>(),
                total
            );
        }
    }
}

const LIMITS: &str = r#"{"type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{}}}
"#;

#[test]
fn codex_only_a_valid_counter_resolves_a_pending_update() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Codex);
    for malformed in [
        r#""info":null"#,
        r#""info":null,"rate_limits":false"#,
        r#""rate_limits":{}"#,
        r#""info":{"total_token_usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2,"reasoning_output_tokens":0}}"#,
        r#""info":{"total_token_usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2},"last_token_usage":{"input_tokens":15,"cached_input_tokens":0,"output_tokens":1}}"#,
        r#""info":{"total_token_usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2,"reasoning_output_tokens":1},"last_token_usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2,"reasoning_output_tokens":2}}"#,
        r#""info":{},"rate_limits":{}"#,
        r#""info":{"total_token_usage":{"total_tokens":12}}"#,
        r#""info":{"total_token_usage":{"input_tokens":"bad"}}"#,
        r#""info":{"total_token_usage":{"input_tokens":10,"cached_input_tokens":11,"output_tokens":2}}"#,
    ] {
        let row =
            format!(r#"{{"type":"event_msg","payload":{{"type":"token_count",{malformed}}}}}"#);
        let mut t = UsageTailer::default();
        for (next, pending) in [("", true), (LIMITS, true), (FIRST, false)] {
            save(d.path(), ROLLOUT, &format!("{FIRST}{row}\n{next}"));
            let sweep = t.sweep(std::slice::from_ref(&a));
            assert_eq!(
                sweep.incomplete.contains(&a.agent),
                pending,
                "{malformed} {next}"
            );
            assert_eq!(sweep.partial.contains(&a.agent), pending);
            assert_eq!(read(&mut t, &a), [("a".into(), 6, 2, 4)]);
        }
    }
}

#[test]
fn claude_any_nonblank_message_id_identifies_one_charge() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Claude);
    let id = "m".repeat(257);
    let row = format!(
        r#"{{"type":"assistant","message":{{"id":"{id}","model":"a","usage":{{"input_tokens":12,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}}}"#
    );
    save(
        d.path(),
        "projects/project/session.jsonl",
        &format!("{row}\n{row}\n"),
    );
    let mut t = UsageTailer::default();
    assert_eq!(read(&mut t, &a), [("a".into(), 12, 0, 0)]);
    assert!(t.sweep(&[a]).partial.is_empty());
}

#[test]
fn claude_zero_needs_no_message_id_to_prove_the_total() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Claude);
    let row = r#"{"type":"assistant","message":{"model":"a","usage":{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}"#;
    save(
        d.path(),
        "projects/project/session.jsonl",
        &format!("{row}\n"),
    );
    let mut t = UsageTailer::default();
    assert_eq!(read(&mut t, &a), [("a".into(), 0, 0, 0)]);
    assert!(t.sweep(&[a]).partial.is_empty());
}

#[test]
fn codex_cannot_confirm_zero_against_a_positive_last_turn() {
    let d = tempfile::tempdir().unwrap();
    let a = source(d.path(), AgentKind::Codex);
    let row = r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":0,"cached_input_tokens":0,"output_tokens":0},"last_token_usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2}}}}"#;
    save(d.path(), ROLLOUT, &format!("{row}\n"));
    let sweep = UsageTailer::default().sweep(std::slice::from_ref(&a));
    assert!(sweep.tokens.is_empty());
    assert!(sweep.incomplete.contains(&a.agent));
}
