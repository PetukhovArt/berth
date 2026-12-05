mod acp;
mod apply;
mod bundles;
mod hooks;
mod mcp;
mod named;
mod plan;
pub(crate) mod run;
mod settings;

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use berth_core::platform::NoWindow;
use berth_core::{AgentKind, Project, Worktree, WorktreeId};
use serde_json::Value;

use crate::hub_store_clone::Clones;
use crate::store::Store;
use bundles::Bundle;
use plan::SetupSource;

pub(crate) use apply::fingerprint;
pub use apply::Report;
pub(crate) use bundles::{lay_default_bundles, workspace_of_project_in};
pub(crate) use hooks::{claude_tool_name, AcpHook};
pub(crate) use named::{finds_bundle, hold_checkouts, StartSetup};
pub use plan::{SetupFile, SETUP_FILE};

const CONFIG_KEY_LABEL: &str = "the `shared_setup` key";

#[derive(Debug, Default)]
pub struct SharedSetup {
    root: PathBuf,
    file: SetupFile,
}

enum Source {
    LocalDir(PathBuf),
    Repository { url: String, clone: PathBuf },
}

impl Source {
    fn from_config() -> Option<Self> {
        let value = crate::config::Config::load().shared_setup?;
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        if value.contains("://") || value.starts_with("git@") {
            return Some(Source::Repository {
                url: value.to_string(),
                clone: berth_core::paths::data_dir()
                    .join("shared-setup")
                    .join(apply::fingerprint(value.as_bytes())),
            });
        }
        let dir = match (value.strip_prefix("~/"), berth_core::env::home_dir()) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => PathBuf::from(value),
        };
        Some(Source::LocalDir(dir))
    }
}

impl SharedSetup {
    pub fn load() -> Result<Option<Self>> {
        match Source::from_config() {
            None => Ok(None),
            Some(Source::LocalDir(dir)) => Self::read(dir).map(Some),
            Some(Source::Repository { clone, .. }) if !clone.exists() => Ok(None),
            Some(Source::Repository { clone, .. }) => Self::read(clone).map(Some),
        }
    }

    pub async fn fetch() -> Result<Option<Self>> {
        match Source::from_config() {
            None => Ok(None),
            Some(Source::LocalDir(dir)) => Self::read(dir).map(Some),
            Some(Source::Repository { url, clone }) => {
                if clone.join(".git").exists() {
                    run_git(&[
                        "-C".as_ref(),
                        clone.as_os_str(),
                        "pull".as_ref(),
                        "--ff-only".as_ref(),
                        "--quiet".as_ref(),
                    ])
                    .await?;
                } else {
                    run_git(&[
                        "clone".as_ref(),
                        "--quiet".as_ref(),
                        url.as_ref(),
                        clone.as_os_str(),
                    ])
                    .await?;
                }
                Self::read(clone).map(Some)
            }
        }
    }

    fn read(root: PathBuf) -> Result<Self> {
        let path = root.join(SETUP_FILE);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("read the shared setup file {}", path.display()))?;
        let file = SetupFile::parse(&text).with_context(|| format!("{}", path.display()))?;
        Ok(Self { root, file })
    }

    fn source<'a>(&'a self, label: &'a str) -> SetupSource<'a> {
        SetupSource {
            label,
            root: &self.root,
            file: &self.file,
        }
    }

    fn with<'a>(&'a self, bundles: &'a [Bundle]) -> Vec<SetupSource<'a>> {
        std::iter::once(self.source(CONFIG_KEY_LABEL))
            .chain(bundles.iter().map(Bundle::source))
            .collect()
    }

    pub fn sync(&self, project: &Project, checkout: &Path) -> Result<Report> {
        let clones = Clones::here();
        let db = named::read_only_db();
        let mut laid = bundles::of_project(&clones, project);
        laid.extend(named::named_at_checkout(&clones, db.as_ref(), checkout));
        self.sync_with(
            &laid,
            &named::every_named_at(&clones, db.as_ref()),
            project,
            checkout,
            &crate::hooks::installer::codex_home(),
        )
    }

    fn sync_with(
        &self,
        bundles: &[Bundle],
        every_bundle: &[Bundle],
        project: &Project,
        checkout: &Path,
        codex_home: &Path,
    ) -> Result<Report> {
        let plan = plan::plan_many(&self.with(bundles), project)?;
        let mut report = apply::apply(checkout, &plan)?;
        let codex_groups = plan::codex_hook_groups_of_every_project(&self.with(every_bundle))?;
        if apply::merge_codex_home(codex_home, &codex_groups)? {
            report
                .written
                .push(codex_home.join("hooks.json").display().to_string());
        }
        Ok(report)
    }

    #[cfg(test)]
    fn sync_with_codex_home(
        &self,
        project: &Project,
        checkout: &Path,
        codex_home: &Path,
    ) -> Result<Report> {
        self.sync_with(&[], &[], project, checkout, codex_home)
    }
}

