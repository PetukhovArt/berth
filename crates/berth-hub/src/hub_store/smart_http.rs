use super::hook;
use super::policy::StoreWriter;
use crate::admin::{record, AuditAction};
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
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::process::{Output, Stdio};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

pub(crate) const CLONE_PATH: &str = "/store/org.git";
pub(crate) const INFO_REFS: &str = "/store/org.git/info/refs";
pub(crate) const UPLOAD_PACK: &str = "/store/org.git/git-upload-pack";
pub(crate) const RECEIVE_PACK: &str = "/store/org.git/git-receive-pack";
pub(crate) const REQUEST_MAX: usize = 32 * 1024 * 1024;
pub(crate) const PUSH_MAX: usize = 128 * 1024 * 1024;
const AGENT_USER: &str = "agent:";

const HOOK_PROGRAM_MISSING: &str =
    "this hub cannot check a push to the Hub Store: it runs a push check through the `berth` program, and it was started from another one";

pub(crate) async fn info_refs(
    State(s): State<Shared>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let query = query.unwrap_or_default();
    bridge(&s, &headers, "GET", "/info/refs", &query, None).await
}

pub(crate) async fn upload_pack(
    State(s): State<Shared>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    bridge(&s, &headers, "POST", "/git-upload-pack", "", Some(body)).await
}

pub(crate) async fn receive_pack(
    State(s): State<Shared>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (member, agent) = match pusher(&s, &headers) {
        Ok(found) => found,
        Err(refusal) => return refused(refusal),
    };
    if let Err(unavailable) = s.hub_store.ready().await {
        return unavailable.into_response();
    }
    let Some(program) = hook::hook_program() else {
        return (StatusCode::SERVICE_UNAVAILABLE, HOOK_PROGRAM_MISSING).into_response();
    };
    let write = match s.hub_store.lock_for_push().await {
        Ok(write) => write,
        Err(e) => return failed(e),
    };
    let before = match s.hub_store.refs().await {
        Ok(refs) => refs,
        Err(e) => return failed(e),
    };
    let mut cmd = s.hub_store.backend();
    cmd.env(hook::PROGRAM_VAR, program).env(
        hook::PUSHER_VAR,
        hook::pusher_env(&StoreWriter::of(&member, agent.as_deref())),
    );
    let response = run_backend(
        cmd,
        &headers,
        &member,
        "POST",
        "/git-receive-pack",
        "",
        Some(body),
    )
    .await;
    match s.hub_store.refs().await {
        Ok(after) => audit_push(&s, &member, &before, &after).await,
        Err(e) => tracing::warn!("Hub Store push left no audit row: {e:#}"),
    }
    drop(write);
    response
}

async fn audit_push(
    s: &Shared,
    member: &Member,
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) {
    let names: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    for name in names {
        let (old, new) = (before.get(name), after.get(name));
        if old == new {
            continue;
        }
        let paths = match new {
            Some(new) => s
                .hub_store
                .changed_paths(old.map(String::as_str), new)
                .await
                .unwrap_or_else(|e| {
                    tracing::warn!("Hub Store push: could not list the changed paths: {e:#}");
                    Vec::new()
                }),
            None => Vec::new(),
        };
        let recorded = {
            let store = s.store.lock().unwrap();
            record(
                &store.db,
                (&member.id, &member.name),
                AuditAction::StorePushed,
                name,
                json!({ "before": old, "after": new, "paths": paths }),
            )
        };
        if let Err(e) = recorded {
            tracing::warn!("Hub Store push left no audit row: {e:#}");
        }
    }
}

fn credentials(headers: &HeaderMap) -> (String, String) {
    let Some(value) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
        return (String::new(), String::new());
    };
    if let Some(token) = value.strip_prefix("Bearer ") {
        return (String::new(), token.trim().to_string());
    }
    let Some(encoded) = value.strip_prefix("Basic ") else {
        return (String::new(), String::new());
    };
    STANDARD
        .decode(encoded.trim())
        .ok()
        .and_then(|raw| String::from_utf8(raw).ok())
        .and_then(|pair| {
            let (agent_prefix, rest) = match pair.strip_prefix(AGENT_USER) {
                Some(rest) => (AGENT_USER, rest),
                None => ("", pair.as_str()),
            };
            rest.split_once(':')
                .map(|(user, password)| (format!("{agent_prefix}{user}"), password.to_string()))
        })
        .unwrap_or_default()
}

fn reader(s: &Shared, headers: &HeaderMap) -> Result<Member, Refusal> {
    let store = s.store.lock().unwrap();
    let (_, token) = credentials(headers);
    authorize_token(&store, &token, Permission::StoreRead)?.into_member()
}

fn pusher(s: &Shared, headers: &HeaderMap) -> Result<(Member, Option<String>), Refusal> {
    let store = s.store.lock().unwrap();
    let (user, token) = credentials(headers);
    let member = authorize_token(&store, &token, Permission::StoreRead)?.into_member()?;
    let agent = match user.strip_prefix(AGENT_USER) {
        Some(agent) => Some(member.acting_for(&store, Some(agent))?),
        None => None,
    };
    Ok((member, agent))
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
    let cmd = match s.hub_store.http_backend().await {
        Ok(cmd) => cmd,
        Err(e) => return failed(e),
    };
    run_backend(cmd, headers, &member, method, path, query, body).await
}

async fn run_backend(
    mut cmd: Command,
    headers: &HeaderMap,
    member: &Member,
    method: &str,
    path: &str,
    query: &str,
    body: Option<Bytes>,
) -> Response {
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
    tracing::warn!("Hub Store git request failed: {e:#}");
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
