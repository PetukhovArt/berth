use anyhow::Result;
use berth_core::{AgentId, AgentStatus, FeedbackKind, Origin};
use berth_hub::{
    ChannelMessage, Event, FactoryAction, FactoryActionKind, FactoryActor, FACTORY_ACTION_EVENT,
};
use rusqlite::{params, OptionalExtension};

use crate::registry::Daemon;
use crate::rule_stream::HubsOf;
use crate::store::Store;
use crate::triggers::now_ms;

const UNSENT_MAX: i64 = 100;
const ROUTES_MAX: usize = 32;

#[derive(Debug, PartialEq)]
struct Bound {
    holder: AgentId,
    hub_key: String,
    work: Option<String>,
    work_item: Option<String>,
    waits_for_report: Option<bool>,
}

fn bound_itself(store: &Store, agent: &AgentId) -> Result<Option<Bound>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT hub_key, work, work_item, waits FROM (
               SELECT 1 AS rank, hub_key, work, NULL AS work_item,
                      report IS NULL AND error IS NULL AS waits
               FROM agent_roles WHERE agent_id = ?1
                 AND work NOT LIKE 'retired/%' AND work NOT LIKE 'handoff/%'
               UNION ALL
               SELECT 2, hub_key, work, NULL, NULL FROM agent_placements p WHERE agent_id = ?1
                 AND NOT EXISTS (SELECT 1 FROM agent_roles r WHERE r.agent_id = p.agent_id)
               UNION ALL
               SELECT 3, hub_key, work, work_item, NULL FROM coordinators WHERE agent_id = ?1
             ) ORDER BY rank LIMIT 1",
            [agent.as_str()],
            |r| {
                Ok(Bound {
                    holder: agent.clone(),
                    hub_key: r.get(0)?,
                    work: r.get(1)?,
                    work_item: r.get(2)?,
                    waits_for_report: r.get(3)?,
                })
            },
        )
        .optional()?)
}

fn bound(store: &Store, agent: &AgentId) -> Result<Option<Bound>> {
    let mut at = agent.clone();
    for _ in 0..ROUTES_MAX {
        if let Some(found) = bound_itself(store, &at)? {
            return Ok(Some(found));
        }
        match store.routed_from(&at)? {
            Some(from) => at = from,
            None => return Ok(None),
        }
    }
    Ok(None)
}

pub(crate) fn prompts_observed(store: &Store, agent: &AgentId) -> Option<bool> {
    store
        .conn()
        .query_row(
            "SELECT prompts_observed FROM (
               SELECT 1 AS rank, prompts_observed FROM agent_roles WHERE agent_id = ?1
               UNION ALL
               SELECT 2, prompts_observed FROM agent_placements WHERE agent_id = ?1
             ) ORDER BY rank LIMIT 1",
            [agent.as_str()],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten()
}

fn lose_observation(store: &Store, agent: &AgentId) -> Result<bool> {
    let conn = store.conn();
    let mut changed = 0;
    for table in ["agent_roles", "agent_placements", "coordinators"] {
        changed += conn.execute(
            &format!(
                "UPDATE {table} SET prompts_observed = 0
                 WHERE agent_id = ?1 AND prompts_observed IS NOT 0"
            ),
            [agent.as_str()],
        )?;
    }
    Ok(changed > 0)
}

struct Noted {
    kind: FactoryActionKind,
    actor: FactoryActor,
    message: Option<ChannelMessage>,
}

fn queue(store: &Store, agent: &AgentId, to: &Bound, noted: Noted) -> Result<String> {
    let action = FactoryAction {
        kind: noted.kind,
        actor: noted.actor,
        session: Some(agent.0.clone()),
        work: to.work.clone(),
        work_item: to.work_item.clone(),
        message: noted.message,
    };
    let id = format!("factory.action:{}", ulid::Ulid::generate());
    let event = action.into_event(id.clone(), now_ms());
    crate::rule_outbox::queue_on(store, &to.hub_key, &event, None)?;
    Ok(id)
}

const UNSENT_OF_SESSION: &str = "hub_key = ?1 AND json_extract(event, '$.kind') = ?2
     AND json_extract(event, '$.payload.session') = ?3
     AND json_extract(event, '$.payload.work') IS ?4";

