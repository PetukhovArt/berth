use crate::{client, sessions};
use anyhow::{anyhow, bail, ensure, Context, Result};
use berth_core::{paths, platform, PROTOCOL_VERSION};
use berth_daemon::{acp::providers, config::Config};
use clap::Subcommand;
use serde_json::{json, Value};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

#[derive(Subcommand)]
pub enum Command {
    #[command(about = "Show daemon connectivity and session counts without starting it")]
    Status,
    #[command(about = "Check daemon connectivity, local config and Git availability")]
    Doctor,
    #[command(about = "Show this CLI's version and daemon protocol number")]
    Version,
    #[command(about = "Inspect the local daemon configuration without printing secrets")]
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    #[command(about = "Classify recent log lines without printing their contents")]
    Logs {
        #[arg(required_unless_present = "daemon", conflicts_with = "daemon")]
        session: Option<String>,
        #[arg(long, help = "Read the local daemon log instead of agent stderr")]
        daemon: bool,
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
    },
}

#[derive(Subcommand)]
pub enum ConfigCommand {
    #[command(about = "Read a public flag, number or session timeout, including defaults")]
    Get { key: String },
    #[command(about = "Check config.json syntax, field types and session timeouts")]
    Validate,
}

pub fn run(command: Command) -> Result<()> {
    sessions::finish(match command {
        Command::Version => Ok(json!({
            "ok": true, "version": env!("CARGO_PKG_VERSION"), "protocol": PROTOCOL_VERSION
        })),
        Command::Status => snapshot().map(|tree| {
            let mut active = std::collections::BTreeMap::new();
            for agent in tree.agents.iter().filter(|a| a.alive) {
                *active.entry(agent.status.as_str()).or_insert(0usize) += 1;
            }
            json!({
                "ok": true, "daemon": "connected", "protocol": PROTOCOL_VERSION,
                "workspaces": tree.workspaces.len(), "projects": tree.projects.len(),
                "worktrees": tree.worktrees.len(), "agents_alive": active.values().sum::<usize>(),
                "alive_by_status": active
            })
        }),
        Command::Doctor => doctor(),
        Command::Config { command } => {
            config(&paths::config_path()).and_then(|(cfg, source)| match command {
                ConfigCommand::Get { key } => Ok(json!({
                    "ok": true, "key": key, "value": public_value(&cfg, &key)?
                })),
                ConfigCommand::Validate => Ok(json!({"ok": true, "source": source})),
            })
        }
        Command::Logs { session, limit, .. } => logs(session.as_deref(), limit as usize),
    })
}

fn snapshot() -> Result<sessions::Snapshot> {
    client::runtime()?.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let stream = client::try_connect()
                .await
                .map_err(|_| anyhow!("daemon unreachable"))?;
            let mut conn = client::handshake(stream)
                .await
                .map_err(|_| anyhow!("daemon handshake failed; check the protocol version"))?;
            sessions::snapshot(&mut conn)
                .await
                .map_err(|_| anyhow!("daemon snapshot unavailable"))
        })
        .await
        .context("daemon did not respond within 5 seconds")?
    })
}

fn doctor() -> Result<Value> {
    let mut issues = Vec::new();
    if let Err(error) = config(&paths::config_path()) {
        issues.push(error.to_string());
    }
    if platform::resolve_program("git").is_none() {
        issues.push("git not found on PATH".into());
    }
    if let Err(error) = snapshot() {
        issues.push(error.to_string());
    }
    ensure!(issues.is_empty(), "{}", issues.join("; "));
    Ok(json!({"ok": true, "daemon": "connected", "config": "valid", "git": "found"}))
}

fn config(path: &Path) -> Result<(Config, &'static str)> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((Config::default(), "defaults"))
        }
        Err(_) => bail!("cannot read config.json"),
    };
    ensure!(
        bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{'),
        "config.json must be a JSON object"
    );
    let cfg: Config = serde_json::from_slice(&bytes).map_err(|e| {
        anyhow!(
            "invalid config.json at line {}, column {}",
            e.line(),
            e.column()
        )
    })?;
    for (key, value) in [
        ("session_idle_timeout", &cfg.session_idle_timeout),
        ("session_archive_after", &cfg.session_archive_after),
    ] {
        let value = value.trim();
        if value == "0" || value.eq_ignore_ascii_case("off") {
            continue;
        }
        let unit = match value.as_bytes().last().map(u8::to_ascii_lowercase) {
            Some(b's') => 1,
            Some(b'm') => 60,
            Some(b'h') => 3600,
            Some(b'd') => 86400,
            _ => bail!("invalid {key}: use off, 0 or a duration such as 5m"),
        };
        let valid = value[..value.len() - 1]
            .trim()
            .parse::<u64>()
            .ok()
            .and_then(|n| n.checked_mul(unit))
            .is_some();
        ensure!(valid, "invalid {key}: use off, 0 or a duration such as 5m");
    }
    Ok((cfg, "config.json"))
}

