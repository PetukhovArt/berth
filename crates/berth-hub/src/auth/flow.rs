use super::config::{AuthConfig, Lifetimes};
use super::identities::{self, Claims, SignIn};
use super::provider::Provider;
use super::sessions::{self, random_b64, RefreshRefusal};
use crate::admin::{record, AuditAction};
use crate::rights::{authorize, bearer, Need, Principal, Refusal};
use crate::server::{Reply, Shared};
use crate::stream::{Ended, EndedWhy};
use anyhow::Result;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use subtle::ConstantTimeEq;
use url::Url;

pub(crate) const APP_CALLBACK_PATH: &str = "/berth/hub-callback";
const FLOW_COOKIE: &str = "berth_flow_";
const MAX_PENDING: usize = 1024;
const MAX_STATE_LEN: usize = 512;
const MAX_LABEL_LEN: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderView {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub insecure_http: bool,
}

struct Flow {
    id: String,
    binding: String,
    provider: usize,
    nonce: String,
    verifier: String,
    app_redirect: String,
    app_state: String,
    app_challenge: String,
    label: String,
    expires: Instant,
}

struct Grant {
    provider: usize,
    claims: Claims,
    app_challenge: String,
    app_redirect: String,
    label: String,
    expires: Instant,
}

pub(crate) struct Auth {
    pub(crate) lifetimes: Lifetimes,
    callback: Option<String>,
    secure_cookie: bool,
    providers: Vec<Arc<Provider>>,
    flows: Mutex<HashMap<String, Flow>>,
    grants: Mutex<HashMap<String, Grant>>,
}

pub(crate) fn s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(ring::digest::digest(
        &ring::digest::SHA256,
        verifier.as_bytes(),
    ))
}

fn is_pkce_text(s: &str, min: usize) -> bool {
    (min..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

pub(crate) fn loopback_redirect(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|e| format!("redirect_uri is not a URL: {e}"))?;
    let loopback = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
        Some(url::Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
        _ => false,
    };
    if url.scheme() != "http"
        || !loopback
        || url.port().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != APP_CALLBACK_PATH
    {
        return Err(format!(
            "redirect_uri must be http://127.0.0.1:<port>{APP_CALLBACK_PATH} or http://[::1]:<port>{APP_CALLBACK_PATH}"
        ));
    }
    Ok(url)
}

fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&#39;".into(),
            c => c.to_string(),
        })
        .collect()
}

fn page(status: StatusCode, message: &str) -> Response {
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>berth sign-in</title><p>{}</p>",
        escape(message)
    );
    (
        status,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        body,
    )
        .into_response()
}

