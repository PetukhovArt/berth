use crate::registry::Daemon;
use anyhow::{bail, ensure, Context, Result};
use berth_core::acp::{AcpHistoryRow, AcpItem, AcpItemAt, AcpTool};
use berth_core::codec::encoded_len;
use berth_core::protocol::{MAX_ACP_SEARCH_QUERY_BYTES, MAX_FRAME_LEN};
use berth_core::{AgentId, ServerEvent};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex};

const PAGE_ROWS: usize = 64;
const PAGE_BYTES: usize = 384 * 1024;
const INLINE_BYTES: usize = 24 * 1024;
const ANSWER_INLINE_BYTES: usize = 256 * 1024;
const DETAIL_CHUNK_BYTES: usize = 32 * 1024;
const SEARCH_ROWS: usize = 128;
const DETAIL_CACHE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Default)]
pub(super) struct DetailCache(Mutex<CacheState>);

#[derive(Default)]
struct CacheState {
    generation: u64,
    detail: Option<Detail>,
}

struct Detail {
    agent: AgentId,
    seq: u64,
    revision: String,
    json: Arc<String>,
}

impl DetailCache {
    fn lookup(
        &self,
        agent: &AgentId,
        seq: u64,
        revision: &str,
        continuation: bool,
    ) -> (u64, Option<Arc<String>>) {
        let state = self.0.lock().unwrap();
        let cached = state
            .detail
            .as_ref()
            .filter(|detail| {
                continuation
                    && &detail.agent == agent
                    && detail.seq == seq
                    && detail.revision == revision
            })
            .map(|detail| detail.json.clone());
        (state.generation, cached)
    }

    fn keep(&self, agent: &AgentId, seq: u64, revision: &str, json: &Arc<String>, generation: u64) {
        if json.len() <= DETAIL_CACHE_BYTES {
            let mut state = self.0.lock().unwrap();
            if state.generation == generation {
                state.detail = Some(Detail {
                    agent: agent.clone(),
                    seq,
                    revision: revision.to_owned(),
                    json: json.clone(),
                });
            }
        }
    }

    fn finish(&self, json: &Arc<String>) {
        let mut state = self.0.lock().unwrap();
        if state
            .detail
            .as_ref()
            .is_some_and(|detail| Arc::ptr_eq(&detail.json, json))
        {
            state.detail.take();
        }
    }

    fn invalidate_from(&self, agent: &AgentId, seq: u64) {
        let mut state = self.0.lock().unwrap();
        // An in-flight read must not republish a copy made before the rewind.
        state.generation = state.generation.wrapping_add(1);
        if state
            .detail
            .as_ref()
            .is_some_and(|detail| &detail.agent == agent && detail.seq >= seq)
        {
            state.detail.take();
        }
    }
}

fn detail_id(json: &str) -> String {
    let mut revision = DefaultHasher::new();
    json.hash(&mut revision);
    format!("{:016x}", revision.finish())
}

