use berth_core::env;
use berth_daemon::channels;
use berth_daemon::embedded_hub;
use berth_daemon::hooks::HookEnv;
use berth_daemon::registry::Daemon;
use berth_daemon::store::Store;
use berth_hub::client::HubClient;
use std::net::SocketAddr;
use std::sync::Arc;

#[tokio::test(flavor = "multi_thread")]
async fn channels_made_before_joining_stay_listed_and_readable() {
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
    channels::post_to_channel(&store, &key, "written before joining", &None)
        .await
        .unwrap();
    assert!(channels::list_local_channels().await.unwrap().is_empty());

    let team_dir = tempfile::tempdir().unwrap();
    let team = berth_hub::serve(
        &team_dir.path().join("team.db"),
        SocketAddr::from(([127, 0, 0, 1], 0)),
        None,
        None,
    )
    .await
    .unwrap();
    let url = format!("http://{}", team.addr);
    let (_member, token) = HubClient::pair(&url, "laptop").await.unwrap();
    std::fs::write(
        data.path().join("config.json"),
        serde_json::json!({ "hub_url": url, "hub_token": token }).to_string(),
    )
    .unwrap();

    let local = channels::list_local_channels().await.unwrap();
    assert!(local.iter().any(|c| c.key == "PROJ-1"), "{local:?}");
    let events = channels::read_local_channel("PROJ-1", 0).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].content, "written before joining");
    assert!(events[0].from_me);

    daemon.shutdown.cancel();
    team.task.abort();
}
