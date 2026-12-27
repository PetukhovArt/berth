use super::{meters::Entry, sources::approved_path, valid_id};
use crate::model_access::{
    delivery::{self, Cursor, Enqueued},
    ownership::{self, Owner},
};
use crate::{agent::claude, registry::Daemon, store::Store};
use anyhow::Result;
use berth_core::{
    model_access::usage::{UsageBatch, UsageEvent, USAGE_BATCH_MAX, USAGE_VERSION},
    AgentId,
};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const PAGE_BYTES: u64 = 1024 * 1024;
const ANCHOR: u64 = 4096;
const MAX_CHILDREN: usize = 128;
const MAX_DIRECTORY_ENTRIES: usize = 2 * MAX_CHILDREN;

fn digest(domain: &str, value: &str) -> String {
    berth_core::webhooks::hmac_sha256(
        format!("berth.usage.v2.{domain}").as_bytes(),
        value.as_bytes(),
    )
    .iter()
    .map(|b| format!("{b:02x}"))
    .collect()
}

pub(crate) fn capture(daemon: &Daemon, after: &str) -> Result<String> {
    let agents = {
        let db = daemon.store.conn();
        let mut statement = db.prepare_cached(
            "SELECT DISTINCT agent_id FROM usage_owners WHERE agent_id>?1 AND agent_kind=?2
            ORDER BY agent_id LIMIT 8",
        )?;
        let rows =
            statement.query_map([after, claude::KIND.as_str()], |r| Ok(AgentId(r.get(0)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for id in &agents {
        if conversation(daemon, id).is_err() {
            tracing::debug!("Claude usage capture deferred");
        }
    }
    Ok(agents
        .last()
        .filter(|_| agents.len() == 8)
        .map(|id| id.as_str().to_owned())
        .unwrap_or_default())
}

struct Launch {
    agent: AgentId,
    start: i64,
    end: Option<i64>,
}

struct Source<'a> {
    store: &'a Store,
    session: &'a str,
    latest: Owner,
    launches: Vec<Launch>,
}

fn conversation(daemon: &Daemon, id: &AgentId) -> Result<()> {
    let store = &daemon.store;
    let Some(latest) = ownership::latest(store, id)? else {
        return Ok(());
    };
    let Some(input) = super::transcript_of(daemon, id) else {
        return Ok(());
    };
    let Some(session) = input.session_id.as_deref() else {
        return Ok(());
    };
    if input.kind != claude::KIND
        || latest.agent_kind != input.kind
        || input.profile != latest.profile
        || Some(input.home.join("projects"))
            != crate::orphans::projects_dir(latest.profile.as_deref())
    {
        return Ok(());
    }
    let launches = {
        let db = store.conn();
        let mut statement = db.prepare_cached(
            "SELECT id, created_at, CASE WHEN ended_at>0 THEN ended_at WHEN archived THEN archived_at
             WHEN status IN ('terminated','disconnected') THEN status_changed_at END
             FROM agents WHERE claude_session_id=?1 ORDER BY created_at DESC LIMIT 64")?;
        let rows = statement.query_map([session], |r| {
            Ok(Launch {
                agent: AgentId(r.get(0)?),
                start: r.get(1)?,
                end: r.get(2)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    if launches.first().is_none_or(|l| l.agent != *id) {
        return Ok(());
    }
    let Some(path) = approved_path(&input, session) else {
        return Ok(());
    };
    let source = Source {
        store,
        latest,
        session,
        launches,
    };
    let dir = path.with_extension("").join("subagents");
    let mut children = Vec::new();
    let mut partial = false;
    if dir.canonicalize().ok().as_ref() == Some(&dir) {
        for (index, entry) in fs::read_dir(&dir)?.enumerate() {
            if index == MAX_DIRECTORY_ENTRIES {
                partial = true;
                break;
            }
            let entry = entry?;
            let path = entry.path();
            let Some(child) = path
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("agent-"))
                .and_then(|s| s.strip_suffix(".jsonl"))
                .filter(|id| valid_id(id))
            else {
                continue;
            };
            if entry.file_type().is_ok_and(|t| t.is_file()) {
                if children.len() == MAX_CHILDREN {
                    partial = true;
                    break;
                }
                children.push((child.to_owned(), path));
            }
        }
    }
    source.page(&path, None, partial)?;
    let mut budget = 4;
    for (child, path) in children {
        if path.canonicalize().ok().as_ref() != Some(&path) {
            continue;
        }
        match source.page(&path, Some(&child), false) {
            Ok(true) => {
                budget -= 1;
                if budget == 0 {
                    break;
                }
            }
            Ok(false) => {}
            Err(_) => tracing::debug!("Claude child usage capture deferred"),
        }
    }
    Ok(())
}

impl Source<'_> {
    fn owner(&self, at_ms: i64) -> Result<Option<Owner>> {
        let mut launches = self.launches.iter().filter(|l| l.start <= at_ms);
        let Some(launch) = launches.next() else {
            return Ok(None);
        };
        if launch.end.is_some_and(|end| at_ms > end)
            || launches.next().is_some_and(|l| l.start == launch.start)
        {
            return Ok(None);
        }
        Ok(
            ownership::at(self.store, &launch.agent, at_ms)?.filter(|o| {
                o.agent_kind == self.latest.agent_kind
                    && o.profile == self.latest.profile
                    && o.provider == self.latest.provider
                    && o.same_scope(&self.latest)
            }),
        )
    }

    fn page(&self, path: &Path, child: Option<&str>, mut partial: bool) -> Result<bool> {
        let owner = &self.latest;
        let key = digest(
            "claude.source",
            &format!(
                "{}:{}:{}",
                owner.profile.as_deref().unwrap_or_default(),
                self.session,
                child.unwrap_or_default()
            ),
        );
        let progress = delivery::resume(
            self.store,
            &key,
            &owner.hub_key,
            &owner.member,
            &owner.workspace,
        )?;
        let mut file = File::open(path)?;
        let mut cursor = progress.cursor.clone().unwrap_or_default();
        let mut skip = false;
        if cursor.offset > 0 {
            if file.metadata()?.len() < cursor.offset || anchor(&mut file, cursor.offset)? != cursor
            {
                cursor = Cursor::default();
                partial = true;
            } else {
                file.seek(SeekFrom::Start(cursor.offset - 1))?;
                let mut last = [0];
                file.read_exact(&mut last)?;
                skip = last[0] != b'\n';
            }
        }
        file.seek(SeekFrom::Start(cursor.offset))?;
        let mut bytes = Vec::new();
        file.by_ref().take(PAGE_BYTES).read_to_end(&mut bytes)?;
        let mut batch: Option<UsageBatch> = None;
        let mut consumed = 0;
        for line in bytes.split_inclusive(|&b| b == b'\n').take(2048) {
            if !line.ends_with(b"\n") {
                if consumed == 0 && bytes.len() as u64 == PAGE_BYTES {
                    partial = true;
                    consumed = bytes.len();
                }
                break;
            }
            if !skip && !line.iter().all(u8::is_ascii_whitespace) {
                if let Some((actor, event)) = self.event(line, child, &mut partial)? {
                    let mut candidate = UsageBatch {
                        version: USAGE_VERSION,
                        id: key.clone(),
                        member: actor.member,
                        workspace: actor.workspace,
                        machine: actor.machine,
                        lease: actor.lease,
                        agent_kind: actor.agent_kind,
                        events: vec![event],
                    };
                    if !candidate.valid() {
                        partial = true;
                    } else if let Some(batch) = batch.as_mut() {
                        if batch.lease != candidate.lease || batch.machine != candidate.machine {
                            break;
                        }
                        batch.events.append(&mut candidate.events);
                    } else {
                        candidate.id = digest("batch", &ulid::Ulid::generate().to_string());
                        batch = Some(candidate);
                    }
                }
            }
            skip = false;
            consumed += line.len();
            if batch
                .as_ref()
                .is_some_and(|b| b.events.len() == USAGE_BATCH_MAX)
            {
                break;
            }
        }
        if consumed == 0 {
            if partial && !progress.partial {
                progress.enqueue(self.store, &cursor, None, true)?;
            }
            return Ok(false);
        }
        let next = anchor(&mut file, cursor.offset + consumed as u64)?;
        if progress.enqueue(self.store, &next, batch.as_ref(), partial)? != Enqueued::Saved {
            tracing::debug!("Claude usage page deferred");
        }
        Ok(true)
    }

    fn event(
        &self,
        line: &[u8],
        child: Option<&str>,
        partial: &mut bool,
    ) -> Result<Option<(Owner, UsageEvent)>> {
        let Ok(mut entry) = serde_json::from_slice::<Entry>(line) else {
            *partial = true;
            return Ok(None);
        };
        let linked = entry.session_id.as_deref() == Some(self.session)
            && entry.agent_id.as_deref() == child
            && entry.is_sidechain.unwrap_or_default() == child.is_some();
        let timestamp = entry.timestamp.take();
        let measured = match entry.measured() {
            Ok(Some(measured)) => measured,
            Ok(None) => return Ok(None),
            Err(()) => {
                *partial = true;
                return Ok(None);
            }
        };
        let Some(model) = measured.model else {
            return Ok(None);
        };
        let id = measured.id;
        let buckets = measured.usage.buckets();
        if !buckets.positive() {
            return Ok(None);
        }
        let Some(id) = id.filter(|id| valid_id(id) && linked && !model.trim().is_empty()) else {
            *partial = true;
            return Ok(None);
        };
        let at_ms: Option<i64> = self
            .store
            .conn()
            .prepare_cached(
                "SELECT CASE WHEN strftime('%Y-%m-%dT%H:%M:%fZ',?1,'+0 seconds')=?1
             OR strftime('%Y-%m-%dT%H:%M:%SZ',?1,'+0 seconds')=?1
             THEN CAST(round(unixepoch(?1,'subsec')*1000) AS INTEGER) END",
            )?
            .query_row([timestamp], |r| r.get(0))?;
        let Some(at_ms) = at_ms else {
            *partial = true;
            return Ok(None);
        };
        let Some(owner) = self.owner(at_ms)? else {
            *partial = true;
            return Ok(None);
        };
        let agent = digest("agent", owner.agent.as_str());
        let (agent, parent) = match child {
            Some(child) => (
                digest("claude.child", &format!("{}:{child}", self.session)),
                Some(agent),
            ),
            None => (
                agent,
                owner.parent.as_ref().map(|p| digest("agent", p.as_str())),
            ),
        };
        let event = UsageEvent {
            origin: digest("claude.message", &id),
            at_ms,
            agent,
            parent,
            project: Some(digest("project", &owner.project)),
            provider: owner.provider.as_ref().map(|p| digest("provider", p)),
            model: Some(digest("model", &model)),
            profile: owner.profile.as_ref().map(|p| digest("profile", p)),
            effort: None,
            buckets,
            partial: false,
        };
        Ok(Some((owner, event)))
    }
}

fn anchor(file: &mut File, offset: u64) -> Result<Cursor> {
    let size = offset.min(ANCHOR);
    let mut bytes = vec![0; size as usize];
    let (head, tail) = bytes.split_at_mut(size as usize / 2);
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(head)?;
    file.seek(SeekFrom::Start(offset - tail.len() as u64))?;
    file.read_exact(tail)?;
    let hash = berth_core::webhooks::hmac_sha256(b"berth.usage.v2.anchor", &bytes);
    Ok(Cursor {
        offset,
        first_positive: true,
        anchor_size: size as u16,
        anchor_hash: u64::from_le_bytes(hash[..8].try_into()?),
        ..Default::default()
    })
}
