use berth_core::acp::{AcpHistoryRow, AcpItem, AcpItemAt};
use berth_core::{AgentId, ClientRequest, ServerEvent};

use crate::berth::{self, Berth};

async fn request(berth: &Berth, request: ClientRequest) -> Result<ServerEvent, String> {
    let value = serde_json::to_value(request).map_err(|error| error.to_string())?;
    let reply = berth::berth_call(berth, value).await?;
    serde_json::from_value(reply).map_err(|error| error.to_string())
}

pub struct Page {
    pub items: Vec<AcpHistoryRow>,
    pub has_older: bool,
    pub has_newer: bool,
}

pub async fn page(
    berth: &Berth,
    agent: &AgentId,
    before: Option<u64>,
    after: Option<u64>,
) -> Result<Page, String> {
    let reply = request(
        berth,
        ClientRequest::AcpHistoryPage {
            req_id: 0,
            agent: agent.clone(),
            before,
            after,
            around: None,
        },
    )
    .await?;
    match reply {
        ServerEvent::AcpHistoryPage {
            agent: owner,
            items,
            has_older,
            has_newer,
            ..
        } if &owner == agent => Ok(Page {
            items,
            has_older,
            has_newer,
        }),
        ServerEvent::Error { message, .. } => Err(message),
        _ => Err(crate::host_text!("unexpectedReply", service = "Berth")),
    }
}

pub async fn materialize(
    berth: &Berth,
    agent: &AgentId,
    row: AcpHistoryRow,
) -> Result<AcpItemAt, String> {
    let AcpHistoryRow {
        seq,
        item,
        detail_id,
        ..
    } = row;
    let Some(detail_id) = detail_id else {
        return Ok(AcpItemAt { seq, item });
    };
    let mut buffer = String::new();
    let mut offset = 0;
    loop {
        let reply = request(
            berth,
            ClientRequest::AcpHistoryDetail {
                req_id: 0,
                agent: agent.clone(),
                seq,
                detail_id: detail_id.clone(),
                offset,
            },
        )
        .await?;
        match reply {
            ServerEvent::AcpHistoryDetail {
                agent: owner,
                seq: position,
                detail_id: revision,
                chunk,
                next_offset,
                ..
            } if &owner == agent && position == seq && revision == detail_id => {
                buffer.push_str(&chunk);
                match next_offset {
                    None => break,
                    Some(next) if next > offset && next == buffer.len() as u64 => offset = next,
                    _ => return Err(crate::host_text!("unexpectedReply", service = "Berth")),
                }
            }
            ServerEvent::Error { message, .. } => return Err(message),
            _ => return Err(crate::host_text!("unexpectedReply", service = "Berth")),
        }
    }
    let item: AcpItem = serde_json::from_str(&buffer).map_err(|error| error.to_string())?;
    Ok(AcpItemAt { seq, item })
}
