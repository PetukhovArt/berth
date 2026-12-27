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
