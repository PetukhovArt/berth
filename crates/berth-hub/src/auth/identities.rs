use super::config::{Lifetimes, ProviderConfig};
use super::sessions::{self, Issued};
use crate::admin::{record, AuditAction};
use crate::rights::{Member, Refusal};
use crate::store::{join_shared_channels, now_ms, random_token};
use crate::stream::{Ended, EndedWhy};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityView {
    pub issuer: String,
    pub subject: String,
    pub provider: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    pub linked_at: i64,
    pub last_seen: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct Claims {
    pub(crate) issuer: String,
    pub(crate) subject: String,
    pub(crate) email: Option<String>,
    pub(crate) email_verified: bool,
    pub(crate) name: Option<String>,
    pub(crate) groups: Vec<String>,
    pub(crate) raw: Value,
}

impl Claims {
    pub(crate) fn display_name(&self) -> String {
        self.name
            .clone()
            .or_else(|| self.raw["preferred_username"].as_str().map(String::from))
            .or_else(|| self.email.clone())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| self.subject.clone())
    }

    fn claim_has(&self, claim: &str, value: &str) -> bool {
        match &self.raw[claim] {
            Value::String(s) => s == value,
            Value::Array(items) => items.iter().any(|i| i.as_str() == Some(value)),
            Value::Bool(b) => b.to_string() == value,
            Value::Number(n) => n.to_string() == value,
            _ => false,
        }
    }

    pub(crate) fn allowed_by(&self, p: &ProviderConfig) -> bool {
        let domain_ok = p.allow.email_domains.is_empty()
            || (self.email_verified
                && self.email.as_deref().is_some_and(|e| {
                    e.rsplit_once('@').is_some_and(|(_, d)| {
                        p.allow
                            .email_domains
                            .iter()
                            .any(|allowed| allowed.eq_ignore_ascii_case(d))
                    })
                }));
        let group_ok =
            p.allow.groups.is_empty() || p.allow.groups.iter().any(|g| self.groups.contains(g));
        domain_ok && group_ok
    }

    fn mapped_role<'p>(&self, p: &'p ProviderConfig) -> Option<&'p str> {
        p.roles
            .iter()
            .find(|rule| match (&rule.group, &rule.claim, &rule.value) {
                (Some(group), _, _) => self.groups.contains(group),
                (None, Some(claim), Some(value)) => self.claim_has(claim, value),
                _ => false,
            })
            .map(|rule| rule.role.as_str())
            .or(p.default_role.as_deref())
    }
}

pub(crate) struct SignIn<'a> {
    pub(crate) provider: &'a ProviderConfig,
    pub(crate) claims: &'a Claims,
    pub(crate) label: &'a str,
}

pub(crate) struct Admitted {
    pub(crate) issued: Issued,
    pub(crate) member: String,
    pub(crate) approved: bool,
    pub(crate) ended: Vec<Ended>,
}

fn role_id(db: &Connection, wanted: &str) -> rusqlite::Result<Option<String>> {
    db.query_row(
        "SELECT id FROM roles WHERE id = ?1 OR lower(name) = lower(?1) ORDER BY id = ?1 DESC LIMIT 1",
        [wanted],
        |r| r.get(0),
    )
    .optional()
}

fn store_claims(db: &Connection, member: &str, s: &SignIn, fresh: bool) -> rusqlite::Result<()> {
    let c = s.claims;
    let now = now_ms();
    let groups = json!(c.groups).to_string();
    if fresh {
        db.execute(
            "INSERT INTO identities (issuer, subject, member, provider, email, email_verified,
               name, groups, linked_at, last_seen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
            params![
                c.issuer,
                c.subject,
                member,
                s.provider.id,
                c.email,
                c.email_verified,
                c.name,
                groups,
                now
            ],
        )?;
    } else {
        db.execute(
            "UPDATE identities SET email = ?3, email_verified = ?4, name = ?5, groups = ?6,
               last_seen = ?7, provider = ?8
             WHERE issuer = ?1 AND subject = ?2",
            params![
                c.issuer,
                c.subject,
                c.email,
                c.email_verified,
                c.name,
                groups,
                now,
                s.provider.id
            ],
        )?;
    }
    Ok(())
}

fn sign_up(db: &Connection, s: &SignIn) -> Result<String, Refusal> {
    let id = format!("m-{}", &random_token()[..12]);
    let name = s.claims.display_name();
    db.execute(
        "INSERT INTO members (id, name, kind, token, status, created_at)
         VALUES (?1, ?2, 'person', ?3, 'pending', ?4)",
        params![id, name, random_token(), now_ms()],
    )?;
    record(
        db,
        (&id, &name),
        AuditAction::MemberSignedUp,
        &id,
        json!({ "provider": s.provider.id, "issuer": s.claims.issuer }),
    )?;
    Ok(id)
}

