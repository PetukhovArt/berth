use super::flow::s256;
use anyhow::{anyhow, Result};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{
    EcdsaKeyPair, KeyPair, RsaKeyPair, RsaPublicKeyComponents, ECDSA_P256_SHA256_FIXED_SIGNING,
    RSA_PKCS1_SHA256,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const RSA_TEST_KEY: &[u8] = include_bytes!("../../tests/fixtures/oidc-test-rsa.pk8");
const RSA_KID: &str = "rs-1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockUser {
    pub subject: String,
    pub email: Option<String>,
    pub email_verified: bool,
    pub name: Option<String>,
    pub groups: Vec<String>,
}

impl MockUser {
    pub fn named(subject: &str) -> Self {
        Self {
            subject: subject.to_string(),
            email: Some(format!("{subject}@example.com")),
            email_verified: true,
            name: Some(subject.to_string()),
            groups: Vec::new(),
        }
    }

    pub fn in_groups(mut self, groups: &[&str]) -> Self {
        self.groups = groups.iter().map(|g| g.to_string()).collect();
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forge {
    Nothing,
    AlgNone,
    Hs256,
    UnknownKid,
    BadSignature,
    WrongIssuer,
    WrongAudience,
    AzpMismatch,
    Expired,
    WrongNonce,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alg {
    Es256,
    Rs256,
}

struct Pending {
    user: MockUser,
    nonce: String,
    challenge: String,
    redirect_uri: String,
}

struct Mock {
    issuer: String,
    client_id: String,
    client_secret: String,
    user: MockUser,
    forge: Forge,
    alg: Alg,
    groups_only_in_userinfo: bool,
    codes: HashMap<String, Pending>,
    access: HashMap<String, MockUser>,
    es: (String, EcdsaKeyPair),
    rsa: RsaKeyPair,
    jwks_fetches: usize,
    rng: SystemRandom,
}

type Shared = Arc<Mutex<Mock>>;

pub struct MockIssuer {
    pub url: String,
    mock: Shared,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for MockIssuer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn es_key(rng: &SystemRandom, generation: usize) -> Result<(String, EcdsaKeyPair)> {
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, rng)
        .map_err(|_| anyhow!("cannot make a P-256 key"))?;
    let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), rng)
        .map_err(|_| anyhow!("cannot read the P-256 key"))?;
    Ok((format!("es-{generation}"), key))
}

fn token(rng: &SystemRandom) -> String {
    let mut bytes = [0u8; 24];
    ring::rand::SecureRandom::fill(rng, &mut bytes).unwrap_or_default();
    URL_SAFE_NO_PAD.encode(bytes)
}

impl MockIssuer {
    pub async fn start(client_id: &str, client_secret: &str) -> Result<Self> {
        Self::start_on(0, client_id, client_secret).await
    }

