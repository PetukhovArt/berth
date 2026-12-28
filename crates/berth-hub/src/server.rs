use crate::auth::config::AuthConfig;
use crate::auth::flow::{self, Auth};
use crate::auth::identities;
use crate::context::{self, Touched};
use crate::hub_store::{smart_http, HubStore};
use crate::machines::MachinesSeen;
use crate::models::{Keyring, SecretKey};
use crate::presence::{Presence, Present, PRESENCE_TTL};
use crate::protocol::{
    HubVersion, Peer, CAPABILITIES, HUB_PROTOCOL, PROTOCOL_HEADER, UNVERSIONED_BERTH,
    VERSION_HEADER,
};
use crate::rights::{authorize, Need, Permission};
use crate::rules::frame::Sent;
use crate::sandbox::provider::Sandboxes;
use crate::store::{
    has_tag, Event, Store, KIND_ANSWER, KIND_MESSAGE, KIND_REQUEST, KIND_SETTLED, RULE_TAG,
};
use crate::stream::{Ended, EndedWhy, PING_EVERY};
use crate::tls::{acceptor, TlsFiles, TlsListener};
use anyhow::Result;
use axum::extract::{DefaultBodyLimit, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::IntoFuture;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const APPENDED_BACKLOG: usize = 256;
const ENDED_BACKLOG: usize = 16;
const RULE_FRAMES_BACKLOG: usize = 256;

#[derive(Clone)]
pub(crate) struct Shared {
    pub(crate) store: Arc<Mutex<Store>>,
    presence: Arc<Mutex<Presence>>,
    pub(crate) machines_seen: Arc<Mutex<MachinesSeen>>,
    pub(crate) touched: Arc<Mutex<Touched>>,
    pub(crate) hub_store: Arc<HubStore>,
    pub(crate) appended: tokio::sync::broadcast::Sender<Event>,
    pub(crate) rule_frames: tokio::sync::broadcast::Sender<Sent>,
    pub(crate) ended: tokio::sync::broadcast::Sender<Ended>,
    pub(crate) auth: Arc<Auth>,
    pub(crate) ping_every: Duration,
    protocol: u32,
}

impl Shared {
    pub(crate) fn end(&self, ended: Ended) {
        if ended.why == EndedWhy::Revoked {
            self.presence
                .lock()
                .unwrap()
                .report(&ended.member, HashMap::new());
        }
        let _ = self.ended.send(ended);
    }
}

pub(crate) type Reply = Result<Json<Value>, (StatusCode, String)>;

pub struct Hub {
    pub addr: SocketAddr,
    pub admin_token: String,
    pub task: tokio::task::JoinHandle<()>,
    pub(crate) store: std::sync::Weak<Mutex<Store>>,
}

#[derive(Clone)]
pub struct Options {
    pub admin_token: Option<String>,
    pub tls: Option<TlsFiles>,
    pub presence_ttl: Duration,
    pub auth: Option<AuthConfig>,
    pub ping_every: Duration,
    pub protocol: u32,
    pub personal_hub: bool,
    pub secret_key: SecretKey,
    pub channel_write_check: Option<fn() -> Result<()>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            admin_token: None,
            tls: None,
            presence_ttl: PRESENCE_TTL,
            auth: None,
            ping_every: PING_EVERY,
            protocol: HUB_PROTOCOL,
            personal_hub: false,
            secret_key: SecretKey::Unset,
            channel_write_check: None,
        }
    }
}

pub async fn serve(
    db: &Path,
    bind: SocketAddr,
    admin_token: Option<String>,
    tls: Option<TlsFiles>,
) -> Result<Hub> {
    serve_with(
        db,
        bind,
        Options {
            admin_token,
            tls,
            ..Options::default()
        },
    )
    .await
}

pub async fn serve_with_ttl(
    db: &Path,
    bind: SocketAddr,
    admin_token: Option<String>,
    presence_ttl: Duration,
) -> Result<Hub> {
    serve_with(
        db,
        bind,
        Options {
            admin_token,
            presence_ttl,
            ..Options::default()
        },
    )
    .await
}

