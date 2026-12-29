use std::path::Path;

use anyhow::{bail, Context, Result};
use berth_core::definitions::{self, Definition};
use berth_core::ClientRequest;
use serde_json::Value;

use crate::client::ONE_SHOT_REQ_ID;
use crate::store::{hub_name, hub_reply};

fn read_definition(file: &Path) -> Result<Definition> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
    let stem = file.file_stem().and_then(|stem| stem.to_str());
    definitions::parse_definition(&text, stem).or_else(|errors| {
        for error in &errors {
            if error.line > 0 {
                eprintln!("{}:{error}", file.display());
            } else {
                eprintln!("{}: {error}", file.display());
            }
        }
        bail!(
            "{} is not a valid Definition: {} problem{}",
            file.display(),
            errors.len(),
            if errors.len() == 1 { "" } else { "s" }
        )
    })
}

fn short(value: &Value) -> &str {
    let text = value.as_str().unwrap_or_default();
    &text[..text.len().min(12)]
}

pub fn run_apply(file: &Path, json: bool) -> Result<()> {
    let definition = read_definition(file)?;
    let published = hub_reply(ClientRequest::ApplyDefinition {
        req_id: ONE_SHOT_REQ_ID,
        definition_json: serde_json::to_string(&definition)?,
        agent: crate::channel::own_agent(),
    })?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "name": definition.name,
                "scope": definition.scope,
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
        "published Definition `{}` ({}) on {}, version {}",
        definition.name,
        definition.scope,
        hub_name(published["hub"].as_str().unwrap_or_default()),
        short(&published["version"])
    );
    Ok(())
}

fn waits_for_owner(reply: &Value) -> Option<String> {
    reply["waits"].as_str().map(berth_core::host_text::plain)
}

pub fn run_list(json: bool) -> Result<()> {
    let listed = hub_reply(ClientRequest::ListDefinitions {
        req_id: ONE_SHOT_REQ_ID,
        project: None,
    })?;
    let listed = listed.as_array().cloned().unwrap_or_default();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "definitions": listed,
            }))?
        );
        return Ok(());
    }
    if listed.is_empty() {
        println!("no Definitions: publish one with `berth definitions apply <file>`, or fetch with `berth store sync`");
    }
    for entry in &listed {
        let text = |key: &str| entry[key].as_str().unwrap_or("-").to_owned();
        if let Some(error) = entry["error"].as_str() {
            println!("{}  {}  unreadable: {error}", text("scope"), text("name"));
            continue;
        }
        println!(
            "{}  {}  {}  {}  {}  {}  {}",
            text("scope"),
            text("name"),
            text("harness"),
            text("model"),
            text("effort"),
            text("setup"),
            short(&entry["version"])
        );
    }
    Ok(())
}

pub fn run_rm(scope: String, name: String, json: bool) -> Result<()> {
    let deleted = hub_reply(ClientRequest::DeleteDefinition {
        req_id: ONE_SHOT_REQ_ID,
        scope: scope.clone(),
        name: name.clone(),
        agent: crate::channel::own_agent(),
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
    println!("deleted Definition `{name}` ({scope})");
    Ok(())
}

pub fn run_check(file: &Path, json: bool) -> Result<()> {
    let definition = read_definition(file)?;
    let version = &definitions::definition_version(&definition)[..12];
    if json {
        println!(
            "{}",
            serde_json::json!({
                "ok": true,
                "file": file.display().to_string(),
                "name": definition.name,
                "scope": definition.scope,
                "harness": definition.harness,
                "version": version,
            })
        );
        return Ok(());
    }
    println!(
        "{}: Definition `{}` is valid, {} on `{}`, version {version}",
        file.display(),
        definition.name,
        definition.scope,
        definition.harness
    );
    Ok(())
}
