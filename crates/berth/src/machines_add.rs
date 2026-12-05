use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};
use berth_hub::AdminChange;
use serde_json::{json, Map, Value};

use crate::client::runtime;

const INSTALL: &str = "PATH=\"$HOME/.local/bin:$PATH\"; command -v berth >/dev/null 2>&1 || curl -fsSL https://raw.githubusercontent.com/PetukhovArt/berth/main/install.sh | sh >&2";
const APPROVED_ROLE: &str = "member";

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn remote_line(hub_url: &str, name: &str) -> String {
    format!(
        "{INSTALL}; berth hub pair {} {} --save && berth socket >/dev/null",
        quoted(hub_url),
        quoted(name)
    )
}

pub(crate) fn save_hub(url: &str, token: &str) -> Result<()> {
    let path = berth_core::paths::config_path();
    let mut config: Map<String, Value> = match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .with_context(|| format!("{} is not a JSON object", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
    };
    config.insert("hub_url".into(), json!(url));
    config.insert("hub_token".into(), json!(token));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    berth_core::platform::owner_only(&mut options);
    let mut file = options
        .open(&path)
        .with_context(|| format!("write {}", path.display()))?;
    berth_core::platform::restrict_to_owner(&file)?;
    file.write_all(serde_json::to_string_pretty(&Value::Object(config))?.as_bytes())?;
    Ok(())
}

fn host_of(destination: &str) -> String {
    let host = destination
        .rsplit_once('@')
        .map_or(destination, |(_, host)| host);
    host.split(':').next().unwrap_or(host).to_owned()
}

fn over_ssh(destination: &str, line: &str) -> Result<String> {
    let output = Command::new("ssh")
        .args(["-o", "BatchMode=yes", "--", destination, line])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| anyhow!("could not run ssh: {e}"))?;
    let said = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if !output.status.success() {
        if said.contains("Permission denied") {
            bail!("ssh {destination} asks for a password or a key it does not have: set up key login first ({said})");
        }
        bail!("ssh {destination}: {said}");
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn run_add(destination: String, name: Option<String>) -> Result<()> {
    if destination.starts_with('-') {
        bail!("`{destination}` is not an ssh destination");
    }
    let config = berth_daemon::config::Config::load();
    let hub_url = config
        .hub_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .ok_or_else(|| {
            anyhow!("no team hub: set hub_url first; the hub on this machine listens on loopback only, so another machine cannot join it")
        })?
        .to_owned();
    let name = name
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| host_of(&destination));
    let printed = over_ssh(&destination, &remote_line(&hub_url, &name))?;
    let reply: Value = serde_json::from_str(printed.trim()).with_context(|| {
        format!("the host answered something other than its pairing: {printed}")
    })?;
    let id = reply["id"]
        .as_str()
        .ok_or_else(|| anyhow!("the host paired without an id: {reply}"))?
        .to_owned();
    let token = config.hub_token.clone().unwrap_or_default();
    let approved = runtime()?.block_on(async {
        crate::channel::hub_at(&hub_url, &token)?
            .admin_change(&AdminChange::SetRole {
                member: id.clone(),
                role: APPROVED_ROLE.into(),
            })
            .await
    });
    let next = match &approved {
        Ok(_) => "approved: the host registers as a Machine within a minute".to_owned(),
        Err(e) => format!(
            "waiting for approval ({e:#}): an admin runs `berth hub approve {hub_url} --admin-token <token> {id}`"
        ),
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "ok": true,
            "destination": destination,
            "name": name,
            "id": id,
            "approved": approved.is_ok(),
            "next": next,
        }))?
    );
    Ok(())
}
