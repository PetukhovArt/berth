use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::body::Bytes;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{header, HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

use crate::connectors::Connectors;
use crate::push::{Push, Subscription};
use crate::remote_devices::{self, Device, DeviceInfo, Pairing, Scope};
use crate::rpc::{Client, Outbox};
use crate::settings;

mod approval;
#[cfg(debug_assertions)]
mod hmr;
pub use approval::AccessRequest;
mod routes;
mod share;

const COOKIE: &str = if cfg!(debug_assertions) {
    "berth_remote_dev"
} else {
    "berth_remote"
};
const COOKIE_MAX_AGE: u32 = 30 * 24 * 60 * 60;
const WS_PATH: &str = "/__berth/ws";
const HEALTH_PATH: &str = "/__berth/health";
const ROUTES_PATH: &str = "/__berth/routes";
const PUSH_PATH: &str = "/__berth/push/{op}";
const SHARE_PATH: &str = "/__berth/share";
const SHARE_DIFF_PATH: &str = "/__berth/share/diff";
const PREVIEW_ROUTE: &str = "/__berth/preview/{token}/{*rel}";
const PREVIEW_PREFIX: &str = "/__berth/preview/";
const PUSH_BODY_LIMIT: usize = 4096;
const POLL: Duration = Duration::from_secs(1);
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
const AUTH_REJECTED: u16 = 4401;
const DEVICE_REVOKED: u16 = 4403;
const FAIL_WINDOW: Duration = Duration::from_secs(60);
const FAIL_LIMIT: u32 = 5;
const DEFAULT_PORT: u16 = 4477;
const INLINE: [&str; 10] = [
    "berth_watch",
    "berth_attach",
    "berth_input",
    "berth_resize",
    "berth_detach",
    "berth_mark_seen",
    "berth_prewarm",
    "settings_watch",
    "fs_watch",
    "fs_unwatch",
];
const HOME_SCREEN_HEAD: &str = concat!("<head>", include_str!("remote/home-screen.html"));
const REMOTE_MARKER: &str = concat!(
    "<head><meta name=\"berth-remote\" content=\"1\">",
    include_str!("remote/home-screen.html")
);
const SHARE_MARKER: &str =
    "<head><meta name=\"berth-remote\" content=\"1\"><meta name=\"berth-share\" content=\"1\">";
const DENIED_PAGE: &str = "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width\"><title>Berth</title><body style=\"font-family:system-ui;padding:2rem;background:#111;color:#ddd\"><h1>Berth</h1><p>Open the pairing link or scan the QR code from Berth settings → Remote access.</p><p>Откройте ссылку подключения или отсканируйте QR-код в настройках Berth → Удалённый доступ.</p>";

pub struct WebAsset {
    pub bytes: Vec<u8>,
    pub mime: String,
}

pub type AssetFn = Arc<dyn Fn(&str) -> Option<WebAsset> + Send + Sync>;

pub enum WebSource {
    Proxy(String),
    Assets(AssetFn),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Bind {
    #[default]
    Localhost,
    Lan,
    Tailscale,
    #[serde(rename = "tailscale-https")]
    TailscaleHttps,
    #[serde(skip)]
    Fixed(IpAddr),
}

pub struct Pinned {
    pub addr: SocketAddr,
    pub public_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Config {
    enabled: bool,
    bind: Bind,
    port: u16,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Problem {
    TailscaleMissing,
    ServeFailed { message: String },
    BindFailed { message: String },
    TokenStore { message: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientInfo {
    id: u64,
    address: String,
    agent: String,
    device: String,
    connected_at: u64,
}

#[derive(Debug, Serialize)]
pub struct RemoteStatus {
    enabled: bool,
    running: bool,
    problem: Option<Problem>,
    urls: Vec<String>,
    pairing_url: Option<String>,
    qr_svg: Option<String>,
    clients: Vec<ClientInfo>,
    devices: Vec<DeviceInfo>,
}

struct Server {
    addr: SocketAddr,
    urls: Vec<String>,
    serve: bool,
    task: JoinHandle<()>,
}

#[derive(Default)]
struct Live {
    approvals: approval::Queue,
    enabled: bool,
    server: Option<Server>,
    problem: Option<Problem>,
    clients: HashMap<u64, ClientInfo>,
}

enum Auth {
    Granted,
    Denied,
    Blocked,
}

struct Shared {
    connectors: Arc<Connectors>,
    web: WebSource,
    http: reqwest::Client,
    push: Push,
    devices: Mutex<Option<Vec<Device>>>,
    revoked: watch::Sender<u64>,
    live: Mutex<Live>,
    failures: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    epoch: watch::Sender<u64>,
    next_client: AtomicU64,
    applying: tokio::sync::Mutex<()>,
    pinned: Option<Pinned>,
    feed: share::Feed,
}

#[derive(Clone)]
pub struct Remote(Arc<Shared>);

#[derive(Clone)]
struct Ctx {
    shared: Arc<Shared>,
    epoch: u64,
    forwarded: bool,
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn read_config() -> Config {
    let value: Value = serde_json::from_str(&settings::settings_text()).unwrap_or(Value::Null);
    let enabled = value
        .get("remote.enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let bind = value
        .get("remote.bind")
        .cloned()
        .and_then(|bind| serde_json::from_value(bind).ok())
        .unwrap_or_default();
    let port = value
        .get("remote.port")
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port >= 1024)
        .unwrap_or(DEFAULT_PORT);
    Config {
        enabled,
        bind,
        port,
    }
}

fn route_source(target: Ipv4Addr) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((target, 53)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

fn is_tailscale(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

fn tailscale_ip() -> Option<Ipv4Addr> {
    route_source(Ipv4Addr::new(100, 100, 100, 100)).filter(|ip| is_tailscale(*ip))
}

fn lan_ip() -> Option<Ipv4Addr> {
    route_source(Ipv4Addr::new(8, 8, 8, 8)).filter(|ip| !is_tailscale(*ip))
}

fn plan(config: Config) -> Result<(SocketAddr, Vec<String>), Problem> {
    let port = config.port;
    let url = |ip: Ipv4Addr| format!("http://{ip}:{port}/");
    let every = || {
        let mut urls: Vec<String> = lan_ip()
            .into_iter()
            .chain(tailscale_ip())
            .map(url)
            .collect();
        urls.push(url(Ipv4Addr::LOCALHOST));
        urls
    };
    match config.bind {
        Bind::Localhost => Ok((
            SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            vec![url(Ipv4Addr::LOCALHOST)],
        )),
        Bind::Tailscale => tailscale_ip()
            .map(|ip| (SocketAddr::from((ip, port)), vec![url(ip)]))
            .ok_or(Problem::TailscaleMissing),
        Bind::TailscaleHttps => Ok((SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Vec::new())),
        Bind::Lan => Ok((SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)), every())),
        Bind::Fixed(ip) => {
            let addr = SocketAddr::new(ip, port);
            let urls = if ip.is_unspecified() {
                every()
            } else {
                vec![format!("http://{addr}/")]
            };
            Ok((addr, urls))
        }
    }
}

async fn health() -> Response {
    plain(StatusCode::OK)
}

fn fresh_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn qr_svg(text: &str) -> Option<String> {
    use qrcode::render::svg;
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    Some(
        code.render::<svg::Color>()
            .min_dimensions(220, 220)
            .dark_color(svg::Color("#000000"))
            .light_color(svg::Color("#ffffff"))
            .build(),
    )
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| {
            pair.trim()
                .strip_prefix(COOKIE)
                .and_then(|rest| rest.strip_prefix('='))
                .map(str::to_owned)
        })
}

fn query_token(uri: &Uri) -> Option<String> {
    uri.query()?
        .split('&')
        .find_map(|pair| pair.strip_prefix("token="))
        .map(str::to_owned)
}

fn forwarded_ip(headers: &HeaderMap) -> Option<IpAddr> {
    headers
        .get("x-forwarded-for")?
        .to_str()
        .ok()?
        .rsplit(',')
        .next()?
        .trim()
        .parse()
        .ok()
}

fn client_ip(ctx: &Ctx, peer: SocketAddr, headers: &HeaderMap) -> IpAddr {
    if ctx.forwarded && peer.ip().is_loopback() {
        forwarded_ip(headers).unwrap_or_else(|| peer.ip())
    } else {
        peer.ip()
    }
}

fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let host = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok());
    let origin_host = origin
        .to_str()
        .ok()
        .and_then(|origin| origin.split_once("://"))
        .map(|(_, rest)| rest.trim_end_matches('/'));
    origin_host.is_some() && origin_host == host
}

fn plain(status: StatusCode) -> Response {
    status.into_response()
}

fn session_cookie(token: &str, secure: bool) -> String {
    format!(
        "{COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={COOKIE_MAX_AGE}{}",
        if secure { "; Secure" } else { "" }
    )
}

fn denied() -> Response {
    let mut response = (StatusCode::UNAUTHORIZED, DENIED_PAGE).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response
}

fn harden(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        header::HeaderValue::from_static("DENY"),
    );
    response
}

impl Shared {
    fn config(&self) -> Config {
        match &self.pinned {
            Some(pinned) => Config {
                enabled: true,
                bind: Bind::Fixed(pinned.addr.ip()),
                port: pinned.addr.port(),
            },
            None => read_config(),
        }
    }

    fn public_urls(&self) -> Option<Vec<String>> {
        let url = self.pinned.as_ref()?.public_url.as_deref()?;
        Some(vec![format!("{}/", url.trim_end_matches('/'))])
    }

    fn with_devices<T>(&self, work: impl FnOnce(&mut Vec<Device>) -> T) -> Result<T, String> {
        let mut slot = guard(&self.devices);
        if slot.is_none() {
            *slot = Some(remote_devices::load(now_ms(), fresh_token)?);
        }
        slot.as_mut()
            .map(work)
            .ok_or_else(|| crate::host_text!("deviceListUnavailable"))
    }

    fn issue_device(&self, name: &str, scope: Scope) -> Result<String, String> {
        let token = fresh_token()?;
        self.with_devices(|devices| {
            devices.push(remote_devices::fresh(
                devices,
                name,
                scope,
                token.clone(),
                now_ms(),
            ));
            if let Err(error) = remote_devices::save(devices) {
                devices.pop();
                return Err(error);
            }
            Ok(token)
        })?
    }

    fn token(&self) -> Result<String, String> {
        self.with_devices(|devices| {
            devices
                .iter()
                .find(|device| device.scope == Scope::Full)
                .map(|device| device.token.clone())
        })?
        .ok_or_else(|| crate::host_text!("noFullAccessDevice"))
    }

    fn identify(&self, presented: &str) -> Option<Device> {
        self.with_devices(|devices| {
            devices.iter().fold(None, |found, device| {
                if same(&device.token, presented) {
                    Some(device.clone())
                } else {
                    found
                }
            })
        })
        .ok()
        .flatten()
    }

    fn has_device(&self, id: u64) -> bool {
        self.with_devices(|devices| devices.iter().any(|device| device.id == id))
            .unwrap_or(false)
    }

    fn check(&self, ip: IpAddr, presented: &str) -> Auth {
        let mut failures = guard(&self.failures);
        let now = Instant::now();
        failures.retain(|_, (_, since)| now.duration_since(*since) < FAIL_WINDOW);
        if failures
            .get(&ip)
            .is_some_and(|(count, _)| *count >= FAIL_LIMIT)
        {
            return Auth::Blocked;
        }
        let granted = self.identify(presented).is_some();
        if granted {
            failures.remove(&ip);
            Auth::Granted
        } else {
            failures.entry(ip).or_insert((0, now)).0 += 1;
            Auth::Denied
        }
    }

    fn register(&self, ip: IpAddr, agent: String, device: String) -> u64 {
        let id = self.next_client.fetch_add(1, Ordering::Relaxed) + 1;
        guard(&self.live).clients.insert(
            id,
            ClientInfo {
                id,
                address: ip.to_string(),
                agent,
                device,
                connected_at: now_ms(),
            },
        );
        id
    }

    fn unregister(&self, id: u64) {
        guard(&self.live).clients.remove(&id);
    }

    fn stop(&self, live: &mut Live) {
        live.approvals = approval::Queue::default();
        if let Some(server) = live.server.take() {
            server.task.abort();
            if server.serve {
                crate::tailscale::unserve();
            }
        }
        self.epoch.send_modify(|epoch| *epoch += 1);
        live.clients.clear();
    }
}

impl Ctx {
    fn current(&self) -> bool {
        *self.shared.epoch.borrow() == self.epoch
    }
}

impl Remote {
    pub fn new(connectors: Arc<Connectors>, web: WebSource) -> Self {
        Self::build(connectors, web, None)
    }

    pub fn pinned(connectors: Arc<Connectors>, web: WebSource, pinned: Pinned) -> Self {
        Self::build(connectors, web, Some(pinned))
    }

    fn build(connectors: Arc<Connectors>, web: WebSource, pinned: Option<Pinned>) -> Self {
        Self(Arc::new(Shared {
            pinned,
            connectors,
            web,
            http: reqwest::Client::new(),
            push: Push::new(reqwest::Client::new()),
            devices: Mutex::new(None),
            revoked: watch::Sender::new(0),
            live: Mutex::new(Live::default()),
            failures: Mutex::new(HashMap::new()),
            epoch: watch::Sender::new(0),
            next_client: AtomicU64::new(0),
            applying: tokio::sync::Mutex::new(()),
            feed: share::Feed::default(),
        }))
    }

    pub fn spawn_watch(&self) {
        let remote = self.clone();
        tokio::spawn(async move {
            loop {
                remote.refresh().await;
                tokio::time::sleep(POLL).await;
            }
        });
    }

    pub async fn refresh(&self) {
        self.apply(self.0.config()).await;
    }

    pub fn shutdown(&self) {
        let mut live = guard(&self.0.live);
        if live.server.is_some() {
            self.0.stop(&mut live);
        }
    }

    async fn apply(&self, config: Config) {
        let shared = &self.0;
        let _applying = shared.applying.lock().await;
        let target = if config.enabled {
            Some(plan(config).and_then(|(addr, urls)| {
                shared
                    .token()
                    .map(|_| (addr, shared.public_urls().unwrap_or(urls)))
                    .map_err(|message| Problem::TokenStore { message })
            }))
        } else {
            None
        };
        let (addr, urls) = {
            let mut live = guard(&shared.live);
            live.enabled = config.enabled;
            match target {
                None => {
                    if live.server.is_some() {
                        shared.stop(&mut live);
                    }
                    live.problem = None;
                    return;
                }
                Some(Err(problem)) => {
                    if live.server.is_some() {
                        shared.stop(&mut live);
                    }
                    live.problem = Some(problem);
                    return;
                }
                Some(Ok((addr, urls))) => {
                    if let Some(server) = live.server.as_mut() {
                        if server.addr == addr {
                            if !urls.is_empty() {
                                server.urls = urls;
                            }
                            return;
                        }
                    }
                    if live.server.is_some() {
                        shared.stop(&mut live);
                    }
                    (addr, urls)
                }
            }
        };
        match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => {
                let serve = config.bind == Bind::TailscaleHttps;
                let urls = if serve {
                    match crate::tailscale::serve(config.port).await {
                        Ok(url) => vec![url],
                        Err(message) => {
                            crate::tailscale::unserve();
                            guard(&shared.live).problem = Some(Problem::ServeFailed { message });
                            return;
                        }
                    }
                } else {
                    urls
                };
                let mut live = guard(&shared.live);
                shared.epoch.send_modify(|epoch| *epoch += 1);
                let ctx = Ctx {
                    shared: shared.clone(),
                    epoch: *shared.epoch.borrow(),
                    forwarded: serve,
                };
                let app = Router::new()
                    .route("/__berth/berth.webmanifest", get(manifest))
                    .route("/__berth/icon-256.png", get(icon_small))
                    .route("/__berth/icon-512.png", get(icon_large))
                    .route("/__berth/access", axum::routing::post(approval::access))
                    .route(WS_PATH, get(socket))
                    .route(HEALTH_PATH, get(health))
                    .route(ROUTES_PATH, get(routes_api))
                    .route(PUSH_PATH, any(push_api))
                    .route(SHARE_PATH, get(share::feed_api))
                    .route(SHARE_DIFF_PATH, get(share::diff_api))
                    .route(PREVIEW_ROUTE, get(preview))
                    .fallback(page);
                #[cfg(debug_assertions)]
                let app = app.route(hmr::PATH, get(hmr::updates));
                let app = app.with_state(ctx);
                let task = tokio::spawn(async move {
                    let _ = axum::serve(
                        listener,
                        app.into_make_service_with_connect_info::<SocketAddr>(),
                    )
                    .await;
                });
                live.server = Some(Server {
                    addr,
                    urls,
                    serve,
                    task,
                });
                live.problem = None;
            }
            Err(error) => {
                guard(&shared.live).problem = Some(Problem::BindFailed {
                    message: format!("{addr}: {error}"),
                });
            }
        }
    }

    pub fn status(&self) -> RemoteStatus {
        let live = guard(&self.0.live);
        let urls = live
            .server
            .as_ref()
            .map(|server| server.urls.clone())
            .unwrap_or_default();
        let pairing_url = urls.first().and_then(|url| {
            let token = self.0.token().ok()?;
            Some(format!("{url}?token={token}"))
        });
        let mut clients: Vec<ClientInfo> = live.clients.values().cloned().collect();
        clients.sort_by_key(|client| client.id);
        RemoteStatus {
            enabled: live.enabled,
            running: live.server.is_some(),
            problem: live.problem.clone(),
            qr_svg: pairing_url.as_deref().and_then(qr_svg),
            pairing_url,
            urls,
            clients,
            devices: self
                .0
                .with_devices(|devices| devices.iter().map(Device::info).collect())
                .unwrap_or_default(),
        }
    }

    pub fn pairing(&self) -> Result<String, String> {
        let status = self.status();
        status.pairing_url.ok_or_else(|| match status.problem {
            Some(
                Problem::BindFailed { message }
                | Problem::TokenStore { message }
                | Problem::ServeFailed { message },
            ) => message,
            Some(Problem::TailscaleMissing) => "tailscale address not found".to_owned(),
            None => crate::host_text!("remoteServerStopped"),
        })
    }

    pub async fn push_notify(&self, payload: Value) -> Result<(), String> {
        self.0.push.notify(payload).await
    }

    pub fn add_device(&self, name: String, scope: Scope) -> Result<Pairing, String> {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err(crate::host_text!("deviceNameRequired"));
        }
        let base = self.base_url()?;
        let token = self.0.issue_device(&name, scope)?;
        let url = format!("{base}?token={token}");
        Ok(Pairing {
            qr_svg: qr_svg(&url),
            url,
        })
    }

    fn base_url(&self) -> Result<String, String> {
        self.status()
            .urls
            .into_iter()
            .next()
            .ok_or_else(|| crate::host_text!("remoteServerStopped"))
    }

    pub fn revoke_device(&self, id: u64) -> Result<RemoteStatus, String> {
        let spare = fresh_token()?;
        self.0.with_devices(|devices| {
            devices.retain(|device| device.id != id);
            if !devices.iter().any(|device| device.scope == Scope::Full) {
                let device =
                    remote_devices::fresh(devices, "Default", Scope::Full, spare, now_ms());
                devices.push(device);
            }
            remote_devices::save(devices)
        })??;
        self.0.revoked.send_modify(|count| *count += 1);
        Ok(self.status())
    }

    pub async fn regenerate(&self) -> Result<RemoteStatus, String> {
        let devices = vec![remote_devices::default_device(fresh_token()?, now_ms())];
        remote_devices::save(&devices)?;
        *guard(&self.0.devices) = Some(devices);
        self.0.revoked.send_modify(|count| *count += 1);
        guard(&self.0.failures).clear();
        {
            let mut live = guard(&self.0.live);
            if live.server.is_some() {
                self.0.stop(&mut live);
            }
        }
        self.refresh().await;
        Ok(self.status())
    }
}

async fn routes_api(
    State(ctx): State<Ctx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    if !ctx.current() {
        return plain(StatusCode::SERVICE_UNAVAILABLE);
    }
    let ip = client_ip(&ctx, peer, &headers);
    let Some(presented) = cookie_token(&headers) else {
        return harden(denied());
    };
    harden(match ctx.shared.check(ip, &presented) {
        Auth::Granted if ctx.shared.guest_of(&presented).is_some() => plain(StatusCode::FORBIDDEN),
        Auth::Granted => {
            let urls = guard(&ctx.shared.live)
                .server
                .as_ref()
                .map(|server| server.urls.clone())
                .unwrap_or_default();
            let routes: Vec<Value> = routes::ordered(&urls)
                .into_iter()
                .map(|route| {
                    json!({
                        "kind": route.kind,
                        "url": route.url,
                        "entry": format!("{}?token={presented}", route.url),
                    })
                })
                .collect();
            axum::Json(routes).into_response()
        }
        Auth::Denied => denied(),
        Auth::Blocked => plain(StatusCode::TOO_MANY_REQUESTS),
    })
}

async fn preview(State(ctx): State<Ctx>, uri: Uri) -> Response {
    if !ctx.current() {
        return plain(StatusCode::SERVICE_UNAVAILABLE);
    }
    let request = uri
        .path()
        .strip_prefix(PREVIEW_PREFIX)
        .unwrap_or_default()
        .to_owned();
    let served = tokio::task::spawn_blocking(move || crate::html_preview::serve(&request))
        .await
        .ok()
        .flatten();
    let Some(served) = served else {
        return plain(StatusCode::NOT_FOUND);
    };
    let mut response = ([(header::CONTENT_TYPE, served.mime)], served.bytes).into_response();
    for (name, value) in crate::html_preview::HEADERS {
        if let Ok(name) = header::HeaderName::from_bytes(name.as_bytes()) {
            response
                .headers_mut()
                .insert(name, header::HeaderValue::from_static(value));
        }
    }
    response
}

async fn manifest() -> Response {
    harden(
        (
            [(header::CONTENT_TYPE, "application/manifest+json")],
            include_str!("remote/berth.webmanifest"),
        )
            .into_response(),
    )
}

async fn icon_small() -> Response {
    icon(include_bytes!("../icons/128x128@2x.png"))
}

async fn icon_large() -> Response {
    icon(include_bytes!("../icons/icon.png"))
}

fn icon(bytes: &'static [u8]) -> Response {
    harden(([(header::CONTENT_TYPE, "image/png")], bytes).into_response())
}

async fn page(
    State(ctx): State<Ctx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if !ctx.current() {
        return plain(StatusCode::SERVICE_UNAVAILABLE);
    }
    if method != Method::GET && method != Method::HEAD {
        return plain(StatusCode::METHOD_NOT_ALLOWED);
    }
    let ip = client_ip(&ctx, peer, &headers);
    if let Some(presented) = query_token(&uri) {
        return harden(match ctx.shared.check(ip, &presented) {
            Auth::Granted => {
                let cookie = session_cookie(&presented, ctx.forwarded);
                if ctx.shared.guest_of(&presented).is_some() {
                    share::first_page(serve(&ctx.shared, &uri, &headers, true).await, &cookie)
                } else {
                    Response::builder()
                        .status(StatusCode::SEE_OTHER)
                        .header(header::LOCATION, uri.path())
                        .header(header::SET_COOKIE, cookie)
                        .body(Body::empty())
                        .unwrap_or_else(|_| plain(StatusCode::INTERNAL_SERVER_ERROR))
                }
            }
            Auth::Denied => denied(),
            Auth::Blocked => plain(StatusCode::TOO_MANY_REQUESTS),
        });
    }
    let Some(presented) = cookie_token(&headers) else {
        return approval::landing(&ctx, &uri, &headers);
    };
    harden(match ctx.shared.check(ip, &presented) {
        Auth::Granted => {
            let guest = ctx.shared.guest_of(&presented).is_some();
            serve(&ctx.shared, &uri, &headers, guest).await
        }
        Auth::Denied => return approval::landing(&ctx, &uri, &headers),
        Auth::Blocked => plain(StatusCode::TOO_MANY_REQUESTS),
    })
}

#[derive(Deserialize)]
struct PushAction {
    session: Value,
    data: String,
}

async fn push_api(
    State(ctx): State<Ctx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(op): Path<String>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !ctx.current() {
        return plain(StatusCode::SERVICE_UNAVAILABLE);
    }
    if method != Method::GET && !same_origin(&headers) {
        return plain(StatusCode::FORBIDDEN);
    }
    let ip = client_ip(&ctx, peer, &headers);
    let Some(presented) = cookie_token(&headers) else {
        return harden(denied());
    };
    match ctx.shared.check(ip, &presented) {
        Auth::Granted => {}
        Auth::Denied => return harden(denied()),
        Auth::Blocked => return plain(StatusCode::TOO_MANY_REQUESTS),
    }
    let scope = ctx.shared.identify(&presented).map(|device| device.scope);
    if matches!(scope, Some(Scope::Session(_))) || (op == "action" && scope != Some(Scope::Full)) {
        return plain(StatusCode::FORBIDDEN);
    }
    if body.len() > PUSH_BODY_LIMIT {
        return plain(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let push = &ctx.shared.push;
    let done = match (method, op.as_str()) {
        (Method::GET, "key") => {
            return harden(match push.public_key() {
                Ok(key) => key.into_response(),
                Err(_) => plain(StatusCode::INTERNAL_SERVER_ERROR),
            });
        }
        (Method::POST, "subscribe") => serde_json::from_slice::<Subscription>(&body)
            .map_err(|error| error.to_string())
            .and_then(|subscription| push.subscribe(subscription)),
        (Method::POST, "unsubscribe") => serde_json::from_slice::<Value>(&body)
            .ok()
            .and_then(|value| {
                value
                    .get("endpoint")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .ok_or_else(|| crate::host_text!("endpointRequired"))
            .and_then(|endpoint| push.unsubscribe(&endpoint)),
        (Method::POST, "action") => {
            let action =
                serde_json::from_slice::<PushAction>(&body).map_err(|error| error.to_string());
            match action {
                Ok(action) if action.session.get("Agent").is_some() && action.data.len() <= 8 => {
                    let (out, _) = Outbox::new();
                    let client = Client::new(ctx.shared.connectors.clone(), out);
                    client
                        .call(
                            "berth_input",
                            json!({ "session": action.session, "data": action.data }),
                        )
                        .await
                        .map(|_| ())
                }
                Ok(_) => Err(crate::host_text!("notAgentInput")),
                Err(error) => Err(error),
            }
        }
        _ => return plain(StatusCode::NOT_FOUND),
    };
    harden(match done {
        Ok(()) => plain(StatusCode::NO_CONTENT),
        Err(_) => plain(StatusCode::BAD_REQUEST),
    })
}

fn page_body(mime: &str, bytes: Vec<u8>, guest: bool) -> Vec<u8> {
    if !mime.starts_with("text/html") {
        return bytes;
    }
    let marker = if guest { SHARE_MARKER } else { REMOTE_MARKER };
    String::from_utf8_lossy(&bytes)
        .replacen("<head>", marker, 1)
        .into_bytes()
}

async fn serve(shared: &Shared, uri: &Uri, headers: &HeaderMap, guest: bool) -> Response {
    match &shared.web {
        WebSource::Proxy(base) => {
            let target = format!(
                "{}{}",
                base.trim_end_matches('/'),
                uri.path_and_query().map_or("/", |path| path.as_str())
            );
            let mut request = shared.http.get(target);
            if let Some(accept) = headers.get(header::ACCEPT) {
                request = request.header(header::ACCEPT, accept.clone());
            }
            let Ok(upstream) = request.send().await else {
                return plain(StatusCode::BAD_GATEWAY);
            };
            let status =
                StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let mime = upstream.headers().get(header::CONTENT_TYPE).cloned();
            let Ok(bytes) = upstream.bytes().await else {
                return plain(StatusCode::BAD_GATEWAY);
            };
            let kind = mime
                .as_ref()
                .and_then(|mime| mime.to_str().ok())
                .unwrap_or_default();
            let mut response = (status, page_body(kind, bytes.to_vec(), guest)).into_response();
            if let Some(mime) = mime {
                response.headers_mut().insert(header::CONTENT_TYPE, mime);
            }
            response
        }
        WebSource::Assets(resolve) => {
            let Some(asset) = resolve(uri.path()).or_else(|| resolve("/index.html")) else {
                return plain(StatusCode::NOT_FOUND);
            };
            let mut response = page_body(&asset.mime, asset.bytes, guest).into_response();
            if let Ok(mime) = header::HeaderValue::from_str(&asset.mime) {
                response.headers_mut().insert(header::CONTENT_TYPE, mime);
            }
            response
        }
    }
}

async fn socket(
    State(ctx): State<Ctx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !ctx.current() {
        return plain(StatusCode::SERVICE_UNAVAILABLE);
    }
    if !same_origin(&headers) {
        return plain(StatusCode::FORBIDDEN);
    }
    let ip = client_ip(&ctx, peer, &headers);
    let authed = match cookie_token(&headers) {
        Some(presented) => match ctx.shared.check(ip, &presented) {
            Auth::Granted => Some(presented),
            Auth::Denied => None,
            Auth::Blocked => {
                return upgrade
                    .on_upgrade(|mut socket| async move {
                        let _ = socket
                            .send(close_frame(AUTH_REJECTED, "unauthorized"))
                            .await;
                    })
                    .into_response();
            }
        },
        None => None,
    };
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|agent| agent.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    upgrade.on_upgrade(move |socket| session(ctx, socket, ip, agent, authed))
}

#[derive(Deserialize)]
struct Request {
    id: u64,
    cmd: String,
    #[serde(default)]
    args: Value,
}

async fn handle(client: &Client, request: Request) -> String {
    match client.call(&request.cmd, request.args).await {
        Ok(value) => json!({ "id": request.id, "ok": value }),
        Err(error) => json!({ "id": request.id, "err": error }),
    }
    .to_string()
}

async fn authenticate(ctx: &Ctx, socket: &mut WebSocket, ip: IpAddr) -> Option<String> {
    let first = tokio::time::timeout(AUTH_TIMEOUT, socket.recv()).await;
    let presented = match first {
        Ok(Some(Ok(Message::Text(text)))) => serde_json::from_str::<Value>(text.as_str())
            .ok()
            .and_then(|value| value.get("auth").and_then(Value::as_str).map(str::to_owned)),
        _ => None,
    };
    presented.filter(|token| matches!(ctx.shared.check(ip, token), Auth::Granted))
}

fn close_frame(code: u16, reason: &'static str) -> Message {
    Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }))
}

async fn session(
    ctx: Ctx,
    mut socket: WebSocket,
    ip: IpAddr,
    agent: String,
    authed: Option<String>,
) {
    let mut revoked = ctx.shared.revoked.subscribe();
    let token = match authed {
        Some(token) => Some(token),
        None => authenticate(&ctx, &mut socket, ip).await,
    };
    let Some(device) = token
        .and_then(|token| ctx.shared.identify(&token))
        .filter(|device| !matches!(device.scope, Scope::Session(_)))
    else {
        let _ = socket
            .send(close_frame(AUTH_REJECTED, "unauthorized"))
            .await;
        return;
    };
    let (mut sink, mut stream) = socket.split();
    let (out, mut outgoing) = Outbox::new();
    let client = Arc::new(Client::new(ctx.shared.connectors.clone(), out.clone()));
    let id = ctx.shared.register(ip, agent, device.name.clone());
    out.push(json!({ "ready": true }).to_string());
    let overflow = out.clone();
    let (close, mut closing) = oneshot::channel::<Message>();
    let mut writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                Ok(frame) = &mut closing => {
                    let _ = tokio::time::timeout(CLOSE_TIMEOUT, sink.send(frame)).await;
                    break;
                }
                () = overflow.overflowed() => {
                    let close = Message::Close(Some(CloseFrame {
                        code: 1013,
                        reason: "output backlog overflow, reconnect".into(),
                    }));
                    let _ = tokio::time::timeout(CLOSE_TIMEOUT, sink.send(close)).await;
                    break;
                }
                text = outgoing.recv() => {
                    let Some(text) = text else { break };
                    if sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut epoch = ctx.shared.epoch.subscribe();
    let revoked = loop {
        tokio::select! {
            biased;
            _ = &mut writer => break false,
            _ = revoked.changed() => {
                if ctx.shared.identify(&device.token).is_none() {
                    break true;
                }
            }
            changed = epoch.changed() => {
                if changed.is_err() || *epoch.borrow() != ctx.epoch {
                    break ctx.shared.identify(&device.token).is_none();
                }
            }
            message = stream.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    let Ok(request) = serde_json::from_str::<Request>(text.as_str()) else {
                        continue;
                    };
                    if !remote_devices::permits(&device.scope, &request.cmd, &request.args) {
                        out.push(json!({ "id": request.id, "err": crate::host_text!("readOnlyDevice", command = request.cmd) }).to_string());
                    } else if INLINE.contains(&request.cmd.as_str()) {
                        out.push(handle(&client, request).await);
                    } else {
                        let client = client.clone();
                        let out = out.clone();
                        tokio::spawn(async move {
                            out.push(handle(&client, request).await);
                        });
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => break false,
                Some(Ok(_)) => {}
            }
        }
    };
    ctx.shared.unregister(id);
    if revoked
        && close
            .send(close_frame(DEVICE_REVOKED, "device revoked"))
            .is_ok()
    {
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, &mut writer).await;
    }
    writer.abort();
}
