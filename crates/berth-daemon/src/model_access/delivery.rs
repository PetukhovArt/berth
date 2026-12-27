use crate::registry::epoch_ms;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;
use anyhow::{ensure, Result};
use berth_core::model_access::usage::{UsageBatch, UsageEffort, UsageQuery, USAGE_BATCH_MAX};
use berth_core::model_access::usage_session;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use tokio::time::{timeout, Duration, Instant};

use super::{FETCH_TIMEOUT, KEY};

#[cfg(test)]
mod tests;

#[derive(Default, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Cursor {
    pub(crate) offset: u64,
    pub(crate) anchor_size: u16,
    pub(crate) anchor_hash: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) first_positive: bool,
    pub(crate) previous: Option<Counts>,
    pub(crate) model_digest: Option<String>,
    pub(crate) effort: Option<UsageEffort>,
}

#[derive(Default, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Counts {
    pub(crate) input_tokens: u64,
    pub(crate) cached_input_tokens: u64,
    pub(crate) output_tokens: u64,
    pub(crate) reasoning_output_tokens: Option<u64>,
    pub(crate) cache_write_input_tokens: u64,
    pub(crate) total_tokens: Option<u64>,
}

pub(crate) struct Progress {
    source: String,
    hub: String,
    member: String,
    workspace: String,
    revision: Option<String>,
    pub(crate) cursor: Option<Cursor>,
    pub(crate) partial: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Enqueued {
    Saved,
    Full,
    Stale,
}

const MEMBER_CAPACITY: i64 = 10_000;
const POOL_CAPACITY: i64 = MEMBER_CAPACITY + USAGE_BATCH_MAX as i64;
const RETENTION_MS: i64 = 30 * 86_400_000;
const CLOCK_SKEW_MS: i64 = 5 * 60_000;

fn opaque(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn destination(hub_key: &str) -> String {
    usage_session(hub_key.trim_end_matches('/'))
}

pub(crate) fn resume(
    store: &Store,
    source: &str,
    hub_key: &str,
    member: &str,
    workspace: &str,
) -> Result<Progress> {
    let scope = UsageQuery {
        member: member.to_owned(),
        workspace: workspace.to_owned(),
        ..Default::default()
    };
    ensure!(
        opaque(source) && !hub_key.is_empty() && scope.valid(),
        "invalid usage source"
    );

    let mut progress = Progress {
        source: source.to_owned(),
        hub: destination(hub_key),
        member: scope.member,
        workspace: scope.workspace,
        revision: None,
        cursor: None,
        partial: false,
    };
    let conn = store.conn();
    let mut stmt = conn.prepare_cached(
        "SELECT hub = ?2 AND member = ?3 AND workspace = ?4, revision, cursor, partial
         FROM usage_cursors WHERE source = ?1",
    )?;
    let mut rows = stmt.query(params![source, progress.hub, member, workspace])?;
    if let Some(row) = rows.next()? {
        ensure!(
            row.get::<_, bool>(0)?,
            "usage source belongs to another scope"
        );
        progress.revision = Some(row.get(1)?);
        progress.cursor = Some(serde_json::from_str(&row.get::<_, String>(2)?)?);
        progress.partial = row.get(3)?;
    }
    Ok(progress)
}

impl Progress {
    pub(crate) fn enqueue(
        self,
        store: &Store,
        next: &Cursor,
        batch: Option<&UsageBatch>,
        partial: bool,
    ) -> Result<Enqueued> {
        ensure!(
            next.model_digest.as_deref().is_none_or(opaque),
            "invalid usage cursor"
        );
        let now = epoch_ms();
        let embedded = destination(KEY);
        let mut partial = self.partial || partial;
        let mut page = None;
        if let Some(batch) = batch {
            ensure!(
                batch.valid()
                    && batch.member == self.member
                    && batch.workspace == self.workspace
                    && batch.lease.is_none() == (self.hub == embedded),
                "invalid usage batch or scope"
            );
            let mut batch = batch.clone();
            partial |= retain_current(&mut batch, now) || batch.events.iter().any(|e| e.partial);
            page = Some(batch);
        }
        let cursor = serde_json::to_string(next)?;
        let mut conn = store.conn();
        let tx = conn.transaction()?;
        let revision: Option<String> = tx
            .query_row(
                "SELECT revision FROM usage_cursors WHERE source = ?1",
                [&self.source],
                |r| r.get(0),
            )
            .optional()?;
        if self.revision != revision {
            return Ok(Enqueued::Stale);
        }
        let limits = params![
            embedded,
            self.hub,
            self.member,
            POOL_CAPACITY,
            MEMBER_CAPACITY
        ];
        if revision.is_none() {
            let full: bool = tx.query_row(
                "SELECT COUNT(*) >= ?4 OR COUNT(*) FILTER (WHERE hub = ?2 AND member = ?3) >= ?5
                 FROM usage_cursors WHERE (hub = ?1) = (?2 = ?1)",
                limits,
                |r| r.get(0),
            )?;
            if full {
                return Ok(Enqueued::Full);
            }
        }
        tx.execute(
            "INSERT INTO usage_cursors(source,hub,member,workspace,revision,cursor,partial,updated_at)
             VALUES (?1,?2,?3,?4,hex(randomblob(16)),?5,?6,?7)
             ON CONFLICT(source) DO UPDATE SET revision=excluded.revision, cursor=excluded.cursor,
             partial=partial OR excluded.partial, updated_at=excluded.updated_at",
            params![self.source, self.hub, self.member, self.workspace, cursor, partial, now],
        )?;
        if let Some(mut batch) = page {
            if next.first_positive && !first_messages(&tx, &self.source, &embedded, &mut batch)? {
                return Ok(Enqueued::Full);
            }
            let Some(oldest) = batch.events.iter().map(|e| e.at_ms).min() else {
                tx.commit()?;
                return Ok(Enqueued::Saved);
            };
            let count = batch.events.len() as i64;
            let available: i64 = tx.query_row(
                "SELECT MIN(?4 - COALESCE(SUM(events),0),
                            ?5 - COALESCE(SUM(events) FILTER (WHERE hub = ?2 AND member = ?3),0))
                 FROM usage_cursors CROSS JOIN usage_outbox USING(source)
                 WHERE (hub = ?1) = (?2 = ?1)",
                limits,
                |r| r.get(0),
            )?;
            if count > available {
                return Ok(Enqueued::Full);
            }
            tx.execute(
                "INSERT INTO usage_outbox(source,payload,events,oldest_ms,ready_ms)
                 SELECT ?1,?2,?3,?4,COALESCE(MAX(ready_ms),?5)
                 FROM usage_outbox JOIN usage_cursors USING(source)
                 WHERE ready_ms > ?5 AND hub = ?6 AND member = ?7 AND workspace = ?8",
                params![
                    self.source,
                    serde_json::to_string(&batch)?,
                    count,
                    oldest,
                    now,
                    self.hub,
                    self.member,
                    self.workspace
                ],
            )?;
        }
        tx.commit()?;
        Ok(Enqueued::Saved)
    }
}

const MESSAGES_PER_SOURCE: i64 = 16_384;
const SHARED_MESSAGES_PER_POOL: i64 = 500_000;

fn first_messages(
    tx: &rusqlite::Transaction<'_>,
    source: &str,
    embedded: &str,
    batch: &mut UsageBatch,
) -> Result<bool> {
    let mut insert = tx.prepare_cached(
        "INSERT INTO usage_message_origins(source,fingerprint,at_ms) VALUES(?1,?2,?3)
         ON CONFLICT(source,fingerprint) DO NOTHING",
    )?;
    for event in std::mem::take(&mut batch.events) {
        let scope = format!(
            "{}:{}:{}",
            event.agent,
            event.parent.as_deref().unwrap_or_default(),
            batch.lease.as_deref().unwrap_or_default()
        );
        let fingerprint =
            berth_core::webhooks::hmac_sha256(scope.as_bytes(), event.origin.as_bytes());
        if insert.execute(params![source, fingerprint, event.at_ms])? == 1 {
            batch.events.push(event);
        }
    }
    if batch.events.is_empty() {
        return Ok(true);
    }
    Ok(tx.query_row(
        "SELECT message_origins <= ?2 AND (message_origins <= ?3 OR
           (SELECT SUM(MAX(c.message_origins - ?3, 0)) FROM usage_cursors c
            WHERE (c.hub = ?4) = (usage_cursors.hub = ?4)) <= ?5)
         FROM usage_cursors WHERE source = ?1",
        params![
            source,
            MESSAGES_PER_SOURCE,
            USAGE_BATCH_MAX as i64,
            embedded,
            SHARED_MESSAGES_PER_POOL
        ],
        |r| r.get(0),
    )?)
}

