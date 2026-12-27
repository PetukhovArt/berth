use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use berth_core::rules::filter::RuleEvent;
use berth_core::watcher::{Event, EventKind, TrackerChange};
use berth_hub::client::HubClient;
use rusqlite::{params, OptionalExtension};

use crate::embedded_hub;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;
use crate::triggers::now_ms;

const PAGE: i64 = 200;
const KEPT_FOR_MS: i64 = 24 * 60 * 60 * 1000;

type Turn = Arc<tokio::sync::Mutex<()>>;

static FLUSHING: Mutex<Option<HashMap<String, Turn>>> = Mutex::new(None);

fn turn_of(hub_key: &str) -> Turn {
    FLUSHING
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .entry(hub_key.to_owned())
        .or_default()
        .clone()
}

pub(crate) fn queue_on(
    store: &Store,
    hub_key: &str,
    event: &RuleEvent,
    project: Option<&str>,
) -> Result<()> {
    store.conn().execute(
        "INSERT OR IGNORE INTO rule_outbox (hub_key, id, event, project, queued_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            hub_key,
            event.id,
            serde_json::to_string(event)?,
            project,
            now_ms()
        ],
    )?;
    Ok(())
}

pub(crate) fn queue(store: &Store, event: &RuleEvent) -> Result<()> {
    queue_on(store, embedded_hub::KEY, event, None)
}

fn tracker_change(kind: &EventKind) -> Option<&TrackerChange> {
    match kind {
        EventKind::TrackerIssueTaken(change)
        | EventKind::TrackerIssueOffered(change)
        | EventKind::TrackerIssueClosed(change)
        | EventKind::TrackerIssueReleased(change)
        | EventKind::TrackerIssueEdited(change)
        | EventKind::TrackerIssueCommented(change) => Some(change),
        _ => None,
    }
}

fn forge_project(kind: &EventKind) -> Option<&str> {
    let target = match kind {
        EventKind::ForgePipelineFailed(e) => &e.merge_request,
        EventKind::ForgeThreadOpened(e) => &e.merge_request,
        EventKind::ForgeConflicts(e) => &e.merge_request,
        EventKind::ForgeReturned(e) => &e.merge_request,
        EventKind::ForgeReviewRequested(e) => &e.merge_request,
        EventKind::ForgeMergeRequestMerged(e) => &e.merge_request,
        _ => return None,
    };
    Some(&target.project)
}

fn workspace_of_forge(store: &Store, project: &str) -> Result<Option<String>> {
    Ok(crate::tracker::watcher::bindings(store)?
        .into_iter()
        .find(|(_, b)| {
            std::iter::once(&b.tracker)
                .chain(&b.forges)
                .any(|p| p.project == project)
        })
        .map(|(workspace, _)| workspace))
}

fn hub_project_of(store: &Store, hub_key: &str, event: &Event) -> Result<Option<String>> {
    let workspace = match tracker_change(&event.kind) {
        Some(change) => Some(change.workspace.clone()),
        None => match forge_project(&event.kind) {
            Some(project) => workspace_of_forge(store, project)?,
            None => None,
        },
    };
    if let Some(workspace) = workspace {
        return Ok(store
            .conn()
            .query_row(
                "SELECT h.hub_project FROM projects p
                 JOIN hub_projects h ON h.project_id = p.id AND h.hub_key = ?2
                 WHERE COALESCE(p.workspace_id, 'default') = ?1 ORDER BY p.sort_order LIMIT 1",
                params![workspace, hub_key],
                |r| r.get(0),
            )
            .optional()?);
    }
    let EventKind::HubMention(mention) = &event.kind else {
        return Ok(None);
    };
    Ok(store
        .conn()
        .query_row(
            "SELECT h.hub_project FROM agents a
             JOIN worktrees w ON w.id = a.worktree_id
             JOIN hub_projects h ON h.project_id = w.project_id AND h.hub_key = ?2
             WHERE a.id = ?1",
            params![mention.mention.agent_name, hub_key],
            |r| r.get(0),
        )
        .optional()?)
}

pub(crate) fn queue_for_hubs(store: &Store, team_key: Option<&str>, event: &Event) -> Result<()> {
    let rule_event = RuleEvent::from_event(event);
    queue(store, &rule_event)?;
    let Some(team_key) = team_key else {
        return Ok(());
    };
    if let Some(project) = hub_project_of(store, team_key, event)? {
        queue_on(store, team_key, &rule_event, Some(&project))?;
    }
    Ok(())
}

pub(crate) fn is_empty(store: &Store, hub_key: &str) -> bool {
    store
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM rule_outbox WHERE hub_key = ?1",
            [hub_key],
            |r| r.get::<_, i64>(0),
        )
        .is_ok_and(|queued| queued == 0)
}

