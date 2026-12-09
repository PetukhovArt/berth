use std::sync::Arc;

use berth_core::watcher::{Event, EventKind, ScheduleDue, WebhookCalled};

use crate::messenger::Bridge;
use crate::registry::Daemon;

pub(crate) async fn react(daemon: &Arc<Daemon>, bridge: &Arc<Bridge>, event: Event) {
    match event.kind {
        EventKind::ScheduleDue(ScheduleDue { trigger, .. })
        | EventKind::WebhookCalled(WebhookCalled { trigger, .. }) => daemon.spawn_fire(trigger),
        EventKind::MessengerMessage(message) => daemon.take_telegram_message(bridge, message).await,
        EventKind::HubMention(mention) => daemon.queue_mention(mention),
        EventKind::TrackerIssueClosed(change) | EventKind::TrackerIssueReleased(change) => {
            daemon.end_coordinators_of(&change.issue.key)
        }
        other => tracing::debug!(kind = other.name(), id = %event.id, "event has no reaction"),
    }
}
