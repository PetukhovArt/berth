use super::*;
use crate::{
    embedded_hub,
    hub_rules::tests::{workspace, TEAM},
    model_access,
};
use berth_core::{
    model_access::{AccessKind, ModelAccount, ModelApi},
    WorktreeId,
};
use berth_hub::{MachineRegistration, ModelChange, OrgChange};

fn seed(store: &Store) {
    store.conn().execute_batch(
        "INSERT INTO projects(id,name,repo_path,created_at,workspace_id) VALUES('p','project','repo',0,'default');
         INSERT INTO worktrees(id,project_id,path,branch,created_at) VALUES('w','p','tree','main',0);"
    ).unwrap();
}

fn agent(store: &Store, provider: &str) -> AgentId {
    let id = AgentId::generate();
    store
        .insert_acp_agent(&id, &WorktreeId("w".into()), "test", provider, false, None)
        .unwrap();
    id
}

#[tokio::test]
async fn embedded_launch_survives_remapping_and_tracks_only_actual_spawns() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("daemon.db");
    let store = Store::open(&path).unwrap();
    seed(&store);
    let hub = berth_hub::serve_with(
        &dir.path().join("personal.db"),
        "127.0.0.1:0".parse().unwrap(),
        berth_hub::Options {
            personal_hub: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let client = embedded_hub::owner(&store, &hub).await.unwrap();
    let workspace = workspace(&client, "first").await;
    let member = client.me().await.unwrap().id;
    let unbound = agent(&store, "codex");
    Access::Personal.record_for(&store, &unbound).unwrap();
    store
        .conn()
        .execute(
            "INSERT INTO hub_workspaces VALUES('default','embedded',?1)",
            [&workspace],
        )
        .unwrap();
    assert!(latest(&store, &unbound).unwrap().is_none());
    let parent = agent(&store, "codex");
    store
        .conn()
        .execute(
            "UPDATE agents SET kind='acp', created_at=created_at-1000 WHERE id=?1",
            [parent.as_str()],
        )
        .unwrap();
    Access::Personal.record_for(&store, &parent).unwrap();
    let launch = latest(&store, &parent).unwrap().unwrap();
    assert_eq!(launch.member, member);
    assert_eq!(launch.agent_kind, AgentKind::Codex);
    assert_eq!(launch.project, "p");
    assert_eq!(launch.workspace, workspace);
    assert_eq!(launch.hub_key, KEY);
    assert!(launch.lease.is_none() && launch.machine.is_none());
    assert!(at(&store, &parent, launch.from_ms - 1).unwrap().is_none());
    let target = "codex-profile-00000000000000000000000001";
    store.update_acp_provider(&parent, target).unwrap();
    assert!(latest(&store, &parent).unwrap().is_none());
    switched(&store, &parent, target);
    let child = agent(&store, "claude");
    SPAWNED_BY
        .scope(parent.clone(), async {
            Access::Personal.record_for(&store, &child).unwrap()
        })
        .await;
    let handoff = agent(&store, "claude");
    Access::Personal.record_for(&store, &handoff).unwrap();
    assert!(latest(&store, &handoff).unwrap().unwrap().parent.is_none());
    store
        .conn()
        .execute(
            "UPDATE hub_workspaces SET hub_workspace='w-111111111111'",
            [],
        )
        .unwrap();
    let other = agent(&store, "claude");
    SPAWNED_BY
        .scope(parent.clone(), async {
            Access::Personal.record_for(&store, &other).unwrap()
        })
        .await;
    assert!(latest(&store, &other).unwrap().unwrap().parent.is_none());
    hub.task.abort();
    drop(store);
    let store = Store::open(&path).unwrap();
    let owner = latest(&store, &parent).unwrap().unwrap();
    assert_eq!(owner.workspace, workspace);
    assert_eq!(owner.profile.as_deref(), Some(target));
    let before = at(&store, &parent, owner.from_ms - 1).unwrap().unwrap();
    assert_eq!(before.provider.as_deref(), Some("codex"));
    assert_eq!(before.profile, None);
    assert_eq!(before.until_ms, Some(owner.from_ms));
    assert_eq!(
        latest(&store, &child).unwrap().unwrap().parent,
        Some(parent)
    );
}

#[tokio::test]
async fn lease_requires_registered_owner_and_renewal_cannot_reassign_the_agent() {
    check_lease(TEAM).await;
}

#[tokio::test]
async fn embedded_lease_requires_registered_machine_without_changing_personal_access() {
    check_lease(KEY).await;
}

async fn check_lease(hub_key: &str) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("daemon.db");
    let store = Store::open(&path).unwrap();
    seed(&store);
    let hub = berth_hub::serve_with(
        &dir.path().join("team.db"),
        "127.0.0.1:0".parse().unwrap(),
        berth_hub::Options {
            secret_key: berth_hub::SecretKey::BesideDatabase,
            personal_hub: hub_key == KEY,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let client = embedded_hub::owner(&Store::open_in_memory().unwrap(), &hub)
        .await
        .unwrap();
    let first = workspace(&client, "first").await;
    if hub_key == KEY {
        embedded(&store, &client.me().await.unwrap().id);
        store
            .conn()
            .execute(
                "INSERT INTO hub_workspaces VALUES('default','embedded',?1)",
                [&first],
            )
            .unwrap();
    }
    let second = workspace(&client, "second").await;
    let project = client
        .resolve_projects(&["git@example.com:org/app.git".into()])
        .await
        .unwrap()[0]
        .project
        .clone()
        .unwrap();
    let assign = |workspace: &str| OrgChange::AssignProject {
        project: project.clone(),
        workspace: Some(workspace.into()),
    };
    client.org_change(&assign(&first)).await.unwrap();
    store
        .conn()
        .execute(
            "INSERT INTO hub_projects(project_id,hub_key,hub_project) VALUES('p',?1,?2)",
            params![hub_key, project],
        )
        .unwrap();
    client
        .models_change(&ModelChange::SaveAccount {
            id: None,
            account: ModelAccount {
                name: "gateway".into(),
                kind: AccessKind::Gateway,
                api: ModelApi::Anthropic,
                models: vec![],
                workspaces: vec![],
                rates: Default::default(),
            },
            base_url: Some("http://127.0.0.1:9".into()),
        })
        .await
        .unwrap();
    client
        .models_change(&ModelChange::SetSecret {
            account: "gateway".into(),
            secret: "fixture-lease-value-0007".into(),
        })
        .await
        .unwrap();
    model_access::tests::HUBS.with(|h| *h.borrow_mut() = Some((client.clone(), client.clone())));
    let access = model_access::gate(
        &store,
        &WorktreeId("w".into()),
        AgentKind::Claude,
        None,
        Some("gateway"),
    )
    .await
    .unwrap();
    let Access::Leased(leased) = &access else {
        panic!("expected lease")
    };
    let missing = agent(&store, "claude");
    access.record_for(&store, &missing).unwrap();
    assert!(latest(&store, &missing).unwrap().is_none());
    let machine = client
        .register_machine(&MachineRegistration {
            id: crate::machines::machine_id(&store).unwrap(),
            name: "builder".into(),
            labels: vec![],
            facts: serde_json::json!({}),
            accepts: vec![],
        })
        .await
        .unwrap();
    registered(&store, hub_key, &machine.id, "m-111111111111");
    let another_member = agent(&store, "claude");
    access.record_for(&store, &another_member).unwrap();
    assert!(latest(&store, &another_member).unwrap().is_none());
    if hub_key == KEY {
        let personal = agent(&store, "claude");
        Access::Personal.record_for(&store, &personal).unwrap();
        assert_eq!(
            latest(&store, &personal).unwrap().unwrap().member,
            machine.owner
        );
    }
    registered(&store, hub_key, &machine.id, &machine.owner);
    if hub_key == KEY {
        let personal = agent(&store, "claude");
        Access::Personal.record_for(&store, &personal).unwrap();
        let own = latest(&store, &personal).unwrap().unwrap();
        assert!(own.machine.is_none() && own.lease.is_none());
    }
    let mut old = serde_json::to_value(&leased.lease).unwrap();
    for key in ["member", "workspace", "at"] {
        old.as_object_mut().unwrap().remove(key);
    }
    let old_access = Access::leased(Leased {
        hub_key: hub_key.into(),
        lease: serde_json::from_value(old).unwrap(),
    });
    let legacy = agent(&store, "claude");
    old_access.record_for(&store, &legacy).unwrap();
    assert!(latest(&store, &legacy).unwrap().is_none());
    let id = agent(&store, "claude");
    access.record_for(&store, &id).unwrap();
    let initial = latest(&store, &id).unwrap().unwrap();
    assert_eq!(initial.member, machine.owner);
    assert_eq!(initial.machine, Some(machine.id));
    assert_eq!(initial.workspace, first);
    assert_eq!(initial.lease.as_ref(), Some(&leased.lease.lease));
    assert_eq!(initial.until_ms, Some(leased.lease.expires_at));
    assert!(initial.from_ms >= leased.lease.at.unwrap());
    assert!(at(&store, &id, leased.lease.expires_at).unwrap().is_none());
    let leaked: i64 = store
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM usage_owners WHERE :secret IN
         (hub,member,workspace,project,agent_id,parent,agent_kind,provider,machine,lease)",
            rusqlite::named_params! {":secret":&leased.lease.secret},
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(leaked, 0);
    drop(store);
    let store = Store::open(&path).unwrap();
    model_access::renew_if_needed(&store, &legacy)
        .await
        .unwrap();
    model_access::release(&legacy);
    assert!(latest(&store, &legacy).unwrap().is_none());
    model_access::renew_if_needed(&store, &id).await.unwrap();
    let renewal = latest(&store, &id).unwrap().unwrap();
    assert_eq!(renewal.lease, model_access::held_lease(&id));
    assert_ne!(renewal.lease, initial.lease);
    assert_eq!(
        at(&store, &id, renewal.from_ms - 1).unwrap().unwrap().lease,
        initial.lease
    );
    model_access::release(&id);
    client.org_change(&assign(&second)).await.unwrap();
    model_access::renew_if_needed(&store, &id).await.unwrap();
    model_access::release(&id);
    hub.task.abort();
    assert_eq!(latest(&store, &id).unwrap().unwrap().workspace, first);
    assert!(at(&store, &id, epoch_ms()).unwrap().is_none());
    assert_eq!(
        at(&store, &id, initial.from_ms).unwrap().unwrap().lease,
        initial.lease
    );
}

#[test]
fn write_failure_allows_launch_and_next_launch_expires_old_intervals() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("daemon.db");
    let store = Store::open(&path).unwrap();
    personal_workspace(&store);
    fail_write(&store, "INSERT ON usage_owners");
    let id = agent(&store, "claude");
    Access::Personal.record_for(&store, &id).unwrap();
    assert!(latest(&store, &id).unwrap().is_none());
    store
        .conn()
        .execute_batch("DROP TRIGGER fail_write")
        .unwrap();
    let retry = agent(&store, "claude");
    Access::Personal.record_for(&store, &retry).unwrap();
    assert_eq!(
        latest(&store, &retry).unwrap().unwrap().member,
        "m-000000000001"
    );
    assert!(latest(&store, &id).unwrap().is_none());
    let old = epoch_ms() - 31 * 86_400_000;
    store
        .conn()
        .execute(
            "UPDATE usage_owners SET from_ms=?1-1, until_ms=?1 WHERE agent_id=?2",
            params![old, retry.as_str()],
        )
        .unwrap();
    let next = agent(&store, "claude");
    Access::Personal.record_for(&store, &next).unwrap();
    assert!(latest(&store, &retry).unwrap().is_none());
}

fn after_ms(time: i64) {
    while epoch_ms() <= time {
        std::thread::yield_now();
    }
}

fn fail_write(store: &Store, statement: &str) {
    store
        .conn()
        .execute_batch(&format!(
            "CREATE TEMP TRIGGER fail_write BEFORE {statement}
         BEGIN SELECT RAISE(ABORT,'disk full'); END;"
        ))
        .unwrap();
}

fn personal_workspace(store: &Store) {
    seed(store);
    embedded(store, "m-000000000001");
    store
        .conn()
        .execute(
            "INSERT INTO hub_workspaces VALUES('default','embedded','w-000000000001')",
            [],
        )
        .unwrap();
}

fn personal_launch(store: &Store) -> AgentId {
    personal_workspace(store);
    let id = agent(store, "codex");
    Access::Personal.record_for(store, &id).unwrap();
    assert_eq!(
        latest(store, &id).unwrap().unwrap().member,
        "m-000000000001"
    );
    id
}

#[test]
fn inactive_intervals_replay_until_the_boundary_and_resume_without_filling_the_gap() {
    let store = Store::open_in_memory().unwrap();
    let id = personal_launch(&store);
    for archived in [false, true] {
        let change = |value| {
            if archived {
                store.set_agent_archived(&id, value).unwrap()
            } else {
                store.set_agent_ended(&id, value).unwrap()
            }
        };
        let start = latest(&store, &id).unwrap().unwrap().from_ms;
        after_ms(start);
        change(true);
        let end = latest(&store, &id).unwrap().unwrap().until_ms.unwrap();
        after_ms(end);
        change(false);
        assert!(at(&store, &id, start).unwrap().is_some());
        assert!(at(&store, &id, end).unwrap().is_none());
        assert!(at(&store, &id, epoch_ms()).unwrap().is_some());
    }
    store.set_agent_ended(&id, true).unwrap();
    store.set_agent_archived(&id, true).unwrap();
    embedded(&store, "m-000000000002");
    store.set_agent_archived(&id, false).unwrap();
    store.set_agent_ended(&id, false).unwrap();
    assert!(at(&store, &id, epoch_ms()).unwrap().is_none());
}

#[test]
fn full_history_reclaims_old_archives_and_keeps_recent_and_live_owners() {
    let store = Store::open_in_memory().unwrap();
    let live = personal_launch(&store);
    let old = epoch_ms() - 31 * 86_400_000;
    store
        .conn()
        .execute(
            "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<9999)
         INSERT INTO agents(id,worktree_id,name,created_at,archived,archived_at,acp_provider)
           SELECT 'a'||n,'w','agent',?1-1,1,IIF(n=1,?1,?2),'codex' FROM seq",
            params![old, epoch_ms()],
        )
        .unwrap();
    store.conn().execute(
        "INSERT INTO usage_owners(agent_id,from_ms,hub,member,workspace,project,agent_kind,provider)
         SELECT a.id,a.created_at,o.hub,o.member,o.workspace,o.project,o.agent_kind,o.provider
         FROM agents a JOIN usage_owners o ON o.agent_id=?1 WHERE a.archived",
        [live.as_str()],
    ).unwrap();
    let next = agent(&store, "claude");
    Access::Personal.record_for(&store, &next).unwrap();
    assert!(latest(&store, &next).unwrap().is_some());
    assert!(latest(&store, &AgentId("a1".into())).unwrap().is_none());
    assert!(latest(&store, &AgentId("a2".into()))
        .unwrap()
        .unwrap()
        .until_ms
        .is_some());
    let overflow = agent(&store, "claude");
    Access::Personal.record_for(&store, &overflow).unwrap();
    assert!(latest(&store, &overflow).unwrap().is_none());
    assert!(latest(&store, &live).unwrap().unwrap().until_ms.is_none());
    assert!(latest(&store, &next).unwrap().unwrap().until_ms.is_none());
}

#[test]
fn failed_identity_change_never_gives_a_new_launch_to_the_previous_member() {
    let store = Store::open_in_memory().unwrap();
    let original = personal_launch(&store);
    fail_write(&store, "UPDATE ON usage_identities");
    embedded(&store, "m-000000000002");
    store
        .conn()
        .execute_batch("DROP TRIGGER fail_write")
        .unwrap();
    let next = agent(&store, "codex");
    Access::Personal.record_for(&store, &next).unwrap();
    assert!(latest(&store, &next)
        .unwrap()
        .is_none_or(|o| o.member == "m-000000000002"));
    assert_eq!(
        latest(&store, &original).unwrap().unwrap().member,
        "m-000000000001"
    );
    embedded(&store, "m-000000000002");
    let retry = agent(&store, "claude");
    Access::Personal.record_for(&store, &retry).unwrap();
    assert_eq!(
        latest(&store, &retry).unwrap().unwrap().member,
        "m-000000000002"
    );
}

#[test]
fn switch_after_rejected_resume_only_recovers_when_original_scope_returns() {
    let store = Store::open_in_memory().unwrap();
    let id = personal_launch(&store);
    let start = latest(&store, &id).unwrap().unwrap().from_ms;
    after_ms(start);
    store.set_agent_archived(&id, true).unwrap();
    let end = latest(&store, &id).unwrap().unwrap().until_ms.unwrap();
    let remap = |workspace: &str| {
        store
            .conn()
            .execute("UPDATE hub_workspaces SET hub_workspace=?1", [workspace])
            .unwrap();
    };
    remap("w-000000000002");
    store.set_agent_archived(&id, false).unwrap();
    assert!(at(&store, &id, epoch_ms()).unwrap().is_none());
    let target = "codex-profile-00000000000000000000000001";
    store.update_acp_provider(&id, target).unwrap();
    switched(&store, &id, target);
    let gap = epoch_ms();
    assert!(at(&store, &id, gap).unwrap().is_none());
    assert_eq!(latest(&store, &id).unwrap().unwrap().until_ms, Some(end));
    after_ms(gap);
    remap("w-000000000001");
    store.update_acp_provider(&id, "codex").unwrap();
    switched(&store, &id, "codex");
    assert!(at(&store, &id, gap).unwrap().is_none());
    assert!(at(&store, &id, epoch_ms()).unwrap().is_some());
}

#[test]
fn switch_requires_current_member_and_exact_stored_provider() {
    let target = "codex-profile-00000000000000000000000001";
    for sql in [
        "UPDATE usage_identities SET member='m-000000000002'",
        "DELETE FROM usage_identities",
        "UPDATE agents SET acp_provider='codex'",
        "UPDATE agents SET archived=1",
        "INSERT INTO agent_model_access SELECT id, 'embedded', 'gateway' FROM agents",
    ] {
        let store = Store::open_in_memory().unwrap();
        let id = personal_launch(&store);
        let start = latest(&store, &id).unwrap().unwrap().from_ms;
        after_ms(start);
        store.update_acp_provider(&id, target).unwrap();
        store.conn().execute_batch(sql).unwrap();
        switched(&store, &id, target);
        let prior = latest(&store, &id).unwrap().unwrap();
        assert_eq!(prior.from_ms, start, "{sql}");
        assert!(prior.until_ms.is_some(), "{sql}");
    }
}

#[test]
fn a_failed_profile_insert_leaves_a_gap_after_restart_and_the_next_switch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("daemon.db");
    let store = Store::open(&path).unwrap();
    let id = personal_launch(&store);
    let initial = latest(&store, &id).unwrap().unwrap().from_ms;
    let first = "codex-profile-00000000000000000000000001";
    let second = "codex-profile-00000000000000000000000002";
    fail_write(&store, "INSERT ON usage_owners");
    after_ms(initial);
    store.update_acp_provider(&id, first).unwrap();
    switched(&store, &id, first);
    let gap = epoch_ms();
    assert!(at(&store, &id, gap).unwrap().is_none());
    drop(store);
    let store = Store::open(&path).unwrap();
    after_ms(gap);
    store.update_acp_provider(&id, second).unwrap();
    switched(&store, &id, second);
    assert_eq!(
        at(&store, &id, initial)
            .unwrap()
            .unwrap()
            .provider
            .as_deref(),
        Some("codex")
    );
    assert!(at(&store, &id, gap).unwrap().is_none());
    assert_eq!(
        at(&store, &id, epoch_ms())
            .unwrap()
            .unwrap()
            .profile
            .as_deref(),
        Some(second)
    );
}