fn retain_current(batch: &mut UsageBatch, now: i64) -> bool {
    let before = batch.events.len();
    batch
        .events
        .retain(|e| (now - RETENTION_MS..=now + CLOCK_SKEW_MS).contains(&e.at_ms));
    let lost = batch.events.len() < before;
    batch.events.retain(|e| e.buckets.positive());
    lost
}

const PAGES_PER_TICK: i64 = 64;
const HUB_BUDGET: Duration = Duration::from_secs(20);

fn expire(store: &Store, now: i64) -> Result<()> {
    let cutoff = now - RETENTION_MS;
    store.conn().execute(
        "DELETE FROM usage_message_origins WHERE rowid IN
         (SELECT rowid FROM usage_message_origins WHERE at_ms < ?1 ORDER BY at_ms LIMIT ?2)",
        params![cutoff, PAGES_PER_TICK * USAGE_BATCH_MAX as i64],
    )?;
    for _ in 0..PAGES_PER_TICK {
        let mut conn = store.conn();
        let tx = conn.transaction()?;
        let oldest = tx.query_row(
            "SELECT seq, source, payload FROM usage_outbox WHERE oldest_ms < ?1 ORDER BY oldest_ms LIMIT 1",
            [cutoff],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        ).optional()?;
        let Some((seq, source, payload)) = oldest else {
            break;
        };
        tx.execute(
            "UPDATE usage_cursors SET partial = 1, updated_at = ?2 WHERE source = ?1",
            params![source, now],
        )?;
        let remaining = serde_json::from_str::<UsageBatch>(&payload)
            .ok()
            .and_then(|mut batch| {
                retain_current(&mut batch, now);
                let oldest = batch.events.iter().map(|e| e.at_ms).min()?;
                Some((batch, oldest))
            });
        if let Some((batch, oldest)) = remaining {
            tx.execute(
                "UPDATE usage_outbox SET payload = ?2, events = ?3, oldest_ms = ?4 WHERE seq = ?1",
                params![
                    seq,
                    serde_json::to_string(&batch)?,
                    batch.events.len() as i64,
                    oldest
                ],
            )?;
        } else {
            tx.execute("DELETE FROM usage_outbox WHERE seq = ?1", [seq])?;
        }
        tx.commit()?;
    }
    store.conn().execute(
        "DELETE FROM usage_cursors WHERE source IN (
             SELECT source FROM usage_cursors c WHERE updated_at < ?1
             AND NOT EXISTS (SELECT 1 FROM usage_outbox q WHERE q.source = c.source)
             ORDER BY updated_at LIMIT ?2
         )",
        params![cutoff, PAGES_PER_TICK],
    )?;
    Ok(())
}

