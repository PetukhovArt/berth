use berth_core::env;
use berth_daemon::channels;
use berth_daemon::embedded_hub;
use berth_daemon::hooks::HookEnv;
use berth_daemon::registry::Daemon;
use berth_daemon::store::Store;
use std::sync::Arc;

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_opens_posts_and_reads_with_no_team_hub_configured() {
    let data = tempfile::tempdir().unwrap();
    std::env::set_var(env::DATA_DIR, data.path());
    let store = Arc::new(Store::open_in_memory().unwrap());
    let daemon = Daemon::new(
        store.clone(),
        HookEnv {
            port: 0,
            token: String::new(),
        },
    );
    embedded_hub::start(daemon.clone()).await;

    let key = daemon
        .open_channel(Some("PROJ-1".into()), None, false)
        .await
        .unwrap();
    let posted = channels::post_to_channel(&store, &key, "hello from this machine", &None)
        .await
        .unwrap();
    assert!(posted.from_me);

    let events = channels::read_channel(&store, &key, 0, &None)
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].content, "hello from this machine");

    let listed = channels::list_channels().await.unwrap();
    assert!(listed.iter().any(|c| c.key == "PROJ-1" && c.mine));
    assert!(store.embedded_hub_owner().unwrap().is_some());
    assert!(data.path().join("embedded-hub.db").exists());

    daemon.shutdown.cancel();
}