fn replace_unsent_by_a_gap(store: &Store, agent: &AgentId, to: &Bound) -> Result<()> {
    let unsent: i64 = store.conn().query_row(
        &format!("SELECT COUNT(*) FROM rule_outbox WHERE {UNSENT_OF_SESSION}"),
        params![to.hub_key, FACTORY_ACTION_EVENT, agent.as_str(), to.work],
        |r| r.get(0),
    )?;
    if unsent <= UNSENT_MAX {
        return Ok(());
    }
    lose_observation(store, &to.holder)?;
    let gap = queue(store, agent, to, UNOBSERVED)?;
    store.conn().execute(
        &format!("DELETE FROM rule_outbox WHERE {UNSENT_OF_SESSION} AND id <> ?5"),
        params![
            to.hub_key,
            FACTORY_ACTION_EVENT,
            agent.as_str(),
            to.work,
            gap
        ],
    )?;
    tracing::warn!(agent = %agent, "too many actions on a ticket wait for the hub: they became unknown");
    Ok(())
}

const UNOBSERVED: Noted = Noted {
    kind: FactoryActionKind::Unobserved,
    actor: FactoryActor::Unknown,
    message: None,
};

fn sent_by_a_program(actor: FactoryActor) -> bool {
    matches!(actor, FactoryActor::Agent | FactoryActor::Automatic)
}

fn csi_end(bytes: &[u8]) -> Option<usize> {
    bytes.iter().position(|b| (0x40..=0x7e).contains(b))
}

fn only_terminal_reports(mut keys: &[u8]) -> bool {
    while !keys.is_empty() {
        let length = match keys {
            [0x1b, b'[', b'I' | b'O', ..] => 3,
            [0x1b, b'[', b'M', _, _, _, ..] => 6,
            [0x1b, b'[', b'<' | b'?' | b'0'..=b'9', ..] => match csi_end(&keys[2..]) {
                Some(at) if matches!(keys[2 + at], b'M' | b'm' | b'R' | b'c' | b'n' | b'y') => {
                    at + 3
                }
                _ => return false,
            },
            [0x1b, b']' | b'P', rest @ ..] => {
                let bell = rest.iter().position(|b| *b == 0x07).map(|at| at + 3);
                let string = rest
                    .windows(2)
                    .position(|w| w == b"\x1b\\")
                    .map(|at| at + 4);
                match (bell, string) {
                    (Some(a), Some(b)) => a.min(b),
                    (Some(a), None) | (None, Some(a)) => a,
                    (None, None) => return false,
                }
            }
            _ => return false,
        };
        keys = &keys[length..];
    }
    true
}

impl Daemon {
    pub(crate) fn actor_of(&self, origin: Option<&Origin>) -> FactoryActor {
        match origin {
            Some(Origin::Owner) => FactoryActor::Owner,
            Some(Origin::Automatic) => FactoryActor::Automatic,
            Some(Origin::Agent(id)) if matches!(self.store.get_agent(id), Ok(Some(_))) => {
                FactoryActor::Agent
            }
            Some(Origin::Agent(_)) | None => FactoryActor::Unknown,
        }
    }

    fn note_factory(&self, agent: &AgentId, noted: Noted) {
        let by_a_program = sent_by_a_program(noted.actor);
        let queued = match bound(&self.store, agent) {
            Ok(None) if by_a_program => return,
            Ok(None) => lose_observation(&self.store, agent).map(|_| ()),
            Ok(Some(to)) => queue(&self.store, agent, &to, noted)
                .and_then(|_| replace_unsent_by_a_gap(&self.store, agent, &to))
                .inspect_err(|_| {
                    let _ = lose_observation(&self.store, &to.holder);
                }),
            Err(e) => Err(e),
        };
        if let Err(e) = queued {
            tracing::warn!(agent = %agent, error = %e, "recording an action on a ticket failed");
        }
        self.factory_action_queued.notify_one();
    }

    pub(crate) async fn send_factory_actions(self: std::sync::Arc<Self>, hubs_of: HubsOf) {
        loop {
            tokio::select! {
                _ = self.shutdown.cancelled() => return,
                _ = self.factory_action_queued.notified() => {}
            }
            for (key, hub) in hubs_of().reachable() {
                if !crate::rule_outbox::is_empty(&self.store, key) {
                    let (store, key, hub) = (self.store.clone(), key.to_owned(), hub.clone());
                    crate::rule_outbox::send_soon(store, key, Ok(hub));
                }
            }
        }
    }

    pub(crate) fn asks_a_question(&self, agent: &AgentId) -> bool {
        self.feedback
            .all()
            .iter()
            .any(|(id, asked)| id == agent && asked.kind == FeedbackKind::Question)
    }

