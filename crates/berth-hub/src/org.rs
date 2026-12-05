use crate::rights::{authorize, Need};
use crate::server::{fail, Reply, Shared};
use crate::store::{now_ms, random_token, Store};
use anyhow::Result;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use berth_core::git_remote::GitRemote;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

mod change;
mod namespace;
mod proposal;
pub(crate) use change::{change, workspace_exists};
pub use change::{reach, OrgChange};
use namespace::Admission;
pub(crate) use proposal::{apply as apply_proposal, list as proposals, propose};
pub use proposal::{from_forge_groups, slug_of, OrgProposal, ProposalStatus};

pub const RESOLVE_MAX: usize = 200;
pub(crate) const ORG_ID: &str = "org";
const ORG_NAME: &str = "Organization";

const ORG_TABLES: &str = "
    CREATE TABLE IF NOT EXISTS organization (
      id TEXT PRIMARY KEY, name TEXT NOT NULL, created_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS namespaces (
      org TEXT NOT NULL, host TEXT NOT NULL, path TEXT NOT NULL, PRIMARY KEY (host, path));
    CREATE TABLE IF NOT EXISTS workspaces (
      id TEXT PRIMARY KEY, org TEXT NOT NULL DEFAULT 'org', name TEXT NOT NULL,
      slug TEXT NOT NULL UNIQUE, created_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS projects (
      id TEXT PRIMARY KEY, remote TEXT NOT NULL, subpath TEXT NOT NULL DEFAULT '',
      workspace TEXT, name TEXT NOT NULL, created_at INTEGER NOT NULL,
      UNIQUE (remote, subpath));
    CREATE TABLE IF NOT EXISTS workspace_links (
      provider TEXT NOT NULL, consumer TEXT NOT NULL,
      read INTEGER NOT NULL DEFAULT 0, work INTEGER NOT NULL DEFAULT 0,
      PRIMARY KEY (provider, consumer), CHECK (provider <> consumer));
    CREATE TABLE IF NOT EXISTS org_proposals (
      id TEXT PRIMARY KEY, author TEXT NOT NULL, created_at INTEGER NOT NULL,
      map TEXT NOT NULL, status TEXT NOT NULL);";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Organization {
    pub id: String,
    pub name: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgWorkspace {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgProject {
    pub id: String,
    pub remote: String,
    #[serde(default)]
    pub subpath: String,
    #[serde(default)]
    pub workspace: Option<String>,
    pub name: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceLink {
    pub provider: String,
    pub consumer: String,
    pub read: bool,
    pub work: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgView {
    pub organization: Organization,
    #[serde(default)]
    pub namespaces: Vec<String>,
    #[serde(default)]
    pub workspaces: Vec<OrgWorkspace>,
    #[serde(default)]
    pub projects: Vec<OrgProject>,
    #[serde(default)]
    pub links: Vec<WorkspaceLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedRemote {
    pub remote: String,
    pub project: Option<String>,
}

pub(crate) fn prepare_org(db: &Connection) -> Result<()> {
    db.execute_batch(ORG_TABLES)?;
    db.execute(
        "INSERT OR IGNORE INTO organization (id, name, created_at) VALUES (?1, ?2, ?3)",
        params![ORG_ID, ORG_NAME, now_ms()],
    )?;
    Ok(())
}

pub(crate) async fn view(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let store = s.store.lock().unwrap();
    authorize(&store, &headers, Need::Signed)?.into_member()?;
    let view = store
        .org_view()
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!(view)))
}

#[derive(Deserialize)]
pub(crate) struct ResolveBody {
    remotes: Vec<String>,
}

pub(crate) async fn resolve(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<ResolveBody>,
) -> Reply {
    if b.remotes.len() > RESOLVE_MAX {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            format!("at most {RESOLVE_MAX} remotes in one call"),
        ));
    }
    let mut store = s.store.lock().unwrap();
    authorize(&store, &headers, Need::Signed)?.into_member()?;
    let resolved = store
        .resolve_projects(&b.remotes)
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(json!(resolved)))
}

impl Store {
    pub(crate) fn org_view(&self) -> Result<OrgView> {
        let organization = self.db.query_row(
            "SELECT id, name, created_at FROM organization WHERE id = ?1",
            [ORG_ID],
            |r| {
                Ok(Organization {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    created_at: r.get(2)?,
                })
            },
        )?;
        let workspaces = self
            .db
            .prepare(
                "SELECT id, name, slug, created_at FROM workspaces WHERE org = ?1 ORDER BY name, id",
            )?
            .query_map([ORG_ID], |r| {
                Ok(OrgWorkspace {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    slug: r.get(2)?,
                    created_at: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let admission = Admission::of(&self.db, self.personal_hub)?;
        let projects = self
            .db
            .prepare(
                "SELECT id, remote, subpath, workspace, name, created_at FROM projects
                 ORDER BY remote, subpath",
            )?
            .query_map([], |r| {
                Ok(OrgProject {
                    id: r.get(0)?,
                    remote: r.get(1)?,
                    subpath: r.get(2)?,
                    workspace: r.get(3)?,
                    name: r.get(4)?,
                    created_at: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<OrgProject>>>()?
            .into_iter()
            .filter(|p| p.workspace.is_some() || admission.admits(&p.remote))
            .collect();
        let links = self
            .db
            .prepare(
                "SELECT provider, consumer, read, work FROM workspace_links
                 ORDER BY provider, consumer",
            )?
            .query_map([], |r| {
                Ok(WorkspaceLink {
                    provider: r.get(0)?,
                    consumer: r.get(1)?,
                    read: r.get(2)?,
                    work: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(OrgView {
            organization,
            namespaces: admission.namespaces(),
            workspaces,
            projects,
            links,
        })
    }

    fn resolve_projects(&mut self, remotes: &[String]) -> Result<Vec<ResolvedRemote>> {
        let personal_hub = self.personal_hub;
        let tx = self.db.transaction()?;
        let admission = Admission::of(&tx, personal_hub)?;
        let mut resolved = Vec::with_capacity(remotes.len());
        for remote in remotes {
            let project = match GitRemote::parse(remote) {
                Some(parsed) => project_of(&tx, &parsed, &admission)?,
                None => None,
            };
            resolved.push(ResolvedRemote {
                remote: remote.clone(),
                project,
            });
        }
        tx.commit()?;
        Ok(resolved)
    }
}

fn project_of(
    db: &Connection,
    remote: &GitRemote,
    admission: &Admission,
) -> Result<Option<String>> {
    let key = remote.key();
    if !admission.admits(&key) {
        return Ok(db
            .query_row(
                "SELECT id FROM projects
                 WHERE remote = ?1 AND subpath = '' AND workspace IS NOT NULL",
                [&key],
                |r| r.get(0),
            )
            .optional()?);
    }
    let name = remote.path.rsplit('/').next().unwrap_or(&remote.path);
    db.execute(
        "INSERT INTO projects (id, remote, subpath, name, created_at) VALUES (?1, ?2, '', ?3, ?4)
         ON CONFLICT (remote, subpath) DO NOTHING",
        params![format!("p-{}", &random_token()[..12]), key, name, now_ms()],
    )?;
    Ok(Some(db.query_row(
        "SELECT id FROM projects WHERE remote = ?1 AND subpath = ''",
        [&key],
        |r| r.get(0),
    )?))
}
