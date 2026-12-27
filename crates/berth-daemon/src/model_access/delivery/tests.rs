use super::*;
use crate::{embedded_hub, hub_rules::tests::workspace};
use berth_core::model_access::usage::{UsageBuckets, UsageEvent, USAGE_VERSION};
use berth_core::AgentKind;
use berth_hub::client::HubClient;

fn batch() -> UsageBatch {
    UsageBatch {
        version: USAGE_VERSION,
        id: "1".repeat(64),
        member: "m-000000000001".into(),
        workspace: "w-000000000001".into(),
        machine: None,
        lease: None,
        agent_kind: AgentKind::Claude,
        events: vec![UsageEvent {
            origin: "2".repeat(64),
            at_ms: epoch_ms(),
            agent: "3".repeat(64),
            parent: None,
            project: None,
            profile: None,
            provider: None,
            model: None,
            effort: None,
            buckets: UsageBuckets {
                input: Some(50),
                output: Some(7),
                ..Default::default()
            },
            partial: false,
        }],
    }
}

fn progress(store: &Store, batch: &UsageBatch) -> Progress {
    resume(
        store,
        &batch.events[0].agent,
        KEY,
        &batch.member,
        &batch.workspace,
    )
    .unwrap()
}

fn cursor(offset: u64) -> Cursor {
    Cursor {
        offset,
        ..Default::default()
    }
}

fn message_cursor(offset: u64) -> Cursor {
    Cursor {
        first_positive: true,
        ..cursor(offset)
    }
}

fn queued(store: &Store) -> i64 {
    store
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(events),0) FROM usage_outbox",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn fill_member(store: &Store, batch: &mut UsageBatch, read: impl Fn(&UsageBatch) -> Progress) {
    batch.events = vec![batch.events[0].clone(); 250];
    for n in 1..=40 {
        batch.id = format!("{n:064x}");
        for (i, event) in batch.events.iter_mut().enumerate() {
            event.origin = format!("{:064x}", 250 * n + i as u64);
        }
        assert_eq!(
            read(batch)
                .enqueue(store, &cursor(n), Some(batch), false)
                .unwrap(),
            Enqueued::Saved
        );
    }
}

#[test]
fn crash_stale_reader_and_backpressure_never_advance_the_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("daemon.db");
    let store = Store::open(&path).unwrap();
    let mut batch = batch();
    store
        .conn()
        .execute_batch(
            "CREATE TEMP TRIGGER fail_write BEFORE INSERT ON usage_outbox
        BEGIN SELECT RAISE(ABORT,'disk full'); END;",
        )
        .unwrap();
    assert!(progress(&store, &batch)
        .enqueue(&store, &message_cursor(1), Some(&batch), false)
        .is_err());
    drop(store);
    let store = Store::open(&path).unwrap();
    let stale = progress(&store, &batch);
    assert_eq!(stale.cursor, None);
    assert_eq!(queued(&store), 0);
    fill_member(&store, &mut batch, |b| progress(&store, b));
    batch.events[0].origin = "a".repeat(64);
    assert_eq!(
        stale
            .enqueue(&store, &message_cursor(1), Some(&batch), false)
            .unwrap(),
        Enqueued::Stale
    );
    batch.events.truncate(1);
    assert_eq!(
        progress(&store, &batch)
            .enqueue(&store, &message_cursor(41), Some(&batch), false)
            .unwrap(),
        Enqueued::Full
    );
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(queued(&store), 10_000);
    assert_eq!(progress(&store, &batch).cursor, Some(cursor(40)));
    store
        .conn()
        .execute("DELETE FROM usage_outbox", [])
        .unwrap();
    assert_eq!(
        progress(&store, &batch)
            .enqueue(&store, &message_cursor(41), Some(&batch), false)
            .unwrap(),
        Enqueued::Saved
    );
    assert_eq!(queued(&store), 1);
    batch.events[0].agent = "f".repeat(64);
    resume(
        &store,
        &"3".repeat(64),
        KEY,
        &batch.member,
        &batch.workspace,
    )
    .unwrap()
    .enqueue(&store, &message_cursor(42), Some(&batch), false)
    .unwrap();
    assert_eq!(queued(&store), 2);
}

