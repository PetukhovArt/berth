use berth_core::{
    env, Agent, AgentId, AgentKind, AgentStatus, Backend, EntryKind, Project, ProjectId, Worktree,
    WorktreeId,
};
use berth_daemon::channel_posts::{answer_prompt, find_pending, open_questions};
use berth_daemon::embedded_hub;
use berth_daemon::hooks::HookEnv;
use berth_daemon::questions_on_prompt::note_berth_prompt;
use berth_daemon::registry::Daemon;
use berth_daemon::store::Store;
use std::sync::Arc;

fn agent(store: &Store, id: &str, name: &str) -> AgentId {
    let project = Project {
        id: ProjectId::generate(),
        name: name.into(),
        workspace_id: Default::default(),
        repo_path: format!("/tmp/{name}").into(),
        sort_order: 0,
        pin_order: None,
    };
    store.insert_project(&project).unwrap();
    let worktree = Worktree {
        id: WorktreeId::generate(),
        project_id: project.id.clone(),
        path: format!("/tmp/{name}").into(),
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
            backend: Backend::Terminal,
        })
        .unwrap();
    AgentId(id.into())
}

async fn ask(daemon: &Arc<Daemon>, agent: &AgentId, title: &str) -> i64 {
    daemon
        .post_entry(
            None,
            EntryKind::Question,
            title.into(),
            vec!["Yes".into(), "No".into()],
            Some(agent.clone()),
        )
        .await
        .unwrap()
        .seq
}

async fn open(store: &Store) -> Vec<(String, i64)> {
    open_questions(store)
        .await
        .unwrap()
        .into_iter()
        .map(|e| (e.channel, e.seq))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prompt_the_person_types_closes_the_agents_earlier_questions() {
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

    let shop = agent(&store, "agent-shop", "shop");
    let api = agent(&store, "agent-api", "api");
    let first = ask(&daemon, &shop, "Ship it?").await;
    let second = ask(&daemon, &shop, "Bump the version?").await;
    let other = ask(&daemon, &api, "Drop the table?").await;

    let typed = answer_prompt("Ship it?", "Yes");
    note_berth_prompt(&shop, &typed);
    assert!(daemon
        .questions_before_prompt(&shop, Some(&typed))
        .is_empty());
    assert_eq!(
        open(&store).await,
        [
            ("api/main".to_string(), other),
            ("shop/main".to_string(), first),
            ("shop/main".to_string(), second)
        ]
    );

    let asked = daemon.questions_before_prompt(&shop, Some("ship it, skip the bump"));
    let later = ask(&daemon, &shop, "Tag the release?").await;
    daemon.close_questions(asked).await;
    assert_eq!(
        open(&store).await,
        [
            ("api/main".to_string(), other),
            ("shop/main".to_string(), later)
        ]
    );
    daemon
        .close_questions(daemon.questions_before_prompt(&shop, None))
        .await;
    assert_eq!(open(&store).await, [("api/main".to_string(), other)]);
    assert_eq!(
        find_pending(&store, "embedded", "shop/main", first).unwrap(),
        None
    );

    let channel = berth_daemon::channels::read_channel(&store, "shop/main", 0, &None)
        .await
        .unwrap();
    for seq in [first, second, later] {
        let settled = channel
            .iter()
            .find(|e| {
                e.kind == 4
                    && e.tags
                        .iter()
                        .any(|t| t.len() == 2 && t[0] == "e" && t[1] == seq.to_string())
            })
            .expect("the closed question is settled in the Channel");
        assert!(settled.tags.iter().all(|t| t[0] != "answer"));
    }

    daemon.shutdown.cancel();
}
