use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use berth_core::apps::{
    self, AppChange, AppManifest, Scope, BASE_FILE, HTML_PUBLISH_MAX, INDEX_FILE, MANIFEST_FILE,
};
use berth_core::ClientRequest;
use serde_json::Value;

use crate::client::ONE_SHOT_REQ_ID;
use crate::store::{hub_name, hub_reply};

const NEW_DEFAULT_FILE: &str = "default.html";
const STARTER_HTML: &str = include_str!("app_starter.html");

fn folder_name(dir: &Path) -> Result<String> {
    let absolute =
        std::path::absolute(dir).with_context(|| format!("cannot resolve {}", dir.display()))?;
    absolute
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .with_context(|| format!("{} has no folder name", dir.display()))
}

fn title_of(name: &str) -> String {
    let words = name.replace('-', " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => words,
    }
}

fn starter_manifest(name: &str) -> String {
    format!(
        "v: 1\nname: {name}\ntitle: {}\nscope: personal\nbridge: {}\npermissions: [sessions.read]\n",
        title_of(name),
        apps::BRIDGE_VERSION
    )
}

pub fn run_new(dir: &Path, name: Option<String>, json: bool) -> Result<()> {
    let name = match name {
        Some(name) => name,
        None => folder_name(dir)?,
    };
    let manifest_text = starter_manifest(&name);
    if let Err(errors) = apps::parse_app(&manifest_text, None) {
        let reasons: Vec<String> = errors.iter().map(|error| error.message.clone()).collect();
        bail!("cannot start an App named `{name}`: {}", reasons.join("; "));
    }
    let manifest_path = dir.join(MANIFEST_FILE);
    let index_path = dir.join(INDEX_FILE);
    for path in [&manifest_path, &index_path] {
        if path.exists() {
            bail!(
                "{} exists already: start the App in an empty folder",
                path.display()
            );
        }
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let html = STARTER_HTML
        .replace("{{title}}", &title_of(&name))
        .replace("{{name}}", &name);
    std::fs::write(&manifest_path, manifest_text)
        .with_context(|| format!("cannot write {}", manifest_path.display()))?;
    std::fs::write(&index_path, html)
        .with_context(|| format!("cannot write {}", index_path.display()))?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "name": name,
                "dir": dir.display().to_string(),
            })
        );
    } else {
        println!(
            "started App `{name}` in {}: edit {INDEX_FILE}, list the permissions it uses in {MANIFEST_FILE}, then run `berth apps check {}`",
            dir.display(),
            dir.display()
        );
    }
    Ok(())
}

fn read_manifest(dir: &Path, folder: &str) -> Result<AppManifest> {
    let file = dir.join(MANIFEST_FILE);
    let text = std::fs::read_to_string(&file)
        .with_context(|| format!("cannot read {}", file.display()))?;
    apps::parse_app(&text, Some(folder)).or_else(|errors| {
        for error in &errors {
            if error.line > 0 {
                eprintln!("{}:{error}", file.display());
            } else {
                eprintln!("{}: {error}", file.display());
            }
        }
        bail!(
            "{} is not a valid App manifest: {} problem{}",
            file.display(),
            errors.len(),
            if errors.len() == 1 { "" } else { "s" }
        )
    })
}

fn stray_files(dir: &Path) -> Result<Vec<String>> {
    let mut stray = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if ![MANIFEST_FILE, INDEX_FILE, BASE_FILE, NEW_DEFAULT_FILE].contains(&name.as_str()) {
            stray.push(name);
        }
    }
    stray.sort();
    Ok(stray)
}

fn read_app(dir: &Path) -> Result<(AppManifest, String, Option<String>)> {
    let folder = folder_name(dir)?;
    let manifest = read_manifest(dir, &folder)?;
    let index = dir.join(INDEX_FILE);
    let html = std::fs::read_to_string(&index).with_context(|| {
        format!(
            "cannot read {}: an App is one {INDEX_FILE}",
            index.display()
        )
    })?;
    if let Some(why) = apps::html_problem(&html, HTML_PUBLISH_MAX) {
        bail!("{}: {why}", index.display());
    }
    let stray = stray_files(dir)?;
    if !stray.is_empty() {
        bail!(
            "{} holds {}: an App folder holds only {MANIFEST_FILE} and {INDEX_FILE} (and {BASE_FILE} and {NEW_DEFAULT_FILE} in a rebase folder), with scripts and styles inline",
            dir.display(),
            stray
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let base = std::fs::read_to_string(dir.join(NEW_DEFAULT_FILE)).ok();
    Ok((manifest, html, base))
}

pub fn run_check(dir: &Path, json: bool) -> Result<()> {
    let (manifest, html, _) = read_app(dir)?;
    let version = &apps::app_version(&manifest, &html)[..12];
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "dir": dir.display().to_string(),
                "name": manifest.name,
                "scope": manifest.scope,
                "bridge": manifest.bridge,
                "permissions": manifest.permissions,
                "version": version,
            })
        );
        return Ok(());
    }
    let permissions = if manifest.permissions.is_empty() {
        "no permissions".to_owned()
    } else {
        manifest.permissions.join(", ")
    };
    println!(
        "{}: App `{}` is valid, {} on App Bridge {}, {permissions}, version {version}",
        dir.display(),
        manifest.name,
        manifest.scope,
        manifest.bridge
    );
    Ok(())
}

