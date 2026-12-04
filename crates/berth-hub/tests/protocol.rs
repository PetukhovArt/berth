use berth_hub::{serve_with, HubVersion, Options, PROTOCOL_HEADER, VERSION_HEADER};
use reqwest::StatusCode;

const N: u32 = 3;

async fn hub_at(protocol: u32) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let hub = serve_with(
        &dir.path().join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Options {
            admin_token: Some("admin-secret".into()),
            protocol,
            ..Options::default()
        },
    )
    .await
    .unwrap();
    (dir, format!("http://{}", hub.addr))
}

async fn pair_as(url: &str, protocol: Option<u32>) -> (StatusCode, String) {
    let mut request = reqwest::Client::new()
        .post(format!("{url}/pair"))
        .json(&serde_json::json!({ "name": "ann" }));
    if let Some(protocol) = protocol {
        request = request
            .header(PROTOCOL_HEADER, protocol.to_string())
            .header(VERSION_HEADER, "9.9.9");
    }
    let reply = request.send().await.unwrap();
    (reply.status(), reply.text().await.unwrap())
}

#[tokio::test]
async fn a_hub_takes_its_own_protocol_and_the_one_before_and_refuses_the_rest_in_words() {
    let (_dir, url) = hub_at(N).await;

    assert_eq!(pair_as(&url, Some(N)).await.0, StatusCode::OK);
    assert_eq!(pair_as(&url, Some(N - 1)).await.0, StatusCode::OK);

    let (status, body) = pair_as(&url, Some(N - 2)).await;
    assert_eq!(status, StatusCode::UPGRADE_REQUIRED);
    assert!(body.contains("hub protocol 3"), "{body}");
    assert!(
        body.contains("this berth is 9.9.9 (hub protocol 1)"),
        "{body}"
    );
    assert!(body.contains("update this berth to"), "{body}");

    let (status, body) = pair_as(&url, Some(N + 1)).await;
    assert_eq!(status, StatusCode::UPGRADE_REQUIRED);
    assert!(body.contains("update the hub to berth 9.9.9"), "{body}");

    let (status, body) = pair_as(&url, None).await;
    assert_eq!(status, StatusCode::UPGRADE_REQUIRED);
    assert!(body.contains("0.27 or older (hub protocol 0)"), "{body}");
}

#[tokio::test]
async fn the_refusal_carries_the_hub_protocol_for_a_daemon_to_read() {
    let (_dir, url) = hub_at(N).await;
    let reply = reqwest::Client::new()
        .get(format!("{url}/me"))
        .header(PROTOCOL_HEADER, "1")
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), StatusCode::UPGRADE_REQUIRED);
    assert_eq!(reply.headers()[PROTOCOL_HEADER], "3");
    assert!(reply.headers().contains_key(VERSION_HEADER));
}

#[tokio::test]
async fn the_version_and_browser_routes_are_never_refused() {
    let (_dir, url) = hub_at(N).await;
    let http = reqwest::Client::new();

    let reply = http.get(format!("{url}/version")).send().await.unwrap();
    assert_eq!(reply.status(), StatusCode::OK);
    let version: HubVersion = reply.json().await.unwrap();
    assert_eq!((version.protocol, version.accepts), (N, vec![N - 1, N]));

    for path in ["/auth/start", "/auth/callback"] {
        let reply = http.get(format!("{url}{path}")).send().await.unwrap();
        assert_ne!(reply.status(), StatusCode::UPGRADE_REQUIRED, "{path}");
    }
}

#[tokio::test]
async fn a_first_protocol_hub_still_takes_daemons_that_send_no_protocol() {
    let (_dir, url) = hub_at(1).await;
    assert_eq!(pair_as(&url, None).await.0, StatusCode::OK);
}
