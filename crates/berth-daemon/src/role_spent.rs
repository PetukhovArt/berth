use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use berth_core::AgentId;
use berth_hub::Spent;

use crate::registry::Daemon;
use crate::usage::UsageTailer;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) async fn spent(daemon: &Arc<Daemon>, agent: &AgentId) -> Option<Spent> {
    let started: i64 = daemon
        .store
        .conn()
        .query_row(
            "SELECT created_at FROM agents WHERE id = ?1",
            [agent.as_str()],
            |r| r.get(0),
        )
        .ok()?;
    let tokens = match crate::sampler::transcript_of(daemon, agent) {
        Some(transcript) => {
            let id = agent.clone();
            tokio::task::spawn_blocking(move || {
                let mut sweep = UsageTailer::default().sweep(&[transcript]);
                if sweep.partial.contains(&id) {
                    return None;
                }
                sweep.tokens.remove(&id)
            })
            .await
            .ok()
            .flatten()
        }
        None => None,
    };
    Some(Spent {
        duration_ms: (now_ms() - started).max(0),
        tokens,
    })
}
