use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use berth_core::platform::NoWindow;
use serde::Deserialize;

const CONNECTORS_FILE: &str = "connectors.json";
const SECRETS_FILE: &str = "secrets.json";
const KEYRING_SERVICE: &str = "berth";
const BERTH_HOME_VAR: &str = "BERTH_HOME";
const BERTH_HOME_DIR: &str = ".berth";
const CLI_TIMEOUT: Duration = Duration::from_secs(15);
const JIRA_TOKEN_VAR: &str = "JIRA_API_TOKEN";

#[derive(Debug, Deserialize)]
struct Record {
    id: String,
    kind: String,
    base_url: String,
    auth: String,
    #[serde(default)]
    email: Option<String>,
}

fn berth_home() -> Option<PathBuf> {
    berth_core::env::non_empty(BERTH_HOME_VAR)
        .map(PathBuf::from)
        .or_else(|| berth_core::platform::profile_home().map(|home| home.join(BERTH_HOME_DIR)))
}

fn records() -> Vec<Record> {
    let Some(path) = berth_home().map(|dir| dir.join(CONNECTORS_FILE)) else {
        return Vec::new();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split('/').next()?.trim().to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

fn saved_secret(id: &str) -> Option<String> {
    let from_keyring = keyring::Entry::new(KEYRING_SERVICE, id)
        .ok()
        .and_then(|entry| entry.get_password().ok());
    from_keyring.or_else(|| {
        let path = berth_home()?.join(SECRETS_FILE);
        let text = std::fs::read_to_string(path).ok()?;
        let secrets: BTreeMap<String, String> = serde_json::from_str(&text).ok()?;
        secrets.get(id).cloned()
    })
}

async fn cli_token(program: &str, args: &[&str]) -> Result<String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .no_window();
    let output = tokio::time::timeout(CLI_TIMEOUT, command.output())
        .await
        .map_err(|_| {
            anyhow!(
                "`{program}` gave no token within {}s",
                CLI_TIMEOUT.as_secs()
            )
        })?
        .with_context(|| format!("cannot run `{program}`"))?;
    let token = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || token.is_empty() {
        bail!("`{program}` is signed out");
    }
    Ok(token)
}

pub(crate) async fn gitlab_token(host: &str) -> Result<String> {
    let record = records()
        .into_iter()
        .find(|r| r.kind == "gitlab" && host_of(&r.base_url).as_deref() == Some(host));
    if let Some(record) = &record {
        if record.auth == "token" {
            return saved_secret(&record.id).ok_or_else(|| {
                anyhow!(
                    "the GitLab connector `{}` has no saved token: sign in again in Settings > Connectors",
                    record.id
                )
            });
        }
    }
    cli_token("glab", &["config", "get", "token", "--host", host])
        .await
        .with_context(|| {
            format!("no GitLab connector for {host} with a token, and `glab config get token` gave none")
        })
}

pub(crate) async fn jira_auth(host: &str) -> Result<super::jira::JiraAuth> {
    use super::jira::JiraAuth;
    let record = records()
        .into_iter()
        .find(|r| r.kind == "jira" && host_of(&r.base_url).as_deref() == Some(host));
    if let Some(record) = record {
        let token = saved_secret(&record.id).ok_or_else(|| {
            anyhow!(
                "the Jira connector `{}` has no saved token: sign in again in Settings > Connectors",
                record.id
            )
        })?;
        return Ok(match record.email {
            Some(email) => JiraAuth::Basic { email, token },
            None => JiraAuth::Token(token),
        });
    }
    berth_core::env::non_empty(JIRA_TOKEN_VAR)
        .map(JiraAuth::Token)
        .ok_or_else(|| anyhow!("no Jira connector for {host}, and {JIRA_TOKEN_VAR} is not set"))
}

pub(crate) async fn github_token(host: &str) -> Result<String> {
    let record = records()
        .into_iter()
        .find(|r| r.kind == "github" && host_of(&r.base_url).as_deref() == Some(host));
    if let Some(record) = &record {
        if record.auth == "token" {
            return saved_secret(&record.id).ok_or_else(|| {
                anyhow!(
                    "the GitHub connector `{}` has no saved token: sign in again in Settings > Connectors",
                    record.id
                )
            });
        }
    }
    cli_token("gh", &["auth", "token", "--hostname", host])
        .await
        .context("no GitHub connector with a token, and `gh auth token` gave none")
}
