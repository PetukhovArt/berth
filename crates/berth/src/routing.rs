use anyhow::{bail, Result};
use berth_core::codec::{read_frame, write_frame};
use berth_core::{AgentKind, ClientRequest, ServerEvent};
use serde_json::{json, Value};

use crate::client::{connect_or_spawn, runtime, ONE_SHOT_REQ_ID};
use crate::sessions::finish;

async fn ask(request: ClientRequest) -> Result<ServerEvent> {
    let mut conn = connect_or_spawn().await?;
    write_frame(&mut conn.stream, &request).await?;
    loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::Error {
                req_id: Some(ONE_SHOT_REQ_ID),
                message,
            }) => bail!("{}", berth_core::host_text::plain(&message)),
            Some(event) if event.request_id() == Some(ONE_SHOT_REQ_ID) => return Ok(event),
            Some(_) => continue,
            None => bail!(
                "the daemon closed the connection; it may predate this command, and `berth daemon stop` restarts it"
            ),
        }
    }
}

fn models_document(mut reply: Value, kind: Option<AgentKind>) -> Value {
    let mut providers = reply["providers"].take();
    if let (Some(kind), Some(rows)) = (kind, providers.as_array_mut()) {
        rows.retain(|row| row["kind"] == kind.as_str());
    }
    json!({ "ok": true, "providers": providers })
}

pub fn run_models(kind: Option<AgentKind>) -> Result<()> {
    finish(runtime()?.block_on(async {
        let request = ClientRequest::GetModels {
            req_id: ONE_SHOT_REQ_ID,
        };
        let ServerEvent::Hub { json, .. } = ask(request).await? else {
            bail!("unexpected reply");
        };
        Ok(models_document(serde_json::from_str(&json)?, kind))
    }))
}

pub fn run_limits() -> Result<()> {
    finish(runtime()?.block_on(async {
        let request = ClientRequest::GetUsageLimits {
            req_id: ONE_SHOT_REQ_ID,
        };
        let ServerEvent::UsageLimits { windows, .. } = ask(request).await? else {
            bail!("unexpected reply");
        };
        Ok(json!({ "ok": true, "limits": windows }))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_keeps_only_that_harness() {
        let reply = json!({ "providers": [{ "kind": "claude" }, { "kind": "codex" }] });
        assert_eq!(
            models_document(reply, Some(AgentKind::Codex)),
            json!({ "ok": true, "providers": [{ "kind": "codex" }] })
        );
    }
}