pub async fn serve_with(db: &Path, bind: SocketAddr, options: Options) -> Result<Hub> {
    let acceptor = options.tls.as_ref().map(acceptor).transpose()?;
    let auth = options.auth.unwrap_or_default();
    auth.check_transport(acceptor.is_some())?;
    let store_mirror = if options.personal_hub {
        None
    } else {
        auth.store_mirror.clone()
    };
    if let Some(mirror) = &store_mirror {
        tracing::info!(mirror = %mirror.url, "Hub Store: mirroring `main` to the forge");
    }
    let sandboxes = if options.personal_hub {
        Vec::new()
    } else {
        auth.sandboxes.clone()
    };
    let secret_key = match options.secret_key {
        SecretKey::Unset => auth.secret_key.clone(),
        given => given,
    };
    let auth = Arc::new(Auth::new(auth)?);
    let mut store = Store::open(db)?;
    store.personal_hub = options.personal_hub;
    store.channel_write_check = options.channel_write_check;
    store.keyring = Keyring::of(secret_key, db);
    store.sandboxes = Arc::new(Sandboxes::beside(db, sandboxes));
    let admin_token = store.admin_token(options.admin_token)?;
    let presence_ttl = options.presence_ttl;
    let state = Shared {
        store: Arc::new(Mutex::new(store)),
        presence: Arc::new(Mutex::new(Presence::new(presence_ttl))),
        machines_seen: Arc::new(Mutex::new(MachinesSeen::new(presence_ttl))),
        touched: Arc::new(Mutex::new(Touched::new(presence_ttl))),
        hub_store: Arc::new(HubStore::beside(db, store_mirror)),
        appended: tokio::sync::broadcast::channel(APPENDED_BACKLOG).0,
        rule_frames: tokio::sync::broadcast::channel(RULE_FRAMES_BACKLOG).0,
        ended: tokio::sync::broadcast::channel(ENDED_BACKLOG).0,
        auth,
        ping_every: options.ping_every,
        protocol: options.protocol,
    };
    let executor = {
        let rules = crate::rules::run::execute(state.clone());
        let sandboxes = crate::sandbox::keep(state.clone());
        let factory = crate::factory::export(state.clone(), db.to_path_buf());
        async move {
            tokio::join!(rules, sandboxes, factory);
        }
    };
    let store = Arc::downgrade(&state.store);
    let app = Router::new()
        .route("/pair", post(pair))
        .route("/auth/providers", get(flow::providers))
        .route("/auth/token", post(flow::token))
        .route("/auth/revoke", post(flow::revoke))
        .route("/auth/identities/unlink", post(flow::unlink))
        .route("/admin", get(crate::admin::view))
        .route("/admin/change", post(crate::admin::change))
        .route("/instruct/ceiling", post(crate::ceiling::allowed))
        .route("/agents", post(agent))
        .route("/me", get(me))
        .route("/org", get(crate::org::view))
        .route("/org/projects/resolve", post(crate::org::resolve))
        .route("/org/change", post(crate::org::change))
        .route(
            "/org/proposals",
            get(crate::org::proposals).post(crate::org::propose),
        )
        .route("/org/proposals/apply", post(crate::org::apply_proposal))
        .route(
            "/rules",
            get(crate::rules::list).post(crate::rules::publish),
        )
        .route("/rules/delete", post(crate::rules::delete))
        .route("/rules/status", post(crate::rules::status::set))
        .route("/rules/canvas", get(crate::rules::canvas::view))
        .route("/rules/dispatch", get(crate::rules::run::dispatch))
        .route("/rules/inbound", post(crate::rules::run::inbound))
        .route("/work-items", get(crate::work_items::list))
        .route("/work-items/log", get(crate::work_items::one))
        .route("/work-items/retry", post(crate::rules::retry::retry))
        .route("/work-items/decision", post(crate::work_items::decide))
        .route("/work-items/role", post(crate::role_follow::signal))
        .route("/factory", get(crate::factory::view))
        .route(
            "/rules/dispatch/done",
            post(crate::rules::run::dispatch_done),
        )
        .route("/channels", get(channels).post(create_channel))
        .route("/channels/members", post(add_member))
        .route("/channels/leave", post(leave_channel))
        .route("/channels/delete", post(delete_channel))
        .route("/events", get(read).post(post_event))
        .route("/mentions", get(mentions))
        .route("/presence", get(presence).post(report_presence))
        .route("/notes", get(context::notes).post(context::post_note))
        .route(
            "/touched",
            get(context::touched).post(context::report_touched),
        )
        .route("/store", get(crate::hub_store::view))
        .route("/store/tree", get(crate::hub_store::tree))
        .route("/store/file", get(crate::hub_store::file))
        .route("/store/commit", post(crate::hub_store::commit))
        .route("/models", get(crate::models::view))
        .route("/models/change", post(crate::models::change))
        .route("/models/lease", post(crate::models::lease))
        .route(
            "/models/usage",
            get(crate::models::usage_view).post(crate::models::usage_report),
        )
        .route(
            "/models/usage/v2",
            post(crate::models::usage_events::ingest).layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route(
            "/models/usage/v2/view",
            post(crate::models::usage_events::view).layer(DefaultBodyLimit::max(1024)),
        )
        .route("/machines", get(crate::machines::list))
        .route("/machines/register", post(crate::machines::register))
        .route("/machines/change", post(crate::machines::change))
        .route("/machines/place", post(crate::machine_work::place))
        .route("/machines/placed", get(crate::machine_work::placed))
        .route("/machines/work", get(crate::machine_work::work))
        .route("/machines/work/done", post(crate::machine_work::work_done))
        .route("/sandboxes/ended", post(crate::sandbox::ended))
        .route("/stream", get(crate::stream::stream))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            check_protocol,
        ))
        .route("/version", get(version))
        .route("/auth/start", get(flow::start))
        .route("/auth/callback", get(flow::callback))
        .route(smart_http::INFO_REFS, get(smart_http::info_refs))
        .route(
            smart_http::UPLOAD_PACK,
            post(smart_http::upload_pack).layer(DefaultBodyLimit::max(smart_http::REQUEST_MAX)),
        )
        .route(
            smart_http::RECEIVE_PACK,
            post(smart_http::receive_pack).layer(DefaultBodyLimit::max(smart_http::PUSH_MAX)),
        )
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(bind).await?;
    let addr = listener.local_addr()?;
    let task = match acceptor {
        Some(acceptor) => {
            let listener = TlsListener::new(listener, acceptor)?;
            tokio::spawn(async move {
                tokio::select! {
                    served = axum::serve(listener, app).into_future() => if let Err(e) = served {
                        tracing::error!("hub stopped: {e}");
                    },
                    () = executor => {}
                }
            })
        }
        None => tokio::spawn(async move {
            tokio::select! {
                served = axum::serve(listener, app).into_future() => if let Err(e) = served {
                    tracing::error!("hub stopped: {e}");
                },
                () = executor => {}
            }
        }),
    };
    Ok(Hub {
        addr,
        admin_token,
        task,
        store,
    })
}