    pub async fn start_on(port: u16, client_id: &str, client_secret: &str) -> Result<Self> {
        let rng = SystemRandom::new();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
        let url = format!("http://{}", listener.local_addr()?);
        let rsa = RsaKeyPair::from_pkcs8(RSA_TEST_KEY)
            .map_err(|e| anyhow!("the RSA test key does not load: {e}"))?;
        let mock = Arc::new(Mutex::new(Mock {
            issuer: url.clone(),
            client_id: client_id.to_string(),
            client_secret: client_secret.to_string(),
            user: MockUser::named("ann"),
            forge: Forge::Nothing,
            alg: Alg::Es256,
            groups_only_in_userinfo: false,
            codes: HashMap::new(),
            access: HashMap::new(),
            es: es_key(&rng, 1)?,
            rsa,
            jwks_fetches: 0,
            rng,
        }));
        let app = Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/jwks", get(jwks))
            .route("/authorize", get(authorize))
            .route("/token", post(token_endpoint))
            .route("/userinfo", get(userinfo))
            .with_state(mock.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok(Self { url, mock, task })
    }

    pub fn sign_in_as(&self, user: MockUser) {
        self.mock.lock().unwrap().user = user;
    }

    pub fn forge(&self, forge: Forge) {
        self.mock.lock().unwrap().forge = forge;
    }

    pub fn sign_with(&self, alg: Alg) {
        self.mock.lock().unwrap().alg = alg;
    }

    pub fn groups_only_in_userinfo(&self, on: bool) {
        self.mock.lock().unwrap().groups_only_in_userinfo = on;
    }

    pub fn rotate_key(&self) -> Result<()> {
        let mut mock = self.mock.lock().unwrap();
        let next = mock
            .es
            .0
            .trim_start_matches("es-")
            .parse::<usize>()
            .unwrap_or(1)
            + 1;
        mock.es = es_key(&mock.rng, next)?;
        Ok(())
    }

    pub fn jwks_fetches(&self) -> usize {
        self.mock.lock().unwrap().jwks_fetches
    }
}

pub async fn browse(start_url: &str) -> Result<String> {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut cookies: Vec<String> = Vec::new();
    let mut at = start_url.to_string();
    for _ in 0..8 {
        let mut request = http.get(&at);
        if !cookies.is_empty() {
            request = request.header(header::COOKIE, cookies.join("; "));
        }
        let response = request.send().await?;
        for set in response.headers().get_all(header::SET_COOKIE) {
            if let Some(pair) = set.to_str().ok().and_then(|v| v.split(';').next()) {
                cookies.push(pair.trim().to_string());
            }
        }
        if response.status() != StatusCode::FOUND {
            return Ok(response.text().await?);
        }
        at = response
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| anyhow!("a redirect without a location"))?
            .to_string();
    }
    Err(anyhow!("too many redirects"))
}

async fn discovery(State(mock): State<Shared>) -> Json<Value> {
    let issuer = mock.lock().unwrap().issuer.clone();
    Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "jwks_uri": format!("{issuer}/jwks"),
        "userinfo_endpoint": format!("{issuer}/userinfo"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["ES256", "RS256"],
        "code_challenge_methods_supported": ["S256"],
    }))
}

async fn jwks(State(mock): State<Shared>) -> Json<Value> {
    let mut mock = mock.lock().unwrap();
    mock.jwks_fetches += 1;
    let point = mock.es.1.public_key().as_ref().to_vec();
    let rsa: RsaPublicKeyComponents<Vec<u8>> = mock.rsa.public().into();
    Json(json!({ "keys": [
        {
            "kty": "EC", "crv": "P-256", "use": "sig", "alg": "ES256", "kid": mock.es.0,
            "x": URL_SAFE_NO_PAD.encode(&point[1..33]),
            "y": URL_SAFE_NO_PAD.encode(&point[33..65]),
        },
        {
            "kty": "RSA", "use": "sig", "alg": "RS256", "kid": RSA_KID,
            "n": URL_SAFE_NO_PAD.encode(&rsa.n),
            "e": URL_SAFE_NO_PAD.encode(&rsa.e),
        },
    ]}))
}

#[derive(Deserialize)]
struct AuthorizeQuery {
    client_id: String,
    redirect_uri: String,
    state: String,
    nonce: String,
    code_challenge: String,
    code_challenge_method: String,
}

async fn authorize(State(mock): State<Shared>, Query(q): Query<AuthorizeQuery>) -> Response {
    let mut mock = mock.lock().unwrap();
    if q.client_id != mock.client_id || q.code_challenge_method != "S256" {
        return (StatusCode::BAD_REQUEST, "unknown client or no PKCE").into_response();
    }
    let code = token(&mock.rng);
    let user = mock.user.clone();
    mock.codes.insert(
        code.clone(),
        Pending {
            user,
            nonce: q.nonce,
            challenge: q.code_challenge,
            redirect_uri: q.redirect_uri.clone(),
        },
    );
    let Ok(mut to) = url::Url::parse(&q.redirect_uri) else {
        return (StatusCode::BAD_REQUEST, "redirect_uri is not a URL").into_response();
    };
    to.query_pairs_mut()
        .append_pair("code", &code)
        .append_pair("state", &q.state);
    (StatusCode::FOUND, [(header::LOCATION, to.to_string())]).into_response()
}

#[derive(Deserialize)]
struct TokenForm {
    grant_type: String,
    code: String,
    redirect_uri: String,
    code_verifier: String,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    client_secret: Option<String>,
}

