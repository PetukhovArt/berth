use std::collections::BTreeMap;

use anyhow::Result;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use berth_core::git_remote::GitRemote;
use berth_core::tracker::{TrackerKind, TrackerProject};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::rights::authorize_token;
use crate::{work_items, Hub, Permission};

#[derive(Clone, Copy)]
pub struct FactoryWatch<'a> {
    pub workspace: &'a str,
    pub project: &'a TrackerProject,
    pub key: &'a str,
    pub number: u64,
    pub target: &'a str,
    pub default_branch: Option<&'a str>,
    pub created_at: &'a str,
    pub merged_at: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Merged {
    pub run: String,
    pub project: String,
    pub forge: TrackerKind,
    pub number: i64,
    pub merged_at: i64,
}

impl Hub {
    pub fn observe_factory_mr(&self, token: &str, watch: FactoryWatch<'_>) -> Result<bool> {
        let Some(store) = self.store.upgrade() else {
            return Ok(false);
        };
        let store = store.lock().unwrap();
        if !store.personal_hub {
            return Ok(false);
        }
        let Ok(member) = authorize_token(&store, token, Permission::RulesWrite)
            .and_then(|who| who.into_member())
        else {
            return Ok(false);
        };
        watch.record(&store.db, &member.id)
    }
}

fn timestamp(db: &Connection, value: &str) -> Result<Option<i64>> {
    Ok(db.query_row(
        "SELECT CAST(round(unixepoch(?1,'subsec')*1000) AS INTEGER)",
        [value],
        |r| r.get(0),
    )?)
}

impl FactoryWatch<'_> {
    fn record(self, db: &Connection, member: &str) -> Result<bool> {
        let host = match self.project.kind {
            TrackerKind::Github => "github.com",
            TrackerKind::Gitlab => self.project.host.as_deref().unwrap_or_default(),
            TrackerKind::Jira => return Ok(false),
        };
        if host.is_empty()
            || host.contains("://")
            || self.number == 0
            || self.number > i64::MAX as u64
            || self.target.trim().is_empty()
        {
            return Ok(false);
        }
        let now = crate::store::now_ms();
        let Some(created) = timestamp(db, self.created_at)?.filter(|t| *t <= now) else {
            return Ok(false);
        };
        let remote = GitRemote {
            host: host.into(),
            path: self.project.project.clone(),
        };
        let Some((run, project)) = self.intake(db, member, &remote.key(), created)? else {
            return Ok(false);
        };
        let id = serde_json::to_vec(&(
            &project,
            &self.project.kind,
            self.number,
            created,
            self.target,
        ))?;
        let fingerprint = URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, &id));
        let previous: Option<(String, Option<String>)> = db.query_row(
            "SELECT kind, json_extract(detail,'$.fingerprint') FROM work_item_log
             WHERE key = ?1 AND run = ?2 AND kind IN ('forge_opened','forge_merged','forge_ambiguous')
               AND (kind != 'forge_opened' OR json_extract(detail,'$.verified') = 1)
             ORDER BY n DESC LIMIT 1", params![self.key, run], |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?;
        let (kind, detail) = match (self.merged_at, previous) {
            (None, None) => (
                "forge_opened",
                json!({"fingerprint":fingerprint, "verified":true}),
            ),
            (None, Some((_, Some(other)))) if other != fingerprint => {
                ("forge_ambiguous", json!({}))
            }
            (Some(at), Some((kind, Some(seen))))
                if kind == "forge_opened" && seen == fingerprint =>
            {
                let Some(at) = timestamp(db, at)?.filter(|t| (created..=now).contains(t)) else {
                    return Ok(false);
                };
                (
                    "forge_merged",
                    json!({"fingerprint":fingerprint, "project":project, "forge":self.project.kind, "number":self.number, "merged_at":at}),
                )
            }
            _ => return Ok(false),
        };
        work_items::note(db, self.key, kind, Some(&run), detail)?;
        Ok(true)
    }

    fn intake(
        &self,
        db: &Connection,
        member: &str,
        remote: &str,
        created: i64,
    ) -> Result<Option<(String, String)>> {
        let latest_placement = if self.created_at.contains('.') {
            created
        } else {
            created + 999
        };
        Ok(db.query_row(
            "WITH intake AS (
                SELECT l.run, l.n, r.rule, r.status, r.owner,
                       json_extract(v.ast, '$.trigger.source.blueprint') AS binding
                FROM work_item_log l
                JOIN rule_runs r ON r.id = l.run
                LEFT JOIN rule_versions v ON v.rule = r.rule AND v.version = r.version
                WHERE l.key = ?1 AND l.kind = 'run_started'
                  AND (v.ast IS NULL OR json_extract(v.ast, '$.trigger.on') = 'tracker.issue_taken')
                ORDER BY l.n DESC LIMIT 1
            )
            SELECT i.run, p.id FROM intake i
            JOIN rules entry ON entry.id = i.rule AND entry.status = 'live'
            JOIN work_item_log l ON l.key = ?1 AND l.n >= i.n AND l.kind = 'run_started'
            JOIN rule_runs r ON r.id = l.run AND r.owner = i.owner
            JOIN rules placement ON placement.id = r.rule AND placement.status = 'live'
            JOIN rule_versions v ON v.rule = r.rule AND v.version = r.version
            JOIN machine_work m ON m.run = r.id AND m.requester = r.owner
            JOIN audit placed ON placed.target = m.id AND placed.actor = m.requester
              AND placed.action = 'agent.placed' AND placed.at <= ?11
            JOIN projects p ON p.id = json_extract(m.payload,'$.project.id')
            WHERE i.owner = ?2 AND json_extract(i.binding,'$.workspace') = ?3
              AND i.status IN ('live','done') AND r.status IN ('live','done')
              AND json_extract(i.binding,'$.forge') = ?4
              AND json_extract(i.binding,'$.revision') = json_extract(v.ast,'$.trigger.source.blueprint.revision')
              AND p.remote = ?5
              AND m.status = 'done' AND length(json_extract(m.result,'$.agent')) > 0
              AND json_extract(m.payload,'$.branch') = 'factory/' || ?1
              AND coalesce(json_extract(m.payload,'$.base'), ?10) = ?7
              AND NOT EXISTS (
                SELECT 1 FROM work_item_log d JOIN machine_work delivery ON delivery.run = d.run
                WHERE d.key = ?1 AND d.n >= i.n AND d.kind = 'run_started'
                  AND json_extract(delivery.payload,'$.via') = 'open'
                  AND json_extract(delivery.result,'$.report.outcome') = 'opened'
                  AND (json_extract(delivery.result,'$.report.merge_request.iid') IS NOT ?8
                    OR json_extract(delivery.result,'$.report.merge_request.project') IS NOT ?4
                    OR json_extract(delivery.result,'$.report.merge_request.forge') IS NOT ?9))
              AND NOT EXISTS (SELECT 1 FROM work_item_log later WHERE later.key = ?1
                AND later.n > i.n AND (later.kind = 'run_stopped'
                  OR (later.kind = 'moved' AND (later.from_state = 'closed'
                    OR (later.to_state = 'closed' AND later.at < ?6)))))
            LIMIT 1",
            params![self.key, member, self.workspace, self.project.project, remote, created, self.target, self.number as i64, json!(self.project.kind).as_str(), self.default_branch, latest_placement],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?)
    }
}

