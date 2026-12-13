use std::collections::BTreeSet;

use anyhow::{anyhow, bail, Context, Result};
use berth_core::apps::{
    self, AppChange, AppFork, AppManifest, DefaultApp, Scope, BASE_FILE, HTML_PUBLISH_MAX,
    HTML_READ_MAX, INDEX_FILE, MANIFEST_FILE,
};
use berth_core::ids::DEFAULT_WORKSPACE_ID;
use berth_core::{host_text, AgentId};
use berth_hub::client::HubClient;
use berth_hub::{OrgView, StoreChange};
use rusqlite::params;
use serde::Serialize;
use serde_json::{json, Value};

use crate::app_forks::{self, DEFAULT_HUB, DEFAULT_SCOPE};
use crate::embedded_hub;
use crate::hub_definitions::{as_member, fetched, hold_for_owner, Saved};
use crate::hub_store_clone::Clones;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    hub: String,
    scope: Scope,
    name: String,
    folder: String,
}

impl Found {
    fn app_ref(&self) -> String {
        format!("{}|{}|{}", self.hub, self.scope, self.name)
    }

    fn rank(&self) -> u8 {
        match self.scope {
            Scope::Personal => 0,
            Scope::Workspace(_) => 1,
            Scope::Org => 2,
        }
    }
}

#[derive(Debug, Serialize)]
struct Listed {
    hub: String,
    app_ref: String,
    scope: String,
    name: String,
    folder: String,
    title: Option<String>,
    version: Option<String>,
    permissions: Vec<String>,
    fork: Option<AppFork>,
    behind: bool,
    error: Option<String>,
}

struct Opened {
    manifest: AppManifest,
    html: String,
}

fn app_folder(path: &str) -> Option<(Scope, &str, &str)> {
    let folder = path.strip_suffix(MANIFEST_FILE)?.strip_suffix('/')?;
    let parts: Vec<&str> = folder.split('/').collect();
    let (scope, name) = match parts.as_slice() {
        ["org", "apps", name] => (Scope::Org, *name),
        ["workspaces", id, "apps", name] => (Scope::Workspace((*id).to_owned()), *name),
        ["members", _, "apps", name] => (Scope::Personal, *name),
        _ => return None,
    };
    Some((scope, name, folder))
}

fn found_in(clones: &Clones, team: Option<&str>, open: &BTreeSet<String>) -> Vec<Found> {
    let mut found = Vec::new();
    let mut hubs = vec![(embedded_hub::KEY, true)];
    if let Some(team) = team {
        hubs.push((team, false));
    }
    for (hub, personal) in hubs {
        for path in clones.tree(hub) {
            let Some((scope, name, folder)) = app_folder(&path) else {
                continue;
            };
            let wanted = match &scope {
                Scope::Personal => personal,
                Scope::Workspace(id) => !personal && open.contains(id),
                Scope::Org => !personal,
            };
            if wanted {
                found.push(Found {
                    hub: hub.to_owned(),
                    scope,
                    name: name.to_owned(),
                    folder: folder.to_owned(),
                });
            }
        }
    }
    found.sort_by(|a, b| {
        (a.name.as_str(), a.rank(), a.folder.as_str()).cmp(&(
            b.name.as_str(),
            b.rank(),
            b.folder.as_str(),
        ))
    });
    found
}

fn opened(clones: &Clones, found: &Found) -> Result<Opened> {
    let text = clones.read(&found.hub, &format!("{}/{MANIFEST_FILE}", found.folder))?;
    let manifest = apps::parse_app(&text, Some(&found.name)).map_err(|errors| {
        let reasons: Vec<String> = errors.iter().map(ToString::to_string).collect();
        anyhow!("{}", reasons.join("; "))
    })?;
    if manifest.scope != found.scope {
        bail!(
            "scope `{}` does not match its folder, which takes `{}`",
            manifest.scope,
            found.scope
        );
    }
    let html = clones
        .read(&found.hub, &format!("{}/{INDEX_FILE}", found.folder))
        .with_context(|| format!("`{INDEX_FILE}` is missing"))?;
    if let Some(why) = apps::html_problem(&html, HTML_READ_MAX) {
        bail!("{why}");
    }
    Ok(Opened { manifest, html })
}

