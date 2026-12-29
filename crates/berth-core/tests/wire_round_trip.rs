use berth_core::acp::{
    AcpAgentConfig, AcpCommand, AcpConfigGap, AcpExtension, AcpExtensionKind, AcpExtensionScope,
    AcpHistoryRow, AcpItem, AcpItemAt, AcpSessionState, AcpTool, Applies, Attachment,
    AttachmentUpload, ChatCaps, Choice, ConfigOption, FeedbackAnswer, McpAccess, McpServer,
    OptionCategory, PromptInput, Question, QuestionForm, Questions, QueueId, QueuedPrompt, Rewind,
};
use berth_core::codec::{read_frame, write_frame};
use berth_core::{
    AgentId, Backend, ClientRequest, ContextFill, FeedbackKind, FeedbackRequest, ProjectId,
    ServerEvent, SpawnWorktree, WorktreeId,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Debug;

async fn through_codec<T: Serialize + DeserializeOwned>(value: &T) -> T {
    let mut buf = Vec::new();
    write_frame(&mut buf, value).await.unwrap();
    let mut cursor = std::io::Cursor::new(buf);
    read_frame(&mut cursor)
        .await
        .expect("frame decodes")
        .expect("one frame")
}

async fn assert_round_trips<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: T) {
    assert_eq!(through_codec(&value).await, value);
}

async fn assert_round_trips_by_debug_form<T: Serialize + DeserializeOwned + Debug>(value: T) {
    let back = through_codec(&value).await;
    assert_eq!(format!("{back:?}"), format!("{value:?}"));
}

fn agent() -> AgentId {
    AgentId("agent-1".into())
}

#[tokio::test]
async fn compact_agent_before_creation_source_keeps_its_id_and_stage() {
    let legacy = serde_json::json!([
        agent(),
        "w1",
        "review",
        berth_core::AgentStatus::Fresh,
        false,
        0,
        0,
        false,
        0,
        berth_core::AgentKind::Claude,
        Backend::Chat,
        null,
        null,
        null,
        0,
        true,
        null,
        null,
        "claude",
        null,
        null,
        null,
        null,
        "T-1",
        "review"
    ]);
    let mut wire = Vec::new();
    write_frame(&mut wire, &legacy).await.unwrap();
    let row = read_frame::<berth_core::Agent, _>(&mut wire.as_slice())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.id, agent());
    assert_eq!(row.stage.as_deref(), Some("review"));
    assert_eq!(row.creation_source, None);
}

fn choice(full: bool) -> Choice {
    Choice {
        value: "v".into(),
        name: "name".into(),
        description: full.then(|| "why".to_string()),
        efforts: if full {
            vec!["high".to_string()]
        } else {
            Vec::new()
        },
    }
}

fn attachments() -> Vec<Attachment> {
    vec![
        Attachment::Image {
            blob: "b1".into(),
            mime: "image/png".into(),
            name: "a.png".into(),
        },
        Attachment::File {
            blob: "b2".into(),
            mime: "text/plain".into(),
            name: "a.txt".into(),
        },
        Attachment::WorktreeFile {
            path: "src/main.rs".into(),
        },
    ]
}

fn rewind(full: bool) -> Rewind {
    Rewind {
        checkpoint: full.then_some(3),
        after: full.then(|| "msg".to_string()),
    }
}

fn uploads() -> Vec<AttachmentUpload> {
    vec![
        AttachmentUpload::Image {
            mime: "image/png".into(),
            name: "a.png".into(),
            data: "AAAA".into(),
        },
        AttachmentUpload::File {
            mime: "text/plain".into(),
            name: "a.txt".into(),
            text: "hi".into(),
        },
        AttachmentUpload::WorktreeFile {
            path: "src/main.rs".into(),
        },
    ]
}

fn form(full: bool) -> QuestionForm {
    QuestionForm {
        questions: vec![Question {
            id: "q1".into(),
            header: "h".into(),
            text: "t".into(),
            choices: if full { vec![choice(true)] } else { vec![] },
            multi_select: full,
            free_text_allowed: full,
            optional: full,
        }],
    }
}