#[derive(Default)]
pub(crate) struct AcpSetup {
    pub servers: Vec<Value>,
    pub hooks: Vec<AcpHook>,
}

struct AcpSources {
    setup: SharedSetup,
    clones: Clones,
}

impl AcpSources {
    fn here() -> Option<Self> {
        match SharedSetup::load() {
            Ok(setup) => Some(Self {
                setup: setup.unwrap_or_default(),
                clones: Clones::here(),
            }),
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "loading the shared setup failed");
                None
            }
        }
    }

    #[cfg(test)]
    fn at(root: PathBuf) -> Option<Self> {
        let clones = Clones::at(root.join("hub-clones"));
        match SharedSetup::read(root) {
            Ok(setup) => Some(Self { setup, clones }),
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "loading the shared setup failed");
                None
            }
        }
    }
}

fn acp_setup(
    sources: Option<AcpSources>,
    store: &Store,
    project: &Project,
    worktree: &WorktreeId,
    http: bool,
    agent_kinds: &[AgentKind],
) -> AcpSetup {
    let Some(sources) = sources else {
        return AcpSetup::default();
    };
    let mut bundles = bundles::of_project(&sources.clones, project);
    bundles.extend(named::named_in_worktree(&sources.clones, store, worktree));
    let with = sources.setup.with(&bundles);
    AcpSetup {
        servers: plan::acp_servers(&with, project, http),
        hooks: plan::acp_hooks(&with, project, agent_kinds),
    }
}

pub fn insert_adopted_worktree(
    store: &Store,
    project: &Project,
    worktree: &Worktree,
) -> Result<()> {
    store.insert_worktree(worktree)?;
    sync_checkout(store, project, &worktree.path);
    Ok(())
}

pub fn sync_checkout(store: &Store, project: &Project, checkout: &Path) {
    let every = named::every_with_named(&Clones::here(), store);
    sync_checkout_taking_back(project, checkout, false, Vec::new(), &every);
}

fn sync_checkout_taking_back(
    project: &Project,
    checkout: &Path,
    bundles_laid_before: bool,
    named: Vec<Bundle>,
    every: &[Bundle],
) {
    let setup = match SharedSetup::load() {
        Ok(setup) => setup,
        Err(e) => {
            tracing::warn!(error = %format!("{e:#}"), "loading the shared setup failed");
            return;
        }
    };
    let clones = Clones::here();
    let mut bundles = bundles::of_project(&clones, project);
    bundles.extend(named);
    let any_bundle = bundles_laid_before || !bundles.is_empty();
    let Some(setup) = setup.or_else(|| any_bundle.then(SharedSetup::default)) else {
        return;
    };
    let codex_home = crate::hooks::installer::codex_home();
    match setup.sync_with(&bundles, every, project, checkout, &codex_home) {
        Ok(report) => {
            if !report.overridden.is_empty() {
                tracing::warn!(
                    checkout = %checkout.display(),
                    replaced = ?report.overridden,
                    "two setup sources give the same item: the later one is laid"
                );
            }
            if !report.kept_as_found.is_empty() {
                tracing::info!(
                    checkout = %checkout.display(),
                    kept = ?report.kept_as_found,
                    "shared setup kept the checkout's own files"
                );
            }
            if !report.skipped.is_empty() {
                tracing::debug!(
                    checkout = %checkout.display(),
                    skipped = ?report.skipped,
                    "shared setup items an agent kind cannot take"
                );
            }
        }
        Err(e) => tracing::warn!(
            checkout = %checkout.display(),
            error = %format!("{e:#}"),
            "syncing the shared setup failed"
        ),
    }
}

async fn run_git(args: &[&std::ffi::OsStr]) -> Result<()> {
    let output = tokio::process::Command::new("git")
        .args(args)
        .no_window()
        .output()
        .await
        .context("run git")?;
    if !output.status.success() {
        bail!("git: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