pub(crate) fn send_soon(store: Arc<Store>, hub_key: String, hub: Result<HubClient>) {
    if let Ok(hub) = hub {
        tokio::spawn(async move { flush(&store, &hub_key, &hub).await });
    }
}

pub(crate) fn forward(store: &Arc<Store>, event: &Event) {
    let for_rules = matches!(
        event.kind,
        EventKind::HubMention(_) | EventKind::MessengerMessage(_)
    ) || tracker_change(&event.kind).is_some()
        || forge_project(&event.kind).is_some();
    if !for_rules {
        return;
    }
    let hubs = RuleHubs::now();
    match queue_for_hubs(store, hubs.team_key(), event) {
        Ok(()) => {
            for (key, hub) in hubs.reachable() {
                send_soon(store.clone(), key.to_owned(), Ok(hub.clone()));
            }
        }
        Err(e) => tracing::warn!(id = %event.id, error = %e, "queueing an Event for rules failed"),
    }
}

struct Queued {
    id: String,
    queued_at: i64,
    event: RuleEvent,
    project: Option<String>,
}

fn drop_expired(store: &Store) -> Result<()> {
    let expired = store.conn().execute(
        "DELETE FROM rule_outbox WHERE queued_at < ?1 AND json_extract(event, '$.kind') <> ?2",
        params![now_ms() - KEPT_FOR_MS, berth_hub::FACTORY_ACTION_EVENT],
    )?;
    if expired > 0 {
        tracing::warn!(expired, "dropped Events the hub did not take for a day");
    }
    Ok(())
}

fn next_page(
    store: &Store,
    hub_key: &str,
    actions: bool,
    after: &(i64, String),
) -> Result<Vec<Queued>> {
    let conn = store.conn();
    let mut st = conn.prepare(
        "SELECT id, event, project, queued_at FROM rule_outbox
         WHERE hub_key = ?1 AND (json_extract(event, '$.kind') = ?2) = ?3
           AND (queued_at, id) > (?4, ?5)
         ORDER BY queued_at, id LIMIT ?6",
    )?;
    let from = params![
        hub_key,
        berth_hub::FACTORY_ACTION_EVENT,
        actions,
        after.0,
        after.1,
        PAGE
    ];
    let rows = st.query_map(from, |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;
    let mut events = Vec::new();
    for row in rows {
        let (id, event, project, queued_at) = row?;
        events.push(Queued {
            id,
            queued_at,
            event: serde_json::from_str(&event)?,
            project,
        });
    }
    Ok(events)
}

async fn send(store: &Store, hub_key: &str, hub: &HubClient, actions: bool) -> Result<()> {
    let mut after = (i64::MIN, String::new());
    loop {
        let events = next_page(store, hub_key, actions, &after)?;
        let Some(last) = events.last() else {
            return Ok(());
        };
        after = (last.queued_at, last.id.clone());
        for Queued {
            id, event, project, ..
        } in events
        {
            hub.rule_inbound_of(&event, project.as_deref()).await?;
            store.conn().execute(
                "DELETE FROM rule_outbox WHERE hub_key = ?1 AND id = ?2",
                params![hub_key, id],
            )?;
        }
    }
}

fn has_actions(store: &Store, hub_key: &str) -> Result<bool> {
    Ok(store.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM rule_outbox
           WHERE hub_key = ?1 AND json_extract(event, '$.kind') = ?2)",
        params![hub_key, berth_hub::FACTORY_ACTION_EVENT],
        |r| r.get(0),
    )?)
}

async fn send_all(store: &Store, hub_key: &str, hub: &HubClient) -> Result<()> {
    drop_expired(store)?;
    send(store, hub_key, hub, false).await?;
    if has_actions(store, hub_key)? && hub.takes_factory_actions().await? {
        send(store, hub_key, hub, true).await?;
    }
    Ok(())
}

pub(crate) async fn flush(store: &Store, hub_key: &str, hub: &HubClient) {
    let turn = turn_of(hub_key);
    let _one = turn.lock().await;
    if let Err(e) = send_all(store, hub_key, hub).await {
        tracing::debug!(hub = hub_key, error = %e, "the hub did not take the queued Events yet");
    }
}

#[cfg(test)]
mod tests {
    use berth_core::rules::parse_rule;
    use berth_core::watcher::{HubMention, HubMessage, MentionFacts, Source, EVENT_VERSION};
    use berth_hub::OrgChange;

    use super::*;
    use crate::hub_rules::tests::{mention_rule, test_hub, workspace, TEAM};

    const RULE: &str = "v: 1
name: on mention
trigger: { on: hub.mention }
reaction:
  steps:
    - send_prompt: { to: { agent: a }, text: go }
";