pub(super) async fn deliver(store: &Store, hubs: &RuleHubs, now: i64) -> Result<()> {
    expire(store, now)?;
    for (key, client) in hubs.reachable() {
        let started = Instant::now();
        let hub = destination(key);
        let pending: bool = store.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM usage_outbox JOIN usage_cursors USING(source)
             WHERE hub = ?1 AND ready_ms <= ?2)",
            params![hub, now],
            |r| r.get(0),
        )?;
        if !pending {
            continue;
        }
        let Ok(Ok(me)) = timeout(FETCH_TIMEOUT, client.me()).await else {
            continue;
        };
        let mut failures = 0;
        for _ in 0..PAGES_PER_TICK {
            if started.elapsed() >= HUB_BUDGET {
                break;
            }
            let item = store.conn().query_row(
                "SELECT seq, payload, partial, workspace FROM usage_outbox JOIN usage_cursors USING(source)
                 WHERE hub = ?1 AND member = ?2 AND ready_ms <= ?3 AND oldest_ms >= ?4
                 ORDER BY ready_ms, attempts, seq LIMIT 1",
                params![hub, me.id, now, now - RETENTION_MS],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?, r.get::<_, String>(3)?))
            ).optional()?;
            let Some((seq, payload, partial, workspace)) = item else {
                break;
            };
            let send = async {
                let mut batch: UsageBatch = serde_json::from_str(&payload)?;
                ensure!(
                    batch.member == me.id && batch.workspace == workspace,
                    "usage scope mismatch"
                );
                if partial {
                    for event in &mut batch.events {
                        event.partial = true;
                    }
                }
                client.usage_ingest(&batch).await
            };
            let sent = timeout(FETCH_TIMEOUT, send).await;
            if matches!(sent, Ok(Ok(_))) {
                store
                    .conn()
                    .execute("DELETE FROM usage_outbox WHERE seq = ?1", [seq])?;
            } else {
                store.conn().execute(
                    "WITH scope AS (
                         SELECT source FROM usage_cursors
                         WHERE hub = ?3 AND member = ?4 AND workspace = ?5
                     ), backoff AS MATERIALIZED (
                         SELECT MIN(120000 << MIN(SUM(attempts), 5), 3600000) AS delay
                         FROM usage_outbox WHERE source IN scope
                     )
                     UPDATE usage_outbox SET ready_ms = ?2 + (SELECT delay FROM backoff),
                         attempts = attempts + (seq = ?1)
                     WHERE source IN scope",
                    params![seq, now, hub, me.id, workspace],
                )?;
                tracing::debug!("usage delivery pending after failed attempt");
                failures += 1;
                if sent.is_err() || failures >= 2 {
                    break;
                }
            }
        }
    }
    Ok(())
}
