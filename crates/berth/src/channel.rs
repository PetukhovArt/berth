use crate::client::{handshake, runtime, try_connect, ONE_SHOT_REQ_ID};
use anyhow::{bail, Result};
use berth_core::codec::{read_frame, write_frame};
use berth_core::{AgentId, ChannelOperation, ChannelScope, ClientRequest, EntryKind, ServerEvent};
use berth_hub::client::HubClient;
use berth_hub::{AdminChange, MemberStatus};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

pub(crate) fn own_agent() -> Option<AgentId> {
    berth_core::env::non_empty(berth_core::env::AGENT_ID)
        .or_else(|| berth_core::env::non_empty(berth_core::legacy::AGENT_ID))
        .map(AgentId)
}

pub(crate) async fn call(request: ClientRequest) -> Result<ServerEvent> {
    let Ok(stream) = try_connect().await else {
        bail!("no berth daemon is running");
    };
    let mut conn = handshake(stream).await?;
    write_frame(&mut conn.stream, &request).await?;
    loop {
        match read_frame::<ServerEvent, _>(&mut conn.stream).await? {
            Some(ServerEvent::Error {
                req_id: Some(ONE_SHOT_REQ_ID),
                message,
            }) => bail!("{}", berth_core::host_text::plain(&message)),
            Some(
                event @ (ServerEvent::Channels { .. }
                | ServerEvent::ChannelEvents { .. }
                | ServerEvent::ChannelOpened { .. }
                | ServerEvent::ChannelGrants { .. }
                | ServerEvent::Hub {
                    req_id: ONE_SHOT_REQ_ID,
                    ..
                }
                | ServerEvent::Ack {
                    req_id: ONE_SHOT_REQ_ID,
                    ..
                }),
            ) => return Ok(event),
            Some(_) => continue,
            None => bail!("the daemon closed the connection before it answered"),
        }
    }
}

pub fn run_list() -> Result<()> {
    runtime()?.block_on(async {
        let ServerEvent::Channels { channels, .. } = call(ClientRequest::ListChannels {
            req_id: ONE_SHOT_REQ_ID,
        })
        .await?
        else {
            bail!("unexpected reply");
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": true, "channels": channels }))?
        );
        Ok(())
    })
}

pub fn run_open(key: Option<String>, shared: bool) -> Result<()> {
    runtime()?.block_on(async {
        let ServerEvent::ChannelOpened { key, .. } = call(ClientRequest::OpenChannel {
            req_id: ONE_SHOT_REQ_ID,
            key,
            agent: own_agent(),
            shared,
        })
        .await?
        else {
            bail!("unexpected reply");
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": true, "channel": key }))?
        );
        Ok(())
    })
}

pub fn run_read(channel: String, after: i64, scope: Option<ChannelScope>) -> Result<()> {
    runtime()?.block_on(async {
        let req_id = ONE_SHOT_REQ_ID;
        let agent = own_agent();
        let request = match scope {
            Some(scope) => ClientRequest::ScopedChannel {
                req_id,
                scope,
                channel,
                agent,
                operation: ChannelOperation::Read { after },
            },
            None => ClientRequest::ReadChannel {
                req_id,
                channel,
                after,
                agent,
            },
        };
        let ServerEvent::ChannelEvents { events, .. } = call(request).await? else {
            bail!("unexpected reply");
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": true, "events": events }))?
        );
        Ok(())
    })
}

fn print_done(request: ClientRequest, key: String) -> Result<()> {
    runtime()?.block_on(async {
        let ServerEvent::Ack { .. } = call(request).await? else {
            bail!("unexpected reply");
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": true, "channel": key }))?
        );
        Ok(())
    })
}

pub fn run_leave(key: String) -> Result<()> {
    owner_only("leave")?;
    print_done(
        ClientRequest::LeaveChannel {
            req_id: ONE_SHOT_REQ_ID,
            key: key.clone(),
        },
        key,
    )
}

pub fn run_delete(key: String) -> Result<()> {
    owner_only("delete")?;
    print_done(
        ClientRequest::DeleteChannel {
            req_id: ONE_SHOT_REQ_ID,
            key: key.clone(),
        },
        key,
    )
}

fn print_posted(request: ClientRequest) -> Result<()> {
    runtime()?.block_on(async {
        let ServerEvent::ChannelEvents { events, .. } = call(request).await? else {
            bail!("unexpected reply");
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": true, "event": events.first() }))?
        );
        Ok(())
    })
}

pub fn run_post(channel: String, content: String, scope: Option<ChannelScope>) -> Result<()> {
    let req_id = ONE_SHOT_REQ_ID;
    let agent = own_agent();
    print_posted(match scope {
        Some(scope) => ClientRequest::ScopedChannel {
            req_id,
            scope,
            channel,
            agent,
            operation: ChannelOperation::Post { content },
        },
        None => ClientRequest::PostToChannel {
            req_id,
            channel,
            content,
            agent,
        },
    })
}

pub async fn post_entry(
    channel: Option<String>,
    kind: EntryKind,
    content: String,
    options: Vec<String>,
) -> Result<Value> {
    let ServerEvent::ChannelEvents { events, .. } = call(ClientRequest::PostEntry {
        req_id: ONE_SHOT_REQ_ID,
        channel,
        kind,
        content,
        options,
        agent: own_agent(),
    })
    .await?
    else {
        bail!("unexpected reply");
    };
    let Some(event) = events.first() else {
        return Ok(json!({ "ok": true, "note": CHANNELS_OFF }));
    };
    Ok(json!({
        "ok": true,
        "channel": event.channel,
        "event": event,
    }))
}

const CHANNELS_OFF: &str = "Channels are off (`channels` in the berth config): nothing was posted.";

