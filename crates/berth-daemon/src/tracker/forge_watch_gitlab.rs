use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use berth_core::git_remote::GitRemote;
use berth_core::merge_watch::{
    self, MergeRequestRef, MergeRequestState, Observation, PipelineRun, Seen, Thread, ThreadNote,
};
use berth_core::tracker::{TrackerKind, TrackerProject};
use berth_core::watcher::Emitter;
use berth_core::watcher::{EventKind, MergeRequestMerged, Returned};
use serde_json::Value;

use super::forge_watch::{forget, keep, text, track, watched, work_item_of, Memory};
use super::Gitlab;
use crate::store::Store;

pub(crate) const CONNECTOR: &str = "gitlab";
const PAGE: &str = "per_page=100";

fn bound_projects(store: &Store) -> Result<Vec<TrackerProject>> {
    let mut projects = BTreeMap::new();
    for (_, binding) in super::watcher::bindings(store)? {
        for project in std::iter::once(&binding.tracker).chain(&binding.forges) {
            if project.kind == TrackerKind::Gitlab {
                projects.insert(project.to_string(), project.clone());
            }
        }
    }
    Ok(projects.into_values().collect())
}

fn checkouts(store: &Store) -> Result<Vec<PathBuf>> {
    let conn = store.conn();
    let mut st = conn.prepare("SELECT repo_path FROM projects")?;
    let rows = st
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.into_iter().map(PathBuf::from).collect())
}

async fn checkout_of(store: &Store, project: &TrackerProject) -> Option<PathBuf> {
    let host = project.bare_host()?;
    for dir in checkouts(store).ok()? {
        let Ok(remote) = crate::git::git(&dir, &["remote", "get-url", "origin"]).await else {
            continue;
        };
        if GitRemote::parse(&remote)
            .is_some_and(|found| found.host == host && found.path == project.project)
        {
            return Some(dir);
        }
    }
    None
}

pub(super) async fn poll_bound(store: &Store, emit: &Emitter) -> Result<()> {
    for project in bound_projects(store)? {
        let lab = super::gitlab_of(&project).await?;
        let returned = match checkout_of(store, &project).await {
            Some(dir) => match crate::merge_request::process_status(&dir).await {
                Ok(statuses) => statuses,
                Err(e) => {
                    tracing::debug!(project = %project, error = %e, "review_process status failed");
                    None
                }
            },
            None => None,
        };
        poll(store, &project, &lab, returned.as_ref(), emit).await?;
    }
    Ok(())
}

fn mr_path(project: &str, iid: u64) -> String {
    format!(
        "/projects/{}/merge_requests/{iid}",
        super::gitlab::encode(project)
    )
}

pub(crate) async fn poll(
    store: &Store,
    forge: &TrackerProject,
    lab: &Gitlab,
    statuses: Option<&Value>,
    emit: &Emitter,
) -> Result<()> {
    let project = forge.project.as_str();
    let login = lab.login().await?;
    let mine = lab
        .read(&format!(
            "/projects/{}/merge_requests?state=opened&author_username={login}&{PAGE}",
            super::gitlab::encode(project)
        ))
        .await?;
    let mut open_now = HashSet::new();
    let mut watch = ProjectWatch {
        forge,
        login: &login,
        lab,
        metadata: None,
    };
    for item in mine.as_array().into_iter().flatten() {
        let Some(iid) = item["iid"].as_u64() else {
            continue;
        };
        let target = MergeRequestRef {
            connector: CONNECTOR.to_owned(),
            project: project.to_owned(),
            number: iid,
        };
        open_now.insert(iid);
        let status = statuses
            .and_then(Value::as_array)
            .and_then(|all| all.iter().find(|s| s["iid"].as_u64() == Some(iid)));
        if let Err(e) = watch_one(store, &mut watch, &target, status, emit).await {
            tracing::debug!(merge_request = %target.key(), error = %e, "reading a GitLab merge request failed");
        }
    }
    for (key, watched_project, iid) in watched(store, &forge.to_string())? {
        if watched_project != project || open_now.contains(&iid) {
            continue;
        }
        let mr = lab.read(&mr_path(project, iid)).await?;
        if mr["state"] == "merged" {
            watch.delivery(store, iid, &mr, true).await;
            let branch = text(&mr["source_branch"]);
            let kind = EventKind::ForgeMergeRequestMerged(MergeRequestMerged {
                merge_request: MergeRequestRef {
                    connector: CONNECTOR.to_owned(),
                    project: project.to_owned(),
                    number: iid,
                },
                label: format!("{project}!{iid}"),
                work_item: work_item_of(&branch),
                source_branch: branch,
                target_branch: text(&mr["target_branch"]),
            });
            emit.emit(
                merge_watch::event_id(&kind),
                crate::triggers::now_ms(),
                kind,
            )
            .await;
        }
        forget(store, &key)?;
    }
    Ok(())
}

struct ProjectWatch<'a> {
    forge: &'a TrackerProject,
    login: &'a str,
    lab: &'a Gitlab,
    metadata: Option<Value>,
}

