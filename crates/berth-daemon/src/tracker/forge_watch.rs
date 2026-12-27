use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use berth_core::merge_watch::{
    self, MergeRequestRef, MergeRequestState, Observation, PipelineRun, Seen, Thread, ThreadNote,
};
use berth_core::tracker::{TrackerKind, TrackerProject};
use berth_core::watcher::{
    BoxFuture, Emitter, EventKind, MergeRequestMerged, Returned, ReviewRequested, Source, Watcher,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::github::Github;
use crate::registry::Daemon;
use crate::store::Store;

const POLL_EVERY: Duration = Duration::from_secs(60);
pub(crate) const CONNECTOR: &str = "github";

pub(crate) struct ForgeWatcher {
    daemon: Arc<Daemon>,
}

impl ForgeWatcher {
    pub(crate) fn new(daemon: Arc<Daemon>) -> Self {
        Self { daemon }
    }
}

impl Watcher for ForgeWatcher {
    fn source(&self) -> Source {
        Source::new("forge", "")
    }

    fn run(self: Box<Self>, emit: Emitter) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            loop {
                if let Err(e) = poll_bound(&self.daemon.store, &emit).await {
                    tracing::debug!(error = %e, "watching merge requests failed");
                }
                tokio::time::sleep(POLL_EVERY).await;
            }
        })
    }
}

fn bound_projects(store: &Store) -> Result<Vec<String>> {
    let mut projects = BTreeSet::new();
    for (_, binding) in super::watcher::bindings(store)? {
        for project in std::iter::once(&binding.tracker).chain(&binding.forges) {
            if project.kind == TrackerKind::Github {
                projects.insert(project.project.clone());
            }
        }
    }
    Ok(projects.into_iter().collect())
}

