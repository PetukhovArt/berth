use anyhow::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::store::now_ms;

pub(super) const SKIP_TABLE: &str = "
    CREATE TABLE IF NOT EXISTS rule_skips (
      rule TEXT PRIMARY KEY, event TEXT NOT NULL, reason TEXT NOT NULL, at INTEGER NOT NULL);";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleSkip {
    pub event: String,
    pub reason: String,
    pub at: i64,
}

pub(super) fn record_last(db: &Connection, rule: &str, event: &str, reason: &str) -> Result<()> {
    tracing::info!(rule, event, reason, "rules: an Event started no run");
    db.execute(
        "INSERT OR REPLACE INTO rule_skips (rule, event, reason, at) VALUES (?1, ?2, ?3, ?4)",
        params![rule, event, reason, now_ms()],
    )?;
    Ok(())
}

pub(super) fn forget(db: &Connection, rule: &str) -> Result<()> {
    db.execute("DELETE FROM rule_skips WHERE rule = ?1", [rule])?;
    Ok(())
}
