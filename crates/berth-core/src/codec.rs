//! Length-prefixed MessagePack framing: `[u32 LE length][rmp payload]`.

use crate::protocol::MAX_FRAME_LEN;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

fn invalid_data<E>(e: E) -> io::Error
where
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    io::Error::new(io::ErrorKind::InvalidData, e)
}

/// Refuse any frame over `MAX_FRAME_LEN` before it is written or allocated —
/// the cap is the only thing standing between a corrupt header and a
/// multi-gigabyte `vec![0u8; len]`.
fn check_len(len: u32) -> io::Result<()> {
    if len > MAX_FRAME_LEN {
        return Err(invalid_data("frame too large"));
    }
    Ok(())
}

/// The size of an encoded element, excluding the transport length prefix.
pub fn encoded_len(msg: &impl Serialize) -> io::Result<usize> {
    rmp_serde::to_vec(msg)
        .map(|payload| payload.len())
        .map_err(invalid_data)
}

/// An encoded, size-checked frame, ready to write without further serialization.
pub struct EncodedFrame {
    payload: Vec<u8>,
    len: u32,
}

impl EncodedFrame {
    pub async fn write_to<W: AsyncWrite + Unpin>(&self, w: &mut W) -> io::Result<()> {
        w.write_all(&self.len.to_le_bytes()).await?;
        w.write_all(&self.payload).await?;
        w.flush().await
    }
}

pub fn encode_frame(msg: &impl Serialize) -> io::Result<EncodedFrame> {
    frame(rmp_serde::to_vec(msg).map_err(invalid_data)?)
}

pub fn encode_named_frame(msg: &impl Serialize) -> io::Result<EncodedFrame> {
    frame(rmp_serde::to_vec_named(msg).map_err(invalid_data)?)
}

pub async fn write_request<W: AsyncWrite + Unpin>(
    w: &mut W,
    request: &crate::ClientRequest,
) -> io::Result<()> {
    use crate::ClientRequest;
    match request {
        ClientRequest::CreateAgent { .. }
        | ClientRequest::CreateAcpAgent { .. }
        | ClientRequest::CreateAgentFromDefinition { .. } => {
            encode_named_frame(request)?.write_to(w).await
        }
        _ => write_frame(w, request).await,
    }
}

fn frame(payload: Vec<u8>) -> io::Result<EncodedFrame> {
    let len = u32::try_from(payload.len()).map_err(invalid_data)?;
    check_len(len)?;
    Ok(EncodedFrame { payload, len })
}

pub async fn write_frame<T, W>(w: &mut W, msg: &T) -> io::Result<()>
where
    T: Serialize,
    W: AsyncWrite + Unpin,
{
    encode_frame(msg)?.write_to(w).await
}

/// Returns Ok(None) on clean EOF at a frame boundary.
pub async fn read_frame<T, R>(r: &mut R) -> io::Result<Option<T>>
where
    T: DeserializeOwned,
    R: AsyncRead + Unpin,
{
    let mut len_buf = [0u8; 4];
    match r.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len_buf);
    check_len(len)?;
    let mut payload = vec![0u8; len as usize];
    r.read_exact(&mut payload).await?;
    rmp_serde::from_slice(&payload)
        .map(Some)
        .map_err(invalid_data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::Attachment;
    use crate::{AgentId, ServerEvent};
    use serde::Deserialize;

    #[tokio::test]
    async fn cleared_queue_attachments_are_compatible_with_text_only_clients() {
        #[derive(Serialize, Deserialize)]
        enum LegacyEvent {
            AcpQueueCleared { agent: AgentId, texts: Vec<String> },
        }

        let agent = AgentId::generate();
        let old_event = LegacyEvent::AcpQueueCleared {
            agent: agent.clone(),
            texts: vec!["queued".into()],
        };
        let mut old_wire = Vec::new();
        write_frame(&mut old_wire, &old_event).await.unwrap();
        let mut old_wire = std::io::Cursor::new(old_wire);
        assert!(matches!(
            read_frame::<ServerEvent, _>(&mut old_wire).await.unwrap(),
            Some(ServerEvent::AcpQueueCleared { attachments, .. }) if attachments.is_empty()
        ));

        let new_event = ServerEvent::AcpQueueCleared {
            agent: agent.clone(),
            texts: vec!["queued".into()],
            attachments: vec![Attachment::WorktreeFile {
                path: "note.txt".into(),
            }],
        };
        let mut new_wire = Vec::new();
        encode_named_frame(&new_event)
            .unwrap()
            .write_to(&mut new_wire)
            .await
            .unwrap();
        let mut new_wire = std::io::Cursor::new(new_wire);
        let Some(LegacyEvent::AcpQueueCleared {
            agent: actual,
            texts,
        }) = read_frame(&mut new_wire).await.unwrap()
        else {
            panic!("expected a queue-cleared event");
        };
        assert_eq!(actual, agent);
        assert_eq!(texts, ["queued"]);
    }

    #[tokio::test]
    async fn frames_round_trip() {
        let mut buf = Vec::new();
        write_frame(&mut buf, &("hello".to_string(), 7u32))
            .await
            .unwrap();
        let mut cursor = std::io::Cursor::new(buf);
        let got: Option<(String, u32)> = read_frame(&mut cursor).await.unwrap();
        assert_eq!(got, Some(("hello".to_string(), 7)));
        let eof: Option<(String, u32)> = read_frame(&mut cursor).await.unwrap();
        assert_eq!(eof, None, "clean EOF at a frame boundary is Ok(None)");
    }

    #[tokio::test]
    async fn oversized_frames_are_refused_on_both_sides() {
        let big = vec![0u8; MAX_FRAME_LEN as usize + 1];
        let mut sink = Vec::new();
        let err = write_frame(&mut sink, &serde_bytes::ByteBuf::from(big))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("frame too large"), "got: {err}");
        assert!(sink.is_empty(), "nothing is written for a refused frame");

        let header = (MAX_FRAME_LEN + 1).to_le_bytes();
        let mut cursor = std::io::Cursor::new(header.to_vec());
        let err = read_frame::<Vec<u8>, _>(&mut cursor).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("frame too large"), "got: {err}");
    }
}
