use super::ORG_ID;
use crate::admin::{record, AuditAction};
use crate::rights::Refusal;
use rusqlite::{params, Connection};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Namespace {
    host: String,
    path: String,
}

impl Namespace {
    fn parse(text: &str) -> Result<Self, Refusal> {
        let text = text.trim();
        let text = text.split_once("://").map_or(text, |(_, rest)| rest);
        let text = text.trim_matches('/');
        let (host, path) = text.split_once('/').unwrap_or((text, ""));
        let path = path.trim_matches('/');
        if host.is_empty()
            || host.contains(['@', ':'])
            || text.contains(char::is_whitespace)
            || path.contains("//")
        {
            return Err(Refusal::Invalid(format!(
                "`{text}` is not a namespace: give a forge host and a group path, such as `gitlab.example.com/acme`"
            )));
        }
        Ok(Self {
            host: host.to_ascii_lowercase(),
            path: path.to_lowercase(),
        })
    }

    fn holds(&self, remote_key: &str) -> bool {
        let Some(rest) = remote_key
            .strip_prefix(self.host.as_str())
            .and_then(|r| r.strip_prefix('/'))
        else {
            return false;
        };
        if self.path.is_empty() {
            return true;
        }
        rest.strip_prefix(self.path.as_str())
            .is_some_and(|r| r.is_empty() || r.starts_with('/'))
    }

    fn text(&self) -> String {
        if self.path.is_empty() {
            self.host.clone()
        } else {
            format!("{}/{}", self.host, self.path)
        }
    }
}

fn claimed(db: &Connection) -> rusqlite::Result<Vec<Namespace>> {
    db.prepare("SELECT host, path FROM namespaces WHERE org = ?1 ORDER BY host, path")?
        .query_map([ORG_ID], |r| {
            Ok(Namespace {
                host: r.get(0)?,
                path: r.get(1)?,
            })
        })?
        .collect()
}

pub(super) struct Admission {
    personal_hub: bool,
    namespaces: Vec<Namespace>,
}

impl Admission {
    pub(super) fn of(db: &Connection, personal_hub: bool) -> rusqlite::Result<Self> {
        Ok(Self {
            personal_hub,
            namespaces: claimed(db)?,
        })
    }

    pub(super) fn admits(&self, remote_key: &str) -> bool {
        self.personal_hub
            || self.namespaces.is_empty()
            || self.namespaces.iter().any(|n| n.holds(remote_key))
    }

    pub(super) fn namespaces(&self) -> Vec<String> {
        self.namespaces.iter().map(Namespace::text).collect()
    }
}

pub(super) fn claim(db: &Connection, actor: (&str, &str), text: &str) -> Result<(), Refusal> {
    let namespace = Namespace::parse(text)?;
    let added = db.execute(
        "INSERT INTO namespaces (org, host, path) VALUES (?1, ?2, ?3)
         ON CONFLICT (host, path) DO NOTHING",
        params![ORG_ID, namespace.host, namespace.path],
    )?;
    if added == 0 {
        return Ok(());
    }
    record(
        db,
        actor,
        AuditAction::NamespaceClaimed,
        &namespace.text(),
        json!({ "before": null, "after": namespace.text() }),
    )?;
    Ok(())
}

pub(super) fn release(db: &Connection, actor: (&str, &str), text: &str) -> Result<(), Refusal> {
    let namespace = Namespace::parse(text)?;
    let removed = db.execute(
        "DELETE FROM namespaces WHERE org = ?1 AND host = ?2 AND path = ?3",
        params![ORG_ID, namespace.host, namespace.path],
    )?;
    if removed == 0 {
        return Err(Refusal::NotFound(format!(
            "no namespace `{}`",
            namespace.text()
        )));
    }
    record(
        db,
        actor,
        AuditAction::NamespaceReleased,
        &namespace.text(),
        json!({ "before": namespace.text(), "after": null }),
    )?;
    Ok(())
}
