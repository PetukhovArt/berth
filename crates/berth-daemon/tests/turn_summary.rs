use berth_core::acp::AcpItem;
use berth_core::{
    env, Agent, AgentId, AgentKind, AgentStatus, Backend, ChannelEvent, EntryKind, Project,
    ProjectId, Worktree, WorktreeId,
};
use berth_daemon::channels;
use berth_daemon::embedded_hub;
use berth_daemon::hooks::HookEnv;
use berth_daemon::registry::Daemon;
use berth_daemon::status::HookEvent;
use berth_daemon::store::Store;
use std::sync::Arc;
use std::time::Duration;

fn chat_agent(store: &Store, id: &str) -> AgentId {
    let project = Project {
        id: ProjectId::generate(),
        name: "shop".into(),
        workspace_id: Default::default(),
        repo_path: "/tmp/shop".into(),
        sort_order: 0,
        pin_order: None,
    };
    store.insert_project(&project).unwrap();
    let worktree = Worktree {
        id: WorktreeId::generate(),
        project_id: project.id.clone(),
        path: "/tmp/shop".into(),
        branch: "main".into(),
        is_main: true,
        sort_order: 0,
    };
    store.insert_worktree(&worktree).unwrap();
    store
        .insert_agent(&Agent {
            creation_source: None,
            id: AgentId(id.into()),
            worktree_id: worktree.id.clone(),
            name: id.into(),
            status: AgentStatus::Fresh,
            archived: false,
            archived_at: 0,
            ended_at: 0,
            unseen: false,
            kind: AgentKind::Claude,
            model: None,
            effort: None,
            session_id: None,
            sort_order: 0,
            status_changed_at: 0,
            alive: false,
            suggested_prompt: None,
            provider_error: None,
            routed_from: None,
            route_suggestion: None,
            resume_failure: None,
            work_item: None,
            stage: None,
            definition: None,
            acp_provider: None,
            backend: Backend::Chat,
        })
        .unwrap();
    AgentId(id.into())
}

fn answer(store: &Store, agent: &AgentId, seq: u64, text: &str) {
    let item = serde_json::to_string(&AcpItem::Assistant { text: text.into() }).unwrap();
    store.put_acp_item(agent, seq, &item, 100).unwrap();
}

fn summaries(events: &[ChannelEvent]) -> Vec<&ChannelEvent> {
    events
        .iter()
        .filter(|e| e.tags.iter().any(|t| t == &["post", "summary"]))
        .collect()
}

async fn turn(daemon: &Daemon, agent: &AgentId) {
    daemon.apply_hook_event(agent, HookEvent::UserPromptSubmit, Some("s-1".into()));
    tokio::time::sleep(Duration::from_millis(50)).await;
}

async fn channel(store: &Store) -> Vec<ChannelEvent> {
    channels::read_channel(store, "shop/main", 0, &None)
        .await
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_without_a_post_ends_with_one_summary_and_a_turn_with_one_gets_none() {
    let data = tempfile::tempdir().unwrap();
    std::env::set_var(env::DATA_DIR, data.path());
    let store = Arc::new(Store::open_in_memory().unwrap());
    let daemon = Daemon::new(
        store.clone(),
        HookEnv {
            port: 0,
            token: String::new(),
        },
    );
    embedded_hub::start(daemon.clone()).await;
    tokio::spawn(daemon.clone().run_turn_summary());
    let agent = chat_agent(&store, "agent-summary");

    turn(&daemon, &agent).await;
    answer(
        &store,
        &agent,
        1,
        "Fixed the rounding. Ask @agent-summary if unsure.",
    );
    daemon.apply_hook_event(&agent, HookEvent::Stop, None);
    daemon.apply_hook_event(&agent, HookEvent::Stop, None);
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if !summaries(&channel(&store).await).is_empty() {
            break;
        }
    }
    tokio::time::sleep(Duration::from_millis(2000)).await;
    let events = channel(&store).await;
    let posted = summaries(&events);
    assert_eq!(posted.len(), 1, "{events:?}");
    assert_eq!(posted[0].author_agent, Some(agent.clone()));
    assert!(posted[0].content.starts_with("Fixed the rounding."));
    assert!(!posted[0].tags.iter().any(|t| t[0] == "p"));

    turn(&daemon, &agent).await;
    daemon
        .post_entry(
            None,
            EntryKind::Result,
            "done".into(),
            vec![],
            Some(agent.clone()),
        )
        .await
        .unwrap();
    answer(&store, &agent, 2, "Second answer.");
    daemon.apply_hook_event(&agent, HookEvent::Stop, None);
    tokio::time::sleep(Duration::from_millis(3000)).await;
    let events = channel(&store).await;
    assert_eq!(summaries(&events).len(), 1, "{events:?}");

    daemon.shutdown.cancel();
}
