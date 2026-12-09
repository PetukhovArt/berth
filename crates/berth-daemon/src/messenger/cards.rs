use std::sync::Arc;

use anyhow::{Context, Result};
use berth_core::tracker::TrackerBinding;
use berth_hub::WorkItemView;
use rusqlite::{params, OptionalExtension};
use serde_json::Value;

use super::route::telegram_id;
use super::telegram::Link;
use crate::config::Config;
use crate::registry::Daemon;
use crate::store::Store;

const TEXT_MAX_CHARS: usize = 3500;
const BUTTON_PREFIX: &str = "card";
const OPTIONS: [(&str, &str); 2] = [("Approve", "1"), ("Reject", "2")];

fn flagged_projects(store: &Store, workspace: &str, flagged: &[String]) -> Result<Vec<String>> {
    let conn = store.conn();
    let mut st = conn.prepare("SELECT name FROM projects WHERE workspace_id = ?1 ORDER BY name")?;
    let names = st
        .query_map([workspace], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(names
        .into_iter()
        .filter(|name| flagged.iter().any(|f| f == name))
        .collect())
}

pub(crate) fn project_of(key: &str, tracker: &str, projects: &[String]) -> Option<String> {
    let (project, _) = berth_core::tracker::split_issue_key(key)?;
    if project != tracker {
        return None;
    }
    let repo = project.rsplit('/').next().unwrap_or(project);
    projects
        .iter()
        .find(|p| p.as_str() == repo)
        .or_else(|| projects.first())
        .cloned()
}

fn cut(text: &str) -> String {
    if text.chars().count() <= TEXT_MAX_CHARS {
        return text.to_owned();
    }
    let kept: String = text.chars().take(TEXT_MAX_CHARS).collect();
    format!("{kept}\n…\nThe whole card is in berth.")
}

async fn topic(store: &Store, link: &Link, project: &str) -> Option<i64> {
    let known: Option<Option<i64>> = store
        .conn()
        .query_row(
            "SELECT thread FROM messenger_topics WHERE project = ?1",
            [project],
            |r| r.get(0),
        )
        .optional()
        .ok()?;
    if let Some(thread) = known {
        return thread;
    }
    let thread = match link.create_topic(project).await {
        Ok(thread) => Some(thread),
        Err(e) => {
            tracing::info!(project, error = %e, "the messenger chat has no topics; cards go to the chat itself");
            None
        }
    };
    let _ = store.conn().execute(
        "INSERT OR REPLACE INTO messenger_topics (project, thread) VALUES (?1, ?2)",
        params![project, thread],
    );
    thread
}

pub(crate) async fn notify(
    daemon: &Arc<Daemon>,
    workspace: &str,
    binding: &TrackerBinding,
) -> Result<()> {
    let config = Config::load();
    let Some(link) = Link::from_config(&config) else {
        return Ok(());
    };
    let projects = flagged_projects(&daemon.store, workspace, &config.messenger_projects)?;
    if projects.is_empty() {
        return Ok(());
    }
    let hubs = crate::rule_hubs::RuleHubs::now();
    for (_, hub) in hubs.reachable() {
        let Ok(items) = hub.work_items().await else {
            continue;
        };
        send_cards(
            &daemon.store,
            &link,
            &binding.tracker.project,
            &projects,
            &items,
        )
        .await?;
    }
    Ok(())
}

pub(crate) async fn send_cards(
    store: &Store,
    link: &Link,
    tracker: &str,
    projects: &[String],
    items: &[WorkItemView],
) -> Result<()> {
    for item in items {
        let Some(card) = &item.card else { continue };
        let Some(project) = project_of(&item.key, tracker, projects) else {
            continue;
        };
        let id = {
            let conn = store.conn();
            let inserted = conn.execute(
                "INSERT OR IGNORE INTO messenger_cards (channel, seq, project) VALUES (?1, ?2, ?3)",
                params![item.key, card.seq, project],
            )?;
            (inserted > 0).then(|| conn.last_insert_rowid())
        };
        let Some(id) = id else { continue };
        let thread = topic(store, link, &project).await;
        let buttons: Vec<(&str, String)> = OPTIONS
            .iter()
            .map(|(label, option)| (*label, format!("{BUTTON_PREFIX}:{id}:{option}")))
            .collect();
        let text = format!("{}\n\n{}", item.key, cut(&card.text));
        match link.send_buttons(&text, thread, &buttons).await {
            Ok(message) => {
                store.conn().execute(
                    "UPDATE messenger_cards SET message_id = ?2 WHERE id = ?1",
                    params![id, message],
                )?;
            }
            Err(e) => {
                store
                    .conn()
                    .execute("DELETE FROM messenger_cards WHERE id = ?1", [id])?;
                return Err(e).context("sending a card to Telegram");
            }
        }
    }
    Ok(())
}

pub(crate) fn button(data: &str) -> Option<(i64, &str)> {
    let mut parts = data.split(':');
    (parts.next()? == BUTTON_PREFIX).then_some(())?;
    let id = parts.next()?.parse().ok()?;
    let option = parts.next()?;
    OPTIONS
        .iter()
        .any(|(_, o)| *o == option)
        .then_some((id, option))
}

struct SentCard {
    channel: String,
    seq: i64,
    message_id: Option<i64>,
    answered: Option<String>,
}

fn sent_card(store: &Store, id: i64) -> Result<Option<SentCard>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT channel, seq, message_id, answered FROM messenger_cards WHERE id = ?1",
            [id],
            |r| {
                Ok(SentCard {
                    channel: r.get(0)?,
                    seq: r.get(1)?,
                    message_id: r.get(2)?,
                    answered: r.get(3)?,
                })
            },
        )
        .optional()?)
}

