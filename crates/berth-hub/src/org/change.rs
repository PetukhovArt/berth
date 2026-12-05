use crate::admin::{record, AuditAction};
use crate::rights::{authorize, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, random_token, Store};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrgChange {
    SaveWorkspace {
        id: Option<String>,
        name: String,
        slug: String,
    },
    AssignProject {
        project: String,
        workspace: Option<String>,
    },
    Link {
        provider: String,
        consumer: String,
        #[serde(default)]
        read: bool,
        #[serde(default)]
        work: bool,
    },
    Unlink {
        provider: String,
        consumer: String,
    },
    RemoveWorkspace {
        id: String,
    },
    ClaimNamespace {
        namespace: String,
    },
    ReleaseNamespace {
        namespace: String,
    },
}

pub fn reach(db: &Connection, provider: &str) -> rusqlite::Result<Vec<String>> {
    db.prepare("SELECT consumer FROM workspace_links WHERE provider = ?1 ORDER BY consumer")?
        .query_map([provider], |r| r.get(0))?
        .collect()
}

pub(crate) async fn change(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(change): Json<OrgChange>,
) -> Reply {
    let mut store = s.store.lock().unwrap();
    let who = authorize(&store, &headers, Permission::WorkspacesManage)?;
    store.apply_org(who.actor(), change)?;
    let view = store.org_view().map_err(Refusal::Internal)?;
    Ok(Json(json!(view)))
}

type Link = (bool, bool);

impl Store {
    fn apply_org(&mut self, actor: (&str, &str), change: OrgChange) -> Result<(), Refusal> {
        let tx = self.db.transaction()?;
        apply_change(&tx, actor, change)?;
        tx.commit()?;
        Ok(())
    }
}

pub(super) fn apply_change(
    db: &Connection,
    actor: (&str, &str),
    change: OrgChange,
) -> Result<(), Refusal> {
    match change {
        OrgChange::SaveWorkspace { id, name, slug } => {
            save_workspace(db, actor, id, name.trim(), slug.trim())
        }
        OrgChange::AssignProject { project, workspace } => {
            assign_project(db, actor, &project, workspace)
        }
        OrgChange::Link {
            provider,
            consumer,
            read,
            work,
        } => link(db, actor, &provider, &consumer, (read, work)),
        OrgChange::Unlink { provider, consumer } => unlink(db, actor, &provider, &consumer),
        OrgChange::RemoveWorkspace { id } => remove_workspace(db, actor, &id),
        OrgChange::ClaimNamespace { namespace } => super::namespace::claim(db, actor, &namespace),
        OrgChange::ReleaseNamespace { namespace } => {
            super::namespace::release(db, actor, &namespace)
        }
    }
}

fn save_workspace(
    db: &Connection,
    actor: (&str, &str),
    id: Option<String>,
    name: &str,
    slug: &str,
) -> Result<(), Refusal> {
    if name.is_empty() {
        return Err(Refusal::Invalid("a Workspace needs a name".into()));
    }
    if slug.is_empty()
        || !slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(Refusal::Invalid(
            "a Workspace slug is lowercase letters, digits and `-`".into(),
        ));
    }
    let before = match &id {
        Some(id) => Some(
            db.query_row(
                "SELECT name, slug FROM workspaces WHERE id = ?1",
                [id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .ok_or_else(|| Refusal::NotFound(format!("no Workspace `{id}`")))?,
        ),
        None => None,
    };
    let id = id.unwrap_or_else(|| format!("w-{}", &random_token()[..12]));
    let taken: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM workspaces WHERE slug = ?1 AND id <> ?2)",
        params![slug, id],
        |r| r.get(0),
    )?;
    if taken {
        return Err(Refusal::Conflict(format!(
            "another Workspace has the slug `{slug}`"
        )));
    }
    if before
        .as_ref()
        .is_some_and(|(n, s)| n.as_str() == name && s.as_str() == slug)
    {
        return Ok(());
    }
    db.execute(
        "INSERT INTO workspaces (id, name, slug, created_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, slug = excluded.slug",
        params![id, name, slug, now_ms()],
    )?;
    record(
        db,
        actor,
        AuditAction::WorkspaceSaved,
        &id,
        json!({
            "before": before.map(|(name, slug)| json!({ "name": name, "slug": slug })),
            "after": { "name": name, "slug": slug },
        }),
    )?;
    Ok(())
}

