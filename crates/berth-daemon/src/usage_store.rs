use anyhow::Result;
use berth_core::model_access::{cost, ModelRates};
use berth_core::{AgentId, ModelTokens, TokenUsage};
use rusqlite::params;
use serde_json::json;

use crate::registry::epoch_ms;
use crate::store::Store;
use crate::usage::Sweep;

fn stored(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn counted(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

pub(crate) fn record(store: &Store, swept: &Sweep) -> Result<()> {
    for (agent, session) in &swept.sessions {
        let held = crate::model_access::held_lease(agent);
        let mut conn = store.conn();
        let tx = conn.transaction()?;
        let key = [agent.as_str(), session.as_str()];
        let total = swept.tokens.get(agent);
        let partial = swept.partial.contains(agent);
        let known = !swept.incomplete.contains(agent);
        let mut lease = None;
        let mut at = epoch_ms();
        let mut previous = (0u64, 0u64);
        let mut stale = Vec::new();
        {
            let mut query = tx.prepare(
                "SELECT model, lease, updated_at, input + cache_read + cache_write_5m + cache_write_1h, output
                 FROM agent_usage WHERE agent_id = ?1 AND session = ?2"
            )?;
            let mut rows = query.query(key)?;
            while let Some(row) = rows.next()? {
                let model: String = row.get(0)?;
                if total.is_none_or(|t| !t.by_model.iter().any(|m| m.model == model)) {
                    stale.push(model);
                }
                lease = lease.or(row.get::<_, Option<String>>(1)?);
                at = at.max(row.get::<_, i64>(2)?.saturating_add(1));
                previous.0 += counted(row.get(3)?);
                previous.1 += counted(row.get(4)?);
            }
        }
        let Some(total) = total.filter(|t| {
            if !partial || swept.replacements.contains(agent) {
                return true;
            }
            let (input, output) = t.by_model.iter().fold((0, 0), |(i, o), m| {
                (
                    i + m.input + m.cache_read + m.cache_write_5m + m.cache_write_1h,
                    o + m.output,
                )
            });
            input >= previous.0 && output >= previous.1 && (known || stale.is_empty())
        }) else {
            tx.execute(
                "UPDATE agent_usage SET partial = 1, total_known = 0
                        WHERE agent_id = ?1 AND session = ?2 AND total_known = 1",
                key,
            )?;
            tx.commit()?;
            continue;
        };
        let lease = lease.or(held);
        for model in stale {
            tx.execute(
                "DELETE FROM agent_usage WHERE agent_id = ?1 AND session = ?2 AND model = ?3",
                params![agent.as_str(), session, model],
            )?;
        }
        for tokens in &total.by_model {
            tx.execute(
                "INSERT INTO agent_usage
                 (agent_id, session, model, input, output, cache_read, cache_write_5m,
                  cache_write_1h, lease, updated_at, partial, total_known)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12 WHERE EXISTS (SELECT 1 FROM agents WHERE id = ?1)
                 ON CONFLICT (agent_id, session, model) DO UPDATE SET
                   input = excluded.input,
                   output = excluded.output,
                   cache_read = excluded.cache_read,
                   cache_write_5m = excluded.cache_write_5m,
                   cache_write_1h = excluded.cache_write_1h,
                   lease = COALESCE(agent_usage.lease, excluded.lease),
                   partial = excluded.partial,
                   total_known = excluded.total_known,
                   updated_at = excluded.updated_at
                 WHERE input != excluded.input OR output != excluded.output
                    OR cache_read != excluded.cache_read
                    OR cache_write_5m != excluded.cache_write_5m
                    OR cache_write_1h != excluded.cache_write_1h
                    OR partial != excluded.partial OR total_known != excluded.total_known
                    OR (lease IS NULL AND excluded.lease IS NOT NULL)",
                params![
                    agent.as_str(),
                    session,
                    tokens.model,
                    stored(tokens.input),
                    stored(tokens.output),
                    stored(tokens.cache_read),
                    stored(tokens.cache_write_5m),
                    stored(tokens.cache_write_1h),
                    lease,
                    at,
                    partial,
                    known,
                ],
            )?;
        }
        tx.commit()?;
    }
    Ok(())
}

pub(crate) struct AgentUsage {
    pub(crate) agent: AgentId,
    pub(crate) tokens: TokenUsage,
    partial: bool,
    total_known: bool,
}

pub(crate) fn read(store: &Store, agent: Option<&AgentId>) -> Result<Vec<AgentUsage>> {
    let conn = store.conn();
    let mut stmt = conn.prepare(
        "SELECT agent_id, model, SUM(input), SUM(output), SUM(cache_read),
                SUM(cache_write_5m), SUM(cache_write_1h), MAX(partial OR model = 'unknown'), MIN(total_known)
         FROM agent_usage
         WHERE ?1 IS NULL OR agent_id = ?1
         GROUP BY agent_id, model
         ORDER BY agent_id, MIN(rowid)",
    )?;
    let rows = stmt.query_map(params![agent.map(AgentId::as_str)], |r| {
        Ok((
            r.get::<_, String>(0)?,
            ModelTokens {
                model: r.get(1)?,
                input: counted(r.get(2)?),
                output: counted(r.get(3)?),
                cache_read: counted(r.get(4)?),
                cache_write_5m: counted(r.get(5)?),
                cache_write_1h: counted(r.get(6)?),
            },
            r.get::<_, bool>(7)?,
            r.get::<_, bool>(8)?,
        ))
    })?;
    let mut out: Vec<AgentUsage> = Vec::new();
    for row in rows {
        let (agent, tokens, partial, total_known) = row?;
        match out.last_mut() {
            Some(last) if last.agent.as_str() == agent => {
                last.partial |= partial;
                last.total_known &= total_known;
                last.tokens.by_model.push(tokens);
            }
            _ => out.push(AgentUsage {
                agent: AgentId(agent),
                partial,
                total_known,
                tokens: TokenUsage {
                    by_model: vec![tokens],
                },
            }),
        }
    }
    Ok(out)
}

pub(crate) fn get(store: &Store, agent: Option<&AgentId>, personal: &ModelRates) -> Result<String> {
    let mut agents = Vec::new();
    for usage in read(store, agent)? {
        let payer = crate::model_access::payer(store, &usage.agent, personal)?;
        agents.push(json!({
            "agent": usage.agent,
            "paid_by": payer.account.as_deref().unwrap_or("personal"),
            "by_model": usage.tokens.by_model,
            "partial": usage.partial,
            "total_known": usage.total_known,
            "cost": if usage.partial { None } else { cost(&usage.tokens, &payer.rates) },
        }));
    }
    Ok(json!({ "agents": agents }).to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use berth_core::model_access::ModelRate;

    use super::*;
    use crate::hooks::HookEnv;
    use crate::registry::tests::{seed_agent, seed_projects, seed_worktree};
    use crate::registry::Daemon;

    #[test]
    fn an_ended_sessions_totals_are_read_after_a_daemon_restart_with_the_cost_from_the_rates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("berth.db");
        let a1 = AgentId("a1".into());
        {
            let daemon = Daemon::new(
                Arc::new(Store::open(&path).unwrap()),
                HookEnv {
                    port: 0,
                    token: String::new(),
                },
            );
            seed_projects(&daemon, &["p"]);
            seed_worktree(&daemon, "p", "w", "/tmp/p", true);
            seed_agent(&daemon, "a1", "w", Some("s1"));
            let mut total = TokenUsage::default();
            total.add(
                "claude-sonnet-5",
                &ModelTokens {
                    input: 1_000_000,
                    output: 100_000,
                    ..Default::default()
                },
            );
            let swept = Sweep {
                tokens: HashMap::from([(a1.clone(), total)]),
                sessions: HashMap::from([(a1.clone(), "s1".to_owned())]),
                ..Default::default()
            };
            record(&daemon.store, &swept).unwrap();
            daemon.store.set_agent_ended(&a1, true).unwrap();
        }

        let store = Store::open(&path).unwrap();
        let usage = read(&store, Some(&a1)).unwrap();
        assert_eq!(usage.len(), 1);
        assert_eq!(usage[0].tokens.by_model[0].input, 1_000_000);
        let rates = ModelRates::from([(
            "claude-sonnet".to_owned(),
            ModelRate {
                input: 3.0,
                output: 15.0,
                cache_read: None,
                cache_write_5m: None,
                cache_write_1h: None,
            },
        )]);
        let got: serde_json::Value =
            serde_json::from_str(&get(&store, Some(&a1), &rates).unwrap()).unwrap();
        assert_eq!(got["agents"][0]["paid_by"], "personal");
        assert_eq!(got["agents"][0]["cost"], 4.5);
        let unrated: serde_json::Value =
            serde_json::from_str(&get(&store, Some(&a1), &ModelRates::new()).unwrap()).unwrap();
        assert!(unrated["agents"][0]["cost"].is_null());
    }
}