async fn version(State(s): State<Shared>) -> Json<HubVersion> {
    let mut version = HubVersion::of(s.protocol);
    version.capabilities = CAPABILITIES.map(String::from).to_vec();
    Json(version)
}

fn caller(headers: &HeaderMap) -> Peer {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    Peer {
        protocol: text(PROTOCOL_HEADER)
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0),
        version: text(VERSION_HEADER).unwrap_or(UNVERSIONED_BERTH).into(),
    }
}

async fn check_protocol(State(s): State<Shared>, request: Request, next: Next) -> Response {
    let hub = HubVersion::of(s.protocol);
    let Some(refusal) = hub.refusal_for(caller(request.headers())) else {
        return next.run(request).await;
    };
    let mut response = (StatusCode::UPGRADE_REQUIRED, refusal.to_string()).into_response();
    let headers = response.headers_mut();
    headers.insert(PROTOCOL_HEADER, HeaderValue::from(hub.protocol));
    if let Ok(version) = HeaderValue::from_str(&hub.version) {
        headers.insert(VERSION_HEADER, version);
    }
    response
}

pub(crate) fn fail(status: StatusCode, e: impl std::fmt::Display) -> (StatusCode, String) {
    (status, e.to_string())
}

pub(crate) fn denied(e: anyhow::Error) -> (StatusCode, String) {
    fail(StatusCode::FORBIDDEN, e)
}

#[derive(Deserialize)]
struct PairBody {
    name: String,
}

async fn pair(State(s): State<Shared>, Json(b): Json<PairBody>) -> Reply {
    let store = s.store.lock().unwrap();
    let (id, token) = store
        .admit_device(&b.name)
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({ "id": id, "token": token })))
}

#[derive(Deserialize)]
struct AgentBody {
    name: String,
    #[serde(default)]
    display: Option<String>,
}

async fn agent(State(s): State<Shared>, headers: HeaderMap, Json(b): Json<AgentBody>) -> Reply {
    let store = s.store.lock().unwrap();
    let owner = authorize(&store, &headers, Permission::AgentsJoin)?.into_member()?;
    let id = store
        .ensure_agent(&owner.id, &b.name, b.display.as_deref())
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!({ "id": id })))
}

async fn channels(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let store = s.store.lock().unwrap();
    let m = authorize(&store, &headers, Permission::ChannelsRead)?.into_member()?;
    let rows = store
        .channels(&m.id)
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!(rows)))
}

#[derive(Deserialize)]
struct ChannelBody {
    key: String,
    #[serde(default)]
    shared: bool,
}