fn public_value(cfg: &Config, key: &str) -> Result<Value> {
    Ok(match key {
        "git_init_on_create" => json!(cfg.git_init_on_create),
        "prewarm" => json!(cfg.prewarm),
        "session_idle_timeout" => json!(cfg.session_idle_timeout),
        "session_archive_after" => json!(cfg.session_archive_after),
        "restore_sessions" => json!(cfg.restore_sessions),
        "claude_limits" => json!(cfg.claude_limits),
        "grok_limits" => json!(cfg.grok_limits),
        "webhooks" => json!(cfg.webhooks),
        "webhook_port" => json!(cfg.webhook_port),
        "webhook_expose" => json!(cfg.webhook_expose),
        "channel_chain_limit" => json!(cfg.channel_chain_limit),
        "checkpoints_claude" => json!(cfg.checkpoints_claude),
        "turn_summary" => json!(cfg.turn_summary),
        "channels" => json!(cfg.channels),
        "continue_after_limit" => json!(cfg.continue_after_limit),
        "suggested_prompts" => json!(cfg.suggested_prompts),
        "machine_max_agents" => json!(cfg.machine_max_agents),
        _ => {
            bail!("unknown or private setting; only flags, numbers and session timeouts are public")
        }
    })
}

pub fn check_profiles() -> Result<()> {
    sessions::finish(config(&paths::config_path()).map(|(cfg, _)| {
        let rows: Vec<_> = providers::chat_profiles(&cfg.providers)
            .map(|profile| {
                let found = platform::resolve_program(&profile.command).is_some();
                json!({"id": profile.id, "found": found})
            })
            .collect();
        json!({"ok": true, "profiles": rows})
    }))
}

fn logs(session: Option<&str>, limit: usize) -> Result<Value> {
    let path = if let Some(query) = session {
        let tree = snapshot()?;
        let agent = sessions::find_any_session(&tree.agents, query)
            .map_err(|_| anyhow!("ambiguous session; use its full agent id"))?
            .context("session not found")?;
        let id = agent.id.as_str();
        ensure!(
            !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric()),
            "invalid agent id"
        );
        paths::acp_log_path(id)
    } else {
        paths::daemon_log_path()
    };
    let mut reader = std::fs::File::open(path).context("cannot open log")?;
    let len = reader.metadata()?.len();
    let start = len.saturating_sub(1024 * 1024);
    reader.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    reader.take(len - start).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let lines = if start == 0 {
        &*text
    } else {
        text.split_once('\n').map_or("", |(_, tail)| tail)
    };
    let mut entries: Vec<_> = lines.lines().rev().take(limit).map(classify).collect();
    entries.reverse();
    Ok(
        json!({"ok": true, "source": if session.is_some() {"agent"} else {"daemon"}, "entries": entries}),
    )
}

fn classify(line: &str) -> &'static str {
    let lower = line.to_ascii_lowercase();
    for marker in [
        "panic",
        "fatal",
        "rate limit",
        "permission denied",
        "unauthorized",
        "timed out",
        "timeout",
        "error",
        "warn",
        "info",
        "debug",
        "trace",
    ] {
        if lower.contains(marker) {
            return marker;
        }
    }
    "other"
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn log_source_is_required_and_exclusive() {
        for args in [
            vec!["berth", "logs"],
            vec!["berth", "logs", "--daemon", "session"],
            vec!["berth", "logs", "--daemon", "--limit", "0"],
        ] {
            assert!(crate::Cli::try_parse_from(args).is_err());
        }
        assert!(crate::Cli::try_parse_from(["berth", "logs", "agent", "--limit", "1"]).is_ok());
        assert!(crate::Cli::try_parse_from(["berth", "logs", "--daemon"]).is_ok());
    }

    #[test]
    fn config_and_log_output_exclude_free_text_even_on_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("config.json");
        assert_eq!(config(&file).unwrap().1, "defaults");
        std::fs::write(&file, r#"{"webhook_port":4321,"hub_token":"private"}"#).unwrap();
        let (cfg, _) = config(&file).unwrap();
        assert_eq!(public_value(&cfg, "webhook_port").unwrap(), 4321);
        for key in ["hub_token", "providers", "container_env", "private"] {
            assert!(public_value(&cfg, key).is_err());
        }
        for raw in [
            r#"{"prewarm":"private"}"#,
            r#"{"session_idle_timeout":"private"}"#,
            r#"{"session_archive_after":"18446744073709551615d"}"#,
            "[]",
        ] {
            std::fs::write(&file, raw).unwrap();
            assert!(!config(&file).unwrap_err().to_string().contains("private"));
        }
        assert_eq!(classify("ERROR credentials=private"), "error");
        assert_eq!(classify("credentials=private"), "other");
    }
}
