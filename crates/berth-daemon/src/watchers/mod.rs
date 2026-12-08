mod react;

use std::sync::Arc;

use berth_core::watcher::{BoxFuture, Dispatch, Emitter, Event, Watcher};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::hub_stream::HubPush;
use crate::messenger::{Bridge, TelegramWatcher};
use crate::registry::Daemon;
use crate::team::MentionWatcher;
use crate::triggers::{ScheduleWatcher, WebhookWatcher};

struct Dispatcher {
    daemon: Arc<Daemon>,
    bridge: Arc<Bridge>,
}

impl Dispatch for Dispatcher {
    fn dispatch(&self, event: Event) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            tracing::info!(
                kind = event.kind.name(),
                source = %event.source,
                id = %event.id,
                "event"
            );
            crate::rule_outbox::forward(&self.daemon.store, &event);
            react::react(&self.daemon, &self.bridge, event).await
        })
    }
}

pub(crate) async fn start(
    daemon: &Arc<Daemon>,
    config: &Config,
    hub_push: Arc<HubPush>,
    bridge: Arc<Bridge>,
) {
    let mut watchers: Vec<Box<dyn Watcher>> = vec![
        Box::new(ScheduleWatcher::new(daemon.clone())),
        Box::new(MentionWatcher::new(daemon.clone(), hub_push)),
        Box::new(TelegramWatcher::new(daemon.clone())),
        Box::new(crate::tracker::watcher::TrackerWatcher::new(daemon.clone())),
        Box::new(crate::front_door::FrontDoor::new(daemon.clone())),
        Box::new(crate::tracker::forge_watch::ForgeWatcher::new(
            daemon.clone(),
        )),
    ];
    match WebhookWatcher::bind(daemon.clone(), config).await {
        Ok(Some(webhooks)) => watchers.push(Box::new(webhooks)),
        Ok(None) => {}
        Err(e) => tracing::warn!(error = %e, "webhook listener not started"),
    }
    let to = Arc::new(Dispatcher {
        daemon: daemon.clone(),
        bridge,
    });
    spawn_all(&daemon.shutdown, watchers, to);
}

fn spawn_all(
    shutdown: &CancellationToken,
    watchers: Vec<Box<dyn Watcher>>,
    to: Arc<dyn Dispatch>,
) -> Vec<JoinHandle<()>> {
    watchers
        .into_iter()
        .map(|watcher| {
            let emit = Emitter::new(watcher.source(), to.clone());
            let shutdown = shutdown.clone();
            tokio::spawn(async move {
                tokio::select! {
                    _ = shutdown.cancelled() => {}
                    _ = watcher.run(emit) => {}
                }
            })
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod testing {
    use berth_core::watcher::{BoxFuture, Dispatch, Emitter, Event, Source};
    use tokio::sync::mpsc;

    pub(crate) struct Recorder(pub(crate) mpsc::UnboundedSender<Event>);

    impl Dispatch for Recorder {
        fn dispatch(&self, event: Event) -> BoxFuture<'_, ()> {
            let _ = self.0.send(event);
            Box::pin(async {})
        }
    }

    pub(crate) fn recording(source: Source) -> (Emitter, mpsc::UnboundedReceiver<Event>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Emitter::new(source, std::sync::Arc::new(Recorder(tx))), rx)
    }

    pub(crate) async fn settle() {
        for _ in 0..16 {
            tokio::task::yield_now().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use berth_core::merge_watch::MergeRequestRef;
    use berth_core::watcher::{Conflicts, EventKind, Source, EVENT_VERSION};

    use super::*;
    use crate::hooks::HookEnv;
    use crate::store::Store;

    fn conflicts() -> EventKind {
        EventKind::ForgeConflicts(Conflicts {
            merge_request: MergeRequestRef {
                connector: "gitlab".into(),
                project: "g/p".into(),
                number: 7,
            },
            label: "!7".into(),
            target_branch: "main".into(),
        })
    }

    struct FakeWatcher;

    impl Watcher for FakeWatcher {
        fn source(&self) -> Source {
            Source::new("fake", "one")
        }

        fn run(self: Box<Self>, emit: Emitter) -> BoxFuture<'static, ()> {
            Box::pin(async move {
                emit.emit("fake:1", 42, conflicts()).await;
                std::future::pending::<()>().await
            })
        }
    }

    #[tokio::test]
    async fn a_new_watcher_needs_only_registration() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();
        let handles = spawn_all(
            &shutdown,
            vec![Box::new(FakeWatcher)],
            Arc::new(testing::Recorder(tx)),
        );

        let event = rx.recv().await.unwrap();
        assert_eq!(event.v, EVENT_VERSION);
        assert_eq!(event.source, Source::new("fake", "one"));
        assert_eq!(event.id, "fake:1");
        assert_eq!(event.at_ms, 42);
        assert_eq!(event.kind, conflicts());

        shutdown.cancel();
        for handle in handles {
            handle.await.unwrap();
        }
    }

    #[tokio::test]
    async fn an_event_with_no_reaction_is_logged_not_fatal() {
        let daemon = Daemon::new(
            Arc::new(Store::open_in_memory().unwrap()),
            HookEnv {
                port: 0,
                token: String::new(),
            },
        );
        let dispatcher = Dispatcher {
            daemon,
            bridge: Arc::default(),
        };
        let event = Event {
            v: EVENT_VERSION,
            id: "fake:1".into(),
            source: Source::new("fake", "one"),
            at_ms: 1,
            kind: conflicts(),
        };
        dispatcher.dispatch(event.clone()).await;
        dispatcher.dispatch(event).await;
    }
}
