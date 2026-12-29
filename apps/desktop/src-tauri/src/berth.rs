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
    EntityId, FeedbackRequest, Origin, Project, ServerEvent, SessionRef, TerminalTab, Workspace,
    WorkspaceId, Worktree, WorktreeId, AGENT_CHANNEL_KEYS_PROTOCOL_VERSION,
    HISTORY_PROTOCOL_VERSION, LEGACY_PROTOCOL_VERSION, MAX_ACP_SEARCH_QUERY_BYTES,
    ORIGIN_PROTOCOL_VERSION, PROFILE_HANDOFF_PROTOCOL_VERSION, PROTOCOL_VERSION,
    SCOPED_CHANNEL_PROTOCOL_VERSION,
};
use serde::Serialize;
use tokio::io::{BufReader, BufWriter, ReadHalf, WriteHalf};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::{oneshot, watch};
use tokio::task::AbortHandle;

use crate::sink::BoxSink;

const OFFLINE_RETRY: Duration = Duration::from_secs(1);
const DAEMON_START_RETRY: Duration = Duration::from_millis(50);
const FLAPPING_WINDOW: Duration = Duration::from_secs(1);
const INCOMPATIBLE_RETRY: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const DAEMON_START_GRACE: Duration = Duration::from_secs(5);
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

type CallResult = Result<serde_json::Value, CallError>;

enum CallError {
    LinkLost,
    Request(String),
}

impl CallError {
    fn message(self) -> String {
        match self {
            Self::LinkLost => crate::host_text!("berthConnectionLost"),
            Self::Request(message) => message,
        }
    }
}

#[derive(Clone, Copy)]
struct ReadyLink {
    epoch: u64,
    protocol: u32,
}

impl ReadyLink {
    fn has_history(self) -> bool {
        self.protocol >= HISTORY_PROTOCOL_VERSION
    }
}

