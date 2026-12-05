use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;
use berth_core::git_remote::remote_key;
use berth_hub::client::HubClient;
use berth_hub::{OrgChange, OrgView, ResolvedRemote, CAPABILITY_ORG, RESOLVE_MAX};
use rusqlite::params;

use crate::git::git;
use crate::store::Store;

const PREFERRED_REMOTE: &str = "origin";

pub(crate) trait OrgHub {
    async fn knows_org(&self) -> Result<bool>;
    async fn resolve(&self, remotes: &[String]) -> Result<Vec<ResolvedRemote>>;
    async fn org(&self) -> Result<OrgView>;
    async fn change(&self, change: &OrgChange) -> Result<OrgView>;
}

impl OrgHub for HubClient {
    async fn knows_org(&self) -> Result<bool> {
        Ok(self
            .hub_version()
            .await?
            .capabilities
            .iter()
            .any(|c| c == CAPABILITY_ORG))
    }

    async fn resolve(&self, remotes: &[String]) -> Result<Vec<ResolvedRemote>> {
        self.resolve_projects(remotes).await
    }

    async fn org(&self) -> Result<OrgView> {
        HubClient::org(self).await
    }

    async fn change(&self, change: &OrgChange) -> Result<OrgView> {
        self.org_change(change).await
    }
}

pub(crate) async fn register(store: &Store, hub_key: &str, hub: &impl OrgHub) -> Result<usize> {
    let mut by_remote: HashMap<String, Vec<String>> = HashMap::new();
    for (project, repo) in unregistered(store, hub_key)? {
        if let Some(remote) = remote_of(&repo).await {
            by_remote.entry(remote).or_default().push(project);
        }
    }
    if by_remote.is_empty() {
        return Ok(0);
    }
    if !hub.knows_org().await? {
        tracing::debug!(
            hub = hub_key,
            "the hub has no Organization, Projects stay local"
        );
        return Ok(0);
    }
    let namespaces = hub.org().await?.namespaces;
    let refused_before = refused_under(hub_key, &namespaces);
    by_remote.retain(|remote, _| !refused_before.contains(remote));
    if by_remote.is_empty() {
        return Ok(0);
    }
    let remotes: Vec<String> = by_remote
        .keys()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut rows = Vec::new();
    let mut refused = BTreeSet::new();
    for chunk in remotes.chunks(RESOLVE_MAX) {
        for resolved in hub.resolve(chunk).await? {
            let Some(projects) = by_remote.get(&resolved.remote) else {
                continue;
            };
            let Some(hub_project) = resolved.project else {
                refused.insert(resolved.remote);
                continue;
            };
            rows.extend(projects.iter().map(|p| (p.clone(), hub_project.clone())));
        }
    }
    remember_refused(hub_key, namespaces, refused);
    let conn = store.conn();
    for (project, hub_project) in &rows {
        conn.execute(
            "INSERT OR REPLACE INTO hub_projects (project_id, hub_key, hub_project)
             SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM projects WHERE id = ?1)",
            params![project, hub_key, hub_project],
        )?;
    }
    Ok(rows.len())
}

struct Refused {
    namespaces: Vec<String>,
    remotes: BTreeSet<String>,
}

static REFUSED: Mutex<BTreeMap<String, Refused>> = Mutex::new(BTreeMap::new());

fn refused_under(hub_key: &str, namespaces: &[String]) -> BTreeSet<String> {
    REFUSED
        .lock()
        .unwrap()
        .get(hub_key)
        .filter(|refused| refused.namespaces == namespaces)
        .map(|refused| refused.remotes.clone())
        .unwrap_or_default()
}

fn remember_refused(hub_key: &str, namespaces: Vec<String>, remotes: BTreeSet<String>) {
    let mut all = REFUSED.lock().unwrap();
    if let Some(refused) = all
        .get_mut(hub_key)
        .filter(|refused| refused.namespaces == namespaces)
    {
        refused.remotes.extend(remotes);
        return;
    }
    if remotes.is_empty() {
        all.remove(hub_key);
    } else {
        all.insert(
            hub_key.to_owned(),
            Refused {
                namespaces,
                remotes,
            },
        );
    }
}

