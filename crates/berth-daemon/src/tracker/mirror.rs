use std::collections::BTreeMap;

use anyhow::Result;
use berth_core::tracker::TrackerBinding;
use berth_hub::{CardView, WorkItemView};
use rusqlite::{params, OptionalExtension};

use super::Driver;
use crate::store::Store;

pub(crate) const WORKING: &str = "factory-working";
pub(crate) const WAITING: &str = "factory-waiting";
const SIGNATURE: &str = "\n\n<sub>Posted by the berth factory</sub>";
const COMMENT: &str = "comment";
const LABEL: &str = "label";
const CARD: &str = "card";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Working,
    Waiting,
}

impl Shown {
    fn label(self) -> &'static str {
        match self {
            Shown::Working => WORKING,
            Shown::Waiting => WAITING,
        }
    }

    fn parse(text: &str) -> Option<Shown> {
        match text {
            WORKING => Some(Shown::Working),
            WAITING => Some(Shown::Waiting),
            _ => None,
        }
    }
}

pub(crate) fn signed(body: &str) -> String {
    format!("{body}{SIGNATURE}")
}

pub(crate) fn is_signed(body: &str) -> bool {
    body.trim_end().ends_with(SIGNATURE.trim())
}

fn log_write(store: &Store, workspace: &str, key: &str, kind: &str, id: &str) -> Result<()> {
    tracing::info!(workspace, key, kind, id, "the factory wrote to the tracker");
    store.conn().execute(
        "INSERT INTO tracker_writes (workspace_id, key, kind, id, at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![workspace, key, kind, id, super::now_ms()],
    )?;
    Ok(())
}

pub(crate) fn log_comment(store: &Store, workspace: &str, key: &str, url: &str) -> Result<()> {
    log_write(store, workspace, key, COMMENT, url)
}

pub(crate) fn log_label(store: &Store, workspace: &str, key: &str, change: &str) -> Result<()> {
    log_write(store, workspace, key, LABEL, change)
}

pub(crate) fn own_comment_count(store: &Store, workspace: &str, key: &str) -> Result<u64> {
    let count: i64 = store.conn().query_row(
        "SELECT COUNT(*) FROM tracker_writes WHERE workspace_id = ?1 AND key = ?2 AND kind = ?3",
        params![workspace, key, COMMENT],
        |r| r.get(0),
    )?;
    Ok(count as u64)
}

fn shown(store: &Store, workspace: &str, key: &str) -> Result<Option<Shown>> {
    let text: Option<String> = store
        .conn()
        .query_row(
            "SELECT shown FROM tracker_mirror WHERE workspace_id = ?1 AND key = ?2",
            params![workspace, key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(text.as_deref().and_then(Shown::parse))
}

fn set_shown(store: &Store, workspace: &str, key: &str, now: Option<Shown>) -> Result<()> {
    match now {
        Some(now) => store.conn().execute(
            "INSERT OR REPLACE INTO tracker_mirror (workspace_id, key, shown) VALUES (?1, ?2, ?3)",
            params![workspace, key, now.label()],
        )?,
        None => store.conn().execute(
            "DELETE FROM tracker_mirror WHERE workspace_id = ?1 AND key = ?2",
            params![workspace, key],
        )?,
    };
    Ok(())
}

fn mirrored_keys(store: &Store, workspace: &str) -> Result<Vec<String>> {
    let conn = store.conn();
    let mut st = conn.prepare("SELECT key FROM tracker_mirror WHERE workspace_id = ?1")?;
    let keys = st
        .query_map([workspace], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(keys)
}

struct Issue {
    open: bool,
    handed: bool,
}

fn issue(store: &Store, workspace: &str, key: &str) -> Result<Option<Issue>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT taken, labeled, state FROM tracker_issues WHERE workspace_id = ?1 AND key = ?2",
            params![workspace, key],
            |r| {
                Ok(Issue {
                    handed: r.get::<_, bool>(0)? && r.get::<_, bool>(1)?,
                    open: r.get::<_, String>(2)? != "closed",
                })
            },
        )
        .optional()?)
}

async fn post_card(
    store: &Store,
    workspace: &str,
    binding: &TrackerBinding,
    hub: &Driver,
    key: &str,
    card: &CardView,
) -> Result<()> {
    let Some((project, number)) = berth_core::tracker::split_issue_key(key) else {
        return Ok(());
    };
    let open = issue(store, workspace, key)?.is_some_and(|i| i.handed && i.open);
    if project != binding.tracker.project || !open {
        return Ok(());
    }
    let id = card.seq.to_string();
    let posted: bool = store.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM tracker_writes
         WHERE workspace_id = ?1 AND key = ?2 AND kind = ?3 AND id = ?4)",
        params![workspace, key, CARD, id],
        |r| r.get(0),
    )?;
    if posted {
        return Ok(());
    }
    let url = hub.comment(project, number, &signed(&card.text)).await?;
    log_comment(store, workspace, key, &url)?;
    log_write(store, workspace, key, CARD, &id)
}

pub(crate) async fn reconcile(
    store: &Store,
    workspace: &str,
    binding: &TrackerBinding,
    hub: &Driver,
    items: &[WorkItemView],
) -> Result<()> {
    if !binding.mirror.labels && !binding.mirror.comments {
        return Ok(());
    }
    let project = &binding.tracker.project;
    let mut wanted: BTreeMap<String, Option<Shown>> = mirrored_keys(store, workspace)?
        .into_iter()
        .filter(|key| {
            berth_core::tracker::split_issue_key(key).map(|(p, _)| p) == Some(project.as_str())
        })
        .map(|key| (key, None))
        .collect();
    for item in items.iter().filter(|i| crate::coordinator::lives(i)) {
        if berth_core::tracker::split_issue_key(&item.key).map(|(p, _)| p) == Some(project.as_str())
        {
            let now = if item.waiting {
                Shown::Waiting
            } else {
                Shown::Working
            };
            wanted.insert(item.key.clone(), Some(now));
        }
    }
    if binding.mirror.comments {
        for item in items {
            let Some(card) = &item.card else { continue };
            post_card(store, workspace, binding, hub, &item.key, card).await?;
        }
    }
    for (key, want) in wanted {
        let Some(number) = berth_core::tracker::split_issue_key(&key).map(|(_, n)| n) else {
            continue;
        };
        let found = issue(store, workspace, &key)?;
        let open = found.as_ref().is_none_or(|i| i.open);
        let want = want.filter(|_| found.as_ref().is_some_and(|i| i.handed && i.open));
        let was = shown(store, workspace, &key)?;
        if want == was {
            continue;
        }
        if binding.mirror.labels {
            let add: Vec<String> = want.iter().map(|s| s.label().to_owned()).collect();
            let remove: Vec<String> = was
                .filter(|w| Some(*w) != want)
                .iter()
                .map(|s| s.label().to_owned())
                .collect();
            hub.label(project, number, &add, &remove).await?;
            let change = format!("+{} -{}", add.join(","), remove.join(","));
            log_label(store, workspace, &key, &change)?;
        }
        if binding.mirror.comments {
            let text = match (was, want) {
                (None, Some(_)) => Some(format!(
                    "The berth factory took this issue. Its progress is in the berth Channel `{key}`."
                )),
                (Some(_), None) if open => {
                    Some("The berth factory stopped work on this issue.".to_owned())
                }
                _ => None,
            };
            if let Some(text) = text {
                let url = hub.comment(project, number, &signed(&text)).await?;
                log_comment(store, workspace, &key, &url)?;
            }
        }
        set_shown(store, workspace, &key, want)?;
    }
    Ok(())
}