static DAEMON_PROTOCOL: AtomicU32 = AtomicU32::new(0);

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
    RemoteUnavailable,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WatchEvent {
    Connection {
        state: ConnectionState,
        message: Option<String>,
        can_restart_daemon: bool,
        can_update_app: bool,
        ready_epoch: Option<u64>,
        history_paging: bool,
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
        detail_id: Option<String>,
        revision: Option<u64>,
    },
    AcpHistoryGap,
    AcpTruncated {
        agent: AgentId,
        from_seq: u64,
    },
    AcpQueueCleared {
        agent: AgentId,
        texts: Vec<String>,
        attachments: Vec<berth_core::acp::Attachment>,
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

pub struct Berth(UnboundedSender<Msg>, watch::Receiver<Option<ReadyLink>>);

impl Berth {
    pub fn spawn() -> Self {
        Self::start(false)
    }

    pub fn spawn_starting_daemon() -> Self {
        Self::start(true)
    }

    fn start(autostart: bool) -> Self {
        let (tx, rx) = unbounded_channel();
        let (ready, link) = watch::channel(None);
        tokio::spawn(Actor::new(tx.clone(), ready, autostart).run(rx));
        Self(tx, link)
    }

    pub fn supports_acp_history(&self) -> Option<bool> {
        self.1.borrow().map(ReadyLink::has_history)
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

pub fn automatic_input(berth: &Berth, session: SessionRef, data: String) {
    berth.send(Command::Automatic(Box::new(Command::Input {
        session,
        data: data.into_bytes(),
    })));
}

pub async fn automatic_call(
    berth: &Berth,
    request: ClientRequest,
) -> Result<serde_json::Value, String> {
    let (reply, answer) = oneshot::channel();
    berth.send(Command::Automatic(Box::new(Command::Call {
        request,
        ready_epoch: None,
        reply,
    })));
    answer
        .await
        .unwrap_or(Err(CallError::LinkLost))
        .map_err(CallError::message)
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

pub async fn berth_call(
    berth: &Berth,
    mut request: serde_json::Value,
) -> Result<serde_json::Value, String> {
    if let Some(serde_json::Value::Object(fields)) = request
        .as_object_mut()
        .and_then(|tagged| tagged.values_mut().next())
    {
        fields.entry("req_id").or_insert(serde_json::Value::from(0));
    }
    let request: ClientRequest = serde_json::from_value(request)
        .map_err(|error| crate::host_text!("badBerthRequest", error = error))?;
    if matches!(&request, ClientRequest::AcpHistorySearch { query, .. } if query.len() > MAX_ACP_SEARCH_QUERY_BYTES)
    {
        return Err(crate::host_text!("berthHistoryQueryTooLong"));
    }
    let result = if is_chat_read(&request) {
        chat_read(berth, request).await
    } else {
        invoke_call(berth, request, None).await
    };
    result.map_err(CallError::message)
}

fn needs_history_guard(request: &ClientRequest) -> bool {
    matches!(
        request,
        ClientRequest::AcpTranscript { .. }
            | ClientRequest::AcpHistoryPage { .. }
            | ClientRequest::AcpHistoryDetail { .. }
            | ClientRequest::AcpHistorySearch { .. }
    )
}

fn is_chat_read(request: &ClientRequest) -> bool {
    needs_history_guard(request)
        || matches!(
            request,
            ClientRequest::AcpSessionState { .. }
                | ClientRequest::AcpAttachment { .. }
                | ClientRequest::AcpGetExtensions { .. }
                | ClientRequest::AcpGetConfig { .. }
        )
}

async fn chat_read(berth: &Berth, request: ClientRequest) -> CallResult {
    let mut readiness = berth.1.clone();
    let mut previous = None;
    for attempt in 0..=1 {
        let wait =
            readiness.wait_for(|ready| ready.is_some_and(|link| Some(link.epoch) != previous));
        let ready = match tokio::time::timeout(CALL_TIMEOUT, wait).await {
            Ok(Ok(ready)) => *ready,
            Ok(Err(_)) => return Err(CallError::LinkLost),
            Err(_) if previous.is_some() => return Err(CallError::LinkLost),
            Err(_) => return Err(CallError::Request(crate::host_text!("berthOffline"))),
        };
        let Some(link) = ready else {
            return Err(CallError::LinkLost);
        };
        match invoke_call(berth, request.clone(), Some(link.epoch)).await {
            Ok(mut reply) => {
                if let Some(page) = reply
                    .get_mut("AcpHistoryPage")
                    .and_then(serde_json::Value::as_object_mut)
                {
                    page.insert("ready_epoch".into(), link.epoch.into());
                }
                return Ok(reply);
            }
            Err(CallError::LinkLost) if attempt == 0 => previous = Some(link.epoch),
            Err(error) => return Err(error),
        }
    }
    Err(CallError::LinkLost)
}

async fn invoke_call(
    berth: &Berth,
    request: ClientRequest,
    ready_epoch: Option<u64>,
) -> CallResult {
    let (reply, answer) = oneshot::channel();
    berth.send(Command::Call {
        request,
        ready_epoch,
        reply,
    });
    answer.await.unwrap_or(Err(CallError::LinkLost))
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
    Automatic(Box<Command>),
    Call {
        request: ClientRequest,
        ready_epoch: Option<u64>,
        reply: oneshot::Sender<CallResult>,
    },
}

enum LinkEvent {
    Up(Stream, u32),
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

    fn state(&self, remote: bool) -> ConnectionState {
        match self {
            Self::Absent(_) | Self::Offline(_) if remote => ConnectionState::RemoteUnavailable,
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

    fn older_daemon(&self) -> bool {
        matches!(self, Self::Incompatible(daemon) if *daemon < PROTOCOL_VERSION)
    }

    fn message(self, suggest_cli_restart: bool) -> String {
        match self {
            Self::Absent(message) | Self::Offline(message) => message,
            Self::Incompatible(daemon) if suggest_cli_restart => {
                crate::host_text!(
                    "olderDaemonRestart",
                    daemon = daemon,
                    desktop = PROTOCOL_VERSION
                )
            }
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
    shown: Option<(ConnectionState, Option<String>, bool, bool)>,
    attachments: HashMap<SessionRef, Attachment>,
    epoch: u64,
    tasks: Vec<AbortHandle>,
    writer: Option<UnboundedSender<ClientRequest>>,
    protocol: u32,
    ready: watch::Sender<Option<ReadyLink>>,
    next_req_id: u64,
    pending: HashMap<u64, oneshot::Sender<CallResult>>,
    autostart: bool,
    daemon_started_at: Option<Instant>,
    up_since: Option<Instant>,
}

impl Actor {
    fn new(
        inbox: UnboundedSender<Msg>,
        ready: watch::Sender<Option<ReadyLink>>,
        autostart: bool,
    ) -> Self {
        Self {
            autostart,
            daemon_started_at: None,
            up_since: None,
            inbox,
            watcher: None,
            shown: None,
            attachments: HashMap::new(),
            epoch: 0,
            tasks: Vec::new(),
            writer: None,
            protocol: 0,
            ready,
            next_req_id: 0,
            pending: HashMap::new(),
        }
    }

    async fn run(mut self, mut rx: UnboundedReceiver<Msg>) {
        if self.autostart && crate::ssh_remote::target().is_none() {
            self.show(ConnectionState::Connecting, None, false, false);
            self.connect();
        }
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
                        let _ = reply.send(Err(CallError::Request(crate::host_text!(
                            "berthTimeout",
                            seconds = CALL_TIMEOUT.as_secs()
                        ))));
                    }
                }
            }
        }
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Watch(channel) => {
                let first_watch = self.watcher.replace(channel).is_none();
                if first_watch && self.shown.is_some() {
                    self.emit_connection();
                    self.write(ClientRequest::Subscribe);
                    return;
                }
                if !self.daemon_starting() {
                    self.daemon_started_at = None;
                }
                self.shown = None;
                self.attachments.clear();
                self.show(ConnectionState::Connecting, None, false, false);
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
            Command::Automatic(command) => {
                self.declare(Origin::Automatic);
                self.command(*command);
                self.declare(Origin::Owner);
            }
            Command::Call {
                request,
                ready_epoch,
                reply,
            } => self.call(request, ready_epoch, reply),
        }
    }

    fn call(
        &mut self,
        mut request: ClientRequest,
        ready_epoch: Option<u64>,
        reply: oneshot::Sender<CallResult>,
    ) {
        if let Some(epoch) = ready_epoch {
            let link = *self.ready.borrow();
            if !link.is_some_and(|ready| ready.epoch == epoch) {
                let _ = reply.send(Err(CallError::LinkLost));
                return;
            }
            if needs_history_guard(&request) && !link.is_some_and(ReadyLink::has_history) {
                let _ = reply.send(Err(CallError::Request(crate::host_text!(
                    "berthHistoryUpgrade"
                ))));
                return;
            }
        }
        if self.protocol != 0
            && self.protocol < PROFILE_HANDOFF_PROTOCOL_VERSION
            && matches!(&request, ClientRequest::ContinueChatIn { .. })
        {
            let _ = reply.send(Err(CallError::Request(
                "Switching agent profiles needs an updated Berth daemon.".into(),
            )));
            return;
        }
        if self.protocol != 0 && self.protocol < AGENT_CHANNEL_KEYS_PROTOCOL_VERSION {
            if let ClientRequest::GetAgentChannelKeys { req_id, .. } = &request {
                let result = serde_json::to_value(ServerEvent::AgentChannelKeys {
                    req_id: *req_id,
                    keys: HashMap::new(),
                });
                let _ = reply.send(result.map_err(|error| CallError::Request(error.to_string())));
                return;
            }
        }
        let Some(slot) = rpc_req_id(&mut request) else {
            let _ = reply.send(Err(CallError::Request(crate::host_text!(
                "berthCallNeedsReqId"
            ))));
            return;
        };
        let Some(writer) = &self.writer else {
            let _ = reply.send(Err(CallError::Request(crate::host_text!("berthOffline"))));
            return;
        };
        self.next_req_id += 1;
        let req_id = self.next_req_id;
        *slot = req_id;
        if writer.send(request).is_err() {
            let _ = reply.send(Err(CallError::LinkLost));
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
        let Some(req_id) = event.request_id() else {
            return Some(event);
        };
        if let Some(reply) = self.pending.remove(&req_id) {
            let _ = reply.send(match event {
                ServerEvent::Error { message, .. } => Err(CallError::Request(message)),
                other => serde_json::to_value(&other)
                    .map_err(|error| CallError::Request(error.to_string())),
            });
        }
        None
    }

    fn link(&mut self, event: LinkEvent) {
        match event {
            LinkEvent::Up(stream, protocol) => self.up(stream, protocol),
            LinkEvent::Failed(failure) => {
                self.tasks.clear();
                let remote = crate::ssh_remote::target().is_some();
                let absent = matches!(failure, Failure::Absent(_));
                let start_error =
                    if self.autostart && absent && !remote && self.daemon_started_at.is_none() {
                        match crate::daemon_start::start() {
                            Ok(_) => {
                                self.daemon_started_at = Some(Instant::now());
                                self.connect();
                                return;
                            }
                            Err(error) => Some(error),
                        }
                    } else {
                        None
                    };
                let retry_after = if absent && self.daemon_starting() {
                    DAEMON_START_RETRY
                } else {
                    failure.retry_after()
                };
                let state = failure.state(remote);
                let local_older_daemon = self.autostart && failure.older_daemon() && !remote;
                let can_restart_daemon = local_older_daemon && crate::platform::UPDATE_MENU;
                let can_update_app =
                    matches!(failure, Failure::Incompatible(daemon) if daemon > PROTOCOL_VERSION);
                let reason = failure.message(local_older_daemon && !can_restart_daemon);
                let message = match start_error {
                    Some(error) => {
                        crate::host_text!("daemonStartFailed", reason = reason, error = error)
                    }
                    None => reason,
                };
                self.show(state, Some(message), can_restart_daemon, can_update_app);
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
            LinkEvent::Frame(event) if self.writer.is_some() => self.frame(*event),
            LinkEvent::Down if self.writer.is_some() => {
                self.show(ConnectionState::Connecting, None, false, false);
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
            LinkEvent::Frame(_) | LinkEvent::Down => {}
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
                Ok(Ok((stream, protocol))) => LinkEvent::Up(stream, protocol),
                Ok(Err(failure)) => LinkEvent::Failed(failure),
                Err(_) => {
                    LinkEvent::Failed(Failure::Offline(crate::host_text!("handshakeTimeout")))
                }
            };
            let _ = inbox.send(Msg::Link { epoch, event });
        });
    }

    fn up(&mut self, stream: Stream, protocol: u32) {
        self.tasks.clear();
        self.protocol = protocol;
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
        declare_origin(&writer_tx, protocol, Origin::Owner);
        if self.watcher.is_some() {
            let _ = writer_tx.send(ClientRequest::Subscribe);
        }
        for (session, attachment) in &mut self.attachments {
            let _ = writer_tx.send(attachment.attach_request(session.clone()));
        }
        self.writer = Some(writer_tx);
        self.up_since = Some(Instant::now());
        self.daemon_started_at = None;
    }

    fn frame(&mut self, event: ServerEvent) {
        let Some(event) = self.resolve(event) else {
            return;
        };
        let snapshot = matches!(event, ServerEvent::Snapshot { .. });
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
            ServerEvent::AcpItem { agent, seq, item } => WatchEvent::AcpItem {
                agent,
                seq,
                item,
                detail_id: None,
                revision: None,
            },
            ServerEvent::AcpHistoryItem { agent, row } => WatchEvent::AcpItem {
                agent,
                seq: row.seq,
                item: Box::new(row.item),
                detail_id: row.detail_id,
                revision: Some(row.revision),
            },
            ServerEvent::AcpHistoryGap => WatchEvent::AcpHistoryGap,
            ServerEvent::AcpSessionChanged { agent, state } => {
                WatchEvent::AcpSession { agent, state }
            }
            ServerEvent::AcpTruncated { agent, from_seq } => {
                WatchEvent::AcpTruncated { agent, from_seq }
            }
            ServerEvent::AcpQueueCleared {
                agent,
                texts,
                attachments,
            } => WatchEvent::AcpQueueCleared {
                agent,
                texts,
                attachments,
            },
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
        let first_snapshot = snapshot && self.ready.borrow().is_none();
        if first_snapshot {
            self.ready.send_replace(Some(ReadyLink {
                epoch: self.epoch,
                protocol: self.protocol,
            }));
            self.show(ConnectionState::Connected, None, false, false);
        }
    }

    fn declare(&self, origin: Origin) {
        if let Some(writer) = &self.writer {
            declare_origin(writer, self.protocol, origin);
        }
    }

    fn write(&self, request: ClientRequest) {
        if let Some(writer) = &self.writer {
            let _ = writer.send(request);
        }
    }

    fn daemon_starting(&self) -> bool {
        self.daemon_started_at
            .is_some_and(|started| started.elapsed() < DAEMON_START_GRACE)
    }

    fn show(
        &mut self,
        state: ConnectionState,
        message: Option<String>,
        can_restart_daemon: bool,
        can_update_app: bool,
    ) {
        let shown = Some((state, message, can_restart_daemon, can_update_app));
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        self.emit_connection();
    }

    fn emit_connection(&self) {
        let Some((state, message, can_restart_daemon, can_update_app)) = &self.shown else {
            return;
        };
        let ready = if *state == ConnectionState::Connected {
            *self.ready.borrow()
        } else {
            None
        };
        self.emit(WatchEvent::Connection {
            state: *state,
            message: message.clone(),
            can_restart_daemon: *can_restart_daemon,
            can_update_app: *can_update_app,
            ready_epoch: ready.map(|link| link.epoch),
            history_paging: ready.is_some_and(ReadyLink::has_history),
        });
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
        self.ready.send_replace(None);
        for (_, reply) in self.pending.drain() {
            let _ = reply.send(Err(CallError::LinkLost));
        }
    }
}

fn declare_origin(writer: &UnboundedSender<ClientRequest>, protocol: u32, origin: Origin) {
    if protocol >= ORIGIN_PROTOCOL_VERSION {
        let _ = writer.send(ClientRequest::DeclareOrigin { origin });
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
        | ClientRequest::SpawnSiblingChat { req_id, .. }
        | ClientRequest::InspectSession { req_id, .. }
        | ClientRequest::QueueAcpPrompt { req_id, .. }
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
        | ClientRequest::ContinueChatIn { req_id, .. }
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
        | ClientRequest::ScopedChannel { req_id, .. }
        | ClientRequest::ReadChannel { req_id, .. }
        | ClientRequest::PostToChannel { req_id, .. }
        | ClientRequest::PostEntry { req_id, .. }
        | ClientRequest::GetChannelPresence { req_id, .. }
        | ClientRequest::GetAgentChannelKeys { req_id, .. }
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
        | ClientRequest::AcpHistoryPage { req_id, .. }
        | ClientRequest::AcpHistoryDetail { req_id, .. }
        | ClientRequest::AcpHistorySearch { req_id, .. }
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
        | ClientRequest::GetModels { req_id }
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
        | ClientRequest::DeclareOrigin { .. }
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

async fn handshake() -> Result<(Stream, u32), Failure> {
    DAEMON_PROTOCOL.store(0, Ordering::Relaxed);
    match handshake_protocol(PROTOCOL_VERSION).await {
        Err(Failure::Incompatible(protocol))
            if matches!(
                protocol,
                ORIGIN_PROTOCOL_VERSION
                    | SCOPED_CHANNEL_PROTOCOL_VERSION
                    | AGENT_CHANNEL_KEYS_PROTOCOL_VERSION
                    | PROFILE_HANDOFF_PROTOCOL_VERSION
                    | HISTORY_PROTOCOL_VERSION
                    | LEGACY_PROTOCOL_VERSION
            ) =>
        {
            handshake_protocol(protocol).await
        }
        result => result,
    }
}

async fn handshake_protocol(protocol: u32) -> Result<(Stream, u32), Failure> {
    let mut stream = match crate::ssh_remote::target() {
        Some(target) => crate::ssh_remote::connect(&target).await,
        None => transport::connect().await,
    }
    .map_err(Failure::unreachable)?;
    write_frame(
        &mut stream,
        &ClientRequest::Hello {
            protocol_version: protocol,
        },
    )
    .await?;
    match read_frame::<ServerEvent, _>(&mut stream).await? {
        Some(ServerEvent::HelloOk {
            protocol_version, ..
        }) if protocol_version == protocol => {
            DAEMON_PROTOCOL.store(protocol_version, Ordering::Relaxed);
            Ok((stream, protocol_version))
        }
        Some(ServerEvent::HelloOk {
            protocol_version, ..
        })
        | Some(ServerEvent::Incompatible {
            daemon_protocol_version: protocol_version,
        }) => {
            DAEMON_PROTOCOL.store(protocol_version, Ordering::Relaxed);
            Err(Failure::Incompatible(protocol_version))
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
        if berth_core::codec::write_request(&mut writer, &request)
            .await
            .is_err()
        {
            let _ = inbox.send(Msg::Link {
                epoch,
                event: LinkEvent::Down,
            });
            return;
        }
    }
}
