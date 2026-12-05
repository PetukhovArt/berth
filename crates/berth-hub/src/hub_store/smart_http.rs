use crate::org::ORG_ID;
use crate::rights::{authorize_token, Member, Permission, Refusal};
use crate::server::Shared;
use anyhow::{Context, Result};
use axum::body::{Body, Bytes};
use axum::extract::{RawQuery, State};
use axum::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::process::{Output, Stdio};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

pub(crate) const CLONE_PATH: &str = "/store/org.git";
pub(crate) const INFO_REFS: &str = "/store/org.git/info/refs";
pub(crate) const UPLOAD_PACK: &str = "/store/org.git/git-upload-pack";
pub(crate) const RECEIVE_PACK: &str = "/store/org.git/git-receive-pack";
pub(crate) const REQUEST_MAX: usize = 32 * 1024 * 1024;

const PUSH_CLOSED: &str =
    "pushes to the Hub Store are not open yet: save files with `POST /store/commit`";

pub(crate) async fn info_refs(
    State(s): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let query = query.unwrap_or_default();
    if query.split('&').any(|p| p == "service=git-receive-pack") {
        return push_closed();
    }
    bridge(&s, &headers, "GET", "/info/refs", &query, None).await
}

pub(crate) async fn upload_pack(
    State(s): State<Shared>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    bridge(&s, &headers, "POST", "/git-upload-pack", "", Some(body)).await
}

pub(crate) async fn receive_pack() -> Response {
    push_closed()
}

fn push_closed() -> Response {
    (StatusCode::FORBIDDEN, PUSH_CLOSED).into_response()
}

fn presented(headers: &HeaderMap) -> String {
    let Some(value) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
        return String::new();
    };
    if let Some(token) = value.strip_prefix("Bearer ") {
        return token.trim().to_string();
    }
    let Some(encoded) = value.strip_prefix("Basic ") else {
        return String::new();
    };
    STANDARD
        .decode(encoded.trim())
        .ok()
        .and_then(|raw| String::from_utf8(raw).ok())
        .and_then(|pair| {
            pair.split_once(':')
                .map(|(_, password)| password.to_string())
        })
        .unwrap_or_default()
}

fn reader(s: &Shared, headers: &HeaderMap) -> Result<Member, Refusal> {
    let store = s.store.lock().unwrap();
    authorize_token(&store, &presented(headers), Permission::StoreRead)?.into_member()
}

fn refused(refusal: Refusal) -> Response {
    let (status, text): (StatusCode, String) = refusal.into();
    let mut response = (status, text).into_response();
    if status == StatusCode::UNAUTHORIZED {
        response.headers_mut().insert(
            WWW_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"berth hub\", charset=\"UTF-8\""),
        );
    }
    response
}

async fn bridge(
    s: &Shared,
    headers: &HeaderMap,
    method: &str,
    path: &str,
    query: &str,
    body: Option<Bytes>,
) -> Response {
    let member = match reader(s, headers) {
        Ok(member) => member,
        Err(refusal) => return refused(refusal),
    };
    if let Err(unavailable) = s.hub_store.ready().await {
        return unavailable.into_response();
    }
    let mut cmd = match s.hub_store.http_backend().await {
        Ok(cmd) => cmd,
        Err(e) => return failed(e),
    };
    cmd.env("REQUEST_METHOD", method)
        .env("PATH_INFO", format!("/{ORG_ID}.git{path}"))
        .env("QUERY_STRING", query)
        .env("REMOTE_USER", &member.id);
    pass(&mut cmd, headers, "content-type", "CONTENT_TYPE");
    pass(
        &mut cmd,
        headers,
        "content-encoding",
        "HTTP_CONTENT_ENCODING",
    );
    pass(&mut cmd, headers, "git-protocol", "HTTP_GIT_PROTOCOL");
    pass(&mut cmd, headers, "git-protocol", "GIT_PROTOCOL");
    match &body {
        Some(body) => cmd.env("CONTENT_LENGTH", body.len().to_string()),
        None => cmd.env_remove("CONTENT_LENGTH"),
    };
    let out = match cgi(&mut cmd, body).await {
        Ok(out) => out,
        Err(e) => return failed(e),
    };
    match cgi_response(out.stdout) {
        Some(response) => response,
        None => failed(anyhow::anyhow!(
            "git http-backend answered nothing: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

fn pass(cmd: &mut Command, headers: &HeaderMap, header: &str, var: &str) {
    match headers.get(header).and_then(|v| v.to_str().ok()) {
        Some(value) => cmd.env(var, value),
        None => cmd.env_remove(var),
    };
}

fn failed(e: anyhow::Error) -> Response {
    tracing::warn!("Hub Store clone failed: {e:#}");
    (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")).into_response()
}

async fn cgi(cmd: &mut Command, body: Option<Bytes>) -> Result<Output> {
    cmd.stdin(if body.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().context("run git http-backend")?;
    let feed = match (body, child.stdin.take()) {
        (Some(body), Some(mut stdin)) => Some(tokio::spawn(async move {
            let _ = stdin.write_all(&body).await;
        })),
        _ => None,
    };
    let out = child
        .wait_with_output()
        .await
        .context("run git http-backend")?;
    if let Some(feed) = feed {
        let _ = feed.await;
    }
    Ok(out)
}

fn cgi_response(stdout: Vec<u8>) -> Option<Response> {
    let mut status = StatusCode::OK;
    let mut headers = HeaderMap::new();
    let mut start = 0;
    let body_start = loop {
        let end = start + stdout[start..].iter().position(|b| *b == b'\n')?;
        let line = stdout[start..end]
            .strip_suffix(b"\r")
            .unwrap_or(&stdout[start..end]);
        if line.is_empty() {
            break end + 1;
        }
        let line = std::str::from_utf8(line).ok()?;
        let (name, value) = line.split_once(':')?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("status") {
            let code: u16 = value.split_whitespace().next()?.parse().ok()?;
            status = StatusCode::from_u16(code).ok()?;
        } else {
            headers.append(
                HeaderName::from_bytes(name.trim().as_bytes()).ok()?,
                HeaderValue::from_str(value).ok()?,
            );
        }
        start = end + 1;
    };
    let body = Bytes::from(stdout).slice(body_start..);
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    Some(response)
}
