use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use berth_core::codec::{read_frame, write_frame};
use berth_core::transport::{self, Stream};
use berth_core::{
    Agent, AgentId, AgentKind, AgentStatus, ArchivedExternalSession, ClientRequest, Entity,
    EntityId, FeedbackRequest, Project, ServerEvent, SessionRef, TerminalTab, Workspace,
    WorkspaceId, Worktree, WorktreeId, PROTOCOL_VERSION,
};
use serde::Serialize;
use tokio::io::{BufReader, BufWriter, ReadHalf, WriteHalf};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;
use tokio::task::AbortHandle;

use crate::sink::BoxSink;

const OFFLINE_RETRY: Duration = Duration::from_secs(1);
const FLAPPING_WINDOW: Duration = Duration::from_secs(1);
const INCOMPATIBLE_RETRY: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

type CallResult = Result<serde_json::Value, String>;

static DAEMON_PROTOCOL: AtomicU32 = AtomicU32::new(0);

#[cfg(feature = "desktop")]
async fn update_older_daemon() -> Result<(), String> {
    if crate::platform::RELEASE_UPDATE {
        crate::release_update::daemon_update().await
    } else {
        crate::working_copy::app_daemon_update().await
    }
}

#[cfg(not(feature = "desktop"))]
async fn update_older_daemon() -> Result<(), String> {
    Err(crate::platform::unsupported())
}