fn state(full: bool) -> AcpSessionState {
    if !full {
        return AcpSessionState::default();
    }
    AcpSessionState {
        subagents: BTreeMap::from([(
            "child".into(),
            berth_core::acp::AcpSubagent {
                name: "Review".into(),
                role: Some("reviewer".into()),
                group: false,
            },
        )]),
        compacting: true,
        caps: ChatCaps {
            images: true,
            embedded_files: true,
            questions: Questions::Typed,
            mcp: McpAccess::Toggle,
            rewind: true,
            steer: true,
            terminal_view: true,
            reload: true,
            compact: true,
        },
        options: vec![ConfigOption {
            id: "model".into(),
            name: "Model".into(),
            category: OptionCategory::Model,
            current: "a".into(),
            choices: vec![choice(true), choice(false)],
            applies: Applies::NextStart,
        }],
        commands: vec![AcpCommand {
            name: "compact".into(),
            description: "d".into(),
            action: None,
            source: Some("shared".into()),
        }],
        queue: vec![QueuedPrompt {
            id: QueueId(7),
            internal_notice: false,
            prompt: PromptInput {
                text: "later".into(),
                attachments: attachments(),
            },
        }],
        mcp: vec![
            McpServer {
                name: "fs".into(),
                status: Some("ready".into()),
                error: None,
                auth_url: None,
            },
            McpServer {
                name: "git".into(),
                status: Some("failed".into()),
                error: Some("Connection closed".into()),
                auth_url: Some("https://example.com/authorize".into()),
            },
        ],
        context: Some(ContextFill {
            used: 124_000,
            size: 350_000,
            window: Some(1_000_000),
            compact_at: Some(317_000),
        }),
    }
}

fn user_items_with_some_optional_fields_set() -> Vec<AcpItem> {
    let user = |attachments: Vec<Attachment>, rewind: Option<Rewind>| AcpItem::User {
        text: "hello".into(),
        attachments,
        rewind,
    };
    vec![
        user(vec![], None),
        user(vec![], Some(rewind(true))),
        user(vec![], Some(rewind(false))),
        user(attachments(), None),
        user(attachments(), Some(rewind(true))),
    ]
}

fn all_items() -> Vec<AcpItem> {
    let mut items = user_items_with_some_optional_fields_set();
    items.push(AcpItem::Assistant { text: "a".into() });
    items.push(AcpItem::Thought { text: "t".into() });
    items.push(AcpItem::Tool(AcpTool::default()));
    items.push(AcpItem::Plan { entries: vec![] });
    items.push(AcpItem::Notice {
        text: "n".into(),
        diagnostic: None,
    });
    items
}

#[tokio::test]
async fn user_item_decodes_when_only_some_optional_fields_are_set() {
    for item in user_items_with_some_optional_fields_set() {
        assert_round_trips(item).await;
    }
}

#[tokio::test]
async fn chat_items_round_trip_inside_the_events_that_carry_them() {
    for item in all_items() {
        assert_round_trips_by_debug_form(ServerEvent::AcpItem {
            agent: agent(),
            seq: 1,
            item: Box::new(item.clone()),
        })
        .await;
    }
    let page = all_items()
        .into_iter()
        .zip(1u64..)
        .map(|(item, seq)| AcpHistoryRow {
            seq,
            item,
            detail_id: (seq % 2 == 0).then(|| "sample-revision".to_owned()),
            revision: 42,
        })
        .collect();
    assert_round_trips_by_debug_form(ServerEvent::AcpHistoryPage {
        req_id: 1,
        agent: agent(),
        items: page,
        has_older: true,
        has_newer: false,
    })
    .await;
    assert_round_trips_by_debug_form(ClientRequest::AcpHistoryPage {
        req_id: 2,
        agent: agent(),
        before: Some(12),
        after: None,
        around: None,
    })
    .await;
    assert_round_trips_by_debug_form(ServerEvent::AcpHistoryGap).await;
    let items = all_items()
        .into_iter()
        .zip(1u64..)
        .map(|(item, seq)| AcpItemAt { seq, item })
        .collect();
    assert_round_trips_by_debug_form(ServerEvent::AcpTranscript {
        req_id: 1,
        agent: agent(),
        items,
    })
    .await;
}

