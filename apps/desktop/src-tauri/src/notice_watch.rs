use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use berth_core::notice::channel as channel_notice;
use berth_core::notice::forge::{self as forge_notice, InboxFacts};
use berth_core::notice::task as task_notice;
use berth_core::notice::{kind as signal_kind, Gate, Notice, Subject};
use berth_core::watcher::{
    BoxFuture, Dispatch, Emitter, Event, EventKind, NoticeObserved, Source, Watcher,
};
use berth_core::{ChannelSummary, ClientRequest};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter as _};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

use crate::berth::{self, Berth, WatchEvent};
use crate::connectors::jira::{self, JiraIssueSummary};
use crate::connectors::types::{Kind, Reason};
use crate::connectors::{forge, Connectors};
use crate::settings;
use crate::sink::Sink;

const RAISED_EVENT: &str = "notice://raised";
const FORGE_POLL: Duration = Duration::from_secs(120);
const FLUSH: Duration = Duration::from_secs(15);
const FORGE_INBOX: &str = "forge-inbox";
const CHANNEL_POLL: Duration = Duration::from_secs(30);
const CHANNELS: &str = "channels";
const TASK_POLL: Duration = Duration::from_secs(120);
const TASKS: &str = "tasks";
const TASK_JQL: &str = "assignee = currentUser() AND resolution = Unresolved ORDER BY updated DESC";

#[derive(Clone, Serialize)]
struct Raised {
    key: String,
    source: &'static str,
    kinds: Vec<String>,
    label: String,
    title: String,
    url: String,
    detail: String,
    count: u64,
}

struct Forward(UnboundedSender<Event>);

impl Dispatch for Forward {
    fn dispatch(&self, event: Event) -> BoxFuture<'_, ()> {
        let _ = self.0.send(event);
        Box::pin(async {})
    }
}

struct ForgeInbox {
    connectors: Arc<Connectors>,
}

impl Watcher for ForgeInbox {
    fn source(&self) -> Source {
        Source::new(FORGE_INBOX, "")
    }

    fn run(self: Box<Self>, emit: Emitter) -> BoxFuture<'static, ()> {
        Box::pin(poll_forge(self.connectors, emit))
    }
}

struct Tasks {
    connectors: Arc<Connectors>,
}

impl Watcher for Tasks {
    fn source(&self) -> Source {
        Source::new(TASKS, "")
    }

    fn run(self: Box<Self>, emit: Emitter) -> BoxFuture<'static, ()> {
        Box::pin(poll_tasks(self.connectors, emit))
    }
}

struct Channels;

impl Watcher for Channels {
    fn source(&self) -> Source {
        Source::new(CHANNELS, "")
    }

    fn run(self: Box<Self>, emit: Emitter) -> BoxFuture<'static, ()> {
        Box::pin(poll_channels(emit))
    }
}

struct Discard;

impl Sink<WatchEvent> for Discard {
    fn send(&self, _event: WatchEvent) -> bool {
        true
    }
}

