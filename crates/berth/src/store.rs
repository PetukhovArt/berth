use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};
use berth_core::{ClientRequest, ServerEvent};
use serde_json::Value;

use crate::channel::{call, own_agent};
use crate::client::{runtime, ONE_SHOT_REQ_ID};

pub(crate) fn hub_reply(request: ClientRequest) -> Result<Value> {
    runtime()?.block_on(async {
        let ServerEvent::Hub { json, .. } = call(request).await? else {
            bail!("unexpected reply");
        };
        Ok(serde_json::from_str(&json)?)
    })
}

pub(crate) fn hub_name(hub: &str) -> &str {
    if hub == "embedded" {
        "this machine"
    } else {
        hub
    }
}

pub fn run_sync(json: bool) -> Result<()> {
    let synced = hub_reply(ClientRequest::SyncHubStore {
        req_id: ONE_SHOT_REQ_ID,
    })?;
    let mut failed = 0;
    for hub in synced.as_array().cloned().unwrap_or_default() {
        let name = hub_name(hub["hub"].as_str().unwrap_or_default()).to_owned();
        match (hub["head"].as_str(), hub["error"].as_str()) {
            (_, Some(error)) => {
                failed += 1;
                if !json {
                    eprintln!("{name}: {error}");
                }
            }
            (Some(head), None) => {
                if !json {
                    println!("{name}: at {}", &head[..head.len().min(12)]);
                }
            }
            (None, None) => {
                if !json {
                    println!("{name}: the Hub Store is empty");
                }
            }
        }
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": failed == 0,
                "hubs": synced,
            }))?
        );
        if failed > 0 {
            std::process::exit(1);
        }
        return Ok(());
    }
    if failed > 0 {
        bail!(
            "fetching the Hub Store failed on {failed} hub(s): berth reads the last fetched copy"
        );
    }
    Ok(())
}

const EMBEDDED: &str = "embedded";
const DEFAULT_DIR: &str = "hub-store";
const GIT_MISSING: &str =
    "berth store clone runs git, and no `git` program was found: install git 2.9 or newer";

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum CloneHub {
    Personal,
    Team,
}

fn credential_helper() -> Result<String> {
    let exe = std::env::current_exe().context("cannot find the berth program")?;
    let exe = exe.display().to_string().replace('\\', "/");
    Ok(format!("!\"{exe}\" store credential"))
}

fn pick(stores: &[Value], hub: Option<CloneHub>) -> Result<&Value> {
    let personal = |s: &&Value| s["hub"].as_str() == Some(EMBEDDED);
    let team = |s: &&Value| s["hub"].as_str().is_some_and(|hub| hub != EMBEDDED);
    let found = match hub {
        Some(CloneHub::Personal) => stores.iter().find(personal),
        Some(CloneHub::Team) => stores.iter().find(team),
        None => stores
            .iter()
            .find(team)
            .or_else(|| stores.iter().find(personal)),
    };
    match (found, hub) {
        (Some(store), _) => Ok(store),
        (None, Some(CloneHub::Team)) => bail!("no team hub: sign in to one with `berth hub` first"),
        (None, _) => bail!("nothing is saved in the Hub Store on this machine yet"),
    }
}

pub fn run_clone(dir: Option<PathBuf>, hub: Option<CloneHub>, json: bool) -> Result<()> {
    let git_runs = Command::new("git")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok();
    if !git_runs {
        bail!(GIT_MISSING);
    }
    let stores = hub_reply(ClientRequest::HubStores {
        req_id: ONE_SHOT_REQ_ID,
    })?;
    let stores = stores.as_array().cloned().unwrap_or_default();
    let store = pick(&stores, hub)?;
    let hub_key = store["hub"].as_str().unwrap_or_default();
    let Some(url) = store["url"].as_str() else {
        bail!(
            "the daemon named no address for the Hub Store of {}",
            hub_name(hub_key)
        );
    };
    let dir = dir.unwrap_or_else(|| PathBuf::from(DEFAULT_DIR));
    let personal = hub_key == EMBEDDED;
    let mut git = Command::new("git");
    git.env("GIT_TERMINAL_PROMPT", "0").arg("clone");
    if json {
        git.stdout(Stdio::null());
    }
    if !personal {
        git.args(["-c", "credential.helper="])
            .arg("-c")
            .arg(format!("credential.helper={}", credential_helper()?))
            .args(["-c", "credential.useHttpPath=true"]);
        if let Some(ca) = store["ca"].as_str() {
            git.arg("-c").arg(format!("http.sslCAInfo={ca}"));
        }
    }
    git.arg("--").arg(url).arg(&dir);
    let status = git.status().context(GIT_MISSING)?;
    if !status.success() {
        bail!("git could not clone the Hub Store of {}", hub_name(hub_key));
    }
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "hub": hub_key,
                "dir": dir.display().to_string(),
            })
        );
    } else if personal {
        println!(
            "cloned the Hub Store of this machine into {} to read: a push there is refused, so change it with `berth definitions apply`",
            dir.display()
        );
    } else {
        println!(
            "cloned the Hub Store of {} into {}: git pull and git push there sign in through berth",
            hub_name(hub_key),
            dir.display()
        );
    }
    Ok(())
}

pub fn run_credential(action: &str) -> Result<()> {
    let mut fields = HashMap::new();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once('=') {
            fields.insert(key.to_owned(), value.to_owned());
        }
    }
    if action != "get" {
        return Ok(());
    }
    let (Some(protocol), Some(host)) = (fields.get("protocol"), fields.get("host")) else {
        return Ok(());
    };
    let url = match fields.get("path") {
        Some(path) => format!("{protocol}://{host}/{path}"),
        None => format!("{protocol}://{host}"),
    };
    let found = hub_reply(ClientRequest::StoreCredential {
        req_id: ONE_SHOT_REQ_ID,
        url,
        agent: own_agent(),
    })?;
    let (Some(username), Some(password)) = (found["username"].as_str(), found["password"].as_str())
    else {
        return Ok(());
    };
    let mut out = std::io::stdout().lock();
    writeln!(out, "username={username}")?;
    writeln!(out, "password={password}")?;
    Ok(())
}
