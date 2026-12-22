use super::*;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message as ViteMessage};

pub(super) const PATH: &str = "/__berth/hmr";

pub(super) async fn updates(
    State(ctx): State<Ctx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    uri: Uri,
    upgrade: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    let WebSource::Proxy(base) = &ctx.shared.web else {
        return Err(StatusCode::NOT_FOUND);
    };
    let mut epoch = ctx.shared.epoch.subscribe();
    let mut revoked = ctx.shared.revoked.subscribe();
    if !ctx.current() || !same_origin(&headers) {
        return Err(StatusCode::FORBIDDEN);
    }
    let origin = headers.get(header::ORIGIN).ok_or(StatusCode::FORBIDDEN)?;
    let token = cookie_token(&headers).ok_or(StatusCode::UNAUTHORIZED)?;
    match ctx.shared.check(client_ip(&ctx, peer, &headers), &token) {
        Auth::Granted => {}
        Auth::Denied => return Err(StatusCode::UNAUTHORIZED),
        Auth::Blocked => return Err(StatusCode::TOO_MANY_REQUESTS),
    }
    let device = ctx
        .shared
        .identify(&token)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !matches!(device.scope, Scope::Full) {
        return Err(StatusCode::FORBIDDEN);
    }
    let protocol = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .filter(|value| *value == "vite-hmr" || *value == "vite-ping")
        .ok_or(StatusCode::BAD_REQUEST)?;
    let mut target = url::Url::parse(base).map_err(|_| StatusCode::BAD_GATEWAY)?;
    if target.scheme() != "http"
        || !matches!(target.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
    {
        return Err(StatusCode::BAD_GATEWAY);
    }
    target
        .set_scheme("ws")
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    target.set_path(PATH);
    target.set_query(uri.query());
    let mut request = target
        .as_str()
        .into_client_request()
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    request.headers_mut().insert(header::ORIGIN, origin.clone());
    request
        .headers_mut()
        .insert(header::SEC_WEBSOCKET_PROTOCOL, protocol.clone());
    let connect = async {
        let host = target.host_str()?.trim_matches(['[', ']']);
        let tcp = tokio::net::TcpStream::connect((host, target.port_or_known_default()?))
            .await
            .ok()?;
        tokio_tungstenite::client_async(request, tcp).await.ok()
    };
    let (mut vite, _) = tokio::time::timeout(AUTH_TIMEOUT, connect)
        .await
        .ok()
        .flatten()
        .ok_or(StatusCode::BAD_GATEWAY)?;
    Ok(upgrade.protocols(["vite-hmr", "vite-ping"]).on_upgrade(move |mut browser| async move {
        loop {
            tokio::select! {
                _ = epoch.changed() => break,
                _ = revoked.changed() => if !ctx.shared.has_device(device.id) { break; },
                frame = vite.next() => match frame {
                    Some(Ok(ViteMessage::Text(text))) => {
                        if browser.send(Message::Text(text.as_str().into())).await.is_err() { break; }
                    }
                    Some(Ok(ViteMessage::Ping(_) | ViteMessage::Pong(_))) => {}
                    _ => break,
                },
                frame = browser.recv() => match frame {
                    Some(Ok(Message::Text(text))) => {
                        if vite.send(ViteMessage::Text(text.as_str().into())).await.is_err() { break; }
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    _ => break,
                },
            }
        }
    }))
}
