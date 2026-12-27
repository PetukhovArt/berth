use super::{delivery::destination, Access, Leased, KEY};
use crate::registry::epoch_ms;
use crate::store::Store;
use anyhow::{Context, Result};
use berth_core::model_access::usage::UsageQuery;
use berth_core::{AgentId, AgentKind};
use rusqlite::{params, Connection};

#[cfg(test)]
mod tests;

tokio::task_local! {
    pub(crate) static SPAWNED_BY: AgentId;
}

const RETENTION_MS: i64 = 30 * 86_400_000;
const OWNER_CAPACITY: i64 = 10_000;

#[derive(Clone)]
pub(crate) struct Owner {
    pub(crate) hub_key: String,
    pub(crate) member: String,
    pub(crate) workspace: String,
    pub(crate) project: String,
    pub(crate) agent: AgentId,
    pub(crate) parent: Option<AgentId>,
    pub(crate) agent_kind: AgentKind,
    pub(crate) provider: Option<String>,
    pub(crate) profile: Option<String>,
    pub(crate) machine: Option<String>,
    pub(crate) lease: Option<String>,
    pub(crate) from_ms: i64,
    pub(crate) until_ms: Option<i64>,
}

pub(crate) fn at(store: &Store, agent: &AgentId, at_ms: i64) -> Result<Option<Owner>> {
    Ok(read(&store.conn(), agent, at_ms)?.filter(|o| o.until_ms.is_none_or(|end| at_ms < end)))
}

pub(crate) fn latest(store: &Store, agent: &AgentId) -> Result<Option<Owner>> {
    read(&store.conn(), agent, i64::MAX)
}

fn read(db: &Connection, agent: &AgentId, at_ms: i64) -> Result<Option<Owner>> {
    let mut statement = db.prepare_cached(
        "SELECT o.hub, o.member, o.workspace, o.project, o.parent, o.agent_kind, o.provider,
                o.machine, o.lease, o.from_ms, o.until_ms, m.hub_key, a.acp_provider
         FROM usage_owners o JOIN agents a ON a.id=o.agent_id
         LEFT JOIN agent_model_access m ON m.agent_id=o.agent_id
         WHERE o.agent_id=?1 AND o.from_ms<=?2 ORDER BY o.from_ms DESC LIMIT 1",
    )?;
    let mut rows = statement.query(params![agent.as_str(), at_ms])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let hub_key = row
        .get::<_, Option<String>>(11)?
        .unwrap_or_else(|| KEY.to_owned());
    if destination(&hub_key) != row.get::<_, String>(0)? {
        return Ok(None);
    }
    let provider: Option<String> = row.get(6)?;
    let until_ms: Option<i64> = row.get(10)?;
    let current: Option<String> = row.get(12)?;
    let kind: String = row.get(5)?;
    if until_ms.is_none() && !matches_provider(provider.as_deref(), current.as_deref(), &kind) {
        return Ok(None);
    }
    Ok(Some(Owner {
        hub_key,
        member: row.get(1)?,
        workspace: row.get(2)?,
        project: row.get(3)?,
        agent: agent.clone(),
        parent: row.get::<_, Option<String>>(4)?.map(AgentId),
        agent_kind: AgentKind::parse(&kind).context("invalid usage agent kind")?,
        profile: provider
            .clone()
            .filter(|id| AgentKind::is_named_profile(id)),
        provider,
        machine: row.get(7)?,
        lease: row.get(8)?,
        from_ms: row.get(9)?,
        until_ms,
    }))
}

fn matches_provider(stored: Option<&str>, current: Option<&str>, kind: &str) -> bool {
    stored == current || (stored.is_none() && current == Some(kind))
}

pub(crate) fn embedded(store: &Store, member: &str) {
    identity(store, KEY, member, None);
    if retire_inactive(&store.conn()).is_err() {
        tracing::debug!("usage owner cleanup deferred");
    }
}

pub(crate) fn registered(store: &Store, hub: &str, machine: &str, member: &str) {
    if hub == KEY {
        let db = store.conn();
        if db
            .execute(
                "UPDATE usage_identities SET machine=CASE WHEN member=?1 THEN ?2 END
                 WHERE personal AND hub=?3 AND (member!=?1 OR machine IS NOT ?2)",
                params![member, machine, destination(KEY)],
            )
            .is_err()
        {
            tracing::debug!("usage machine unavailable");
        }
        return;
    }
    identity(store, hub, member, Some(machine));
}

fn identity(store: &Store, hub: &str, member: &str, machine: Option<&str>) {
    let db = store.conn();
    if db
        .execute(
            "INSERT INTO usage_identities(personal,hub,member,machine) VALUES (?1,?2,?3,?4)
             ON CONFLICT(personal) DO UPDATE SET hub=excluded.hub, member=excluded.member,
             machine=excluded.machine WHERE hub!=excluded.hub OR member!=excluded.member
             OR machine IS NOT excluded.machine",
            params![hub == KEY, destination(hub), member, machine],
        )
        .is_err()
    {
        let _ = db.execute(
            "DELETE FROM usage_identities WHERE personal=?1",
            [hub == KEY],
        );
        tracing::debug!("usage identity unavailable");
    }
}

