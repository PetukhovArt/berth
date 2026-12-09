use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use berth_hub::client::{HubClient, HubSession};
use berth_hub::mock::{Alg, Forge, MockIssuer, MockUser};
use berth_hub::{
    serve_with, AdminChange, AuditAction, AuthConfig, Hub, Lifetimes, MemberStatus, Options,
};
use futures_util::StreamExt;
use serde_json::Value;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use url::Url;

const CLIENT: &str = "berth-hub";
const SECRET: &str = "mock-client-secret";
const ADMIN: &str = "admin-secret";
const REVOKED: u16 = 1008;
const EXPIRED: u16 = 4002;

struct Bench {
    dir: tempfile::TempDir,
    hub: Hub,
    url: String,
    a: MockIssuer,
    b: MockIssuer,
    http: reqwest::Client,
}

struct Tuning {
    lifetimes: Lifetimes,
    ping_every: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            lifetimes: Lifetimes {
                jwks_refetch_after: Duration::ZERO,
                ..Lifetimes::default()
            },
            ping_every: Duration::from_secs(30),
        }
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn provider_block(id: &str, issuer: &str, extra: &str) -> String {
    format!(
        "[[provider]]\nid = \"{id}\"\nname = \"{id} SSO\"\nissuer = \"{issuer}\"\nclient_id = \"{CLIENT}\"\nclient_secret_file = \"secret\"\ngroups_claim = \"groups\"\n{extra}\n"
    )
}

async fn bench_tuned(corp: &str, lab: &str, tuning: Tuning) -> Bench {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("secret"), SECRET).unwrap();
    let a = MockIssuer::start(CLIENT, SECRET).await.unwrap();
    let b = MockIssuer::start(CLIENT, SECRET).await.unwrap();
    let mut attempt = 0;
    let hub = loop {
        attempt += 1;
        let port = free_port();
        let text = format!(
            "[auth]\npublic_url = \"http://127.0.0.1:{port}\"\n\n{}{}",
            provider_block("corp", &a.url, corp),
            provider_block("lab", &b.url, lab)
        );
        let mut auth = AuthConfig::parse(&text, dir.path()).unwrap();
        auth.lifetimes = tuning.lifetimes;
        let served = serve_with(
            &dir.path().join("hub.db"),
            SocketAddr::from(([127, 0, 0, 1], port)),
            Options {
                admin_token: Some(ADMIN.into()),
                auth: Some(auth),
                ping_every: tuning.ping_every,
                ..Options::default()
            },
        )
        .await;
        match served {
            Ok(hub) => break hub,
            Err(e) if attempt < 5 => {
                eprintln!("port {port} taken by a parallel test, retrying: {e}")
            }
            Err(e) => panic!("hub did not bind: {e}"),
        }
    };
    let url = format!("http://{}", hub.addr);
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    Bench {
        dir,
        hub,
        url,
        a,
        b,
        http,
    }
}

async fn bench(corp: &str, lab: &str) -> Bench {
    bench_tuned(corp, lab, Tuning::default()).await
}

const MEMBERS: &str = "default_role = \"member\"";

struct App {
    verifier: String,
    state: String,
    redirect: String,
}

impl App {
    fn new() -> Self {
        let verifier = URL_SAFE_NO_PAD.encode(rand_bytes());
        Self {
            verifier,
            state: URL_SAFE_NO_PAD.encode(rand_bytes()),
            redirect: format!("http://127.0.0.1:{}/berth/hub-callback", free_port()),
        }
    }

    fn challenge(&self) -> String {
        URL_SAFE_NO_PAD.encode(ring::digest::digest(
            &ring::digest::SHA256,
            self.verifier.as_bytes(),
        ))
    }
}

fn rand_bytes() -> [u8; 32] {
    let mut bytes = [0u8; 32];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes).unwrap();
    bytes
}

