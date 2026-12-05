use super::app::proposal_title;
use super::repo::{Landed, Merged, MAIN};
use super::{signature_of, StoreChange, StoreCommitted};
use crate::admin::{record, AuditAction};
use crate::rights::{Member, Permission, Refusal};
use crate::rules::approval::line_diff;
use crate::rules::Approval;
use crate::server::{Reply, Shared};
use crate::store::{now_ms, random_token, Event, Store, KIND_REQUEST};
use anyhow::Result;
use axum::Json;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::json;

const PROPOSAL_TABLE: &str = "
    CREATE TABLE IF NOT EXISTS store_proposals (
      branch TEXT PRIMARY KEY, tip TEXT NOT NULL, base TEXT, agent TEXT NOT NULL,
      owner TEXT NOT NULL, title TEXT NOT NULL, paths TEXT NOT NULL, status TEXT NOT NULL,
      channel TEXT NOT NULL, seq INTEGER NOT NULL, created_at INTEGER NOT NULL,
      updated_at INTEGER NOT NULL, tries INTEGER NOT NULL DEFAULT 0);";

pub(crate) const STORE_CHANNEL: &str = "store";
const PENDING: &str = "pending";
const MERGE_OWED: &str = "approving";
const DELETE_OWED: &str = "rejecting";
const APPROVED: &str = "approved";
const DENIED: &str = "denied";
const OPTIONS: [&str; 2] = ["Approve", "Reject"];
const DIFF_MAX: usize = 16 * 1024;
const DIFF_CELLS_MAX: usize = 1_000_000;
const NAME_MAX: usize = 40;
const NAME_ID_LEN: usize = 6;
const TRIES_MAX: i64 = 5;
const ERROR_MAX: usize = 300;

pub(crate) fn prepare_proposals(db: &Connection) -> Result<()> {
    db.execute_batch(PROPOSAL_TABLE)?;
    let has_tries: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('store_proposals') WHERE name = 'tries')",
        [],
        |r| r.get(0),
    )?;
    if !has_tries {
        db.execute_batch(
            "ALTER TABLE store_proposals ADD COLUMN tries INTEGER NOT NULL DEFAULT 0;",
        )?;
    }
    Ok(())
}

pub(crate) struct ActingAgent {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) branch: String,
}

