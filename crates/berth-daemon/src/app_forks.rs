use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use berth_core::apps::{
    self, AppFork, DefaultApp, Scope, Shipped, BASE_FILE, HTML_PUBLISH_MAX, INDEX_FILE,
    MANIFEST_FILE,
};
use berth_core::platform::NoWindow;
use berth_core::{host_text, paths, AgentId};
use berth_hub::client::HubClient;
use berth_hub::StoreChange;
use serde_json::{json, Value};
use tokio::process::Command;

use crate::embedded_hub;
use crate::hub_apps::{folder_of, invalid, waits};
use crate::hub_definitions::{as_member, hold_for_owner, Saved};
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

pub(crate) const DEFAULT_HUB: &str = "default";
pub(crate) const DEFAULT_SCOPE: &str = "default";
const NEW_DEFAULT_FILE: &str = "default.html";

pub(crate) fn rebase_root() -> PathBuf {
    paths::data_dir().join("app-rebase")
}

pub(crate) fn default_ref(name: &str) -> String {
    format!("{DEFAULT_HUB}|{DEFAULT_SCOPE}|{name}")
}

pub(crate) fn shipped(defaults: &[DefaultApp], name: &str) -> Option<Shipped> {
    match apps::default_app(defaults, name)?.shipped() {
        Ok(shipped) => Some(shipped),
        Err(why) => {
            tracing::error!(app = name, %why, "a default App fails its own check");
            None
        }
    }
}

pub(crate) fn behind(defaults: &[DefaultApp], fork: Option<&AppFork>) -> bool {
    fork.and_then(|fork| Some(shipped(defaults, &fork.of)?.version != fork.base))
        .unwrap_or(false)
}

pub(crate) fn default_reply(name: &str, default: Shipped, fell_back: Option<String>) -> Value {
    json!({
        "app_ref": default_ref(name),
        "hub": DEFAULT_HUB,
        "scope": DEFAULT_SCOPE,
        "name": name,
        "version": default.version,
        "manifest": default.manifest,
        "html": default.html,
        "fell_back": fell_back,
        "behind": false,
    })
}

fn no_default(name: &str) -> anyhow::Error {
    anyhow!(host_text!(
        "daemon.noDefaultApp",
        "no default App `{name}`",
        name = name.to_owned()
    ))
}

async fn save(
    store: &Store,
    hub: &HubClient,
    changes: &[StoreChange],
    agent: Option<AgentId>,
    mut reply: Value,
) -> Result<Saved> {
    let member = as_member(hub, &agent).await?;
    let committed = hub
        .store_commit_as(changes, None, member.as_deref())
        .await?;
    reply["commit"] = json!(committed.commit);
    let asked = waits(&reply);
    let proposed = hold_for_owner(
        store,
        embedded_hub::KEY,
        (agent, member),
        &committed,
        &mut reply,
        asked,
    );
    Ok(Saved {
        hub: embedded_hub::KEY.to_owned(),
        reply,
        proposed,
    })
}

fn files(folder: &str, yaml: String, html: String, base: String) -> [StoreChange; 3] {
    [(MANIFEST_FILE, yaml), (INDEX_FILE, html), (BASE_FILE, base)].map(|(file, content)| {
        StoreChange {
            path: format!("{folder}/{file}"),
            content: Some(content),
        }
    })
}

pub(crate) async fn fork_in(
    store: &Store,
    hubs: &RuleHubs,
    defaults: &[DefaultApp],
    name: &str,
    agent: Option<AgentId>,
) -> Result<Saved> {
    let default = shipped(defaults, name).ok_or_else(|| no_default(name))?;
    let hub = hubs.embedded()?;
    let folder = folder_of(hub, &Scope::Personal, name).await?;
    if hub
        .store_file(&format!("{folder}/{MANIFEST_FILE}"))
        .await
        .is_ok()
    {
        return Err(anyhow!(host_text!(
            "daemon.appForkExists",
            "you already have an App `{name}`: rebase it with `berth apps rebase {name}`, or delete it with `berth apps rm personal {name}`",
            name = name.to_owned()
        )));
    }
    let mut manifest = default.manifest;
    manifest.scope = Scope::Personal;
    manifest.fork = Some(AppFork {
        of: name.to_owned(),
        base: default.version,
    });
    let reply = json!({
        "hub": embedded_hub::KEY,
        "scope": "personal",
        "name": name,
        "folder": folder,
        "version": apps::app_version(&manifest, &default.html),
    });
    let changes = files(
        &folder,
        apps::to_yaml(&manifest),
        default.html.clone(),
        default.html,
    );
    save(store, hub, &changes, agent, reply).await
}

