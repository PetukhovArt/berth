use crate::rights::{authorize, role_permissions, Member, Need, Permission, Refusal};
use crate::server::{Reply, Shared};
use crate::store::{now_ms, Store};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use berth_core::agent::AgentKind;
use berth_core::model_access::usage::*;
use berth_core::model_access::{AccessKind, EffectivePolicy, WorkspaceRef};
use rusqlite::{params, OptionalExtension};
use serde_json::json;
use std::collections::BTreeSet;

pub(crate) async fn ingest(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(batch): Json<UsageBatch>,
) -> Reply {
    let mut store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Permission::ModelsUse)?.into_member()?;
    let now = now_ms();
    if !batch.valid()
        || batch
            .events
            .iter()
            .any(|e| !(now - RETENTION_MS..=now + CLOCK_SKEW_MS).contains(&e.at_ms))
    {
        return Err(Refusal::Invalid("invalid or expired usage batch".into()).into());
    }
    let account = store.usage_payer(&member, &batch)?;
    store.accept_usage(&batch, account.as_deref(), now - RETENTION_MS)?;
    Ok(Json(json!(UsageReceipt { id: batch.id })))
}

pub(crate) async fn view(
    State(s): State<Shared>,
    headers: HeaderMap,
    Json(query): Json<UsageQuery>,
) -> Reply {
    let store = s.store.lock().unwrap();
    let member = authorize(&store, &headers, Need::Signed)?.into_member()?;
    if !query.valid() {
        return Err(Refusal::Invalid("invalid usage query".into()).into());
    }
    let accounts = store.usage_accounts(&member, &query.member, &query.workspace)?;
    let view = store.event_usage(&query, &accounts)?;
    Ok(Json(json!(view)))
}

const RETENTION_MS: i64 = 30 * 86_400_000;
const CLOCK_SKEW_MS: i64 = 5 * 60_000;
const MEMBER_EVENTS_MAX: i64 = 100_000;
const HUB_EVENTS_MAX: i64 = 1_000_000;
const GROUPS_MAX: i64 = 512;

fn denied() -> Refusal {
    Refusal::Denied("no access to this usage scope".into())
}

struct UsageAccounts {
    personal: bool,
    leased: Vec<String>,
}

