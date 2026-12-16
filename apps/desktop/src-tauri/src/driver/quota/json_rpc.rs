use serde_json::Value;
use std::io;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines};

const MAX_RPC_MESSAGES: usize = 128;

pub(super) async fn write_message(
    writer: &mut (impl AsyncWrite + Unpin),
    message: Value,
) -> io::Result<()> {
    writer
        .write_all(serde_json::to_string(&message)?.as_bytes())
        .await?;
    writer.write_all(b"\n").await?;
    writer.flush().await
}

pub(super) async fn read_result<R: AsyncRead + Unpin>(
    lines: &mut Lines<BufReader<R>>,
    id: u64,
) -> io::Result<Value> {
    for _ in 0..MAX_RPC_MESSAGES {
        let Some(line) = lines.next_line().await? else {
            break;
        };
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if value["id"].as_u64() == Some(id) {
            return value
                .get("result")
                .cloned()
                .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData));
        }
    }
    Err(io::Error::from(io::ErrorKind::InvalidData))
}