pub fn daemon_protocol() -> Option<u32> {
    Some(DAEMON_PROTOCOL.load(Ordering::Relaxed)).filter(|version| *version != 0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    Connecting,
    Connected,
    Offline,
    Incompatible,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WatchEvent {
    Connection {
        state: ConnectionState,
        message: Option<String>,
    },
    Snapshot {
        workspaces: Vec<Workspace>,
        active_workspace: WorkspaceId,
        projects: Vec<Project>,
        worktrees: Vec<Worktree>,
        agents: Vec<Agent>,
        terminals: Vec<TerminalTab>,
        archived_external: Vec<ArchivedExternalSession>,
    },
    Upserted {
        entity: Entity,
    },
    ExternalArchived {
        session: ArchivedExternalSession,
    },
    ExternalUnarchived {
        kind: AgentKind,
        session_id: String,
    },
    Removed {
        id: EntityId,
    },
    Spawned {
        agent: AgentId,
        spawned_by: AgentId,
    },
    Status {
        agent: AgentId,
        status: AgentStatus,
        changed_at: i64,
        unseen: bool,
    },
    FeedbackRequest {
        agent: AgentId,
        request: Option<FeedbackRequest>,
    },
    TaskNote {
        worktree: WorktreeId,
        text: String,
    },
    AcpItem {
        agent: AgentId,
        seq: u64,
        item: Box<berth_core::acp::AcpItem>,
    },
    AcpTruncated {
        agent: AgentId,
        from_seq: u64,
    },
    AcpQueueCleared {
        agent: AgentId,
        texts: Vec<String>,
    },
    AcpSession {
        agent: AgentId,
        state: Box<berth_core::acp::AcpSessionState>,
    },
    ChannelAppended {
        channel: String,
        seq: i64,
    },
    HubChanged,
    RuleRun {
        hub: String,
        rule: String,
        run_json: String,
    },
    RulesChanged {
        hub: String,
        rule: String,
    },
    AppsChanged {
        name: String,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionEvent {
    Reset { data: String },
    Output { data: String },
    Exited { exit_code: Option<i32> },
}

pub struct Berth(UnboundedSender<Msg>);

impl Berth {
    pub fn spawn() -> Self {
        Self::start(false)
    }

    pub fn spawn_starting_daemon() -> Self {
        Self::start(true)
    }

    fn start(autostart: bool) -> Self {
        let (tx, rx) = unbounded_channel();
        tokio::spawn(Actor::new(tx.clone(), autostart).run(rx));
        Self(tx)
    }

    fn send(&self, command: Command) {
        let _ = self.0.send(Msg::Command(command));
    }
}

impl Drop for Berth {
    fn drop(&mut self) {
        let _ = self.0.send(Msg::Stop);
    }
}

pub fn berth_watch(berth: &Berth, on_event: BoxSink<WatchEvent>) {
    berth.send(Command::Watch(on_event));
}

pub fn berth_attach(
    berth: &Berth,
    session: SessionRef,
    cols: u16,
    rows: u16,
    on_event: BoxSink<SessionEvent>,
) {
    berth.send(Command::Attach {
        session,
        cols,
        rows,
        channel: on_event,
    });
}

pub fn berth_input(berth: &Berth, session: SessionRef, data: String) {
    berth.send(Command::Input {
        session,
        data: data.into_bytes(),
    });
}

pub fn berth_resize(berth: &Berth, session: SessionRef, cols: u16, rows: u16) {
    berth.send(Command::Resize {
        session,
        cols,
        rows,
    });
}

pub fn berth_detach(berth: &Berth, session: SessionRef) {
    berth.send(Command::Detach { session });
}

pub fn berth_mark_seen(berth: &Berth, agent: AgentId) {
    berth.send(Command::MarkSeen { agent });
}

pub fn berth_prewarm(
    berth: &Berth,
    worktree: WorktreeId,
    kind: AgentKind,
    model: Option<String>,
    effort: Option<String>,
) {
    berth.send(Command::Prewarm(ClientRequest::PrewarmAgent {
        worktree,
        kind,
        model,
        effort,
    }));
}

pub async fn berth_call(berth: &Berth, mut request: serde_json::Value) -> CallResult {
    if let Some(serde_json::Value::Object(fields)) = request
        .as_object_mut()
        .and_then(|tagged| tagged.values_mut().next())
    {
        fields.entry("req_id").or_insert(serde_json::Value::from(0));
    }
    let request: ClientRequest = serde_json::from_value(request)
        .map_err(|error| crate::host_text!("badBerthRequest", error = error))?;
    let (reply, answer) = oneshot::channel();
    berth.send(Command::Call { request, reply });
    answer
        .await
        .unwrap_or_else(|_| Err(crate::host_text!("berthConnectionLost")))
}

enum Msg {
    Command(Command),
    Link { epoch: u64, event: LinkEvent },
    CallTimedOut(u64),
    Stop,
}

enum Command {
    Watch(BoxSink<WatchEvent>),
    Attach {
        session: SessionRef,
        cols: u16,
        rows: u16,
        channel: BoxSink<SessionEvent>,
    },
    Input {
        session: SessionRef,
        data: Vec<u8>,
    },
    Resize {
        session: SessionRef,
        cols: u16,
        rows: u16,
    },
    Detach {
        session: SessionRef,
    },
    MarkSeen {
        agent: AgentId,
    },
    Prewarm(ClientRequest),
    Call {
        request: ClientRequest,
        reply: oneshot::Sender<CallResult>,
    },
}

enum LinkEvent {
    Up(Stream),
    Failed(Failure),
    RetryDue,
    Frame(Box<ServerEvent>),
    Down,
}

enum Failure {
    Absent(String),
    Offline(String),
    Incompatible(u32),
}

impl Failure {
    fn unreachable(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
                Self::Absent(error.to_string())
            }
            _ => Self::Offline(error.to_string()),
        }
    }

    fn state(&self) -> ConnectionState {
        match self {
            Self::Absent(_) | Self::Offline(_) => ConnectionState::Offline,
            Self::Incompatible(_) => ConnectionState::Incompatible,
        }
    }

    fn retry_after(&self) -> Duration {
        match self {
            Self::Absent(_) | Self::Offline(_) => OFFLINE_RETRY,
            Self::Incompatible(_) => INCOMPATIBLE_RETRY,
        }
    }

    fn message(self) -> String {
        match self {
            Self::Absent(message) | Self::Offline(message) => message,
            Self::Incompatible(daemon) => crate::host_text!(
                "protocolMismatch",
                daemon = daemon,
                desktop = PROTOCOL_VERSION
            ),
        }
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Offline(error.to_string())
    }
}

struct Attachment {
    channel: BoxSink<SessionEvent>,
    next_seq: Option<u64>,
    replaying: bool,
    cols: u16,
    rows: u16,
}

impl Attachment {
    fn attach_request(&mut self, session: SessionRef) -> ClientRequest {
        self.replaying = true;
        ClientRequest::Attach {
            session,
            from_seq: self.next_seq,
            cols: self.cols,
            rows: self.rows,
        }
    }

    fn scrollback(&mut self, base_seq: u64, data: Vec<u8>) {
        let continues = self.next_seq == Some(base_seq);
        self.next_seq = Some(base_seq + data.len() as u64);
        self.replaying = false;
        let data = STANDARD.encode(data);
        let _ = self.channel.send(if continues {
            SessionEvent::Output { data }
        } else {
            SessionEvent::Reset { data }
        });
    }

    fn output(&mut self, seq: u64, data: Vec<u8>) {
        if self.replaying {
            return;
        }
        let end = seq + data.len() as u64;
        let start = self.next_seq.map_or(seq, |next| next.max(seq));
        if end <= start {
            return;
        }
        self.next_seq = Some(end);
        let data = STANDARD.encode(&data[(start - seq) as usize..]);
        let _ = self.channel.send(SessionEvent::Output { data });
    }

    fn exited(&self, exit_code: Option<i32>) {
        let _ = self.channel.send(SessionEvent::Exited { exit_code });
    }
}

struct Actor {
    inbox: UnboundedSender<Msg>,
    watcher: Option<BoxSink<WatchEvent>>,
    shown: Option<(ConnectionState, Option<String>)>,
    attachments: HashMap<SessionRef, Attachment>,
    epoch: u64,
    tasks: Vec<AbortHandle>,
    writer: Option<UnboundedSender<ClientRequest>>,
    next_req_id: u64,
    pending: HashMap<u64, oneshot::Sender<CallResult>>,
    autostart: bool,
    started_daemon: bool,
    updating_daemon: bool,
    up_since: Option<Instant>,
}

impl Actor {
    fn new(inbox: UnboundedSender<Msg>, autostart: bool) -> Self {
        Self {
            autostart,
            started_daemon: false,
            updating_daemon: false,
            up_since: None,
            inbox,
            watcher: None,
            shown: None,
            attachments: HashMap::new(),
            epoch: 0,
            tasks: Vec::new(),
            writer: None,
            next_req_id: 0,
            pending: HashMap::new(),
        }
    }

    async fn run(mut self, mut rx: UnboundedReceiver<Msg>) {
        while let Some(msg) = rx.recv().await {
            match msg {
                Msg::Command(command) => self.command(command),
                Msg::Link { epoch, event } if epoch == self.epoch => self.link(event),
                Msg::Link { .. } => {}
                Msg::Stop => {
                    self.drop_link();
                    return;
                }
                Msg::CallTimedOut(req_id) => {
                    if let Some(reply) = self.pending.remove(&req_id) {
                        let _ = reply.send(Err(crate::host_text!(
                            "berthTimeout",
                            seconds = CALL_TIMEOUT.as_secs()
                        )));
                    }
                }
            }
        }
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Watch(channel) => {
                self.watcher = Some(channel);
                self.shown = None;
                self.attachments.clear();
                self.show(ConnectionState::Connecting, None);
                self.connect();
            }
            Command::Attach {
                session,
                cols,
                rows,
                channel,
            } => {
                let mut attachment = Attachment {
                    channel,
                    next_seq: None,
                    replaying: true,
                    cols,
                    rows,
                };
                self.write(attachment.attach_request(session.clone()));
                self.attachments.insert(session, attachment);
            }
            Command::Input { session, data } => self.write(ClientRequest::Input { session, data }),
            Command::Resize {
                session,
                cols,
                rows,
            } => {
                if let Some(attachment) = self.attachments.get_mut(&session) {
                    attachment.cols = cols;
                    attachment.rows = rows;
                }
                self.write(ClientRequest::Resize {
                    session,
                    cols,
                    rows,
                });
            }
            Command::Detach { session } => {
                self.attachments.remove(&session);
                self.write(ClientRequest::Detach { session });
            }
            Command::MarkSeen { agent } => self.write(ClientRequest::MarkAgentSeen { id: agent }),
            Command::Prewarm(request) => self.write(request),
            Command::Call { request, reply } => self.call(request, reply),
        }
    }

    fn call(&mut self, mut request: ClientRequest, reply: oneshot::Sender<CallResult>) {
        let Some(slot) = rpc_req_id(&mut request) else {
            let _ = reply.send(Err(crate::host_text!("berthCallNeedsReqId")));
            return;
        };
        let Some(writer) = &self.writer else {
            let _ = reply.send(Err(crate::host_text!("berthOffline")));
            return;
        };
        self.next_req_id += 1;
        let req_id = self.next_req_id;
        *slot = req_id;
        if writer.send(request).is_err() {
            let _ = reply.send(Err(crate::host_text!("berthConnectionLost")));
            return;
        }
        self.pending.insert(req_id, reply);
        let inbox = self.inbox.clone();
        tokio::spawn(async move {
            tokio::time::sleep(CALL_TIMEOUT).await;
            let _ = inbox.send(Msg::CallTimedOut(req_id));
        });
    }

    fn resolve(&mut self, event: ServerEvent) -> Option<ServerEvent> {
        let Some(reply) = reply_req_id(&event).and_then(|req_id| self.pending.remove(&req_id))
        else {
            return Some(event);
        };
        let _ = reply.send(match event {
            ServerEvent::Error { message, .. } => Err(message),
            other => serde_json::to_value(&other).map_err(|error| error.to_string()),
        });
        None
    }

    fn link(&mut self, event: LinkEvent) {
        match event {
            LinkEvent::Up(stream) => self.up(stream),
            LinkEvent::Failed(failure) => {
                self.tasks.clear();
                let retry_after = failure.retry_after();
                let state = failure.state();
                let start_error = self.start_daemon(&failure);
                let message = match start_error {
                    Some(error) => crate::host_text!(
                        "daemonStartFailed",
                        reason = failure.message(),
                        error = error
                    ),
                    None => failure.message(),
                };
                self.show(state, Some(message));
                let inbox = self.inbox.clone();
                let epoch = self.epoch;
                self.spawn(async move {
                    tokio::time::sleep(retry_after).await;
                    let _ = inbox.send(Msg::Link {
                        epoch,
                        event: LinkEvent::RetryDue,
                    });
                });
            }
            LinkEvent::RetryDue => self.connect(),
            LinkEvent::Frame(event) => self.frame(*event),
            LinkEvent::Down => {
                self.show(ConnectionState::Connecting, None);
                if self
                    .up_since
                    .is_some_and(|since| since.elapsed() < FLAPPING_WINDOW)
                {
                    self.drop_link();
                    let inbox = self.inbox.clone();
                    let epoch = self.epoch;
                    self.spawn(async move {
                        tokio::time::sleep(OFFLINE_RETRY).await;
                        let _ = inbox.send(Msg::Link {
                            epoch,
                            event: LinkEvent::RetryDue,
                        });
                    });
                } else {
                    self.connect();
                }
            }
        }
    }

    fn connect(&mut self) {
        self.drop_link();
        self.epoch += 1;
        let inbox = self.inbox.clone();
        let epoch = self.epoch;
        self.spawn(async move {
            let timeout = if crate::ssh_remote::target().is_some() {
                crate::ssh_remote::HANDSHAKE_TIMEOUT
            } else {
                HANDSHAKE_TIMEOUT
            };
            let event = match tokio::time::timeout(timeout, handshake()).await {
                Ok(Ok(stream)) => LinkEvent::Up(stream),
                Ok(Err(failure)) => LinkEvent::Failed(failure),
                Err(_) => {
                    LinkEvent::Failed(Failure::Offline(crate::host_text!("handshakeTimeout")))
                }
            };
            let _ = inbox.send(Msg::Link { epoch, event });
        });
    }

    fn up(&mut self, stream: Stream) {
        self.tasks.clear();
        let (reader, writer) = tokio::io::split(stream);
        let (writer_tx, writer_rx) = unbounded_channel();
        self.spawn(read_loop(
            BufReader::new(reader),
            self.epoch,
            self.inbox.clone(),
        ));
        self.spawn(write_loop(
            BufWriter::new(writer),
            writer_rx,
            self.epoch,
            self.inbox.clone(),
        ));
        let _ = writer_tx.send(ClientRequest::Subscribe);
        for (session, attachment) in &mut self.attachments {
            let _ = writer_tx.send(attachment.attach_request(session.clone()));
        }
        self.writer = Some(writer_tx);
        self.up_since = Some(Instant::now());
        self.started_daemon = false;
        self.show(ConnectionState::Connected, None);
    }

    fn frame(&mut self, event: ServerEvent) {
        let Some(event) = self.resolve(event) else {
            return;
        };
        let watch = match event {
            ServerEvent::Snapshot {
                workspaces,
                active_workspace,
                projects,
                worktrees,
                agents,
                terminals,
                archived_external_sessions,
                ..
            } => WatchEvent::Snapshot {
                workspaces,
                active_workspace,
                projects,
                worktrees,
                agents,
                terminals,
                archived_external: archived_external_sessions,
            },
            ServerEvent::ExternalSessionArchived { session } => {
                WatchEvent::ExternalArchived { session }
            }
            ServerEvent::ExternalSessionUnarchived { kind, session_id } => {
                WatchEvent::ExternalUnarchived { kind, session_id }
            }
            ServerEvent::EntityUpserted { entity } => WatchEvent::Upserted { entity },
            ServerEvent::EntityRemoved { id } => WatchEvent::Removed { id },
            ServerEvent::AgentSpawned { agent, spawned_by } => {
                WatchEvent::Spawned { agent, spawned_by }
            }
            ServerEvent::StatusChanged {
                agent,
                status,
                changed_at,
                unseen,
                ..
            } => WatchEvent::Status {
                agent,
                status,
                changed_at,
                unseen,
            },
            ServerEvent::FeedbackRequestChanged { agent, request } => {
                WatchEvent::FeedbackRequest { agent, request }
            }
            ServerEvent::TaskNoteChanged { worktree, text } => {
                WatchEvent::TaskNote { worktree, text }
            }
            ServerEvent::AcpItem { agent, seq, item } => WatchEvent::AcpItem { agent, seq, item },
            ServerEvent::AcpSessionChanged { agent, state } => {
                WatchEvent::AcpSession { agent, state }
            }
            ServerEvent::AcpTruncated { agent, from_seq } => {
                WatchEvent::AcpTruncated { agent, from_seq }
            }
            ServerEvent::AcpQueueCleared { agent, texts } => {
                WatchEvent::AcpQueueCleared { agent, texts }
            }
            ServerEvent::ChannelAppended { channel, seq } => {
                WatchEvent::ChannelAppended { channel, seq }
            }
            ServerEvent::HubChanged => WatchEvent::HubChanged,
            ServerEvent::RuleRun {
                hub,
                rule,
                run_json,
            } => WatchEvent::RuleRun {
                hub,
                rule,
                run_json,
            },
            ServerEvent::RulesChanged { hub, rule } => WatchEvent::RulesChanged { hub, rule },
            ServerEvent::AppsChanged { name } => WatchEvent::AppsChanged { name },
            ServerEvent::Error { message, .. } => WatchEvent::Error { message },
            ServerEvent::Scrollback {
                session,
                base_seq,
                data,
            } => {
                if let Some(attachment) = self.attachments.get_mut(&session) {
                    attachment.scrollback(base_seq, data);
                }
                return;
            }
            ServerEvent::Output { session, seq, data } => {
                if let Some(attachment) = self.attachments.get_mut(&session) {
                    attachment.output(seq, data);
                }
                return;
            }
            ServerEvent::SessionExited { session, exit_code } => {
                if let Some(attachment) = self.attachments.get(&session) {
                    attachment.exited(exit_code);
                }
                return;
            }
            _ => return,
        };
        self.emit(watch);
    }

    fn write(&self, request: ClientRequest) {
        if let Some(writer) = &self.writer {
            let _ = writer.send(request);
        }
    }

    fn start_daemon(&mut self, failure: &Failure) -> Option<io::Error> {
        if crate::ssh_remote::target().is_some() {
            return None;
        }
        if let Failure::Incompatible(daemon) = failure {
            self.update_daemon(*daemon);
            return None;
        }
        if !self.autostart || self.started_daemon || !matches!(failure, Failure::Absent(_)) {
            return None;
        }
        self.started_daemon = true;
        crate::daemon_start::start().err()
    }

    fn update_daemon(&mut self, daemon: u32) {
        if !self.autostart || self.updating_daemon || daemon >= PROTOCOL_VERSION {
            return;
        }
        self.updating_daemon = true;
        tokio::spawn(async {
            if let Err(error) = update_older_daemon().await {
                eprintln!("berth: could not update the older berth daemon: {error}");
            }
        });
    }

    fn show(&mut self, state: ConnectionState, message: Option<String>) {
        let shown = Some((state, message.clone()));
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        self.emit(WatchEvent::Connection { state, message });
    }

    fn emit(&self, event: WatchEvent) {
        if let Some(watcher) = &self.watcher {
            let _ = watcher.send(event);
        }
    }

    fn spawn(&mut self, task: impl std::future::Future<Output = ()> + Send + 'static) {
        self.tasks.push(tokio::spawn(task).abort_handle());
    }

    fn drop_link(&mut self) {
        for task in self.tasks.drain(..) {
            task.abort();
        }
        self.writer = None;
        for (_, reply) in self.pending.drain() {
            let _ = reply.send(Err(crate::host_text!("berthConnectionLost")));
        }
    }
}

fn reply_req_id(event: &ServerEvent) -> Option<u64> {
    match event {
        ServerEvent::Ack { req_id, .. }
        | ServerEvent::OrphanedSessions { req_id, .. }
        | ServerEvent::Branches { req_id, .. }
        | ServerEvent::WorktreeEntered { req_id, .. }
        | ServerEvent::UsageLimits { req_id, .. }
        | ServerEvent::TaskNote { req_id, .. }
        | ServerEvent::RouterConfig { req_id, .. }
        | ServerEvent::ProjectSetup { req_id, .. }
        | ServerEvent::Triggers { req_id, .. }
        | ServerEvent::TriggerCreated { req_id, .. }
        | ServerEvent::Checkpoints { req_id, .. }
        | ServerEvent::Channels { req_id, .. }
        | ServerEvent::ChannelEvents { req_id, .. }
        | ServerEvent::ChannelPresence { req_id, .. }
        | ServerEvent::ChannelOpened { req_id, .. }
        | ServerEvent::ChannelTouched { req_id, .. }
        | ServerEvent::Overlaps { req_id, .. }
        | ServerEvent::ChannelGrants { req_id, .. }
        | ServerEvent::AcpTranscript { req_id, .. }
        | ServerEvent::AcpSessionState { req_id, .. }
        | ServerEvent::AcpExtensions { req_id, .. }
        | ServerEvent::AcpConfig { req_id, .. }
        | ServerEvent::AcpAttachment { req_id, .. }
        | ServerEvent::WorktreeFiles { req_id, .. }
        | ServerEvent::Hub { req_id, .. }
        | ServerEvent::Metrics { req_id, .. } => Some(*req_id),
        ServerEvent::Error { req_id, .. } => *req_id,
        _ => None,
    }
}

fn rpc_req_id(request: &mut ClientRequest) -> Option<&mut u64> {
    match request {
        ClientRequest::AddWorkspace { req_id, .. }
        | ClientRequest::RemoveWorkspace { req_id, .. }
        | ClientRequest::RenameWorkspace { req_id, .. }
        | ClientRequest::OpenWorkspace { req_id, .. }
        | ClientRequest::AddProject { req_id, .. }
        | ClientRequest::RemoveProject { req_id, .. }
        | ClientRequest::RenameProject { req_id, .. }
        | ClientRequest::SetProjectPins { req_id, .. }
        | ClientRequest::CreateWorktree { req_id, .. }
        | ClientRequest::DeleteWorktree { req_id, .. }
        | ClientRequest::ListBranches { req_id, .. }
        | ClientRequest::ListOrphanedSessions { req_id, .. }
        | ClientRequest::ResumeOrphanedSession { req_id, .. }
        | ClientRequest::ResumeConversation { req_id, .. }
        | ClientRequest::CopyClaudeConversation { req_id, .. }
        | ClientRequest::CreateAgent { req_id, .. }
        | ClientRequest::RenameAgent { req_id, .. }
        | ClientRequest::AutoRenameAgent { req_id, .. }
        | ClientRequest::MoveAgent { req_id, .. }
        | ClientRequest::EnterWorktree { req_id, .. }
        | ClientRequest::EnterProject { req_id, .. }
        | ClientRequest::SpawnSiblingAgent { req_id, .. }
        | ClientRequest::EndSelf { req_id, .. }
        | ClientRequest::EndAgent { req_id, .. }
        | ClientRequest::ArchiveAgent { req_id, .. }
        | ClientRequest::UnarchiveAgent { req_id, .. }
        | ClientRequest::StopAgent { req_id, .. }
        | ClientRequest::CancelAcpTurn { req_id, .. }
        | ClientRequest::ArchiveExternalSession { req_id, .. }
        | ClientRequest::UnarchiveExternalSession { req_id, .. }
        | ClientRequest::DeleteAgent { req_id, .. }
        | ClientRequest::RestartAgent { req_id, .. }
        | ClientRequest::SetAgentBackend { req_id, .. }
        | ClientRequest::SwitchAgentModel { req_id, .. }
        | ClientRequest::ContinueAgentIn { req_id, .. }
        | ClientRequest::ContinueAfterLimit { req_id, .. }
        | ClientRequest::GetRouterConfig { req_id }
        | ClientRequest::SaveRouterConfig { req_id, .. }
        | ClientRequest::CreateTerminal { req_id, .. }
        | ClientRequest::RenameTerminal { req_id, .. }
        | ClientRequest::CloseTerminal { req_id, .. }
        | ClientRequest::GetTaskNote { req_id, .. }
        | ClientRequest::SetTaskNote { req_id, .. }
        | ClientRequest::GetProjectSetup { req_id, .. }
        | ClientRequest::SetProjectSetup { req_id, .. }
        | ClientRequest::ListTriggers { req_id }
        | ClientRequest::TestChatBridge { req_id }
        | ClientRequest::CreateTrigger { req_id, .. }
        | ClientRequest::DeleteTrigger { req_id, .. }
        | ClientRequest::ListCheckpoints { req_id, .. }
        | ClientRequest::RestoreCheckpoint { req_id, .. }
        | ClientRequest::ListChannels { req_id }
        | ClientRequest::ListOpenQuestions { req_id }
        | ClientRequest::ReadChannel { req_id, .. }
        | ClientRequest::PostToChannel { req_id, .. }
        | ClientRequest::PostEntry { req_id, .. }
        | ClientRequest::GetChannelPresence { req_id, .. }
        | ClientRequest::OpenChannel { req_id, .. }
        | ClientRequest::LeaveChannel { req_id, .. }
        | ClientRequest::DeleteChannel { req_id, .. }
        | ClientRequest::PostChannelNote { req_id, .. }
        | ClientRequest::GetChannelTouched { req_id, .. }
        | ClientRequest::GetOverlaps { req_id, .. }
        | ClientRequest::PromoteChannelMessage { req_id, .. }
        | ClientRequest::SetChannelGrant { req_id, .. }
        | ClientRequest::ListChannelGrants { req_id, .. }
        | ClientRequest::CreateAcpAgent { req_id, .. }
        | ClientRequest::AcpPrompt { req_id, .. }
        | ClientRequest::AcpTranscript { req_id, .. }
        | ClientRequest::AcpSessionState { req_id, .. }
        | ClientRequest::AcpGetExtensions { req_id, .. }
        | ClientRequest::AcpSetExtension { req_id, .. }
        | ClientRequest::AcpGetConfig { req_id, .. }
        | ClientRequest::AcpEditQueued { req_id, .. }
        | ClientRequest::AcpRemoveQueued { req_id, .. }
        | ClientRequest::AcpSendQueuedNow { req_id, .. }
        | ClientRequest::AcpRewind { req_id, .. }
        | ClientRequest::AcpReload { req_id, .. }
        | ClientRequest::SwitchCodexProfile { req_id, .. }
        | ClientRequest::AcpMcpStatus { req_id, .. }
        | ClientRequest::AcpMcpControl { req_id, .. }
        | ClientRequest::SetConfigOption { req_id, .. }
        | ClientRequest::AcpAttachment { req_id, .. }
        | ClientRequest::ListWorktreeFiles { req_id, .. }
        | ClientRequest::AnswerFeedback { req_id, .. }
        | ClientRequest::AnswerInChannel { req_id, .. }
        | ClientRequest::GetUsageLimits { req_id }
        | ClientRequest::GetHub { req_id }
        | ClientRequest::ChangeHub { req_id, .. }
        | ClientRequest::SignInHub { req_id, .. }
        | ClientRequest::SignOutHub { req_id }
        | ClientRequest::GetHubProviders { req_id, .. }
        | ClientRequest::ListRules { req_id }
        | ClientRequest::ApplyRule { req_id, .. }
        | ClientRequest::Tracker { req_id, .. }
        | ClientRequest::Factory { req_id }
        | ClientRequest::DeleteRule { req_id, .. }
        | ClientRequest::RetryWorkItem { req_id, .. }
        | ClientRequest::DecideWorkItem { req_id, .. }
        | ClientRequest::TellWorkItemStage { req_id, .. }
        | ClientRequest::ProposeCardAnswer { req_id, .. }
        | ClientRequest::ListRuleCanvas { req_id, .. }
        | ClientRequest::ProposeOrg { req_id, .. }
        | ClientRequest::ApplyOrgProposal { req_id, .. }
        | ClientRequest::GetOrg { req_id }
        | ClientRequest::ListLocalChannels { req_id }
        | ClientRequest::ReadLocalChannel { req_id, .. }
        | ClientRequest::SyncHubStore { req_id }
        | ClientRequest::ListDefinitions { req_id, .. }
        | ClientRequest::ApplyDefinition { req_id, .. }
        | ClientRequest::DeleteDefinition { req_id, .. }
        | ClientRequest::ListApps { req_id, .. }
        | ClientRequest::ReadApp { req_id, .. }
        | ClientRequest::ChangeApp { req_id, .. }
        | ClientRequest::CheckRule { req_id, .. }
        | ClientRequest::PublishRule { req_id, .. }
        | ClientRequest::SetRuleStatus { req_id, .. }
        | ClientRequest::AnswerRuleApproval { req_id, .. }
        | ClientRequest::HubStores { req_id }
        | ClientRequest::StoreCredential { req_id, .. }
        | ClientRequest::CreateAgentFromDefinition { req_id, .. }
        | ClientRequest::GetModelAccess { req_id, .. }
        | ClientRequest::ChangeModelAccess { req_id, .. }
        | ClientRequest::OpenWorkspaceWorktree { req_id, .. }
        | ClientRequest::ListWorkspaceWorktrees { req_id }
        | ClientRequest::SetWorkspaceWorktreeEntry { req_id, .. }
        | ClientRequest::RefreshWorkspaceWorktree { req_id, .. }
        | ClientRequest::ListMachines { req_id }
        | ClientRequest::GetUsage { req_id, .. }
        | ClientRequest::GetModelUsage { req_id, .. }
        | ClientRequest::AppCall { req_id, .. }
        | ClientRequest::PlaceAgent { req_id, .. }
        | ClientRequest::ChangeMachine { req_id, .. }
        | ClientRequest::GetMetrics { req_id } => Some(req_id),
        ClientRequest::Hello { .. }
        | ClientRequest::Subscribe
        | ClientRequest::Attach { .. }
        | ClientRequest::Detach { .. }
        | ClientRequest::Input { .. }
        | ClientRequest::Resize { .. }
        | ClientRequest::PrewarmAgent { .. }
        | ClientRequest::MarkAgentSeen { .. }
        | ClientRequest::Shutdown => None,
    }
}

async fn handshake() -> Result<Stream, Failure> {
    DAEMON_PROTOCOL.store(0, Ordering::Relaxed);
    let mut stream = match crate::ssh_remote::target() {
        Some(target) => crate::ssh_remote::connect(&target).await,
        None => transport::connect().await,
    }
    .map_err(Failure::unreachable)?;
    write_frame(
        &mut stream,
        &ClientRequest::Hello {
            protocol_version: PROTOCOL_VERSION,
        },
    )
    .await?;
    match read_frame::<ServerEvent, _>(&mut stream).await? {
        Some(ServerEvent::HelloOk {
            protocol_version, ..
        }) => {
            DAEMON_PROTOCOL.store(protocol_version, Ordering::Relaxed);
            Ok(stream)
        }
        Some(ServerEvent::Incompatible {
            daemon_protocol_version,
        }) => {
            DAEMON_PROTOCOL.store(daemon_protocol_version, Ordering::Relaxed);
            Err(Failure::Incompatible(daemon_protocol_version))
        }
        Some(other) => Err(Failure::Offline(format!(
            "unexpected berth handshake reply: {other:?}"
        ))),
        None => Err(Failure::Offline(crate::host_text!("handshakeClosed"))),
    }
}

async fn read_loop(
    mut reader: BufReader<ReadHalf<Stream>>,
    epoch: u64,
    inbox: UnboundedSender<Msg>,
) {
    while let Ok(Some(event)) = read_frame::<ServerEvent, _>(&mut reader).await {
        let frame = Msg::Link {
            epoch,
            event: LinkEvent::Frame(Box::new(event)),
        };
        if inbox.send(frame).is_err() {
            return;
        }
    }
    let _ = inbox.send(Msg::Link {
        epoch,
        event: LinkEvent::Down,
    });
}

async fn write_loop(
    mut writer: BufWriter<WriteHalf<Stream>>,
    mut requests: UnboundedReceiver<ClientRequest>,
    epoch: u64,
    inbox: UnboundedSender<Msg>,
) {
    while let Some(request) = requests.recv().await {
        if write_frame(&mut writer, &request).await.is_err() {
            let _ = inbox.send(Msg::Link {
                epoch,
                event: LinkEvent::Down,
            });
            return;
        }
    }
}
