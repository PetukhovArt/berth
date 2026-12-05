use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::{Context, Result};
use berth_core::definitions::Scope;
use berth_core::Project;
use berth_hub::client::HubClient;
use berth_hub::OrgView;
use serde::{Deserialize, Serialize};

use super::plan::SetupSource;
use super::{fingerprint, SharedSetup, SETUP_FILE};
use crate::embedded_hub;
use crate::hub_store_clone::Clones;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

const DEFAULT_BUNDLE: &str = "default";
const HUBS_FILE: &str = "bundle-hubs.json";

pub(crate) struct Bundle {
    label: String,
    setup: SharedSetup,
}

impl Bundle {
    pub(super) fn source(&self) -> SetupSource<'_> {
        self.setup.source(&self.label)
    }

    pub(super) fn label(&self) -> &str {
        &self.label
    }

    pub(super) fn read_again(&self) -> Result<Bundle> {
        Ok(Bundle {
            label: self.label.clone(),
            setup: SharedSetup::read(self.setup.root.clone())?,
        })
    }
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct BundleHubs {
    #[serde(default)]
    hubs: Vec<BundleHub>,
    #[serde(default)]
    laid: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct BundleHub {
    key: String,
    #[serde(default)]
    workspace_of_project: BTreeMap<String, String>,
}

impl BundleHub {
    fn default_bundle_paths(&self) -> Vec<String> {
        let workspaces: BTreeSet<&String> = self.workspace_of_project.values().collect();
        std::iter::once(org_default())
            .chain(workspaces.into_iter().map(|w| workspace_default(w)))
            .collect()
    }
}

impl BundleHubs {
    fn path(clones: &Clones) -> PathBuf {
        clones.root().join(HUBS_FILE)
    }

    fn read(clones: &Clones) -> Self {
        let path = Self::path(clones);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|e| {
            tracing::warn!(path = %path.display(), error = %e, "ignoring an unreadable list of the hubs that give Setup Bundles");
            Self::default()
        })
    }

    fn write(&self, clones: &Clones) -> Result<()> {
        let path = Self::path(clones);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        std::fs::write(&path, serde_json::to_string_pretty(self)?)
            .with_context(|| format!("write {}", path.display()))
    }

    fn laid_state(&self, clones: &Clones) -> Option<String> {
        let mut files = String::new();
        for hub in &self.hubs {
            let prefixes: Vec<String> = hub
                .default_bundle_paths()
                .into_iter()
                .map(|path| format!("{path}/"))
                .collect();
            let dir = clones.dir(&hub.key);
            for path in clones.tree(&hub.key) {
                if !prefixes.iter().any(|p| path.starts_with(p.as_str())) {
                    continue;
                }
                let bytes = std::fs::read(dir.join(&path)).unwrap_or_default();
                files.push_str(&format!("{}\n{path}\n{}\n", hub.key, fingerprint(&bytes)));
            }
        }
        if files.is_empty() {
            return None;
        }
        files.push_str(&serde_json::to_string(&self.hubs).unwrap_or_default());
        Some(fingerprint(files.as_bytes()))
    }
}

fn org_default() -> String {
    format!("org/setup/{DEFAULT_BUNDLE}")
}

fn workspace_default(workspace: &str) -> String {
    format!("workspaces/{workspace}/setup/{DEFAULT_BUNDLE}")
}

fn hub_name(hub: &str) -> &str {
    if hub == embedded_hub::KEY {
        "this machine"
    } else {
        hub
    }
}

fn read_bundle(clones: &Clones, hub: &str, path: &str) -> Option<Bundle> {
    let root = clones.dir(hub).join(path);
    if !root.join(SETUP_FILE).is_file() {
        return None;
    }
    match SharedSetup::read(root) {
        Ok(setup) => Some(Bundle {
            label: format!("`{path}` on {}", hub_name(hub)),
            setup,
        }),
        Err(e) => {
            tracing::warn!(hub = %hub, bundle = %path, error = %format!("{e:#}"), "skipping a Setup Bundle berth cannot read");
            None
        }
    }
}

pub(super) fn of_project(clones: &Clones, project: &Project) -> Vec<Bundle> {
    let mut bundles = Vec::new();
    for hub in BundleHubs::read(clones).hubs {
        bundles.extend(read_bundle(clones, &hub.key, &org_default()));
        if let Some(workspace) = hub.workspace_of_project.get(project.id.as_str()) {
            bundles.extend(read_bundle(clones, &hub.key, &workspace_default(workspace)));
        }
    }
    bundles
}

pub(super) fn find_named(
    clones: &Clones,
    project_id: &str,
    definition_hub: &str,
    scope: &Scope,
    name: &str,
) -> Result<Option<Bundle>> {
    for (hub, path) in named_places(clones, project_id, definition_hub, scope, name) {
        let root = clones.dir(&hub).join(&path);
        if !root.join(SETUP_FILE).is_file() {
            continue;
        }
        let label = format!("`{path}` on {}", hub_name(&hub));
        let setup = SharedSetup::read(root).with_context(|| label.clone())?;
        return Ok(Some(Bundle { label, setup }));
    }
    Ok(None)
}

