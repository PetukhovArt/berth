use berth_core::codec::{read_frame, write_frame};
use berth_core::transport::{self, Stream};
use berth_core::{
    claude_store, env, paths, Agent, AgentKind, Backend, ClientRequest, EntityId, Project,
    ProjectId, ServerEvent, Worktree, WorktreeId, PROTOCOL_VERSION,
};
use berth_transcripts::search::{index_listed, store, Listed};
use berth_transcripts::transcript::Harness;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(15);
const POLL_STEP: Duration = Duration::from_millis(50);
const PROFILE: &str = "claude-profile-01arz3ndektsv4rrffq69g5fav";
const GROK_PROFILE: &str = "grok-profile-01arz3ndektsv4rrffq69g5fav";
const ONLY_ON_DISK: &str = "0f1e2d3c-aaaa-4bbb-8ccc-000000000001";
const COPIED: &str = "0f1e2d3c-aaaa-4bbb-8ccc-000000000002";
const PERSONAL: &str = "0f1e2d3c-aaaa-4bbb-8ccc-000000000003";
const GROK: &str = "0f1e2d3c-aaaa-4bbb-8ccc-000000000004";

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn isolate_with_stub_claude(root: &Path) {
    let bin = root.join("bin");
    let home = root.join("home");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    for cli in ["claude", "grok"] {
        let stub = format!("{cli}{}", std::env::consts::EXE_SUFFIX);
        std::fs::copy(std::env::current_exe().unwrap(), bin.join(stub)).unwrap();
    }
    std::fs::write(
        home.join(".profile"),
        format!("export PATH=\"{}:$PATH\"\n", bin.display()),
    )
    .unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&path)));
    std::env::set_var("PATH", path.unwrap());
    std::env::set_var("SHELL", "/bin/sh");
    std::env::set_var("HOME", home);
    std::env::set_var("BERTH_SECRETS", "file");
    std::env::set_var(env::DATA_DIR, root.join("data"));
    std::env::set_var(env::RUNTIME_DIR, root.join("runtime"));
    for name in [
        env::AGENT_ID,
        berth_core::legacy::AGENT_ID,
        env::AGENT_CMD,
        "CLAUDE_CONFIG_DIR",
    ] {
        std::env::remove_var(name);
    }
}

fn berth(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_berth"))
        .args(args)
        .output()
        .unwrap()
}

fn configure(providers: Value) {
    std::fs::create_dir_all(paths::data_dir()).unwrap();
    let config = json!({"providers": providers, "channels": false});
    std::fs::write(paths::config_path(), config.to_string()).unwrap();
}