impl ActingAgent {
    pub(crate) fn of(store: &Store, id: String, first_path: &str) -> Result<Self> {
        let name: Option<String> = store
            .db
            .query_row(
                "SELECT COALESCE(display, name) FROM members WHERE id = ?1",
                [&id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(Self {
            branch: branch_for(&id, first_path),
            name: name.unwrap_or_else(|| id.clone()),
            id,
        })
    }
}

fn branch_for(agent: &str, first_path: &str) -> String {
    let file = first_path.rsplit('/').next().unwrap_or_default();
    let stem = file.split('.').next().unwrap_or_default();
    let mut name = String::new();
    for c in stem.chars().map(|c| c.to_ascii_lowercase()) {
        if c.is_ascii_alphanumeric() {
            name.push(c);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
        if name.len() >= NAME_MAX {
            break;
        }
    }
    let name = match name.trim_end_matches('-') {
        "" => "change",
        name => name,
    };
    format!(
        "proposals/{agent}/{name}-{}",
        &random_token()[..NAME_ID_LEN]
    )
}

pub(crate) fn branch_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

fn approval(title: String, seq: i64) -> Approval {
    Approval {
        channel: STORE_CHANNEL.to_owned(),
        seq,
        title,
        options: OPTIONS.map(String::from).to_vec(),
    }
}

fn request_tags(title: &str, detail: Option<&str>) -> Vec<Vec<String>> {
    let mut tags = vec![
        vec!["request".to_owned(), "approval".to_owned()],
        vec!["post".to_owned(), "approval".to_owned()],
        vec!["title".to_owned(), title.to_owned()],
    ];
    if let Some(detail) = detail {
        tags.push(vec!["detail".to_owned(), detail.to_owned()]);
    }
    tags.extend(OPTIONS.map(|o| vec!["option".to_owned(), o.to_owned()]));
    tags
}

fn title_of(changes: &[StoreChange]) -> String {
    if let Some(title) = proposal_title(changes) {
        return title;
    }
    match changes {
        [one] => format!("Save `{}` to the Hub Store?", one.path),
        many => format!("Save {} files to the Hub Store?", many.len()),
    }
}

fn diff_of(files: &[(String, String, Option<String>)]) -> String {
    let mut out = String::new();
    for (path, before, after) in files {
        let old: Vec<&str> = before.lines().collect();
        let new: Vec<&str> = after.as_deref().unwrap_or_default().lines().collect();
        let body = if old.len().saturating_mul(new.len()) > DIFF_CELLS_MAX {
            format!(
                "  ({} lines before, {} after: too long to compare here)",
                old.len(),
                new.len()
            )
        } else {
            line_diff(&old, &new)
        };
        match after {
            Some(_) => out.push_str(&format!("--- {path}\n")),
            None => out.push_str(&format!("--- {path} (deleted)\n")),
        }
        out.push_str(&body);
        out.push('\n');
    }
    bounded(out)
}

fn bounded(text: String) -> String {
    if text.len() <= DIFF_MAX {
        return text;
    }
    let cut = text.as_bytes()[..DIFF_MAX]
        .iter()
        .rposition(|b| *b == b'\n')
        .unwrap_or(0);
    let left = text[cut..].lines().filter(|l| !l.is_empty()).count();
    format!("{}\n... {left} more lines", &text[..cut])
}

pub(crate) async fn propose(
    s: &Shared,
    by: &Member,
    agent: &ActingAgent,
    changes: &[StoreChange],
    base: Option<&str>,
    message: &str,
) -> Reply {
    let pairs: Vec<(String, Option<String>)> = changes
        .iter()
        .map(|c| (c.path.clone(), c.content.clone()))
        .collect();
    let branch = branch_ref(&agent.branch);
    let landed = s
        .hub_store
        .propose_on_new_branch(
            &branch,
            &signature_of(&agent.id, &agent.name),
            &signature_of(&by.id, &by.name),
            &pairs,
            base,
            message,
        )
        .await?;
    if !landed.changed {
        return Ok(Json(json!(StoreCommitted {
            commit: landed.commit,
            branch: "main".into(),
            approval: None,
        })));
    }
    match open(s, by, agent, changes, &landed).await {
        Ok(approval) => Ok(Json(json!(StoreCommitted {
            commit: landed.commit,
            branch: agent.branch.clone(),
            approval: Some(approval),
        }))),
        Err(e) => {
            if let Err(dropped) = s.hub_store.delete_branch(&branch, &landed.commit).await {
                tracing::warn!(branch = %agent.branch, error = %dropped, "Hub Store: a proposal branch with no request was left behind");
            }
            Err(Refusal::Internal(e).into())
        }
    }
}

async fn open(
    s: &Shared,
    by: &Member,
    agent: &ActingAgent,
    changes: &[StoreChange],
    landed: &Landed,
) -> Result<Approval> {
    let entries = match &landed.before {
        Some(before) => s.hub_store.list(before).await?,
        None => Vec::new(),
    };
    let mut files = Vec::new();
    for change in changes {
        let before = match entries.iter().find(|e| e.path == change.path) {
            Some(entry) => {
                String::from_utf8_lossy(&s.hub_store.blob(&entry.blob).await?).into_owned()
            }
            None => String::new(),
        };
        files.push((change.path.clone(), before, change.content.clone()));
    }
    let proposal = NewProposal {
        by,
        agent: &agent.id,
        branch: &agent.branch,
        tip: &landed.commit,
        base: landed.before.as_deref(),
        title: title_of(changes),
        detail: diff_of(&files),
        paths: changes.iter().map(|c| c.path.as_str()).collect(),
    };
    let (approval, event) = {
        let store = s.store.lock().unwrap();
        store.open_store_proposal(&proposal)?
    };
    let _ = s.appended.send(event);
    Ok(approval)
}

struct NewProposal<'a> {
    by: &'a Member,
    agent: &'a str,
    branch: &'a str,
    tip: &'a str,
    base: Option<&'a str>,
    title: String,
    detail: String,
    paths: Vec<&'a str>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProposalView {
    branch: String,
    agent: String,
    agent_name: String,
    owner: String,
    title: String,
    status: String,
    channel: String,
    seq: i64,
    options: Vec<String>,
}

struct Owed {
    branch: String,
    tip: String,
    agent: String,
    owner: String,
    owner_name: String,
    title: String,
    paths: Vec<String>,
    status: String,
}

fn in_transaction<T>(store: &Store, f: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
    store.db.execute_batch("BEGIN IMMEDIATE")?;
    let done = f(store).and_then(|value| {
        store.db.execute_batch("COMMIT")?;
        Ok(value)
    });
    if done.is_err() {
        let _ = store.db.execute_batch("ROLLBACK");
    }
    done
}

impl Store {
    fn join_store_channel(&self, by: &Member) -> Result<()> {
        let exists: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM channels WHERE key = ?1)",
            [STORE_CHANNEL],
            |r| r.get(0),
        )?;
        if !exists {
            if by.holds(Permission::ChannelsCreate) {
                self.create_channel(STORE_CHANNEL, &by.id)?;
            }
            return Ok(());
        }
        self.db.execute(
            "INSERT OR IGNORE INTO channel_members (channel, member) VALUES (?1, ?2)",
            params![STORE_CHANNEL, by.id],
        )?;
        Ok(())
    }