pub(super) fn confirmed(db: &Connection, viewer: &str) -> Result<BTreeMap<String, Merged>> {
    Ok(verified(db, Some(viewer))?
        .into_iter()
        .map(|(_, merged, _)| (merged.run.clone(), merged))
        .collect())
}

pub(super) fn merges(db: &Connection, viewer: Option<&str>) -> Result<BTreeMap<String, Merged>> {
    Ok(verified(db, viewer)?
        .into_iter()
        .filter(|(_, _, current)| *current)
        .map(|(key, merged, _)| (key, merged))
        .collect())
}

fn verified(db: &Connection, viewer: Option<&str>) -> Result<Vec<(String, Merged, bool)>> {
    let mut st = db.prepare(
        "SELECT m.key, json_set(m.detail, '$.run', m.run),
           i.n IS (SELECT l.n FROM work_item_log l
             JOIN rule_runs r ON r.id = l.run
             LEFT JOIN rule_versions v ON v.rule = r.rule AND v.version = r.version
             WHERE l.key = m.key AND l.kind = 'run_started'
               AND (v.ast IS NULL OR json_extract(v.ast, '$.trigger.on') = 'tracker.issue_taken')
             ORDER BY l.n DESC LIMIT 1)
           AND NOT EXISTS (SELECT 1 FROM work_item_log l WHERE l.key = m.key AND l.n > m.n
             AND l.kind = 'moved' AND l.from_state = 'closed')
         FROM work_item_log m
         JOIN work_item_log i ON i.key = m.key AND i.run = m.run AND i.kind = 'run_started'
         WHERE m.kind = 'forge_merged'
           AND (?1 IS NULL OR EXISTS (SELECT 1 FROM rule_runs r WHERE r.id = m.run AND r.owner = ?1))
           AND EXISTS (SELECT 1 FROM work_item_log o WHERE o.key = m.key AND o.run = m.run
             AND o.n > i.n AND o.n < m.n AND o.kind = 'forge_opened'
             AND json_extract(o.detail,'$.verified') = 1
             AND json_extract(o.detail,'$.fingerprint') = json_extract(m.detail,'$.fingerprint'))
           AND NOT EXISTS (SELECT 1 FROM work_item_log l WHERE l.key = m.key AND l.run = m.run
             AND l.n > m.n AND l.kind IN ('forge_ambiguous','forge_merged'))",
    )?;
    let mut rows = st.query([viewer])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        if let Ok(merged) = serde_json::from_str(&row.get::<_, String>(1)?) {
            found.push((row.get(0)?, merged, row.get(2)?));
        }
    }
    Ok(found)
}