impl ProjectWatch<'_> {
    async fn delivery(&mut self, store: &Store, number: u64, mr: &Value, merged: bool) {
        if self.login.is_empty()
            || mr["iid"] != number
            || mr["author"]["username"] != self.login
            || mr["target_project_id"].as_u64().is_none()
            || mr["source_project_id"] != mr["target_project_id"]
            || (!merged && mr["state"] != "opened")
            || mr["source_branch"]
                .as_str()
                .and_then(work_item_of)
                .is_none()
            || !self
                .forge
                .api_base()
                .is_some_and(|url| url.starts_with("https://"))
        {
            return;
        }
        if self.metadata.is_none() {
            let path = format!("/projects/{}", super::gitlab::encode(&self.forge.project));
            let response = tokio::time::timeout(Duration::from_secs(2), self.lab.read(&path)).await;
            self.metadata = Some(response.ok().and_then(Result::ok).unwrap_or_default());
        }
        let Some(repo) = self.metadata.as_ref().filter(|repo| {
            repo["id"] == mr["target_project_id"]
                && repo["path_with_namespace"] == self.forge.project
        }) else {
            return;
        };
        super::forge_watch::record_delivery(
            store,
            self.forge,
            number,
            super::forge_watch::Branches {
                source: &mr["source_branch"],
                target: &mr["target_branch"],
                default: &repo["default_branch"],
            },
            mr,
            merged,
        );
    }
}

async fn observe(
    store: &Store,
    watch: &mut ProjectWatch<'_>,
    target: &MergeRequestRef,
) -> Result<Observation> {
    let lab = watch.lab;
    let path = mr_path(&target.project, target.number);
    let mr = lab.read(&path).await?;
    watch.delivery(store, target.number, &mr, false).await;
    let pipeline = &mr["head_pipeline"];
    let failed = pipeline["status"] == "failed";
    let failed_jobs = match (failed, pipeline["id"].as_u64()) {
        (true, Some(id)) => lab
            .read(&format!(
                "/projects/{}/pipelines/{id}/jobs?scope[]=failed&{PAGE}",
                super::gitlab::encode(&target.project)
            ))
            .await?
            .as_array()
            .into_iter()
            .flatten()
            .map(|job| text(&job["name"]))
            .collect(),
        _ => Vec::new(),
    };
    let discussions = lab.read(&format!("{path}/discussions?{PAGE}")).await?;
    let threads = discussions
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let first = d["notes"].as_array()?.first()?;
            if first["resolvable"] != true || first["author"]["username"] == watch.login {
                return None;
            }
            Some(Thread {
                id: text(&d["id"]),
                resolved: first["resolved"] == true,
                opener: Some(ThreadNote {
                    author: text(&first["author"]["username"]),
                    body: text(&first["body"]),
                }),
                path: first["position"]["new_path"].as_str().map(str::to_owned),
                line: first["position"]["new_line"].as_u64().map(|l| l as u32),
            })
        })
        .collect();
    Ok(Observation {
        state: MergeRequestState::Open,
        label: format!("{}!{}", target.project, target.number),
        source_branch: text(&mr["source_branch"]),
        target_branch: text(&mr["target_branch"]),
        conflicts: mr["has_conflicts"] == true,
        pipeline: pipeline["id"].as_u64().map(|id| PipelineRun {
            id: id.to_string(),
            failed,
            failed_jobs,
        }),
        threads,
    })
}

pub(crate) fn returned_of(
    target: &MergeRequestRef,
    branch: &str,
    status: Option<&Value>,
) -> Option<Returned> {
    let status = status?;
    if status["returned"] != true {
        return None;
    }
    let round = status["rounds"].as_u64().unwrap_or_default();
    Some(Returned {
        merge_request: target.clone(),
        label: format!("{}!{}", target.project, target.number),
        review: format!("round-{round}"),
        author: String::new(),
        body: text(&status["refs"]),
        work_item: work_item_of(branch),
    })
}

async fn watch_one(
    store: &Store,
    watch: &mut ProjectWatch<'_>,
    target: &MergeRequestRef,
    status: Option<&Value>,
    emit: &Emitter,
) -> Result<()> {
    let key = format!("{}/{}", watch.forge, target.number);
    let before = track(store, &key, target)?;
    let observation = observe(store, watch, target).await?;
    let mut events = merge_watch::observed_events(target, &observation, &before.seen);
    let mut reviews: BTreeSet<String> = before.reviews.clone();
    if let Some(returned) = returned_of(target, &observation.source_branch, status) {
        if reviews.insert(returned.review.clone()) {
            events.push(EventKind::ForgeReturned(returned));
        }
    }
    let next = Memory {
        seen: Seen {
            failed_pipeline: observation
                .pipeline
                .as_ref()
                .filter(|run| run.failed)
                .map(|run| run.id.clone()),
            threads: observation.threads.iter().map(|t| t.id.clone()).collect(),
            conflicts: observation.conflicts,
            last_wake: None,
        },
        reviews,
        canvas: None,
    };
    for kind in events {
        emit.emit(
            merge_watch::event_id(&kind),
            crate::triggers::now_ms(),
            kind,
        )
        .await;
    }
    keep(store, &key, target, &next)
}