struct Track {
    gate: Gate,
    subjects: BTreeMap<String, Subject>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn read_kinds() -> impl Fn(&str) -> bool {
    let value: Value = serde_json::from_str(&settings::settings_text()).unwrap_or(Value::Null);
    move |signal: &str| {
        value
            .get(format!("notifications.{}", signal_kind(signal)))
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }
}

fn served(watcher: &str) -> (&'static str, &'static [&'static str]) {
    match watcher {
        FORGE_INBOX => ("forge", &forge_notice::KINDS),
        CHANNELS => ("channel", &channel_notice::KINDS),
        TASKS => ("task", &task_notice::KINDS),
        _ => ("", &[]),
    }
}

pub async fn run(app: AppHandle, connectors: Arc<Connectors>) {
    let (events_tx, mut events) = unbounded_channel();
    let forward = Arc::new(Forward(events_tx));
    let watchers: [Box<dyn Watcher>; 3] = [
        Box::new(ForgeInbox {
            connectors: connectors.clone(),
        }),
        Box::new(Tasks { connectors }),
        Box::new(Channels),
    ];
    for watcher in watchers {
        let emit = Emitter::new(watcher.source(), forward.clone());
        tauri::async_runtime::spawn(watcher.run(emit));
    }
    let mut tracks: BTreeMap<String, Track> = BTreeMap::new();
    let mut flush = tokio::time::interval(FLUSH);
    loop {
        let observed = tokio::select! {
            event = events.recv() => {
                let Some(event) = event else { return };
                let EventKind::NoticeObserved(observed) = event.kind else { continue };
                Some((event.source.watcher, event.at_ms, observed))
            }
            _ = flush.tick() => None,
        };
        let on = read_kinds();
        tracks.retain(|watcher, _| served(watcher).1.iter().any(|kind| on(kind)));
        let now = now_ms();
        let mut raised = Vec::new();
        if let Some((watcher, at_ms, observed)) = observed {
            if served(&watcher).1.iter().any(|kind| on(kind)) {
                let track = tracks.entry(watcher.clone()).or_insert_with(|| Track {
                    gate: Gate::default(),
                    subjects: BTreeMap::new(),
                });
                track.subjects = observed
                    .subjects
                    .into_iter()
                    .map(|subject| (subject.object.clone(), subject))
                    .collect();
                let notices = track.gate.poll(at_ms, Some(&observed.observed));
                raised.extend(notices.into_iter().map(|notice| (watcher.clone(), notice)));
            }
        }
        for (watcher, track) in &mut tracks {
            let notices = track.gate.poll(now, None);
            raised.extend(notices.into_iter().map(|notice| (watcher.clone(), notice)));
        }
        for (watcher, notice) in raised {
            let Some(track) = tracks.get(&watcher) else {
                continue;
            };
            if let Some(raised) = to_raised(served(&watcher).0, &track.subjects, notice, &on) {
                let _ = app.emit(RAISED_EVENT, raised);
            }
        }
        let waiting: usize = tracks
            .iter()
            .filter(|(watcher, _)| watcher.as_str() != TASKS)
            .map(|(_, track)| track.gate.waiting(&on))
            .sum();
        crate::tray::tray_notices(&app, u32::try_from(waiting).unwrap_or(u32::MAX));
    }
}

fn to_raised(
    source: &'static str,
    subjects: &BTreeMap<String, Subject>,
    notice: Notice,
    on: &impl Fn(&str) -> bool,
) -> Option<Raised> {
    let signals: Vec<String> = notice.signals.into_iter().filter(|kind| on(kind)).collect();
    let mut kinds: Vec<String> = signals
        .iter()
        .map(|signal| signal_kind(signal).to_string())
        .collect();
    kinds.dedup();
    if kinds.is_empty() {
        return None;
    }
    let detail = signals
        .iter()
        .find_map(|signal| signal.split_once(':').map(|(_, detail)| detail.to_string()))
        .unwrap_or_default();
    let subject = subjects.get(&notice.object);
    Some(Raised {
        source,
        kinds,
        label: subject.map(|s| s.label.clone()).unwrap_or_default(),
        title: subject.map(|s| s.title.clone()).unwrap_or_default(),
        url: subject.map(|s| s.url.clone()).unwrap_or_default(),
        detail,
        count: notice.count,
        key: notice.object,
    })
}

async fn poll_forge(connectors: Arc<Connectors>, emit: Emitter) {
    let mut tick = tokio::time::interval(FORGE_POLL);
    loop {
        tick.tick().await;
        let on = read_kinds();
        if !forge_notice::KINDS.iter().any(|kind| on(kind)) {
            continue;
        }
        let Ok(inbox) = forge::forge_inbox(&connectors).await else {
            continue;
        };
        if !inbox.errors.is_empty() {
            continue;
        }
        let mut facts = Vec::new();
        let mut subjects = Vec::new();
        let mut seen = BTreeSet::new();
        for item in inbox.items {
            let summary = item.summary;
            let object = forge_notice::object(&summary.connector, &summary.project, summary.number);
            if !seen.insert(object.clone()) {
                continue;
            }
            let mark = if summary.url.contains("/merge_requests/") {
                '!'
            } else {
                '#'
            };
            facts.push(InboxFacts {
                draft: summary.draft,
                author: item.reasons.contains(&Reason::Author),
                reviewer: item.reasons.contains(&Reason::Reviewer),
                assignee: item.reasons.contains(&Reason::Assignee),
                unresolved_threads: summary.unresolved_threads,
                changes_requested: summary.changes_requested,
                connector: summary.connector,
                project: summary.project,
                number: summary.number,
            });
            subjects.push(Subject {
                object,
                label: format!("{mark}{}", summary.number),
                title: summary.title,
                url: summary.url,
            });
        }
        let observed = forge_notice::observed(&facts);
        let at_ms = now_ms();
        emit.emit(
            format!("{FORGE_INBOX}:{at_ms}"),
            at_ms,
            EventKind::NoticeObserved(NoticeObserved { observed, subjects }),
        )
        .await;
    }
}

async fn poll_tasks(connectors: Arc<Connectors>, emit: Emitter) {
    let mut tick = tokio::time::interval(TASK_POLL);
    loop {
        tick.tick().await;
        let on = read_kinds();
        if !task_notice::KINDS.iter().any(|kind| on(kind)) {
            continue;
        }
        let Some(issues) = search_tasks(&connectors, on(task_notice::TASK_MENTION)).await else {
            continue;
        };
        let mut observed = Vec::new();
        let mut subjects = Vec::new();
        for (issue, mentions) in issues {
            let object = task_notice::object(&issue.connector, &issue.key);
            observed.push(match mentions {
                Some(count) => task_notice::mentioned(object.clone(), count),
                None => task_notice::assigned(object.clone(), &issue.status),
            });
            subjects.push(Subject {
                object,
                label: issue.key,
                title: issue.summary,
                url: issue.url,
            });
        }
        let at_ms = now_ms();
        emit.emit(
            format!("{TASKS}:{at_ms}"),
            at_ms,
            EventKind::NoticeObserved(NoticeObserved { observed, subjects }),
        )
        .await;
    }
}

async fn search_tasks(
    connectors: &Connectors,
    mentions: bool,
) -> Option<Vec<(JiraIssueSummary, Option<u64>)>> {
    let mut issues = Vec::new();
    for record in connectors.records() {
        if record.kind != Kind::Jira {
            continue;
        }
        let found = jira::jira_search(
            connectors,
            record.id.clone(),
            TASK_JQL.to_string(),
            None,
            Some(100),
        )
        .await
        .ok()?;
        issues.extend(found.issues.into_iter().map(|issue| (issue, None)));
        if mentions {
            let found = jira::mentions(connectors, record.id).await.ok()?;
            issues.extend(found.into_iter().map(|(issue, count)| (issue, Some(count))));
        }
    }
    Some(issues)
}

async fn poll_channels(emit: Emitter) {
    let berth = Berth::spawn();
    berth::berth_watch(&berth, Box::new(Discard));
    let mut tick = tokio::time::interval(CHANNEL_POLL);
    loop {
        tick.tick().await;
        let on = read_kinds();
        if !channel_notice::KINDS.iter().any(|kind| on(kind)) {
            continue;
        }
        let Some(channels) = list_channels(&berth).await else {
            continue;
        };
        let subjects = channels
            .iter()
            .map(|channel| Subject {
                object: channel_notice::object(&channel.key),
                label: format!("#{}", channel.key),
                title: channel.key.clone(),
                url: String::new(),
            })
            .collect();
        let observed = channel_notice::observed(&channels);
        let at_ms = now_ms();
        emit.emit(
            format!("{CHANNELS}:{at_ms}"),
            at_ms,
            EventKind::NoticeObserved(NoticeObserved { observed, subjects }),
        )
        .await;
    }
}

async fn list_channels(berth: &Berth) -> Option<Vec<ChannelSummary>> {
    let request = serde_json::to_value(ClientRequest::ListChannels { req_id: 0 }).ok()?;
    let reply = berth::berth_call(berth, request).await.ok()?;
    serde_json::from_value(reply.pointer("/Channels/channels")?.clone()).ok()
}
