use super::*;
use crate::{
    hooks::HookEnv,
    model_access::Access,
    registry::{
        epoch_ms,
        tests::{seed_agent, seed_projects, seed_worktree},
    },
};
use berth_core::AgentKind;
use serde_json::json;
use std::sync::Arc;

fn with_source(kind: AgentKind, check: impl FnOnce(Source, String)) {
    let daemon = crate::registry::tests::test_daemon();
    seed_projects(&daemon, &["p"]);
    seed_worktree(&daemon, "p", "w", "/tmp/p", true);
    seed_agent(&daemon, "a", "w", Some("session"));
    let store = &daemon.store;
    ownership::embedded(store, "m-111111111111");
    store
        .conn()
        .execute(
            "INSERT INTO hub_workspaces VALUES('default','embedded','w-222222222222')",
            [],
        )
        .unwrap();
    let start = epoch_ms() / 1000 * 1000;
    store
        .conn()
        .execute(
            "UPDATE agents SET kind=?1, created_at=?2 WHERE id='a'",
            rusqlite::params![kind.as_str(), start],
        )
        .unwrap();
    let agent = AgentId("a".into());
    Access::Personal.record_for(store, &agent).unwrap();
    let stamp = store
        .conn()
        .query_row(
            "SELECT strftime('%Y-%m-%dT%H:%M:%SZ',?1 / 1000,'unixepoch')",
            [start],
            |r| r.get(0),
        )
        .unwrap();
    check(
        Source {
            store,
            latest: ownership::latest(store, &agent).unwrap().unwrap(),
            session: "session",
            launches: vec![Launch {
                agent,
                start,
                end: None,
            }],
        },
        stamp,
    );
}

#[test]
fn claude_capture_distinguishes_unknown_model_and_partial_cache() {
    with_source(AgentKind::Claude, |source, stamp| {
        let event = |model: Option<&str>, usage| {
            let mut row = json!({"type":"assistant","timestamp":stamp,"sessionId":"session","message":{"id":"m","usage":usage}});
            if let Some(model) = model {
                row["message"]["model"] = model.into();
            }
            source
                .event(row.to_string().as_bytes(), None, &mut false)
                .unwrap()
                .map(|(_, e)| e)
        };
        let full = json!({"input_tokens":3,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0});
        assert!(!event(Some("model"), full.clone()).unwrap().partial);
        assert!(event(Some("<synthetic>"), full.clone()).is_none());
        assert!(event(Some("model"), json!({"input_tokens":null})).is_none());
        for model in [None, Some(" "), Some("unknown"), Some("sk-secret")] {
            let e = event(model, full.clone()).unwrap();
            assert!(e.partial && e.model.is_none());
            assert_eq!(e.buckets.input, Some(3));
        }
        let sparse = event(Some("model"), json!({"input_tokens":3})).unwrap();
        assert!(sparse.partial);
        assert_eq!(sparse.buckets.cache_read, None);
        for nested in [
            json!({"ephemeral_5m_input_tokens":0}),
            json!({"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":2}),
        ] {
            let mut usage = full.clone();
            usage["cache_creation"] = nested;
            let e = event(Some("model"), usage).unwrap();
            assert!(e.partial);
            assert_eq!(e.buckets.input, Some(3));
        }
    });
}

fn capture_batch(source: &Source, name: &str, lines: &[serde_json::Value]) -> UsageBatch {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
    )
    .unwrap();
    let input = AgentTranscript {
        agent: source.latest.agent.clone(),
        kind: source.latest.agent_kind,
        home: dir.path().into(),
        profile: None,
        session_id: Some("session".into()),
        hinted: Some(path),
        cwd: dir.path().into(),
    };
    let meter = agent::of(input.kind).meter.unwrap();
    (meter.capture)(source, &input, meter).unwrap();
    let payload: String = source
        .store
        .conn()
        .query_row("SELECT payload FROM usage_outbox", [], |r| r.get(0))
        .unwrap();
    serde_json::from_str(&payload).unwrap()
}

#[test]
fn agy_capture_only_requires_counts_on_completed_responses() {
    for (kind, damaged) in [("USER_INPUT", false), ("PLANNER_RESPONSE", true)] {
        with_source(AgentKind::Antigravity, |source, stamp| {
            let rows = [
                json!({"type":"PLANNER_RESPONSE","created_at":stamp,"step_index":1,"model":"model","input_tokens":2,"output_tokens":3,"cache_read_tokens":8}),
                json!({"type":kind,"created_at":stamp,"status":"DONE","step_index":2,"input_tokens":"2","output_tokens":3,"cache_read_tokens":8}),
            ];
            let batch = capture_batch(
                &source,
                "brain/session/.system_generated/logs/transcript_full.jsonl",
                &rows,
            );
            assert_eq!(batch.events.len(), 1);
            assert_eq!(source.resume(None).unwrap().partial, damaged);
        });
    }
}

