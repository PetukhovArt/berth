use berth_core::env;
use berth_core::platform::NoWindow;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(15);

fn cli(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_berth"));
    command
        .no_window()
        .env(env::DATA_DIR, root.join("data"))
        .env(env::RUNTIME_DIR, root.join("runtime"))
        .env("HOME", root.join("home"))
        .env("BERTH_SECRETS", "file")
        .env_remove(env::AGENT_ID)
        .env_remove(berth_core::legacy::AGENT_ID);
    command
}

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run(root: &Path, args: &[&str]) -> Value {
    let output = cli(root).args(args).output().unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn setup(root: &Path) -> Daemon {
    let provider = json!({
        "driver": "acp",
        "command": std::env::current_exe().unwrap(),
        "args": ["mock_agent", "--exact", "--nocapture", "--quiet", "mock-acp"]
    });
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::create_dir_all(root.join("data")).unwrap();
    std::fs::write(
        root.join("data/config.json"),
        json!({
            "providers": {"acp": {"antigravity": provider, "codex": provider}},
            "channels": false
        })
        .to_string(),
    )
    .unwrap();
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        vec!["init", "-b", "main"],
        vec![
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@test",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "base",
        ],
    ] {
        let output = Command::new("git")
            .no_window()
            .current_dir(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
    let daemon = Daemon(
        cli(root)
            .args(["daemon", "--foreground"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + WAIT;
    while !cli(root)
        .args(["channel", "list"])
        .output()
        .unwrap()
        .status
        .success()
    {
        assert!(Instant::now() < deadline, "the daemon did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = cli(root)
        .args(["add", repo.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    daemon
}

fn wait_for_reply(root: &Path, agent: &str, prompt: &str) {
    let deadline = Instant::now() + WAIT;
    let reply = format!("reply to {prompt}");
    loop {
        let transcript = run(root, &["transcript", agent]);
        let messages = transcript["messages"].as_array().unwrap();
        if messages
            .iter()
            .any(|message| message["role"] == "assistant" && message["text"] == reply)
        {
            assert!(messages
                .iter()
                .any(|message| message["role"] == "user" && message["text"] == prompt));
            return;
        }
        assert!(
            Instant::now() < deadline,
            "prompt was not delivered: {transcript}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn chat_start_submits_the_initial_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let _daemon = setup(root);
    for (kind, backend) in [("antigravity", Some("--chat")), ("codex", None)] {
        let mut args = vec!["start", "repo", "/jig start the task", "--kind", kind];
        args.extend(backend);
        let started = run(root, &args);
        wait_for_reply(
            root,
            started["session"]["id"].as_str().unwrap(),
            "/jig start the task",
        );
    }
    assert!(cli(root).arg("kill").output().unwrap().status.success());
}

#[test]
fn coordinate_two_chats_by_id_and_end_only_the_selected_session() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let _daemon = setup(root);
    let first = run(root, &["start", "repo", "first", "--profile", "codex"]);
    let second = run(
        root,
        &["start", "repo", "second", "--profile", "antigravity"],
    );
    let a = first["session"]["id"].as_str().unwrap();
    let b = second["session"]["id"].as_str().unwrap();
    let result = run(root, &["wait", a, b, "--all", "--timeout", "15s"]);
    assert_eq!(result["sessions"].as_array().unwrap().len(), 2);
    for (id, reply) in [(a, "reply to first"), (b, "reply to second")] {
        let last = run(root, &["transcript", id, "--last"]);
        assert_eq!(last["messages"][0]["text"], reply);
    }
    let preview = run(root, &["end-session", a, "--now", "--dry-run"]);
    assert_eq!(preview["dry_run"], true);
    assert_eq!(run(root, &["inspect", a])["session"]["alive"], true);
    assert_eq!(run(root, &["end-session", a, "--now"])["accepted"], true);
    assert_eq!(run(root, &["inspect", a])["session"]["ended"], true);
    let active = run(root, &["sessions", "--status", "idle", "--project", "repo"]);
    let rows = active["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{active}");
    assert_eq!(rows[0]["id"], b);
    assert!(cli(root).arg("kill").output().unwrap().status.success());
}

#[test]
fn chat_send_submits_the_message() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let _daemon = setup(root);
    let started = run(
        root,
        &["start", "repo", "first prompt", "--kind", "codex", "--chat"],
    );
    let agent = started["session"]["id"].as_str().unwrap();
    wait_for_reply(root, agent, "first prompt");
    let draft = cli(root)
        .args(["send", agent, "draft", "--no-enter"])
        .output()
        .unwrap();
    assert!(!draft.status.success(), "{draft:?}");
    let sent = run(root, &["send", agent, "/jig next prompt"]);
    assert_eq!(sent["submitted"], true);
    assert_eq!(sent["bytes"], "/jig next prompt".len());
    wait_for_reply(root, agent, "/jig next prompt");
    let ended = run(root, &["end", agent, "--json"]);
    assert_eq!(ended["ok"], true);
    assert_eq!(ended["ended"], true);
    let listed = run(root, &["sessions", "--all"]);
    assert!(listed["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["id"] == agent && s["ended"] == true));
    let stopped = run(root, &["daemon", "stop", "--json"]);
    assert_eq!(stopped["ok"], true);
    assert_eq!(stopped["stopped"], true);
}

#[test]
fn mock_agent() {
    if !std::env::args().any(|arg| arg == "mock-acp") {
        return;
    }
    let mut stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let result = match request["method"].as_str().unwrap() {
            "initialize" => {
                json!({"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []})
            }
            "session/new" => json!({"sessionId": "mock-1"}),
            "session/prompt" => {
                let text = request["params"]["prompt"][0]["text"].as_str().unwrap();
                writeln!(stdout, "{}", json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "mock-1", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": format!("reply to {text}")}}}})).unwrap();
                json!({"stopReason": "end_turn"})
            }
            method => panic!("unexpected method {method}"),
        };
        writeln!(
            stdout,
            "{}",
            json!({"jsonrpc": "2.0", "id": request["id"], "result": result})
        )
        .unwrap();
        stdout.flush().unwrap();
    }
    std::process::exit(0);
}