async fn personal_hub(store: &Store, dir: &tempfile::TempDir) -> (berth_hub::Hub, HubClient) {
    let hub = berth_hub::serve_with(
        &dir.path().join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        berth_hub::Options {
            personal_hub: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let owner = embedded_hub::owner(store, &hub).await.unwrap();
    (hub, owner)
}

fn personal(owner: &HubClient) -> RuleHubs {
    RuleHubs {
        embedded: Ok(owner.clone()),
        team: None,
    }
}

#[test]
fn embedded_outbox_keeps_both_lease_fields_and_team_requires_both() {
    let store = Store::open_in_memory().unwrap();
    let mut page = batch();
    let team = resume(
        &store,
        &"a".repeat(64),
        "https://team.invalid",
        &page.member,
        &page.workspace,
    )
    .unwrap();
    assert!(team
        .enqueue(&store, &cursor(1), Some(&page), false)
        .is_err());
    page.machine = Some("mc-1".into());
    page.lease = Some("ml-0000000000000001".into());
    assert_eq!(
        progress(&store, &page)
            .enqueue(&store, &cursor(1), Some(&page), false)
            .unwrap(),
        Enqueued::Saved
    );
    let payload: String = store
        .conn()
        .query_row("SELECT payload FROM usage_outbox", [], |r| r.get(0))
        .unwrap();
    let saved: UsageBatch = serde_json::from_str(&payload).unwrap();
    assert_eq!(saved.machine, page.machine);
    assert_eq!(saved.lease, page.lease);
}

#[test]
fn saturated_message_history_keeps_a_page_for_other_sources_and_retries_the_rest() {
    let store = Store::open_in_memory().unwrap();
    let mut page = batch();
    progress(&store, &page)
        .enqueue(&store, &message_cursor(1), None, false)
        .unwrap();
    store
        .conn()
        .execute(
            "UPDATE usage_cursors SET message_origins = ?1",
            [SHARED_MESSAGES_PER_POOL + USAGE_BATCH_MAX as i64],
        )
        .unwrap();
    page.events[0].agent = "f".repeat(64);
    page.events = (0..USAGE_BATCH_MAX)
        .map(|i| UsageEvent {
            origin: format!("{i:064x}"),
            ..page.events[0].clone()
        })
        .collect();
    let enqueue = |offset, page: &UsageBatch| {
        progress(&store, page)
            .enqueue(&store, &message_cursor(offset), Some(page), false)
            .unwrap()
    };
    assert_eq!(enqueue(1, &page), Enqueued::Saved);
    page.events.truncate(1);
    page.events[0].origin = "a".repeat(64);
    assert_eq!(enqueue(2, &page), Enqueued::Full);
    assert_eq!(progress(&store, &page).cursor, Some(message_cursor(1)));
    store
        .conn()
        .execute(
            "DELETE FROM usage_cursors WHERE source = ?1",
            ["3".repeat(64)],
        )
        .unwrap();
    assert_eq!(enqueue(2, &page), Enqueued::Saved);
    assert_eq!(queued(&store), USAGE_BATCH_MAX as i64 + 1);
}

#[test]
fn a_full_team_member_leaves_room_for_the_next_member_and_personal_usage() {
    let store = Store::open_in_memory().unwrap();
    let mut team = batch();
    team.lease = Some("ml-0000000000000001".into());
    team.machine = Some("mc-1".into());
    let read = |b: &UsageBatch| {
        resume(
            &store,
            &b.events[0].agent,
            "https://team.invalid",
            &b.member,
            &b.workspace,
        )
        .unwrap()
    };
    fill_member(&store, &mut team, read);
    assert_eq!(
        read(&team)
            .enqueue(&store, &cursor(41), Some(&team), false)
            .unwrap(),
        Enqueued::Full
    );
    assert_eq!(read(&team).cursor, Some(cursor(40)));
    let mut mine = batch();
    mine.events[0].agent = "a".repeat(64);
    assert_eq!(
        progress(&store, &mine)
            .enqueue(&store, &cursor(1), Some(&mine), false)
            .unwrap(),
        Enqueued::Saved
    );
    team.member = "m-000000000002".into();
    for e in &mut team.events {
        e.agent = "b".repeat(64);
    }
    assert_eq!(
        read(&team)
            .enqueue(&store, &cursor(1), Some(&team), false)
            .unwrap(),
        Enqueued::Saved
    );
    assert_eq!(
        read(&team)
            .enqueue(&store, &cursor(2), Some(&team), false)
            .unwrap(),
        Enqueued::Full
    );
    assert_eq!(read(&team).cursor, Some(cursor(1)));
    assert_eq!(queued(&store), 10_251);
}

#[test]
fn stale_team_cursors_do_not_block_a_new_member_or_personal_usage() {
    let store = Store::open_in_memory().unwrap();
    let b = batch();
    store
        .conn()
        .execute(
            "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i < 10000)
         INSERT INTO usage_cursors(source,hub,member,workspace,revision,cursor,partial,updated_at)
         SELECT printf('%064x', i),?1,?2,?3,hex(randomblob(16)),?4,0,?5 FROM n",
            params![
                destination("https://team.invalid"),
                b.member,
                b.workspace,
                serde_json::to_string(&cursor(1)).unwrap(),
                epoch_ms()
            ],
        )
        .unwrap();
    let open = |member| {
        resume(
            &store,
            &"a".repeat(64),
            "https://team.invalid",
            member,
            &b.workspace,
        )
        .unwrap()
    };
    assert_eq!(
        open(&b.member)
            .enqueue(&store, &cursor(1), None, false)
            .unwrap(),
        Enqueued::Full
    );
    assert_eq!(
        open("m-000000000002")
            .enqueue(&store, &cursor(1), None, false)
            .unwrap(),
        Enqueued::Saved
    );
    assert_eq!(
        progress(&store, &b)
            .enqueue(&store, &cursor(1), Some(&b), false)
            .unwrap(),
        Enqueued::Saved
    );
    assert_eq!(queued(&store), 1);
}

#[tokio::test]
async fn denied_workspace_retries_back_off_across_sources_and_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("daemon.db");
    let store = Store::open(&path).unwrap();
    let (hub, owner) = personal_hub(&store, &dir).await;
    let mut denied = batch();
    denied.member = owner.me().await.unwrap().id;
    for n in 1..=64 {
        denied.id = format!("{n:064x}");
        denied.events[0].origin = format!("{n:064x}");
        progress(&store, &denied)
            .enqueue(&store, &cursor(n), Some(&denied), false)
            .unwrap();
    }
    let mut other = denied.clone();
    other.member = "m-000000000002".into();
    other.events[0].agent = "b".repeat(64);
    progress(&store, &other)
        .enqueue(&store, &cursor(1), Some(&other), false)
        .unwrap();
    let mut team = denied.clone();
    team.lease = Some("ml-0000000000000001".into());
    team.machine = Some("mc-1".into());
    resume(
        &store,
        &"c".repeat(64),
        "https://team.invalid",
        &team.member,
        &team.workspace,
    )
    .unwrap()
    .enqueue(&store, &cursor(1), Some(&team), false)
    .unwrap();
    let now = epoch_ms();
    deliver(&store, &personal(&owner), now).await.unwrap();
    drop(store);
    let mut tick = now;
    for (i, minutes) in [2, 4, 8, 16, 32, 60, 60].into_iter().enumerate() {
        let store = Store::open(&path).unwrap();
        let n = 65 + i as u64;
        denied.id = format!("{n:064x}");
        denied.events[0].origin = format!("{n:064x}");
        denied.events[0].agent = "a".repeat(64);
        progress(&store, &denied)
            .enqueue(&store, &cursor(n), Some(&denied), false)
            .unwrap();
        tick += minutes * 60_000;
        deliver(&store, &personal(&owner), tick - 1).await.unwrap();
        let on_schedule: i64 = store
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM usage_outbox JOIN usage_cursors USING(source)
                 WHERE CASE WHEN hub = ?1 AND member = ?2 THEN ready_ms = ?3 ELSE ready_ms <= ?4 END",
                params![destination(KEY), denied.member, tick, now],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(on_schedule, n as i64 + 2);
        assert_eq!(queued(&store), n as i64 + 2);
        deliver(&store, &personal(&owner), tick).await.unwrap();
    }
    hub.task.abort();
}

#[tokio::test]
async fn two_denied_workspaces_leave_the_next_tick_for_a_healthy_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("daemon.db");
    let store = Store::open(&path).unwrap();
    let (hub, owner) = personal_hub(&store, &dir).await;
    let mut denied = batch();
    denied.member = owner.me().await.unwrap().id;
    for w in 1..=2 {
        denied.workspace = format!("w-{w:012x}");
        denied.events[0].agent = format!("{w:064x}");
        for n in 1..=100 {
            denied.id = format!("{w:032x}{n:032x}");
            denied.events[0].origin = denied.id.clone();
            progress(&store, &denied)
                .enqueue(&store, &cursor(n), Some(&denied), false)
                .unwrap();
        }
    }
    let mut allowed = batch();
    allowed.member = denied.member;
    allowed.workspace = workspace(&owner, "shop").await;
    progress(&store, &allowed)
        .enqueue(&store, &cursor(1), Some(&allowed), false)
        .unwrap();
    let now = epoch_ms();
    deliver(&store, &personal(&owner), now).await.unwrap();
    assert_eq!(queued(&store), 201);
    drop(store);
    let store = Store::open(&path).unwrap();
    deliver(&store, &personal(&owner), now + 60_000)
        .await
        .unwrap();
    assert_eq!(queued(&store), 200);
    let view = owner
        .usage_view(&UsageQuery {
            member: allowed.member,
            workspace: allowed.workspace,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(view.rows[0].events, 1);
    hub.task.abort();
}

#[tokio::test]
async fn unreadable_page_cannot_permanently_block_its_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let (hub, owner) = personal_hub(&store, &dir).await;
    let mut page = batch();
    page.member = owner.me().await.unwrap().id;
    page.workspace = workspace(&owner, "shop").await;
    progress(&store, &page)
        .enqueue(&store, &cursor(1), Some(&page), false)
        .unwrap();
    store
        .conn()
        .execute("UPDATE usage_outbox SET payload = '{}'", [])
        .unwrap();
    progress(&store, &page)
        .enqueue(&store, &cursor(2), Some(&page), false)
        .unwrap();
    let now = epoch_ms();
    deliver(&store, &personal(&owner), now).await.unwrap();
    deliver(&store, &personal(&owner), now + 60_000)
        .await
        .unwrap();
    assert_eq!(queued(&store), 2);
    deliver(&store, &personal(&owner), now + 120_000)
        .await
        .unwrap();
    assert_eq!(queued(&store), 1);
    let view = owner
        .usage_view(&UsageQuery {
            member: page.member,
            workspace: page.workspace,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(view.rows[0].events, 1);
    hub.task.abort();
}

#[tokio::test]
async fn offline_replay_and_lost_ack_survive_reopening_without_crossing_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("daemon.db");
    let store = Store::open(&path).unwrap();
    let (hub, owner) = personal_hub(&store, &dir).await;
    let mut batch = batch();
    batch.member = owner.me().await.unwrap().id;
    batch.workspace = workspace(&owner, "shop").await;
    let q = UsageQuery {
        member: batch.member.clone(),
        workspace: batch.workspace.clone(),
        ..Default::default()
    };
    let mut denied = batch.clone();
    denied.workspace = "w-000000000002".into();
    denied.events[0].agent = "4".repeat(64);
    denied.events[0].origin = "5".repeat(64);
    denied.id = "6".repeat(64);
    progress(&store, &denied)
        .enqueue(&store, &cursor(1), Some(&denied), false)
        .unwrap();
    progress(&store, &batch)
        .enqueue(&store, &cursor(2), Some(&batch), false)
        .unwrap();
    let source = &batch.events[0].agent;
    assert!(resume(
        &store,
        source,
        "https://other.invalid",
        &q.member,
        &q.workspace
    )
    .is_err());
    assert!(resume(&store, source, KEY, "m-000000000002", &q.workspace).is_err());
    assert!(resume(&store, source, KEY, &q.member, &denied.workspace).is_err());

    let now = epoch_ms();
    let offline = personal(&HubClient::new("http://127.0.0.1:0", "fixture").unwrap());
    for _ in 0..2 {
        deliver(&store, &offline, now).await.unwrap();
        assert_eq!(queued(&store), 2);
    }
    let stranger = embedded_hub::owner(&Store::open_in_memory().unwrap(), &hub)
        .await
        .unwrap();
    assert_ne!(stranger.me().await.unwrap().id, q.member);
    assert!(stranger.usage_ingest(&batch).await.is_err());
    deliver(&store, &personal(&stranger), now).await.unwrap();
    assert!(owner.usage_view(&q).await.unwrap().rows.is_empty());
    drop(store);
    for attempt in 0..=2 {
        let store = Store::open(&path).unwrap();
        assert_eq!(progress(&store, &batch).cursor, Some(cursor(2)));
        if attempt < 2 {
            store
                .conn()
                .execute_batch(
                    "CREATE TEMP TRIGGER lose_ack BEFORE DELETE ON usage_outbox
            BEGIN SELECT RAISE(ABORT,'lost acknowledgement'); END;",
                )
                .unwrap();
        }
        let result = deliver(&store, &personal(&owner), now + attempt * 60_000).await;
        assert_eq!(result.is_err(), attempt < 2);
        let view = owner.usage_view(&q).await.unwrap();
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].events, 1);
        assert_eq!(view.rows[0].buckets.input, Some(50));
        assert_eq!(queued(&store), if attempt < 2 { 2 } else { 1 });
    }
    let store = Store::open(&path).unwrap();
    let mut late = batch;
    late.id = "7".repeat(64);
    late.events[0].origin = "8".repeat(64);
    late.events[0].at_ms -= 60_000;
    let mut expired = late.events[0].clone();
    expired.at_ms -= 31 * 86_400_000;
    expired.origin = "9".repeat(64);
    late.events.push(expired);
    progress(&store, &late)
        .enqueue(&store, &cursor(3), Some(&late), false)
        .unwrap();
    assert!(progress(&store, &late).partial);
    deliver(&store, &personal(&owner), epoch_ms())
        .await
        .unwrap();
    let view = owner.usage_view(&q).await.unwrap();
    assert_eq!(view.rows[0].events, 2);
    assert_eq!(view.rows[0].buckets.input, Some(100));
    assert!(view.partial);
    assert_eq!(queued(&store), 1);
    hub.task.abort();
}