pub(crate) async fn rebase_in(
    store: &Store,
    hubs: &RuleHubs,
    defaults: &[DefaultApp],
    scratch: &Path,
    name: &str,
    agent: Option<AgentId>,
) -> Result<Saved> {
    let not_a_fork = || {
        anyhow!(host_text!(
            "daemon.appNotAFork",
            "you have no fork of a default App named `{name}`: fork one with `berth apps fork {name}`",
            name = name.to_owned()
        ))
    };
    let hub = hubs.embedded()?;
    let folder = folder_of(hub, &Scope::Personal, name).await?;
    let path = |file: &str| format!("{folder}/{file}");
    let text = hub
        .store_file(&path(MANIFEST_FILE))
        .await
        .map_err(|_| not_a_fork())?
        .content;
    let mut manifest = apps::parse_unchecked(&text).map_err(|e| invalid(&e.to_string()))?;
    let fork = manifest.fork.clone().ok_or_else(not_a_fork)?;
    let default = shipped(defaults, &fork.of).ok_or_else(|| no_default(&fork.of))?;
    let mut reply = json!({
        "hub": embedded_hub::KEY,
        "scope": "personal",
        "name": name,
        "folder": folder,
        "version": default.version,
    });
    if fork.base == default.version {
        reply["up_to_date"] = json!(true);
        return Ok(Saved {
            hub: embedded_hub::KEY.to_owned(),
            reply,
            proposed: false,
        });
    }
    let mine = hub
        .store_file(&path(INDEX_FILE))
        .await?
        .content
        .replace("\r\n", "\n");
    let base = match hub.store_file(&path(BASE_FILE)).await {
        Ok(file) => file.content.replace("\r\n", "\n"),
        Err(_) => String::new(),
    };
    manifest.bridge = default.manifest.bridge;
    manifest.fork = Some(AppFork {
        of: fork.of,
        base: default.version.clone(),
    });
    let yaml = apps::to_yaml(&manifest);
    let dir = scratch.join(name);
    let Some(html) = merge(&dir, &mine, &base, &default.html).await? else {
        tokio::fs::write(dir.join(MANIFEST_FILE), &yaml)
            .await
            .with_context(|| format!("write {}", dir.display()))?;
        reply["conflicts"] = json!(dir.display().to_string());
        return Ok(Saved {
            hub: embedded_hub::KEY.to_owned(),
            reply,
            proposed: false,
        });
    };
    let _ = tokio::fs::remove_dir_all(&dir).await;
    apps::parse_app(&yaml, Some(name)).map_err(|errors| {
        let reasons: Vec<String> = errors.iter().map(ToString::to_string).collect();
        invalid(&reasons.join("; "))
    })?;
    if let Some(why) = apps::html_problem(&html, HTML_PUBLISH_MAX) {
        return Err(invalid(&why));
    }
    let changes = files(&folder, yaml, html, default.html);
    save(store, hub, &changes, agent, reply).await
}

async fn merge(dir: &Path, mine: &str, base: &str, new_default: &str) -> Result<Option<String>> {
    let _ = tokio::fs::remove_dir_all(dir).await;
    tokio::fs::create_dir_all(dir)
        .await
        .with_context(|| format!("create {}", dir.display()))?;
    for (file, text) in [
        (INDEX_FILE, mine),
        (BASE_FILE, base),
        (NEW_DEFAULT_FILE, new_default),
    ] {
        tokio::fs::write(dir.join(file), text)
            .await
            .with_context(|| format!("write {}", dir.join(file).display()))?;
    }
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["merge-file", "-p", "--diff3", "-L", "yours", "-L", "base"])
        .args(["-L", "default", INDEX_FILE, BASE_FILE, NEW_DEFAULT_FILE])
        .kill_on_drop(true);
    cmd.no_window();
    let out = cmd.output().await.context("run git merge-file")?;
    let merged = String::from_utf8_lossy(&out.stdout).into_owned();
    match out.status.code() {
        Some(0) => Ok(Some(merged)),
        Some(1..=127) => {
            tokio::fs::write(dir.join(INDEX_FILE), merged)
                .await
                .with_context(|| format!("write {}", dir.display()))?;
            Ok(None)
        }
        _ => bail!(
            "git merge-file failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
}
