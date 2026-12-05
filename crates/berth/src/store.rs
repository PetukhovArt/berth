use anyhow::{bail, Result};
use berth_core::{ClientRequest, ServerEvent};
use serde_json::Value;

use crate::channel::call;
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

pub fn run_sync() -> Result<()> {
    let synced = hub_reply(ClientRequest::SyncHubStore {
        req_id: ONE_SHOT_REQ_ID,
    })?;
    let mut failed = 0;
    for hub in synced.as_array().cloned().unwrap_or_default() {
        let name = hub_name(hub["hub"].as_str().unwrap_or_default()).to_owned();
        match (hub["head"].as_str(), hub["error"].as_str()) {
            (_, Some(error)) => {
                failed += 1;
                eprintln!("{name}: {error}");
            }
            (Some(head), None) => println!("{name}: at {}", &head[..head.len().min(12)]),
            (None, None) => println!("{name}: the Hub Store is empty"),
        }
    }
    if failed > 0 {
        bail!(
            "fetching the Hub Store failed on {failed} hub(s): berth reads the last fetched copy"
        );
    }
    Ok(())
}
