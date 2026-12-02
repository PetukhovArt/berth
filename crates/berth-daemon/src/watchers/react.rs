use std::sync::Arc;

use berth_core::watcher::{Event, EventKind, ScheduleDue, WebhookCalled};

use crate::registry::Daemon;

pub(crate) async fn react(daemon: &Arc<Daemon>, event: Event) {
    match event.kind {
        EventKind::ScheduleDue(ScheduleDue { trigger, .. })
        | EventKind::WebhookCalled(WebhookCalled { trigger, .. }) => daemon.spawn_fire(trigger),
        EventKind::HubMention(mention) => daemon.queue_mention(mention),
        other => tracing::debug!(kind = other.name(), id = %event.id, "event has no reaction"),
    }
}