#[test]
fn codex_capture_rejects_contradictory_baselines() {
    for (pairs, expected, partial) in [
        (vec![(0, 10), (100, 10), (110, 10)], vec![(10, false)], true),
        (vec![(10, 10), (10, 20)], vec![(10, false)], true),
        (
            vec![(10, 10), (20, 30)],
            vec![(10, false), (10, true)],
            true,
        ),
        (vec![(0, 0), (10, 10), (10, 10)], vec![(10, false)], false),
    ] {
        with_source(AgentKind::Codex, |source, stamp| {
            let mut lines = vec![
                json!({"type":"session_meta","timestamp":stamp,"payload":{"id":"session"}}),
                json!({"type":"turn_context","payload":{"model":"model"}}),
            ];
            let count = |n| json!({"input_tokens":n,"output_tokens":0,"cached_input_tokens":0,"reasoning_output_tokens":0});
            for &(total, last) in &pairs {
                lines.push(json!({"type":"event_msg","timestamp":stamp,"payload":{"type":"token_count","info":{"total_token_usage":count(total),"last_token_usage":count(last)}}}));
            }
            let batch = capture_batch(&source, "sessions/rollout-test-session.jsonl", &lines);
            assert_eq!(
                batch
                    .events
                    .iter()
                    .map(|e| (e.buckets.input.unwrap(), e.partial))
                    .collect::<Vec<_>>(),
                expected,
                "{pairs:?}"
            );
            assert_eq!(source.resume(None).unwrap().partial, partial, "{pairs:?}");
        });
    }
}