fn location(r: &reqwest::Response) -> String {
    r.headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

fn start_url(b: &Bench, provider: &str, app: &App, redirect: &str) -> String {
    let mut u = Url::parse(&format!("{}/auth/start", b.url)).unwrap();
    u.query_pairs_mut()
        .append_pair("provider", provider)
        .append_pair("redirect_uri", redirect)
        .append_pair("state", &app.state)
        .append_pair("code_challenge", &app.challenge())
        .append_pair("code_challenge_method", "S256")
        .append_pair("label", "test laptop");
    u.to_string()
}

struct Started {
    cookie: String,
    callback: String,
}

async fn start(b: &Bench, provider: &str, app: &App) -> Started {
    let r = b
        .http
        .get(start_url(b, provider, app, &app.redirect))
        .send()
        .await
        .unwrap();
    assert_eq!(
        r.status(),
        302,
        "start: {}",
        r.text().await.unwrap_or_default()
    );
    let cookie = r
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let authorize = location(&r);
    let r = b.http.get(&authorize).send().await.unwrap();
    assert_eq!(r.status(), 302, "authorize");
    Started {
        cookie,
        callback: location(&r),
    }
}

async fn callback(b: &Bench, started: &Started, cookie: Option<&str>) -> reqwest::Response {
    let mut request = b.http.get(&started.callback);
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    request.send().await.unwrap()
}

fn query(location: &str, key: &str) -> Option<String> {
    Url::parse(location)
        .ok()?
        .query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

async fn browse(b: &Bench, provider: &str, app: &App) -> String {
    let started = start(b, provider, app).await;
    let r = callback(b, &started, Some(&started.cookie)).await;
    assert_eq!(
        r.status(),
        302,
        "callback: {}",
        r.text().await.unwrap_or_default()
    );
    let back = location(&r);
    assert!(back.starts_with(&app.redirect), "{back}");
    assert_eq!(query(&back, "state").as_deref(), Some(app.state.as_str()));
    back
}

async fn code_for(b: &Bench, provider: &str, app: &App) -> String {
    let back = browse(b, provider, app).await;
    query(&back, "code").unwrap_or_else(|| panic!("no code in {back}"))
}

async fn try_sign_in(
    b: &Bench,
    provider: &str,
    linking: Option<&str>,
) -> anyhow::Result<HubSession> {
    let app = App::new();
    let code = code_for(b, provider, &app).await;
    HubClient::new(&b.url, linking.unwrap_or(""))
        .unwrap()
        .redeem(&code, &app.verifier, &app.redirect)
        .await
}

async fn sign_in(b: &Bench, provider: &str, linking: Option<&str>) -> HubSession {
    try_sign_in(b, provider, linking).await.unwrap()
}

fn client(b: &Bench, token: &str) -> HubClient {
    HubClient::new(&b.url, token).unwrap()
}

async fn me(b: &Bench, token: &str) -> (u16, Value) {
    let r = b
        .http
        .get(format!("{}/me", b.url))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    let status = r.status().as_u16();
    (status, r.json().await.unwrap_or(Value::Null))
}

async fn open_stream(b: &Bench, token: &str) -> WebSocketStream<TcpStream> {
    let tcp = TcpStream::connect(b.hub.addr).await.unwrap();
    let mut request = format!("ws://{}/stream", b.hub.addr)
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    tokio_tungstenite::client_async(request, tcp)
        .await
        .unwrap()
        .0
}

async fn close_code(ws: &mut WebSocketStream<TcpStream>, wait: Duration) -> Option<u16> {
    tokio::time::timeout(wait, async {
        while let Some(Ok(message)) = ws.next().await {
            if let Message::Close(frame) = message {
                return frame.map(|f| u16::from(f.code));
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}

fn admin(b: &Bench) -> HubClient {
    client(b, ADMIN)
}

#[tokio::test]
async fn a_newcomer_signs_in_with_the_default_role_and_reads_posts_and_streams() {
    let b = bench(MEMBERS, "").await;
    let s = sign_in(&b, "corp", None).await;
    assert_eq!(s.status, MemberStatus::Approved);
    assert!(s.access_token.starts_with("bha_") && s.refresh_token.starts_with("bhr_"));
    let ann = client(&b, &s.access_token);
    ann.create_channel("T-1").await.unwrap();
    let mut live = ann.subscribe(None).await.unwrap();
    let posted = ann.post("T-1", "hello", None).await.unwrap();
    assert!(ann.channels().await.unwrap().iter().any(|c| c.key == "T-1"));
    let next = tokio::time::timeout(Duration::from_secs(5), live.next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next, berth_hub::Next::Event(posted));
    let (status, me) = me(&b, &s.access_token).await;
    assert_eq!(status, 200);
    assert_eq!(me["session"], s.session.as_str());
    assert_eq!(me["identities"][0]["provider"], "corp");
    assert_eq!(me["identities"][0]["email"], "ann@example.com");
}

#[tokio::test]
async fn a_second_provider_links_to_the_signed_in_member_and_then_signs_into_it() {
    let b = bench(MEMBERS, "").await;
    let first = sign_in(&b, "corp", None).await;
    b.b.sign_in_as(MockUser::named("ann-at-lab"));
    let linked = sign_in(&b, "lab", Some(&first.access_token)).await;
    assert_eq!(linked.member, first.member);
    let again = sign_in(&b, "lab", None).await;
    assert_eq!(again.member, first.member);
    let view = admin(&b).admin_view().await.unwrap();
    let ann = view.members.iter().find(|m| m.id == first.member).unwrap();
    assert_eq!(ann.identities.len(), 2);
    assert_eq!(ann.sessions.len(), 3);
    assert!(view
        .audit
        .iter()
        .any(|e| e.action == AuditAction::IdentityLinked));
    assert_eq!(
        view.members
            .iter()
            .filter(|m| m.status != MemberStatus::Revoked)
            .count(),
        1
    );
}

#[tokio::test]
async fn linking_an_identity_that_belongs_to_someone_else_is_a_conflict() {
    let b = bench(MEMBERS, MEMBERS).await;
    let ann = sign_in(&b, "corp", None).await;
    b.b.sign_in_as(MockUser::named("bob"));
    let bob = sign_in(&b, "lab", None).await;
    assert_ne!(ann.member, bob.member);
    let e = try_sign_in(&b, "lab", Some(&ann.access_token))
        .await
        .err()
        .unwrap();
    assert!(format!("{e}").contains("409"), "{e}");
}

#[tokio::test]
async fn revoking_a_member_ends_its_access_its_refresh_its_stream_and_its_agents() {
    let b = bench(MEMBERS, "").await;
    let s = sign_in(&b, "corp", None).await;
    let ann = client(&b, &s.access_token);
    ann.create_channel("T-2").await.unwrap();
    let agent = ann.agent("fixer").await.unwrap();
    let mut ws = open_stream(&b, &s.access_token).await;
    admin(&b)
        .admin_change(&AdminChange::Revoke {
            member: s.member.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        close_code(&mut ws, Duration::from_secs(5)).await,
        Some(REVOKED)
    );
    let refused = ann.channels().await.err().unwrap();
    assert!(format!("{refused}").contains("401"), "{refused}");
    assert!(client(&b, "").refresh(&s.refresh_token).await.is_err());
    assert!(ann.post("T-2", "still here", Some(&agent)).await.is_err());
    assert!(try_sign_in(&b, "corp", None).await.is_err());
}

#[tokio::test]
async fn revoking_one_session_ends_only_that_session() {
    let b = bench(MEMBERS, "").await;
    let one = sign_in(&b, "corp", None).await;
    let two = sign_in(&b, "corp", None).await;
    assert_eq!(one.member, two.member);
    let mut ws_one = open_stream(&b, &one.access_token).await;
    let mut ws_two = open_stream(&b, &two.access_token).await;
    admin(&b)
        .admin_change(&AdminChange::RevokeSession {
            session: one.session.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        close_code(&mut ws_one, Duration::from_secs(5)).await,
        Some(REVOKED)
    );
    assert_eq!(
        close_code(&mut ws_two, Duration::from_millis(300)).await,
        None
    );
    assert_eq!(me(&b, &one.access_token).await.0, 401);
    assert_eq!(me(&b, &two.access_token).await.0, 200);
    let view = admin(&b).admin_view().await.unwrap();
    let sessions = &view.members[0].sessions;
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, two.session);
    assert_eq!(sessions[0].label, "test laptop");
    assert!(view
        .audit
        .iter()
        .any(|e| e.action == AuditAction::SessionRevoked));
}

#[tokio::test]
async fn an_admin_cannot_revoke_the_session_it_signed_in_with() {
    let rules = "[[provider.roles]]\ngroup = \"hub-admins\"\nrole = \"admin\"\n";
    let b = bench(rules, "").await;
    b.a.sign_in_as(MockUser::named("ann").in_groups(&["hub-admins"]));
    let current = sign_in(&b, "corp", None).await;
    let other = sign_in(&b, "corp", None).await;
    let as_ann = client(&b, &current.access_token);
    let e = as_ann
        .admin_change(&AdminChange::RevokeSession {
            session: current.session.clone(),
        })
        .await
        .unwrap_err();
    assert!(format!("{e}").contains("409"), "{e}");
    assert_eq!(me(&b, &current.access_token).await.0, 200);
    as_ann
        .admin_change(&AdminChange::RevokeSession {
            session: other.session.clone(),
        })
        .await
        .unwrap();
    assert_eq!(me(&b, &other.access_token).await.0, 401);
    assert_eq!(me(&b, &current.access_token).await.0, 200);
}

#[tokio::test]
async fn the_callback_refuses_every_forged_id_token() {
    let b = bench(MEMBERS, "").await;
    for forge in [
        Forge::AlgNone,
        Forge::Hs256,
        Forge::UnknownKid,
        Forge::BadSignature,
        Forge::WrongIssuer,
        Forge::WrongAudience,
        Forge::AzpMismatch,
        Forge::Expired,
        Forge::WrongNonce,
    ] {
        b.a.forge(forge);
        let fetched = b.a.jwks_fetches();
        let back = browse(&b, "corp", &App::new()).await;
        assert_eq!(query(&back, "code"), None, "{forge:?} got through");
        assert_eq!(query(&back, "error").as_deref(), Some("access_denied"));
        if forge == Forge::UnknownKid {
            assert!(
                b.a.jwks_fetches() > fetched,
                "an unknown kid refetches the keys"
            );
        }
    }
    b.a.forge(Forge::Nothing);
    assert!(try_sign_in(&b, "corp", None).await.is_ok());
}

#[tokio::test]
async fn an_rs256_id_token_and_a_rotated_key_both_sign_in() {
    let b = bench(MEMBERS, "").await;
    b.a.sign_with(Alg::Rs256);
    sign_in(&b, "corp", None).await;
    b.a.sign_with(Alg::Es256);
    sign_in(&b, "corp", None).await;
    b.a.rotate_key().unwrap();
    sign_in(&b, "corp", None).await;
}

#[tokio::test]
async fn the_callback_refuses_a_missing_or_wrong_state_or_cookie_and_a_replay() {
    let b = bench(MEMBERS, "").await;
    let app = App::new();
    let started = start(&b, "corp", &app).await;
    assert_eq!(callback(&b, &started, None).await.status(), 400);
    let wrong = format!("{}x", started.cookie);
    assert_eq!(callback(&b, &started, Some(&wrong)).await.status(), 400);
    let ok = callback(&b, &started, Some(&started.cookie)).await;
    assert_eq!(ok.status(), 302);
    assert!(query(&location(&ok), "code").is_some());
    assert_eq!(
        callback(&b, &started, Some(&started.cookie)).await.status(),
        400
    );
    let no_state = b
        .http
        .get(format!("{}/auth/callback?code=x", b.url))
        .send()
        .await
        .unwrap();
    assert_eq!(no_state.status(), 400);
    let unknown = b
        .http
        .get(format!("{}/auth/callback?code=x&state=nope", b.url))
        .header("cookie", started.cookie.as_str())
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), 400);
}

#[tokio::test]
async fn the_token_endpoint_refuses_a_wrong_verifier_another_redirect_and_a_used_code() {
    let b = bench(MEMBERS, "").await;
    let anon = client(&b, "");

    let app = App::new();
    let code = code_for(&b, "corp", &app).await;
    let other = App::new();
    let e = anon
        .redeem(&code, &other.verifier, &app.redirect)
        .await
        .err()
        .unwrap();
    assert!(format!("{e}").contains("invalid_grant"), "{e}");
    assert!(anon
        .redeem(&code, &app.verifier, &app.redirect)
        .await
        .is_err());

    let app = App::new();
    let code = code_for(&b, "corp", &app).await;
    let elsewhere = "http://127.0.0.1:1/berth/hub-callback";
    assert!(anon.redeem(&code, &app.verifier, elsewhere).await.is_err());

    let app = App::new();
    let code = code_for(&b, "corp", &app).await;
    anon.redeem(&code, &app.verifier, &app.redirect)
        .await
        .unwrap();
    assert!(anon
        .redeem(&code, &app.verifier, &app.redirect)
        .await
        .is_err());
}

#[tokio::test]
async fn an_expired_hub_code_is_refused() {
    let tuning = Tuning {
        lifetimes: Lifetimes {
            hub_code: Duration::from_millis(200),
            ..Tuning::default().lifetimes
        },
        ..Tuning::default()
    };
    let b = bench_tuned(MEMBERS, "", tuning).await;
    let app = App::new();
    let code = code_for(&b, "corp", &app).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let e = client(&b, "")
        .redeem(&code, &app.verifier, &app.redirect)
        .await
        .err()
        .unwrap();
    assert!(format!("{e}").contains("expired"), "{e}");
}

#[tokio::test]
async fn the_start_refuses_a_redirect_off_loopback_or_off_the_callback_path() {
    let b = bench(MEMBERS, "").await;
    let app = App::new();
    for redirect in [
        "http://localhost:5000/berth/hub-callback",
        "http://192.168.1.10:5000/berth/hub-callback",
        "https://127.0.0.1:5000/berth/hub-callback",
        "http://127.0.0.1:5000/elsewhere",
        "http://127.0.0.1/berth/hub-callback",
        "http://127.0.0.1:5000/berth/hub-callback?next=x",
        "https://evil.example/berth/hub-callback",
    ] {
        let r = b
            .http
            .get(start_url(&b, "corp", &app, redirect))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400, "{redirect}");
        assert!(r.headers().get("location").is_none(), "{redirect}");
    }
    let unknown = b
        .http
        .get(start_url(&b, "nobody", &app, &app.redirect))
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), 400);
    let plain = start_url(&b, "corp", &app, &app.redirect).replace("S256", "plain");
    assert_eq!(b.http.get(plain).send().await.unwrap().status(), 400);
}

#[tokio::test]
async fn a_refresh_rotates_and_a_reused_refresh_token_ends_the_session() {
    let tuning = Tuning {
        lifetimes: Lifetimes {
            refresh_reuse_grace: Duration::from_secs(3),
            ..Tuning::default().lifetimes
        },
        ..Tuning::default()
    };
    let b = bench_tuned(MEMBERS, "", tuning).await;
    let s = sign_in(&b, "corp", None).await;
    let anon = client(&b, "");
    let first = anon.refresh(&s.refresh_token).await.unwrap();
    assert_eq!(first.session, s.session);
    assert_ne!(first.refresh_token, s.refresh_token);
    assert_ne!(first.access_token, s.access_token);
    assert_eq!(me(&b, &s.access_token).await.0, 401);
    assert_eq!(me(&b, &first.access_token).await.0, 200);

    let retried = anon.refresh(&s.refresh_token).await.unwrap();
    assert_eq!(retried.session, s.session);

    tokio::time::sleep(Duration::from_millis(3200)).await;
    let mut ws = open_stream(&b, &retried.access_token).await;
    let e = anon.refresh(&first.refresh_token).await.err().unwrap();
    assert!(format!("{e}").contains("already used"), "{e}");
    assert_eq!(
        close_code(&mut ws, Duration::from_secs(5)).await,
        Some(REVOKED)
    );
    assert!(anon.refresh(&retried.refresh_token).await.is_err());
    assert_eq!(me(&b, &retried.access_token).await.0, 401);
}

#[tokio::test]
async fn an_expired_access_token_is_refused_until_refreshed() {
    let tuning = Tuning {
        lifetimes: Lifetimes {
            access: Duration::from_millis(800),
            ..Tuning::default().lifetimes
        },
        ping_every: Duration::from_millis(200),
    };
    let b = bench_tuned(MEMBERS, "", tuning).await;
    let s = sign_in(&b, "corp", None).await;
    let mut ws = open_stream(&b, &s.access_token).await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    let (status, _) = me(&b, &s.access_token).await;
    assert_eq!(status, 401);
    assert_eq!(
        close_code(&mut ws, Duration::from_secs(5)).await,
        Some(EXPIRED)
    );
    let fresh = client(&b, "").refresh(&s.refresh_token).await.unwrap();
    assert_eq!(me(&b, &fresh.access_token).await.0, 200);
}

#[tokio::test]
async fn group_rules_map_roles_and_an_admin_choice_survives_the_next_sign_in() {
    let rules = "[[provider.roles]]\ngroup = \"hub-admins\"\nrole = \"admin\"\n[[provider.roles]]\ngroup = \"devs\"\nrole = \"Member\"\n";
    let b = bench(rules, "").await;
    let role_of = |token: String| {
        let b = &b;
        async move { me(b, &token).await.1["role"]["id"].clone() }
    };

    b.a.sign_in_as(MockUser::named("ann").in_groups(&["devs"]));
    let s = sign_in(&b, "corp", None).await;
    assert_eq!(s.status, MemberStatus::Approved);
    assert_eq!(role_of(s.access_token).await, "member");

    b.a.sign_in_as(MockUser::named("ann").in_groups(&["devs", "hub-admins"]));
    let s = sign_in(&b, "corp", None).await;
    assert_eq!(role_of(s.access_token).await, "admin");

    admin(&b)
        .admin_change(&AdminChange::SetRole {
            member: s.member.clone(),
            role: "guest".into(),
        })
        .await
        .unwrap();
    let s = sign_in(&b, "corp", None).await;
    assert_eq!(role_of(s.access_token).await, "guest");

    b.a.sign_in_as(MockUser::named("cy"));
    let cy = sign_in(&b, "corp", None).await;
    assert_eq!(cy.status, MemberStatus::Pending);
}

#[tokio::test]
async fn groups_come_from_userinfo_when_the_id_token_has_none() {
    let rule = "[[provider.roles]]\ngroup = \"devs\"\nrole = \"member\"\n";
    let b = bench(rule, "").await;
    b.a.groups_only_in_userinfo(true);
    b.a.sign_in_as(MockUser::named("ann").in_groups(&["devs"]));
    let s = sign_in(&b, "corp", None).await;
    assert_eq!(s.status, MemberStatus::Approved);
}

#[tokio::test]
async fn a_pending_newcomer_waits_for_an_admin_then_works_with_the_same_token() {
    let b = bench("", "").await;
    let s = sign_in(&b, "corp", None).await;
    assert_eq!(s.status, MemberStatus::Pending);
    let ann = client(&b, &s.access_token);
    let waiting = ann.channels().await.err().unwrap();
    assert!(format!("{waiting}").contains("403"), "{waiting}");
    let view = admin(&b).admin_view().await.unwrap();
    let pending = view
        .members
        .iter()
        .find(|m| m.status == MemberStatus::Pending)
        .unwrap();
    assert_eq!(pending.name, "ann");
    assert!(view
        .audit
        .iter()
        .any(|e| e.action == AuditAction::MemberSignedUp));
    admin(&b)
        .admin_change(&AdminChange::SetRole {
            member: s.member.clone(),
            role: "member".into(),
        })
        .await
        .unwrap();
    ann.channels().await.unwrap();
}

#[tokio::test]
async fn the_allow_list_refuses_another_email_domain() {
    let b = bench("[provider.allow]\nemail_domains = [\"corp.example\"]", "").await;
    let back = browse(&b, "corp", &App::new()).await;
    assert_eq!(query(&back, "code"), None);
    assert_eq!(query(&back, "error").as_deref(), Some("access_denied"));
}

#[tokio::test]
async fn unlinking_ends_that_identitys_sessions_but_not_the_one_in_use() {
    let b = bench(MEMBERS, "").await;
    let corp = sign_in(&b, "corp", None).await;
    b.b.sign_in_as(MockUser::named("ann-at-lab"));
    let lab = sign_in(&b, "lab", Some(&corp.access_token)).await;
    let unlink = |token: &str, issuer: &str, subject: &str| {
        b.http
            .post(format!("{}/auth/identities/unlink", b.url))
            .bearer_auth(token)
            .json(&serde_json::json!({ "issuer": issuer, "subject": subject }))
            .send()
    };
    let r = unlink(&corp.access_token, &b.a.url, "ann").await.unwrap();
    assert_eq!(r.status(), 409);
    let r = unlink(&corp.access_token, &b.b.url, "ann-at-lab")
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(me(&b, &lab.access_token).await.0, 401);
    let (_, me) = me(&b, &corp.access_token).await;
    assert_eq!(me["identities"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn signing_out_revokes_the_session_behind_a_refresh_token() {
    let b = bench(MEMBERS, "").await;
    let s = sign_in(&b, "corp", None).await;
    client(&b, "")
        .revoke_session(&s.refresh_token)
        .await
        .unwrap();
    assert_eq!(me(&b, &s.access_token).await.0, 401);
    assert!(client(&b, "").refresh(&s.refresh_token).await.is_err());
}

#[tokio::test]
async fn providers_are_listed_without_secrets_and_pairing_still_works() {
    let b = bench(MEMBERS, "").await;
    let listed = client(&b, "").providers().await.unwrap();
    let ids: Vec<_> = listed.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["corp", "lab"]);
    let raw = b
        .http
        .get(format!("{}/auth/providers", b.url))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!raw.contains(SECRET));

    let (id, token) = HubClient::pair(&b.url, "laptop").await.unwrap();
    admin(&b)
        .admin_change(&AdminChange::SetRole {
            member: id,
            role: "member".into(),
        })
        .await
        .unwrap();
    client(&b, &token).channels().await.unwrap();
}

#[tokio::test]
async fn a_hub_without_providers_lists_none() {
    let dir = tempfile::tempdir().unwrap();
    let hub = berth_hub::serve(
        &dir.path().join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        None,
        None,
    )
    .await
    .unwrap();
    let url = format!("http://{}", hub.addr);
    assert!(HubClient::new(&url, "")
        .unwrap()
        .providers()
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn an_empty_bearer_matches_no_member_signed_in_or_paired() {
    let b = bench(MEMBERS, "").await;
    sign_in(&b, "corp", None).await;
    for header in ["Bearer ", "Bearer", ""] {
        let mut request = b.http.get(format!("{}/channels", b.url));
        if !header.is_empty() {
            request = request.header("authorization", header);
        }
        assert_eq!(request.send().await.unwrap().status(), 401, "{header:?}");
    }
    let db = rusqlite::Connection::open(b.dir.path().join("hub.db")).unwrap();
    let empty: i64 = db
        .query_row("SELECT COUNT(*) FROM members WHERE token = ''", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(empty, 0);
}

fn old_hub_db(path: &std::path::Path) {
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(
        "CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
         CREATE TABLE members (
           id TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL,
           owner TEXT, token TEXT NOT NULL, status TEXT NOT NULL,
           role TEXT, created_at INTEGER NOT NULL, display TEXT);
         CREATE TABLE channels (key TEXT PRIMARY KEY, created_at INTEGER NOT NULL,
           shared INTEGER NOT NULL DEFAULT 0, owner TEXT);
         CREATE TABLE channel_members (
           channel TEXT NOT NULL, member TEXT NOT NULL, last_read INTEGER NOT NULL DEFAULT 0,
           PRIMARY KEY (channel, member));
         CREATE TABLE events (
           seq INTEGER PRIMARY KEY AUTOINCREMENT, kind INTEGER NOT NULL, author TEXT NOT NULL,
           channel TEXT NOT NULL, tags TEXT NOT NULL, content TEXT NOT NULL,
           created_at INTEGER NOT NULL);
         INSERT INTO meta (k, v) VALUES ('admin_token', 'old-admin');
         INSERT INTO members (id, name, kind, token, status, role, created_at)
           VALUES ('m-old', 'ann', 'person', 'old-device-token', 'approved', 'member', 1);
         INSERT INTO channels (key, created_at, owner) VALUES ('OLD-1', 1, 'm-old');
         INSERT INTO channel_members (channel, member) VALUES ('OLD-1', 'm-old');",
    )
    .unwrap();
}

#[tokio::test]
async fn an_old_hub_database_opens_twice_and_keeps_its_devices() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub.db");
    old_hub_db(&path);
    for _ in 0..2 {
        let hub = berth_hub::serve(&path, "127.0.0.1:0".parse().unwrap(), None, None)
            .await
            .unwrap();
        assert_eq!(hub.admin_token, "old-admin");
        let url = format!("http://{}", hub.addr);
        let ann = HubClient::new(&url, "old-device-token").unwrap();
        assert!(ann
            .channels()
            .await
            .unwrap()
            .iter()
            .any(|c| c.key == "OLD-1"));
        let view = HubClient::new(&url, "old-admin")
            .unwrap()
            .admin_view()
            .await
            .unwrap();
        assert!(view.members[0].identities.is_empty());
        hub.task.abort();
        let _ = hub.task.await;
    }
    let db = rusqlite::Connection::open(&path).unwrap();
    let source: Option<String> = db
        .query_row(
            "SELECT role_source FROM members WHERE id = 'm-old'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(source.as_deref(), Some("admin"));
}

#[tokio::test]
async fn the_loopback_catches_the_hub_code_through_a_stray_request_and_the_hub_trades_it() {
    let b = bench(MEMBERS, "").await;
    let loopback = berth_hub::login::Loopback::bind().await.unwrap();
    let start = loopback
        .start_url(&format!("{}/", b.url), "corp", "test laptop")
        .unwrap();
    let stray = format!("{}?code=forged&state=not-ours", loopback.redirect_uri());
    let waiting = tokio::spawn(loopback.callback());
    let stray_page = b.http.get(&stray).send().await.unwrap();
    assert_eq!(stray_page.status(), 404);
    let page = berth_hub::mock::browse(&start).await.unwrap();
    assert!(page.contains("Signed in to the hub"), "{page}");
    let caught = tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let s = HubClient::new(&b.url, "")
        .unwrap()
        .redeem(&caught.code, &caught.code_verifier, &caught.redirect_uri)
        .await
        .unwrap();
    assert_eq!(s.status, MemberStatus::Approved);
    assert!(client(&b, &s.access_token).channels().await.is_ok());
}

#[tokio::test]
async fn the_loopback_ends_the_wait_with_the_reason_a_provider_refused() {
    let b = bench("[provider.allow]\nemail_domains = [\"corp.example\"]", "").await;
    let loopback = berth_hub::login::Loopback::bind().await.unwrap();
    let start = loopback.start_url(&b.url, "corp", "test laptop").unwrap();
    let waiting = tokio::spawn(loopback.callback());
    berth_hub::mock::browse(&start).await.unwrap();
    let refused = tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(
        refused.to_string().contains("does not admit your account"),
        "{refused:#}"
    );
}
