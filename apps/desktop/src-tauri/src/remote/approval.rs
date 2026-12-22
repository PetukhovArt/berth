use super::{
    client_ip, denied, fresh_token, guard, harden, plain, same, same_origin, session_cookie,
    ConnectInfo, Ctx, HeaderMap, IntoResponse, IpAddr, Remote, Response, Scope, SocketAddr, State,
    StatusCode, Uri,
};
use axum::http::header;
use serde::Serialize;
use std::time::{Duration, Instant};

const LIFETIME: Duration = Duration::from_secs(120);
const COOLDOWN: Duration = Duration::from_secs(30);

#[derive(Clone, Serialize)]
pub struct AccessRequest {
    id: String,
    address: IpAddr,
    code: String,
}

struct Pending {
    request: AccessRequest,
    secret: String,
    created: Instant,
    allowed: Option<bool>,
}

#[derive(Default)]
pub(super) struct Queue(Vec<Pending>);

impl Queue {
    fn prune(&mut self) {
        self.0.retain(|p| p.created.elapsed() < LIFETIME);
    }

    fn start(&mut self, address: IpAddr) -> Response {
        self.prune();
        self.0
            .retain(|p| p.request.address != address || p.created.elapsed() < COOLDOWN);
        if self.0.len() >= 8 || self.0.iter().any(|p| p.request.address == address) {
            return plain(StatusCode::TOO_MANY_REQUESTS);
        }
        let (Ok(id), Ok(secret)) = (fresh_token(), fresh_token()) else {
            return plain(StatusCode::INTERNAL_SERVER_ERROR);
        };
        let code = id[..6].to_ascii_uppercase();
        let response =
            axum::Json(serde_json::json!({ "secret": secret, "code": code })).into_response();
        self.0.push(Pending {
            request: AccessRequest { id, address, code },
            secret,
            created: Instant::now(),
            allowed: None,
        });
        response
    }
}

impl Remote {
    pub fn access_request(&self) -> Option<AccessRequest> {
        let mut live = guard(&self.0.live);
        live.approvals.prune();
        live.approvals
            .0
            .iter()
            .find(|p| p.allowed.is_none())
            .map(|p| p.request.clone())
    }

    pub fn decide_access(&self, id: &str, allow: bool) {
        let mut live = guard(&self.0.live);
        live.approvals.prune();
        if let Some(p) = live
            .approvals
            .0
            .iter_mut()
            .find(|p| p.request.id == id && p.allowed.is_none())
        {
            p.allowed = Some(allow);
        }
    }
}

pub(super) fn landing(ctx: &Ctx, uri: &Uri, headers: &HeaderMap) -> Response {
    if ctx.shared.pinned.is_some() || uri.path() != "/" || !known_host(ctx, headers) {
        return harden(denied());
    }
    let page = include_str!("access.html").replacen("<head>", super::HOME_SCREEN_HEAD, 1);
    harden(axum::response::Html(page).into_response())
}

fn known_host(ctx: &Ctx, headers: &HeaderMap) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let scheme = if ctx.forwarded { "https" } else { "http" };
    let url = format!("{scheme}://{host}/");
    guard(&ctx.shared.live)
        .server
        .as_ref()
        .is_some_and(|s| s.urls.contains(&url))
}

pub(super) async fn access(
    State(ctx): State<Ctx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    if ctx.shared.pinned.is_some()
        || !headers.contains_key(header::ORIGIN)
        || !same_origin(&headers)
        || !known_host(&ctx, &headers)
    {
        return plain(StatusCode::FORBIDDEN);
    }
    let Some(key) = headers.get("x-berth-access").and_then(|v| v.to_str().ok()) else {
        return plain(StatusCode::BAD_REQUEST);
    };
    let address = client_ip(&ctx, peer, &headers);
    let mut live = guard(&ctx.shared.live);
    if !ctx.current() {
        return plain(StatusCode::GONE);
    }
    let queue = &mut live.approvals;
    if key == "start" {
        return harden(queue.start(address));
    }
    queue.prune();
    let Some(p) = queue
        .0
        .iter_mut()
        .find(|p| p.request.address == address && same(&p.secret, key))
    else {
        return plain(StatusCode::GONE);
    };
    match p.allowed {
        None => plain(StatusCode::ACCEPTED),
        Some(false) => plain(StatusCode::FORBIDDEN),
        Some(true) => {
            p.allowed = Some(false);
            let name = format!("{} · {}", address, p.request.code);
            let Ok(token) = ctx.shared.issue_device(&name, Scope::Full) else {
                return plain(StatusCode::INTERNAL_SERVER_ERROR);
            };
            harden(
                (
                    [(header::SET_COOKIE, session_cookie(&token, ctx.forwarded))],
                    "",
                )
                    .into_response(),
            )
        }
    }
}
