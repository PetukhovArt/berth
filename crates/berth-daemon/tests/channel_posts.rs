use berth_core::{
    env, Agent, AgentId, AgentKind, AgentStatus, Backend, EntryKind, Project, ProjectId, Worktree,
    WorktreeId,
};
use berth_daemon::channel_posts::{answer_prompt, find_pending, open_questions, reply_to, Reply};
use berth_daemon::channel_requests::answer_in_channel;
use berth_daemon::channels;
use berth_daemon::embedded_hub;
use berth_daemon::hooks::HookEnv;
use berth_daemon::registry::Daemon;
use berth_daemon::store::Store;
use std::sync::Arc;

fn project(store: &Store, name: &str) -> Worktree {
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
    worktree
}

fn agent(store: &Store, id: &str, worktree: &Worktree) -> AgentId {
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

fn tag<'a>(event: &'a berth_core::ChannelEvent, name: &str) -> Vec<&'a str> {
    event
        .tags
        .iter()
        .filter(|t| t.len() == 2 && t[0] == name)
        .map(|t| t[1].as_str())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_posts_and_its_owner_answers_a_question_in_the_channel() {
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

    let shop = agent(&store, "agent-shop", &project(&store, "shop"));
    let api = agent(&store, "agent-api", &project(&store, "api"));
    assert_eq!(daemon.agent_channel_key(&shop).unwrap(), "shop/main");
    assert_eq!(daemon.agent_channel_key(&api).unwrap(), "api/main");

    let result = daemon
        .post_entry(
            None,
            EntryKind::Result,
            "tests pass".into(),
            vec![],
            Some(shop.clone()),
        )
        .await
        .unwrap();
    assert_eq!((result.kind, result.channel.as_str()), (1, "shop/main"));
    assert_eq!(tag(&result, "post"), ["result"]);
    assert_eq!(result.author_agent, Some(shop.clone()));

    let question = daemon
        .post_entry(
            None,
            EntryKind::Question,
            "Which rounding?".into(),
            vec!["Half up".into(), "Half even".into()],
            Some(shop.clone()),
        )
        .await
        .unwrap();
    assert_eq!(question.kind, 2);
    assert_eq!(tag(&question, "request"), ["question"]);
    assert_eq!(tag(&question, "title"), ["Which rounding?"]);
    assert_eq!(tag(&question, "option"), ["Half up", "Half even"]);
    let pending = find_pending(&store, "embedded", "shop/main", question.seq)
        .unwrap()
        .unwrap();
    assert_eq!(pending.agent, shop);
    assert_eq!(reply_to(&pending).await.unwrap(), None);
    let waiting = open_questions(&store).await.unwrap();
    assert_eq!(
        waiting.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [question.seq]
    );
    assert_eq!(waiting[0].author_agent, Some(shop.clone()));
    assert_eq!(tag(&waiting[0], "option"), ["Half up", "Half even"]);

    assert!(
        answer_in_channel(&store, "shop/main", question.seq, "3", &None)
            .await
            .is_err()
    );
    assert!(
        answer_in_channel(&store, "shop/main", question.seq, "Half up", &None)
            .await
            .is_err()
    );
    assert!(
        answer_in_channel(&store, "shop/main", question.seq, "2", &Some(shop.clone()))
            .await
            .is_err()
    );
    let answered = answer_in_channel(&store, "shop/main", question.seq, "2", &None)
        .await
        .unwrap();
    assert_eq!(answered.kind, 3);
    assert!(open_questions(&store).await.unwrap().is_empty());

    let reply = reply_to(&pending).await.unwrap().unwrap();
    assert_eq!(reply.token, "2");
    assert_eq!(reply.text, "Half even");
    assert_eq!(
        answer_prompt(&pending.title, &reply.text),
        "Answer to \"Which rounding?\": Half even"
    );

    let approval = daemon
        .post_entry(
            None,
            EntryKind::Approval,
            "Drop the table?".into(),
            vec![],
            Some(api.clone()),
        )
        .await
        .unwrap();
    assert_eq!(approval.channel, "api/main");
    assert_eq!(tag(&approval, "option"), ["Approve", "Reject"]);
    let waiting = open_questions(&store).await.unwrap();
    assert_eq!(
        waiting
            .iter()
            .map(|e| (e.channel.as_str(), e.seq))
            .collect::<Vec<_>>(),
        [("api/main", approval.seq)]
    );

    let open = daemon
        .post_entry(
            Some("api/main".into()),
            EntryKind::Question,
            "What name?".into(),
            vec![],
            Some(api.clone()),
        )
        .await
        .unwrap();
    assert!(tag(&open, "option").is_empty());
    assert!(answer_in_channel(&store, "api/main", open.seq, "  ", &None)
        .await
        .is_err());
    answer_in_channel(&store, "api/main", open.seq, "call it orders", &None)
        .await
        .unwrap();
    let pending = find_pending(&store, "embedded", "api/main", open.seq)
        .unwrap()
        .unwrap();
    assert_eq!(
        reply_to(&pending).await.unwrap(),
        Some(Reply {
            token: "call it orders".into(),
            text: "call it orders".into(),
            by: reply_to(&pending).await.unwrap().unwrap().by,
        })
    );

    assert!(daemon
        .post_entry(
            Some("api/main".into()),
            EntryKind::Question,
            "x".into(),
            vec![],
            None
        )
        .await
        .is_err());
    assert!(daemon
        .post_entry(None, EntryKind::Summary, "x".into(), vec![], None)
        .await
        .is_err());
    let outside = daemon
        .post_entry(
            Some("api/main".into()),
            EntryKind::Summary,
            "note".into(),
            vec![],
            None,
        )
        .await
        .unwrap();
    assert!(outside.from_me);
    assert_eq!(tag(&outside, "post"), ["summary"]);

    let listed = channels::list_channels().await.unwrap();
    assert!(listed.iter().any(|c| c.key == "shop/main" && c.unread == 0));
    assert!(listed.iter().any(|c| c.key == "api/main"));

    daemon.shutdown.cancel();
}
