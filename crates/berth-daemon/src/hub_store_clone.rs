use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use berth_core::paths;
use berth_core::platform::NoWindow;
use serde::Serialize;
use tokio::process::Command;
use tokio::time::Instant;

use crate::config::Config;
use crate::embedded_hub;
use crate::store::Store;

pub(crate) const START_FETCH_BOUND: Duration = Duration::from_secs(2);
const STORE_GIT_PATH: &str = "/store/org.git";
const FETCHED: &str = "refs/remotes/hub/main";
const EMPTY_GLOBAL_CONFIG: &str = "gitconfig";
const INHERITED_GIT_ENV: [&str; 12] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
];

static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

enum Remote {
    RepositoryPath(PathBuf),
    Http {
        url: String,
        token: String,
        ca: Option<PathBuf>,
    },
}

pub(crate) struct StoreSource {
    pub(crate) hub: String,
    remote: Remote,
}

pub(crate) fn embedded_repository() -> PathBuf {
    paths::embedded_hub_db()
        .with_extension("store")
        .join("org.git")
}

impl StoreSource {
    fn embedded() -> Self {
        Self {
            hub: embedded_hub::KEY.to_owned(),
            remote: Remote::RepositoryPath(embedded_repository()),
        }
    }

    pub(crate) fn http(hub: &str, url: &str, token: &str, ca: Option<PathBuf>) -> Self {
        Self {
            hub: hub.to_owned(),
            remote: Remote::Http {
                url: format!("{}{STORE_GIT_PATH}", url.trim_end_matches('/')),
                token: token.to_owned(),
                ca,
            },
        }
    }

    pub(crate) fn now() -> Vec<StoreSource> {
        let config = Config::load();
        let mut sources = vec![Self::embedded()];
        if let Some(team) = embedded_hub::team(&config) {
            let ca = config.hub_ca.as_deref().map(PathBuf::from);
            sources.push(Self::http(&team.url, &team.url, &team.token, ca));
        }
        sources
    }
}

#[derive(Serialize)]
struct Synced {
    hub: String,
    head: Option<String>,
    error: Option<String>,
}

pub(crate) struct Clones {
    root: PathBuf,
}

impl Clones {
    pub(crate) fn here() -> Self {
        Self {
            root: paths::hub_store_clones_dir(),
        }
    }

    #[cfg(test)]
    pub(crate) fn at(root: PathBuf) -> Self {
        Self { root }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn dir(&self, hub: &str) -> PathBuf {
        self.root.join(crate::shared_setup::fingerprint(
            hub.trim_end_matches('/').as_bytes(),
        ))
    }

    fn git(&self, dir: &Path) -> Command {
        let mut cmd = Command::new("git");
        for name in INHERITED_GIT_ENV {
            cmd.env_remove(name);
        }
        cmd.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.root.join(EMPTY_GLOBAL_CONFIG))
            .env("GIT_TERMINAL_PROMPT", "0")
            .arg("-C")
            .arg(dir)
            .kill_on_drop(true);
        cmd.no_window();
        cmd
    }

    async fn ensure(&self, dir: &Path) -> Result<()> {
        if dir.join(".git").join("HEAD").is_file() {
            return Ok(());
        }
        tokio::fs::create_dir_all(dir)
            .await
            .with_context(|| format!("create {}", dir.display()))?;
        let global = self.root.join(EMPTY_GLOBAL_CONFIG);
        if !global.is_file() {
            tokio::fs::write(&global, b"")
                .await
                .with_context(|| format!("write {}", global.display()))?;
        }
        let mut init = self.git(dir);
        init.args(["init", "--quiet", "--initial-branch=main"]);
        checked(&mut init, None).await?;
        Ok(())
    }

    pub(crate) async fn fetch(
        &self,
        source: &StoreSource,
        deadline: Option<Instant>,
    ) -> Result<Option<String>> {
        let _one = within(deadline, ONE_AT_A_TIME.lock()).await?;
        if let Remote::RepositoryPath(repo) = &source.remote {
            if !repo.join("HEAD").is_file() {
                return Ok(None);
            }
        }
        let dir = self.dir(&source.hub);
        self.ensure(&dir).await?;
        let mut fetch = self.git(&dir);
        fetch.args(["fetch", "--quiet", "--no-tags"]);
        match &source.remote {
            Remote::RepositoryPath(repo) => {
                fetch.arg(repo);
            }
            Remote::Http { url, token, ca } => {
                let mut config =
                    vec![("http.extraHeader", format!("Authorization: Bearer {token}"))];
                if let Some(ca) = ca {
                    config.push(("http.sslCAInfo", ca.display().to_string()));
                }
                fetch.env("GIT_CONFIG_COUNT", config.len().to_string());
                for (i, (key, value)) in config.iter().enumerate() {
                    fetch
                        .env(format!("GIT_CONFIG_KEY_{i}"), key)
                        .env(format!("GIT_CONFIG_VALUE_{i}"), value);
                }
                fetch.arg(url);
            }
        }
        fetch.arg(format!("+refs/heads/main:{FETCHED}"));
        let out = run(&mut fetch, deadline).await?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
            if why.contains("couldn't find remote ref") {
                return Ok(None);
            }
            bail!("git: {why}");
        }
        let mut reset = self.git(&dir);
        reset.args(["reset", "--quiet", "--hard", FETCHED]);
        checked(&mut reset, None).await?;
        let mut head = self.git(&dir);
        head.args(["rev-parse", "--verify", "--quiet", FETCHED]);
        let head = checked(&mut head, None).await?;
        Ok(Some(String::from_utf8_lossy(&head).trim().to_string()))
    }

    pub(crate) fn tree(&self, hub: &str) -> Vec<String> {
        let dir = self.dir(hub);
        let mut found = Vec::new();
        if dir.join(".git").exists() {
            walk(&dir, "", &mut found);
        }
        found.sort();
        found
    }

    pub(crate) fn read(&self, hub: &str, path: &str) -> Result<String> {
        let file = self.dir(hub).join(path);
        std::fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))
    }
}