enum Change<'a> {
    Launch(&'a Access),
    Renew(&'a Leased),
    Switch(&'a str),
}

pub(super) fn launch(store: &Store, agent: &AgentId, access: &Access) {
    record(store, agent, Change::Launch(access));
}

pub(super) fn renewed(store: &Store, agent: &AgentId, leased: &Leased) {
    record(store, agent, Change::Renew(leased));
}

pub(crate) fn switched(store: &Store, agent: &AgentId, provider: &str) {
    record(store, agent, Change::Switch(provider));
}

pub(crate) fn activity(db: &Connection, agent: &AgentId, inactive_at: i64) {
    if update_personal(db, agent, inactive_at).is_err() {
        tracing::debug!("usage owner unavailable");
    }
}

fn update_personal(db: &Connection, agent: &AgentId, inactive_at: i64) -> Result<()> {
    let Some(prior) = read(db, agent, i64::MAX)?.filter(|o| o.lease.is_none()) else {
        return Ok(());
    };
    if inactive_at > 0 {
        return close(db, agent, inactive_at);
    }
    let now = epoch_ms();
    if prior.until_ms.is_none_or(|end| end > now) {
        return Ok(());
    }
    let Some(mut next) = verified(db, agent, None)? else {
        return Ok(());
    };
    if prior.same_source(&next) && prior.provider == next.provider {
        next.from_ms = now;
        next.parent = prior.parent;
        insert(db, &next)?;
    }
    Ok(())
}

fn record(store: &Store, agent: &AgentId, change: Change<'_>) {
    if pin(store, agent, change).is_err() {
        tracing::debug!("usage owner unavailable");
    }
}

fn close(db: &Connection, agent: &AgentId, now: i64) -> Result<()> {
    let args = params![agent.as_str(), now];
    db.execute(
        "UPDATE usage_owners SET until_ms=?2
         WHERE agent_id=?1 AND (until_ms IS NULL OR until_ms>?2)",
        args,
    )
    .or_else(|_| {
        db.execute(
            "INSERT OR REPLACE INTO usage_owners
                (agent_id,from_ms,until_ms,hub,member,workspace,project,parent,agent_kind,provider,machine,lease)
             SELECT agent_id,from_ms,?2,hub,member,workspace,project,parent,agent_kind,provider,machine,lease
             FROM usage_owners WHERE agent_id=?1 AND (until_ms IS NULL OR until_ms>?2)",
            args,
        )
    })
    .or_else(|_| {
        db.execute(
            "DELETE FROM usage_owners WHERE agent_id=?1 AND (until_ms IS NULL OR until_ms>?2)",
            args,
        )
    })?;
    Ok(())
}

fn pin(store: &Store, agent: &AgentId, change: Change<'_>) -> Result<()> {
    let mut db = store.conn();
    let now = epoch_ms();
    if !matches!(change, Change::Launch(_)) {
        close(&db, agent, now)?;
    }
    let tx = db.transaction()?;
    let prior = read(&tx, agent, i64::MAX)?;
    let next = match (change, prior) {
        (Change::Launch(access), None) => {
            let leased = match access {
                Access::Personal => None,
                Access::Leased(l) => Some(l.as_ref()),
            };
            let mut owner = verified(&tx, agent, leased)?;
            if let (Some(o), Ok(parent)) = (&mut owner, SPAWNED_BY.try_with(Clone::clone)) {
                o.parent = read(&tx, &parent, o.from_ms)?
                    .filter(|p| p.same_scope(o) && p.until_ms.is_none_or(|end| o.from_ms < end))
                    .map(|p| p.agent);
            }
            owner
        }
        (change, Some(prior)) => {
            let candidate = match change {
                Change::Renew(leased) if prior.lease.is_some() => {
                    verified(&tx, agent, Some(leased))?.filter(|o| {
                        matches_provider(
                            prior.provider.as_deref(),
                            o.provider.as_deref(),
                            o.agent_kind.as_str(),
                        )
                    })
                }
                Change::Switch(provider) if prior.lease.is_none() => {
                    verified(&tx, agent, None)?.filter(|o| o.provider.as_deref() == Some(provider))
                }
                _ => None,
            };
            candidate.filter(|o| prior.same_source(o)).map(|mut o| {
                o.from_ms = o.from_ms.max(now);
                o.parent = prior.parent;
                o
            })
        }
        _ => None,
    };
    if let Some(owner) = next {
        insert(&tx, &owner)?;
    }
    tx.commit()?;
    Ok(())
}

impl Owner {
    fn same_source(&self, other: &Self) -> bool {
        self.same_scope(other)
            && self.project == other.project
            && self.machine == other.machine
            && self.agent_kind == other.agent_kind
    }

    pub(crate) fn same_scope(&self, other: &Self) -> bool {
        self.member == other.member
            && self.workspace == other.workspace
            && destination(&self.hub_key) == destination(&other.hub_key)
    }
}

fn verified(db: &Connection, agent: &AgentId, leased: Option<&Leased>) -> Result<Option<Owner>> {
    let hub = leased.map_or(KEY, |l| l.hub_key.as_str());
    let mut statement = db.prepare(
        "SELECT a.kind, a.acp_provider, a.created_at, p.id, w.hub_workspace, i.member, i.machine
         FROM agents a JOIN worktrees t ON t.id=a.worktree_id JOIN projects p ON p.id=t.project_id
         LEFT JOIN agent_model_access m ON m.agent_id=a.id
         LEFT JOIN hub_workspaces w ON w.workspace_id=p.workspace_id AND w.hub_key=?2
         JOIN usage_identities i ON i.personal=?3 AND i.hub=?4
         WHERE a.id=?1 AND m.hub_key IS ?7 AND m.account IS ?8 AND CASE WHEN ?5
           THEN i.machine=COALESCE(?6, (SELECT machine FROM machine_identity WHERE id=1))
           ELSE NOT a.archived AND a.ended_at=0 END",
    )?;
    let mut rows = statement.query(params![
        agent.as_str(),
        KEY,
        hub == KEY,
        destination(hub),
        leased.is_some(),
        crate::sandbox_run::mode().map(|mode| &mode.machine),
        leased.map(|l| &l.hub_key),
        leased.map(|l| &l.lease.account)
    ])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let kind = AgentKind::parse(&row.get::<_, String>(0)?).context("invalid agent kind")?;
    let provider: Option<String> = row.get(1)?;
    let kind = kind.of_chat_row(provider.as_deref());
    let mut from_ms: i64 = row.get(2)?;
    let member: String = row.get(5)?;
    let (workspace, lease, until_ms, machine) = match leased {
        None => (row.get(4)?, None, None, None),
        Some(l) => {
            let lease = &l.lease;
            let Some(at) = lease.at else { return Ok(None) };
            from_ms = from_ms.max(at);
            if lease.member.as_deref() != Some(&member)
                || from_ms.max(epoch_ms()) >= lease.expires_at
            {
                return Ok(None);
            }
            (
                lease.workspace.clone(),
                Some(lease.lease.clone()),
                Some(lease.expires_at),
                Some(row.get(6)?),
            )
        }
    };
    let scope = UsageQuery {
        member,
        workspace: workspace.unwrap_or_default(),
        ..Default::default()
    };
    if !scope.valid()
        || !AgentKind::NATIVE.contains(&kind)
        || provider
            .as_ref()
            .is_some_and(|id| AgentKind::of_provider(id) != kind)
    {
        return Ok(None);
    }
    Ok(Some(Owner {
        hub_key: hub.to_owned(),
        member: scope.member,
        workspace: scope.workspace,
        project: row.get(3)?,
        agent: agent.clone(),
        parent: None,
        agent_kind: kind,
        provider,
        profile: None,
        machine,
        lease,
        from_ms,
        until_ms,
    }))
}

fn retire_inactive(db: &Connection) -> Result<()> {
    db.execute(
        "UPDATE usage_owners AS o SET until_ms = CASE
             WHEN a.ended_at > 0 THEN a.ended_at
             WHEN a.archived_at > 0 THEN a.archived_at ELSE ?1 END
         FROM agents a WHERE a.id=o.agent_id AND o.until_ms IS NULL
           AND (a.archived OR a.ended_at > 0)",
        [epoch_ms()],
    )?;
    db.execute(
        "DELETE FROM usage_owners WHERE until_ms < ?1",
        [epoch_ms() - RETENTION_MS],
    )?;
    Ok(())
}

fn insert(db: &Connection, o: &Owner) -> Result<()> {
    let count: i64 = db.query_row("SELECT COUNT(*) FROM usage_owners", [], |r| r.get(0))?;
    if count >= OWNER_CAPACITY {
        retire_inactive(db)?;
    }
    db.execute(
        "DELETE FROM usage_owners WHERE until_ms < ?1 OR (agent_id=?2 AND until_ms<=from_ms)",
        params![epoch_ms() - RETENTION_MS, o.agent.as_str()],
    )?;
    let inserted = db.execute(
        "INSERT INTO usage_owners(agent_id,from_ms,until_ms,hub,member,workspace,project,
                                  parent,agent_kind,provider,machine,lease)
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12
         WHERE (SELECT COUNT(*) FROM usage_owners) < ?13",
        params![
            o.agent.as_str(),
            o.from_ms,
            o.until_ms,
            destination(&o.hub_key),
            o.member,
            o.workspace,
            o.project,
            o.parent.as_ref().map(AgentId::as_str),
            o.agent_kind.as_str(),
            o.provider,
            o.machine,
            o.lease,
            OWNER_CAPACITY
        ],
    )?;
    if inserted == 0 {
        tracing::warn!("usage owner history full, usage for this interval unavailable");
    }
    Ok(())
}
