use crate::config::Config;
use crate::hub_admin::{self, HubView};
use crate::registry::Daemon;
use crate::store::Store;
use anyhow::{anyhow, bail, Result};
use berth_core::ServerEvent;
use berth_hub::client::{HubClient, HubSession};
use berth_hub::MemberStatus;
use rusqlite::{params, OptionalExtension};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::sync::{watch, Notify};

const CHECK_EVERY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeldHubSession {
    pub(crate) hub_url: String,
    pub(crate) session: String,
    pub(crate) member: String,
    pub(crate) pending: bool,
    pub(crate) access_token: String,
    pub(crate) access_expires: i64,
    pub(crate) refresh_token: String,
    pub(crate) refreshed_at: i64,
}

impl HeldHubSession {
    fn issued(hub_url: &str, s: &HubSession, now: i64) -> Self {
        Self {
            hub_url: hub_url.to_string(),
            session: s.session.clone(),
            member: s.member.clone(),
            pending: s.status != MemberStatus::Approved,
            access_token: s.access_token.clone(),
            access_expires: now + s.expires_in as i64,
            refresh_token: s.refresh_token.clone(),
            refreshed_at: now,
        }
    }

    fn refresh_due(&self) -> i64 {
        self.refreshed_at + (self.access_expires - self.refreshed_at) * 2 / 3
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TeamHub {
    pub(crate) url: String,
    pub(crate) token: String,
    pub(crate) holder: String,
}

pub(crate) fn same_hub(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

pub(crate) fn credential(
    hub_url: Option<&str>,
    hub_token: Option<&str>,
    held: Option<&HeldHubSession>,
) -> Option<TeamHub> {
    let signed_in = |h: &HeldHubSession| TeamHub {
        url: h.hub_url.clone(),
        token: h.access_token.clone(),
        holder: format!("session:{}", h.member),
    };
    match (hub_url, held) {
        (Some(url), Some(h)) if same_hub(url, &h.hub_url) => Some(signed_in(h)),
        (Some(url), _) => hub_token.map(|token| TeamHub {
            url: url.to_string(),
            token: token.to_string(),
            holder: format!("device:{token}"),
        }),
        (None, Some(h)) => Some(signed_in(h)),
        (None, None) => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refreshed {
    NothingHeld,
    Rotated { approval_changed: bool },
    Ended,
}

pub(crate) struct Holder {
    held: Mutex<Option<HeldHubSession>>,
    turn: tokio::sync::Mutex<()>,
    changed: Notify,
    switched: watch::Sender<u64>,
}

pub(crate) static HOLDER: LazyLock<Holder> = LazyLock::new(Holder::default);

impl Default for Holder {
    fn default() -> Self {
        Self {
            held: Mutex::new(None),
            turn: tokio::sync::Mutex::new(()),
            changed: Notify::new(),
            switched: watch::channel(0).0,
        }
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn hub_client(url: &str, token: &str, ca: Option<&str>) -> Result<HubClient> {
    HubClient::trusting(url, token, ca.map(Path::new))
}

fn load(store: &Store) -> Result<Option<HeldHubSession>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT hub_url, session, member, pending, access_token, access_expires,
                    refresh_token, refreshed_at
             FROM hub_session ORDER BY created_at DESC LIMIT 1",
            [],
            |r| {
                Ok(HeldHubSession {
                    hub_url: r.get(0)?,
                    session: r.get(1)?,
                    member: r.get(2)?,
                    pending: r.get(3)?,
                    access_token: r.get(4)?,
                    access_expires: r.get(5)?,
                    refresh_token: r.get(6)?,
                    refreshed_at: r.get(7)?,
                })
            },
        )
        .optional()?)
}

fn save(store: &Store, h: &HeldHubSession) -> Result<()> {
    let mut conn = store.conn();
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM hub_session WHERE hub_url <> ?1", [&h.hub_url])?;
    tx.execute(
        "INSERT INTO hub_session (hub_url, session, member, pending, access_token, access_expires,
                                  refresh_token, refreshed_at, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
         ON CONFLICT(hub_url) DO UPDATE SET session = excluded.session,
           member = excluded.member, pending = excluded.pending,
           access_token = excluded.access_token, access_expires = excluded.access_expires,
           refresh_token = excluded.refresh_token, refreshed_at = excluded.refreshed_at",
        params![
            h.hub_url,
            h.session,
            h.member,
            h.pending,
            h.access_token,
            h.access_expires,
            h.refresh_token,
            h.refreshed_at
        ],
    )?;
    tx.commit()?;
    Ok(())
}

fn forget(store: &Store) -> Result<()> {
    store.conn().execute("DELETE FROM hub_session", [])?;
    Ok(())
}

fn ended_by_hub(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains("invalid_grant")
}

impl Holder {
    pub(crate) fn load(&self, store: &Store) -> Result<()> {
        *self.held.lock().unwrap() = load(store)?;
        self.changed.notify_one();
        Ok(())
    }

    pub(crate) fn held(&self) -> Option<HeldHubSession> {
        self.held.lock().unwrap().clone()
    }

    fn hold(&self, store: &Store, held: Option<HeldHubSession>) -> Result<()> {
        match &held {
            Some(h) => save(store, h)?,
            None => forget(store)?,
        }
        let session = |h: &Option<HeldHubSession>| h.as_ref().map(|h| h.session.clone());
        let switched = {
            let mut current = self.held.lock().unwrap();
            let switched = session(&current) != session(&held);
            *current = held;
            switched
        };
        self.changed.notify_one();
        if switched {
            self.switched.send_modify(|n| *n += 1);
        }
        Ok(())
    }

    pub(crate) fn watch_switches(&self) -> watch::Receiver<u64> {
        self.switched.subscribe()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the four parts of a hub code trade plus where it lands"
    )]
    pub(crate) async fn sign_in(
        &self,
        store: &Store,
        hub_url: &str,
        ca: Option<&str>,
        bearer: &str,
        code: &str,
        code_verifier: &str,
        redirect_uri: &str,
    ) -> Result<(HeldHubSession, Option<HeldHubSession>)> {
        let hub_url = hub_url.trim_end_matches('/');
        let issued = hub_client(hub_url, bearer, ca)?
            .redeem(code, code_verifier, redirect_uri)
            .await?;
        let _turn = self.turn.lock().await;
        let replaced = self.held();
        let held = HeldHubSession::issued(hub_url, &issued, now());
        self.hold(store, Some(held.clone()))?;
        Ok((held, replaced))
    }

    pub(crate) async fn sign_out(&self, store: &Store) -> Result<Option<HeldHubSession>> {
        let _turn = self.turn.lock().await;
        let gone = self.held();
        self.hold(store, None)?;
        Ok(gone)
    }

    pub(crate) async fn refresh(&self, store: &Store, ca: Option<&str>) -> Result<Refreshed> {
        let _turn = self.turn.lock().await;
        let Some(held) = self.held() else {
            return Ok(Refreshed::NothingHeld);
        };
        let reply = hub_client(&held.hub_url, "", ca)?
            .refresh(&held.refresh_token)
            .await;
        match reply {
            Ok(issued) => {
                let next = HeldHubSession::issued(&held.hub_url, &issued, now());
                let approval_changed = next.pending != held.pending;
                self.hold(store, Some(next))?;
                Ok(Refreshed::Rotated { approval_changed })
            }
            Err(e) if ended_by_hub(&e) => {
                tracing::warn!(hub = %held.hub_url, error = %e, "the hub ended this daemon's sign-in: run `berth hub login` again");
                self.hold(store, None)?;
                Ok(Refreshed::Ended)
            }
            Err(e) => Err(e),
        }
    }

    fn wait(&self, now: i64) -> Duration {
        self.held().map_or(CHECK_EVERY, |h| {
            Duration::from_secs((h.refresh_due() - now).max(0) as u64).min(CHECK_EVERY)
        })
    }

    fn due(&self, now: i64) -> bool {
        self.held().is_some_and(|h| h.refresh_due() <= now)
    }
}

pub(crate) fn team(config: &Config) -> Option<TeamHub> {
    credential(
        config.hub_url.as_deref(),
        config.hub_token.as_deref(),
        HOLDER.held().as_ref(),
    )
}

pub(crate) fn pending_on(url: &str) -> Option<String> {
    HOLDER
        .held()
        .filter(|h| h.pending && same_hub(&h.hub_url, url))
        .map(|h| h.member)
}

pub async fn start(daemon: Arc<Daemon>) {
    if let Err(e) = HOLDER.load(&daemon.store) {
        tracing::warn!(error = %e, "cannot read the hub sign-in from the database");
    }
    tokio::spawn(async move {
        let mut retry_after: Option<i64> = None;
        loop {
            let wait = match retry_after {
                Some(at) => Duration::from_secs((at - now()).max(1) as u64).min(CHECK_EVERY),
                None => HOLDER.wait(now()),
            };
            tokio::select! {
                _ = daemon.shutdown.cancelled() => break,
                _ = HOLDER.changed.notified() => { retry_after = None; continue }
                _ = tokio::time::sleep(wait) => {}
            }
            let now = now();
            if retry_after.is_some_and(|at| at > now) || !HOLDER.due(now) {
                continue;
            }
            match HOLDER
                .refresh(&daemon.store, Config::load().hub_ca.as_deref())
                .await
            {
                Ok(Refreshed::Rotated { approval_changed }) => {
                    retry_after = None;
                    if approval_changed {
                        daemon.broadcast(ServerEvent::HubChanged);
                    }
                }
                Ok(Refreshed::Ended) => daemon.broadcast(ServerEvent::HubChanged),
                Ok(Refreshed::NothingHeld) => {}
                Err(e) => {
                    tracing::debug!(error = %e, "hub sign-in refresh failed, trying again");
                    retry_after = Some(now + CHECK_EVERY.as_secs() as i64);
                }
            }
        }
    });
}

pub(crate) struct SignInRequest {
    pub(crate) url: String,
    pub(crate) code: String,
    pub(crate) code_verifier: String,
    pub(crate) redirect_uri: String,
    pub(crate) link: bool,
}

pub(crate) async fn sign_in(daemon: &Daemon, request: SignInRequest) -> Result<HubView> {
    let config = Config::load();
    let url = request.url.trim_end_matches('/').to_string();
    if let Some(set) = config.hub_url.as_deref().filter(|set| !same_hub(set, &url)) {
        bail!("hub_url in config.json names another hub ({set}): sign in to that one, or change hub_url first");
    }
    let bearer = if request.link {
        team(&config)
            .filter(|t| same_hub(&t.url, &url))
            .map(|t| t.token)
            .ok_or_else(|| {
                anyhow!("nothing to link to: sign in to {url} or pair this device with it first")
            })?
    } else {
        String::new()
    };
    let ca = config.hub_ca.as_deref();
    let (held, replaced) = HOLDER
        .sign_in(
            &daemon.store,
            &url,
            ca,
            &bearer,
            &request.code,
            &request.code_verifier,
            &request.redirect_uri,
        )
        .await?;
    if let Some(old) = replaced.filter(|old| old.session != held.session) {
        revoke_at_hub(&old, ca).await;
    }
    daemon.broadcast(ServerEvent::HubChanged);
    hub_admin::view().await
}

pub(crate) async fn sign_out(daemon: &Daemon) -> Result<HubView> {
    let Some(gone) = HOLDER.sign_out(&daemon.store).await? else {
        bail!("this daemon is not signed in to a hub");
    };
    revoke_at_hub(&gone, Config::load().hub_ca.as_deref()).await;
    daemon.broadcast(ServerEvent::HubChanged);
    hub_admin::view().await
}

async fn revoke_at_hub(gone: &HeldHubSession, ca: Option<&str>) {
    let revoked = match hub_client(&gone.hub_url, "", ca) {
        Ok(hub) => hub.revoke_session(&gone.refresh_token).await,
        Err(e) => Err(e),
    };
    if let Err(e) = revoked {
        tracing::warn!(hub = %gone.hub_url, error = %e, "the hub did not hear the sign-out; its session ends on its own");
    }
}

pub(crate) async fn providers(url: Option<String>) -> Result<String> {
    let config = Config::load();
    let url = url
        .or_else(|| team(&config).map(|t| t.url))
        .or_else(|| config.hub_url.clone())
        .ok_or_else(|| anyhow!("name the hub's address: no hub_url is set"))?;
    let providers = hub_client(&url, "", config.hub_ca.as_deref())?
        .providers()
        .await?;
    Ok(serde_json::to_string(&providers)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use berth_hub::login::Loopback;
    use berth_hub::mock::{browse, MockIssuer};
    use berth_hub::{serve_with, AdminChange, AuthConfig, Lifetimes, Options};
    use std::net::SocketAddr;

    const ADMIN: &str = "admin-secret";

    struct Bench {
        _dir: tempfile::TempDir,
        _issuer: MockIssuer,
        url: String,
    }

    async fn bench() -> Bench {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("secret"), "s3cret").unwrap();
        let issuer = MockIssuer::start("berth-hub", "s3cret").await.unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let text = format!(
            "[auth]\npublic_url = \"http://127.0.0.1:{port}\"\n\n[[provider]]\nid = \"corp\"\nname = \"Corp\"\nissuer = \"{}\"\nclient_id = \"berth-hub\"\nclient_secret_file = \"secret\"\ndefault_role = \"member\"\n",
            issuer.url
        );
        let mut auth = AuthConfig::parse(&text, dir.path()).unwrap();
        auth.lifetimes = Lifetimes {
            jwks_refetch_after: Duration::ZERO,
            refresh_reuse_grace: Duration::ZERO,
            ..Lifetimes::default()
        };
        let hub = serve_with(
            &dir.path().join("hub.db"),
            SocketAddr::from(([127, 0, 0, 1], port)),
            Options {
                admin_token: Some(ADMIN.into()),
                auth: Some(auth),
                ..Options::default()
            },
        )
        .await
        .unwrap();
        Bench {
            _dir: dir,
            _issuer: issuer,
            url: format!("http://{}", hub.addr),
        }
    }

    async fn sign_in(b: &Bench, holder: &Holder, store: &Store) -> HeldHubSession {
        let loopback = Loopback::bind().await.unwrap();
        let start = loopback.start_url(&b.url, "corp", "test").unwrap();
        let caught = tokio::spawn(loopback.callback());
        browse(&start).await.unwrap();
        let caught = caught.await.unwrap().unwrap();
        let (held, replaced) = holder
            .sign_in(
                store,
                &format!("{}/", b.url),
                None,
                "",
                &caught.code,
                &caught.code_verifier,
                &caught.redirect_uri,
            )
            .await
            .unwrap();
        assert_eq!(replaced, None);
        held
    }

    #[tokio::test]
    async fn a_sign_in_is_kept_in_the_database_and_beats_the_device_token_of_the_same_hub() {
        let b = bench().await;
        let store = Store::open_in_memory().unwrap();
        let holder = Holder::default();
        let held = sign_in(&b, &holder, &store).await;
        assert_eq!(held.hub_url, b.url);
        assert!(!held.pending);

        let reopened = Holder::default();
        reopened.load(&store).unwrap();
        assert_eq!(reopened.held(), Some(held.clone()));

        let with_slash = format!("{}/", b.url);
        let team = credential(Some(&with_slash), Some("device"), Some(&held)).unwrap();
        assert_eq!(team.token, held.access_token);
        let hub = HubClient::new(&team.url, &team.token).unwrap();
        hub.create_channel("T-1").await.unwrap();
        assert!(hub.channels().await.unwrap().iter().any(|c| c.key == "T-1"));

        let elsewhere = credential(Some("http://other:1"), Some("device"), Some(&held)).unwrap();
        assert_eq!(
            (elsewhere.url.as_str(), elsewhere.token.as_str()),
            ("http://other:1", "device")
        );
        assert_eq!(credential(None, None, Some(&held)).unwrap().url, b.url);
        assert_eq!(credential(None, Some("device"), None), None);
    }

    #[tokio::test]
    async fn a_refresh_rotates_both_tokens_and_a_session_the_hub_ended_is_dropped() {
        let b = bench().await;
        let store = Store::open_in_memory().unwrap();
        let holder = Holder::default();
        let first = sign_in(&b, &holder, &store).await;
        assert!(!holder.due(first.refreshed_at));
        assert!(holder.due(first.access_expires));

        assert_eq!(
            holder.refresh(&store, None).await.unwrap(),
            Refreshed::Rotated {
                approval_changed: false
            }
        );
        let second = holder.held().unwrap();
        assert_ne!(second.access_token, first.access_token);
        assert_ne!(second.refresh_token, first.refresh_token);
        assert_eq!(load(&store).unwrap(), Some(second.clone()));
        let hub = HubClient::new(&b.url, &second.access_token).unwrap();
        assert!(hub.channels().await.is_ok());

        HubClient::new(&b.url, ADMIN)
            .unwrap()
            .admin_change(&AdminChange::RevokeSession {
                session: second.session.clone(),
            })
            .await
            .unwrap();
        assert_eq!(
            holder.refresh(&store, None).await.unwrap(),
            Refreshed::Ended
        );
        assert_eq!(holder.held(), None);
        assert_eq!(load(&store).unwrap(), None);
        assert_eq!(
            credential(Some(&b.url), Some("device"), holder.held().as_ref())
                .unwrap()
                .token,
            "device"
        );
    }

    #[tokio::test]
    async fn signing_out_forgets_the_session() {
        let b = bench().await;
        let store = Store::open_in_memory().unwrap();
        let holder = Holder::default();
        let held = sign_in(&b, &holder, &store).await;
        assert_eq!(holder.sign_out(&store).await.unwrap(), Some(held.clone()));
        revoke_at_hub(&held, None).await;
        assert_eq!(load(&store).unwrap(), None);
        assert!(HubClient::new(&b.url, &held.access_token)
            .unwrap()
            .channels()
            .await
            .is_err());
    }
}