fn named_places(
    clones: &Clones,
    project_id: &str,
    definition_hub: &str,
    scope: &Scope,
    name: &str,
) -> Vec<(String, String)> {
    let mut hubs = BundleHubs::read(clones).hubs;
    if !hubs
        .iter()
        .any(|hub| crate::hub_session::same_hub(&hub.key, definition_hub))
    {
        hubs.insert(
            0,
            BundleHub {
                key: definition_hub.to_owned(),
                workspace_of_project: BTreeMap::new(),
            },
        );
    }
    let mut places = Vec::new();
    for hub in hubs {
        let own = crate::hub_session::same_hub(&hub.key, definition_hub);
        if !own && *scope != Scope::Personal {
            continue;
        }
        let workspace = match scope {
            Scope::Workspace(id) if own => Some(id.clone()),
            _ => hub.workspace_of_project.get(project_id).cloned(),
        };
        if let Some(workspace) = workspace {
            places.push((
                hub.key.clone(),
                format!("workspaces/{workspace}/setup/{name}"),
            ));
        }
        places.push((hub.key.clone(), format!("org/setup/{name}")));
    }
    places
}

pub(super) fn every(clones: &Clones) -> Vec<Bundle> {
    let mut bundles = Vec::new();
    for hub in BundleHubs::read(clones).hubs {
        for path in hub.default_bundle_paths() {
            bundles.extend(read_bundle(clones, &hub.key, &path));
        }
    }
    bundles
}

pub(crate) async fn lay_default_bundles(store: &Store, into_every_checkout: bool) {
    let clones = Clones::here();
    let before = BundleHubs::read(&clones);
    let mut now = BundleHubs {
        hubs: current_hubs(store, &before).await,
        laid: None,
    };
    now.laid = now.laid_state(&clones);
    if now != before {
        if let Err(e) = now.write(&clones) {
            tracing::warn!(error = %format!("{e:#}"), "saving the hubs that give Setup Bundles failed");
        }
    }
    if into_every_checkout || now.laid != before.laid {
        let _laying = super::named::hold_checkouts().await;
        lay_into_every_checkout(store, before.laid.is_some());
    }
}

async fn current_hubs(store: &Store, before: &BundleHubs) -> Vec<BundleHub> {
    let hubs = RuleHubs::now();
    let mut found = vec![BundleHub {
        key: embedded_hub::KEY.to_owned(),
        workspace_of_project: BTreeMap::new(),
    }];
    let Some(key) = hubs.team_key() else {
        return found;
    };
    let read = match hubs.team() {
        Some(Ok((_, client))) => workspace_of_project(store, key, client).await,
        Some(Err(e)) => Err(e),
        None => Ok(BTreeMap::new()),
    };
    let workspace_of_project = read.unwrap_or_else(|e| {
        tracing::debug!(hub = %key, error = %format!("{e:#}"), "reading the Workspaces of the team hub failed: keeping the ones read before");
        before
            .hubs
            .iter()
            .find(|hub| hub.key == key)
            .map(|hub| hub.workspace_of_project.clone())
            .unwrap_or_default()
    });
    found.push(BundleHub {
        key: key.to_owned(),
        workspace_of_project,
    });
    found
}

async fn workspace_of_project(
    store: &Store,
    hub_key: &str,
    client: &HubClient,
) -> Result<BTreeMap<String, String>> {
    workspace_of_project_in(store, hub_key, &client.org().await?)
}

pub(crate) fn workspace_of_project_in(
    store: &Store,
    hub_key: &str,
    view: &OrgView,
) -> Result<BTreeMap<String, String>> {
    let workspace_of: BTreeMap<&str, &str> = view
        .projects
        .iter()
        .filter_map(|p| Some((p.id.as_str(), p.workspace.as_deref()?)))
        .collect();
    Ok(linked_projects(store, hub_key)?
        .into_iter()
        .filter_map(|(project, hub_project)| {
            let workspace = workspace_of.get(hub_project.as_str())?;
            Some((project, workspace.to_string()))
        })
        .collect())
}

fn linked_projects(store: &Store, hub_key: &str) -> Result<Vec<(String, String)>> {
    let conn = store.conn();
    let rows: Vec<(String, String)> = conn
        .prepare("SELECT project_id, hub_project FROM hub_projects WHERE hub_key = ?1")?
        .query_map([hub_key], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

fn lay_into_every_checkout(store: &Store, bundles_laid_before: bool) {
    let clones = Clones::here();
    let (projects, worktrees, _, _) = match store.load_tree() {
        Ok(tree) => tree,
        Err(e) => {
            tracing::warn!(error = %format!("{e:#}"), "reading the checkouts to lay Setup Bundles into failed");
            return;
        }
    };
    let every = super::named::every_with_named(&clones, store);
    for worktree in &worktrees {
        let Some(project) = projects.iter().find(|p| p.id == worktree.project_id) else {
            continue;
        };
        if worktree.path.is_dir() {
            let named = super::named::named_in_worktree(&clones, store, &worktree.id);
            super::sync_checkout_taking_back(
                project,
                &worktree.path,
                bundles_laid_before,
                named,
                &every,
            );
        }
    }
}
