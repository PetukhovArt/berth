use crate::registry::Daemon;
use crate::store::Store;
use anyhow::{anyhow, Result};
use berth_core::{host_text, paths};
use berth_hub::client::HubClient;
use berth_hub::{AdminChange, Hub, Permission};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(crate) const KEY: &str = "embedded";
const OWNER: &str = "owner";
const OWNER_ROLE: &str = "admin";
const RECHECK: Duration = Duration::from_secs(5);

struct Running {
    client: HubClient,
    hub: Hub,
}

impl Running {
    fn up(&self) -> bool {
        !self.hub.task.is_finished()
    }
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

pub(crate) use crate::hub_session::team;

pub(crate) fn observe_factory_mr(store: &Store, watch: berth_hub::FactoryWatch<'_>) -> Result<()> {
    let Some(token) = store.embedded_hub_owner()? else {
        return Ok(());
    };
    if let Some(running) = RUNNING.lock().unwrap().as_ref().filter(|r| r.up()) {
        running.hub.observe_factory_mr(&token, watch)?;
    }
    Ok(())
}

pub(crate) fn client() -> Result<HubClient> {
    RUNNING
        .lock()
        .unwrap()
        .as_ref()
        .filter(|running| running.up())
        .map(|running| running.client.clone())
        .ok_or_else(|| {
            anyhow!(host_text!(
                "daemon.localHubDown",
                "the hub on this machine is not running"
            ))
        })
}

pub(crate) async fn owner(store: &Store, hub: &Hub) -> Result<HubClient> {
    let url = format!("http://{}", hub.addr);
    if let Some(token) = store.embedded_hub_owner()? {
        let client = HubClient::new(&url, &token)?;
        if let Ok(me) = client.me().await {
            if me.holds(Permission::AdminManage) {
                crate::model_access::ownership::embedded(store, &me.id);
                return Ok(client);
            }
        }
    }
    let (member, token) = HubClient::pair(&url, OWNER).await?;
    HubClient::new(&url, &hub.admin_token)?
        .admin_change(&AdminChange::SetRole {
            member: member.clone(),
            role: OWNER_ROLE.into(),
        })
        .await?;
    store.set_embedded_hub_owner(&token)?;
    crate::model_access::ownership::embedded(store, &member);
    HubClient::new(&url, &token)
}

async fn launch(store: &Store) -> Result<Running> {
    let db = paths::embedded_hub_db();
    if let Some(dir) = db.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let hub = berth_hub::serve_with(
        &db,
        SocketAddr::from(([127, 0, 0, 1], 0)),
        berth_hub::Options {
            personal_hub: true,
            secret_key: berth_hub::SecretKey::BesideDatabase,
            channel_write_check: Some(crate::channels::check_writes),
            ..berth_hub::Options::default()
        },
    )
    .await?;
    match owner(store, &hub).await {
        Ok(client) => Ok(Running { client, hub }),
        Err(e) => {
            hub.task.abort();
            Err(e)
        }
    }
}

async fn keep(daemon: &Daemon) -> Result<()> {
    let store = &daemon.store;
    let up = RUNNING.lock().unwrap().as_ref().is_some_and(Running::up);
    if up {
        return Ok(());
    }
    let running = launch(store).await?;
    let client = running.client.clone();
    *RUNNING.lock().unwrap() = Some(running);
    crate::trigger_rules::migrate(store, &client).await;
    crate::workspace_hub::launched(daemon, &client).await;
    crate::machines::register_soon();
    Ok(())
}

pub async fn start(daemon: Arc<Daemon>) {
    let mut failed = report(keep(&daemon).await, false);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = daemon.shutdown.cancelled() => break,
                _ = tokio::time::sleep(RECHECK) => {}
            }
            failed = report(keep(&daemon).await, failed);
        }
        if let Some(running) = RUNNING.lock().unwrap().take() {
            running.hub.task.abort();
        }
    });
}

fn report(outcome: Result<()>, failed_before: bool) -> bool {
    match outcome {
        Ok(()) => false,
        Err(e) if failed_before => {
            tracing::debug!(error = %e, "the hub on this machine is still not running");
            true
        }
        Err(e) => {
            tracing::warn!(error = %e, "the hub on this machine did not start");
            true
        }
    }
}