fn basic_client(headers: &HeaderMap) -> Option<(String, String)> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let decoded = STANDARD.decode(raw.strip_prefix("Basic ")?).ok()?;
    let text = String::from_utf8(decoded).ok()?;
    let (id, secret) = text.split_once(':')?;
    let unescape = |s: &str| {
        url::form_urlencoded::parse(format!("v={s}").as_bytes())
            .next()
            .map(|(_, v)| v.into_owned())
    };
    Some((unescape(id)?, unescape(secret)?))
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn sign(mock: &Mock, claims: &Value) -> String {
    let (alg, kid) = match (mock.forge, mock.alg) {
        (Forge::AlgNone, _) => ("none", None),
        (Forge::Hs256, _) => ("HS256", None),
        (Forge::UnknownKid, _) => ("ES256", Some("nobody-knows".to_string())),
        (_, Alg::Es256) => ("ES256", Some(mock.es.0.clone())),
        (_, Alg::Rs256) => ("RS256", Some(RSA_KID.to_string())),
    };
    let header = json!({ "alg": alg, "kid": kid, "typ": "JWT" });
    let signed = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header.to_string()),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let mut signature = match alg {
        "none" => Vec::new(),
        "HS256" => {
            let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, mock.client_secret.as_bytes());
            ring::hmac::sign(&key, signed.as_bytes()).as_ref().to_vec()
        }
        "RS256" => {
            let mut out = vec![0u8; mock.rsa.public().modulus_len()];
            mock.rsa
                .sign(&RSA_PKCS1_SHA256, &mock.rng, signed.as_bytes(), &mut out)
                .expect("RSA signing works");
            out
        }
        _ => mock
            .es
            .1
            .sign(&mock.rng, signed.as_bytes())
            .expect("ECDSA signing works")
            .as_ref()
            .to_vec(),
    };
    if mock.forge == Forge::BadSignature {
        if let Some(first) = signature.first_mut() {
            *first ^= 0x55;
        }
    }
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature))
}

fn id_token(mock: &Mock, p: &Pending) -> String {
    let issued = now();
    let mut claims = json!({
        "iss": mock.issuer,
        "sub": p.user.subject,
        "aud": mock.client_id,
        "iat": issued,
        "exp": issued + 300,
        "nonce": p.nonce,
        "email": p.user.email,
        "email_verified": p.user.email_verified,
        "name": p.user.name,
    });
    if !mock.groups_only_in_userinfo {
        claims["groups"] = json!(p.user.groups);
    }
    match mock.forge {
        Forge::WrongIssuer => claims["iss"] = json!("https://elsewhere.example"),
        Forge::WrongAudience => claims["aud"] = json!("another-client"),
        Forge::AzpMismatch => {
            claims["aud"] = json!([mock.client_id, "another-client"]);
            claims["azp"] = json!("another-client");
        }
        Forge::Expired => {
            claims["iat"] = json!(issued - 3600);
            claims["exp"] = json!(issued - 600);
        }
        Forge::WrongNonce => claims["nonce"] = json!("not-the-nonce"),
        _ => {}
    }
    sign(mock, &claims)
}

async fn token_endpoint(
    State(mock): State<Shared>,
    headers: HeaderMap,
    Form(f): Form<TokenForm>,
) -> Response {
    let mut mock = mock.lock().unwrap();
    let client = basic_client(&headers).or(f.client_id.clone().zip(f.client_secret.clone()));
    if client != Some((mock.client_id.clone(), mock.client_secret.clone())) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid_client" })),
        )
            .into_response();
    }
    let pending = mock.codes.remove(&f.code);
    let valid = f.grant_type == "authorization_code"
        && pending.as_ref().is_some_and(|p| {
            p.redirect_uri == f.redirect_uri && s256(&f.code_verifier) == p.challenge
        });
    let (true, Some(pending)) = (valid, pending) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_grant" })),
        )
            .into_response();
    };
    let access = token(&mock.rng);
    mock.access.insert(access.clone(), pending.user.clone());
    let id_token = id_token(&mock, &pending);
    Json(json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": 300,
        "id_token": id_token,
    }))
    .into_response()
}

async fn userinfo(State(mock): State<Shared>, headers: HeaderMap) -> Response {
    let mock = mock.lock().unwrap();
    let user = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .and_then(|t| mock.access.get(t));
    match user {
        Some(u) => Json(json!({
            "sub": u.subject,
            "email": u.email,
            "groups": u.groups,
        }))
        .into_response(),
        None => StatusCode::UNAUTHORIZED.into_response(),
    }
}
