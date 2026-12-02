pub(crate) mod config;
pub(crate) mod flow;
pub(crate) mod identities;
pub(crate) mod jws;
#[cfg(feature = "mock-issuer")]
pub mod mock;
pub(crate) mod provider;
pub(crate) mod sessions;

use crate::store::has_member_column;
use anyhow::Result;
use rusqlite::Connection;

const AUTH_TABLES: &str = "
    CREATE TABLE IF NOT EXISTS identities (
      issuer TEXT NOT NULL, subject TEXT NOT NULL, member TEXT NOT NULL, provider TEXT NOT NULL,
      email TEXT, email_verified INTEGER NOT NULL DEFAULT 0, name TEXT,
      groups TEXT NOT NULL DEFAULT '[]', linked_at INTEGER NOT NULL, last_seen INTEGER NOT NULL,
      PRIMARY KEY (issuer, subject));
    CREATE INDEX IF NOT EXISTS identities_member ON identities (member);
    CREATE TABLE IF NOT EXISTS sessions (
      id TEXT PRIMARY KEY, member TEXT NOT NULL, issuer TEXT NOT NULL, subject TEXT NOT NULL,
      label TEXT NOT NULL DEFAULT '', access_hash TEXT NOT NULL UNIQUE,
      access_expires INTEGER NOT NULL, refresh_hash TEXT NOT NULL UNIQUE, prev_refresh_hash TEXT,
      rotated_at INTEGER, idle_expires INTEGER NOT NULL, absolute_expires INTEGER NOT NULL,
      created_at INTEGER NOT NULL, last_used INTEGER NOT NULL, revoked_at INTEGER);
    CREATE INDEX IF NOT EXISTS sessions_member ON sessions (member);
    CREATE INDEX IF NOT EXISTS sessions_prev_refresh ON sessions (prev_refresh_hash);";

pub(crate) fn prepare_auth(db: &mut Connection) -> Result<()> {
    let tx = db.transaction()?;
    tx.execute_batch(AUTH_TABLES)?;
    if !has_member_column(&tx, "role_source")? {
        tx.execute_batch(
            "ALTER TABLE members ADD COLUMN role_source TEXT;
             UPDATE members SET role_source = 'admin'
               WHERE kind = 'person' AND role IS NOT NULL;",
        )?;
    }
    tx.commit()?;
    Ok(())
}
