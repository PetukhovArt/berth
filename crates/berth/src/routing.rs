use anyhow::{bail, Result};
use berth_core::codec::{read_frame, write_frame};
use berth_core::{AgentKind, ClientRequest, EntityId, ServerEvent};
use serde_json::{json, Value};

use crate::client::{await_created, connect_or_spawn, runtime, Connection, ONE_SHOT_REQ_ID};
use crate::sessions::{finish, resolve_session, snapshot};

pub(crate) async fn ask(request: ClientRequest) -> Result<ServerEvent> {
    let mut conn = connect_or_spawn().await?;
    ask_on(&mut conn, request).await
}

pub(crate) async fn ask_on(conn: &mut Connection, request: ClientRequest) -> Result<ServerEvent> {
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

async fn catalog(conn: &mut Connection) -> Result<Value> {
    let request = ClientRequest::GetModels {
        req_id: ONE_SHOT_REQ_ID,
    };
    let ServerEvent::Hub { json, .. } = ask_on(conn, request).await? else {
        bail!("unexpected reply");
    };
    Ok(serde_json::from_str(&json)?)
}

pub fn run_models(kind: Option<AgentKind>) -> Result<()> {
    finish(
        runtime()?
            .block_on(async { catalog(&mut connect_or_spawn().await?).await })
            .map(|doc| models_document(doc, kind)),
    )
}

pub(crate) async fn profiles() -> Result<Vec<Value>> {
    match catalog(&mut connect_or_spawn().await?).await?["profiles"].take() {
        Value::Array(rows) => Ok(rows),
        _ => bail!(
            "this daemon does not list profiles; update the daemon or use an exact profile id"
        ),
    }
}

pub fn run_profiles() -> Result<()> {
    finish(
        runtime()?
            .block_on(profiles())
            .map(|rows| json!({"ok": true, "profiles": rows})),
    )
}

fn profile_id(rows: &[Value], name: &str) -> Result<String> {
    if name.trim().is_empty() {
        bail!("a profile ID or name is required");
    }
    if rows.iter().any(|row| row["id"] == name) {
        return Ok(name.to_owned());
    }
    let mut ids = rows
        .iter()
        .filter(|row| row["name"] == name)
        .filter_map(|row| row["id"].as_str());
    match (ids.next(), ids.next()) {
        (Some(id), None) => Ok(id.to_owned()),
        (None, _) => bail!("unknown profile `{name}`; see `berth profiles`"),
        _ => bail!("several profiles named `{name}`; use an id from `berth profiles`"),
    }
}

pub(crate) async fn resolve_profile(profile: &str) -> Result<String> {
    if profile.trim().is_empty() {
        bail!("a profile ID or name is required");
    }
    if AgentKind::NATIVE.contains(&AgentKind::of_provider(profile)) {
        return Ok(profile.to_owned());
    }
    profile_id(&profiles().await?, profile)
}

pub(crate) async fn launch_profile(
    conn: &mut Connection,
    profile: &str,
    kind: Option<AgentKind>,
) -> Result<String> {
    let doc = catalog(conn).await?;
    let rows = doc["profiles"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("update the daemon to start a chat with --profile"))?;
    launch_profile_id(rows, profile, kind)
}

fn launch_profile_id(rows: &[Value], profile: &str, kind: Option<AgentKind>) -> Result<String> {
    let id = profile_id(rows, profile)?;
    if let Some(kind) = kind {
        if kind != AgentKind::of_provider(&id) {
            bail!(
                "profile `{profile}` does not use the requested harness `{}`",
                kind.as_str()
            );
        }
    }
    Ok(id)
}

pub fn run_switch_profile(
    session: String,
    profile: String,
    model: Option<String>,
    effort: Option<String>,
) -> Result<()> {
    finish(runtime()?.block_on(switch_profile(session, profile, model, effort)))
}

pub(crate) async fn switch_profile(
    session: String,
    profile: String,
    model: Option<String>,
    effort: Option<String>,
) -> Result<Value> {
    if session.trim().is_empty() {
        bail!("a session ID or name is required");
    }
    let provider = resolve_profile(&profile).await?;
    let mut conn = connect_or_spawn().await?;
    let tree = snapshot(&mut conn).await?;
    let source = resolve_session(&tree.agents, &session)?;
    let request = ClientRequest::ContinueChatIn {
        req_id: ONE_SHOT_REQ_ID,
        id: source.id.clone(),
        provider: provider.clone(),
        model,
        effort,
    };
    write_frame(&mut conn.stream, &request).await?;
    let Some(EntityId::Agent(id)) = await_created(&mut conn, ONE_SHOT_REQ_ID).await? else {
        bail!("daemon did not return the new session id");
    };
    Ok(json!({"ok": true, "source": source.id, "session": {"id": id, "profile": provider}}))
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
    fn profile_names_must_identify_one_account() {
        let rows = [
            json!({"id": "claude", "name": "Personal"}),
            json!({"id": "a", "name": "Work"}),
            json!({"id": "b", "name": "Work"}),
        ];
        assert_eq!(profile_id(&rows, "Personal").unwrap(), "claude");
        assert!(profile_id(&rows, "Work").is_err());
        assert!(profile_id(&rows, "Wor").is_err());
    }

    #[test]
    fn profile_selects_the_harness_and_an_explicit_kind_must_match() {
        let id = "claude-profile-01arz3ndektsv4rrffq69g5fav";
        let rows = [
            json!({"id": "claude", "name": "Personal"}),
            json!({"id": id, "name": "Work"}),
            json!({"id": "codex", "name": "claude"}),
        ];
        assert_eq!(launch_profile_id(&rows, "Work", None).unwrap(), id);
        assert_eq!(
            launch_profile_id(&rows, id, Some(AgentKind::Claude)).unwrap(),
            id
        );
        assert_eq!(launch_profile_id(&rows, "claude", None).unwrap(), "claude");
        assert!(launch_profile_id(&rows, "Work", Some(AgentKind::Codex)).is_err());
        assert!(launch_profile_id(&rows, " ", None).is_err());
    }

    #[test]
    fn kind_keeps_only_that_harness() {
        let reply = json!({ "providers": [{ "kind": "claude" }, { "kind": "codex" }] });
        assert_eq!(
            models_document(reply, Some(AgentKind::Codex)),
            json!({ "ok": true, "providers": [{ "kind": "codex" }] })
        );
    }
}
