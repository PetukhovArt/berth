use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::Result;
use berth_core::machines::Isolation;
use berth_core::{AgentId, AgentKind};
use berth_hub::client::HubClient;
use berth_hub::{MachineChange, MachineRegistration, MachineView};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use serde_json::json;
use tokio::sync::Notify;

use crate::config::Config;
use crate::registry::Daemon;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

const ID_PREFIX: &str = "mc-";
const ID_CHARS: usize = 12;
const UNNAMED: &str = "berth";
const REGISTER_WITHIN_THE_HUBS_LIVE_WINDOW: Duration = Duration::from_secs(30);

static REGISTER_NOW: LazyLock<Notify> = LazyLock::new(Notify::new);

pub(crate) fn register_soon() {
    REGISTER_NOW.notify_one();
}

pub(crate) fn machine_id(store: &Store) -> Result<String> {
    if let Some(mode) = crate::sandbox_run::mode() {
        return Ok(mode.machine.clone());
    }
    let conn = store.conn();
    let kept: Option<String> = conn
        .query_row(
            "SELECT machine FROM machine_identity WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = kept {
        return Ok(id);
    }
    let ulid = AgentId::generate();
    let tail = &ulid.as_str()[ulid.as_str().len() - ID_CHARS..];
    let id = format!("{ID_PREFIX}{}", tail.to_ascii_lowercase());
    conn.execute(
        "INSERT INTO machine_identity (id, machine) VALUES (1, ?1)",
        params![id],
    )?;
    Ok(id)
}

fn host_name() -> Option<String> {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|var| std::env::var(var).ok())
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

pub(crate) fn machine_name(config: &Config) -> String {
    config
        .machine_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .or_else(host_name)
        .unwrap_or_else(|| UNNAMED.to_owned())
}

async fn labels(daemon: &Daemon, config: &Config) -> Vec<String> {
    let mut labels = vec![
        format!("os:{}", std::env::consts::OS),
        format!("arch:{}", std::env::consts::ARCH),
        Isolation::Host.label(),
        berth_hub::MachineWork::ROLE_PROFILE_LABEL.to_owned(),
    ];
    if crate::container::offer(config).is_ok() {
        labels.push(Isolation::Container.label());
    }
    for kind in AgentKind::NATIVE {
        if daemon.cli_available(kind).await {
            labels.push(format!("harness:{}", kind.as_str()));
        }
    }
    for label in &config.machine_labels {
        let label = label.trim();
        if !label.is_empty() && !labels.iter().any(|l| l == label) {
            labels.push(label.to_owned());
        }
    }
    labels
}

fn running_agents(store: &Store) -> Result<i64> {
    Ok(store.conn().query_row(
        "SELECT COUNT(*) FROM agents WHERE archived = 0 AND ended_at IS NULL",
        [],
        |r| r.get(0),
    )?)
}