fn map_role(db: &Connection, member: &str, s: &SignIn) -> Result<Option<Ended>, Refusal> {
    let Some(wanted) = s.claims.mapped_role(s.provider) else {
        return Ok(None);
    };
    let Some(role) = role_id(db, wanted)? else {
        tracing::warn!(
            provider = %s.provider.id,
            "the provider maps to the role `{wanted}`, which the hub does not have"
        );
        return Ok(None);
    };
    let (status, held, source): (String, Option<String>, Option<String>) = db.query_row(
        "SELECT status, role, role_source FROM members WHERE id = ?1",
        [member],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let pinned = status == "approved" && source.as_deref() == Some("admin");
    if pinned || (status == "approved" && held.as_deref() == Some(role.as_str())) {
        return Ok(None);
    }
    db.execute(
        "UPDATE members SET status = 'approved', role = ?2, role_source = 'provider' WHERE id = ?1",
        params![member, role],
    )?;
    join_shared_channels(db, member)?;
    record(
        db,
        (&format!("provider:{}", s.provider.id), &s.provider.name),
        AuditAction::MemberRole,
        member,
        json!({
            "before": { "status": status, "role": held },
            "after": { "status": "approved", "role": role },
        }),
    )?;
    Ok(Some(Ended {
        member: member.to_string(),
        why: EndedWhy::RightsChanged,
        session: None,
    }))
}

pub(crate) fn admit(
    db: &mut Connection,
    s: &SignIn,
    linking: Option<&Member>,
    l: &Lifetimes,
) -> Result<Admitted, Refusal> {
    let tx = db.transaction()?;
    let c = s.claims;
    let owner: Option<String> = tx
        .query_row(
            "SELECT member FROM identities WHERE issuer = ?1 AND subject = ?2",
            params![c.issuer, c.subject],
            |r| r.get(0),
        )
        .optional()?;
    let member = match (linking, owner) {
        (Some(me), Some(other)) if other != me.id => {
            return Err(Refusal::Conflict(
                "this sign-in already belongs to another member of the hub".into(),
            ))
        }
        (Some(me), Some(_)) => {
            store_claims(&tx, &me.id, s, false)?;
            me.id.clone()
        }
        (Some(me), None) => {
            store_claims(&tx, &me.id, s, true)?;
            record(
                &tx,
                (&me.id, &me.name),
                AuditAction::IdentityLinked,
                &me.id,
                json!({ "provider": s.provider.id, "issuer": c.issuer, "email": c.email }),
            )?;
            me.id.clone()
        }
        (None, Some(member)) => {
            store_claims(&tx, &member, s, false)?;
            member
        }
        (None, None) => {
            let member = sign_up(&tx, s)?;
            store_claims(&tx, &member, s, true)?;
            member
        }
    };
    let status: String = tx.query_row(
        "SELECT status FROM members WHERE id = ?1 AND kind = 'person'",
        [&member],
        |r| r.get(0),
    )?;
    if status == "revoked" {
        return Err(Refusal::Denied(
            "this member was revoked from the hub".into(),
        ));
    }
    let ended: Vec<Ended> = map_role(&tx, &member, s)?.into_iter().collect();
    let approved: bool = tx.query_row(
        "SELECT status = 'approved' FROM members WHERE id = ?1",
        [&member],
        |r| r.get(0),
    )?;
    let issued = sessions::issue(&tx, &member, (&c.issuer, &c.subject), s.label, l)?;
    tx.commit()?;
    Ok(Admitted {
        issued,
        member,
        approved,
        ended,
    })
}

pub(crate) fn of_member(db: &Connection, member: &str) -> anyhow::Result<Vec<IdentityView>> {
    let mut st = db.prepare(
        "SELECT issuer, subject, provider, email, name, linked_at, last_seen FROM identities
         WHERE member = ?1 ORDER BY linked_at",
    )?;
    let rows = st.query_map([member], |r| {
        Ok(IdentityView {
            issuer: r.get(0)?,
            subject: r.get(1)?,
            provider: r.get(2)?,
            email: r.get(3)?,
            name: r.get(4)?,
            linked_at: r.get(5)?,
            last_seen: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn unlink(
    db: &mut Connection,
    me: &Member,
    issuer: &str,
    subject: &str,
) -> Result<Vec<Ended>, Refusal> {
    let tx = db.transaction()?;
    let used_now: Option<(String, String)> = match &me.session {
        Some(session) => tx
            .query_row(
                "SELECT issuer, subject FROM sessions WHERE id = ?1",
                [session],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?,
        None => None,
    };
    if used_now.as_ref() == Some(&(issuer.to_string(), subject.to_string())) {
        return Err(Refusal::Conflict(
            "you are signed in with this identity: sign in another way to unlink it".into(),
        ));
    }
    let removed = tx.execute(
        "DELETE FROM identities WHERE member = ?1 AND issuer = ?2 AND subject = ?3",
        params![me.id, issuer, subject],
    )?;
    if removed == 0 {
        return Err(Refusal::NotFound("no such identity on your member".into()));
    }
    let ended = sessions::revoke_identity(&tx, &me.id, issuer, subject)?
        .into_iter()
        .map(|session| Ended {
            member: me.id.clone(),
            why: EndedWhy::Revoked,
            session: Some(session),
        })
        .collect();
    record(
        &tx,
        (&me.id, &me.name),
        AuditAction::IdentityUnlinked,
        &me.id,
        json!({ "issuer": issuer, "subject": subject }),
    )?;
    tx.commit()?;
    Ok(ended)
}
