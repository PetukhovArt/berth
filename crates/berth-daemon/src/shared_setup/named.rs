use std::path::PathBuf;

use anyhow::Result;
use berth_core::definitions::Scope;
use berth_core::{Project, Worktree, WorktreeId};

use super::bundles::{self, Bundle};
use super::{Report, SharedSetup};
use crate::hub_store_clone::Clones;
use crate::store::Store;

pub(crate) struct StartSetup {
    clones: Clones,
    setup: SharedSetup,
    codex_home: PathBuf,
}

impl StartSetup {
    pub(crate) fn here() -> Self {
        let setup = SharedSetup::load().unwrap_or_else(|e| {
            tracing::warn!(error = %format!("{e:#}"), "loading the shared setup failed");
            None
        });
        Self {
            clones: Clones::here(),
            setup: setup.unwrap_or_default(),
            codex_home: crate::hooks::installer::codex_home(),
        }
    }

    #[cfg(test)]
    pub(crate) fn at(clones: Clones, codex_home: PathBuf) -> Self {
        Self {
            clones,
            setup: SharedSetup::default(),
            codex_home,
        }
    }

    pub(crate) fn clones(&self) -> &Clones {
        &self.clones
    }

    pub(crate) fn find_bundle(
        &self,
        project: &Project,
        definition_hub: &str,
        scope: &Scope,
        name: &str,
    ) -> Result<Option<Bundle>> {
        bundles::find_named(&self.clones, project, definition_hub, scope, name)
    }

    pub(crate) fn lay(
        &self,
        store: &Store,
        project: &Project,
        worktree: &Worktree,
        extra: Option<Bundle>,
    ) -> Result<Report> {
        let mut laid = bundles::of_project(&self.clones, project);
        laid.extend(named_in_worktree(
            &self.clones,
            store,
            project,
            &worktree.id,
        ));
        laid.extend(extra);
        self.setup.sync_with(
            &laid,
            &bundles::every(&self.clones),
            project,
            &worktree.path,
            &self.codex_home,
        )
    }
}

pub(super) fn named_in_worktree(
    clones: &Clones,
    store: &Store,
    project: &Project,
    worktree: &WorktreeId,
) -> Vec<Bundle> {
    let recorded = match recorded_definitions(store, worktree) {
        Ok(recorded) => recorded,
        Err(e) => {
            tracing::warn!(worktree = %worktree, error = %format!("{e:#}"), "reading the Definitions of a worktree's Agents failed");
            return Vec::new();
        }
    };
    let mut found: Vec<Bundle> = Vec::new();
    for recorded in recorded {
        let Some((hub, scope, name)) = crate::definition_start::recorded_setup(clones, &recorded)
        else {
            continue;
        };
        match bundles::find_named(clones, project, &hub, &scope, &name) {
            Ok(Some(bundle)) if !found.iter().any(|b| b.label() == bundle.label()) => {
                found.push(bundle)
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(bundle = %name, error = %format!("{e:#}"), "skipping a Setup Bundle berth cannot read")
            }
        }
    }
    found
}

fn recorded_definitions(store: &Store, worktree: &WorktreeId) -> Result<Vec<String>> {
    let conn = store.conn();
    let rows: Vec<String> = conn
        .prepare(
            "SELECT definition FROM agents
             WHERE worktree_id = ?1 AND archived = 0 AND definition IS NOT NULL
             ORDER BY created_at",
        )?
        .query_map([worktree.as_str()], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}