fn redirect(to: &str, cookie: Option<String>) -> Response {
    let mut response = StatusCode::FOUND.into_response();
    if let Ok(location) = HeaderValue::from_str(to) {
        response.headers_mut().insert(header::LOCATION, location);
    }
    if let Some(cookie) = cookie.and_then(|c| HeaderValue::from_str(&c).ok()) {
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    response
}

fn cookie<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

impl Auth {
    pub(crate) fn new(config: AuthConfig) -> Result<Self> {
        let callback = config.callback_url();
        let secure_cookie = config
            .public_url
            .as_ref()
            .is_some_and(|u| u.scheme() == "https");
        let providers = config
            .providers
            .into_iter()
            .map(|p| {
                if p.insecure_http {
                    tracing::warn!(
                        "sign-in through `{}` uses plain HTTP (insecure_http = true): the client secret and the tokens travel unencrypted",
                        p.id
                    );
                }
                Provider::new(p).map(Arc::new)
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            lifetimes: config.lifetimes,
            callback,
            secure_cookie,
            providers,
            flows: Mutex::new(HashMap::new()),
            grants: Mutex::new(HashMap::new()),
        })
    }

    fn cookie(&self, flow: &str, value: &str, max_age: u64) -> String {
        let secure = if self.secure_cookie { "; Secure" } else { "" };
        format!(
            "{FLOW_COOKIE}{flow}={value}; Max-Age={max_age}; Path=/auth; HttpOnly; SameSite=Lax{secure}"
        )
    }

    fn keep_flow(&self, hub_state: String, flow: Flow) -> bool {
        let mut flows = self.flows.lock().unwrap();
        let now = Instant::now();
        flows.retain(|_, f| f.expires > now);
        if flows.len() >= MAX_PENDING {
            return false;
        }
        flows.insert(hub_state, flow);
        true
    }

    fn keep_grant(&self, code: String, grant: Grant) -> bool {
        let mut grants = self.grants.lock().unwrap();
        let now = Instant::now();
        grants.retain(|_, g| g.expires > now);
        if grants.len() >= MAX_PENDING {
            return false;
        }
        grants.insert(code, grant);
        true
    }
}

pub(crate) async fn providers(State(s): State<Shared>) -> Json<Vec<ProviderView>> {
    Json(
        s.auth
            .providers
            .iter()
            .map(|p| ProviderView {
                id: p.config.id.clone(),
                name: p.config.name.clone(),
                insecure_http: p.config.insecure_http,
            })
            .collect(),
    )
}

#[derive(Deserialize)]
pub(crate) struct StartQuery {
    provider: String,
    redirect_uri: String,
    state: String,
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: Option<String>,
    #[serde(default)]
    label: Option<String>,
}

pub(crate) async fn start(State(s): State<Shared>, Query(q): Query<StartQuery>) -> Response {
    let auth = &s.auth;
    let app_redirect = match loopback_redirect(&q.redirect_uri) {
        Ok(url) => url,
        Err(e) => return page(StatusCode::BAD_REQUEST, &e),
    };
    if q.state.is_empty() || q.state.len() > MAX_STATE_LEN {
        return page(StatusCode::BAD_REQUEST, "state is missing or too long");
    }
    if q.code_challenge_method.as_deref() != Some("S256")
        || q.code_challenge.len() != 43
        || !is_pkce_text(&q.code_challenge, 43)
    {
        return page(StatusCode::BAD_REQUEST, "a S256 code_challenge is needed");
    }
    let Some(index) = auth
        .providers
        .iter()
        .position(|p| p.config.id == q.provider)
    else {
        return page(
            StatusCode::BAD_REQUEST,
            "this hub has no such sign-in provider",
        );
    };
    let Some(callback) = auth.callback.clone() else {
        return page(StatusCode::NOT_FOUND, "this hub has no sign-in providers");
    };
    let provider = auth.providers[index].clone();
    let discovery = match provider.discovery().await {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!("sign-in through `{}`: {e:#}", provider.config.id);
            return page(
                StatusCode::BAD_GATEWAY,
                "the sign-in provider cannot be reached",
            );
        }
    };
    let (hub_state, nonce, verifier) = (random_b64(), random_b64(), random_b64());
    let flow = Flow {
        id: random_b64()[..16].to_string(),
        binding: random_b64(),
        provider: index,
        nonce: nonce.clone(),
        verifier: verifier.clone(),
        app_redirect: app_redirect.to_string(),
        app_state: q.state,
        app_challenge: q.code_challenge,
        label: q
            .label
            .unwrap_or_default()
            .chars()
            .take(MAX_LABEL_LEN)
            .collect(),
        expires: Instant::now() + auth.lifetimes.sign_in_flow,
    };
    let cookie = auth.cookie(
        &flow.id,
        &flow.binding,
        auth.lifetimes.sign_in_flow.as_secs(),
    );
    if !auth.keep_flow(hub_state.clone(), flow) {
        return page(
            StatusCode::SERVICE_UNAVAILABLE,
            "too many sign-ins in progress: try again in a few minutes",
        );
    }
    let Ok(mut to) = Url::parse(&discovery.authorization_endpoint) else {
        return page(
            StatusCode::BAD_GATEWAY,
            "the provider's sign-in page is not a URL",
        );
    };
    let mut scopes = vec!["openid", "profile", "email"];
    for extra in &provider.config.scopes {
        if !scopes.contains(&extra.as_str()) {
            scopes.push(extra);
        }
    }
    to.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &provider.config.client_id)
        .append_pair("redirect_uri", &callback)
        .append_pair("scope", &scopes.join(" "))
        .append_pair("state", &hub_state)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &s256(&verifier))
        .append_pair("code_challenge_method", "S256");
    redirect(to.as_str(), Some(cookie))
}

enum CallbackRefusal {
    Unknown,
    OtherBrowser,
}