    fn count(store: &Store, hub_key: &str) -> i64 {
        store
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM rule_outbox WHERE hub_key = ?1",
                [hub_key],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[tokio::test]
    async fn the_same_event_delivered_twice_starts_one_run() {
        let dir = tempfile::tempdir().unwrap();
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let served = berth_hub::serve(&dir.path().join("hub.db"), addr, None, None)
            .await
            .unwrap();
        let store = Store::open_in_memory().unwrap();
        let hub = crate::embedded_hub::owner(&store, &served).await.unwrap();
        let rule = serde_json::to_value(parse_rule(RULE).unwrap()).unwrap();
        hub.publish_rule(&rule).await.unwrap();
        let refused = HubClient::new(&format!("http://{}", served.addr), "not-a-token").unwrap();
        let down = HubClient::new("http://127.0.0.1:1", "x").unwrap();
        let event = RuleEvent {
            id: "hub:embedded:7:a".into(),
            source: Source::new("hub", ""),
            at_ms: 1,
            kind: "hub.mention".into(),
            payload: serde_json::json!({}),
        };
        let key = embedded_hub::KEY;

        queue(&store, &event).unwrap();
        flush(&store, key, &down).await;
        flush(&store, key, &refused).await;
        assert_eq!(
            count(&store, key),
            1,
            "an Event the hub did not take was dropped"
        );
        assert!(hub.rule_dispatch().await.unwrap().is_empty());

        flush(&store, key, &hub).await;
        assert_eq!(count(&store, key), 0, "an Event the hub took stays queued");
        queue(&store, &event).unwrap();
        flush(&store, key, &hub).await;

        assert_eq!(count(&store, key), 0);
        assert_eq!(hub.rule_dispatch().await.unwrap().len(), 1);
    }

    fn mention_of(agent: &str) -> Event {
        let message = HubMessage {
            seq: 7,
            kind: 1,
            author: "m-bob".into(),
            author_name: "bob".into(),
            author_kind: "person".into(),
            channel: "general".into(),
            tags: vec![],
            content: format!("@{agent} look"),
            created_at: 1,
        };
        Event {
            v: EVENT_VERSION,
            id: format!("hub:{TEAM}:7:{agent}"),
            source: Source::new("hub", ""),
            at_ms: 1,
            kind: EventKind::HubMention(HubMention {
                hub: TEAM.into(),
                mention: MentionFacts {
                    event: message,
                    agent: format!("m-{agent}"),
                    agent_name: agent.into(),
                    from_owner: false,
                    chain: 0,
                },
            }),
        }
    }

    #[tokio::test]
    async fn an_event_of_a_project_reaches_the_team_hub_with_its_project() {
        let dir = tempfile::tempdir().unwrap();
        let (_embedded_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let (_team_hub, team) = test_hub(dir.path(), "team").await;
        let shop = workspace(&team, "shop").await;
        let project = team
            .resolve_projects(&["git@example.com:org/app.git".into()])
            .await
            .unwrap()[0]
            .project
            .clone()
            .unwrap();
        team.org_change(&OrgChange::AssignProject {
            project: project.clone(),
            workspace: Some(shop.clone()),
        })
        .await
        .unwrap();
        let rule = mention_rule("team", &format!("workspace:{shop}"));
        team.publish_rule(&serde_json::from_str(&rule).unwrap())
            .await
            .unwrap();

        let store = Store::open_in_memory().unwrap();
        store
            .conn()
            .execute_batch(&format!(
                "INSERT INTO projects (id, name, repo_path, created_at) VALUES ('p', 'p', '/p', 0);
                 INSERT INTO worktrees (id, project_id, path, branch, created_at)
                   VALUES ('w', 'p', '/p', 'main', 0);
                 INSERT INTO agents (id, worktree_id, name, created_at) VALUES ('a-1', 'w', 'a-1', 0);
                 INSERT INTO hub_projects (project_id, hub_key, hub_project)
                   VALUES ('p', '{TEAM}', '{project}');"
            ))
            .unwrap();

        queue_for_hubs(&store, Some(TEAM), &mention_of("a-1")).unwrap();
        queue_for_hubs(&store, Some(TEAM), &mention_of("elsewhere")).unwrap();
        assert_eq!(count(&store, embedded_hub::KEY), 2);
        assert_eq!(
            count(&store, TEAM),
            1,
            "only the Event of a Project goes to the team"
        );

        flush(&store, TEAM, &team).await;
        assert_eq!(count(&store, TEAM), 0);
        assert_eq!(
            count(&store, embedded_hub::KEY),
            2,
            "the team flush left the embedded rows"
        );
        assert_eq!(team.rule_dispatch().await.unwrap().len(), 1);

        queue_for_hubs(&store, Some(TEAM), &mention_of("a-1")).unwrap();
        flush(&store, TEAM, &team).await;
        assert_eq!(
            team.rule_dispatch().await.unwrap().len(),
            1,
            "one run per Event"
        );

        flush(&store, embedded_hub::KEY, &embedded).await;
        assert_eq!(count(&store, embedded_hub::KEY), 0);
    }
}