async fn poll_bound(store: &Store, emit: &Emitter) -> Result<()> {
    if let Err(e) = super::forge_watch_gitlab::poll_bound(store, emit).await {
        tracing::debug!(error = %e, "watching GitLab merge requests failed");
    }
    let projects = bound_projects(store)?;
    if projects.is_empty() {
        return Ok(());
    }
    let hub = Github::dotcom(super::credentials::github_token(super::GITHUB_HOST).await?)?;
    poll(store, &projects, &hub, emit).await
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Memory {
    #[serde(default)]
    pub(super) seen: Seen,
    #[serde(default)]
    pub(super) reviews: BTreeSet<String>,
    #[serde(default)]
    pub(super) canvas: Option<CanvasMergeRequest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Turn {
    Owner,
    Ci,
    Reviewer,
    Merge,
    Factory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CanvasMergeRequest {
    pub(crate) key: String,
    pub(crate) project: String,
    pub(crate) number: u64,
    pub(crate) label: String,
    pub(crate) title: String,
    pub(crate) url: String,
    pub(crate) branch: String,
    pub(crate) issues: Vec<String>,
    pub(crate) turn: Turn,
}

const CLOSING_WORDS: [&str; 9] = [
    "close", "closes", "closed", "fix", "fixes", "fixed", "resolve", "resolves", "resolved",
];
const FACTORY_BRANCH: &str = "factory/";

pub(crate) fn linked_issues(project: &str, body: &str, branch: &str) -> Vec<String> {
    let mut found = Vec::new();
    let words: Vec<&str> = body.split_whitespace().collect();
    for pair in words.windows(2) {
        let word = pair[0]
            .trim_matches(|c: char| !c.is_ascii_alphabetic())
            .to_ascii_lowercase();
        if !CLOSING_WORDS.contains(&word.as_str()) && word != "refs" && word != "ref" {
            continue;
        }
        let target = pair[1].trim_end_matches(|c: char| !c.is_ascii_digit());
        let key = match target.split_once('#') {
            Some(("", n)) if n.parse::<u64>().is_ok() => format!("{project}#{n}"),
            Some((other, n)) if other.contains('/') && n.parse::<u64>().is_ok() => {
                format!("{other}#{n}")
            }
            _ => continue,
        };
        if !found.contains(&key) {
            found.push(key);
        }
    }
    if let Some(key) = branch
        .strip_prefix(FACTORY_BRANCH)
        .filter(|k| k.contains('#'))
    {
        if !found.iter().any(|k| k == key) {
            found.push(key.to_owned());
        }
    }
    found
}

pub(crate) fn work_item_of(branch: &str) -> Option<String> {
    branch
        .strip_prefix(FACTORY_BRANCH)
        .filter(|key| berth_core::tracker::split_issue_key(key).is_some())
        .map(str::to_owned)
}

pub(crate) fn turn_of(reviews: &[Value], conflicts: bool, failed: bool, running: bool) -> Turn {
    let mut latest: std::collections::BTreeMap<String, String> = Default::default();
    for review in reviews {
        let state = text(&review["state"]);
        if state == "APPROVED" || state == "CHANGES_REQUESTED" || state == "DISMISSED" {
            latest.insert(text(&review["user"]["login"]), state);
        }
    }
    let returned = latest.values().any(|s| s == "CHANGES_REQUESTED");
    if conflicts || failed || returned {
        Turn::Owner
    } else if running {
        Turn::Ci
    } else if latest.values().any(|s| s == "APPROVED") {
        Turn::Merge
    } else {
        Turn::Reviewer
    }
}

pub(crate) fn on_canvas(store: &Store) -> Result<Vec<CanvasMergeRequest>> {
    let conn = store.conn();
    let mut st = conn.prepare("SELECT memory FROM forge_merge_requests ORDER BY key")?;
    let rows = st
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .iter()
        .filter_map(|raw| serde_json::from_str::<Memory>(raw).ok()?.canvas)
        .collect())
}

struct Open {
    target: MergeRequestRef,
    label: String,
}

fn target_of(item: &Value) -> Option<Open> {
    let project = item["repository_url"]
        .as_str()?
        .split("/repos/")
        .nth(1)?
        .to_owned();
    let number = item["number"].as_u64()?;
    Some(Open {
        label: format!("{project}#{number}"),
        target: MergeRequestRef {
            connector: CONNECTOR.to_owned(),
            project,
            number,
        },
    })
}

fn scope(projects: &[String]) -> String {
    projects
        .iter()
        .map(|p| format!("repo:{p}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) async fn poll(
    store: &Store,
    projects: &[String],
    hub: &Github,
    emit: &Emitter,
) -> Result<()> {
    let login = hub.login().await?;
    let repos = scope(projects);
    let authored = hub
        .search_pulls(&format!("is:pr is:open author:{login} {repos}"))
        .await?;
    let mut open_now = HashSet::new();
    for item in &authored {
        let Some(open) = target_of(item) else {
            continue;
        };
        open_now.insert(open.target.key());
        if let Err(e) = watch_one(store, hub, &login, &open, emit).await {
            tracing::debug!(merge_request = %open.label, error = %e, "reading a merge request failed");
        }
    }
    for (key, project, number) in watched(store, CONNECTOR)? {
        if open_now.contains(&key) {
            continue;
        }
        let pull = hub
            .read(&format!("/repos/{project}/pulls/{number}"))
            .await?;
        if pull["merged"].as_bool() == Some(true) {
            github_delivery(store, &project, number, &login, &pull, true);
            let kind = EventKind::ForgeMergeRequestMerged(MergeRequestMerged {
                merge_request: MergeRequestRef {
                    connector: CONNECTOR.to_owned(),
                    project: project.clone(),
                    number,
                },
                label: format!("{project}#{number}"),
                source_branch: text(&pull["head"]["ref"]),
                target_branch: text(&pull["base"]["ref"]),
                work_item: work_item_of(&text(&pull["head"]["ref"])),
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
    let asked = hub
        .search_pulls(&format!("is:pr is:open review-requested:{login} {repos}"))
        .await?;
    for item in &asked {
        let Some(open) = target_of(item) else {
            continue;
        };
        let pull = hub
            .read(&format!(
                "/repos/{}/pulls/{}",
                open.target.project, open.target.number
            ))
            .await?;
        let head = text(&pull["head"]["sha"]);
        if !first_ask(store, &open.target.key(), &head)? {
            continue;
        }
        let kind = EventKind::ForgeReviewRequested(ReviewRequested {
            label: open.label.clone(),
            merge_request: open.target,
            title: text(&item["title"]),
            author: text(&item["user"]["login"]),
            url: text(&item["html_url"]),
            head,
        });
        emit.emit(
            merge_watch::event_id(&kind),
            crate::triggers::now_ms(),
            kind,
        )
        .await;
    }
    Ok(())
}

pub(super) fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn github_delivery(
    store: &Store,
    project: &str,
    number: u64,
    login: &str,
    pull: &Value,
    merged: bool,
) {
    if login.is_empty()
        || pull["number"] != number
        || pull["user"]["login"] != login
        || pull["head"]["repo"]["full_name"] != project
        || pull["base"]["repo"]["full_name"] != project
        || (!merged && pull["state"] != "open")
    {
        return;
    }
    let project = TrackerProject {
        kind: TrackerKind::Github,
        project: project.to_owned(),
        host: None,
    };
    record_delivery(
        store,
        &project,
        number,
        Branches {
            source: &pull["head"]["ref"],
            target: &pull["base"]["ref"],
            default: &pull["base"]["repo"]["default_branch"],
        },
        pull,
        merged,
    );
}

pub(super) struct Branches<'a> {
    pub(super) source: &'a Value,
    pub(super) target: &'a Value,
    pub(super) default: &'a Value,
}

pub(super) fn record_delivery(
    store: &Store,
    project: &TrackerProject,
    number: u64,
    branches: Branches<'_>,
    mr: &Value,
    merged: bool,
) {
    let (Some(key), Some(target), Some(created_at)) = (
        branches.source.as_str().and_then(work_item_of),
        branches.target.as_str(),
        mr["created_at"].as_str(),
    ) else {
        return;
    };
    let merged_at = mr["merged_at"].as_str();
    if merged != merged_at.is_some() {
        return;
    }
    let record = || -> Result<()> {
        let bindings = super::watcher::bindings(store)?;
        let mut matches = bindings.iter().filter(|(_, binding)| {
            binding.covers(project)
                && berth_core::tracker::split_issue_key(&key)
                    .is_some_and(|(tracker, n)| binding.tracker.project == tracker && n > 0)
        });
        if let (Some((workspace, _)), None) = (matches.next(), matches.next()) {
            crate::embedded_hub::observe_factory_mr(
                store,
                berth_hub::FactoryWatch {
                    workspace,
                    project,
                    number,
                    key: &key,
                    target,
                    default_branch: branches.default.as_str(),
                    created_at,
                    merged_at,
                },
            )?;
        }
        Ok(())
    };
    if let Err(e) = record() {
        tracing::debug!(error = %e, "recording a Factory merge request failed");
    }
}

async fn observe(
    store: &Store,
    hub: &Github,
    login: &str,
    open: &Open,
) -> Result<(Observation, Vec<Returned>, CanvasMergeRequest)> {
    let MergeRequestRef {
        project, number, ..
    } = &open.target;
    let pull = hub
        .read(&format!("/repos/{project}/pulls/{number}"))
        .await?;
    github_delivery(store, project, *number, login, &pull, false);
    let head = text(&pull["head"]["sha"]);
    let checks = hub
        .read(&format!(
            "/repos/{project}/commits/{head}/check-runs?per_page=100"
        ))
        .await?;
    let failed_jobs: Vec<String> = checks["check_runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|run| {
            matches!(
                run["conclusion"].as_str(),
                Some("failure" | "timed_out" | "action_required")
            )
        })
        .map(|run| text(&run["name"]))
        .collect();
    let running = checks["check_runs"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|run| run["status"] != "completed");
    let comments = hub
        .read(&format!(
            "/repos/{project}/pulls/{number}/comments?per_page=100"
        ))
        .await?;
    let threads = comments
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["in_reply_to_id"].is_null() && c["user"]["login"] != login)
        .map(|c| Thread {
            id: c["id"].to_string(),
            resolved: false,
            opener: Some(ThreadNote {
                author: text(&c["user"]["login"]),
                body: text(&c["body"]),
            }),
            path: c["path"].as_str().map(str::to_owned),
            line: c["line"].as_u64().map(|l| l as u32),
        })
        .collect();
    let reviews = hub
        .read(&format!(
            "/repos/{project}/pulls/{number}/reviews?per_page=100"
        ))
        .await?;
    let canvas = CanvasMergeRequest {
        key: open.target.key(),
        project: open.target.project.clone(),
        number: open.target.number,
        label: open.label.clone(),
        title: text(&pull["title"]),
        url: text(&pull["html_url"]),
        branch: text(&pull["head"]["ref"]),
        issues: linked_issues(project, &text(&pull["body"]), &text(&pull["head"]["ref"])),
        turn: turn_of(
            reviews.as_array().map(Vec::as_slice).unwrap_or_default(),
            pull["mergeable"].as_bool() == Some(false),
            !failed_jobs.is_empty(),
            running,
        ),
    };
    let returned = reviews
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["state"] == "CHANGES_REQUESTED")
        .map(|r| Returned {
            merge_request: open.target.clone(),
            label: open.label.clone(),
            review: r["id"].to_string(),
            author: text(&r["user"]["login"]),
            body: text(&r["body"]),
            work_item: work_item_of(&text(&pull["head"]["ref"])),
        })
        .collect();
    let observation = Observation {
        state: MergeRequestState::Open,
        label: open.label.clone(),
        source_branch: text(&pull["head"]["ref"]),
        target_branch: text(&pull["base"]["ref"]),
        conflicts: pull["mergeable"].as_bool() == Some(false),
        pipeline: Some(PipelineRun {
            failed: !failed_jobs.is_empty(),
            id: head.chars().take(12).collect(),
            failed_jobs,
        }),
        threads,
    };
    Ok((observation, returned, canvas))
}

async fn watch_one(
    store: &Store,
    hub: &Github,
    login: &str,
    open: &Open,
    emit: &Emitter,
) -> Result<()> {
    let key = open.target.key();
    let before = track(store, &key, &open.target)?;
    let (observation, returned, canvas) = observe(store, hub, login, open).await?;
    let mut events = merge_watch::observed_events(&open.target, &observation, &before.seen);
    for review in returned {
        if !before.reviews.contains(&review.review) {
            events.push(EventKind::ForgeReturned(review));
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
        reviews: before
            .reviews
            .iter()
            .cloned()
            .chain(events.iter().filter_map(|e| match e {
                EventKind::ForgeReturned(r) => Some(r.review.clone()),
                _ => None,
            }))
            .collect(),
        canvas: Some(canvas),
    };
    for kind in events {
        emit.emit(
            merge_watch::event_id(&kind),
            crate::triggers::now_ms(),
            kind,
        )
        .await;
    }
    keep(store, &key, &open.target, &next)
}

pub(super) fn track(store: &Store, key: &str, target: &MergeRequestRef) -> Result<Memory> {
    let raw: Option<String> = store
        .conn()
        .query_row(
            "SELECT memory FROM forge_merge_requests WHERE key = ?1",
            [key],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(memory) = raw.and_then(|raw| serde_json::from_str(&raw).ok()) {
        return Ok(memory);
    }
    let memory = Memory::default();
    keep(store, key, target, &memory)?;
    Ok(memory)
}

pub(super) fn keep(
    store: &Store,
    key: &str,
    target: &MergeRequestRef,
    memory: &Memory,
) -> Result<()> {
    store.conn().execute(
        "INSERT OR REPLACE INTO forge_merge_requests (key, project, number, memory)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            key,
            target.project,
            target.number as i64,
            serde_json::to_string(memory)?
        ],
    )?;
    Ok(())
}

pub(super) fn watched(store: &Store, scope: &str) -> Result<Vec<(String, String, u64)>> {
    let conn = store.conn();
    let mut st = conn.prepare(
        "SELECT key, project, number FROM forge_merge_requests WHERE instr(key, ?1 || '/') = 1",
    )?;
    let rows = st
        .query_map([scope], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub(super) fn forget(store: &Store, key: &str) -> Result<()> {
    store
        .conn()
        .execute("DELETE FROM forge_merge_requests WHERE key = ?1", [key])?;
    Ok(())
}

fn first_ask(store: &Store, key: &str, head: &str) -> Result<bool> {
    let added = store.conn().execute(
        "INSERT OR IGNORE INTO forge_review_asks (key, head) VALUES (?1, ?2)",
        params![key, head],
    )?;
    Ok(added > 0)
}