fn walk(dir: &Path, prefix: &str, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if prefix.is_empty() && name == ".git" {
            continue;
        }
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => walk(&entry.path(), &path, found),
            Ok(kind) if kind.is_file() => found.push(path),
            _ => {}
        }
    }
}

pub(crate) async fn sync(store: &Store, into_every_checkout: bool) -> Result<String> {
    let clones = Clones::here();
    let mut synced = Vec::new();
    for source in StoreSource::now() {
        let (head, error) = match clones.fetch(&source, None).await {
            Ok(head) => (head, None),
            Err(e) => {
                tracing::debug!(hub = %source.hub, error = %format!("{e:#}"), "fetching the Hub Store failed");
                (None, Some(format!("{e:#}")))
            }
        };
        synced.push(Synced {
            hub: source.hub,
            head,
            error,
        });
    }
    crate::shared_setup::lay_default_bundles(store, into_every_checkout).await;
    Ok(serde_json::to_string(&synced)?)
}

pub(crate) fn sync_soon(store: Arc<Store>) {
    tokio::spawn(async move {
        let _ = sync(&store, false).await;
    });
}

pub(crate) async fn fetch_hub(hub: &str) {
    fetch_within(hub, None).await;
}

#[allow(
    dead_code,
    reason = "starting an Agent from a Definition calls it, in the slice that adds that start"
)]
pub(crate) async fn fetch_before_start(hub: &str) {
    fetch_within(hub, Some(Instant::now() + START_FETCH_BOUND)).await;
}

async fn fetch_within(hub: &str, deadline: Option<Instant>) {
    let Some(source) = StoreSource::now()
        .into_iter()
        .find(|s| crate::hub_session::same_hub(&s.hub, hub))
    else {
        return;
    };
    if let Err(e) = Clones::here().fetch(&source, deadline).await {
        tracing::debug!(hub = %source.hub, error = %format!("{e:#}"), "fetching the Hub Store failed: reading the last fetched copy");
    }
}

async fn within<T>(
    deadline: Option<Instant>,
    work: impl std::future::Future<Output = T>,
) -> Result<T> {
    match deadline {
        Some(at) => tokio::time::timeout_at(at, work)
            .await
            .map_err(|_| anyhow!("the hub did not answer in time")),
        None => Ok(work.await),
    }
}

async fn run(cmd: &mut Command, deadline: Option<Instant>) -> Result<Output> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    within(deadline, cmd.output()).await?.context("run git")
}

async fn checked(cmd: &mut Command, deadline: Option<Instant>) -> Result<Vec<u8>> {
    let out = run(cmd, deadline).await?;
    if !out.status.success() {
        bail!("git: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out.stdout)
}

#[cfg(test)]
mod tests {
    use berth_hub::StoreChange;

    use super::*;
    use crate::store::Store;

    #[tokio::test]
    async fn the_last_fetched_tree_is_read_with_the_hub_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let served = berth_hub::serve(&dir.path().join("team.db"), addr, None, None)
            .await
            .unwrap();
        let owner = Store::open_in_memory().unwrap();
        let client = embedded_hub::owner(&owner, &served).await.unwrap();
        let token = owner.embedded_hub_owner().unwrap().unwrap();
        let path = "org/setup/default/instructions/hello.md";
        client
            .store_commit(
                &[StoreChange {
                    path: path.into(),
                    content: Some("hello\n".into()),
                }],
                None,
            )
            .await
            .unwrap();
        let url = format!("http://{}", served.addr);
        let source = StoreSource::http(&url, &url, &token, None);
        let clones = Clones::at(dir.path().join("clones"));

        let head = clones.fetch(&source, None).await.unwrap();
        assert!(head.is_some());

        served.task.abort();
        let _ = served.task.await;
        let deadline = Some(Instant::now() + START_FETCH_BOUND);
        assert!(clones.fetch(&source, deadline).await.is_err());
        assert_eq!(clones.tree(&url), [path]);
        assert_eq!(clones.read(&url, path).unwrap(), "hello\n");
    }
}