pub fn run_entry(
    channel: Option<String>,
    kind: EntryKind,
    content: String,
    options: Vec<String>,
    json: bool,
) -> Result<()> {
    runtime()?.block_on(async {
        let doc = post_entry(channel, kind, content, options).await?;
        if json {
            println!("{}", serde_json::to_string_pretty(&doc)?);
        } else {
            match doc["note"].as_str() {
                Some(note) => println!("{note}"),
                None => println!("{}", serde_json::to_string_pretty(&doc)?),
            }
        }
        Ok(())
    })
}

pub fn run_note(channel: String, content: String) -> Result<()> {
    print_posted(ClientRequest::PostChannelNote {
        req_id: ONE_SHOT_REQ_ID,
        channel,
        content,
        agent: own_agent(),
    })
}

pub fn run_answer(channel: String, request: i64, answer: String) -> Result<()> {
    print_posted(ClientRequest::AnswerInChannel {
        req_id: ONE_SHOT_REQ_ID,
        channel,
        request,
        answer,
        agent: own_agent(),
    })
}

fn owner_only(verb: &str) -> Result<()> {
    if own_agent().is_some() {
        bail!("berth channel {verb} is for the owner: an Agent cannot run it from its session");
    }
    Ok(())
}

fn print_grants(event: ServerEvent) -> Result<()> {
    let ServerEvent::ChannelGrants { grants, .. } = event else {
        bail!("unexpected reply");
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({ "ok": true, "grants": grants }))?
    );
    Ok(())
}

pub fn run_promote(channel: String, seq: i64, agent: Option<String>) -> Result<()> {
    owner_only("promote")?;
    runtime()?.block_on(async {
        call(ClientRequest::PromoteChannelMessage {
            req_id: ONE_SHOT_REQ_ID,
            channel,
            seq,
            agent: agent.map(AgentId),
        })
        .await?;
        println!("{}", serde_json::to_string_pretty(&json!({ "ok": true }))?);
        Ok(())
    })
}

pub fn run_grant(channel: String, agent: String, colleague: String, granted: bool) -> Result<()> {
    owner_only(if granted { "grant" } else { "revoke" })?;
    runtime()?.block_on(async {
        print_grants(
            call(ClientRequest::SetChannelGrant {
                req_id: ONE_SHOT_REQ_ID,
                channel,
                agent: AgentId(agent),
                member: colleague,
                granted,
            })
            .await?,
        )
    })
}

pub fn run_grants(channel: Option<String>) -> Result<()> {
    runtime()?.block_on(async {
        print_grants(
            call(ClientRequest::ListChannelGrants {
                req_id: ONE_SHOT_REQ_ID,
                channel,
            })
            .await?,
        )
    })
}

pub fn run_hub_serve(
    bind: SocketAddr,
    db: Option<PathBuf>,
    admin_token: Option<String>,
    tls: Option<berth_hub::TlsFiles>,
    config: Option<PathBuf>,
) -> Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(crate::log_filter())
        .with_writer(std::io::stderr)
        .try_init();
    let db = db.unwrap_or_else(|| berth_core::paths::data_dir().join("hub.db"));
    let scheme = if tls.is_some() { "https" } else { "http" };
    let auth = config
        .as_deref()
        .map(berth_hub::AuthConfig::load)
        .transpose()?;
    runtime()?.block_on(async {
        let options = berth_hub::Options {
            admin_token,
            tls,
            auth,
            ..berth_hub::Options::default()
        };
        let hub = berth_hub::serve_with(&db, bind, options).await?;
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "ok": true,
                "url": format!("{scheme}://{}", hub.addr),
                "admin_token": hub.admin_token,
            }))?
        );
        hub.task.await?;
        Ok(())
    })
}

pub(crate) fn hub_at(url: &str, token: &str) -> Result<HubClient> {
    let config = berth_daemon::config::Config::load();
    HubClient::trusting(url, token, config.hub_ca.as_deref().map(Path::new))
}

pub fn run_hub_pair(url: String, name: String, save: bool) -> Result<()> {
    runtime()?.block_on(async {
        let (id, token) = hub_at(&url, "")?.pair_device(&name).await?;
        if save {
            crate::machines_add::save_hub(&url, &token)?;
        }
        let printed = if save {
            json!({ "ok": true, "id": id, "saved": true })
        } else {
            json!({ "ok": true, "id": id, "token": token })
        };
        println!("{}", serde_json::to_string_pretty(&printed)?);
        Ok(())
    })
}

pub fn run_hub_devices(url: String, admin_token: String) -> Result<()> {
    runtime()?.block_on(async {
        let view = hub_at(&url, &admin_token)?.admin_view().await?;
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({ "ok": true, "devices": view.members, "roles": view.roles })
            )?
        );
        Ok(())
    })
}

pub fn run_hub_revoke(url: String, admin_token: String, id: String) -> Result<()> {
    runtime()?.block_on(async {
        hub_at(&url, &admin_token)?
            .admin_change(&AdminChange::Revoke { member: id.clone() })
            .await?;
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": true, "revoked": id }))?
        );
        Ok(())
    })
}

pub fn run_hub_approve(url: String, admin_token: String, id: String, role: String) -> Result<()> {
    runtime()?.block_on(async {
        let view = hub_at(&url, &admin_token)?
            .admin_change(&AdminChange::SetRole {
                member: id.clone(),
                role: role.clone(),
            })
            .await?;
        let pending: Vec<Value> = view
            .members
            .iter()
            .filter(|m| m.status == MemberStatus::Pending)
            .map(|m| json!({ "id": m.id, "name": m.name }))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "ok": true,
                "id": id,
                "role": role,
                "still_pending": pending,
            }))?
        );
        Ok(())
    })
}