    pub(crate) fn prompt_kind(&self, agent: &AgentId) -> FactoryActionKind {
        if self.asks_a_question(agent) || !self.open_questions(agent).is_empty() {
            FactoryActionKind::Answer
        } else {
            FactoryActionKind::Message
        }
    }

    pub(crate) fn note_prompt(&self, agent: &AgentId, kind: FactoryActionKind, by: FactoryActor) {
        self.note_factory(
            agent,
            Noted {
                kind,
                actor: by,
                message: None,
            },
        );
    }

    pub(crate) fn note_answer(&self, agent: &AgentId, by: FactoryActor) {
        self.note_prompt(agent, FactoryActionKind::Answer, by);
    }

    pub(crate) fn note_channel_prompt(
        &self,
        agent: &AgentId,
        kind: FactoryActionKind,
        by: FactoryActor,
        hub_key: &str,
        event: &Event,
    ) {
        let same_hub = bound(&self.store, agent)
            .ok()
            .flatten()
            .is_some_and(|to| to.hub_key == hub_key);
        let message = same_hub.then(|| ChannelMessage {
            channel: event.channel.clone(),
            seq: event.seq,
        });
        self.note_factory(
            agent,
            Noted {
                kind,
                actor: by,
                message,
            },
        );
    }

    pub(crate) fn note_unwatched_coordinators(&self, hub_key: &str) {
        let unwatched = || -> Result<Vec<AgentId>> {
            let conn = self.store.conn();
            let mut st = conn.prepare(
                "SELECT agent_id FROM coordinators WHERE hub_key = ?1 AND prompts_observed IS NULL",
            )?;
            let rows = st.query_map([hub_key], |r| r.get(0).map(AgentId))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        match unwatched() {
            Ok(agents) => {
                for agent in agents {
                    self.lose_sight_of(&agent);
                }
            }
            Err(e) => tracing::warn!(error = %e, "reading the coordinators failed"),
        }
    }

    fn lose_sight_of(&self, agent: &AgentId) {
        let to = match bound(&self.store, agent) {
            Ok(Some(to)) => to,
            Ok(None) => {
                let _ = lose_observation(&self.store, agent);
                return;
            }
            Err(e) => {
                tracing::warn!(agent = %agent, error = %e, "reading the ticket of a session failed");
                return;
            }
        };
        match lose_observation(&self.store, &to.holder) {
            Ok(true) => self.note_factory(agent, UNOBSERVED),
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(agent = %agent, error = %e, "marking an unobserved session failed")
            }
        }
    }

    pub(crate) fn note_stop(&self, agent: &AgentId, by: FactoryActor) {
        let Some(to) = bound(&self.store, agent).ok().flatten() else {
            return;
        };
        let in_a_turn = || {
            let agent = self.store.get_agent(agent).ok().flatten();
            agent.is_some_and(|a| {
                matches!(a.status, AgentStatus::Running | AgentStatus::NeedsFeedback)
            })
        };
        if to.waits_for_report.unwrap_or_else(in_a_turn) {
            self.note_prompt(agent, FactoryActionKind::Stop, by);
        }
    }

    pub(crate) fn note_raw_keys(&self, agent: &AgentId, keys: &[u8], by: FactoryActor) {
        if !sent_by_a_program(by) && !only_terminal_reports(keys) {
            self.lose_sight_of(agent);
        }
    }

