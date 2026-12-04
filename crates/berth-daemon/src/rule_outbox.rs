use std::sync::Arc;

use anyhow::Result;
use berth_core::rules::filter::RuleEvent;
use berth_core::watcher::{Event, EventKind};
use berth_hub::client::HubClient;
use rusqlite::params;

use crate::store::Store;
use crate::triggers::now_ms;

const KEPT_FOR_MS: i64 = 24 * 60 * 60 * 1000;

static FLUSHING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) fn queue(store: &Store, event: &RuleEvent) -> Result<()> {
    store.conn().execute(
        "INSERT OR IGNORE INTO rule_outbox (id, event, queued_at) VALUES (?1, ?2, ?3)",
        params![event.id, serde_json::to_string(event)?, now_ms()],
    )?;
    Ok(())
}

pub(crate) fn send_soon(store: Arc<Store>, hub: Result<HubClient>) {
    if let Ok(hub) = hub {
        tokio::spawn(async move { flush(&store, &hub).await });
    }
}

pub(crate) fn forward(store: &Arc<Store>, event: &Event) {
    if !matches!(
        event.kind,
        EventKind::HubMention(_) | EventKind::MessengerMessage(_)
    ) {
        return;
    }
    match queue(store, &RuleEvent::from_event(event)) {
        Ok(()) => send_soon(store.clone(), crate::embedded_hub::client()),
        Err(e) => tracing::warn!(id = %event.id, error = %e, "queueing an Event for rules failed"),
    }
}

fn queued(store: &Store) -> Result<Vec<(String, RuleEvent)>> {
    let conn = store.conn();
    let expired = conn.execute(
        "DELETE FROM rule_outbox WHERE queued_at < ?1",
        [now_ms() - KEPT_FOR_MS],
    )?;
    if expired > 0 {
        tracing::warn!(expired, "dropped Events the hub did not take for a day");
    }
    let mut st = conn.prepare("SELECT id, event FROM rule_outbox ORDER BY queued_at, id")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut events = Vec::new();
    for row in rows {
        let (id, event) = row?;
        events.push((id, serde_json::from_str(&event)?));
    }
    Ok(events)
}

pub(crate) async fn flush(store: &Store, hub: &HubClient) {
    let _one = FLUSHING.lock().await;
    let events = match queued(store) {
        Ok(events) => events,
        Err(e) => {
            tracing::warn!(error = %e, "reading the Events queued for rules failed");
            return;
        }
    };
    for (id, event) in events {
        if let Err(e) = hub.rule_inbound(&event).await {
            tracing::debug!(id = %id, error = %e, "the hub did not take an Event yet");
            return;
        }
        if let Err(e) = store
            .conn()
            .execute("DELETE FROM rule_outbox WHERE id = ?1", [&id])
        {
            tracing::warn!(id = %id, error = %e, "forgetting a delivered Event failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use berth_core::rules::parse_rule;
    use berth_core::watcher::Source;

    use super::*;

    const RULE: &str = "v: 1
name: on mention
trigger: { on: hub.mention }
reaction:
  steps:
    - send_prompt: { to: { agent: a }, text: go }
";

    #[tokio::test]
    async fn the_same_event_delivered_twice_starts_one_run() {
        let dir = tempfile::tempdir().unwrap();
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let served = berth_hub::serve(&dir.path().join("hub.db"), addr, None, None)
            .await
            .unwrap();
        let store = Store::open_in_memory().unwrap();
        let hub = crate::embedded_hub::owner(&store, &served).await.unwrap();
        let rule = serde_json::to_value(parse_rule(RULE).unwrap()).unwrap();
        hub.publish_rule(&rule).await.unwrap();
        let refused = HubClient::new(&format!("http://{}", served.addr), "not-a-token").unwrap();
        let down = HubClient::new("http://127.0.0.1:1", "x").unwrap();
        let event = RuleEvent {
            id: "hub:embedded:7:a".into(),
            source: Source::new("hub", ""),
            at_ms: 1,
            kind: "hub.mention".into(),
            payload: serde_json::json!({}),
        };
        let queued = || -> i64 {
            store
                .conn()
                .query_row("SELECT COUNT(*) FROM rule_outbox", [], |r| r.get(0))
                .unwrap()
        };

        queue(&store, &event).unwrap();
        flush(&store, &down).await;
        flush(&store, &refused).await;
        assert_eq!(queued(), 1, "an Event the hub did not take was dropped");
        assert!(hub.rule_dispatch().await.unwrap().is_empty());

        flush(&store, &hub).await;
        assert_eq!(queued(), 0, "an Event the hub took stays queued");
        queue(&store, &event).unwrap();
        flush(&store, &hub).await;

        assert_eq!(queued(), 0);
        assert_eq!(hub.rule_dispatch().await.unwrap().len(), 1);
    }
}