fn lease(member: &str, lease: &str) -> Leased {
    Leased {
        hub_key: TEAM.into(),
        lease: berth_hub::Lease {
            member: Some(member.into()),
            workspace: Some("w-000000000001".into()),
            lease: lease.into(),
            account: "gateway".into(),
            kind: AccessKind::Gateway,
            api: ModelApi::Anthropic,
            models: vec![],
            base_url: None,
            secret: String::new(),
            at: Some(epoch_ms()),
            expires_at: epoch_ms() + 60_000,
        },
    }
}

#[test]
fn expired_renewal_cannot_replace_the_owner_or_fill_the_gap_before_recovery() {
    let store = Store::open_in_memory().unwrap();
    seed(&store);
    let machine = crate::machines::machine_id(&store).unwrap();
    let id = agent(&store, "claude");
    let member = "m-000000000001";
    registered(&store, TEAM, &machine, member);
    Access::leased(lease(member, "ml-0000000000000001"))
        .record_for(&store, &id)
        .unwrap();
    let start = latest(&store, &id).unwrap().unwrap().from_ms;
    after_ms(start);
    let mut expired = lease(member, "ml-0000000000000002");
    expired.lease.at = Some(start);
    expired.lease.expires_at = epoch_ms();
    renewed(&store, &id, &expired);
    let gap = epoch_ms();
    assert_eq!(latest(&store, &id).unwrap().unwrap().from_ms, start);
    assert!(at(&store, &id, gap).unwrap().is_none());
    after_ms(gap);
    let valid = lease(member, "ml-0000000000000003");
    renewed(&store, &id, &valid);
    assert_eq!(
        latest(&store, &id).unwrap().unwrap().lease,
        Some(valid.lease.lease)
    );
    assert!(at(&store, &id, gap).unwrap().is_none());
}

