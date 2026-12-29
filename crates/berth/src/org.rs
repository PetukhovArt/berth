use std::path::Path;

use anyhow::{bail, Context, Result};
use berth_core::{ClientRequest, ServerEvent};
use serde_json::Value;

use crate::channel::call;
use crate::client::{runtime, ONE_SHOT_REQ_ID};

fn hub_reply(request: ClientRequest) -> Result<Value> {
    runtime()?.block_on(async {
        let ServerEvent::Hub { json, .. } = call(request).await? else {
            bail!("unexpected reply");
        };
        Ok(serde_json::from_str(&json)?)
    })
}

fn read_changes(file: &Path) -> Result<String> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
    let value: Value =
        serde_json::from_str(&text).with_context(|| format!("{} is not JSON", file.display()))?;
    let changes = match value {
        Value::Object(mut proposal) => proposal.remove("changes").unwrap_or(Value::Null),
        list => list,
    };
    if !changes.is_array() {
        bail!(
            "{} holds neither a list of changes nor a proposal with `changes`",
            file.display()
        );
    }
    Ok(changes.to_string())
}

pub fn run_propose(file: Option<&Path>) -> Result<()> {
    let proposal = hub_reply(ClientRequest::ProposeOrg {
        req_id: ONE_SHOT_REQ_ID,
        changes_json: file.map(read_changes).transpose()?,
    })?;
    println!("{}", serde_json::to_string_pretty(&proposal)?);
    let id = proposal["id"].as_str().unwrap_or_default();
    eprintln!(
        "nothing changes yet: apply it with `berth org apply {id}`, or save it to a file, edit it and pass `--file`"
    );
    Ok(())
}

pub fn run_apply(id: String, file: Option<&Path>, json: bool) -> Result<()> {
    let view = hub_reply(ClientRequest::ApplyOrgProposal {
        req_id: ONE_SHOT_REQ_ID,
        id: id.clone(),
        edited_changes_json: file.map(read_changes).transpose()?,
    })?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": true,
                "id": id,
                "view": view,
            }))?
        );
        return Ok(());
    }
    println!("applied proposal {id}");
    if view["namespaces"].as_array().is_some_and(Vec::is_empty) {
        eprintln!(
            "no namespace is claimed: a team hub keeps a Project for the remote of every Project its members add; a `ClaimNamespace` change keeps only the remotes inside it"
        );
    }
    Ok(())
}
