use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use berth_core::tracker::{TrackerBinding, TrackerComment};
use berth_core::watcher::{BoxFuture, Emitter, EventKind, Source, TrackerChange, Watcher};
use rusqlite::{params, OptionalExtension};

use super::github::Seen;
use super::Driver;
use crate::registry::Daemon;
use crate::store::Store;

const POLL_EVERY: Duration = Duration::from_secs(60);

pub(crate) struct TrackerWatcher {
    daemon: Arc<Daemon>,
}

impl TrackerWatcher {
    pub(crate) fn new(daemon: Arc<Daemon>) -> Self {
        Self { daemon }
    }
}

impl Watcher for TrackerWatcher {
    fn source(&self) -> Source {
        Source::new("tracker", "")
    }

    fn run(self: Box<Self>, emit: Emitter) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            loop {
                for (workspace, binding) in bindings(&self.daemon.store).unwrap_or_default() {
                    let store = &self.daemon.store;
                    let polled = match super::driver(&binding).await {
                        Ok(hub) => match poll(store, &workspace, &binding, &hub, &emit).await {
                            Ok(()) => {
                                let items = work_items(&binding).await;
                                super::mirror::reconcile(store, &workspace, &binding, &hub, &items)
                                    .await
                            }
                            Err(e) => Err(e),
                        },
                        Err(e) => Err(e),
                    };
                    if let Err(e) = polled {
                        tracing::debug!(workspace, error = %e, "polling the bound tracker failed");
                    }
                    if let Err(e) =
                        crate::messenger::cards::notify(&self.daemon, &workspace, &binding).await
                    {
                        tracing::debug!(workspace, error = %e, "sending cards to the messenger failed");
                    }
                }
                tokio::time::sleep(POLL_EVERY).await;
            }
        })
    }
}

async fn work_items(binding: &TrackerBinding) -> Vec<berth_hub::WorkItemView> {
    if !binding.mirror.labels && !binding.mirror.comments {
        return Vec::new();
    }
    let hubs = crate::rule_hubs::RuleHubs::now();
    let mut items = Vec::new();
    for (hub_key, hub) in hubs.reachable() {
        match hub.work_items().await {
            Ok(found) => items.extend(found),
            Err(e) => tracing::debug!(hub = hub_key, error = %e, "reading Work Items failed"),
        }
    }
    items
}

pub(crate) fn bindings(store: &Store) -> Result<Vec<(String, TrackerBinding)>> {
    let conn = store.conn();
    let mut rows = Vec::new();
    {
        let mut st = conn.prepare("SELECT workspace_id, binding FROM workspace_trackers")?;
        let found = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.extend(found);
    }
    {
        let mut st = conn.prepare(
            "SELECT workspace_id, binding FROM project_trackers ORDER BY workspace_id, project_name",
        )?;
        let found = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.extend(found);
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (workspace, raw) in rows {
        let Ok(binding) = serde_json::from_str::<TrackerBinding>(&raw) else {
            continue;
        };
        if seen.insert((workspace.clone(), binding.tracker.to_string())) {
            out.push((workspace, binding));
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    taken: bool,
    state: String,
    labeled: bool,
    body: String,
    comments: u64,
    updated_at: String,
}

fn fingerprint(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}")
}

fn snapshot_of(seen: &Seen, label: &str, taken: bool, own_comments: u64) -> Snapshot {
    Snapshot {
        taken,
        state: seen.issue.state.clone(),
        labeled: seen.issue.labels.iter().any(|l| l == label),
        body: fingerprint(&seen.issue.body),
        comments: seen.comments.saturating_sub(own_comments),
        updated_at: seen.updated_at.clone(),
    }
}

fn stored(store: &Store, workspace: &str, key: &str) -> Result<Option<Snapshot>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT taken, state, labeled, body_hash, comments, updated_at FROM tracker_issues
             WHERE workspace_id = ?1 AND key = ?2",
            params![workspace, key],
            |r| {
                Ok(Snapshot {
                    taken: r.get(0)?,
                    state: r.get(1)?,
                    labeled: r.get(2)?,
                    body: r.get(3)?,
                    comments: r.get::<_, i64>(4)? as u64,
                    updated_at: r.get(5)?,
                })
            },
        )
        .optional()?)
}