async fn create_channel(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<ChannelBody>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let who = authorize(&store, &headers, Permission::ChannelsCreate)?;
    if b.shared {
        who.require(Permission::AdminManage)?;
    }
    let m = who.into_member()?;
    store.create_channel(&b.key, &m.id).map_err(denied)?;
    if b.shared {
        store
            .share_channel(&b.key)
            .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct KeyBody {
    key: String,
}

async fn leave_channel(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<KeyBody>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let m = authorize(&store, &headers, Need::Signed)?.into_member()?;
    store
        .leave_channel(&b.key, &m.id)
        .map_err(|e| fail(StatusCode::CONFLICT, e))?;
    Ok(Json(json!({ "ok": true })))
}

async fn delete_channel(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<KeyBody>,
) -> Reply {
    let mut store = s.store.lock().unwrap();
    let m = authorize(&store, &headers, Need::Signed)?.into_member()?;
    store.delete_channel(&m, &b.key)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct AddMemberBody {
    key: String,
    member: String,
}

async fn add_member(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<AddMemberBody>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let m = authorize(&store, &headers, Permission::ChannelsInvite)?.into_member()?;
    store.add_member(&b.key, &m.id, &b.member).map_err(denied)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct PostBody {
    channel: String,
    content: String,
    #[serde(default = "message_kind")]
    kind: u32,
    #[serde(default)]
    tags: Vec<Vec<String>>,
    #[serde(default)]
    as_agent: Option<String>,
}

fn message_kind() -> u32 {
    KIND_MESSAGE
}

fn kind_allowed(kind: u32, as_agent: bool) -> bool {
    match kind {
        KIND_MESSAGE => true,
        KIND_REQUEST | KIND_SETTLED => as_agent,
        KIND_ANSWER => !as_agent,
        _ => false,
    }
}

async fn post_event(State(s): State<Shared>, headers: HeaderMap, Json(b): Json<PostBody>) -> Reply {
    if !kind_allowed(b.kind, b.as_agent.is_some()) {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            format!("event kind {} is not allowed here", b.kind),
        ));
    }
    if has_tag(&b.tags, RULE_TAG) {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            format!("the tag `{RULE_TAG}` is for posts of the hub's own rules"),
        ));
    }
    let store = s.store.lock().unwrap();
    let m = authorize(&store, &headers, Permission::ChannelsPost)?.into_member()?;
    let author = m.acting_for(&store, b.as_agent.as_deref())?;
    let mut tags = b.tags.clone();
    if b.kind == KIND_MESSAGE {
        for tag in store
            .mention_tags(&b.channel, &author, &b.content)
            .map_err(denied)?
        {
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
    }
    let event = store
        .post(&b.channel, &author, b.kind, &b.content, &tags)
        .map_err(denied)?;
    let _ = s.appended.send(event.clone());
    Ok(Json(json!(event)))
}

async fn me(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let store = s.store.lock().unwrap();
    let m = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let mut reply = json!(m.me());
    reply["session"] = json!(m.session);
    reply["identities"] = json!(identities::of_member(&store.db, &m.id)
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?);
    Ok(Json(reply))
}

#[derive(Deserialize)]
struct MentionsQuery {
    #[serde(default)]
    after: i64,
}

async fn mentions(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<MentionsQuery>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let m = authorize(&store, &headers, Permission::ChannelsRead)?.into_member()?;
    if !m.holds(Permission::AgentsJoin) {
        return Ok(Json(json!([])));
    }
    let rows = store
        .mentions(&m.id, q.after)
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!(rows)))
}

#[derive(Deserialize)]
struct ReadQuery {
    channel: String,
    #[serde(default)]
    after: i64,
    #[serde(default)]
    as_agent: Option<String>,
}

async fn read(State(s): State<Shared>, headers: HeaderMap, Query(q): Query<ReadQuery>) -> Reply {
    let store = s.store.lock().unwrap();
    let m = authorize(&store, &headers, Permission::ChannelsRead)?.into_member()?;
    let reader = m.acting_for(&store, q.as_agent.as_deref())?;
    let events = store
        .read_after(&q.channel, &reader, q.after)
        .map_err(denied)?;
    Ok(Json(json!(events)))
}

#[derive(Deserialize)]
struct ReportBody {
    channels: HashMap<String, Vec<String>>,
}

async fn report_presence(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<ReportBody>,
) -> Reply {
    let (id, known) = {
        let store = s.store.lock().unwrap();
        let m = authorize(&store, &headers, Permission::ChannelsRead)?.into_member()?;
        let mut known = HashMap::new();
        for (key, agents) in b.channels {
            if store.is_member(&key, &m.id).map_err(denied)? {
                known.insert(key, agents);
            }
        }
        (m.id, known)
    };
    s.presence.lock().unwrap().report(&id, known);
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct PresenceQuery {
    channel: String,
}

async fn presence(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<PresenceQuery>,
) -> Reply {
    let here: Vec<Present> = {
        let store = s.store.lock().unwrap();
        let m = authorize(&store, &headers, Permission::ChannelsRead)?.into_member()?;
        if !store.is_member(&q.channel, &m.id).map_err(denied)? {
            return Err(denied(anyhow::anyhow!("not a member of this channel")));
        }
        let ids = s.presence.lock().unwrap().on(&q.channel);
        ids.into_iter()
            .map(|(member, agents)| Present {
                name: store.member_name(&member).unwrap_or_default(),
                member,
                agents,
            })
            .collect()
    };
    Ok(Json(json!(here)))
}