#[tokio::test]
async fn session_state_round_trips_full_and_minimal() {
    for full in [false, true] {
        assert_round_trips(state(full)).await;
        assert_round_trips_by_debug_form(ServerEvent::AcpSessionState {
            req_id: 1,
            agent: agent(),
            state: Box::new(state(full)),
        })
        .await;
        assert_round_trips_by_debug_form(ServerEvent::AcpSessionChanged {
            agent: agent(),
            state: Box::new(state(full)),
        })
        .await;
    }
}

#[tokio::test]
async fn prompt_attachment_and_answer_types_round_trip_full_and_minimal() {
    assert_round_trips(PromptInput::default()).await;
    assert_round_trips(PromptInput {
        text: "t".into(),
        attachments: attachments(),
    })
    .await;
    for upload in uploads() {
        assert_round_trips(upload).await;
    }
    for full in [false, true] {
        assert_round_trips(rewind(full)).await;
        assert_round_trips(form(full)).await;
        assert_round_trips(choice(full)).await;
    }
    assert_round_trips(FeedbackAnswer::Option(2)).await;
    assert_round_trips(FeedbackAnswer::Form(BTreeMap::new())).await;
    assert_round_trips(FeedbackAnswer::Form(BTreeMap::from([(
        "q1".to_string(),
        vec!["a".to_string(), "b".to_string()],
    )])))
    .await;
}

#[tokio::test]
async fn feedback_request_round_trips_with_and_without_a_form() {
    for form in [None, Some(form(false)), Some(form(true))] {
        for detail in [None, Some("d".to_string())] {
            let request = FeedbackRequest {
                kind: FeedbackKind::Question,
                title: "t".into(),
                detail: detail.clone(),
                options: vec!["yes".into()],
                always_allow: true,
                form: form.clone(),
                request_id: if detail.is_some() {
                    "fb-1".into()
                } else {
                    String::new()
                },
                pending_count: if detail.is_some() { 2 } else { 0 },
            };
            assert_round_trips(request.clone()).await;
            assert_round_trips_by_debug_form(ServerEvent::FeedbackRequestChanged {
                agent: agent(),
                request: Some(request),
            })
            .await;
        }
    }
}

#[tokio::test]
async fn organization_requests_round_trip() {
    assert_round_trips_by_debug_form(ClientRequest::GetOrg { req_id: 1 }).await;
    assert_round_trips_by_debug_form(ClientRequest::ListLocalChannels { req_id: 1 }).await;
    assert_round_trips_by_debug_form(ClientRequest::ReadLocalChannel {
        req_id: 1,
        channel: "PROJ-1".into(),
        after: 0,
    })
    .await;
}

#[tokio::test]
async fn hub_store_requests_round_trip() {
    assert_round_trips_by_debug_form(ClientRequest::SyncHubStore { req_id: 1 }).await;
    for project in [None, Some(ProjectId("p-1".into()))] {
        assert_round_trips_by_debug_form(ClientRequest::ListDefinitions { req_id: 1, project })
            .await;
    }
    for agent in [None, Some(agent())] {
        assert_round_trips_by_debug_form(ClientRequest::ApplyDefinition {
            req_id: 1,
            definition_json: "{}".into(),
            agent,
        })
        .await;
    }
    for agent in [None, Some(agent())] {
        assert_round_trips_by_debug_form(ClientRequest::DeleteDefinition {
            req_id: 1,
            scope: "org".into(),
            name: "reviewer".into(),
            agent,
        })
        .await;
    }
    for prompt in [None, Some("fix the build".to_string())] {
        assert_round_trips_by_debug_form(ClientRequest::CreateAgentFromDefinition {
            creation_source: berth_core::SessionCreationSource::Manual,
            req_id: 1,
            worktree: WorktreeId("w-1".into()),
            name: "fixer-1".into(),
            definition: "workspace:w-3f9a/pipeline-fixer".into(),
            prompt,
            auto_title: true,
        })
        .await;
    }
    for worktree in [None, Some(WorktreeId("w-1".into()))] {
        assert_round_trips_by_debug_form(ClientRequest::GetModelAccess {
            req_id: 1,
            worktree,
        })
        .await;
    }
    assert_round_trips_by_debug_form(ClientRequest::ChangeModelAccess {
        req_id: 1,
        hub: "team".into(),
        change_json: r#"{"ClearPolicy":{"scope":"org"}}"#.into(),
    })
    .await;
}