fn unregistered(store: &Store, hub_key: &str) -> Result<Vec<(String, PathBuf)>> {
    let conn = store.conn();
    let mut stmt = conn.prepare(
        "SELECT id, repo_path FROM projects p WHERE NOT EXISTS
           (SELECT 1 FROM hub_projects h WHERE h.project_id = p.id AND h.hub_key = ?1)
         ORDER BY sort_order, id",
    )?;
    let rows = stmt
        .query_map([hub_key], |r| {
            Ok((
                r.get::<_, String>(0)?,
                PathBuf::from(r.get::<_, String>(1)?),
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

pub(crate) async fn remote_of(repo: &Path) -> Option<String> {
    let names = git(repo, &["remote"]).await.ok()?;
    let names: Vec<&str> = names
        .lines()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .collect();
    let name = names
        .iter()
        .find(|n| **n == PREFERRED_REMOTE)
        .or_else(|| names.first())?;
    let url = git(repo, &["remote", "get-url", name]).await.ok()?;
    let url = url.trim().to_string();
    remote_key(&url).map(|_| url)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use berth_core::{Project, ProjectId};
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub(crate) fn git_in(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    pub(crate) fn repo(root: &Path, name: &str, remotes: &[(&str, &str)]) -> PathBuf {
        let dir = root.join(name);
        std::fs::create_dir(&dir).unwrap();
        git_in(&dir, &["init", "-q"]);
        for (remote, url) in remotes {
            git_in(&dir, &["remote", "add", remote, url]);
        }
        dir
    }

    fn add(store: &Store, id: &str, repo: &Path) {
        store
            .insert_project(&Project {
                workspace_id: Default::default(),
                id: ProjectId(id.into()),
                name: id.into(),
                repo_path: repo.to_path_buf(),
                sort_order: 0,
                pin_order: None,
            })
            .unwrap();
    }

    fn hub_project(store: &Store, project: &str, hub_key: &str) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(store
            .conn()
            .query_row(
                "SELECT hub_project FROM hub_projects WHERE project_id = ?1 AND hub_key = ?2",
                params![project, hub_key],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub(crate) struct Counting<H> {
        pub(crate) hub: H,
        pub(crate) resolves: AtomicUsize,
        pub(crate) changes: AtomicUsize,
    }

    impl<H> Counting<H> {
        pub(crate) fn new(hub: H) -> Self {
            Counting {
                hub,
                resolves: AtomicUsize::new(0),
                changes: AtomicUsize::new(0),
            }
        }
    }

    impl<H: OrgHub> OrgHub for Counting<H> {
        async fn knows_org(&self) -> Result<bool> {
            self.hub.knows_org().await
        }

        async fn resolve(&self, remotes: &[String]) -> Result<Vec<ResolvedRemote>> {
            self.resolves.fetch_add(1, Ordering::SeqCst);
            self.hub.resolve(remotes).await
        }

        async fn org(&self) -> Result<OrgView> {
            self.hub.org().await
        }

        async fn change(&self, change: &OrgChange) -> Result<OrgView> {
            self.changes.fetch_add(1, Ordering::SeqCst);
            self.hub.change(change).await
        }
    }

    struct WithoutOrg;

    impl OrgHub for WithoutOrg {
        async fn knows_org(&self) -> Result<bool> {
            Ok(false)
        }

        async fn resolve(&self, _: &[String]) -> Result<Vec<ResolvedRemote>> {
            panic!("a hub without the org capability is never asked")
        }

        async fn org(&self) -> Result<OrgView> {
            panic!("a hub without the org capability is never asked")
        }

        async fn change(&self, _: &OrgChange) -> Result<OrgView> {
            panic!("a hub without the org capability is never asked")
        }
    }

    async fn real_hub(dir: &Path) -> HubClient {
        real_hub_as(dir, "member").await
    }

    pub(crate) async fn real_hub_as(dir: &Path, role: &str) -> HubClient {
        let hub = berth_hub::serve(
            &dir.join("hub.db"),
            "127.0.0.1:0".parse().unwrap(),
            Some("admin-secret".into()),
            None,
        )
        .await
        .unwrap();
        let url = format!("http://{}", hub.addr);
        let (member, token) = HubClient::pair(&url, "ann").await.unwrap();
        HubClient::new(&url, "admin-secret")
            .unwrap()
            .admin_change(&berth_hub::AdminChange::SetRole {
                member,
                role: role.into(),
            })
            .await
            .unwrap();
        HubClient::new(&url, &token).unwrap()
    }

    #[tokio::test]
    async fn projects_with_remotes_get_hub_ids_once() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let shop = repo(
            tmp.path(),
            "shop",
            &[
                ("upstream", "https://gitlab.example.com/other/fork.git"),
                ("origin", "git@gitlab.example.com:group/shop-api.git"),
            ],
        );
        let web = repo(
            tmp.path(),
            "web",
            &[("mine", "https://ann@gitlab.example.com/group/web")],
        );
        let bare = repo(tmp.path(), "bare", &[]);
        add(&store, "shop", &shop);
        add(&store, "web", &web);
        add(&store, "bare", &bare);
        let hub = Counting::new(real_hub(tmp.path()).await);

        assert_eq!(register(&store, "embedded", &hub).await.unwrap(), 2);
        let org = hub.hub.org().await.unwrap();
        let id_of = |remote: &str| {
            org.projects
                .iter()
                .find(|p| p.remote == remote)
                .map(|p| p.id.clone())
        };
        assert_eq!(
            hub_project(&store, "shop", "embedded").unwrap(),
            id_of("gitlab.example.com/group/shop-api")
        );
        assert_eq!(
            hub_project(&store, "web", "embedded").unwrap(),
            id_of("gitlab.example.com/group/web")
        );
        assert_eq!(hub_project(&store, "bare", "embedded").unwrap(), None);
        assert_eq!(hub.resolves.load(Ordering::SeqCst), 1);

        assert_eq!(register(&store, "embedded", &hub).await.unwrap(), 0);
        assert_eq!(hub.resolves.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_refused_remote_is_not_asked_again_until_the_namespaces_change() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let shop = repo(
            tmp.path(),
            "shop",
            &[("origin", "git@gitlab.example.com:acme/shop.git")],
        );
        let diary = repo(
            tmp.path(),
            "diary",
            &[("origin", "git@github.com:ann/diary.git")],
        );
        add(&store, "shop", &shop);
        add(&store, "diary", &diary);
        let hub = Counting::new(real_hub_as(tmp.path(), "admin").await);
        let claim = |namespace: &str| OrgChange::ClaimNamespace {
            namespace: namespace.into(),
        };
        hub.hub
            .org_change(&claim("gitlab.example.com/acme"))
            .await
            .unwrap();
        let team = "https://refusing-team.example.com";

        assert_eq!(register(&store, team, &hub).await.unwrap(), 1);
        assert!(hub_project(&store, "shop", team).unwrap().is_some());
        assert_eq!(hub_project(&store, "diary", team).unwrap(), None);
        assert_eq!(hub.resolves.load(Ordering::SeqCst), 1);

        assert_eq!(register(&store, team, &hub).await.unwrap(), 0);
        assert_eq!(hub.resolves.load(Ordering::SeqCst), 1);

        hub.hub.org_change(&claim("github.com/ann")).await.unwrap();
        assert_eq!(register(&store, team, &hub).await.unwrap(), 1);
        assert!(hub_project(&store, "diary", team).unwrap().is_some());
        assert_eq!(hub.resolves.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_hub_without_org_is_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().unwrap();
        let shop = repo(
            tmp.path(),
            "shop",
            &[("origin", "git@gitlab.example.com:group/shop-api.git")],
        );
        add(&store, "shop", &shop);

        assert_eq!(
            register(&store, "https://hub.example.com", &WithoutOrg)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            hub_project(&store, "shop", "https://hub.example.com").unwrap(),
            None
        );
    }
}
