use super::{meters::Entry, sources, valid_id, AgentTranscript, Meter};
use crate::model_access::{
    delivery::{self, Cursor, Enqueued},
    ownership::{self, Owner},
};
use crate::{agent, registry::Daemon, store::Store};
use anyhow::Result;
use berth_core::{
    model_access::usage::{UsageBatch, UsageEvent, USAGE_BATCH_MAX, USAGE_VERSION},
    AgentId,
};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};

const PAGE_BYTES: u64 = 1024 * 1024;
const ANCHOR: u64 = 4096;
const MAX_CHILDREN: usize = 128;
const MAX_DIRECTORY_ENTRIES: usize = 2 * MAX_CHILDREN;

pub(super) struct Reading {
    pub(super) origin: String,
    pub(super) at_ms: i64,
    pub(super) model: Option<String>,
    pub(super) effort: Option<berth_core::model_access::usage::UsageEffort>,
    pub(super) buckets: berth_core::model_access::usage::UsageBuckets,
    pub(super) partial: bool,
}

pub(super) fn digest(domain: &str, value: &str) -> String {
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
            "SELECT DISTINCT agent_id FROM usage_owners WHERE agent_id>?1
            ORDER BY agent_id LIMIT 8",
        )?;
        let rows = statement.query_map([after], |r| Ok(AgentId(r.get(0)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for id in &agents {
        if conversation(daemon, id).is_err() {
            tracing::debug!("usage capture deferred");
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

pub(super) type Capture = fn(&Source<'_>, &AgentTranscript, &Meter) -> Result<()>;

pub(super) struct Source<'a> {
    pub(super) store: &'a Store,
    pub(super) session: &'a str,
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
    let Some(meter) = agent::of(input.kind).meter else {
        return Ok(());
    };
    if !valid_id(session) || latest.agent_kind != input.kind || input.profile != latest.profile {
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
    };
    let source = Source {
        store,
        latest,
        session,
        launches,
    };
    (meter.capture)(&source, &input, meter)
}

pub(super) fn claude(source: &Source, input: &AgentTranscript, _: &Meter) -> Result<()> {
    if Some(input.home.join("projects"))
        != crate::orphans::projects_dir(source.latest.profile.as_deref())
    {
        return Ok(());
    }
    let Some(path) = sources::approved_path(input, source.session) else {
        return Ok(());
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
    source.page(File::open(&path)?, None, partial, |line, _, partial| {
        source.event(line, None, partial)
    })?;
    let mut budget = 4;
    for (child, path) in children {
        if path.canonicalize().ok().as_ref() != Some(&path) {
            continue;
        }
        let Ok(file) = File::open(&path) else {
            continue;
        };
        match source.page(file, Some(&child), false, |line, _, partial| {
            source.event(line, Some(&child), partial)
        }) {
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
    pub(super) fn utc(&self, timestamp: Option<&str>) -> Result<Option<i64>> {
        let value: Option<i64> = self
            .store
            .conn()
            .prepare_cached(
                "SELECT CASE WHEN strftime('%Y-%m-%dT%H:%M:%fZ',?1,'+0 seconds')=?1
             OR strftime('%Y-%m-%dT%H:%M:%SZ',?1,'+0 seconds')=?1
             THEN CAST(round(unixepoch(?1,'subsec')*1000) AS INTEGER) END",
            )?
            .query_row([timestamp], |r| r.get(0))?;
        Ok(value)
    }

    pub(super) fn owner(&self, at_ms: i64) -> Result<Option<Owner>> {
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

    pub(super) fn resume(&self, child: Option<&str>) -> Result<delivery::Progress> {
        let owner = &self.latest;
        let key = digest(
            &format!("{}.source", owner.agent_kind.as_str()),
            &format!(
                "{}:{}:{}",
                owner.profile.as_deref().unwrap_or_default(),
                self.session,
                child.unwrap_or_default()
            ),
        );
        delivery::resume(
            self.store,
            &key,
            &owner.hub_key,
            &owner.member,
            &owner.workspace,
        )
    }

    pub(super) fn page(
        &self,
        mut file: File,
        child: Option<&str>,
        mut partial: bool,
        mut parse: impl FnMut(&[u8], &mut Cursor, &mut bool) -> Result<Option<(Owner, UsageEvent)>>,
    ) -> Result<bool> {
        let progress = self.resume(child)?;
        let mut cursor = progress.cursor.clone().unwrap_or_default();
        let mut skip = false;
        if cursor.offset > 0 {
            if file.metadata()?.len() < cursor.offset
                || anchor(&mut file, cursor.offset, &cursor)? != cursor
            {
                cursor = Cursor {
                    previous: cursor.previous.take(),
                    ..Default::default()
                };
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
                let mut next = cursor.clone();
                if let Some((actor, event)) = parse(line, &mut next, &mut partial)? {
                    if !append(&mut batch, actor, event, &mut partial) {
                        break;
                    }
                }
                cursor = next;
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
        let next = anchor(&mut file, cursor.offset + consumed as u64, &cursor)?;
        if progress.enqueue(self.store, &next, batch.as_ref(), partial)? != Enqueued::Saved {
            tracing::debug!("usage page deferred");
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
        let buckets = measured.buckets;
        if !buckets.positive() {
            *partial |= measured.incomplete;
            return Ok(None);
        }
        let Some(id) = measured.id.filter(|id| valid_id(id) && linked) else {
            *partial = true;
            return Ok(None);
        };
        let model = measured
            .model
            .as_deref()
            .filter(|name| super::known_model(name));
        let at_ms = self.utc(timestamp.as_deref())?;
        let Some(at_ms) = at_ms else {
            *partial = true;
            return Ok(None);
        };
        let Some(owner) = self.owner(at_ms)? else {
            *partial = true;
            return Ok(None);
        };
        Ok(Some(self.attribute(
            owner,
            child,
            Reading {
                at_ms,
                origin: digest("claude.message", &id),
                model: model.map(|name| digest("model", name)),
                effort: None,
                buckets,
                partial: measured.incomplete || model.is_none(),
            },
        )))
    }

    pub(super) fn attribute(
        &self,
        owner: Owner,
        child: Option<&str>,
        reading: Reading,
    ) -> (Owner, UsageEvent) {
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
            origin: reading.origin,
            at_ms: reading.at_ms,
            agent,
            parent,
            project: Some(digest("project", &owner.project)),
            provider: owner.provider.as_ref().map(|p| digest("provider", p)),
            model: reading.model,
            profile: owner.profile.as_ref().map(|p| digest("profile", p)),
            effort: reading.effort,
            buckets: reading.buckets,
            partial: reading.partial,
        };
        (owner, event)
    }
}

pub(super) fn append(
    batch: &mut Option<UsageBatch>,
    actor: Owner,
    event: UsageEvent,
    partial: &mut bool,
) -> bool {
    let mut candidate = UsageBatch {
        version: USAGE_VERSION,
        id: digest("batch", &ulid::Ulid::generate().to_string()),
        member: actor.member,
        workspace: actor.workspace,
        machine: actor.machine,
        lease: actor.lease,
        agent_kind: actor.agent_kind,
        events: vec![event],
    };
    if !candidate.valid() {
        *partial = true;
    } else if let Some(batch) = batch.as_mut() {
        if batch.lease != candidate.lease || batch.machine != candidate.machine {
            return false;
        }
        batch.events.append(&mut candidate.events);
    } else {
        *batch = Some(candidate);
    }

    true
}

fn anchor(file: &mut File, offset: u64, state: &Cursor) -> Result<Cursor> {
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
        ..state.clone()
    })
}

#[cfg(test)]
mod tests;