    fn open_store_proposal(&self, p: &NewProposal) -> Result<(Approval, Event)> {
        in_transaction(self, |s| {
            s.join_store_channel(p.by)?;
            let tags = request_tags(&p.title, Some(&p.detail));
            let event = s.post(STORE_CHANNEL, p.agent, KIND_REQUEST, &p.title, &tags)?;
            let now = now_ms();
            s.db.execute(
                "INSERT INTO store_proposals
                 (branch, tip, base, agent, owner, title, paths, status, channel, seq,
                  created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
                params![
                    p.branch,
                    p.tip,
                    p.base,
                    p.agent,
                    p.by.id,
                    p.title,
                    serde_json::to_string(&p.paths)?,
                    PENDING,
                    STORE_CHANNEL,
                    event.seq,
                    now
                ],
            )?;
            record(
                &s.db,
                (&p.by.id, &p.by.name),
                AuditAction::StoreProposed,
                p.branch,
                json!({ "agent": p.agent, "base": p.base, "tip": p.tip, "paths": p.paths }),
            )?;
            Ok((approval(p.title.clone(), event.seq), event))
        })
    }

    pub(crate) fn open_store_proposals(&self) -> Result<Vec<ProposalView>> {
        let mut st = self.db.prepare(
            "SELECT p.branch, p.agent, COALESCE(m.display, m.name, p.agent), p.owner, p.title,
                    p.status, p.channel, p.seq
             FROM store_proposals p LEFT JOIN members m ON m.id = p.agent
             WHERE p.status IN (?1, ?2, ?3) ORDER BY p.created_at",
        )?;
        let rows = st.query_map(params![PENDING, MERGE_OWED, DELETE_OWED], |r| {
            Ok(ProposalView {
                branch: r.get(0)?,
                agent: r.get(1)?,
                agent_name: r.get(2)?,
                owner: r.get(3)?,
                title: r.get(4)?,
                status: r.get(5)?,
                channel: r.get(6)?,
                seq: r.get(7)?,
                options: OPTIONS.map(String::from).to_vec(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn mark_answered_proposals(&self) -> Result<()> {
        let open: Vec<(String, String, String, i64)> = {
            let mut st = self.db.prepare(
                "SELECT branch, owner, channel, seq FROM store_proposals WHERE status = ?1",
            )?;
            let rows = st.query_map([PENDING], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (branch, owner, channel, seq) in open {
            let Some(allow) = self.verdict_of(&owner, &channel, seq)? else {
                continue;
            };
            let owed = if allow { MERGE_OWED } else { DELETE_OWED };
            self.db.execute(
                "UPDATE store_proposals SET status = ?2, updated_at = ?3
                 WHERE branch = ?1 AND status = ?4",
                params![branch, owed, now_ms(), PENDING],
            )?;
        }
        Ok(())
    }

    fn owed_proposals(&self) -> Result<Vec<Owed>> {
        let mut st = self.db.prepare(
            "SELECT p.branch, p.tip, p.agent, p.owner, COALESCE(m.name, p.owner), p.title,
                    p.paths, p.status
             FROM store_proposals p LEFT JOIN members m ON m.id = p.owner
             WHERE p.status IN (?1, ?2) ORDER BY p.created_at",
        )?;
        let rows = st.query_map(params![MERGE_OWED, DELETE_OWED], |r| {
            let paths: String = r.get(6)?;
            Ok(Owed {
                branch: r.get(0)?,
                tip: r.get(1)?,
                agent: r.get(2)?,
                owner: r.get(3)?,
                owner_name: r.get(4)?,
                title: r.get(5)?,
                paths: serde_json::from_str(&paths).unwrap_or_default(),
                status: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn reopen_proposal(&self, p: &Owed, title: &str) -> Result<Event> {
        in_transaction(self, |s| {
            let event = s.post(
                STORE_CHANNEL,
                &p.agent,
                KIND_REQUEST,
                title,
                &request_tags(title, None),
            )?;
            s.db.execute(
                "UPDATE store_proposals SET status = ?2, seq = ?3, tries = 0, updated_at = ?4
                 WHERE branch = ?1 AND status = ?5",
                params![p.branch, PENDING, event.seq, now_ms(), p.status],
            )?;
            Ok(event)
        })
    }

    fn count_failed_try(&self, p: &Owed, error: &anyhow::Error) -> Result<Option<Event>> {
        self.db.execute(
            "UPDATE store_proposals SET tries = tries + 1, updated_at = ?3
             WHERE branch = ?1 AND status = ?2",
            params![p.branch, p.status, now_ms()],
        )?;
        let tries: i64 = self.db.query_row(
            "SELECT tries FROM store_proposals WHERE branch = ?1",
            [&p.branch],
            |r| r.get(0),
        )?;
        if tries < TRIES_MAX {
            return Ok(None);
        }
        Ok(Some(self.reopen_proposal(p, &failed_sentence(p, error))?))
    }

    fn approve_proposal(&self, p: &Owed, before: Option<&str>, after: Option<&str>) -> Result<()> {
        in_transaction(self, |s| {
            let marked = s.db.execute(
                "UPDATE store_proposals SET status = ?2, updated_at = ?3
                 WHERE branch = ?1 AND status = ?4",
                params![p.branch, APPROVED, now_ms(), MERGE_OWED],
            )?;
            if marked == 1 {
                record(
                    &s.db,
                    (&p.owner, &p.owner_name),
                    AuditAction::StoreApproved,
                    MAIN,
                    json!({
                        "branch": p.branch,
                        "agent": p.agent,
                        "tip": p.tip,
                        "before": before,
                        "after": after,
                        "paths": p.paths,
                    }),
                )?;
            }
            Ok(())
        })
    }

    fn deny_proposal(&self, p: &Owed) -> Result<()> {
        self.db.execute(
            "UPDATE store_proposals SET status = ?2, updated_at = ?3
             WHERE branch = ?1 AND status = ?4",
            params![p.branch, DENIED, now_ms(), DELETE_OWED],
        )?;
        Ok(())
    }
}

pub(crate) async fn settle_proposals(s: &Shared) {
    let owed = s.store.lock().unwrap().owed_proposals();
    let owed = match owed {
        Ok(owed) => owed,
        Err(e) => {
            tracing::warn!(error = %e, "Hub Store: reading the answered proposals failed");
            return;
        }
    };
    if owed.is_empty() || s.hub_store.ready().await.is_err() {
        return;
    }
    for p in owed {
        let Err(e) = settle(s, &p).await else {
            continue;
        };
        tracing::warn!(branch = %p.branch, error = %format!("{e:#}"), "Hub Store: settling an answered proposal failed");
        let counted = s.store.lock().unwrap().count_failed_try(&p, &e);
        match counted {
            Ok(Some(event)) => {
                let _ = s.appended.send(event);
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(branch = %p.branch, error = %e, "Hub Store: counting a failed try of a proposal failed")
            }
        }
    }
}

fn failed_sentence(p: &Owed, error: &anyhow::Error) -> String {
    let what = if p.status == DELETE_OWED {
        "Deleting"
    } else {
        "Merging"
    };
    let error: String = format!("{error:#}")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(ERROR_MAX)
        .collect();
    format!(
        "{what} `{}` failed {TRIES_MAX} times with git saying `{error}`: approve to try again, or reject it",
        p.branch
    )
}

async fn settle(s: &Shared, p: &Owed) -> Result<()> {
    let branch = branch_ref(&p.branch);
    if p.status == DELETE_OWED {
        s.hub_store.delete_branch(&branch, &p.tip).await?;
        s.store.lock().unwrap().deny_proposal(p)?;
        return Ok(());
    }
    let by = signature_of(&p.owner, &p.owner_name);
    let message = format!(
        "Merge {}: {}\n\nBerth-Member: {}\nBerth-Agent: {}\n",
        p.branch, p.title, p.owner, p.agent
    );
    let merged = s
        .hub_store
        .merge_proposal(&branch, &p.tip, &by, &message)
        .await?;
    let (before, after) = match merged {
        Merged::Conflict => {
            let title = format!(
                "The files that `{}` changes were changed on `main` meanwhile, so it does not merge: approve to try again, or reject it",
                p.branch
            );
            let event = s.store.lock().unwrap().reopen_proposal(p, &title)?;
            let _ = s.appended.send(event);
            return Ok(());
        }
        Merged::Landed { before, after } => (before, Some(after)),
        Merged::AlreadyOnMain => (None, None),
    };
    s.store
        .lock()
        .unwrap()
        .approve_proposal(p, before.as_deref(), after.as_deref())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_is_named_from_the_first_file_and_a_short_id() {
        let branch = branch_for("a-1", "members/m-1/definitions/Pipeline Fixer.v2.yaml");
        let name = branch
            .strip_prefix("proposals/a-1/pipeline-fixer-")
            .unwrap();
        assert_eq!(name.len(), NAME_ID_LEN, "{branch}");
        assert!(branch_for("a-1", "org/setup/x/.env").starts_with("proposals/a-1/change-"));
    }

    #[test]
    fn a_long_diff_is_cut_on_a_line_and_says_how_much_is_left() {
        let after: String = (0..5000).map(|i| format!("line {i}\n")).collect();
        let diff = diff_of(&[("org/setup/x/a.txt".into(), String::new(), Some(after))]);
        assert!(diff.len() <= DIFF_MAX + 32, "{}", diff.len());
        assert!(diff.starts_with("--- org/setup/x/a.txt\n+ line 0\n"));
        assert!(diff.ends_with("more lines"), "{}", &diff[diff.len() - 40..]);
    }
}
