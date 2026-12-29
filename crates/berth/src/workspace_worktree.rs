use std::path::Path;

use anyhow::{Context, Result};
use berth_core::paths::canonical_or_raw;
use berth_core::ClientRequest;
use serde_json::Value;

use crate::client::ONE_SHOT_REQ_ID;
use crate::store::hub_reply;

fn own_agent(verb: &str) -> Result<berth_core::AgentId> {
    crate::channel::own_agent().with_context(|| {
        format!(
            "{} is not set: `berth workspace-worktree {verb}` works from inside a berth agent session",
            berth_core::env::AGENT_ID
        )
    })
}

fn as_sent(project: &str) -> String {
    let path = Path::new(project);
    if path.is_dir() {
        canonical_or_raw(path).to_string_lossy().into_owned()
    } else {
        project.to_owned()
    }
}

fn print_warnings(reply: &Value) {
    for warning in reply["warnings"].as_array().into_iter().flatten() {
        if let Some(warning) = warning.as_str() {
            eprintln!("warning: {warning}");
        }
    }
}

pub fn run_set(project: String, write: bool, json: bool) -> Result<()> {
    let verb = if write { "write" } else { "read" };
    let set = hub_reply(ClientRequest::SetWorkspaceWorktreeEntry {
        req_id: ONE_SHOT_REQ_ID,
        agent: Some(own_agent(verb)?),
        workspace_worktree: None,
        project: as_sent(&project),
        write,
    })?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "result": set }))?
        );
    } else {
        print_warnings(&set);
        println!("{}", set["note"].as_str().unwrap_or_default());
    }
    Ok(())
}

pub fn run_list() -> Result<()> {
    let listed = hub_reply(ClientRequest::ListWorkspaceWorktrees {
        req_id: ONE_SHOT_REQ_ID,
    })?;
    println!("{}", serde_json::to_string_pretty(&listed)?);
    Ok(())
}

pub fn run_refresh(json: bool) -> Result<()> {
    let refreshed = hub_reply(ClientRequest::RefreshWorkspaceWorktree {
        req_id: ONE_SHOT_REQ_ID,
        agent: Some(own_agent("refresh")?),
        workspace_worktree: None,
    })?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "ok": true, "result": refreshed }))?
        );
        return Ok(());
    }
    let projects = refreshed["projects"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if projects.is_empty() {
        println!("this session has no project to read");
    }
    for project in &projects {
        let name = project["name"].as_str().unwrap_or("-");
        let head = project["head"].as_str().unwrap_or("-");
        let head = &head[..head.len().min(12)];
        let state = if project["dirty"].as_bool() == Some(true) {
            "kept: it has uncommitted changes"
        } else if project["moved"].as_bool() == Some(true) {
            "moved"
        } else {
            "up to date"
        };
        println!("{name}  {head}  {state}");
        if let Some(error) = project["error"].as_str() {
            eprintln!("warning: {name}: {error}");
        }
    }
    Ok(())
}
