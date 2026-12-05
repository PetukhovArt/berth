use crate::admin::{record, AuditAction};
use crate::org::{workspace_exists, ORG_ID};
use crate::rights::{authorize, Member, Need, Permission, Refusal};
use crate::server::{Reply, Shared};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use path::{area, commit_folder, PermissionArea};
use policy::{decide, Changed, RefMove, RefUpdate, StoreWriter, FILE_MODE};
use repo::{Signature, MAIN};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;

mod definition;
pub mod hook;
mod path;
mod policy;
mod repo;
pub(crate) mod smart_http;

pub(crate) use repo::HubStore;
pub use repo::StoreEntry;

pub const STORE_FILE_MAX: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreChange {
    pub path: String,
    #[serde(default)]
    pub content: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreCommitted {
    pub commit: String,
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreFile {
    pub path: String,
    pub blob: String,
    pub commit: String,
    pub content: String,
}

fn reader(s: &Shared, headers: &HeaderMap) -> Result<Member, Refusal> {
    let store = s.store.lock().unwrap();
    authorize(&store, headers, Permission::StoreRead)?.into_member()
}

pub(crate) async fn view(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    reader(&s, &headers)?;
    let git = s.hub_store.ready().await?.to_string();
    let head = s.hub_store.head().await.map_err(Refusal::Internal)?;
    Ok(Json(json!({
        "org": ORG_ID,
        "head": head,
        "git": git,
        "clone_path": smart_http::CLONE_PATH,
    })))
}

#[derive(Deserialize)]
pub(crate) struct TreeQuery {
    #[serde(default)]
    prefix: String,
    #[serde(default)]
    at: Option<String>,
}

pub(crate) async fn tree(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<TreeQuery>,
) -> Reply {
    reader(&s, &headers)?;
    s.hub_store.ready().await?;
    let Some(commit) = s.hub_store.resolve(q.at.as_deref()).await? else {
        return Ok(Json(json!([])));
    };
    let entries: Vec<StoreEntry> = s
        .hub_store
        .list(&commit)
        .await
        .map_err(Refusal::Internal)?
        .into_iter()
        .filter(|e| e.path.starts_with(&q.prefix))
        .collect();
    Ok(Json(json!(entries)))
}

#[derive(Deserialize)]
pub(crate) struct FileQuery {
    path: String,
    #[serde(default)]
    at: Option<String>,
}

pub(crate) async fn file(
    State(s): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<FileQuery>,
) -> Reply {
    reader(&s, &headers)?;
    s.hub_store.ready().await?;
    let missing = || Refusal::NotFound(format!("no file `{}` in the Hub Store", q.path));
    let commit = s
        .hub_store
        .resolve(q.at.as_deref())
        .await?
        .ok_or_else(missing)?;
    let entry = s
        .hub_store
        .list(&commit)
        .await
        .map_err(Refusal::Internal)?
        .into_iter()
        .find(|e| e.path == q.path)
        .ok_or_else(missing)?;
    let bytes = s
        .hub_store
        .blob(&entry.blob)
        .await
        .map_err(Refusal::Internal)?;
    let content = String::from_utf8(bytes).map_err(|_| {
        Refusal::Invalid(format!(
            "`{}` is not UTF-8 text: clone the Hub Store to read it",
            q.path
        ))
    })?;
    Ok(Json(json!(StoreFile {
        path: entry.path,
        blob: entry.blob,
        commit,
        content,
    })))
}

#[derive(Deserialize)]
pub(crate) struct CommitBody {
    changes: Vec<StoreChange>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    as_agent: Option<String>,
}

pub(crate) async fn commit(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<CommitBody>,
) -> Reply {
    let by = {
        let store = s.store.lock().unwrap();
        let by = authorize(&store, &headers, Need::Signed)?.into_member()?;
        checked_changes(&store, &by, b.as_agent.as_deref(), &b.changes)?;
        by
    };
    s.hub_store.ready().await?;
    let changes: Vec<(String, Option<String>)> = b
        .changes
        .iter()
        .map(|c| (c.path.clone(), c.content.clone()))
        .collect();
    let message = commit_message(b.message.as_deref(), &b.changes, &by);
    let landed = s
        .hub_store
        .commit(&signature(&by), &changes, b.base.as_deref(), &message)
        .await?;
    if landed.changed {
        let store = s.store.lock().unwrap();
        record(
            &store.db,
            (&by.id, &by.name),
            AuditAction::StoreCommitted,
            MAIN,
            json!({
                "before": landed.before,
                "after": landed.commit,
                "paths": b.changes.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
            }),
        )
        .map_err(Refusal::Internal)?;
    }
    Ok(Json(json!(StoreCommitted {
        commit: landed.commit,
        branch: "main".into(),
    })))
}

fn checked_changes(
    store: &crate::store::Store,
    by: &Member,
    as_agent: Option<&str>,
    changes: &[StoreChange],
) -> Result<(), (StatusCode, String)> {
    if changes.is_empty() {
        return Err(Refusal::Invalid("a commit needs at least one change".into()).into());
    }
    let mut seen = BTreeSet::new();
    for change in changes {
        let path = change.path.as_str();
        if !seen.insert(path) {
            return Err(Refusal::Invalid(format!("`{path}` is changed twice")).into());
        }
    }
    decide(
        &StoreWriter::of(by, as_agent),
        &[RefUpdate {
            name: MAIN.into(),
            moved: RefMove::FastForward,
            changes: changes
                .iter()
                .map(|c| Changed {
                    path: c.path.clone(),
                    new_mode: c.content.as_ref().map(|_| FILE_MODE.to_string()),
                })
                .collect(),
        }],
    )?;
    for change in changes {
        let path = change.path.as_str();
        let area = area(path)?;
        if let PermissionArea::Workspace(id) = area {
            workspace_exists(&store.db, id)?;
        }
        if let Some(text) = &change.content {
            if text.len() > STORE_FILE_MAX {
                return Err(Refusal::Invalid(format!(
                    "`{path}` is over {} KB, the most a commit takes for one file",
                    STORE_FILE_MAX / 1024
                ))
                .into());
            }
            if text.contains('\0') {
                return Err(Refusal::Invalid(format!(
                    "`{path}` is binary: a commit takes text files only"
                ))
                .into());
            }
            definition::checked(path, &area, text)?;
        }
    }
    Ok(())
}

fn commit_message(given: Option<&str>, changes: &[StoreChange], by: &Member) -> String {
    let subject = match given.map(str::trim).filter(|m| !m.is_empty()) {
        Some(given) => given.to_string(),
        None => match changes {
            [one] => format!("{}: save {}", commit_folder(&one.path), one.path),
            many => format!("save {} files", many.len()),
        },
    };
    format!("{subject}\n\nBerth-Member: {}\n", by.id)
}

fn signature(by: &Member) -> Signature {
    let name: String = by
        .name
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>') || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let name = name.trim();
    Signature {
        name: if name.is_empty() {
            by.id.clone()
        } else {
            name.to_string()
        },
        email: format!("{}@hub.berth", by.id),
    }
}
