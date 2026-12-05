use crate::auth::sessions::SessionState;
use crate::protocol::{BERTH_VERSION, HUB_PROTOCOL, PROTOCOL_HEADER, VERSION_HEADER};
use crate::rights::{authorize, Member, Need, Permission, Principal};
use crate::rules::frame::{RuleFrame, Sent};
use crate::server::Shared;
use crate::store::Event;
use crate::tls::{Endpoint, Io};
use anyhow::{bail, Context, Result};
use axum::extract::ws::{close_code, CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::broadcast::Receiver;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, http::HeaderValue};
use tokio_tungstenite::WebSocketStream;

pub(crate) const PING_EVERY: Duration = Duration::from_secs(30);
const SILENT_HUB: Duration = Duration::from_secs(90);
const RIGHTS_CHANGED: u16 = 4001;
const SESSION_EXPIRED: u16 = 4002;
const CLOSE_REPLY_WAIT: Duration = Duration::from_secs(2);
const RULE_FRAMES: &str = "rules";

#[derive(Debug, Clone)]
pub(crate) struct Ended {
    pub(crate) member: String,
    pub(crate) why: EndedWhy,
    pub(crate) session: Option<String>,
}

impl Ended {
    fn reaches(&self, reader: &Member) -> bool {
        self.member == reader.id && (self.session.is_none() || self.session == reader.session)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndedWhy {
    Revoked,
    RightsChanged,
}

impl EndedWhy {
    fn close_frame(self) -> CloseFrame {
        let (code, reason) = match self {
            Self::Revoked => (close_code::POLICY, "revoked"),
            Self::RightsChanged => (RIGHTS_CHANGED, "rights changed"),
        };
        CloseFrame {
            code,
            reason: reason.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Next {
    Event(Event),
    Closed,
    RightsChanged,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RuleNext {
    Frame(RuleFrame),
    Event(Event),
    Closed,
    RightsChanged,
}

#[derive(Deserialize)]
pub(crate) struct StreamQuery {
    after: Option<i64>,
    #[serde(default)]
    frames: Option<String>,
}

impl StreamQuery {
    fn wants_rule_frames(&self) -> bool {
        self.frames
            .as_deref()
            .is_some_and(|frames| frames.split(',').any(|f| f.trim() == RULE_FRAMES))
    }
}

pub(crate) async fn stream(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<StreamQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    let signed = authorize(&s.store.lock().unwrap(), &headers, Need::Signed);
    let reader = match signed.and_then(Principal::into_member) {
        Ok(m) => m,
        Err(e) => return <(StatusCode, String)>::from(e).into_response(),
    };
    let appended = s.appended.subscribe();
    let ended = s.ended.subscribe();
    let frames = q.wants_rule_frames().then(|| s.rule_frames.subscribe());
    ws.on_upgrade(move |socket| feed(s, (appended, ended, frames), reader, q.after, socket))
}

async fn close(mut socket: WebSocket, frame: CloseFrame) {
    if socket.send(Message::Close(Some(frame))).await.is_err() {
        return;
    }
    let _ = tokio::time::timeout(CLOSE_REPLY_WAIT, async {
        while let Some(Ok(message)) = socket.recv().await {
            if matches!(message, Message::Close(_)) {
                break;
            }
        }
    })
    .await;
}

fn session_close(s: &Shared, reader: &Member) -> Option<CloseFrame> {
    let session = reader.session.as_deref()?;
    let state = s.store.lock().unwrap().session_state(session);
    match state {
        Ok(SessionState::Live) => None,
        Ok(SessionState::Expired) => Some(CloseFrame {
            code: SESSION_EXPIRED,
            reason: "access token expired".into(),
        }),
        Ok(SessionState::Gone) | Err(_) => Some(EndedWhy::Revoked.close_frame()),
    }
}

async fn send(socket: &mut WebSocket, event: &Event) -> Result<()> {
    let text = serde_json::to_string(event)?;
    socket.send(Message::Text(text.into())).await?;
    Ok(())
}

async fn send_frame(socket: &mut WebSocket, frame: &RuleFrame) -> Result<()> {
    let text = serde_json::to_string(frame)?;
    socket.send(Message::Text(text.into())).await?;
    Ok(())
}

async fn next_frame(frames: &mut Option<Receiver<Sent>>) -> Result<Sent, RecvError> {
    match frames {
        Some(frames) => frames.recv().await,
        None => std::future::pending().await,
    }
}

async fn feed(
    s: Shared,
    (mut appended, mut ended, mut frames): (
        Receiver<Event>,
        Receiver<Ended>,
        Option<Receiver<Sent>>,
    ),
    reader: Member,
    after: Option<i64>,
    mut socket: WebSocket,
) {
    let reads = reader.holds(Permission::ChannelsRead);
    let backlog = match after {
        Some(after) if reads => s.store.lock().unwrap().seen_after(&reader.id, after),
        _ => Ok(Vec::new()),
    };
    let Ok(backlog) = backlog else { return };
    let mut last = after.unwrap_or(0);
    for event in backlog {
        last = event.seq;
        if send(&mut socket, &event).await.is_err() {
            return;
        }
    }
    let mut ping = tokio::time::interval(s.ping_every);
    ping.tick().await;
    loop {
        tokio::select! {
            got = appended.recv() => {
                let event = match got {
                    Ok(event) => event,
                    Err(RecvError::Lagged(_)) | Err(RecvError::Closed) => return,
                };
                if !reads || event.seq <= last {
                    continue;
                }
                let sees = s.store.lock().unwrap().sees(&reader.id, &event.channel);
                if !sees.unwrap_or(false) {
                    continue;
                }
                last = event.seq;
                if send(&mut socket, &event).await.is_err() {
                    return;
                }
            }
            got = next_frame(&mut frames) => {
                let Ok(sent) = got else { return };
                if !sent.reaches(&reader) {
                    continue;
                }
                if send_frame(&mut socket, &sent.frame).await.is_err() {
                    return;
                }
            }
            gone = ended.recv() => match gone {
                Ok(e) if !e.reaches(&reader) => {}
                Ok(e) => return close(socket, e.why.close_frame()).await,
                Err(_) => return,
            },
            incoming = socket.recv() => match incoming {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return,
                Some(Ok(_)) => {}
            },
            _ = ping.tick() => {
                if let Some(frame) = session_close(&s, &reader) {
                    return close(socket, frame).await;
                }
                if socket.send(Message::Ping(Default::default())).await.is_err() {
                    return;
                }
            }
        }
    }
}

pub struct Subscription {
    socket: WebSocketStream<Box<dyn Io>>,
}

enum Incoming {
    Text(String),
    Closed,
    RightsChanged,
}

impl Subscription {
    pub(crate) async fn open(endpoint: &Endpoint, token: &str, after: Option<i64>) -> Result<Self> {
        let query = after.map(|a| format!("?after={a}")).unwrap_or_default();
        Self::open_at(endpoint, token, &query).await
    }

    async fn open_at(endpoint: &Endpoint, token: &str, query: &str) -> Result<Self> {
        let io = endpoint.connect().await?;
        let scheme = if endpoint.tls { "wss" } else { "ws" };
        let mut request =
            format!("{scheme}://{}/stream{query}", endpoint.authority).into_client_request()?;
        request.headers_mut().insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {token}"))?,
        );
        request
            .headers_mut()
            .insert(PROTOCOL_HEADER, HeaderValue::from(HUB_PROTOCOL));
        request
            .headers_mut()
            .insert(VERSION_HEADER, HeaderValue::from_static(BERTH_VERSION));
        let (socket, _) = tokio_tungstenite::client_async(request, io)
            .await
            .context("the hub refused the event stream")?;
        Ok(Self { socket })
    }

    pub async fn next(&mut self) -> Result<Next> {
        Ok(match self.incoming().await? {
            Incoming::Text(text) => Next::Event(serde_json::from_str(&text)?),
            Incoming::Closed => Next::Closed,
            Incoming::RightsChanged => Next::RightsChanged,
        })
    }

    async fn incoming(&mut self) -> Result<Incoming> {
        loop {
            let Ok(incoming) = tokio::time::timeout(SILENT_HUB, self.socket.next()).await else {
                bail!("the hub went silent");
            };
            match incoming {
                Some(Ok(tungstenite::Message::Close(Some(frame))))
                    if u16::from(frame.code) == RIGHTS_CHANGED =>
                {
                    return Ok(Incoming::RightsChanged)
                }
                None | Some(Ok(tungstenite::Message::Close(_))) => return Ok(Incoming::Closed),
                Some(Ok(tungstenite::Message::Text(text))) => {
                    return Ok(Incoming::Text(String::from(&*text)))
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(e.into()),
            }
        }
    }
}

pub struct RuleSubscription {
    events: Subscription,
}

impl RuleSubscription {
    pub(crate) async fn open(endpoint: &Endpoint, token: &str) -> Result<Self> {
        let query = format!("?frames={RULE_FRAMES}");
        Ok(Self {
            events: Subscription::open_at(endpoint, token, &query).await?,
        })
    }

    pub async fn next(&mut self) -> Result<RuleNext> {
        Ok(match self.events.incoming().await? {
            Incoming::Text(text) => {
                let value: Value = serde_json::from_str(&text)?;
                if value.get("frame").is_some() {
                    RuleNext::Frame(serde_json::from_value(value)?)
                } else {
                    RuleNext::Event(serde_json::from_value(value)?)
                }
            }
            Incoming::Closed => RuleNext::Closed,
            Incoming::RightsChanged => RuleNext::RightsChanged,
        })
    }
}
