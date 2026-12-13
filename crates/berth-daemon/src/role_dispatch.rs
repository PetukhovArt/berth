use std::sync::OnceLock;

use anyhow::Result;
use berth_core::AgentId;
use rusqlite::{params, Connection, OptionalExtension};

/// A pending prompt is safe to retry. Once claimed, even a failed send can
/// have reached the provider; never re-send it solely because a daemon died.
pub(crate) enum Dispatch {
    Pending { prompt: String, created_at: i64 },
    SendingHere { at: i64 },
    Submitted { at: i64 },
    Uncertain,
    FencingHere { at: i64 },
    Unfenced,
}

fn epoch() -> &'static str {
    static EPOCH: OnceLock<String> = OnceLock::new();
    EPOCH.get_or_init(|| AgentId::generate().0)
}

pub(crate) fn enqueue(
    conn: &Connection,
    agent: &AgentId,
    prompt: &str,
    require_fence: bool,
) -> Result<()> {
    let updated = conn.execute(
        "INSERT INTO agent_role_dispatch (agent_id, prompt, created_at, fence_epoch)
         SELECT ?1, ?2, ?3, ?4
         WHERE EXISTS (SELECT 1 FROM agent_roles WHERE agent_id = ?1 AND report IS NULL AND error IS NULL)",
        params![
            agent.as_str(),
            prompt.trim(),
            crate::triggers::now_ms(),
            require_fence.then(epoch)
        ],
    )?;
    anyhow::ensure!(updated == 1, "the assigned role is no longer waiting");
    Ok(())
}

pub(crate) fn state(conn: &Connection, agent: &AgentId) -> Result<Option<Dispatch>> {
    Ok(conn
        .query_row(
            "SELECT d.prompt, d.created_at, d.epoch, d.submitted, d.claimed_at, d.fence_epoch
             FROM agent_role_dispatch d JOIN agent_roles r USING (agent_id)
             WHERE d.agent_id = ?1 AND r.report IS NULL AND r.error IS NULL",
            [agent.as_str()],
            |r| {
                if let Some(owner) = r.get::<_, Option<String>>(5)? {
                    return Ok(if owner == epoch() {
                        Dispatch::FencingHere { at: r.get(1)? }
                    } else {
                        Dispatch::Unfenced
                    });
                }
                let at = r.get(3)?;
                if at != 0 {
                    return Ok(Dispatch::Submitted { at });
                }
                let owner: Option<String> = r.get(2)?;
                match owner {
                    None => Ok(Dispatch::Pending {
                        prompt: r.get(0)?,
                        created_at: r.get(1)?,
                    }),
                    Some(owner) if owner == epoch() => Ok(Dispatch::SendingHere { at: r.get(4)? }),
                    Some(_) => Ok(Dispatch::Uncertain),
                }
            },
        )
        .optional()?)
}

pub(crate) fn claim(conn: &Connection, agent: &AgentId, before_seq: Option<u64>) -> Result<bool> {
    let before_seq = before_seq.map(i64::try_from).transpose()?;
    Ok(conn.execute(
        "UPDATE agent_role_dispatch SET epoch = ?2, claimed_at = ?3, before_seq = ?4
         WHERE agent_id = ?1 AND epoch IS NULL AND submitted = 0 AND fence_epoch IS NULL AND EXISTS (
           SELECT 1 FROM agent_roles WHERE agent_id = ?1 AND report IS NULL AND error IS NULL
         )",
        params![agent.as_str(), epoch(), crate::triggers::now_ms(), before_seq],
    )? == 1)
}

pub(crate) struct ChatCheckpoint {
    pub(crate) after: u64,
    pub(crate) prompt_not_yet_confirmed: Option<String>,
}

pub(crate) fn chat_checkpoint(
    conn: &Connection,
    agent: &AgentId,
) -> Result<Option<ChatCheckpoint>> {
    Ok(conn
        .query_row(
            "SELECT before_seq, prompt, submitted
         FROM agent_role_dispatch WHERE agent_id = ?1 AND before_seq IS NOT NULL",
            [agent.as_str()],
            |r| {
                Ok(ChatCheckpoint {
                    after: r.get::<_, i64>(0)? as u64,
                    prompt_not_yet_confirmed: (r.get::<_, i64>(2)? == 0)
                        .then(|| r.get(1))
                        .transpose()?,
                })
            },
        )
        .optional()?)
}

pub(crate) fn terminal_prompt(conn: &Connection, agent: &AgentId) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT prompt FROM agent_role_dispatch
         WHERE agent_id = ?1 AND epoch IS NOT NULL AND before_seq IS NULL",
            [agent.as_str()],
            |r| r.get(0),
        )
        .optional()?)
}

pub(crate) fn fence_confirmed(conn: &Connection, agent: &AgentId) -> Result<()> {
    let updated = conn.execute(
        "UPDATE agent_role_dispatch SET fence_epoch = NULL WHERE agent_id = ?1 AND fence_epoch = ?2",
        params![agent.as_str(), epoch()],
    )?;
    anyhow::ensure!(updated == 1, "the pending role no longer owns its fence");
    Ok(())
}

pub(crate) fn acknowledge(conn: &Connection, agent: &AgentId, prompt: &str) -> Result<()> {
    conn.execute(
        "UPDATE agent_role_dispatch SET
           prompt = CASE WHEN before_seq IS NOT NULL THEN '' ELSE prompt END,
           submitted = ?3
         WHERE agent_id = ?1 AND epoch = ?2 AND submitted = 0 AND prompt = ?4",
        params![
            agent.as_str(),
            epoch(),
            crate::triggers::now_ms(),
            prompt.trim()
        ],
    )?;
    Ok(())
}

pub(crate) fn clear(conn: &Connection, agent: &AgentId) -> Result<()> {
    conn.execute(
        "DELETE FROM agent_role_dispatch WHERE agent_id = ?1",
        [agent.as_str()],
    )?;
    Ok(())
}