fn label(option: &str) -> &'static str {
    OPTIONS
        .iter()
        .find(|(_, o)| *o == option)
        .map_or("?", |(label, _)| label)
}

pub(crate) async fn take_button(
    daemon: &Arc<Daemon>,
    link: &Link,
    owner: &Value,
    callback: &Value,
) {
    let callback_id = callback["id"].as_str().unwrap_or_default();
    let from = callback["from"]["id"].as_i64();
    if from.is_none() || from != telegram_id(owner) {
        tracing::info!(
            ?from,
            "chat bridge ignored a button that is not the owner's"
        );
        let _ = link
            .answer_button(callback_id, "Only the owner answers here.")
            .await;
        return;
    }
    let Some((id, option)) = callback["data"].as_str().and_then(button) else {
        let _ = link
            .answer_button(callback_id, "This button is not berth's.")
            .await;
        return;
    };
    let card = match sent_card(&daemon.store, id) {
        Ok(Some(card)) => card,
        _ => {
            let _ = link
                .answer_button(callback_id, "berth no longer knows this card.")
                .await;
            return;
        }
    };
    if let Some(answered) = &card.answered {
        let _ = link
            .answer_button(callback_id, &format!("Already answered: {answered}"))
            .await;
        return;
    }
    let sent = crate::channel_requests::answer_in_channel(
        &daemon.store,
        &card.channel,
        card.seq,
        option,
        &None,
    )
    .await;
    let note = match sent {
        Ok(_) => {
            let chosen = label(option);
            let _ = daemon.store.conn().execute(
                "UPDATE messenger_cards SET answered = ?2 WHERE id = ?1",
                params![id, chosen],
            );
            if let Some(message) = card.message_id {
                let _ = link
                    .settle_buttons(message, &format!("{chosen}: sent to berth"))
                    .await;
            }
            format!("{chosen}: sent")
        }
        Err(e) => {
            tracing::warn!(error = %format!("{e:#}"), "answering a card from Telegram failed");
            "berth could not send the answer; answer it in berth".to_owned()
        }
    };
    let _ = link.answer_button(callback_id, &note).await;
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_card_goes_to_the_flagged_project_named_like_its_repository() {
        let flagged = vec!["api".to_owned(), "web".to_owned()];
        assert_eq!(
            project_of("org/web#4", "org/web", &flagged).as_deref(),
            Some("web")
        );
        assert_eq!(
            project_of("org/site#4", "org/site", &flagged).as_deref(),
            Some("api")
        );
        assert_eq!(project_of("org/web#4", "org/api", &flagged), None);
        assert_eq!(project_of("org/web#4", "org/web", &[]), None);
    }

    #[test]
    fn only_a_berth_card_button_is_read() {
        assert_eq!(button("card:7:1"), Some((7, "1")));
        assert_eq!(button("card:7:3"), None);
        assert_eq!(button("other:7:1"), None);
    }
    type Calls = std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>;

    async fn telegram() -> (String, Calls) {
        use axum::extract::{Path, State};
        use axum::routing::post;
        use axum::{Json, Router};
        let calls: Calls = Default::default();
        let app = Router::new()
            .route(
                "/{bot}/{method}",
                post(
                    |State(calls): State<Calls>,
                     Path((_, method)): Path<(String, String)>,
                     Json(body): Json<Value>| async move {
                        let n = {
                            let mut calls = calls.lock().unwrap();
                            calls.push((method.clone(), body));
                            calls.len() as i64
                        };
                        let result = match method.as_str() {
                            "createForumTopic" => json!({ "message_thread_id": 77 }),
                            _ => json!({ "message_id": 500 + n }),
                        };
                        Json(json!({ "ok": true, "result": result }))
                    },
                ),
            )
            .with_state(calls.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, calls)
    }

    fn waiting(key: &str, seq: i64) -> WorkItemView {
        WorkItemView {
            key: key.to_owned(),
            state: "plan".to_owned(),
            created_at: 0,
            updated_at: 0,
            live_run: None,
            waiting: true,
            waiting_for: Some("owner".to_owned()),
            card: Some(berth_hub::CardView {
                seq,
                text: "Plan card".to_owned(),
                channel: String::new(),
            }),
            parent: None,
            children: Vec::new(),
        }
    }

    #[tokio::test]
    async fn a_card_goes_once_to_its_project_topic_with_approve_and_reject_buttons() {
        let (api, calls) = telegram().await;
        let link = Link::at(&api, "t", json!(-100));
        let store = Store::open_in_memory().unwrap();
        let projects = vec!["web".to_owned()];
        let items = vec![waiting("org/web#4", 9), waiting("org/web#5", 3)];
        send_cards(&store, &link, "org/web", &projects, &items)
            .await
            .unwrap();
        send_cards(&store, &link, "org/web", &projects, &items)
            .await
            .unwrap();

        let calls = calls.lock().unwrap().clone();
        let methods: Vec<&str> = calls.iter().map(|(m, _)| m.as_str()).collect();
        assert_eq!(methods, ["createForumTopic", "sendMessage", "sendMessage"]);
        assert_eq!(calls[0].1["name"], "web");
        let card = &calls[1].1;
        assert_eq!(card["message_thread_id"], 77);
        assert!(card["text"].as_str().unwrap().starts_with("org/web#4"));
        let buttons = &card["reply_markup"]["inline_keyboard"][0];
        assert_eq!(buttons[0]["text"], "Approve");
        let (id, option) = button(buttons[0]["callback_data"].as_str().unwrap()).unwrap();
        assert_eq!(option, "1");
        let sent = sent_card(&store, id).unwrap().unwrap();
        assert_eq!((sent.channel.as_str(), sent.seq), ("org/web#4", 9));
        assert_eq!(sent.message_id, Some(502));
    }
    #[test]
    fn only_a_flagged_project_of_the_workspace_gets_cards() {
        let store = Store::open_in_memory().unwrap();
        store
            .conn()
            .execute_batch(
                "INSERT INTO projects (id, name, repo_path, sort_order, created_at, workspace_id)
                 VALUES ('p1', 'web', '/w', 0, 0, 'default'), ('p2', 'api', '/a', 1, 0, 'default');",
            )
            .unwrap();
        assert!(flagged_projects(&store, "default", &[]).unwrap().is_empty());
        assert_eq!(
            flagged_projects(&store, "default", &["web".to_owned()]).unwrap(),
            ["web"]
        );
        assert!(flagged_projects(&store, "other", &["web".to_owned()])
            .unwrap()
            .is_empty());
    }
}
