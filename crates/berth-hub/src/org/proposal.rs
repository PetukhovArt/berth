use super::change::apply_change;
use super::{OrgChange, OrgView};
use crate::rights::{authorize, Need, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, random_token, Store};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProposalStatus {
    Open,
    Applied,
    #[serde(other)]
    Unknown,
}

impl ProposalStatus {
    fn column(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Applied => "applied",
            Self::Unknown => "unknown",
        }
    }

    fn parse(column: &str) -> Self {
        match column {
            "open" => Self::Open,
            "applied" => Self::Applied,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgProposal {
    pub id: String,
    pub author: String,
    pub created_at: i64,
    pub status: ProposalStatus,
    pub changes: Vec<OrgChange>,
}

pub fn from_forge_groups(org: &OrgView) -> Vec<OrgChange> {
    let mut groups: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    for project in org.projects.iter().filter(|p| p.workspace.is_none()) {
        let Some((group, _repo)) = project.remote.rsplit_once('/') else {
            continue;
        };
        let Some((_host, path)) = group.split_once('/') else {
            continue;
        };
        let slug = slug_of(path);
        if slug.is_empty() {
            continue;
        }
        groups
            .entry(slug)
            .or_insert_with(|| (path.to_string(), Vec::new()))
            .1
            .push(project.id.clone());
    }
    let mut changes = Vec::new();
    for (slug, (name, projects)) in groups {
        if !org.workspaces.iter().any(|w| w.slug == slug) {
            changes.push(OrgChange::SaveWorkspace {
                id: None,
                name,
                slug: slug.clone(),
            });
        }
        changes.extend(
            projects
                .into_iter()
                .map(|project| OrgChange::AssignProject {
                    project,
                    workspace: Some(slug.clone()),
                }),
        );
    }
    changes
}

pub fn slug_of(path: &str) -> String {
    let mut slug = String::new();
    for c in path.chars().map(|c| c.to_ascii_lowercase()) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_end_matches('-').to_string()
}

#[derive(Deserialize)]
pub(crate) struct ProposeBody {
    changes: Vec<OrgChange>,
}

#[derive(Deserialize)]
pub(crate) struct ApplyBody {
    id: String,
    #[serde(default)]
    changes: Option<Vec<OrgChange>>,
}

pub(crate) async fn list(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let store = s.store.lock().unwrap();
    authorize(&store, &headers, Need::Signed)?.into_member()?;
    let proposals = store.org_proposals()?;
    Ok(Json(json!(proposals)))
}

pub(crate) async fn propose(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<ProposeBody>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let author = authorize(&store, &headers, Need::Signed)?.into_member()?;
    let proposal = store.propose_org(&author.id, b.changes)?;
    Ok(Json(json!(proposal)))
}

pub(crate) async fn apply(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(b): Json<ApplyBody>,
) -> Reply {
    let mut store = s.store.lock().unwrap();
    let who = authorize(&store, &headers, Permission::WorkspacesManage)?;
    store.apply_proposal(who.actor(), &b.id, b.changes)?;
    let view = store.org_view().map_err(Refusal::Internal)?;
    Ok(Json(json!(view)))
}

fn not_empty(changes: &[OrgChange]) -> Result<(), Refusal> {
    if changes.is_empty() {
        return Err(Refusal::Invalid(
            "a proposal holds at least one change".into(),
        ));
    }
    Ok(())
}

fn map_json(changes: &[OrgChange]) -> Result<String, Refusal> {
    serde_json::to_string(changes).map_err(|e| Refusal::Internal(e.into()))
}

impl Store {
    fn org_proposals(&self) -> Result<Vec<OrgProposal>, Refusal> {
        let rows = self
            .db
            .prepare(
                "SELECT id, author, created_at, status, map FROM org_proposals
                 ORDER BY created_at DESC, id",
            )?
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(
                |(id, author, created_at, status, map)| -> Result<_, Refusal> {
                    Ok(OrgProposal {
                        id,
                        author,
                        created_at,
                        status: ProposalStatus::parse(&status),
                        changes: serde_json::from_str(&map)
                            .map_err(|e| Refusal::Internal(e.into()))?,
                    })
                },
            )
            .collect()
    }

    fn propose_org(&self, author: &str, changes: Vec<OrgChange>) -> Result<OrgProposal, Refusal> {
        not_empty(&changes)?;
        let proposal = OrgProposal {
            id: format!("op-{}", &random_token()[..12]),
            author: author.to_string(),
            created_at: now_ms(),
            status: ProposalStatus::Open,
            changes,
        };
        self.db.execute(
            "INSERT INTO org_proposals (id, author, created_at, map, status)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                proposal.id,
                proposal.author,
                proposal.created_at,
                map_json(&proposal.changes)?,
                proposal.status.column()
            ],
        )?;
        Ok(proposal)
    }

    fn apply_proposal(
        &mut self,
        actor: (&str, &str),
        id: &str,
        edited: Option<Vec<OrgChange>>,
    ) -> Result<(), Refusal> {
        let tx = self.db.transaction()?;
        let (status, map): (String, String) = tx
            .query_row(
                "SELECT status, map FROM org_proposals WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| Refusal::NotFound(format!("no proposal `{id}`")))?;
        if ProposalStatus::parse(&status) != ProposalStatus::Open {
            return Err(Refusal::Conflict(format!(
                "the proposal `{id}` was already applied"
            )));
        }
        let changes = match edited {
            Some(changes) => changes,
            None => serde_json::from_str(&map).map_err(|e| Refusal::Internal(e.into()))?,
        };
        not_empty(&changes)?;
        for change in changes.iter().cloned() {
            apply_change(&tx, actor, change)?;
        }
        tx.execute(
            "UPDATE org_proposals SET map = ?1, status = ?2 WHERE id = ?3",
            params![map_json(&changes)?, ProposalStatus::Applied.column(), id],
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::org::{OrgProject, OrgWorkspace, Organization};

    fn project(id: &str, remote: &str, workspace: Option<&str>) -> OrgProject {
        OrgProject {
            id: id.into(),
            remote: remote.into(),
            subpath: String::new(),
            workspace: workspace.map(Into::into),
            name: id.into(),
            created_at: 0,
        }
    }

    #[test]
    fn forge_groups_become_workspaces_of_the_projects_in_no_workspace() {
        let org = OrgView {
            organization: Organization {
                id: "org".into(),
                name: "Organization".into(),
                created_at: 0,
            },
            namespaces: Vec::new(),
            workspaces: vec![OrgWorkspace {
                id: "w-1".into(),
                name: "Billing".into(),
                slug: "acme-billing".into(),
                created_at: 0,
            }],
            projects: vec![
                project("p-1", "gitlab.example.com/acme/shop/api", None),
                project("p-2", "gitlab.example.com/acme/shop/web", None),
                project("p-3", "gitlab.example.com/acme/billing/core", None),
                project("p-4", "gitlab.example.com/acme/billing/old", Some("w-1")),
                project("p-5", "gitlab.example.com/lonely", None),
            ],
            links: Vec::new(),
        };
        let assign = |project: &str, slug: &str| OrgChange::AssignProject {
            project: project.into(),
            workspace: Some(slug.into()),
        };
        assert_eq!(
            from_forge_groups(&org),
            vec![
                assign("p-3", "acme-billing"),
                OrgChange::SaveWorkspace {
                    id: None,
                    name: "acme/shop".into(),
                    slug: "acme-shop".into(),
                },
                assign("p-1", "acme-shop"),
                assign("p-2", "acme-shop"),
            ]
        );
    }
}
