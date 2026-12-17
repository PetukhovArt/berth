use berth_core::env;
use berth_hub::client::HubClient;
use berth_hub::AdminChange;
use serde_json::{json, Value};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn cli(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_berth"));
    command
        .env(env::DATA_DIR, root.join("data"))
        .env(env::RUNTIME_DIR, root.join("runtime"))
        .env("BERTH_HOME", root.join("home"))
        .env("BERTH_SECRETS", "file")
        .env_remove(env::AGENT_ID)
        .env_remove(berth_core::legacy::AGENT_ID);
    command
}

fn run(root: &Path, args: &[&str]) -> Output {
    cli(root).args(args).output().unwrap()
}

fn ok(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn disabled_channels_block_writes_to_the_embedded_hub() {
    let tmp = tempfile::tempdir().unwrap();
    check_channel_writes(tmp.path(), json!({}));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disabled_channels_block_daemon_writes_to_the_team_hub() {
    let tmp = tempfile::tempdir().unwrap();
    let hub = berth_hub::serve(
        &tmp.path().join("team.db"),
        ([127, 0, 0, 1], 0).into(),
        None,
        None,
    )
    .await
    .unwrap();
    let url = format!("http://{}", hub.addr);
    let (member, token) = HubClient::pair(&url, "tester").await.unwrap();
    HubClient::new(&url, &hub.admin_token)
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member,
            role: "member".into(),
        })
        .await
        .unwrap();
    let config = json!({ "hub_url": url, "hub_token": token });
    check_channel_writes(tmp.path(), config);
    hub.task.abort();
}

fn check_channel_writes(root: &Path, mut settings: Value) {
    let config = root.join("data/config.json");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let mut set_channels = |enabled| {
        settings["channels"] = json!(enabled);
        std::fs::write(&config, settings.to_string()).unwrap();
    };
    set_channels(true);
    let _daemon = Daemon(
        cli(root)
            .args(["daemon", "--foreground"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !run(root, &["channel", "list"]).status.success() {
        assert!(Instant::now() < deadline, "the daemon did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    let contents = || {
        let output = ok(run(root, &["channel", "read", "existing"]));
        serde_json::from_str::<Value>(&output).unwrap()["events"].clone()
    };
    ok(run(root, &["channel", "open", "existing"]));
    ok(run(root, &["channel", "post", "existing", "before"]));
    let before = contents();
    assert_eq!(before[0]["content"], "before");

    set_channels(false);
    let opening = run(root, &["channel", "open", "new"]);
    let posting = run(root, &["channel", "post", "existing", "disabled"]);
    let noting = run(root, &["channel", "note", "existing", "disabled"]);
    let entry = ok(run(root, &["post", "--channel", "existing", "disabled"]));
    let list = ok(run(root, &["channel", "list"]));
    let list: Value = serde_json::from_str(&list).unwrap();
    let keys: Vec<_> = list["channels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|channel| channel["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["existing"]);
    assert_eq!(contents(), before);
    assert!(entry.contains("Channels are off"), "{entry}");
    for output in [opening, posting, noting] {
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            !output.status.success() && error.contains("Channels are off"),
            "{error}"
        );
    }

    set_channels(true);
    ok(run(root, &["channel", "open", "new"]));
    ok(run(root, &["channel", "post", "existing", "after"]));
    assert_eq!(contents()[1]["content"], "after");
}