#[derive(Deserialize)]
pub(crate) struct CallbackQuery {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

fn back_to_app(flow: &Flow, pairs: &[(&str, &str)]) -> Response {
    let Ok(mut to) = Url::parse(&flow.app_redirect) else {
        return page(StatusCode::BAD_REQUEST, "the app's address is gone");
    };
    {
        let mut query = to.query_pairs_mut();
        for (k, v) in pairs {
            query.append_pair(k, v);
        }
        query.append_pair("state", &flow.app_state);
    }
    redirect(to.as_str(), None)
}

fn refused(flow: &Flow, why: &str) -> Response {
    back_to_app(
        flow,
        &[("error", "access_denied"), ("error_description", why)],
    )
}

pub(crate) async fn callback(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<CallbackQuery>,
) -> Response {
    let auth = &s.auth;
    let Some(state) = q.state.as_deref() else {
        return page(
            StatusCode::BAD_REQUEST,
            "this sign-in answer carries no state",
        );
    };
    let taken = {
        let mut flows = auth.flows.lock().unwrap();
        let bound = flows.get(state).map(|flow| {
            cookie(&headers, &format!("{FLOW_COOKIE}{}", flow.id))
                .is_some_and(|v| bool::from(v.as_bytes().ct_eq(flow.binding.as_bytes())))
        });
        match bound {
            Some(true) => flows.remove(state).ok_or(CallbackRefusal::Unknown),
            Some(false) => Err(CallbackRefusal::OtherBrowser),
            None => Err(CallbackRefusal::Unknown),
        }
    };
    let flow = match taken {
        Ok(flow) if flow.expires > Instant::now() => flow,
        Err(CallbackRefusal::OtherBrowser) => {
            return page(
                StatusCode::BAD_REQUEST,
                "this sign-in was started in another browser: start it again from berth",
            )
        }
        _ => {
            return page(
                StatusCode::BAD_REQUEST,
                "this sign-in expired or was already used: start it again from berth",
            )
        }
    };
    let mut response = match (&q.error, &q.code) {
        (Some(_), _) | (None, None) => refused(&flow, "the provider did not sign you in"),
        (None, Some(code)) => finish(auth, &flow, code).await,
    };
    if let Ok(clear) = HeaderValue::from_str(&auth.cookie(&flow.id, "", 0)) {
        response.headers_mut().insert(header::SET_COOKIE, clear);
    }
    response
}

async fn finish(auth: &Auth, flow: &Flow, code: &str) -> Response {
    let provider = auth.providers[flow.provider].clone();
    let Some(callback) = auth.callback.as_deref() else {
        return refused(flow, "this hub has no sign-in providers");
    };
    let claims = match provider
        .claims(code, callback, &flow.verifier, &flow.nonce, &auth.lifetimes)
        .await
    {
        Ok(claims) => claims,
        Err(e) => {
            tracing::warn!("sign-in through `{}` refused: {e:#}", provider.config.id);
            return refused(flow, &format!("{e:#}"));
        }
    };
    if !claims.allowed_by(&provider.config) {
        return refused(flow, "this hub does not admit your account");
    }
    let code = random_b64();
    let grant = Grant {
        provider: flow.provider,
        claims,
        app_challenge: flow.app_challenge.clone(),
        app_redirect: flow.app_redirect.clone(),
        label: flow.label.clone(),
        expires: Instant::now() + auth.lifetimes.hub_code,
    };
    if !auth.keep_grant(code.clone(), grant) {
        return refused(flow, "too many sign-ins in progress");
    }
    back_to_app(flow, &[("code", &code)])
}

#[derive(Deserialize)]
pub(crate) struct TokenBody {
    grant_type: String,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    code_verifier: Option<String>,
    #[serde(default)]
    redirect_uri: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
}

fn invalid_grant(why: &str) -> Refusal {
    Refusal::Invalid(format!("invalid_grant: {why}"))
}

fn session_reply(
    issued: &sessions::Issued,
    member: &str,
    approved: bool,
) -> Json<serde_json::Value> {
    Json(json!({
        "session": issued.session,
        "member": member,
        "status": if approved { "approved" } else { "pending" },
        "access_token": issued.access,
        "refresh_token": issued.refresh,
        "token_type": "Bearer",
        "expires_in": issued.expires_in,
    }))
}

pub(crate) async fn token(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<TokenBody>,
) -> Reply {
    match b.grant_type.as_str() {
        "authorization_code" => redeem(&s, &headers, b),
        "refresh_token" => refresh(&s, b),
        other => Err(Refusal::Invalid(format!("unsupported_grant_type: {other}")).into()),
    }
}

fn redeem(s: &Shared, headers: &HeaderMap, b: TokenBody) -> Reply {
    let auth = &s.auth;
    let (Some(code), Some(verifier), Some(redirect_uri)) =
        (b.code, b.code_verifier, b.redirect_uri)
    else {
        return Err(invalid_grant("code, code_verifier and redirect_uri are needed").into());
    };
    let grant = auth.grants.lock().unwrap().remove(&code);
    let Some(grant) = grant else {
        return Err(invalid_grant("unknown or used code").into());
    };
    if grant.expires <= Instant::now() {
        return Err(invalid_grant("the code expired").into());
    }
    if grant.app_redirect != redirect_uri {
        return Err(invalid_grant("redirect_uri does not match the sign-in").into());
    }
    let proven = is_pkce_text(&verifier, 43)
        && bool::from(
            s256(&verifier)
                .as_bytes()
                .ct_eq(grant.app_challenge.as_bytes()),
        );
    if !proven {
        return Err(invalid_grant("code_verifier does not match").into());
    }
    let provider = auth.providers[grant.provider].clone();
    let (admitted, ended) = {
        let mut store = s.store.lock().unwrap();
        let linking = if bearer(headers).is_empty() {
            None
        } else {
            match authorize(&store, headers, Need::Signed)? {
                Principal::Root => {
                    return Err(Refusal::Denied(
                        "the admin token cannot hold a sign-in: link it to a member".into(),
                    )
                    .into())
                }
                Principal::Member(m) => Some(m),
            }
        };
        let sign_in = SignIn {
            provider: &provider.config,
            claims: &grant.claims,
            label: &grant.label,
        };
        let mut admitted =
            identities::admit(&mut store.db, &sign_in, linking.as_ref(), &auth.lifetimes)?;
        let ended = std::mem::take(&mut admitted.ended);
        (admitted, ended)
    };
    for e in ended {
        s.end(e);
    }
    Ok(session_reply(
        &admitted.issued,
        &admitted.member,
        admitted.approved,
    ))
}

fn refresh(s: &Shared, b: TokenBody) -> Reply {
    let Some(token) = b.refresh_token else {
        return Err(invalid_grant("refresh_token is needed").into());
    };
    let store = s.store.lock().unwrap();
    let refreshed =
        sessions::refresh(&store.db, &token, &s.auth.lifetimes).map_err(Refusal::Internal)?;
    match refreshed {
        Ok((issued, member)) => {
            let approved: bool = store
                .db
                .query_row(
                    "SELECT status = 'approved' FROM members WHERE id = ?1",
                    [&member],
                    |r| r.get(0),
                )
                .map_err(Refusal::from)?;
            Ok(session_reply(&issued, &member, approved))
        }
        Err(RefreshRefusal::Reused { session, member }) => {
            record(
                &store.db,
                ("hub", "hub"),
                AuditAction::SessionRevoked,
                &session,
                json!({ "member": member, "reason": "refresh token used twice" }),
            )
            .map_err(Refusal::Internal)?;
            drop(store);
            s.end(Ended {
                member,
                why: EndedWhy::Revoked,
                session: Some(session),
            });
            Err(invalid_grant("this refresh token was already used: sign in again").into())
        }
        Err(RefreshRefusal::Unknown) => Err(invalid_grant("unknown refresh token").into()),
        Err(RefreshRefusal::Ended) => Err(invalid_grant("the session ended: sign in again").into()),
    }
}

#[derive(Deserialize)]
pub(crate) struct RevokeBody {
    refresh_token: String,
}

pub(crate) async fn revoke(State(s): State<Shared>, Json(b): Json<RevokeBody>) -> Reply {
    let gone = {
        let store = s.store.lock().unwrap();
        sessions::revoke_by_refresh(&store.db, &b.refresh_token).map_err(Refusal::Internal)?
    };
    if let Some((session, member)) = gone {
        s.end(Ended {
            member,
            why: EndedWhy::Revoked,
            session: Some(session),
        });
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct UnlinkBody {
    issuer: String,
    subject: String,
}

pub(crate) async fn unlink(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<UnlinkBody>,
) -> Reply {
    let ended = {
        let mut store = s.store.lock().unwrap();
        let me = authorize(&store, &headers, Need::Signed)?.into_member()?;
        identities::unlink(&mut store.db, &me, &b.issuer, &b.subject)?
    };
    for e in ended {
        s.end(e);
    }
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_loopback_ip_literal_with_the_fixed_path_is_a_redirect() {
        assert!(loopback_redirect("http://127.0.0.1:5000/berth/hub-callback").is_ok());
        assert!(loopback_redirect("http://[::1]:5000/berth/hub-callback").is_ok());
        for bad in [
            "http://localhost:5000/berth/hub-callback",
            "http://10.0.0.1:5000/berth/hub-callback",
            "https://127.0.0.1:5000/berth/hub-callback",
            "http://127.0.0.1/berth/hub-callback",
            "http://127.0.0.1:5000/other",
            "http://127.0.0.1:5000/berth/hub-callback?x=1",
            "http://u:p@127.0.0.1:5000/berth/hub-callback",
            "http://127.0.0.2:5000/berth/hub-callback",
        ] {
            assert!(loopback_redirect(bad).is_err(), "{bad} must be refused");
        }
    }

    #[test]
    fn an_error_page_escapes_what_it_shows() {
        assert_eq!(escape("<a href='x'>&"), "&lt;a href=&#39;x&#39;&gt;&amp;");
    }
}