    pub(crate) async fn deliver_owner_prompt(
        self: &std::sync::Arc<Self>,
        agent: &AgentId,
        text: &str,
    ) -> Result<()> {
        let kind = self.prompt_kind(agent);
        self.deliver_prompt(agent, text).await?;
        self.note_prompt(agent, kind, FactoryActor::Owner);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use berth_core::rules::filter::RuleEvent;
    use berth_core::FeedbackRequest;
    use serde_json::json;

    use super::*;
    use crate::registry::tests::{seed_agent, seed_projects, seed_worktree, test_daemon};
    use crate::role_run::{remember, RoleLaunch};

    fn stage(daemon: &Arc<Daemon>, name: &str, work: &str) -> AgentId {
        seed_agent(daemon, name, "root", None);
        let id = AgentId(name.into());
        let run = serde_json::from_value(json!({"role":"planner","stage":"plan","task":"T-1"}));
        let launch = RoleLaunch {
            hub_key: "team".into(),
            work: work.into(),
            run: run.unwrap(),
            brief: None,
        };
        remember(&daemon.store, &id, &launch).unwrap();
        id
    }

    fn stand() -> (Arc<Daemon>, AgentId) {
        let daemon = test_daemon();
        seed_projects(&daemon, &["p"]);
        seed_worktree(&daemon, "p", "root", "/berth-test/p", true);
        let id = stage(&daemon, "a1", "mw-1");
        (daemon, id)
    }

    fn queued(daemon: &Daemon) -> Vec<(String, RuleEvent)> {
        let conn = daemon.store.conn();
        let mut st = conn
            .prepare("SELECT hub_key, event FROM rule_outbox ORDER BY rowid")
            .unwrap();
        let rows = st
            .query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))
            .unwrap();
        rows.map(|row| {
            let (hub, event) = row.unwrap();
            (hub, serde_json::from_str(&event).unwrap())
        })
        .collect()
    }

    fn payloads(daemon: &Daemon) -> Vec<serde_json::Value> {
        queued(daemon).into_iter().map(|(_, e)| e.payload).collect()
    }

    #[tokio::test]
    async fn a_prompt_to_a_ticket_session_is_queued_for_its_hub() {
        let (daemon, id) = stand();
        let kind = daemon.prompt_kind(&id);
        daemon.note_prompt(&id, kind, FactoryActor::Owner);
        let (hub, event) = queued(&daemon).remove(0);
        assert_eq!(hub, "team");
        assert_eq!(event.kind, berth_hub::FACTORY_ACTION_EVENT);
        assert_eq!(
            event.payload,
            json!({"kind":"message","actor":"owner","session":"a1","work":"mw-1"})
        );

        seed_agent(&daemon, "plain", "root", None);
        daemon.note_prompt(&AgentId("plain".into()), kind, FactoryActor::Owner);
        assert_eq!(queued(&daemon).len(), 1);
    }

    #[tokio::test]
    async fn a_prompt_while_the_agent_asks_is_an_answer() {
        let (daemon, id) = stand();
        let question = FeedbackRequest {
            kind: FeedbackKind::Question,
            title: "Which colour?".into(),
            detail: None,
            options: Vec::new(),
            always_allow: false,
            form: None,
            request_id: String::new(),
            pending_count: 0,
        };
        daemon.set_feedback_request(&id, question);
        assert_eq!(daemon.prompt_kind(&id), FactoryActionKind::Answer);
    }

    #[tokio::test]
    async fn typed_keys_make_the_session_unobservable_once_but_viewing_it_does_not() {
        let (daemon, id) = stand();
        for report in [
            &b"\x1b[I"[..],
            b"\x1b[O",
            b"\x1b[<65;10;20M",
            b"\x1b[24;80R",
            b"\x1b[?1;2c",
            b"\x1b]11;rgb:0000/0000/0000\x07",
            b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\\x1b[I",
        ] {
            daemon.note_raw_keys(&id, report, FactoryActor::Owner);
        }
        assert_eq!(prompts_observed(&daemon.store, &id), Some(true));
        assert!(queued(&daemon).is_empty());
        for program in [FactoryActor::Agent, FactoryActor::Automatic] {
            daemon.note_raw_keys(&id, b"go on\r", program);
        }
        assert_eq!(prompts_observed(&daemon.store, &id), Some(true));
        for keys in [&b"h"[..], b"\x1b", b"\x1b[200~hi\x1b[201~", b"\r"] {
            daemon.note_raw_keys(&id, keys, FactoryActor::Owner);
        }
        assert_eq!(prompts_observed(&daemon.store, &id), Some(false));
        assert_eq!(
            payloads(&daemon),
            [json!({"kind":"unobserved","actor":"unknown","session":"a1","work":"mw-1"})]
        );
        assert!(!only_terminal_reports(b"\x1b[A"));
    }

    #[tokio::test]
    async fn a_session_started_before_the_recording_stays_unknown() {
        let (daemon, id) = stand();
        daemon
            .store
            .conn()
            .execute("UPDATE agent_roles SET prompts_observed = NULL", [])
            .unwrap();
        assert_eq!(prompts_observed(&daemon.store, &id), None);
    }

    #[tokio::test]
    async fn a_stop_counts_only_while_the_stage_works() {
        let (daemon, id) = stand();
        daemon.note_stop(&id, FactoryActor::Unknown);
        daemon
            .store
            .conn()
            .execute("UPDATE agent_roles SET report = '{}'", [])
            .unwrap();
        daemon.note_stop(&id, FactoryActor::Unknown);
        assert_eq!(
            payloads(&daemon),
            [json!({"kind":"stop","actor":"unknown","session":"a1","work":"mw-1"})]
        );
    }

    #[tokio::test]
    async fn a_handoff_keeps_what_the_previous_agent_missed() {
        for (before, after) in [(Some(1), Some(true)), (Some(0), Some(false)), (None, None)] {
            let (daemon, old) = stand();
            daemon
                .store
                .conn()
                .execute("UPDATE agent_roles SET prompts_observed = ?1", [before])
                .unwrap();
            let launch = crate::role_run::pending_launch(&daemon.store, &old)
                .unwrap()
                .unwrap();
            let new = stage(&daemon, "a2", "handoff/x");
            assert!(crate::role_run::finish_handoff(
                &daemon.store,
                &old,
                &new,
                &launch,
                "handoff/x",
                "go on"
            )
            .unwrap());
            assert_eq!(prompts_observed(&daemon.store, &new), after);
        }
    }

    #[tokio::test]
    async fn a_prompt_during_a_handoff_makes_the_new_session_unobservable() {
        let (daemon, _) = stand();
        let new = stage(&daemon, "a2", "handoff/x");
        daemon.note_prompt(&new, FactoryActionKind::Message, FactoryActor::Automatic);
        assert_eq!(prompts_observed(&daemon.store, &new), Some(true));
        daemon.note_prompt(&new, FactoryActionKind::Message, FactoryActor::Owner);
        assert_eq!(prompts_observed(&daemon.store, &new), Some(false));
        assert!(queued(&daemon).is_empty());
    }

    #[tokio::test]
    async fn a_coordinator_older_than_the_recording_is_reported_once() {
        let (daemon, _) = stand();
        seed_agent(&daemon, "lead", "root", None);
        daemon
            .store
            .conn()
            .execute(
                "INSERT INTO coordinators (agent_id, hub_key, work_item, prompt, updated_at)
                 VALUES ('lead', 'embedded', 'org/app#1', '', 0)",
                [],
            )
            .unwrap();
        for _ in 0..2 {
            daemon.note_unwatched_coordinators("embedded");
        }
        assert_eq!(
            payloads(&daemon),
            [
                json!({"kind":"unobserved","actor":"unknown","session":"lead","work_item":"org/app#1"})
            ]
        );
    }

    #[tokio::test]
    async fn a_failed_recording_makes_the_session_unobservable() {
        let (daemon, id) = stand();
        daemon
            .store
            .conn()
            .execute_batch("DROP TABLE rule_outbox")
            .unwrap();
        daemon.note_prompt(&id, FactoryActionKind::Message, FactoryActor::Owner);
        assert_eq!(prompts_observed(&daemon.store, &id), Some(false));
    }

    #[tokio::test]
    async fn an_action_waits_for_an_offline_hub_longer_than_other_events() {
        let (daemon, id) = stand();
        daemon.note_prompt(&id, FactoryActionKind::Message, FactoryActor::Owner);
        daemon
            .store
            .conn()
            .execute("UPDATE rule_outbox SET queued_at = 1", [])
            .unwrap();
        let down = berth_hub::client::HubClient::new("http://127.0.0.1:1", "x").unwrap();
        crate::rule_outbox::flush(&daemon.store, "team", &down).await;
        assert_eq!(queued(&daemon).len(), 1);
    }

    #[tokio::test]
    async fn a_coordinator_is_bound_to_the_placement_that_started_it() {
        let (daemon, _) = stand();
        seed_agent(&daemon, "lead", "root", None);
        let lead = AgentId("lead".into());
        daemon
            .store
            .conn()
            .execute(
                "INSERT INTO coordinators (agent_id, hub_key, work_item, prompt, updated_at, work,
                   prompts_observed)
                 VALUES ('lead', 'embedded', 'org/app#1', '', 0, 'mw-1', 1)",
                [],
            )
            .unwrap();
        daemon.note_prompt(&lead, FactoryActionKind::Message, FactoryActor::Agent);
        daemon.note_raw_keys(&lead, b"x", FactoryActor::Unknown);
        daemon.note_raw_keys(&lead, b"y", FactoryActor::Unknown);
        assert_eq!(
            payloads(&daemon),
            [
                json!({"kind":"message","actor":"agent","session":"lead","work":"mw-1","work_item":"org/app#1"}),
                json!({"kind":"unobserved","actor":"unknown","session":"lead","work":"mw-1","work_item":"org/app#1"}),
            ]
        );
    }
}
