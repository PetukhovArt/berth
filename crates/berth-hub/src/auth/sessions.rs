use super::config::Lifetimes;
use crate::rights::{Member, Refusal};
use crate::store::{now_ms, random_token, Store};
use anyhow::Result;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::Rng;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

pub(crate) const ACCESS_PREFIX: &str = "bha_";
pub(crate) const REFRESH_PREFIX: &str = "bhr_";

pub(crate) struct Issued {
    pub(crate) session: String,
    pub(crate) access: String,
    pub(crate) refresh: String,
    pub(crate) expires_in: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionView {
    pub id: String,
    pub label: String,
    pub issuer: String,
    pub created_at: i64,
    pub last_used: i64,
    pub expires_at: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SessionState {
    Live,
    Expired,
    Gone,
}

#[derive(Debug)]
pub(crate) enum RefreshRefusal {
    Unknown,
    Ended,
    Reused { session: String, member: String },
}

pub(crate) fn random_b64() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn opaque(prefix: &str) -> String {
    format!("{prefix}{}", random_b64())
}

pub(crate) fn revoke_by_refresh(db: &Connection, token: &str) -> Result<Option<(String, String)>> {
    let Some(row) = by_refresh(db, &hash(token))? else {
        return Ok(None);
    };
    revoke(db, &row.id)?;
    Ok(Some((row.id, row.member)))
}

pub(crate) fn hash(token: &str) -> String {
    ring::digest::digest(&ring::digest::SHA256, token.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn ms(d: std::time::Duration) -> i64 {
    d.as_millis() as i64
}

fn pair(absolute_expires: i64, now: i64, l: &Lifetimes) -> (String, String, i64) {
    let access_expires = (now + ms(l.access)).min(absolute_expires);
    (
        opaque(ACCESS_PREFIX),
        opaque(REFRESH_PREFIX),
        access_expires,
    )
}

fn issued(
    session: String,
    access: String,
    refresh: String,
    access_expires: i64,
    now: i64,
) -> Issued {
    Issued {
        session,
        access,
        refresh,
        expires_in: ((access_expires - now).max(0) / 1000) as u64,
    }
}

pub(crate) fn issue(
    db: &Connection,
    member: &str,
    (issuer, subject): (&str, &str),
    label: &str,
    l: &Lifetimes,
) -> Result<Issued> {
    let now = now_ms();
    let absolute = now + ms(l.absolute);
    let (access, refresh, access_expires) = pair(absolute, now, l);
    let id = format!("s-{}", &random_token()[..16]);
    db.execute(
        "INSERT INTO sessions (id, member, issuer, subject, label, access_hash, access_expires,
           refresh_hash, idle_expires, absolute_expires, created_at, last_used)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
        params![
            id,
            member,
            issuer,
            subject,
            label,
            hash(&access),
            access_expires,
            hash(&refresh),
            (now + ms(l.idle)).min(absolute),
            absolute,
            now
        ],
    )?;
    Ok(issued(id, access, refresh, access_expires, now))
}

struct Row {
    id: String,
    member: String,
    current: bool,
    rotated_at: Option<i64>,
    idle_expires: i64,
    absolute_expires: i64,
    revoked: bool,
    member_status: String,
}

fn by_refresh(db: &Connection, hashed: &str) -> Result<Option<Row>> {
    Ok(db
        .query_row(
            "SELECT s.id, s.member, s.refresh_hash = ?1, s.rotated_at, s.idle_expires,
                    s.absolute_expires, s.revoked_at IS NOT NULL, m.status
             FROM sessions s JOIN members m ON m.id = s.member
             WHERE s.refresh_hash = ?1 OR s.prev_refresh_hash = ?1",
            [hashed],
            |r| {
                Ok(Row {
                    id: r.get(0)?,
                    member: r.get(1)?,
                    current: r.get(2)?,
                    rotated_at: r.get(3)?,
                    idle_expires: r.get(4)?,
                    absolute_expires: r.get(5)?,
                    revoked: r.get(6)?,
                    member_status: r.get(7)?,
                })
            },
        )
        .optional()?)
}

pub(crate) fn refresh(
    db: &Connection,
    token: &str,
    l: &Lifetimes,
) -> Result<Result<(Issued, String), RefreshRefusal>> {
    if !token.starts_with(REFRESH_PREFIX) {
        return Ok(Err(RefreshRefusal::Unknown));
    }
    let Some(row) = by_refresh(db, &hash(token))? else {
        return Ok(Err(RefreshRefusal::Unknown));
    };
    let now = now_ms();
    if row.revoked
        || row.member_status == "revoked"
        || now >= row.idle_expires
        || now >= row.absolute_expires
    {
        return Ok(Err(RefreshRefusal::Ended));
    }
    if !row.current {
        let in_grace = row
            .rotated_at
            .is_some_and(|at| now - at <= ms(l.refresh_reuse_grace));
        if !in_grace {
            revoke(db, &row.id)?;
            return Ok(Err(RefreshRefusal::Reused {
                session: row.id,
                member: row.member,
            }));
        }
    }
    let (access, refresh, access_expires) = pair(row.absolute_expires, now, l);
    let prev = if row.current {
        hash(token)
    } else {
        db.query_row(
            "SELECT refresh_hash FROM sessions WHERE id = ?1",
            [&row.id],
            |r| r.get(0),
        )?
    };
    db.execute(
        "UPDATE sessions SET access_hash = ?2, access_expires = ?3, refresh_hash = ?4,
           prev_refresh_hash = ?5, rotated_at = ?6, idle_expires = ?7, last_used = ?6
         WHERE id = ?1",
        params![
            row.id,
            hash(&access),
            access_expires,
            hash(&refresh),
            prev,
            now,
            (now + ms(l.idle)).min(row.absolute_expires)
        ],
    )?;
    Ok(Ok((
        issued(row.id, access, refresh, access_expires, now),
        row.member,
    )))
}

pub(crate) fn revoke(db: &Connection, session: &str) -> Result<bool> {
    Ok(db.execute(
        "UPDATE sessions SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
        params![session, now_ms()],
    )? > 0)
}

pub(crate) fn revoke_member(db: &Connection, member: &str) -> Result<usize> {
    Ok(db.execute(
        "UPDATE sessions SET revoked_at = ?2 WHERE member = ?1 AND revoked_at IS NULL",
        params![member, now_ms()],
    )?)
}

pub(crate) fn revoke_identity(
    db: &Connection,
    member: &str,
    issuer: &str,
    subject: &str,
) -> Result<Vec<String>> {
    let ids: Vec<String> = db
        .prepare(
            "SELECT id FROM sessions
             WHERE member = ?1 AND issuer = ?2 AND subject = ?3 AND revoked_at IS NULL",
        )?
        .query_map(params![member, issuer, subject], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in &ids {
        revoke(db, id)?;
    }
    Ok(ids)
}

pub(crate) fn owner(db: &Connection, session: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT member FROM sessions WHERE id = ?1",
            [session],
            |r| r.get(0),
        )
        .optional()?)
}

pub(crate) fn live_of(db: &Connection, member: &str) -> Result<Vec<SessionView>> {
    let mut st = db.prepare(
        "SELECT id, label, issuer, created_at, last_used, absolute_expires FROM sessions
         WHERE member = ?1 AND revoked_at IS NULL AND absolute_expires > ?2 AND idle_expires > ?2
         ORDER BY created_at",
    )?;
    let rows = st.query_map(params![member, now_ms()], |r| {
        Ok(SessionView {
            id: r.get(0)?,
            label: r.get(1)?,
            issuer: r.get(2)?,
            created_at: r.get(3)?,
            last_used: r.get(4)?,
            expires_at: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl Store {
    pub(crate) fn member_by_session(&self, presented: &str) -> Result<Member, Refusal> {
        let found = self
            .db
            .query_row(
                "SELECT s.id, s.access_expires, m.id, m.name, m.status, m.role, r.name
                 FROM sessions s JOIN members m ON m.id = s.member
                 LEFT JOIN roles r ON r.id = m.role
                 WHERE s.access_hash = ?1 AND s.revoked_at IS NULL AND m.kind = 'person'",
                [hash(presented)],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, Option<String>>(6)?,
                    ))
                },
            )
            .optional()?;
        let Some((session, access_expires, id, name, status, role, role_name)) = found else {
            return Err(Refusal::Unauthenticated);
        };
        match status.as_str() {
            "approved" => {}
            "pending" => return Err(Refusal::Pending),
            _ => return Err(Refusal::Unauthenticated),
        }
        if now_ms() >= access_expires {
            return Err(Refusal::Expired);
        }
        let (Some(role), Some(role_name)) = (role, role_name) else {
            return Err(Refusal::Unauthenticated);
        };
        Ok(Member::holding(
            &self.db,
            id,
            name,
            role,
            role_name,
            Some(session),
        )?)
    }

    pub(crate) fn session_state(&self, session: &str) -> Result<SessionState> {
        let row = self
            .db
            .query_row(
                "SELECT s.access_expires, s.revoked_at IS NOT NULL, m.status
                 FROM sessions s JOIN members m ON m.id = s.member WHERE s.id = ?1",
                [session],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, bool>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        Ok(match row {
            None => SessionState::Gone,
            Some((_, true, _)) => SessionState::Gone,
            Some((_, _, status)) if status != "approved" => SessionState::Gone,
            Some((expires, _, _)) if now_ms() >= expires => SessionState::Expired,
            Some(_) => SessionState::Live,
        })
    }
}