fn assign_project(
    db: &Connection,
    actor: (&str, &str),
    project: &str,
    workspace: Option<String>,
) -> Result<(), Refusal> {
    let before: Option<String> = db
        .query_row(
            "SELECT workspace FROM projects WHERE id = ?1",
            [project],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| Refusal::NotFound(format!("no Project `{project}`")))?;
    let workspace = workspace.map(|w| workspace_id(db, &w)).transpose()?;
    if before == workspace {
        return Ok(());
    }
    db.execute(
        "UPDATE projects SET workspace = ?1 WHERE id = ?2",
        params![workspace, project],
    )?;
    record(
        db,
        actor,
        AuditAction::ProjectAssigned,
        project,
        json!({ "before": { "workspace": before }, "after": { "workspace": workspace } }),
    )?;
    Ok(())
}

fn link(
    db: &Connection,
    actor: (&str, &str),
    provider: &str,
    consumer: &str,
    after: Link,
) -> Result<(), Refusal> {
    let provider = &workspace_id(db, provider)?;
    let consumer = &workspace_id(db, consumer)?;
    if provider == consumer {
        return Err(Refusal::Invalid("a Workspace cannot link to itself".into()));
    }
    let before = link_of(db, provider, consumer)?;
    if before == Some(after) {
        return Ok(());
    }
    db.execute(
        "INSERT INTO workspace_links (provider, consumer, read, work) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (provider, consumer) DO UPDATE SET read = excluded.read, work = excluded.work",
        params![provider, consumer, after.0, after.1],
    )?;
    record(
        db,
        actor,
        AuditAction::WorkspaceLinked,
        &link_target(provider, consumer),
        json!({ "before": before.map(link_state), "after": link_state(after) }),
    )?;
    Ok(())
}

fn unlink(
    db: &Connection,
    actor: (&str, &str),
    provider: &str,
    consumer: &str,
) -> Result<(), Refusal> {
    let provider = &workspace_id(db, provider)?;
    let consumer = &workspace_id(db, consumer)?;
    let before =
        link_of(db, provider, consumer)?.ok_or_else(|| Refusal::NotFound("no such link".into()))?;
    db.execute(
        "DELETE FROM workspace_links WHERE provider = ?1 AND consumer = ?2",
        params![provider, consumer],
    )?;
    record(
        db,
        actor,
        AuditAction::WorkspaceUnlinked,
        &link_target(provider, consumer),
        json!({ "before": link_state(before), "after": null }),
    )?;
    Ok(())
}

fn remove_workspace(db: &Connection, actor: (&str, &str), key: &str) -> Result<(), Refusal> {
    let id = workspace_id(db, key)?;
    let scoped: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM rules WHERE scope = ?1)",
        [format!("workspace:{id}")],
        |r| r.get(0),
    )?;
    if scoped {
        return Err(Refusal::Conflict(format!(
            "rules are scoped to the Workspace `{id}`: delete them first"
        )));
    }
    let (name, slug): (String, String) = db.query_row(
        "SELECT name, slug FROM workspaces WHERE id = ?1",
        [&id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let projects: Vec<String> = db
        .prepare("SELECT id FROM projects WHERE workspace = ?1 ORDER BY id")?
        .query_map([&id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    db.execute(
        "UPDATE projects SET workspace = NULL WHERE workspace = ?1",
        [&id],
    )?;
    let links = db.execute(
        "DELETE FROM workspace_links WHERE provider = ?1 OR consumer = ?1",
        [&id],
    )?;
    db.execute("DELETE FROM workspaces WHERE id = ?1", [&id])?;
    record(
        db,
        actor,
        AuditAction::WorkspaceRemoved,
        &id,
        json!({
            "before": { "name": name, "slug": slug, "projects": projects, "links": links },
            "after": null,
        }),
    )?;
    Ok(())
}

pub(crate) fn workspace_exists(db: &Connection, id: &str) -> Result<(), Refusal> {
    let found: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM workspaces WHERE id = ?1)",
        [id],
        |r| r.get(0),
    )?;
    if found {
        Ok(())
    } else {
        Err(Refusal::NotFound(format!("no Workspace `{id}`")))
    }
}

fn workspace_id(db: &Connection, key: &str) -> Result<String, Refusal> {
    db.query_row(
        "SELECT id FROM workspaces WHERE id = ?1 OR slug = ?1 ORDER BY id = ?1 DESC LIMIT 1",
        [key],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| Refusal::NotFound(format!("no Workspace `{key}`")))
}

fn link_of(db: &Connection, provider: &str, consumer: &str) -> rusqlite::Result<Option<Link>> {
    db.query_row(
        "SELECT read, work FROM workspace_links WHERE provider = ?1 AND consumer = ?2",
        params![provider, consumer],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

fn link_state((read, work): Link) -> serde_json::Value {
    json!({ "read": read, "work": work })
}

fn link_target(provider: &str, consumer: &str) -> String {
    format!("{provider}->{consumer}")
}