#[tokio::test]
async fn workspace_worktree_requests_round_trip() {
    assert_round_trips_by_debug_form(ClientRequest::OpenWorkspaceWorktree {
        req_id: 1,
        branch: "feat-x".into(),
        write: vec![ProjectId("p-api".into()), ProjectId("p-web".into())],
        read: vec![ProjectId("p-sdk".into())],
    })
    .await;
    assert_round_trips_by_debug_form(ClientRequest::ListWorkspaceWorktrees { req_id: 1 }).await;
    assert_round_trips_by_debug_form(ClientRequest::ListMachines { req_id: 1 }).await;
    assert_round_trips_by_debug_form(ClientRequest::PlaceAgent {
        req_id: 1,
        placement_json: "{}".into(),
    })
    .await;
    assert_round_trips_by_debug_form(ClientRequest::ChangeMachine {
        req_id: 1,
        change_json: "{}".into(),
    })
    .await;
    assert_round_trips_by_debug_form(ClientRequest::SetWorkspaceWorktreeEntry {
        req_id: 1,
        agent: Some(AgentId("a-1".into())),
        workspace_worktree: None,
        project: "sdk".into(),
        write: true,
    })
    .await;
    assert_round_trips_by_debug_form(ClientRequest::RefreshWorkspaceWorktree {
        req_id: 1,
        agent: None,
        workspace_worktree: Some("ww-1".into()),
    })
    .await;
    for agent in [None, Some(AgentId("a-1".into()))] {
        assert_round_trips_by_debug_form(ClientRequest::GetUsage { req_id: 1, agent }).await;
    }
    assert_round_trips_by_debug_form(ClientRequest::GetModelUsage {
        req_id: 1,
        hub: "team".into(),
        group: Some("rule".into()),
        from_ms: Some(1_700_000_000_000),
    })
    .await;
}

#[tokio::test]
async fn rule_edit_requests_round_trip() {
    assert_round_trips_by_debug_form(ClientRequest::CheckRule {
        req_id: 1,
        rule_json: "{}".into(),
    })
    .await;
    for (id, base) in [
        (None, None),
        (Some("r-1".to_string()), Some("v-1".to_string())),
    ] {
        assert_round_trips_by_debug_form(ClientRequest::PublishRule {
            req_id: 1,
            hub: "personal".into(),
            id,
            base,
            rule_json: "{}".into(),
        })
        .await;
    }
    assert_round_trips_by_debug_form(ClientRequest::SetRuleStatus {
        req_id: 1,
        hub: "team".into(),
        id: "r-1".into(),
        enabled: false,
    })
    .await;
    assert_round_trips_by_debug_form(ClientRequest::AnswerRuleApproval {
        req_id: 1,
        hub: "personal".into(),
        rule: "r-1".into(),
        allow: true,
    })
    .await;
}

#[tokio::test]
async fn hub_store_git_requests_round_trip() {
    assert_round_trips_by_debug_form(ClientRequest::HubStores { req_id: 1 }).await;
    for agent in [None, Some(agent())] {
        assert_round_trips_by_debug_form(ClientRequest::StoreCredential {
            req_id: 1,
            url: "https://hub.example.com/store/org.git".into(),
            agent,
        })
        .await;
    }
}

#[tokio::test]
async fn rule_stream_events_round_trip() {
    assert_round_trips_by_debug_form(ServerEvent::RuleRun {
        hub: "personal".into(),
        rule: "r-1".into(),
        run_json: "{}".into(),
    })
    .await;
    assert_round_trips_by_debug_form(ServerEvent::RulesChanged {
        hub: "team".into(),
        rule: "r-1".into(),
    })
    .await;
    assert_round_trips_by_debug_form(ServerEvent::AppsChanged {
        name: "board".into(),
    })
    .await;
}