#[test]
fn renewal_requires_the_recorded_model_account() {
    let store = Store::open_in_memory().unwrap();
    seed(&store);
    let machine = crate::machines::machine_id(&store).unwrap();
    let id = agent(&store, "claude");
    let member = "m-000000000001";
    registered(&store, TEAM, &machine, member);
    Access::leased(lease(member, "ml-0000000000000001"))
        .record_for(&store, &id)
        .unwrap();
    let start = latest(&store, &id).unwrap().unwrap().from_ms;
    after_ms(start);
    store
        .conn()
        .execute("UPDATE agent_model_access SET account='other'", [])
        .unwrap();
    renewed(&store, &id, &lease(member, "ml-0000000000000002"));
    assert!(at(&store, &id, epoch_ms()).unwrap().is_none());
    assert_eq!(latest(&store, &id).unwrap().unwrap().from_ms, start);
}

#[test]
fn failed_lease_closure_cannot_keep_claiming_usage_after_a_member_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("daemon.db");
    let store = Store::open(&path).unwrap();
    seed(&store);
    let machine = crate::machines::machine_id(&store).unwrap();
    let id = agent(&store, "claude");
    registered(&store, TEAM, &machine, "m-000000000001");
    Access::leased(lease("m-000000000001", "ml-0000000000000001"))
        .record_for(&store, &id)
        .unwrap();
    let initial = latest(&store, &id).unwrap().unwrap().from_ms;
    registered(&store, TEAM, &machine, "m-000000000002");
    fail_write(&store, "UPDATE ON usage_owners");
    after_ms(initial);
    renewed(&store, &id, &lease("m-000000000002", "ml-0000000000000002"));
    let event = epoch_ms();
    assert!(at(&store, &id, event).unwrap().is_none());
    drop(store);
    let store = Store::open(&path).unwrap();
    renewed(&store, &id, &lease("m-000000000002", "ml-0000000000000003"));
    assert!(at(&store, &id, event).unwrap().is_none());
    assert!(at(&store, &id, epoch_ms()).unwrap().is_none());
    assert_eq!(
        at(&store, &id, initial).unwrap().unwrap().member,
        "m-000000000001"
    );
}
