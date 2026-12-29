use anyhow::{bail, Result};
use berth_core::ClientRequest;
use serde_json::{json, Value};

use crate::client::{connect_or_spawn, local_dir, ONE_SHOT_REQ_ID};
use crate::sessions::snapshot;
use crate::start::{resolve_project, StartRequest};
use crate::store::{hub_name, hub_reply};

fn machines() -> Result<Value> {
    hub_reply(ClientRequest::ListMachines {
        req_id: ONE_SHOT_REQ_ID,
    })
}

fn words(list: &Value) -> String {
    list.as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn capacity(facts: &Value) -> String {
    let capacity = &facts["capacity"];
    format!(
        "{}/{} running",
        capacity["running"].as_i64().unwrap_or(0),
        capacity["max"].as_i64().unwrap_or(0)
    )
}

pub fn run_list(json: bool) -> Result<()> {
    let listed = machines()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&listed)?);
        return Ok(());
    }
    let this = text(&listed["this"]["id"]).to_owned();
    for hub in listed["hubs"].as_array().cloned().unwrap_or_default() {
        println!("{}:", hub_name(text(&hub["hub"])));
        if let Some(error) = hub["error"].as_str() {
            println!("  {error}");
            continue;
        }
        for machine in hub["machines"].as_array().cloned().unwrap_or_default() {
            let live = if machine["live"].as_bool() == Some(true) {
                "live"
            } else {
                "offline"
            };
            let mark = if text(&machine["id"]) == this {
                "  (this machine)"
            } else {
                ""
            };
            let detail = &machine["detail"];
            if detail.is_object() {
                println!(
                    "  {}  {}  {live}  {}  {}  {}{mark}",
                    text(&machine["name"]),
                    text(&machine["owner_name"]),
                    text(&detail["team"]),
                    capacity(&detail["facts"]),
                    words(&detail["labels"]),
                );
            } else {
                println!(
                    "  {}  {}  {live}{mark}",
                    text(&machine["name"]),
                    text(&machine["owner_name"]),
                );
            }
        }
    }
    Ok(())
}

pub fn run_check(json: bool) -> Result<()> {
    let listed = machines()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&listed)?);
        return Ok(());
    }
    let this = &listed["this"];
    let labels: Vec<&str> = this["labels"]
        .as_array()
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let harnesses: Vec<&str> = labels
        .iter()
        .filter_map(|label| label.strip_prefix("harness:"))
        .collect();
    let isolation: Vec<&str> = labels
        .iter()
        .filter_map(|label| label.strip_prefix("isolation:"))
        .collect();
    println!(
        "machine     {} ({})",
        text(&this["name"]),
        text(&this["id"])
    );
    println!("labels      {}", labels.join(" "));
    println!("isolation   {}", isolation.join(" "));
    let container = &this["facts"]["container"];
    if container["offered"].as_bool() == Some(true) {
        println!(
            "container   {} with image {}",
            text(&container["runtime"]),
            text(&container["image"])
        );
    } else if let Some(why) = container["why"].as_str() {
        println!("container   not offered: {why}");
    }
    if harnesses.is_empty() {
        println!("harnesses   none found on the PATH");
    } else {
        println!("harnesses   {}", harnesses.join(" "));
    }
    println!("capacity    {}", capacity(&this["facts"]));
    println!("accepts     {}", words(&this["accepts"]));
    for hub in listed["hubs"].as_array().cloned().unwrap_or_default() {
        let name = hub_name(text(&hub["hub"]));
        match hub["error"].as_str() {
            Some(error) => println!("hub         {name}: {error}"),
            None => {
                let registered = hub["machines"]
                    .as_array()
                    .is_some_and(|machines| machines.iter().any(|m| m["id"] == this["id"]));
                let state = if registered {
                    "registered"
                } else {
                    "not registered yet"
                };
                println!("hub         {name}: {state}");
            }
        }
    }
    Ok(())
}

fn change(change: Value) -> Result<()> {
    let machines = hub_reply(ClientRequest::ChangeMachine {
        req_id: ONE_SHOT_REQ_ID,
        change_json: change.to_string(),
    })?;
    println!("{}", serde_json::to_string_pretty(&machines)?);
    Ok(())
}

pub fn run_team(name: String, off: bool) -> Result<()> {
    change(json!({ "SetTeam": { "machine": name, "team": !off } }))
}

pub fn run_rm(name: String) -> Result<()> {
    change(json!({ "Remove": { "machine": name } }))
}

async fn project_of(req: &StartRequest) -> Result<String> {
    let mut conn = connect_or_spawn().await?;
    let s = snapshot(&mut conn).await?;
    let dir = local_dir(&req.project).ok();
    let target = resolve_project(
        &req.project,
        dir.as_deref(),
        &s.workspaces,
        &s.projects,
        &s.worktrees,
    )?;
    Ok(target.project.0)
}

pub fn run_place(
    req: StartRequest,
    on: Option<String>,
    labels: Vec<String>,
    isolation: Option<String>,
    sandbox: Option<String>,
) -> Result<()> {
    if isolation.as_deref() == Some("container") && on.is_none() && labels.is_empty() {
        bail!("--isolation container needs --on or --label: name the Machine whose container runs the Agent");
    }
    if req.backend.is_some()
        || req.name.is_some()
        || req.definition.is_some()
        || req.access.is_some()
        || !req.write.is_empty()
        || !req.read.is_empty()
    {
        bail!("--chat, --terminal, --name, --definition, --access, --write and --read work only for a session started here, not for one placed on a Machine or in a sandbox");
    }
    let prompt = req.prompt.trim();
    if prompt.is_empty() {
        bail!("the prompt is empty: the new session needs a task to start on");
    }
    let project = crate::client::runtime()?.block_on(project_of(&req))?;
    let target = match on {
        Some(machine) => json!({ "machine": machine }),
        None => json!({ "label": labels }),
    };
    let ask = json!({
        "project": project,
        "creation_source": req.creation_source,
        "branch": req.worktree,
        "base": req.base,
        "harness": req.kind.unwrap_or_default().as_str(),
        "model": req.model,
        "effort": req.effort,
        "prompt": prompt,
        "on": target,
        "isolation": isolation.as_deref().unwrap_or("host"),
        "sandbox": sandbox,
    });
    let placed = hub_reply(ClientRequest::PlaceAgent {
        req_id: ONE_SHOT_REQ_ID,
        placement_json: ask.to_string(),
    })?;
    println!("{}", serde_json::to_string_pretty(&placed)?);
    Ok(())
}