fn utf8_end(text: &str, max_bytes: usize) -> usize {
    let mut end = text.len().min(max_bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn clip(text: &mut String, remaining: &mut usize) {
    let end = utf8_end(text, *remaining);
    text.truncate(end);
    *remaining -= end;
}

fn preview(seq: u64, mut item: AcpItem, json: &str, revision: u64) -> AcpHistoryRow {
    let heavy_tool = match &item {
        AcpItem::Tool(tool) => {
            tool.output.as_ref().is_some_and(|text| text.len() > 4096)
                || tool.detail.as_ref().is_some_and(|text| text.len() > 4096)
                || tool.diff.as_ref().is_some_and(|diff| {
                    diff.new.len() + diff.old.as_ref().map_or(0, String::len) > 4096
                })
        }
        _ => false,
    };
    let inline = if matches!(item, AcpItem::Assistant { .. }) {
        ANSWER_INLINE_BYTES
    } else {
        INLINE_BYTES
    };
    if json.len() <= inline && !heavy_tool {
        return AcpHistoryRow {
            seq,
            item,
            detail_id: None,
            revision,
        };
    }
    // Leave the original row untouched. A preview is rendered by the same
    // item views; details use the original JSON and its content revision.
    let mut remaining = 8 * 1024;
    match &mut item {
        AcpItem::User {
            text,
            attachments,
            rewind,
        } => {
            clip(text, &mut remaining);
            attachments.clear();
            if rewind
                .as_ref()
                .and_then(|point| point.after.as_ref())
                .is_some_and(|after| after.len() > 256)
            {
                *rewind = None;
            }
        }
        AcpItem::Assistant { text } | AcpItem::Thought { text } | AcpItem::Notice { text, .. } => {
            clip(text, &mut remaining);
        }
        AcpItem::Tool(tool) => {
            let AcpTool {
                id,
                title,
                kind,
                status,
                detail,
                diff,
                output,
            } = tool;
            clip(id, &mut 256);
            clip(title, &mut 1024);
            clip(kind, &mut 128);
            clip(status, &mut 128);
            // Do not display a partial diff as an actual file change.
            *diff = None;
            for text in [output, detail].into_iter().flatten() {
                clip(text, &mut remaining);
            }
        }
        AcpItem::Plan { entries } => {
            entries.truncate(12);
            for entry in entries {
                clip(&mut entry.content, &mut remaining);
                clip(&mut entry.priority, &mut remaining);
                clip(&mut entry.status, &mut remaining);
            }
        }
    }
    AcpHistoryRow {
        seq,
        item,
        detail_id: Some(detail_id(json)),
        revision,
    }
}

fn matches(item: AcpItem, needle: &str) -> bool {
    let includes = |text: &str| text.to_lowercase().contains(needle);
    match item {
        AcpItem::User { text, .. }
        | AcpItem::Assistant { text }
        | AcpItem::Thought { text }
        | AcpItem::Notice { text, .. } => includes(&text),
        AcpItem::Tool(tool) => {
            includes(&tool.title)
                || tool.detail.as_deref().is_some_and(includes)
                || tool.output.as_deref().is_some_and(includes)
                || tool.diff.is_some_and(|diff| {
                    includes(&diff.path)
                        || includes(&diff.new)
                        || diff.old.as_deref().is_some_and(includes)
                })
        }
        AcpItem::Plan { .. } => false,
    }
}

fn seq_bound(seq: u64) -> Result<i64> {
    i64::try_from(seq).context("Chat history position is out of range")
}

impl Daemon {
    pub(super) fn acp_truncate_history(&self, agent: &AgentId, from_seq: u64) -> Result<()> {
        let mut revision = self.acp.history_order.lock().unwrap();
        self.acp.persist.flush(&self.store, agent);
        self.store.delete_acp_items_from(agent, from_seq)?;
        self.acp.history_detail.invalidate_from(agent, from_seq);
        *revision = revision.saturating_add(1);
        self.broadcast(ServerEvent::AcpTruncated {
            agent: agent.clone(),
            from_seq,
        });
        Ok(())
    }

    pub(crate) fn acp_history_page(
        &self,
        req_id: u64,
        agent: AgentId,
        before: Option<u64>,
        after: Option<u64>,
        around: Option<u64>,
    ) -> Result<ServerEvent> {
        let (bound, ascending) = match (before, after, around) {
            (None, None, None) => (i64::MAX, false),
            (Some(before), None, None) => (seq_bound(before)? - 1, false),
            (None, Some(after), None) => (seq_bound(after)?, true),
            (None, None, Some(around)) => (seq_bound(around)?, false),
            _ => bail!("Only one chat history position can be used at a time"),
        };
        // The watermark covers exactly the mutations visible to this read.
        // Queued live events at or below it cannot replace these rows.
        let revision = self.acp.history_order.lock().unwrap();
        self.acp.persist.sync(&self.store, &agent);
        let mut items = Vec::new();
        let mut bytes = 0;
        self.store
            .visit_acp_rows(&agent, bound, ascending, |seq, json| {
                if items.len() == PAGE_ROWS {
                    return Ok(false);
                }
                let item =
                    serde_json::from_str(json).context("Could not read the stored chat message")?;
                let row = preview(seq, item, json, *revision);
                bytes += encoded_len(&row)?;
                if bytes > PAGE_BYTES {
                    return Ok(false);
                }
                items.push(row);
                Ok(true)
            })?;
        if !ascending {
            items.reverse();
        }
        if let Some(around) = around {
            ensure!(
                items.last().is_some_and(|row| row.seq == around),
                "This chat message no longer exists"
            );
        }
        let first = self.store.first_acp_seq(&agent)?;
        let last = self.store.last_acp_seq(&agent)?;
        drop(revision);
        let has_older = first.is_some_and(|seq| {
            seq < items
                .first()
                .map_or(after.unwrap_or(0).saturating_add(1), |row| row.seq)
        });
        let has_newer = last
            > items.last().map_or_else(
                || before.map_or_else(|| after.unwrap_or(last), |before| before.saturating_sub(1)),
                |row| row.seq,
            );
        let reply = ServerEvent::AcpHistoryPage {
            req_id,
            agent,
            items,
            has_older,
            has_newer,
        };
        ensure!(
            encoded_len(&reply)? <= MAX_FRAME_LEN as usize,
            "Chat history page cannot fit in a reply"
        );
        Ok(reply)
    }

    pub(crate) fn acp_history_detail(
        &self,
        req_id: u64,
        agent: AgentId,
        seq: u64,
        revision: String,
        offset: u64,
    ) -> Result<ServerEvent> {
        let cache = &self.acp.history_detail;
        // First chunk checks the live row. Continuations for that revision can
        // read the immutable copy instead of rehashing the whole row per chunk.
        let (generation, cached) = cache.lookup(&agent, seq, &revision, offset != 0);
        let json = if let Some(json) = cached {
            json
        } else {
            self.acp.persist.sync(&self.store, &agent);
            let json = self
                .store
                .acp_item(&agent, seq_bound(seq)?)?
                .context("This chat message no longer exists")?;
            ensure!(
                detail_id(&json) == revision,
                "Chat message changed; open the latest details"
            );
            Arc::new(json)
        };
        let offset = usize::try_from(offset)?;
        let remaining = json.get(offset..).context("Invalid chat detail position")?;
        let end = offset + utf8_end(remaining, DETAIL_CHUNK_BYTES);
        if end == json.len() {
            cache.finish(&json);
        } else {
            cache.keep(&agent, seq, &revision, &json, generation);
        }
        let reply = ServerEvent::AcpHistoryDetail {
            req_id,
            agent,
            seq,
            detail_id: revision,
            chunk: json[offset..end].to_owned(),
            next_offset: (end < json.len()).then_some(end as u64),
        };
        ensure!(
            encoded_len(&reply)? <= MAX_FRAME_LEN as usize,
            "Chat detail cannot fit in a reply"
        );
        Ok(reply)
    }

    pub(crate) fn acp_history_search(
        &self,
        req_id: u64,
        agent: AgentId,
        query: String,
        after: Option<u64>,
    ) -> Result<ServerEvent> {
        ensure!(
            query.len() <= MAX_ACP_SEARCH_QUERY_BYTES,
            "Chat search text is too long"
        );
        self.acp.persist.sync(&self.store, &agent);
        let mut hits = Vec::new();
        let mut next_after = None;
        let needle = query.to_lowercase();
        if !needle.is_empty() {
            let mut scanned = 0;
            let mut bytes = 0;
            let mut last_scanned = after;
            self.store.visit_acp_rows(
                &agent,
                seq_bound(after.unwrap_or(0))?,
                true,
                |seq, json| {
                    if scanned >= SEARCH_ROWS || bytes >= PAGE_BYTES {
                        next_after = last_scanned;
                        return Ok(false);
                    }
                    bytes += json.len();
                    scanned += 1;
                    last_scanned = Some(seq);
                    if matches(
                        serde_json::from_str(json)
                            .context("Could not search a stored chat message")?,
                        &needle,
                    ) {
                        hits.push(seq);
                    }
                    Ok(true)
                },
            )?;
        }
        let reply = ServerEvent::AcpHistorySearch {
            req_id,
            agent,
            matches: hits,
            next_after,
        };
        ensure!(
            encoded_len(&reply)? <= MAX_FRAME_LEN as usize,
            "Chat search cannot fit in a reply"
        );
        Ok(reply)
    }

    pub(crate) fn acp_legacy_reply(
        &self,
        req_id: u64,
        agent: AgentId,
        after: u64,
    ) -> Result<ServerEvent> {
        self.acp.persist.sync(&self.store, &agent);
        let mut items = Vec::new();
        let mut bytes = encoded_len(&ServerEvent::AcpTranscript {
            req_id,
            agent: agent.clone(),
            items: Vec::new(),
        })? + 4;
        self.store.visit_acp_rows(&agent, seq_bound(after)?, true, |seq, json| {
            let row = AcpItemAt { seq, item: serde_json::from_str(json).context("Could not read the stored chat message")? };
            bytes += encoded_len(&row)?;
            ensure!(bytes <= MAX_FRAME_LEN as usize, "Chat history is too large for this desktop version. Update Berth to load it in pages.");
            items.push(row);
            Ok(true)
        })?;
        Ok(ServerEvent::AcpTranscript {
            req_id,
            agent,
            items,
        })
    }
}

/// Adapt full internal rows only at the socket boundary.
pub(crate) fn live_event(event: ServerEvent, paged_history: bool) -> ServerEvent {
    let ServerEvent::AcpHistoryItem { agent, row } = event else {
        return event;
    };
    let AcpHistoryRow {
        seq,
        item,
        revision,
        ..
    } = *row;
    if paged_history {
        if let Ok(json) = serde_json::to_string(&item) {
            return ServerEvent::AcpHistoryItem {
                agent,
                row: Box::new(preview(seq, item, &json, revision)),
            };
        }
    } else {
        let event = ServerEvent::AcpItem {
            agent: agent.clone(),
            seq,
            item: Box::new(item),
        };
        if encoded_len(&event).is_ok_and(|bytes| bytes <= MAX_FRAME_LEN as usize) {
            return event;
        }
    }
    ServerEvent::Error {
        req_id: None,
        message: format!("A chat item in session {agent} could not be displayed. Update Berth to load chat details on demand."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::replay::daemon_in;

    async fn fixture() -> (tempfile::TempDir, Arc<Daemon>, AgentId) {
        let tmp = tempfile::tempdir().unwrap();
        let (daemon, worktree, _) = daemon_in(tmp.path()).await.unwrap();
        let agent = AgentId::generate();
        daemon
            .store
            .insert_acp_agent(&agent, &worktree, "History fixture", "mock", false, None)
            .unwrap();
        (tmp, daemon, agent)
    }

    fn emit(daemon: &Daemon, agent: &AgentId, seq: u64, item: AcpItem) {
        daemon.acp_emit(agent, vec![AcpItemAt { seq, item }], None);
    }

    fn page(event: ServerEvent) -> (Vec<AcpHistoryRow>, bool, bool) {
        let ServerEvent::AcpHistoryPage {
            items,
            has_older,
            has_newer,
            ..
        } = event
        else {
            panic!("expected history page");
        };
        (items, has_older, has_newer)
    }

    #[tokio::test]
    async fn tail_and_older_pages_keep_all_stored_rows_in_order() {
        let (_tmp, daemon, agent) = fixture().await;
        let body = "Here is an ordinary build output line, with no error.\n".repeat(145);
        for seq in 1..=146 {
            emit(
                &daemon,
                &agent,
                seq,
                AcpItem::Assistant {
                    text: format!("Message {seq}\n{body}"),
                },
            );
        }

        let (mut current, mut older, newer) = page(
            daemon
                .acp_history_page(1, agent.clone(), None, None, None)
                .unwrap(),
        );
        assert!(
            current.len() < PAGE_ROWS,
            "the byte budget filled before the row count"
        );
        assert!(older && !newer);
        let mut seqs = Vec::new();
        loop {
            let before = current[0].seq;
            seqs.splice(0..0, current.into_iter().map(|row| row.seq));
            if !older {
                break;
            }
            let (rows, has_older, has_newer) = page(
                daemon
                    .acp_history_page(1, agent.clone(), Some(before), None, None)
                    .unwrap(),
            );
            assert!(has_newer);
            current = rows;
            older = has_older;
        }
        assert_eq!(seqs, (1..=146).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn page_revision_orders_delayed_updates_to_the_same_sequence() {
        let (_tmp, daemon, agent) = fixture().await;
        let mut events = daemon.events.subscribe();
        emit(
            &daemon,
            &agent,
            1,
            AcpItem::Assistant { text: "One".into() },
        );
        emit(
            &daemon,
            &agent,
            1,
            AcpItem::Assistant {
                text: "One two".into(),
            },
        );

        let (rows, ..) = page(
            daemon
                .acp_history_page(1, agent.clone(), None, None, None)
                .unwrap(),
        );
        let [snapshot] = rows.as_slice() else {
            panic!("expected one upserted row");
        };
        let row = |event| match live_event(event, true) {
            ServerEvent::AcpHistoryItem { row, .. } => row,
            _ => panic!("expected live history item"),
        };
        let old = row(events.try_recv().unwrap());
        let latest = row(events.try_recv().unwrap());
        assert_eq!((old.seq, latest.seq, snapshot.seq), (1, 1, 1));
        assert!(old.revision < snapshot.revision);
        assert_eq!(latest.revision, snapshot.revision);
        assert_eq!(latest.item, snapshot.item);
        assert_ne!(old.item, snapshot.item);

        daemon.acp_truncate_history(&agent, 1).unwrap();
        assert!(daemon
            .acp_history_page(1, agent, None, None, Some(1))
            .is_err());
    }

    #[tokio::test]
    async fn find_and_detail_use_original_unicode_outside_loaded_history() {
        let (_tmp, daemon, agent) = fixture().await;
        let tool = AcpItem::Tool(AcpTool {
            title: "Test report".into(),
            output: Some(format!("{}Завершено", "🧪éλ".repeat(12_000))),
            ..AcpTool::default()
        });
        emit(&daemon, &agent, 1, tool.clone());
        for seq in 2..=(PAGE_ROWS as u64 + 2) {
            emit(
                &daemon,
                &agent,
                seq,
                AcpItem::Assistant {
                    text: format!("Message {seq}"),
                },
            );
        }
        let (tail, ..) = page(
            daemon
                .acp_history_page(1, agent.clone(), None, None, None)
                .unwrap(),
        );
        assert_eq!(tail.len(), PAGE_ROWS);
        assert!(!tail.iter().any(|row| row.seq == 1));

        let matches = daemon
            .acp_history_search(1, agent.clone(), "завершено".into(), None)
            .unwrap();
        assert!(
            matches!(matches, ServerEvent::AcpHistorySearch { matches, .. } if matches == vec![1])
        );
        let (target, ..) = page(
            daemon
                .acp_history_page(1, agent.clone(), None, None, Some(1))
                .unwrap(),
        );
        let preview = &target[0];
        let revision = preview.detail_id.as_ref().unwrap();
        assert_ne!(preview.item, tool);

        let mut offset = 0;
        let mut parts = 0;
        let mut original = String::new();
        loop {
            let event = daemon
                .acp_history_detail(1, agent.clone(), 1, revision.clone(), offset)
                .unwrap();
            let ServerEvent::AcpHistoryDetail {
                chunk, next_offset, ..
            } = event
            else {
                panic!("expected detail chunk");
            };
            assert!(chunk.len() <= DETAIL_CHUNK_BYTES);
            original.push_str(&chunk);
            parts += 1;
            let Some(next) = next_offset else {
                break;
            };
            assert!(next > offset);
            offset = next;
        }
        assert!(parts > 1);
        assert_eq!(serde_json::from_str::<AcpItem>(&original).unwrap(), tool);

        let first = daemon
            .acp_history_detail(1, agent.clone(), 1, revision.clone(), 0)
            .unwrap();
        let ServerEvent::AcpHistoryDetail {
            next_offset: Some(next),
            ..
        } = first
        else {
            panic!("expected an open continuation");
        };
        daemon.acp_truncate_history(&agent, 1).unwrap();
        assert!(daemon
            .acp_history_detail(2, agent, 1, revision.clone(), next)
            .is_err());
    }
}
