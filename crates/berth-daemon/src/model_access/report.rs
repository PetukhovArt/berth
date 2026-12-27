use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use berth_core::model_access::usage_session;
use berth_core::ModelTokens;
use berth_hub::{UsageReport, USAGE_MODELS_MAX};
use rusqlite::params;

use super::{client_of, delivery, epoch_ms, hubs, RuleHubs};
use crate::registry::Daemon;
use crate::store::Store;

const EVERY: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq)]
pub(super) struct Pending {
    pub(super) hub_key: String,
    pub(super) agent: String,
    pub(super) session: String,
    pub(super) lease: String,
    pub(super) by_model: Vec<ModelTokens>,
    pub(super) updated_at: i64,
}

fn counted(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

pub(super) fn pending(store: &Store) -> Result<Vec<Pending>> {
    let conn = store.conn();
    let mut stmt = conn.prepare(
        "SELECT m.hub_key, u.agent_id, u.session, u.lease, u.model, u.input, u.output,
                u.cache_read, u.cache_write_5m, u.cache_write_1h, u.updated_at
         FROM agent_usage u JOIN agent_model_access m ON m.agent_id = u.agent_id
         WHERE u.lease IS NOT NULL
           AND NOT EXISTS (
               SELECT 1 FROM agent_usage other
               WHERE other.agent_id = u.agent_id AND other.session = u.session
                 AND (other.partial OR NOT other.total_known OR other.model = 'unknown')
           )
           AND (u.reported_at IS NULL OR u.reported_at < u.updated_at)
         ORDER BY u.agent_id, u.session, u.lease, u.model",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            (
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ),
            ModelTokens {
                model: r.get(4)?,
                input: counted(r.get(5)?),
                output: counted(r.get(6)?),
                cache_read: counted(r.get(7)?),
                cache_write_5m: counted(r.get(8)?),
                cache_write_1h: counted(r.get(9)?),
            },
            r.get::<_, i64>(10)?,
        ))
    })?;
    let mut out: Vec<Pending> = Vec::new();
    for row in rows {
        let ((hub_key, agent, session, lease), tokens, updated_at) = row?;
        match out.last_mut() {
            Some(last) if last.agent == agent && last.session == session && last.lease == lease => {
                last.by_model.push(tokens);
                last.updated_at = last.updated_at.max(updated_at);
            }
            _ => out.push(Pending {
                hub_key,
                agent,
                session,
                lease,
                by_model: vec![tokens],
                updated_at,
            }),
        }
    }
    Ok(out)
}

fn mark(store: &Store, sent: &Pending) -> Result<()> {
    store.conn().execute(
        "UPDATE agent_usage SET reported_at = updated_at
         WHERE agent_id = ?1 AND session = ?2 AND lease = ?3 AND updated_at <= ?4",
        params![sent.agent, sent.session, sent.lease, sent.updated_at],
    )?;
    Ok(())
}

async fn report_once(store: &Store, hubs: &RuleHubs) -> Result<usize> {
    let mut sent = 0;
    for batch in pending(store)? {
        let Some(client) = client_of(hubs, &batch.hub_key) else {
            continue;
        };
        let session = usage_session(&batch.session);
        let mut taken = true;
        for chunk in batch.by_model.chunks(USAGE_MODELS_MAX) {
            let report = UsageReport {
                lease: batch.lease.clone(),
                session: session.clone(),
                by_model: chunk.to_vec(),
            };
            if let Err(e) = client.models_usage_report(&report).await {
                tracing::debug!(hub = %batch.hub_key, error = %format!("{e:#}"), "the hub did not take a usage report: trying again later");
                taken = false;
                break;
            }
        }
        if taken {
            mark(store, &batch)?;
            sent += 1;
        }
    }
    Ok(sent)
}

impl Daemon {
    pub(crate) async fn run_usage_reports(self: Arc<Self>) {
        let mut interval = tokio::time::interval(EVERY);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = self.shutdown.cancelled() => break,
                _ = interval.tick() => {}
            }
            let destinations = hubs();
            let (legacy, events) = tokio::join!(
                tokio::time::timeout(EVERY, report_once(&self.store, &destinations)),
                tokio::time::timeout(
                    EVERY,
                    delivery::deliver(&self.store, &destinations, epoch_ms())
                ),
            );
            if !matches!(legacy, Ok(Ok(_))) {
                tracing::debug!("reporting team usage failed or timed out");
            }
            if !matches!(events, Ok(Ok(()))) {
                tracing::warn!("usage event delivery deferred");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::tests::{seed_agent, seed_projects, seed_worktree, test_daemon};

    fn usage(store: &Store, agent: &str, lease: Option<&str>) {
        store
            .conn()
            .execute(
                "INSERT INTO agent_usage
                 (agent_id, session, model, input, output, lease, updated_at)
                 VALUES (?1, 's1', 'claude-sonnet-5', 10, 20, ?2, 5)",
                params![agent, lease],
            )
            .unwrap();
    }

    #[test]
    fn of_a_personal_and_a_leased_agent_only_the_leased_one_is_reported_and_only_once() {
        let daemon = test_daemon();
        seed_projects(&daemon, &["p"]);
        seed_worktree(&daemon, "p", "w", "/tmp/p", true);
        seed_agent(&daemon, "mine", "w", Some("s1"));
        seed_agent(&daemon, "team", "w", Some("s1"));
        daemon
            .store
            .conn()
            .execute(
                "INSERT INTO agent_model_access (agent_id, hub_key, account) VALUES ('team', 'hub-team', 'gw')",
                [],
            )
            .unwrap();
        usage(&daemon.store, "mine", None);
        usage(&daemon.store, "team", Some("lease-1"));

        let found = pending(&daemon.store).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].agent, "team");
        assert_eq!(found[0].hub_key, "hub-team");
        assert_eq!(found[0].lease, "lease-1");
        assert_eq!(found[0].by_model[0].output, 20);

        mark(&daemon.store, &found[0]).unwrap();
        assert!(pending(&daemon.store).unwrap().is_empty());
    }

    #[test]
    fn usage_batches_exclude_partial_sessions_until_a_complete_measurement() {
        use crate::usage::Sweep;
        use berth_core::{AgentId, TokenUsage};

        let daemon = test_daemon();
        seed_projects(&daemon, &["p"]);
        seed_worktree(&daemon, "p", "w", "/tmp/p", true);
        seed_agent(&daemon, "team", "w", Some("s1"));
        daemon.store.conn().execute(
            "INSERT INTO agent_model_access (agent_id, hub_key, account) VALUES ('team', 'hub-team', 'gw')", []
        ).unwrap();
        usage(&daemon.store, "team", Some("lease-1"));
        let agent = AgentId("team".into());
        let mut sweep = Sweep::default();
        sweep.sessions.insert(agent.clone(), "s1".into());
        sweep.tokens.insert(
            agent.clone(),
            TokenUsage {
                by_model: pending(&daemon.store).unwrap().remove(0).by_model,
            },
        );
        sweep.partial.insert(agent);
        crate::usage_store::record(&daemon.store, &sweep).unwrap();
        assert!(pending(&daemon.store).unwrap().is_empty());
        sweep.partial.clear();
        crate::usage_store::record(&daemon.store, &sweep).unwrap();
        assert_eq!(pending(&daemon.store).unwrap().len(), 1);
    }
}
