use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::merge_watch::MergeRequestRef;
use crate::notice::{Observed, Subject};
use crate::{PromptTrigger, WorktreeId};

pub const EVENT_VERSION: u16 = 1;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Source {
    pub watcher: String,
    pub instance: String,
}

impl Source {
    pub fn new(watcher: impl Into<String>, instance: impl Into<String>) -> Self {
        Self {
            watcher: watcher.into(),
            instance: instance.into(),
        }
    }
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.instance.is_empty() {
            f.write_str(&self.watcher)
        } else {
            write!(f, "{}:{}", self.watcher, self.instance)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub v: u16,
    pub id: String,
    pub source: Source,
    pub at_ms: i64,
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "payload")]
#[non_exhaustive]
pub enum EventKind {
    #[serde(rename = "schedule.due")]
    ScheduleDue(ScheduleDue),
    #[serde(rename = "webhook.called")]
    WebhookCalled(WebhookCalled),
    #[serde(rename = "messenger.message")]
    MessengerMessage(MessengerMessage),
    #[serde(rename = "hub.mention")]
    HubMention(HubMention),
    #[serde(rename = "forge.pipeline_failed")]
    ForgePipelineFailed(PipelineFailed),
    #[serde(rename = "forge.thread_opened")]
    ForgeThreadOpened(ThreadOpened),
    #[serde(rename = "forge.conflicts")]
    ForgeConflicts(Conflicts),
    #[serde(rename = "forge.merged")]
    ForgeMerged(Merged),
    #[serde(rename = "forge.returned")]
    ForgeReturned(Returned),
    #[serde(rename = "forge.review_requested")]
    ForgeReviewRequested(ReviewRequested),
    #[serde(rename = "forge.merge_request_merged")]
    ForgeMergeRequestMerged(MergeRequestMerged),
    #[serde(rename = "notice.observed")]
    NoticeObserved(NoticeObserved),
    #[serde(rename = "app.called")]
    AppCalled(AppCalled),
    #[serde(rename = "tracker.issue_taken")]
    TrackerIssueTaken(TrackerChange),
    #[serde(rename = "tracker.issue_offered")]
    TrackerIssueOffered(TrackerChange),
    #[serde(rename = "tracker.issue_closed")]
    TrackerIssueClosed(TrackerChange),
    #[serde(rename = "tracker.issue_released")]
    TrackerIssueReleased(TrackerChange),
    #[serde(rename = "tracker.issue_edited")]
    TrackerIssueEdited(TrackerChange),
    #[serde(rename = "tracker.issue_commented")]
    TrackerIssueCommented(TrackerChange),
    #[serde(rename = "work_item.answered")]
    WorkItemAnswered(WorkItemAnswered),
    #[serde(rename = "work_item.entered")]
    WorkItemEntered(WorkItemEntered),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleDue {
    pub trigger: PromptTrigger,
    pub run_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookCalled {
    pub trigger: PromptTrigger,
    pub delivery: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessengerMessage {
    pub message_id: i64,
    pub date: i64,
    pub from: Option<i64>,
    pub from_bot: bool,
    pub chat_id: i64,
    pub chat_username: Option<String>,
    pub reply_to_bot: Option<i64>,
    pub body: MessageBody,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MessageBody {
    Text(String),
    Voice { file_id: String, seconds: u64 },
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubMention {
    pub hub: String,
    pub mention: MentionFacts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionFacts {
    pub event: HubMessage,
    pub agent: String,
    pub agent_name: String,
    pub from_owner: bool,
    pub chain: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubMessage {
    pub seq: i64,
    pub kind: u32,
    pub author: String,
    pub author_name: String,
    pub author_kind: String,
    pub channel: String,
    pub tags: Vec<Vec<String>>,
    pub content: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineFailed {
    pub merge_request: MergeRequestRef,
    pub label: String,
    pub pipeline: String,
    pub failed_jobs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadOpened {
    pub merge_request: MergeRequestRef,
    pub label: String,
    pub thread: String,
    pub author: String,
    pub body: String,
    pub path: Option<String>,
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflicts {
    pub merge_request: MergeRequestRef,
    pub label: String,
    pub target_branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Merged {
    pub worktree: WorktreeId,
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Returned {
    pub merge_request: MergeRequestRef,
    pub label: String,
    pub review: String,
    pub author: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_item: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewRequested {
    pub merge_request: MergeRequestRef,
    pub label: String,
    pub title: String,
    pub author: String,
    pub url: String,
    pub head: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeRequestMerged {
    pub merge_request: MergeRequestRef,
    pub label: String,
    pub source_branch: String,
    pub target_branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_item: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoticeObserved {
    pub observed: Vec<Observed>,
    pub subjects: Vec<Subject>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppCalled {
    pub app: String,
    pub action: String,
    pub data: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerChange {
    pub workspace: String,
    pub issue: crate::tracker::TrackerIssue,
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<crate::tracker::TrackerComment>,
    #[serde(default)]
    pub allowed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkItemAnswered {
    pub work_item: String,
    pub approved: bool,
    #[serde(default)]
    pub rejected: bool,
    pub source: String,
    pub text: String,
    pub answers: Vec<CardAnswer>,
    pub overrides: Vec<CardOverride>,
    #[serde(default)]
    pub plan: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub reports: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkItemEntered {
    pub work_item: String,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub reports: serde_json::Value,
    #[serde(default)]
    pub answer: serde_json::Value,
    #[serde(default)]
    pub moves: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardAnswer {
    pub n: usize,
    pub question: String,
    pub answer: String,
    pub recommended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardOverride {
    pub n: usize,
    pub decision: String,
    pub to: String,
}

pub const EVENT_KINDS: [&str; 21] = [
    "schedule.due",
    "webhook.called",
    "messenger.message",
    "hub.mention",
    "forge.pipeline_failed",
    "forge.thread_opened",
    "forge.conflicts",
    "forge.merged",
    "forge.returned",
    "forge.review_requested",
    "forge.merge_request_merged",
    "notice.observed",
    "app.called",
    "tracker.issue_taken",
    "tracker.issue_offered",
    "tracker.issue_closed",
    "tracker.issue_released",
    "tracker.issue_edited",
    "tracker.issue_commented",
    "work_item.answered",
    "work_item.entered",
];

impl EventKind {
    pub fn name(&self) -> &'static str {
        match self {
            EventKind::ScheduleDue(_) => "schedule.due",
            EventKind::WebhookCalled(_) => "webhook.called",
            EventKind::MessengerMessage(_) => "messenger.message",
            EventKind::HubMention(_) => "hub.mention",
            EventKind::ForgePipelineFailed(_) => "forge.pipeline_failed",
            EventKind::ForgeThreadOpened(_) => "forge.thread_opened",
            EventKind::ForgeConflicts(_) => "forge.conflicts",
            EventKind::ForgeMerged(_) => "forge.merged",
            EventKind::ForgeReturned(_) => "forge.returned",
            EventKind::ForgeReviewRequested(_) => "forge.review_requested",
            EventKind::ForgeMergeRequestMerged(_) => "forge.merge_request_merged",
            EventKind::NoticeObserved(_) => "notice.observed",
            EventKind::AppCalled(_) => "app.called",
            EventKind::TrackerIssueTaken(_) => "tracker.issue_taken",
            EventKind::TrackerIssueOffered(_) => "tracker.issue_offered",
            EventKind::TrackerIssueClosed(_) => "tracker.issue_closed",
            EventKind::TrackerIssueReleased(_) => "tracker.issue_released",
            EventKind::TrackerIssueEdited(_) => "tracker.issue_edited",
            EventKind::TrackerIssueCommented(_) => "tracker.issue_commented",
            EventKind::WorkItemAnswered(_) => "work_item.answered",
            EventKind::WorkItemEntered(_) => "work_item.entered",
        }
    }
}

pub trait Dispatch: Send + Sync {
    fn dispatch(&self, event: Event) -> BoxFuture<'_, ()>;
}

#[derive(Clone)]
pub struct Emitter {
    source: Source,
    to: Arc<dyn Dispatch>,
}

impl Emitter {
    pub fn new(source: Source, to: Arc<dyn Dispatch>) -> Self {
        Self { source, to }
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    pub async fn emit(&self, id: impl Into<String>, at_ms: i64, kind: EventKind) {
        self.to
            .dispatch(Event {
                v: EVENT_VERSION,
                id: id.into(),
                source: self.source.clone(),
                at_ms,
                kind,
            })
            .await
    }
}

pub trait Watcher: Send + 'static {
    fn source(&self) -> Source;
    fn run(self: Box<Self>, emit: Emitter) -> BoxFuture<'static, ()>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notice::Fact;
    use crate::{AgentKind, TriggerId, TriggerTarget, TriggerWhen};

    fn events() -> Vec<Event> {
        let trigger = PromptTrigger {
            id: TriggerId("t1".into()),
            name: "nightly".into(),
            when: TriggerWhen::At {
                run_at: 5,
                repeat_secs: None,
            },
            target: TriggerTarget::NewAgent {
                worktree: WorktreeId("w".into()),
                kind: AgentKind::Claude,
            },
            prompt: "run the checks".into(),
            last_fired_at: None,
        };
        let merge_request = MergeRequestRef {
            connector: "gitlab".into(),
            project: "g/p".into(),
            number: 7,
        };
        [
            EventKind::ScheduleDue(ScheduleDue {
                trigger: trigger.clone(),
                run_at: 5,
            }),
            EventKind::WebhookCalled(WebhookCalled {
                trigger,
                delivery: Some("d1".into()),
            }),
            EventKind::MessengerMessage(MessengerMessage {
                message_id: 11,
                date: 3,
                from: Some(1001),
                from_bot: false,
                chat_id: 1001,
                chat_username: None,
                reply_to_bot: Some(10),
                body: MessageBody::Voice {
                    file_id: "f".into(),
                    seconds: 4,
                },
            }),
            EventKind::MessengerMessage(MessengerMessage {
                message_id: 12,
                date: 3,
                from: None,
                from_bot: true,
                chat_id: -5,
                chat_username: Some("team".into()),
                reply_to_bot: None,
                body: MessageBody::Other,
            }),
            EventKind::HubMention(HubMention {
                hub: "embedded".into(),
                mention: MentionFacts {
                    event: HubMessage {
                        seq: 3,
                        kind: 1,
                        author: "m-ann".into(),
                        author_name: "ann".into(),
                        author_kind: "person".into(),
                        channel: "PROJ-1".into(),
                        tags: vec![vec!["p".into(), "a-1".into()]],
                        content: "@agent-1 hi".into(),
                        created_at: 2,
                    },
                    agent: "a-1".into(),
                    agent_name: "agent-1".into(),
                    from_owner: true,
                    chain: 0,
                },
            }),
            EventKind::ForgePipelineFailed(PipelineFailed {
                merge_request: merge_request.clone(),
                label: "!7".into(),
                pipeline: "41".into(),
                failed_jobs: vec!["test".into()],
            }),
            EventKind::ForgeThreadOpened(ThreadOpened {
                merge_request: merge_request.clone(),
                label: "!7".into(),
                thread: "th".into(),
                author: "ann".into(),
                body: "why".into(),
                path: Some("src/a.rs".into()),
                line: None,
            }),
            EventKind::ForgeConflicts(Conflicts {
                merge_request,
                label: "!7".into(),
                target_branch: "main".into(),
            }),
            EventKind::ForgeMerged(Merged {
                worktree: WorktreeId("w".into()),
                branch: "feat".into(),
            }),
            EventKind::NoticeObserved(NoticeObserved {
                observed: vec![Observed {
                    object: "mr:gitlab/g/p/7".into(),
                    draft: false,
                    facts: vec![
                        Fact::Held {
                            signal: "reviewRequested".into(),
                        },
                        Fact::Messages {
                            signal: "ownMrDiscussion".into(),
                            count: 2,
                        },
                    ],
                }],
                subjects: vec![Subject {
                    object: "mr:gitlab/g/p/7".into(),
                    label: "!7".into(),
                    title: "Fix".into(),
                    url: "https://gitlab.example/g/p/-/merge_requests/7".into(),
                }],
            }),
        ]
        .into_iter()
        .map(|kind| Event {
            v: EVENT_VERSION,
            id: format!("x:{}", kind.name()),
            source: Source::new("test", "one"),
            at_ms: 9,
            kind,
        })
        .collect()
    }

    #[tokio::test]
    async fn every_event_kind_round_trips_through_json_and_the_codec() {
        for event in events() {
            let json = serde_json::to_value(&event).unwrap();
            assert_eq!(json["kind"]["kind"], event.kind.name());
            assert_eq!(serde_json::from_value::<Event>(json).unwrap(), event);

            let mut buf = Vec::new();
            crate::codec::write_frame(&mut buf, &event).await.unwrap();
            let mut cursor = std::io::Cursor::new(buf);
            let back: Option<Event> = crate::codec::read_frame(&mut cursor).await.unwrap();
            assert_eq!(back, Some(event));
        }
    }
}