fn keep(
    store: &Store,
    workspace: &str,
    key: &str,
    snap: &Snapshot,
    updated_at: &str,
) -> Result<()> {
    store.conn().execute(
        "INSERT OR REPLACE INTO tracker_issues
           (workspace_id, key, taken, state, labeled, body_hash, comments, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            workspace,
            key,
            snap.taken,
            snap.state,
            snap.labeled,
            snap.body,
            snap.comments as i64,
            updated_at
        ],
    )?;
    Ok(())
}

pub(super) fn since(
    store: &Store,
    workspace: &str,
    binding: &TrackerBinding,
) -> Result<Option<String>> {
    let tracker_key = binding.tracker.to_string();
    let found: Option<String> = store
        .conn()
        .query_row(
            "SELECT since FROM tracker_binding_polls WHERE workspace_id = ?1 AND tracker_key = ?2",
            params![workspace, tracker_key],
            |r| r.get(0),
        )
        .optional()?;
    if found.is_some() {
        return Ok(found);
    }
    let matches_workspace_default =
        super::binding(store, workspace)?.is_some_and(|default| default.tracker == binding.tracker);
    if !matches_workspace_default {
        return Ok(None);
    }
    Ok(store
        .conn()
        .query_row(
            "SELECT since FROM tracker_polls WHERE workspace_id = ?1",
            [workspace],
            |r| r.get(0),
        )
        .optional()?)
}

fn set_since(store: &Store, workspace: &str, binding: &TrackerBinding, at: &str) -> Result<()> {
    let tracker_key = binding.tracker.to_string();
    store.conn().execute(
        "INSERT INTO tracker_binding_polls (workspace_id, tracker_key, since) VALUES (?1, ?2, ?3)
         ON CONFLICT (workspace_id, tracker_key) DO UPDATE SET since = MAX(since, ?3)",
        params![workspace, tracker_key, at],
    )?;
    Ok(())
}

enum Change {
    Taken,
    Offered,
    Closed,
    Released,
    Edited,
    Commented,
}

fn changes(before: &Snapshot, now: &Snapshot) -> Vec<Change> {
    let mut found = Vec::new();
    if before.state != "closed" && now.state == "closed" {
        found.push(Change::Closed);
    }
    if before.labeled && !now.labeled {
        found.push(Change::Released);
    }
    if before.body != now.body {
        found.push(Change::Edited);
    }
    if now.comments > before.comments {
        found.push(Change::Commented);
    }
    found
}

struct Said {
    actor: Option<String>,
    comment: Option<TrackerComment>,
    allowed: bool,
}

async fn emit_change(emit: &Emitter, workspace: &str, seen: &Seen, change: Change, said: Said) {
    let payload = TrackerChange {
        workspace: workspace.to_owned(),
        issue: seen.issue.clone(),
        actor: said.actor,
        comment: said.comment,
        allowed: said.allowed,
    };
    let kind = match change {
        Change::Taken => EventKind::TrackerIssueTaken(payload),
        Change::Offered => EventKind::TrackerIssueOffered(payload),
        Change::Closed => EventKind::TrackerIssueClosed(payload),
        Change::Released => EventKind::TrackerIssueReleased(payload),
        Change::Edited => EventKind::TrackerIssueEdited(payload),
        Change::Commented => EventKind::TrackerIssueCommented(payload),
    };
    let id = format!("{}:{}@{}", seen.issue.key, kind.name(), seen.updated_at);
    emit.emit(id, crate::triggers::now_ms(), kind).await;
}

async fn counts(
    binding: &TrackerBinding,
    hub: &Driver,
    owner: &mut Option<String>,
    login: Option<&str>,
) -> Result<bool> {
    let Some(login) = login else {
        return Ok(false);
    };
    if !binding.allow.is_empty() {
        return Ok(binding.allow.iter().any(|a| a == login));
    }
    if owner.is_none() {
        *owner = Some(hub.login().await?);
    }
    Ok(owner.as_deref() == Some(login))
}