fn git(repo: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(repo)
        .args(["-c", "user.name=test", "-c", "user.email=test@test"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

async fn ask(stream: &mut Stream, request: ClientRequest) -> ServerEvent {
    write_frame(stream, &request).await.unwrap();
    let reply = async {
        loop {
            let event: ServerEvent = read_frame(stream).await.unwrap().unwrap();
            if matches!(
                event,
                ServerEvent::HelloOk { .. }
                    | ServerEvent::Snapshot { .. }
                    | ServerEvent::Ack { .. }
                    | ServerEvent::Error { .. }
                    | ServerEvent::AcpTranscript { .. }
            ) {
                return event;
            }
        }
    };
    tokio::time::timeout(WAIT, reply).await.unwrap()
}

async fn connect() -> Stream {
    let deadline = Instant::now() + WAIT;
    let mut stream = loop {
        match transport::connect().await {
            Ok(stream) => break stream,
            Err(error) => assert!(Instant::now() < deadline, "no daemon: {error}"),
        }
        tokio::time::sleep(POLL_STEP).await;
    };
    let hello = ClientRequest::Hello {
        protocol_version: PROTOCOL_VERSION,
    };
    let reply = ask(&mut stream, hello).await;
    assert!(matches!(reply, ServerEvent::HelloOk { .. }), "{reply:?}");
    stream
}

async fn tree() -> (Vec<Project>, Vec<Worktree>, Vec<Agent>) {
    match ask(&mut connect().await, ClientRequest::Subscribe).await {
        ServerEvent::Snapshot {
            projects,
            worktrees,
            agents,
            ..
        } => (projects, worktrees, agents),
        other => panic!("{other:?}"),
    }
}

fn created(event: ServerEvent) -> EntityId {
    match event {
        ServerEvent::Ack {
            created: Some(id), ..
        } => id,
        other => panic!("{other:?}"),
    }
}

async fn agent_of(id: EntityId) -> Agent {
    let (_, _, agents) = tree().await;
    agents
        .into_iter()
        .find(|a| EntityId::Agent(a.id.clone()) == id)
        .unwrap()
}

async fn create_worktree(stream: &mut Stream, project: &ProjectId, branch: &str) -> Worktree {
    let request = ClientRequest::CreateWorktree {
        req_id: 1,
        project: project.clone(),
        branch: branch.into(),
        base: Some("main".into()),
    };
    let id = created(ask(stream, request).await);
    let (_, worktrees, _) = tree().await;
    worktrees
        .into_iter()
        .find(|w| EntityId::Worktree(w.id.clone()) == id)
        .unwrap()
}

async fn start_chat_and_await_its_session_id(stream: &mut Stream, worktree: &WorktreeId) -> String {
    let request = ClientRequest::CreateAcpAgent {
        creation_source: berth_core::SessionCreationSource::Manual,
        req_id: 1,
        worktree: worktree.clone(),
        name: "lanterns".into(),
        provider: PROFILE.into(),
        auto_title: false,
        model: None,
        effort: None,
        starting_prompt: None,
        access: None,
    };
    let id = created(ask(stream, request).await);
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(session) = agent_of(id.clone()).await.session_id {
            return session;
        }
        assert!(Instant::now() < deadline, "the chat got no session id");
        tokio::time::sleep(POLL_STEP).await;
    }
}

fn transcript_path(projects: &Path, cwd: &Path, session: &str) -> PathBuf {
    projects
        .join(claude_store::slug(&paths::canonical_or_raw(cwd)))
        .join(format!("{session}.jsonl"))
}

fn write_transcript(projects: &Path, cwd: &Path, session: &str) -> PathBuf {
    let path = transcript_path(projects, cwd, session);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let line = |role: &str, uuid: &str, content: Value| {
        json!({"type": role, "uuid": uuid, "sessionId": session, "cwd": cwd, "gitBranch": "gone",
            "message": {"role": role, "content": content}})
    };
    let reply = json!([{"type": "text", "text": "they drift"}]);
    let lines = [
        line("user", "u1", json!("where do lanterns go")),
        line("assistant", "a1", reply),
    ];
    std::fs::write(&path, lines.map(|line| format!("{line}\n")).concat()).unwrap();
    path
}

async fn assert_back_in_profile(agent: &str, worktree: &Worktree, projects: &Path, session: &str) {
    let (_, _, agents) = tree().await;
    let agent = agents.iter().find(|a| a.id.as_str() == agent).unwrap();
    assert_eq!(agent.acp_provider.as_deref(), Some(PROFILE));
    assert_eq!(agent.backend, Backend::Chat);
    assert_eq!(agent.session_id.as_deref(), Some(session));
    assert_eq!(agent.worktree_id, worktree.id);
    assert!(transcript_path(projects, &worktree.path, session).is_file());
    let request = ClientRequest::AcpTranscript {
        req_id: 1,
        agent: agent.id.clone(),
        after: 0,
    };
    let ServerEvent::AcpTranscript { items, .. } = ask(&mut connect().await, request).await else {
        panic!("no transcript");
    };
    let items = serde_json::to_string(&items).unwrap();
    assert!(items.contains("where do lanterns go"), "{items}");
    assert!(items.contains("they drift"), "{items}");
}

#[tokio::test]
async fn an_orphaned_profile_chat_resumes_in_its_profile() {
    let tmp = tempfile::tempdir().unwrap();
    isolate_with_stub_claude(tmp.path());
    let profiles = json!({
        "claude_profiles": {PROFILE: "Work"},
        "grok_profiles": {GROK_PROFILE: "Work"},
    });
    configure(profiles.clone());
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]);
    git(&repo, &["commit", "--allow-empty", "-m", "base"]);
    let _daemon = Daemon(
        Command::new(env!("CARGO_BIN_EXE_berth"))
            .args(["daemon", "--foreground"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut stream = connect().await;
    let added = berth(&["add", repo.to_str().unwrap()]);
    assert!(added.status.success(), "{added:?}");

    let (projects, worktrees, _) = tree().await;
    let main = worktrees.into_iter().find(|w| w.is_main).unwrap();
    let gone = create_worktree(&mut stream, &projects[0].id, "gone").await;
    let other = create_worktree(&mut stream, &projects[0].id, "other").await;
    let recorded = start_chat_and_await_its_session_id(&mut stream, &gone.id).await;
    let transcripts = paths::data_dir()
        .join("claude-profiles")
        .join(PROFILE)
        .join("projects");
    write_transcript(&transcripts, &gone.path, &recorded);
    let on_disk = write_transcript(&transcripts, &gone.path, ONLY_ON_DISK);
    write_transcript(&transcripts, &gone.path, COPIED);
    let personal = tmp.path().join("home/.claude/projects");
    write_transcript(&personal, &gone.path, PERSONAL);
    let grok_home = paths::data_dir().join("grok-profiles").join(GROK_PROFILE);
    std::fs::create_dir_all(grok_home.join("sessions/gone").join(GROK)).unwrap();

    let delete = ClientRequest::DeleteWorktree {
        req_id: 1,
        id: gone.id.clone(),
        force: true,
    };
    let deleted = ask(&mut stream, delete).await;
    assert!(matches!(deleted, ServerEvent::Ack { .. }), "{deleted:?}");
    assert!(tree().await.2.is_empty(), "the worktree took its agent row");

    let resume = || ClientRequest::ResumeOrphanedSession {
        req_id: 1,
        session_id: recorded.clone(),
        worktree: other.id.clone(),
    };
    let mut out_of_scope = profiles.clone();
    out_of_scope["claude_profile_git_hosts"] = json!({PROFILE: ["git.example.com"]});
    for (providers, reason) in [
        (json!({}), "no longer set up"),
        (out_of_scope, "Git origin"),
    ] {
        configure(providers);
        let refused = ask(&mut stream, resume()).await;
        assert!(
            matches!(&refused, ServerEvent::Error { message, .. } if message.contains(reason)),
            "{refused:?}"
        );
        assert!(tree().await.2.is_empty(), "a refusal leaves no session");
    }

    configure(profiles);
    let EntityId::Agent(back) = created(ask(&mut stream, resume()).await) else {
        panic!("not an agent");
    };
    assert_back_in_profile(back.as_str(), &other, &transcripts, &recorded).await;
    assert_eq!(
        agent_of(EntityId::Agent(back)).await.creation_source,
        Some(berth_core::SessionCreationSource::Manual)
    );

    let copy = ClientRequest::CopyClaudeConversation {
        req_id: 1,
        worktree: other.id.clone(),
        session_id: COPIED.into(),
        name: "copy".into(),
        target_profile: "claude".into(),
    };
    let copy = agent_of(created(ask(&mut stream, copy).await)).await;
    assert_eq!(copy.acp_provider.as_deref(), Some("claude"));
    let copied_session = copy.session_id.unwrap();
    assert_ne!(copied_session, COPIED);
    assert!(transcript_path(&personal, &other.path, &copied_session).is_file());

    for (kind, session, provider, backend) in [
        (AgentKind::Claude, PERSONAL, None, Backend::Terminal),
        (AgentKind::Grok, GROK, Some(GROK_PROFILE), Backend::Chat),
    ] {
        let request = ClientRequest::ResumeConversation {
            req_id: 1,
            worktree: other.id.clone(),
            kind,
            session_id: session.into(),
            name: String::new(),
        };
        let agent = agent_of(created(ask(&mut stream, request).await)).await;
        assert_eq!(agent.acp_provider.as_deref(), provider);
        assert_eq!((agent.kind, agent.backend), (kind, backend));
    }
    assert!(transcript_path(&personal, &other.path, PERSONAL).is_file());

    let mut index = store::open_writer(&paths::search_index_db()).unwrap();
    let listed = Listed {
        harness: Harness::Claude,
        key: on_disk.to_string_lossy().into_owned(),
        size: std::fs::metadata(&on_disk).unwrap().len() as i64,
        mtime: 1,
        path: on_disk,
    };
    let mut budget = u64::MAX;
    index_listed(&mut index, &[listed], &Default::default(), &mut budget).unwrap();
    drop(index);
    let resumed = berth(&["resume", ONLY_ON_DISK, "--dir", main.path.to_str().unwrap()]);
    assert!(resumed.status.success(), "{resumed:?}");
    let resumed: Value = serde_json::from_slice(&resumed.stdout).unwrap();
    let back = resumed["session"]["id"].as_str().unwrap();
    assert_back_in_profile(back, &main, &transcripts, ONLY_ON_DISK).await;

    assert!(berth(&["kill"]).status.success());
}
