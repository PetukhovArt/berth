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
    let at = epoch_ms();
    let rows: Vec<(&AgentId, &String, &TokenUsage, Option<String>)> = swept
        .tokens
        .iter()
        .filter_map(|(agent, total)| {
            let session = swept.sessions.get(agent)?;
            Some((
                agent,
                session,
                total,
                crate::model_access::held_lease(agent),
            ))
        })
        .collect();
    let conn = store.conn();
    for (agent, session, total, lease) in rows {
        for tokens in &total.by_model {
            let saved = conn.execute(
                "INSERT INTO agent_usage
                 (agent_id, session, model, input, output, cache_read, cache_write_5m,
                  cache_write_1h, lease, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT (agent_id, session, model) DO UPDATE SET
                   input = excluded.input,
                   output = excluded.output,
                   cache_read = excluded.cache_read,
                   cache_write_5m = excluded.cache_write_5m,
                   cache_write_1h = excluded.cache_write_1h,
                   lease = COALESCE(agent_usage.lease, excluded.lease),
                   updated_at = excluded.updated_at
                 WHERE input != excluded.input OR output != excluded.output
                    OR cache_read != excluded.cache_read
                    OR cache_write_5m != excluded.cache_write_5m
                    OR cache_write_1h != excluded.cache_write_1h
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
                ],
            );
            if let Err(e) = saved {
                tracing::debug!(agent = %agent, error = %e, "the agent went away before its usage was saved");
            }
        }
    }
    Ok(())
}

pub(crate) struct AgentUsage {
    pub(crate) agent: AgentId,
    pub(crate) tokens: TokenUsage,
}

pub(crate) fn read(store: &Store, agent: Option<&AgentId>) -> Result<Vec<AgentUsage>> {
    let conn = store.conn();
    let mut stmt = conn.prepare(
        "SELECT agent_id, model, SUM(input), SUM(output), SUM(cache_read),
                SUM(cache_write_5m), SUM(cache_write_1h)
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
        ))
    })?;
    let mut out: Vec<AgentUsage> = Vec::new();
    for row in rows {
        let (agent, tokens) = row?;
        match out.last_mut() {
            Some(last) if last.agent.as_str() == agent => last.tokens.by_model.push(tokens),
            _ => out.push(AgentUsage {
                agent: AgentId(agent),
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
            "cost": cost(&usage.tokens, &payer.rates),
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
