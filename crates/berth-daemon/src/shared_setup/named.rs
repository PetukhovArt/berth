use std::path::{Path, PathBuf};

use anyhow::Result;
use berth_core::definitions::Scope;
use berth_core::{Project, Worktree, WorktreeId};
use rusqlite::{Connection, OpenFlags};

use super::bundles::{self, Bundle};
use super::{Report, SharedSetup};
use crate::hub_store_clone::Clones;
use crate::store::Store;

static LAYING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) async fn hold_checkouts() -> tokio::sync::MutexGuard<'static, ()> {
    LAYING.lock().await
}

pub(crate) fn finds_bundle(
    clones: &Clones,
    project_id: &str,
    definition_hub: &str,
    scope: &Scope,
    name: &str,
) -> Result<bool> {
    Ok(bundles::find_named(clones, project_id, definition_hub, scope, name)?.is_some())
}

const RECORDED: &str = "SELECT a.definition, w.project_id FROM agents a
     JOIN worktrees w ON w.id = a.worktree_id
     WHERE a.archived = 0 AND a.definition IS NOT NULL";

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
        bundles::find_named(
            &self.clones,
            project.id.as_str(),
            definition_hub,
            scope,
            name,
        )
    }

    pub(crate) fn lay(
        &self,
        store: &Store,
        project: &Project,
        worktree: &Worktree,
        extra: Option<Bundle>,
    ) -> Result<Report> {
        let mut laid = bundles::of_project(&self.clones, project);
        laid.extend(named_in_worktree(&self.clones, store, &worktree.id));
        let mut every = every_with_named(&self.clones, store);
        if let Some(extra) = extra {
            every.push(extra.read_again()?);
            laid.push(extra);
        }
        self.setup
            .sync_with(&laid, &every, project, &worktree.path, &self.codex_home)
    }
}

fn recorded(conn: &Connection, filter: &str, value: Option<&str>) -> Result<Vec<(String, String)>> {
    let sql = format!("{RECORDED}{filter} ORDER BY a.created_at");
    let mut statement = conn.prepare(&sql)?;
    let map = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(String, String)> {
        Ok((r.get(0)?, r.get(1)?))
    };
    let rows = match value {
        Some(value) => statement
            .query_map([value], map)?
            .collect::<rusqlite::Result<Vec<_>>>()?,
        None => statement
            .query_map([], map)?
            .collect::<rusqlite::Result<Vec<_>>>()?,
    };
    Ok(rows)
}

fn bundles_of(clones: &Clones, rows: Result<Vec<(String, String)>>) -> Vec<Bundle> {
    let rows = rows.unwrap_or_else(|e| {
        tracing::warn!(error = %format!("{e:#}"), "reading the Definitions of the Agents failed");
        Vec::new()
    });
    let mut found: Vec<Bundle> = Vec::new();
    for (recorded, project) in rows {
        let Some((hub, scope, name)) = crate::definition_start::recorded_setup(clones, &recorded)
        else {
            continue;
        };
        match bundles::find_named(clones, &project, &hub, &scope, &name) {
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

pub(super) fn named_in_worktree(
    clones: &Clones,
    store: &Store,
    worktree: &WorktreeId,
) -> Vec<Bundle> {
    let rows = recorded(
        &store.conn(),
        " AND a.worktree_id = ?1",
        Some(worktree.as_str()),
    );
    bundles_of(clones, rows)
}

pub(super) fn every_with_named(clones: &Clones, store: &Store) -> Vec<Bundle> {
    let rows = recorded(&store.conn(), "", None);
    let mut every = bundles::every(clones);
    every.extend(bundles_of(clones, rows));
    every
}

pub(super) fn read_only_db() -> Option<Connection> {
    let path = berth_core::paths::db_path();
    if !path.is_file() {
        return None;
    }
    match Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(conn) => Some(conn),
        Err(e) => {
            tracing::warn!(error = %e, "opening the database to read the Agents' Definitions failed");
            None
        }
    }
}

pub(super) fn named_at_checkout(
    clones: &Clones,
    conn: Option<&Connection>,
    checkout: &Path,
) -> Vec<Bundle> {
    let Some(conn) = conn else {
        return Vec::new();
    };
    let path = checkout.to_string_lossy();
    bundles_of(clones, recorded(conn, " AND w.path = ?1", Some(&*path)))
}

pub(super) fn every_named_at(clones: &Clones, conn: Option<&Connection>) -> Vec<Bundle> {
    let mut every = bundles::every(clones);
    if let Some(conn) = conn {
        every.extend(bundles_of(clones, recorded(conn, "", None)));
    }
    every
}