impl Store {
    fn usage_accounts(
        &self,
        actor: &Member,
        owner: &str,
        workspace: &str,
    ) -> Result<UsageAccounts, Refusal> {
        let allowed = if actor.id == owner {
            actor.holds(Permission::ModelsUse)
        } else {
            !self.personal_hub && actor.holds(Permission::ModelsManage)
        };
        if !allowed || (self.personal_hub && !actor.holds(Permission::AdminManage)) {
            return Err(denied());
        }
        let (role, name): (String, String) = self
            .db
            .query_row(
                "SELECT m.role, w.name FROM members m JOIN workspaces w ON w.id = ?2
                 JOIN organization o ON o.id = w.org
                 WHERE m.id = ?1 AND m.status = 'approved' AND m.kind = 'person' AND o.id = ?3",
                params![owner, workspace, crate::org::ORG_ID],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(denied)?;
        let policy = EffectivePolicy::of(
            &super::policies(&self.db)?,
            Some(&WorkspaceRef {
                id: workspace.to_owned(),
                name,
            }),
        );
        let personal = self.personal_hub && policy.allows(AccessKind::Personal);
        let held = role_permissions(&self.db, &role)?;
        if !held.contains(&Permission::ModelsUse) {
            return Err(denied());
        }
        let leased = self
            .db
            .prepare_cached(
                "SELECT DISTINCT account FROM model_leases WHERE member = ?1 AND workspace = ?2",
            )?
            .query_map(params![owner, workspace], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<BTreeSet<_>>>()?;
        let accounts: Vec<_> = super::accounts(&self.db)?
            .into_iter()
            .filter(|v| leased.contains(&v.id))
            .filter(|v| v.status == super::AccountStatus::On && policy.admits(&v.account))
            .filter(|v| {
                v.account.kind != AccessKind::ServiceAccount
                    || held.contains(&Permission::ModelsService)
            })
            .map(|v| v.id)
            .collect();
        if !personal && accounts.is_empty() {
            return Err(denied());
        }
        Ok(UsageAccounts {
            personal,
            leased: accounts,
        })
    }

    fn usage_payer(&self, writer: &Member, batch: &UsageBatch) -> Result<Option<String>, Refusal> {
        if batch.member != writer.id {
            return Err(denied());
        }
        let accounts = self.usage_accounts(writer, &batch.member, &batch.workspace)?;
        if batch.lease.is_none() {
            return accounts.personal.then_some(None).ok_or_else(denied);
        }
        let (account, start, end): (String, i64, i64) = self
            .db
            .query_row(
                "SELECT l.account, l.at, l.expires_at FROM model_leases l
                 JOIN machines m ON m.member = l.member AND m.removed_at IS NULL
                 WHERE l.id = ?1 AND l.member = ?2 AND l.workspace = ?3
                   AND l.agent_kind = ?4 AND m.id = ?5",
                params![
                    batch.lease,
                    writer.id,
                    batch.workspace,
                    batch.agent_kind.as_str(),
                    batch.machine
                ],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or_else(denied)?;
        if !accounts.leased.contains(&account)
            || batch
                .events
                .iter()
                .any(|e| !(start..end).contains(&e.at_ms))
        {
            return Err(denied());
        }
        Ok(Some(account))
    }

    fn accept_usage(
        &mut self,
        batch: &UsageBatch,
        account: Option<&str>,
        cutoff: i64,
    ) -> Result<(), Refusal> {
        self.db.execute(
            "DELETE FROM model_usage_events WHERE rowid IN
             (SELECT rowid FROM model_usage_events WHERE last_at < ?1 ORDER BY last_at LIMIT 1024)",
            [cutoff],
        )?;
        let tx = self.db.transaction()?;
        let mut insert = tx.prepare_cached(
            "INSERT INTO model_usage_events
             (member,workspace,kind,origin,at,last_at,account,agent,parent,project,provider,
              model,profile,effort,input,output,cache_read,cache_write_5m,cache_write_1h,reasoning,partial)
             VALUES (?1,?2,?3,?4,?5,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)
             ON CONFLICT(member,workspace,kind,origin) DO UPDATE SET
               at = MIN(at,excluded.at), last_at = MAX(last_at,excluded.last_at),
               conflict = conflict OR (account,model,input,output,cache_read,cache_write_5m,cache_write_1h,reasoning)
                 IS NOT (excluded.account,excluded.model,excluded.input,excluded.output,
                         excluded.cache_read,excluded.cache_write_5m,excluded.cache_write_1h,excluded.reasoning),
               partial = partial OR excluded.partial OR (agent,parent,project,provider,profile,effort)
                 IS NOT (excluded.agent,excluded.parent,excluded.project,excluded.provider,excluded.profile,excluded.effort),
               agent = CASE WHEN agent = excluded.agent THEN agent END,
               parent = CASE WHEN parent = excluded.parent THEN parent END,
               project = CASE WHEN project = excluded.project THEN project END,
               provider = CASE WHEN provider = excluded.provider THEN provider END,
               profile = CASE WHEN profile = excluded.profile THEN profile END,
               effort = CASE WHEN effort = excluded.effort THEN effort END
             WHERE (at,account,model,input,output,cache_read,cache_write_5m,cache_write_1h,reasoning,
                    agent,parent,project,provider,profile,effort,partial)
               IS NOT (excluded.at,excluded.account,excluded.model,excluded.input,excluded.output,
                       excluded.cache_read,excluded.cache_write_5m,excluded.cache_write_1h,excluded.reasoning,
                       excluded.agent,excluded.parent,excluded.project,excluded.provider,excluded.profile,
                       excluded.effort,excluded.partial)"
        )?;
        for e in &batch.events {
            let b = &e.buckets;
            if !b.positive() {
                continue;
            }
            insert.execute(params![
                batch.member,
                batch.workspace,
                batch.agent_kind.as_str(),
                e.origin,
                e.at_ms,
                account,
                e.agent,
                e.parent,
                e.project,
                e.provider,
                e.model,
                e.profile,
                e.effort.map(|v| json!(v).to_string()),
                b.input.map(|n| n as i64),
                b.output.map(|n| n as i64),
                b.cache_read.map(|n| n as i64),
                b.cache_write_5m.map(|n| n as i64),
                b.cache_write_1h.map(|n| n as i64),
                b.reasoning.map(|n| n as i64),
                e.partial || b.input.is_none() || b.output.is_none(),
            ])?;
        }
        drop(insert);
        let full: bool = tx.query_row(
            "SELECT (SELECT COUNT(*) FROM model_usage_events WHERE member = ?1) > ?2
                 OR (SELECT COUNT(*) FROM model_usage_events) > ?3",
            params![batch.member, MEMBER_EVENTS_MAX, HUB_EVENTS_MAX],
            |r| r.get(0),
        )?;
        if full {
            return Err(Refusal::Busy("usage storage full, retry later".into()));
        }
        tx.commit()?;
        Ok(())
    }

    fn event_usage(
        &self,
        query: &UsageQuery,
        accounts: &UsageAccounts,
    ) -> Result<UsageView, Refusal> {
        let cutoff = now_ms() - RETENTION_MS;
        let from = query.from_ms.unwrap_or(cutoff);
        let mut view = UsageView {
            partial: from < cutoff,
            rows: Vec::new(),
            conflicts: 0,
        };
        let mut stmt = self.db.prepare_cached(
            "SELECT kind,agent,parent,project,provider,model,profile,effort,account,
                CASE WHEN COUNT(input) = COUNT(*) THEN SUM(input) END,
                CASE WHEN COUNT(output) = COUNT(*) THEN SUM(output) END,
                CASE WHEN COUNT(cache_read) = COUNT(*) THEN SUM(cache_read) END,
                CASE WHEN COUNT(cache_write_5m) = COUNT(*) THEN SUM(cache_write_5m) END,
                CASE WHEN COUNT(cache_write_1h) = COUNT(*) THEN SUM(cache_write_1h) END,
                CASE WHEN COUNT(reasoning) = COUNT(*) THEN SUM(reasoning) END,
                COUNT(*), MAX(partial), conflict
             FROM model_usage_events
             WHERE member = ?1 AND workspace = ?2 AND at >= ?3 AND at < ?4
               AND (?5 IS NULL OR agent = ?5)
               AND ((?6 AND account IS NULL) OR account IN (SELECT value FROM json_each(?7)))
             GROUP BY conflict,
                IIF(conflict,NULL,kind), IIF(conflict,NULL,agent), IIF(conflict,NULL,parent),
                IIF(conflict,NULL,project), IIF(conflict,NULL,provider), IIF(conflict,NULL,model),
                IIF(conflict,NULL,profile), IIF(conflict,NULL,effort), IIF(conflict,NULL,account)
             ORDER BY conflict,kind,agent,parent,project,provider,model,profile,effort,account
             LIMIT ?8",
        )?;
        let mut rows = stmt.query(params![
            query.member,
            query.workspace,
            from.max(cutoff),
            query.to_ms.unwrap_or(i64::MAX),
            query.agent,
            accounts.personal,
            json!(accounts.leased).to_string(),
            GROUPS_MAX + 1,
        ])?;
        while let Some(r) = rows.next()? {
            let events = r.get::<_, i64>(15)? as u64;
            if r.get::<_, bool>(17)? {
                view.partial = true;
                view.conflicts = events;
                continue;
            }
            if view.rows.len() == GROUPS_MAX as usize {
                return Err(Refusal::Invalid("narrow usage by time or agent".into()));
            }
            view.partial |= r.get::<_, bool>(16)?;
            let bucket = |i: usize| r.get::<_, Option<i64>>(i).map(|n| n.map(|v| v as u64));
            view.rows.push(UsageRow {
                agent_kind: AgentKind::parse(&r.get::<_, String>(0)?)
                    .ok_or_else(|| anyhow::anyhow!("unknown usage Agent Kind"))?,
                agent: r.get(1)?,
                parent: r.get(2)?,
                project: r.get(3)?,
                provider: r.get(4)?,
                model: r.get(5)?,
                profile: r.get(6)?,
                effort: r
                    .get::<_, Option<String>>(7)?
                    .map(|s| serde_json::from_str(&s))
                    .transpose()
                    .map_err(anyhow::Error::from)?,
                account: r.get(8)?,
                buckets: UsageBuckets {
                    input: bucket(9)?,
                    output: bucket(10)?,
                    cache_read: bucket(11)?,
                    cache_write_5m: bucket(12)?,
                    cache_write_1h: bucket(13)?,
                    reasoning: bucket(14)?,
                },
                events,
            });
        }
        Ok(view)
    }
}