fn listed(clones: &Clones, found: &Found, defaults: &[DefaultApp]) -> Listed {
    let mut entry = Listed {
        hub: found.hub.clone(),
        app_ref: found.app_ref(),
        scope: found.scope.to_string(),
        name: found.name.clone(),
        folder: found.folder.clone(),
        title: None,
        version: None,
        permissions: Vec::new(),
        fork: None,
        behind: false,
        error: None,
    };
    match opened(clones, found) {
        Ok(app) => {
            entry.behind = app_forks::behind(defaults, app.manifest.fork.as_ref());
            entry.version = Some(apps::app_version(&app.manifest, &app.html));
            entry.title = Some(app.manifest.title);
            entry.permissions = app.manifest.permissions;
            entry.fork = app.manifest.fork;
        }
        Err(e) => entry.error = Some(format!("{e:#}")),
    }
    entry
}

fn list_in(
    clones: &Clones,
    team: Option<&str>,
    open: &BTreeSet<String>,
    defaults: &[DefaultApp],
) -> Vec<Listed> {
    let mut all: Vec<Listed> = found_in(clones, team, open)
        .iter()
        .map(|found| listed(clones, found, defaults))
        .collect();
    for app in defaults {
        let shipped = app.shipped();
        all.push(Listed {
            hub: DEFAULT_HUB.to_owned(),
            app_ref: app_forks::default_ref(app.name),
            scope: DEFAULT_SCOPE.to_owned(),
            name: app.name.to_owned(),
            folder: String::new(),
            title: shipped.as_ref().ok().map(|s| s.manifest.title.clone()),
            version: shipped.as_ref().ok().map(|s| s.version.clone()),
            permissions: shipped
                .as_ref()
                .map(|s| s.manifest.permissions.clone())
                .unwrap_or_default(),
            fork: None,
            behind: false,
            error: shipped.err(),
        });
    }
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

fn read_in(
    clones: &Clones,
    team: Option<&str>,
    open: &BTreeSet<String>,
    defaults: &[DefaultApp],
    name: &str,
) -> Result<Value> {
    let mut skipped: Option<(Found, String)> = None;
    for found in found_in(clones, team, open)
        .into_iter()
        .filter(|found| found.name == name)
    {
        let app = match opened(clones, &found) {
            Ok(app) => app,
            Err(e) => {
                skipped.get_or_insert((found, format!("{e:#}")));
                continue;
            }
        };
        let fell_back = fell_back(name, &skipped, &found.scope.to_string());
        let behind = app_forks::behind(defaults, app.manifest.fork.as_ref());
        return Ok(json!({
            "app_ref": found.app_ref(),
            "hub": found.hub,
            "scope": found.scope.to_string(),
            "name": found.name,
            "version": apps::app_version(&app.manifest, &app.html),
            "manifest": app.manifest,
            "html": app.html,
            "fell_back": fell_back,
            "behind": behind,
        }));
    }
    if let Some(default) = app_forks::shipped(defaults, name) {
        let fell_back = fell_back(name, &skipped, DEFAULT_SCOPE);
        return Ok(app_forks::default_reply(name, default, fell_back));
    }
    match skipped {
        Some((broken, why)) => Err(anyhow!(host_text!(
            "daemon.appUnreadable",
            "App `{name}` ({scope}) cannot be opened: {why}",
            name = name.to_owned(),
            scope = broken.scope.to_string(),
            why = why
        ))),
        None => Err(anyhow!(host_text!(
            "daemon.noApp",
            "no App `{name}`: publish one with `berth apps publish <dir>`, or fetch with `berth store sync`",
            name = name.to_owned()
        ))),
    }
}

fn fell_back(name: &str, skipped: &Option<(Found, String)>, scope: &str) -> Option<String> {
    skipped.as_ref().map(|(broken, why)| {
        host_text!(
            "daemon.appFellBack",
            "App `{name}` ({broken}) cannot be opened: {why}; showing the {scope} one",
            name = name.to_owned(),
            broken = broken.scope.to_string(),
            why = why.clone(),
            scope = scope.to_owned()
        )
    })
}

pub(crate) fn manifest_for(clones: &Clones, app_ref: &str) -> Result<AppManifest> {
    let unknown = || {
        anyhow!(host_text!(
            "daemon.appRefUnknown",
            "no App `{app_ref}` on this machine: open the App again",
            app_ref = app_ref.to_owned()
        ))
    };
    let mut parts = app_ref.rsplitn(3, '|');
    let (Some(name), Some(scope), Some(hub)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(unknown());
    };
    if hub == DEFAULT_HUB {
        return app_forks::shipped(&apps::DEFAULT_APPS, name)
            .filter(|_| scope == DEFAULT_SCOPE)
            .map(|default| default.manifest)
            .ok_or_else(unknown);
    }
    let found = clones
        .tree(hub)
        .into_iter()
        .find_map(|path| {
            let (found_scope, found_name, folder) = app_folder(&path)?;
            let personal_here = found_scope != Scope::Personal || hub == embedded_hub::KEY;
            let same = personal_here && found_name == name && found_scope.to_string() == scope;
            same.then(|| Found {
                hub: hub.to_owned(),
                scope: found_scope,
                name: name.to_owned(),
                folder: folder.to_owned(),
            })
        })
        .ok_or_else(unknown)?;
    Ok(opened(clones, &found)?.manifest)
}

fn projects_in(store: &Store, workspace: Option<String>) -> Result<BTreeSet<String>> {
    let workspace = match workspace {
        Some(id) => id,
        None => store.active_workspace_id()?.0,
    };
    let conn = store.conn();
    let mut st = conn.prepare("SELECT id FROM projects WHERE COALESCE(workspace_id, ?2) = ?1")?;
    let rows = st
        .query_map(params![workspace, DEFAULT_WORKSPACE_ID], |r| {
            r.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<BTreeSet<String>>>()?;
    Ok(rows)
}

fn open_in(
    store: &Store,
    team_key: &str,
    view: &OrgView,
    workspace: Option<String>,
) -> Result<BTreeSet<String>> {
    let projects = projects_in(store, workspace)?;
    Ok(
        crate::shared_setup::workspace_of_project_in(store, team_key, view)?
            .into_iter()
            .filter(|(project, _)| projects.contains(project))
            .map(|(_, workspace)| workspace)
            .collect(),
    )
}

async fn open_workspaces(
    store: &Store,
    hubs: &RuleHubs,
    workspace: Option<String>,
) -> BTreeSet<String> {
    let Some(Ok((team_key, team))) = hubs.team() else {
        return BTreeSet::new();
    };
    let view = match team.org().await {
        Ok(view) => view,
        Err(e) => {
            tracing::debug!(error = %format!("{e:#}"), "reading the team Organization for its Apps failed");
            return BTreeSet::new();
        }
    };
    open_in(store, team_key, &view, workspace).unwrap_or_else(|e| {
        tracing::warn!(error = %format!("{e:#}"), "finding the open team Workspaces failed");
        BTreeSet::new()
    })
}

async fn team_with_apps(hubs: &RuleHubs) -> Option<String> {
    let (key, team) = hubs.team()?.ok()?;
    match team.require_apps().await {
        Ok(()) => Some(key.to_owned()),
        Err(e) => {
            tracing::debug!(error = %format!("{e:#}"), "the team hub's Apps are not served");
            None
        }
    }
}

pub(crate) async fn list(store: &Store, workspace: Option<String>) -> Result<String> {
    let hubs = RuleHubs::now();
    let open = open_workspaces(store, &hubs, workspace).await;
    let team = team_with_apps(&hubs).await;
    Ok(serde_json::to_string(&list_in(
        &Clones::here(),
        team.as_deref(),
        &open,
        &apps::DEFAULT_APPS,
    ))?)
}

pub(crate) async fn read(store: &Store, name: &str, workspace: Option<String>) -> Result<String> {
    let hubs = RuleHubs::now();
    let open = open_workspaces(store, &hubs, workspace).await;
    let team = team_with_apps(&hubs).await;
    Ok(read_in(
        &Clones::here(),
        team.as_deref(),
        &open,
        &apps::DEFAULT_APPS,
        name,
    )?
    .to_string())
}

fn hub_for<'a>(hubs: &'a RuleHubs, scope: &Scope) -> Result<(&'a str, &'a HubClient)> {
    match scope {
        Scope::Personal => Ok((embedded_hub::KEY, hubs.embedded()?)),
        _ => hubs.team().ok_or_else(|| {
            anyhow!(host_text!(
                "daemon.appNeedsTeamHub",
                "a {scope} App lives on the team hub: sign in to one with `berth hub` first",
                scope = scope
            ))
        })?,
    }
}

pub(crate) async fn folder_of(hub: &HubClient, scope: &Scope, name: &str) -> Result<String> {
    Ok(match scope {
        Scope::Personal => format!("members/{}/apps/{name}", hub.me().await?.id),
        Scope::Workspace(id) => format!("workspaces/{id}/apps/{name}"),
        Scope::Org => format!("org/apps/{name}"),
    })
}

pub(crate) fn invalid(reason: &str) -> anyhow::Error {
    anyhow!(host_text!(
        "daemon.appInvalid",
        "the App is not valid: {reason}",
        reason = reason
    ))
}

pub(crate) fn waits(reply: &Value) -> String {
    host_text!(
        "daemon.appWaitsForOwner",
        "the change to App `{name}` ({scope}) waits for your owner to approve it in the Inbox",
        name = reply["name"].as_str().unwrap_or_default().to_owned(),
        scope = reply["scope"].as_str().unwrap_or_default().to_owned()
    )
}

pub(crate) async fn change(
    store: &Store,
    change_json: &str,
    agent: Option<AgentId>,
) -> Result<String> {
    let saved = change_in(store, &RuleHubs::now(), change_json, agent).await?;
    Ok(fetched(saved).await)
}

async fn change_in(
    store: &Store,
    hubs: &RuleHubs,
    change_json: &str,
    agent: Option<AgentId>,
) -> Result<Saved> {
    let change: AppChange =
        serde_json::from_str(change_json).map_err(|e| invalid(&e.to_string()))?;
    match change {
        AppChange::Publish {
            manifest,
            html,
            base,
        } => publish_in(store, hubs, manifest, &html, base, agent).await,
        AppChange::Delete { scope, name } => delete_in(store, hubs, &scope, &name, agent).await,
        AppChange::Fork { name } => {
            app_forks::fork_in(store, hubs, &apps::DEFAULT_APPS, &name, agent).await
        }
        AppChange::Rebase { name } => {
            let scratch = app_forks::rebase_root();
            app_forks::rebase_in(store, hubs, &apps::DEFAULT_APPS, &scratch, &name, agent).await
        }
    }
}

fn personal_unchanged_permissions(hub_key: &str, folder: &str, next: &AppManifest) -> bool {
    if next.scope != Scope::Personal {
        return false;
    }
    let clones = Clones::here();
    let Ok(text) = clones.read(hub_key, &format!("{folder}/{MANIFEST_FILE}")) else {
        return false;
    };
    let Ok(current) = apps::parse_app(&text, Some(&next.name)) else {
        return false;
    };
    current.scope == Scope::Personal
        && next
            .permissions
            .iter()
            .all(|perm| current.permissions.contains(perm))
}

async fn publish_in(
    store: &Store,
    hubs: &RuleHubs,
    manifest: AppManifest,
    html: &str,
    base: Option<String>,
    agent: Option<AgentId>,
) -> Result<Saved> {
    let html = html.replace("\r\n", "\n");
    let yaml = apps::to_yaml(&manifest);
    apps::parse_app(&yaml, None).map_err(|errors| {
        let reasons: Vec<String> = errors.iter().map(ToString::to_string).collect();
        invalid(&reasons.join("; "))
    })?;
    if let Some(why) = apps::html_problem(&html, HTML_PUBLISH_MAX) {
        return Err(invalid(&why));
    }
    let (hub_key, hub) = hub_for(hubs, &manifest.scope)?;
    let folder = folder_of(hub, &manifest.scope, &manifest.name).await?;
    let auto_approve = personal_unchanged_permissions(hub_key, &folder, &manifest);
    let member = if auto_approve {
        None
    } else {
        as_member(hub, &agent).await?
    };
    let version = apps::app_version(&manifest, &html);
    let mut changes = vec![
        StoreChange {
            path: format!("{folder}/{MANIFEST_FILE}"),
            content: Some(yaml),
        },
        StoreChange {
            path: format!("{folder}/{INDEX_FILE}"),
            content: Some(html),
        },
    ];
    changes.extend(base.map(|base| StoreChange {
        path: format!("{folder}/{BASE_FILE}"),
        content: Some(base.replace("\r\n", "\n")),
    }));
    let committed = hub
        .store_commit_as(&changes, None, member.as_deref())
        .await?;
    let mut reply = json!({
        "hub": hub_key,
        "scope": manifest.scope.to_string(),
        "name": manifest.name,
        "folder": folder,
        "commit": committed.commit,
        "version": version,
    });
    let asked = waits(&reply);
    let proposed = hold_for_owner(
        store,
        hub_key,
        (agent, member),
        &committed,
        &mut reply,
        asked,
    );
    Ok(Saved {
        hub: hub_key.to_owned(),
        reply,
        proposed,
    })
}

async fn delete_in(
    store: &Store,
    hubs: &RuleHubs,
    scope: &Scope,
    name: &str,
    agent: Option<AgentId>,
) -> Result<Saved> {
    let missing = || {
        host_text!(
            "daemon.noAppIn",
            "no App `{name}` in {scope}",
            name = name.to_owned(),
            scope = scope.to_string()
        )
    };
    let plain_name = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !plain_name {
        return Err(anyhow!(missing()));
    }
    let (hub_key, hub) = hub_for(hubs, scope)?;
    let folder = folder_of(hub, scope, name).await?;
    let manifest = format!("{folder}/{MANIFEST_FILE}");
    hub.store_file(&manifest).await.with_context(missing)?;
    let mut changes = vec![
        StoreChange {
            path: manifest,
            content: None,
        },
        StoreChange {
            path: format!("{folder}/{INDEX_FILE}"),
            content: None,
        },
    ];
    let base = format!("{folder}/{BASE_FILE}");
    if hub.store_file(&base).await.is_ok() {
        changes.push(StoreChange {
            path: base,
            content: None,
        });
    }
    let member = as_member(hub, &agent).await?;
    let committed = hub
        .store_commit_as(&changes, None, member.as_deref())
        .await?;
    let mut reply = json!({
        "hub": hub_key,
        "scope": scope.to_string(),
        "name": name,
        "folder": folder,
        "commit": committed.commit,
    });
    let asked = waits(&reply);
    let proposed = hold_for_owner(
        store,
        hub_key,
        (agent, member),
        &committed,
        &mut reply,
        asked,
    );
    Ok(Saved {
        hub: hub_key.to_owned(),
        reply,
        proposed,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use berth_hub::{Hub, EVENT_TAG, KIND_ANSWER};

    use super::*;
    use crate::hub_rules::tests::{hubs, TEAM};
    use crate::hub_store_clone::StoreSource;

    const PAGE: &str = "<!doctype html><title>Queue</title><p>queue</p>\n";

    async fn served(dir: &std::path::Path, name: &str) -> (Hub, HubClient, StoreSource) {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let hub = berth_hub::serve(&dir.join(format!("{name}.db")), addr, None, None)
            .await
            .unwrap();
        let owner = Store::open_in_memory().unwrap();
        let client = embedded_hub::owner(&owner, &hub).await.unwrap();
        let token = owner.embedded_hub_owner().unwrap().unwrap();
        let url = format!("http://{}", hub.addr);
        let key = if name == "team" {
            TEAM
        } else {
            embedded_hub::KEY
        };
        let source = StoreSource::http(key, &url, &token, None);
        (hub, client, source)
    }

    fn publish(name: &str, scope: &str) -> String {
        let text = format!(
            "v: 1\nname: {name}\ntitle: Queue\nscope: {scope}\nbridge: 1\npermissions: [sessions.read]\n"
        );
        let manifest = apps::parse_app(&text, Some(name)).unwrap();
        serde_json::to_string(&AppChange::Publish {
            manifest,
            html: PAGE.replace('\n', "\r\n"),
            base: None,
        })
        .unwrap()
    }

    fn names(clones: &Clones) -> Vec<String> {
        list_in(clones, Some(TEAM), &BTreeSet::new(), &[])
            .into_iter()
            .map(|listed| listed.name)
            .collect()
    }

    #[tokio::test]
    async fn a_published_app_is_listed_and_read_back_and_an_agents_waits_for_its_owner() {
        let dir = tempfile::tempdir().unwrap();
        let (_embedded_hub, embedded, embedded_source) = served(dir.path(), "embedded").await;
        let (_team_hub, team, _team_source) = served(dir.path(), "team").await;
        let hubs = hubs(&embedded, &team);
        let store = Store::open_in_memory().unwrap();
        let clones = Clones::at(dir.path().join("clones"));

        let saved = change_in(&store, &hubs, &publish("queue", "personal"), None)
            .await
            .unwrap();
        assert_eq!(saved.hub, embedded_hub::KEY);
        assert!(!saved.proposed, "{}", saved.reply);
        clones.fetch(&embedded_source, None).await.unwrap();
        assert_eq!(names(&clones), ["queue"]);
        let read = read_in(&clones, Some(TEAM), &BTreeSet::new(), &[], "queue").unwrap();
        assert_eq!(read["html"], PAGE, "CRLF is stored as LF");
        assert_eq!(read["scope"], "personal");
        assert!(read["fell_back"].is_null(), "{read}");

        let by_agent = change_in(
            &store,
            &hubs,
            &publish("helper", "personal"),
            Some(AgentId("a-1".into())),
        )
        .await
        .unwrap();
        assert!(by_agent.proposed, "{}", by_agent.reply);
        let waits = berth_core::host_text::plain(by_agent.reply["waits"].as_str().unwrap());
        assert!(
            waits.contains("helper") && waits.contains("approve"),
            "{waits}"
        );
        clones.fetch(&embedded_source, None).await.unwrap();
        assert_eq!(
            names(&clones),
            ["queue"],
            "listed before its owner approved"
        );

        let channel = by_agent.reply["approval"]["channel"].as_str().unwrap();
        let seq = by_agent.reply["approval"]["seq"].as_i64().unwrap();
        embedded
            .publish(
                channel,
                KIND_ANSWER,
                "Approve",
                &[vec![EVENT_TAG.to_owned(), seq.to_string()]],
                None,
            )
            .await
            .unwrap();
        let me = embedded.me().await.unwrap().id;
        let helper = format!("members/{me}/apps/helper/{MANIFEST_FILE}");
        for _ in 0..100 {
            if embedded.store_file(&helper).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        clones.fetch(&embedded_source, None).await.unwrap();
        assert_eq!(names(&clones), ["helper", "queue"]);

        let delete = serde_json::to_string(&AppChange::Delete {
            scope: Scope::Personal,
            name: "queue".into(),
        })
        .unwrap();
        change_in(&store, &hubs, &delete, None).await.unwrap();
        clones.fetch(&embedded_source, None).await.unwrap();
        assert_eq!(names(&clones), ["helper"]);
    }

    fn write(clones: &Clones, hub: &str, path: &str, text: &str) {
        let file = clones.dir(hub).join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn app(clones: &Clones, hub: &str, folder: &str, scope: &str, page: &str) {
        let name = folder.rsplit('/').next().unwrap();
        write(
            clones,
            hub,
            &format!("{folder}/{MANIFEST_FILE}"),
            &format!("v: 1\nname: {name}\ntitle: Board\nscope: {scope}\nbridge: 1\n"),
        );
        write(clones, hub, &format!("{folder}/{INDEX_FILE}"), page);
    }

    #[test]
    fn a_personal_app_wins_over_a_workspace_and_an_org_app_of_the_same_name() {
        let dir = tempfile::tempdir().unwrap();
        let clones = Clones::at(dir.path().to_path_buf());
        std::fs::create_dir_all(clones.dir(embedded_hub::KEY).join(".git")).unwrap();
        std::fs::create_dir_all(clones.dir(TEAM).join(".git")).unwrap();
        app(&clones, TEAM, "org/apps/board", "org", "org");
        app(
            &clones,
            TEAM,
            "workspaces/w-1/apps/board",
            "workspace:w-1",
            "w-1",
        );
        app(
            &clones,
            TEAM,
            "workspaces/w-2/apps/board",
            "workspace:w-2",
            "w-2",
        );
        app(
            &clones,
            TEAM,
            "members/m-2/apps/board",
            "personal",
            "theirs",
        );
        let open = BTreeSet::from(["w-1".to_owned()]);

        let read = read_in(&clones, Some(TEAM), &open, &[], "board").unwrap();
        assert_eq!(read["html"], "w-1");
        assert_eq!(read["app_ref"], format!("{TEAM}|workspace:w-1|board"));

        app(
            &clones,
            embedded_hub::KEY,
            "members/m-1/apps/board",
            "personal",
            "mine",
        );
        let read = read_in(&clones, Some(TEAM), &open, &[], "board").unwrap();
        assert_eq!(read["html"], "mine");
        assert_eq!(read["scope"], "personal");
        let scopes: Vec<String> = list_in(&clones, Some(TEAM), &open, &[])
            .into_iter()
            .map(|listed| listed.scope)
            .collect();
        assert_eq!(scopes, ["personal", "workspace:w-1", "org"]);

        write(
            &clones,
            embedded_hub::KEY,
            &format!("members/m-1/apps/board/{MANIFEST_FILE}"),
            "v: 1\nname: board\ntitle: Board\nscope: personal\nbridge: 0\n",
        );
        let read = read_in(&clones, Some(TEAM), &open, &[], "board").unwrap();
        assert_eq!(read["html"], "w-1");
        let notice = berth_core::host_text::plain(read["fell_back"].as_str().unwrap());
        assert!(notice.contains("bridge"), "{notice}");
    }
}