fn short(value: &Value) -> &str {
    let text = value.as_str().unwrap_or_default();
    &text[..text.len().min(12)]
}

fn waits_for_owner(reply: &Value) -> Option<String> {
    reply["waits"].as_str().map(berth_core::host_text::plain)
}

fn change(change: &AppChange) -> Result<Value> {
    hub_reply(ClientRequest::ChangeApp {
        req_id: ONE_SHOT_REQ_ID,
        change_json: serde_json::to_string(change)?,
        agent: crate::channel::own_agent(),
    })
}

pub fn run_publish(dir: &Path, json: bool) -> Result<()> {
    let (manifest, html, base) = read_app(dir)?;
    let name = manifest.name.clone();
    let scope = manifest.scope.to_string();
    let published = change(&AppChange::Publish {
        manifest,
        html,
        base,
    })?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "name": name,
                "scope": scope,
                "result": published,
            }))?
        );
        return Ok(());
    }
    if let Some(waits) = waits_for_owner(&published) {
        println!("{waits}");
        return Ok(());
    }
    println!(
        "published App `{name}` ({scope}) on {}, version {}",
        hub_name(published["hub"].as_str().unwrap_or_default()),
        short(&published["version"])
    );
    Ok(())
}

pub fn run_list(json: bool) -> Result<()> {
    let listed = hub_reply(ClientRequest::ListApps {
        req_id: ONE_SHOT_REQ_ID,
        workspace: None,
    })?;
    let listed = listed.as_array().cloned().unwrap_or_default();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "apps": listed,
            }))?
        );
        return Ok(());
    }
    if listed.is_empty() {
        println!("no Apps: publish one with `berth apps publish <dir>`, or fetch with `berth store sync`");
    }
    for entry in &listed {
        let text = |key: &str| entry[key].as_str().unwrap_or("-").to_owned();
        if let Some(error) = entry["error"].as_str() {
            println!("{}  {}  unreadable: {error}", text("scope"), text("name"));
            continue;
        }
        let permissions: Vec<&str> = entry["permissions"]
            .as_array()
            .map(|listed| listed.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let behind = if entry["behind"] == true {
            ", behind: `berth apps rebase`"
        } else {
            ""
        };
        let fork = entry["fork"]["of"]
            .as_str()
            .map(|of| format!("  fork of {of}{behind}"))
            .unwrap_or_default();
        println!(
            "{}  {}  {}  {}  {}{fork}",
            text("scope"),
            text("name"),
            text("title"),
            if permissions.is_empty() {
                "-".to_owned()
            } else {
                permissions.join(",")
            },
            short(&entry["version"])
        );
    }
    Ok(())
}

pub fn run_rm(scope: String, name: String, json: bool) -> Result<()> {
    let parsed: Scope = serde_json::from_value(Value::String(scope.clone()))
        .map_err(|_| anyhow!("scope `{scope}` is not `personal`, `workspace:<id>` or `org`"))?;
    let deleted = change(&AppChange::Delete {
        scope: parsed,
        name: name.clone(),
    })?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "scope": scope,
                "name": name,
                "result": deleted,
            }))?
        );
        return Ok(());
    }
    if let Some(waits) = waits_for_owner(&deleted) {
        println!("{waits}");
        return Ok(());
    }
    println!("deleted App `{name}` ({scope})");
    Ok(())
}

pub fn run_fork(name: String, json: bool) -> Result<()> {
    let forked = change(&AppChange::Fork { name: name.clone() })?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "name": name,
                "result": forked,
            }))?
        );
        return Ok(());
    }
    if let Some(waits) = waits_for_owner(&forked) {
        println!("{waits}");
        return Ok(());
    }
    println!(
        "forked the default App `{name}` into {} on the hub on this machine",
        forked["folder"].as_str().unwrap_or_default()
    );
    Ok(())
}

pub fn run_rebase(name: String, json: bool) -> Result<()> {
    let rebased = change(&AppChange::Rebase { name: name.clone() })?;
    if let Some(folder) = rebased["conflicts"].as_str() {
        bail!(
            "the default App and your fork of `{name}` both changed the same lines; nothing was saved. The marked {INDEX_FILE} is in {folder}, beside {BASE_FILE} and default.html"
        );
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "name": name,
                "result": rebased,
            }))?
        );
        return Ok(());
    }
    if let Some(waits) = waits_for_owner(&rebased) {
        println!("{waits}");
        return Ok(());
    }
    if rebased["up_to_date"] == true {
        println!("your fork of `{name}` is already based on the shipped default");
        return Ok(());
    }
    println!(
        "rebased your fork of `{name}` on the shipped default, version {}",
        short(&rebased["version"])
    );
    Ok(())
}
