use super::json_rpc::{read_result, write_message};
use crate::subscription_quota::QuotaWindow;
use berth_core::{codex_profiles, platform};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

const RPC_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_RPC_BYTES: u64 = 256 * 1024;
const UNAVAILABLE: &str = "Codex subscription usage is unavailable";

fn profile_home(profile: Option<&str>) -> Result<PathBuf, String> {
    let base = codex_profiles::default_home().ok_or_else(|| UNAVAILABLE.to_owned())?;
    let Some(id) = profile else { return Ok(base) };
    let home = codex_profiles::home(id).ok_or_else(|| UNAVAILABLE.to_owned())?;
    let dir = home.canonicalize().map_err(|_| UNAVAILABLE.to_owned())?;
    let root = berth_core::paths::data_dir()
        .canonicalize()
        .map_err(|_| UNAVAILABLE.to_owned())?;
    if dir != root.join("codex-profiles").join(id)
        || base.canonicalize().is_ok_and(|base| dir.starts_with(base))
        || !codex_profiles::auth_file_is_private(&dir)
    {
        return Err(UNAVAILABLE.to_owned());
    }
    let sqlite = dir.join("sqlite");
    if std::fs::symlink_metadata(&sqlite)
        .is_ok_and(|meta| !meta.is_dir() || platform::is_link(&meta))
    {
        return Err(UNAVAILABLE.to_owned());
    }
    Ok(platform::strip_verbatim_prefix(dir))
}

fn program() -> Option<(PathBuf, Option<PathBuf>)> {
    let resolved = platform::resolve_program("codex")?;
    if cfg!(windows)
        && resolved
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd"))
    {
        let parent = resolved.parent()?;
        let npm_script = parent.join("node_modules/@openai/codex/bin/codex.js");
        if npm_script.is_file() {
            let bundled_node = parent.join("node.exe");
            let node = if bundled_node.is_file() {
                bundled_node
            } else {
                platform::resolve_program("node")?
            };
            return Some((node, Some(npm_script)));
        }
    }
    Some((resolved, None))
}

pub(super) async fn read(profile: Option<&str>) -> Result<Vec<QuotaWindow>, String> {
    let home = profile_home(profile)?;
    let (binary, script) = program().ok_or_else(|| UNAVAILABLE.to_owned())?;
    let mut command = tokio::process::Command::new(binary);
    if let Some(script) = script {
        command.arg(script);
    }
    if profile.is_some() {
        command.args(["-c", codex_profiles::FILE_AUTH_ARG]);
        command.env(codex_profiles::SQLITE_ENV, home.join("sqlite"));
    }
    command
        .args(["-c", "model_provider=\"openai\""])
        .args(["app-server", "--listen", "stdio://"])
        .current_dir(&home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env(codex_profiles::HOME_ENV, &home)
        .kill_on_drop(true);
    for key in codex_profiles::AUTH_ENV {
        command.env_remove(key);
    }
    let mut child =
        crate::platform::spawn_tied(&mut command).map_err(|_| UNAVAILABLE.to_owned())?;
    let mut stdin = child.stdin.take().ok_or_else(|| UNAVAILABLE.to_owned())?;
    let stdout = child.stdout.take().ok_or_else(|| UNAVAILABLE.to_owned())?;
    let mut lines = BufReader::new(stdout.take(MAX_RPC_BYTES)).lines();
    let result =
        tokio::time::timeout(RPC_TIMEOUT, async {
            write_message(&mut stdin, json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"clientInfo": {"name": "berth", "version": env!("CARGO_PKG_VERSION")}}
        })).await?;
            read_result(&mut lines, 1).await?;
            write_message(&mut stdin, json!({"jsonrpc":"2.0","method":"initialized"})).await?;
            write_message(
                &mut stdin,
                json!({
                    "jsonrpc": "2.0", "id": 2, "method": "account/read",
                    "params": {"refreshToken": false}
                }),
            )
            .await?;
            let account = read_result(&mut lines, 2).await?;
            if account["account"]["type"].as_str() != Some("chatgpt") {
                return Err(io::Error::other(UNAVAILABLE));
            }
            write_message(
                &mut stdin,
                json!({
                    "jsonrpc": "2.0", "id": 3, "method": "account/rateLimits/read"
                }),
            )
            .await?;
            read_result(&mut lines, 3).await
        })
        .await;
    drop(stdin);
    if !matches!(
        tokio::time::timeout(Duration::from_millis(250), child.wait()).await,
        Ok(Ok(_))
    ) {
        let _ = child.start_kill();
        let _ = tokio::time::timeout(Duration::from_millis(500), child.wait()).await;
    }
    let value = result
        .map_err(|_| UNAVAILABLE.to_owned())?
        .map_err(|_| UNAVAILABLE.to_owned())?;
    let windows = parse_windows(&value);
    if windows.is_empty() {
        Err(UNAVAILABLE.to_owned())
    } else {
        Ok(windows)
    }
}

fn parse_windows(value: &Value) -> Vec<QuotaWindow> {
    let mut windows = Vec::new();
    let mut seen = BTreeSet::new();
    let indexed = value["rateLimitsByLimitId"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, snapshot)| (Some(id.as_str()), snapshot));
    for (key, snapshot) in std::iter::once((None, &value["rateLimits"])).chain(indexed) {
        let id = snapshot["limitId"].as_str().or(key).unwrap_or("codex");
        let group = (id != "codex").then(|| {
            snapshot["limitName"]
                .as_str()
                .filter(|name| !name.trim().is_empty())
                .or_else(|| snapshot["normalModelSlug"].as_str())
                .unwrap_or(id)
                .chars()
                .take(100)
                .collect::<String>()
        });
        for field in ["primary", "secondary"] {
            let item = &snapshot[field];
            let Some(used) = item["usedPercent"]
                .as_f64()
                .filter(|value| (0.0..=100.0).contains(value))
            else {
                continue;
            };
            if !seen.insert((id, field)) {
                continue;
            }
            let duration_minutes = item["windowDurationMins"]
                .as_u64()
                .and_then(|mins| mins.try_into().ok())
                .unwrap_or_default();
            let resets_at_ms = item["resetsAt"]
                .as_i64()
                .filter(|time| *time > 0)
                .and_then(|time| time.checked_mul(1000));
            windows.push(QuotaWindow {
                duration_minutes,
                remaining_percent: Some(100.0 - used),
                reset_at: None,
                used_usd: None,
                limit_usd: None,
                resets_at_ms,
                group: group.clone(),
                models: Vec::new(),
            });
        }
    }
    windows
}