fn hub_project_ids(store: &Store, hub_key: &str) -> Result<Vec<String>> {
    let conn = store.conn();
    let mut st = conn.prepare(
        "SELECT DISTINCT hub_project FROM hub_projects WHERE hub_key = ?1 ORDER BY hub_project",
    )?;
    let rows = st
        .query_map(params![hub_key], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(rows)
}

fn container_fact(config: &Config) -> serde_json::Value {
    match crate::container::offer(config) {
        Ok(offer) => json!({ "offered": true, "runtime": offer.runtime, "image": offer.image }),
        Err(why) => json!({ "offered": false, "why": why }),
    }
}

pub(crate) async fn registration(
    daemon: &Daemon,
    config: &Config,
    hub_key: &str,
) -> Result<MachineRegistration> {
    let labels = labels(daemon, config).await;
    let store = &daemon.store;
    Ok(MachineRegistration {
        id: machine_id(store)?,
        name: machine_name(config),
        labels,
        facts: json!({
            "capacity": { "max": config.machine_max_agents, "running": running_agents(store)? },
            "load": crate::metrics::host_load(),
            "semaphores": config.machine_semaphores,
            "reaches": crate::reach::reported(),
            "projects": hub_project_ids(store, hub_key)?,
            "berth": env!("CARGO_PKG_VERSION"),
            "container": container_fact(config),
        }),
        accepts: config.machine_accept.clone(),
    })
}

async fn register_on(
    daemon: &Daemon,
    config: &Config,
    hub_key: &str,
    hub: &HubClient,
) -> Result<MachineView> {
    let registration = registration(daemon, config, hub_key).await?;
    let view = hub.register_machine(&registration).await?;
    if hub_key != crate::embedded_hub::KEY && registration.id == view.id {
        crate::model_access::ownership::registered(&daemon.store, hub_key, &view.id, &view.owner);
    }
    crate::reach::probe_later(view.probe.clone());
    Ok(view)
}

#[derive(Serialize)]
struct HubMachines {
    hub: String,
    machines: Vec<MachineView>,
    error: Option<String>,
}

#[derive(Serialize)]
struct Machines {
    this: MachineRegistration,
    hubs: Vec<HubMachines>,
}

pub(crate) async fn list(daemon: &Daemon) -> Result<String> {
    list_in(daemon, &Config::load(), &RuleHubs::now()).await
}

async fn list_in(daemon: &Daemon, config: &Config, hubs: &RuleHubs) -> Result<String> {
    let this_hub = hubs.team_key().unwrap_or(crate::embedded_hub::KEY);
    let this = registration(daemon, config, this_hub).await?;
    let mut listed = Vec::new();
    for (hub_key, hub) in hubs.reachable() {
        let (machines, error) = match hub.machines().await {
            Ok(machines) => (machines, None),
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
        };
        listed.push(HubMachines {
            hub: hub_key.to_owned(),
            machines,
            error,
        });
    }
    if let Some(Err(e)) = hubs.team() {
        listed.push(HubMachines {
            hub: hubs.team_key().unwrap_or_default().to_owned(),
            machines: Vec::new(),
            error: Some(format!("{e:#}")),
        });
    }
    Ok(serde_json::to_string(&Machines { this, hubs: listed })?)
}

pub(crate) async fn change(change_json: &str) -> Result<String> {
    let change: MachineChange = serde_json::from_str(change_json)?;
    let hubs = RuleHubs::now();
    let (_, hub) = match hubs.team() {
        Some(team) => team?,
        None => (crate::embedded_hub::KEY, hubs.embedded()?),
    };
    let machines = hub.machine_change(&change).await?;
    Ok(serde_json::to_string(&machines)?)
}

impl Daemon {
    pub(crate) async fn run_machine_registration(self: Arc<Self>) {
        loop {
            let config = Config::load();
            let hubs = RuleHubs::now();
            for (hub_key, hub) in hubs.reachable() {
                if let Err(e) = register_on(&self, &config, hub_key, hub).await {
                    tracing::debug!(hub = hub_key, error = %e, "registering this Machine failed");
                }
            }
            tokio::select! {
                _ = self.shutdown.cancelled() => break,
                _ = tokio::time::sleep(REGISTER_WITHIN_THE_HUBS_LIVE_WINDOW) => {}
                _ = REGISTER_NOW.notified() => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub_rules::tests::test_hub;
    use crate::registry::tests::test_daemon;
    use serde_json::Value;

    #[tokio::test]
    async fn this_daemon_is_the_one_machine_of_its_embedded_hub() {
        let dir = tempfile::tempdir().unwrap();
        let (_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let daemon = test_daemon();
        crate::model_access::ownership::embedded(&daemon.store, &embedded.me().await.unwrap().id);
        let config = Config {
            machine_name: Some("build-box".into()),
            machine_labels: vec!["gpu".into()],
            ..Config::default()
        };

        let first = register_on(&daemon, &config, crate::embedded_hub::KEY, &embedded)
            .await
            .unwrap();
        let again = register_on(&daemon, &config, crate::embedded_hub::KEY, &embedded)
            .await
            .unwrap();
        assert_eq!(first.id, again.id, "the id is made once and kept");
        let machine: String = daemon
            .store
            .conn()
            .query_row(
                "SELECT machine FROM usage_identities WHERE personal AND member=?1",
                [&first.owner],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(machine, first.id);
        assert!(first.id.starts_with(ID_PREFIX), "{}", first.id);

        let hubs = RuleHubs {
            embedded: Ok(embedded.clone()),
            team: None,
        };
        let listed: Value =
            serde_json::from_str(&list_in(&daemon, &config, &hubs).await.unwrap()).unwrap();
        assert_eq!(listed["this"]["id"], first.id.as_str(), "{listed}");
        let machines = listed["hubs"][0]["machines"].as_array().unwrap();
        assert_eq!(machines.len(), 1, "{listed}");
        let only = &machines[0];
        assert_eq!(only["id"], first.id.as_str());
        assert_eq!(only["name"], "build-box");
        assert_eq!(only["live"], true);
        let labels = only["detail"]["labels"].as_array().unwrap();
        for label in [
            format!("os:{}", std::env::consts::OS),
            "isolation:host".to_owned(),
            "role:profile".to_owned(),
            "gpu".to_owned(),
        ] {
            assert!(labels.iter().any(|l| l == &label), "{label} in {listed}");
        }
        assert_eq!(only["detail"]["facts"]["capacity"]["max"], 4);
        assert_eq!(only["detail"]["accepts"], json!(["own"]));
    }
}