#[test]
fn expire_only_old_evidence_and_expose_a_gap_before_collecting_an_idle_cursor() {
    let store = Store::open_in_memory().unwrap();
    let mut batch = batch();
    let mut late = batch.events[0].clone();
    late.at_ms -= 29 * 86_400_000;
    late.origin = "c".repeat(64);
    batch.events.push(late);
    let next = message_cursor(10);
    let raw = Cursor {
        model_digest: Some("private text".into()),
        ..Default::default()
    };
    assert!(progress(&store, &batch)
        .enqueue(&store, &raw, None, false)
        .is_err());
    let mut wrong = batch.clone();
    wrong.member = "m-000000000002".into();
    assert!(progress(&store, &batch)
        .enqueue(&store, &next, Some(&wrong), false)
        .is_err());
    assert_eq!(progress(&store, &batch).cursor, None);
    progress(&store, &batch)
        .enqueue(&store, &next, Some(&batch), false)
        .unwrap();
    assert_eq!(queued(&store), 2);
    let now = epoch_ms();
    expire(&store, now + 2 * 86_400_000).unwrap();
    assert_eq!(queued(&store), 1);
    let remaining = || {
        store
            .conn()
            .query_row("SELECT COUNT(*) FROM usage_message_origins", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
    };
    assert_eq!(remaining(), 1);
    let progress_after_gap = progress(&store, &batch);
    assert!(progress_after_gap.partial);
    assert_eq!(progress_after_gap.cursor, Some(next));
    expire(&store, now + 31 * 86_400_000).unwrap();
    assert_eq!(queued(&store), 0);
    assert_eq!(remaining(), 0);
    assert!(progress(&store, &batch).partial);
    expire(&store, now + 62 * 86_400_000).unwrap();
    assert_eq!(progress(&store, &batch).cursor, None);
    assert_eq!(
        progress_after_gap
            .enqueue(&store, &cursor(11), None, false)
            .unwrap(),
        Enqueued::Stale
    );
}

#[tokio::test]
async fn claude_capture_survives_restart_and_replay() {
    use crate::{hooks::HookEnv, model_access::Access, registry::Daemon, usage::capture};
    use berth_core::{AgentId, WorktreeId};
    use std::{fs, sync::Arc};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    if std::env::var_os("BERTH_CAPTURE_FIXTURE").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "model_access::delivery::tests::claude_capture_survives_restart_and_replay",
                "--nocapture",
            ])
            .env("BERTH_CAPTURE_FIXTURE", root)
            .env("BERTH_DATA_DIR", root.join("data"))
            .env("BERTH_RUNTIME_DIR", root.join("run"))
            .env("CLAUDE_CONFIG_DIR", root.join("claude"))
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
    let fixture = std::path::PathBuf::from(std::env::var_os("BERTH_CAPTURE_FIXTURE").unwrap());
    assert_eq!(
        crate::orphans::claude_projects_dir(),
        Some(fixture.join("claude/projects"))
    );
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
    let (hub, client) = personal_hub(store, &dir).await;
    let query = UsageQuery {
        workspace: workspace(&client, "capture").await,
        member: client.me().await.unwrap().id,
        ..Default::default()
    };
    store
        .conn()
        .execute(
            "INSERT INTO hub_workspaces VALUES('default','embedded',?1)",
            [&query.workspace],
        )
        .unwrap();
    store.conn().execute("INSERT INTO projects(id,name,repo_path,created_at,workspace_id) VALUES('p','project','repo',0,'default')",[]).unwrap();
    store.conn().execute("INSERT INTO worktrees(id,project_id,path,branch,created_at) VALUES('w','p',?1,'main',0)",[root.to_str().unwrap()]).unwrap();
    let id = AgentId::generate();
    store
        .insert_acp_agent(&id, &WorktreeId("w".into()), "test", "claude", false, None)
        .unwrap();
    let session = berth_core::claude_store::new_session_id();
    store.set_agent_session_id(&id, Some(&session)).unwrap();
    let project = crate::orphans::claude_projects_dir()
        .unwrap()
        .join(crate::orphans::slug(&berth_core::paths::canonical_or_raw(
            root,
        )));
    let child = project.join(&session).join("subagents");
    fs::create_dir_all(&child).unwrap();
    let path = project.join(format!("{session}.jsonl"));
    let at_ms = epoch_ms();
    fn timestamp(store: &Store, ms: i64) -> String {
        store
            .conn()
            .query_row(
                "SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1 / 1000.0, 'unixepoch')",
                [ms],
                |r| r.get(0),
            )
            .unwrap()
    }
    let now = timestamp(store, at_ms);
    let row = |message: &str, input: u64| {
        serde_json::json!({"type":"assistant","timestamp":now,"sessionId":session,"isSidechain":false,
       "message":{"id":message,"model":"private-model","content":"private-text","usage":{"input_tokens":input,"output_tokens":0,"cache_creation":{"ephemeral_5m_input_tokens":3,"ephemeral_1h_input_tokens":4}}}})
    };
    let mut main = row("private-main", 11);
    main["message"]["usage"]["output_tokens"] = 3.into();
    let mut later = main.clone();
    later["message"]["usage"]["output_tokens"] = 247.into();
    let mut nested = row("private-nested", 7);
    nested["agentId"] = "child1".into();
    nested["isSidechain"] = true.into();
    fs::write(
        child.join("agent-child1.jsonl"),
        format!("{nested}\n{nested}\n"),
    )
    .unwrap();
    let mut wrong = row("wrong", 100);
    wrong["sessionId"] = "another".into();
    let mut old = row("old", 100);
    old["timestamp"] = timestamp(store, at_ms - 86_400_000).into();
    let mut invalid = row("invalid", 100);
    invalid["timestamp"] = "missing".into();
    let mut zero = row("private-main", 0);
    zero["message"]["usage"] = serde_json::json!({"input_tokens":0});
    let incomplete = row("private-next", 5);
    let text = format!(
        "{zero}\n{invalid}\n{wrong}\n{old}\n{main}\n{later}\n{}\n{incomplete}",
        row(" ", 100)
    );
    fs::write(&path, &text).unwrap();
    capture(&daemon, "").unwrap();
    assert_eq!(queued(store), 0);
    Access::Personal.record_for(store, &id).unwrap();
    let outside = root.join(format!("{session}.jsonl"));
    fs::write(&outside, format!("{}\n", row("outside", 100))).unwrap();
    daemon.note_transcript_path(&id, outside.to_str().unwrap());
    capture(&daemon, "").unwrap();
    assert_eq!(queued(store), 2);
    let sent: i64 = store
        .conn()
        .query_row(
            "SELECT json_extract(payload,'$.events[0].at_ms') FROM usage_outbox",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(sent, at_ms);
    let payload: String = store
        .conn()
        .query_row("SELECT group_concat(payload) FROM usage_outbox", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(
        !payload.contains("private-")
            && !payload.contains(&session)
            && !payload.contains(id.as_str())
    );
    drop(daemon);
    let daemon = open();
    let store = &daemon.store;
    deliver(store, &personal(&client), epoch_ms())
        .await
        .unwrap();
    let first = client.usage_view(&query).await.unwrap();
    assert_eq!(first.rows.len(), 2);
    assert!(first.partial);
    let parent = first.rows.iter().find(|r| r.parent.is_none()).unwrap();
    assert_eq!(parent.buckets.input, Some(11));
    assert_eq!(parent.buckets.output, Some(3));
    assert_eq!(parent.buckets.cache_write_1h, Some(4));
    assert_eq!(parent.buckets.cache_read, None);
    let nested = first.rows.iter().find(|r| r.parent.is_some()).unwrap();
    assert_eq!(nested.parent, parent.agent);
    assert_eq!(nested.buckets.input, Some(7));
    fs::write(&path, format!("{text}\n{later}\n")).unwrap();
    capture(&daemon, "").unwrap();
    assert_eq!(queued(store), 1);
    deliver(store, &personal(&client), epoch_ms())
        .await
        .unwrap();
    let second = client.usage_view(&query).await.unwrap();
    let agent = second.rows.iter().find(|r| r.parent.is_none()).unwrap();
    assert_eq!((agent.events, agent.buckets.input), (2, Some(16)));
    assert_eq!(agent.buckets.output, Some(3));
    fs::write(&path, format!("{incomplete}\n{later}\n")).unwrap();
    capture(&daemon, "").unwrap();
    assert_eq!(queued(store), 0);
    deliver(store, &personal(&client), epoch_ms())
        .await
        .unwrap();
    capture(&daemon, "").unwrap();
    assert_eq!(queued(store), 0);
    assert_eq!(client.usage_view(&query).await.unwrap(), second);
    store
        .conn()
        .execute("UPDATE usage_cursors SET partial = 0", [])
        .unwrap();
    let missing = || {
        store
            .conn()
            .query_row("SELECT SUM(partial) FROM usage_cursors", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
    };
    for n in 1..=128 {
        fs::write(child.join(format!("agent-{n}.meta.json")), "{}").unwrap();
    }
    capture(&daemon, "").unwrap();
    assert_eq!(missing(), 0);
    for n in 1..=128 {
        fs::write(child.join(format!("agent-{n}.jsonl")), "").unwrap();
    }
    capture(&daemon, "").unwrap();
    assert_eq!(missing(), 1);
    assert_eq!(queued(store), 0);
    let sibling = AgentId::generate();
    store
        .insert_acp_agent(
            &sibling,
            &WorktreeId("w".into()),
            "profile",
            "claude-profile-00000000000000000000000001",
            false,
            None,
        )
        .unwrap();
    let other = berth_core::claude_store::new_session_id();
    store.set_agent_session_id(&sibling, Some(&other)).unwrap();
    Access::Personal.record_for(store, &sibling).unwrap();
    let mut foreign = row("foreign", 100);
    foreign["timestamp"] = timestamp(store, epoch_ms()).into();
    foreign["sessionId"] = other.clone().into();
    let hint = project.join(format!("{other}.jsonl"));
    fs::write(&hint, format!("{foreign}\n")).unwrap();
    daemon.note_transcript_path(&sibling, hint.to_str().unwrap());
    capture(&daemon, "").unwrap();
    assert_eq!(queued(store), 0);
    hub.task.abort();
}