#[test]
fn native_events_survive_replay_and_refuse_unverified_sources() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    if std::env::var_os("BERTH_NATIVE_USAGE_FIXTURE").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "usage::capture::tests::native_events_survive_replay_and_refuse_unverified_sources",
                "--nocapture",
            ])
            .env("BERTH_NATIVE_USAGE_FIXTURE", root)
            .env("BERTH_DATA_DIR", root.join("data"))
            .env("BERTH_RUNTIME_DIR", root.join("run"))
            .env("CODEX_HOME", root.join("codex"))
            .env("GEMINI_HOME", root.join("gemini"))
            .env("GROK_HOME", root.join("grok"))
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && log.contains("1 passed"),
            "{log} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let fixture = std::path::PathBuf::from(std::env::var_os("BERTH_NATIVE_USAGE_FIXTURE").unwrap());
    let open = || {
        Daemon::new(
            Arc::new(Store::open(&root.join("daemon.db")).unwrap()),
            HookEnv {
                port: 0,
                token: String::new(),
            },
        )
    };
    let daemon = open();
    let store = &daemon.store;
    seed_projects(&daemon, &["p"]);
    seed_worktree(&daemon, "p", "w", "/tmp/p", true);
    ownership::embedded(store, "m-111111111111");
    store
        .conn()
        .execute(
            "INSERT INTO hub_workspaces VALUES('default','embedded','w-222222222222')",
            [],
        )
        .unwrap();
    let now = epoch_ms() / 1000 * 1000;
    let stamp = |n, offset| -> String {
        store
            .conn()
            .query_row(
                "SELECT strftime('%Y-%m-%dT%H:%M:%S',?1 / 1000 + ?2, 'unixepoch')",
                rusqlite::params![n, offset],
                |r| r.get(0),
            )
            .unwrap()
    };
    let time = stamp(now, 0);
    let earlier = stamp(now - 1000, 0);
    let local = stamp(now, 3600);
    let write = |path: &str, data: String| {
        let path = fixture.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, data).unwrap();
        path
    };
    for (kind, sid) in [
        ("antigravity", "private-agy"),
        ("codex", "private-rollout"),
        ("grok", "private-grok"),
    ] {
        seed_agent(&daemon, kind, "w", Some(sid));
        store
            .conn()
            .execute(
                "UPDATE agents SET kind=?1, created_at=?2 WHERE id=?1",
                rusqlite::params![kind, now - 500],
            )
            .unwrap();
        Access::Personal
            .record_for(store, &AgentId(kind.into()))
            .unwrap();
    }
    let step = |at: &str, i| json!({"type":"PLANNER_RESPONSE","status":"DONE","created_at":format!("{at}Z"),"step_index":i,"model":"private-model","input_tokens":2,"cache_read_tokens":8,"output_tokens":3});
    let agy = write(
        "gemini/antigravity-cli/brain/private-agy/.system_generated/logs/transcript_full.jsonl",
        format!(
            "{}\n{}\n{}\n",
            step(&earlier, 0),
            step(&time, 1),
            step(&time, 1)
        ),
    );
    let turn = |n, at: &str| json!({"turnNumber":n,"endedAt":at,"primaryModelId":"private-model","inputTokens":10,"cachedReadTokens":4,"outputTokens":2,"reasoningTokens":1});
    let grok_data = json!({"sessionId":"private-grok","turns":[turn(1,&format!("{local}.123999999+01:00")),turn(2,&format!("{time}.678999Z")),turn(3,"unknown")]}).to_string();
    let grok = write(
        "grok/sessions/project/private-grok/usage.json",
        grok_data.replace("private-grok", "wrong"),
    );
    let meta = |id: &str| json!({"type":"session_meta","timestamp":format!("{time}.000Z"),"payload":{"id":id,"forked_from_id":"private-parent"}});
    let count = |n| json!({"type":"event_msg","timestamp":format!("{time}.123Z"),"payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":10*n,"cached_input_tokens":4*n,"output_tokens":2*n,"reasoning_output_tokens":n},"last_token_usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2,"reasoning_output_tokens":1}}}});
    let header = format!(
        "{}\n{}\n{}\n",
        meta("private-rollout"),
        meta("private-parent"),
        json!({"type":"turn_context","payload":{"model":"private-model","effort":"high"}})
    );
    let rollout = format!("{header}{}\n{}\n", count(1), count(1));
    let codex = write(
        "codex/sessions/2026/01/01/rollout-2026-01-01-private-rollout.jsonl",
        rollout.replace("private-rollout", "wrong"),
    );
    let read = |store: &Store| {
        let db = store.conn();
        let mut stmt = db
            .prepare("SELECT payload FROM usage_outbox ORDER BY seq")
            .unwrap();
        stmt.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|s| {
                let s = s.unwrap();
                assert!(!s.contains("private-"));
                serde_json::from_str::<UsageBatch>(&s).unwrap()
            })
            .collect::<Vec<_>>()
    };
    capture(&daemon, "").unwrap();
    let first = read(store);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].agent_kind, AgentKind::Antigravity);
    assert_eq!(first[0].events.len(), 1);
    let e = &first[0].events[0];
    assert_eq!(
        (e.at_ms, e.buckets.input, e.buckets.cache_read),
        (now, Some(2), Some(8))
    );
    fs::write(&grok, &grok_data).unwrap();
    fs::write(&codex, &rollout).unwrap();
    capture(&daemon, "").unwrap();
    drop(daemon);
    let daemon = open();
    let store = &daemon.store;
    fs::write(&agy, format!("{}\n", step(&time, 1))).unwrap();
    let next = format!("{rollout}{}\n", count(3));
    fs::write(&codex, &next).unwrap();
    capture(&daemon, "").unwrap();
    fs::write(&codex, &header).unwrap();
    capture(&daemon, "").unwrap();
    fs::write(&codex, &next).unwrap();
    capture(&daemon, "").unwrap();
    let changed =
        json!({"type":"turn_context","payload":{"model":"private-changed","effort":"low"}});
    fs::write(&codex, format!("{header}{changed}\n{}\n", count(4))).unwrap();
    capture(&daemon, "").unwrap();
    let batches = read(store);
    let events = |kind| {
        batches
            .iter()
            .filter(|b| b.agent_kind == kind)
            .flat_map(|b| &b.events)
            .collect::<Vec<_>>()
    };
    assert_eq!(events(AgentKind::Antigravity).len(), 1);
    assert_eq!(
        events(AgentKind::Grok)
            .iter()
            .map(|e| e.at_ms)
            .collect::<Vec<_>>(),
        [now + 123, now + 678]
    );
    let codex = events(AgentKind::Codex);
    assert_eq!(codex.len(), 3);
    assert_eq!(codex[2].buckets.input, Some(6));
    assert_ne!(codex[0].model, codex[2].model);
    assert_ne!(codex[0].effort, codex[2].effort);
    assert_eq!(codex[0].buckets.input, Some(6));
    assert_eq!(codex[1].buckets.input, Some(12));
    assert!(codex[1].partial);
    assert_eq!(codex[1].model, None);
}