#[tokio::test]
async fn client_requests_for_chats_round_trip_full_and_minimal() {
    for attachments in [vec![], uploads()] {
        assert_round_trips_by_debug_form(ClientRequest::AcpPrompt {
            req_id: 1,
            agent: agent(),
            text: "t".into(),
            attachments,
        })
        .await;
    }
    for answer in [
        FeedbackAnswer::Option(1),
        FeedbackAnswer::Form(BTreeMap::new()),
    ] {
        for request_id in [None, Some("fb-1".into())] {
            assert_round_trips_by_debug_form(ClientRequest::AnswerFeedback {
                req_id: 1,
                agent: agent(),
                answer: answer.clone(),
                request_id,
            })
            .await;
        }
    }
    assert_round_trips_by_debug_form(ClientRequest::AcpGetExtensions {
        req_id: 1,
        agent: agent(),
    })
    .await;
    assert_round_trips_by_debug_form(ClientRequest::AcpSetExtension {
        req_id: 2,
        agent: agent(),
        id: "review".into(),
        kind: AcpExtensionKind::Skill,
        enabled: true,
    })
    .await;
    assert_round_trips_by_debug_form(ClientRequest::AcpGetConfig {
        req_id: 3,
        agent: agent(),
    })
    .await;
    assert_round_trips_by_debug_form(ServerEvent::AcpExtensions {
        req_id: 1,
        extensions: vec![AcpExtension {
            id: "review".into(),
            name: "review".into(),
            description: "Review code".into(),
            kind: AcpExtensionKind::Skill,
            scope: AcpExtensionScope::Project,
            enabled: true,
            writable: false,
            path: Some("/repo/.claude/skills/review/SKILL.md".into()),
            unavailable_reason: Some("Conflicts with command /review".into()),
            conflict_command: Some("/review".into()),
        }],
    })
    .await;
    assert_round_trips_by_debug_form(ServerEvent::AcpConfig {
        req_id: 3,
        config: AcpAgentConfig {
            provider: "claude".into(),
            options: state(true).options,
            gaps: vec![AcpConfigGap {
                setting: "auto_memory".into(),
                reason: "Managed in settings.json".into(),
            }],
        },
    })
    .await;
    for backend in [None, Some(Backend::Chat), Some(Backend::Terminal)] {
        assert_round_trips_by_debug_form(ClientRequest::CreateAgent {
            creation_source: berth_core::SessionCreationSource::Manual,
            req_id: 1,
            worktree: WorktreeId("wt-1".into()),
            name: "a".into(),
            kind: berth_core::AgentKind::Claude,
            model: None,
            effort: None,
            auto_title: true,
            starting_prompt: None,
            access: None,
            backend,
        })
        .await;
    }
    for backend in [Backend::Chat, Backend::Terminal] {
        assert_round_trips_by_debug_form(ClientRequest::SetAgentBackend {
            req_id: 1,
            id: agent(),
            backend,
        })
        .await;
    }
    for worktree in [
        None,
        Some(SpawnWorktree {
            branch: "b".into(),
            base: None,
        }),
        Some(SpawnWorktree {
            branch: "b".into(),
            base: Some("main".into()),
        }),
    ] {
        assert_round_trips_by_debug_form(ClientRequest::SpawnSiblingChat {
            req_id: 1,
            id: agent(),
            provider: "claude-profile-01arz3ndektsv4rrffq69g5fav".into(),
            starting_prompt: "p".into(),
            worktree: worktree.clone(),
        })
        .await;
        assert_round_trips_by_debug_form(ClientRequest::SpawnSiblingAgent {
            req_id: 1,
            id: agent(),
            kind: None,
            starting_prompt: "p".into(),
            worktree,
        })
        .await;
    }
    assert_round_trips_by_debug_form(ClientRequest::InspectSession {
        req_id: 1,
        id: agent(),
    })
    .await;
    assert_round_trips_by_debug_form(ClientRequest::QueueAcpPrompt {
        req_id: 2,
        agent: agent(),
        text: "follow up".into(),
    })
    .await;
}