pub(crate) async fn take(
    store: &Store,
    workspace: &str,
    binding: &TrackerBinding,
    hub: &Driver,
    emit: &Emitter,
    key: &str,
) -> Result<(bool, String)> {
    let (project, number) = super::key_of(binding, key)?;
    if project != binding.tracker {
        anyhow::bail!(
            "`{key}` is not in {}, the tracker the factory reads",
            binding.tracker
        );
    }
    let seen = hub.seen_issue(&project.project, number).await?;
    let key = seen.issue.key.clone();
    if stored(store, workspace, &key)?.is_some_and(|s| s.taken) {
        return Ok((false, key));
    }
    let own = super::mirror::own_comment_count(store, workspace, &key)?;
    let now = snapshot_of(&seen, binding.intake_label(), true, own);
    let actor = Some(hub.login().await?);
    let said = Said {
        actor,
        comment: None,
        allowed: true,
    };
    emit_change(emit, workspace, &seen, Change::Taken, said).await;
    keep(store, workspace, &key, &now, &seen.updated_at)?;
    if since(store, workspace, binding)?.is_none() {
        set_since(store, workspace, binding, &seen.updated_at)?;
    }
    Ok((true, key))
}

pub(crate) async fn poll(
    store: &Store,
    workspace: &str,
    binding: &TrackerBinding,
    hub: &Driver,
    emit: &Emitter,
) -> Result<()> {
    let label = binding.intake_label();
    let project = &binding.tracker.project;
    let mut owner: Option<String> = None;
    let mut newest: Option<String> = None;
    let mut handed = hub.labeled(project, label).await?;
    if let Some(since) = since(store, workspace, binding)? {
        handed.extend(hub.changed_since(project, &since).await?);
    }
    let mut done = std::collections::HashSet::new();
    for seen in handed {
        if !done.insert(seen.issue.key.clone()) {
            continue;
        }
        if newest.as_deref() < Some(seen.updated_at.as_str()) {
            newest = Some(seen.updated_at.clone());
        }
        let before = stored(store, workspace, &seen.issue.key)?;
        let labeled_now = seen.issue.labels.iter().any(|l| l == label);
        let newly_handed = labeled_now && before.as_ref().is_none_or(|b| !b.labeled);
        let mut taken = before.as_ref().is_some_and(|b| b.taken);
        let mut events = Vec::new();
        let mut actor = None;
        let number: Option<u64> =
            berth_core::tracker::split_issue_key(&seen.issue.key).map(|(_, n)| n);
        let changed_while_labeled = labeled_now
            && before
                .as_ref()
                .is_some_and(|b| b.labeled && b.updated_at < seen.updated_at);
        let labeling = match number {
            Some(number) if newly_handed || changed_while_labeled => {
                hub.labeler(project, number, label).await?
            }
            _ => None,
        };
        let handed_again = changed_while_labeled
            && labeling
                .as_ref()
                .zip(before.as_ref())
                .is_some_and(|(l, b)| b.updated_at < l.at);
        if newly_handed || handed_again {
            if let Some(number) = number {
                if !hub
                    .open_blockers(project, number, &seen.issue.body)
                    .await?
                    .is_empty()
                {
                    continue;
                }
            }
            actor = labeling.and_then(|l| l.actor);
            let allowed = counts(binding, hub, &mut owner, actor.as_deref()).await?;
            taken = allowed;
            events.push(if allowed {
                Change::Taken
            } else {
                Change::Offered
            });
        }
        let own = super::mirror::own_comment_count(store, workspace, &seen.issue.key)?;
        let now = snapshot_of(&seen, label, taken, own);
        match &before {
            Some(before) => events.extend(changes(before, &now)),
            None if !labeled_now => continue,
            None => {}
        }
        for change in events {
            let said = match (&change, number) {
                (Change::Commented, Some(number)) => {
                    let comment = hub
                        .issue(project, number)
                        .await?
                        .comments
                        .into_iter()
                        .rev()
                        .find(|c| !super::mirror::is_signed(&c.body));
                    let author = comment.as_ref().map(|c| c.author.clone());
                    let allowed = counts(binding, hub, &mut owner, author.as_deref()).await?;
                    Said {
                        actor: author,
                        comment,
                        allowed,
                    }
                }
                _ => Said {
                    actor: actor.clone(),
                    comment: None,
                    allowed: taken,
                },
            };
            emit_change(emit, workspace, &seen, change, said).await;
        }
        keep(store, workspace, &seen.issue.key, &now, &seen.updated_at)?;
    }
    if let Some(newest) = newest {
        set_since(store, workspace, binding, &newest)?;
    }
    Ok(())
}
