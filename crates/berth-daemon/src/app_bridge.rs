use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use berth_core::apps::{self, bridge, APP_TAG};
use berth_core::host_text;
use berth_core::rules::filter::RuleEvent;
use berth_core::watcher::{AppCalled, Event, EventKind, Source, EVENT_VERSION};
use berth_hub::client::HubClient;
use berth_hub::KIND_MESSAGE;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::embedded_hub;
use crate::hub_store_clone::Clones;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;
use crate::{app_forks, hub_apps};

#[derive(Deserialize)]
struct ChannelRead {
    channel: String,
    #[serde(default)]
    after: i64,
}

#[derive(Deserialize)]
struct ChannelPost {
    channel: String,
    content: String,
}

#[derive(Deserialize)]
struct EventEmit {
    action: String,
    #[serde(default)]
    data: Value,
}

const EMIT_GAP: Duration = Duration::from_secs(5);
static LAST_EMIT: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

#[derive(Serialize)]
struct SessionRow {
    id: String,
    name: String,
    kind: berth_core::AgentKind,
    status: berth_core::AgentStatus,
    attention: Option<&'static str>,
    project: Option<String>,
    branch: Option<String>,
}

pub(crate) async fn call(
    store: &Store,
    app_ref: &str,
    tool: &str,
    args_json: &str,
) -> Result<String> {
    call_in(
        store,
        &Clones::here(),
        &RuleHubs::now(),
        app_ref,
        tool,
        args_json,
    )
    .await
}

async fn call_in(
    store: &Store,
    clones: &Clones,
    hubs: &RuleHubs,
    app_ref: &str,
    tool: &str,
    args_json: &str,
) -> Result<String> {
    let manifest = hub_apps::manifest_for(clones, app_ref)?;
    apps::allowed(&manifest, tool).map_err(|why| match bridge::tool(tool) {
        Some(found) => anyhow!(host_text!(
            "daemon.appToolRefused",
            "App `{name}` may not {may}: its manifest does not list `{permission}`",
            name = manifest.name.clone(),
            may = bridge::permission(found.permission).map_or(found.permission, |p| p.may),
            permission = found.permission
        )),
        None => anyhow!(host_text!("daemon.appNoTool", "{why}", why = why)),
    })?;
    let hub = app_ref.rsplitn(3, '|').nth(2).unwrap_or_default();
    if hub != embedded_hub::KEY && hub != app_forks::DEFAULT_HUB {
        reader(hubs)?.require_apps().await?;
    }
    tracing::info!(app = %app_ref, tool, "App Bridge call");
    let args: Value = if args_json.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(args_json).map_err(|e| bad_args(tool, &e.to_string()))?
    };
    match tool {
        "sessions_list" => Ok(serde_json::to_string(&sessions(store)?)?),
        "channels_list" => Ok(serde_json::to_string(&reader(hubs)?.channels().await?)?),
        "channel_read" => {
            let read: ChannelRead =
                serde_json::from_value(args).map_err(|e| bad_args(tool, &e.to_string()))?;
            let events = reader(hubs)?.read(&read.channel, read.after, None).await?;
            Ok(serde_json::to_string(&events)?)
        }
        "channel_post" => {
            let post: ChannelPost =
                serde_json::from_value(args).map_err(|e| bad_args(tool, &e.to_string()))?;
            let tags = [vec![APP_TAG.to_owned(), app_ref.to_owned()]];
            let event = reader(hubs)?
                .publish(&post.channel, KIND_MESSAGE, &post.content, &tags, None)
                .await?;
            Ok(serde_json::to_string(&event)?)
        }
        "rule_runs" => {
            let mut canvases: Value =
                serde_json::from_str(&crate::rule_canvas::list(store, None).await?)?;
            if let Some(all) = canvases.as_object_mut() {
                all.remove("local");
            }
            Ok(canvases.to_string())
        }
        "event_emit" => {
            let emit: EventEmit =
                serde_json::from_value(args).map_err(|e| bad_args(tool, &e.to_string()))?;
            emit_event(store, hubs, app_ref, &manifest.name, emit).await
        }
        _ => Err(anyhow!("the App Bridge has no tool `{tool}`")),
    }
}

async fn emit_event(
    store: &Store,
    hubs: &RuleHubs,
    app_ref: &str,
    app: &str,
    emit: EventEmit,
) -> Result<String> {
    {
        let mut last = LAST_EMIT.lock().unwrap();
        let last = last.get_or_insert_with(HashMap::new);
        if last.get(app_ref).is_some_and(|at| at.elapsed() < EMIT_GAP) {
            return Err(anyhow!(host_text!(
                "daemon.appEmitTooSoon",
                "App `{app}` may start a rule once every 5 s",
                app = app.to_owned()
            )));
        }
        last.insert(app_ref.to_owned(), Instant::now());
    }
    let event = Event {
        v: EVENT_VERSION,
        id: format!("app:{app_ref}:{}", ulid::Ulid::generate()),
        source: Source::new("app", app_ref),
        at_ms: crate::triggers::now_ms(),
        kind: EventKind::AppCalled(AppCalled {
            app: app.to_owned(),
            action: emit.action,
            data: emit.data,
        }),
    };
    crate::rule_outbox::queue(store, &RuleEvent::from_event(&event))?;
    crate::rule_outbox::flush(store, embedded_hub::KEY, hubs.embedded()?).await;
    Ok(serde_json::json!({ "event": event.id }).to_string())
}

fn bad_args(tool: &str, why: &str) -> anyhow::Error {
    anyhow!(host_text!(
        "daemon.appToolArgs",
        "the arguments of `{tool}` are not valid: {why}",
        tool = tool.to_owned(),
        why = why.to_owned()
    ))
}

fn reader(hubs: &RuleHubs) -> Result<&HubClient> {
    match hubs.team() {
        Some(team) => Ok(team?.1),
        None => hubs.embedded(),
    }
}

fn sessions(store: &Store) -> Result<Vec<SessionRow>> {
    let (projects, worktrees, agents, _terminals) = store.load_tree()?;
    Ok(agents
        .iter()
        .filter(|agent| !agent.archived)
        .map(|agent| {
            let worktree = worktrees.iter().find(|w| w.id == agent.worktree_id);
            let project = worktree
                .and_then(|w| projects.iter().find(|p| p.id == w.project_id))
                .map(|p| p.name.clone());
            SessionRow {
                id: agent.id.0.clone(),
                name: agent.name.clone(),
                kind: agent.kind,
                status: agent.status,
                attention: agent.attention().map(|a| a.as_str()),
                project,
                branch: worktree.map(|w| w.branch.clone()),
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedded_hub;
    use crate::hub_rules::tests::test_hub;
    use berth_core::apps::{INDEX_FILE, MANIFEST_FILE};

    fn app(clones: &Clones, name: &str, permissions: &str) -> String {
        let folder = clones
            .dir(embedded_hub::KEY)
            .join(format!("members/m-1/apps/{name}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join(MANIFEST_FILE),
            format!(
                "v: 1\nname: {name}\ntitle: Queue\nscope: personal\nbridge: 1\npermissions: [{permissions}]\n"
            ),
        )
        .unwrap();
        std::fs::write(folder.join(INDEX_FILE), "<p>queue</p>\n").unwrap();
        format!("{}|personal|{name}", embedded_hub::KEY)
    }

    #[tokio::test]
    async fn a_channel_tool_needs_its_permission_and_a_post_carries_the_app_tag() {
        let dir = tempfile::tempdir().unwrap();
        let (_hub, client) = test_hub(dir.path(), "embedded").await;
        client.create_channel("PROJ-1").await.unwrap();
        let hubs = RuleHubs {
            embedded: Ok(client.clone()),
            team: None,
        };
        let store = Store::open_in_memory().unwrap();
        let clones = Clones::at(dir.path().join("clones"));
        std::fs::create_dir_all(clones.dir(embedded_hub::KEY).join(".git")).unwrap();
        let mute = app(&clones, "mute", "sessions.read");
        let queue = app(&clones, "queue", "channels.read, channels.post");
        let args = r#"{"channel":"PROJ-1"}"#;

        let refused = call_in(&store, &clones, &hubs, &mute, "channel_read", args)
            .await
            .unwrap_err();
        let why = berth_core::host_text::plain(&format!("{refused:#}"));
        assert!(
            why.contains("`mute`") && why.contains("channels.read"),
            "{why}"
        );

        let post = r#"{"channel":"PROJ-1","content":"@agent-1 run it"}"#;
        let posted: Value = serde_json::from_str(
            &call_in(&store, &clones, &hubs, &queue, "channel_post", post)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(posted["tags"][0], serde_json::json!([APP_TAG, queue]));

        let read: Value = serde_json::from_str(
            &call_in(&store, &clones, &hubs, &queue, "channel_read", args)
                .await
                .unwrap(),
        )
        .unwrap();
        let contents: Vec<&str> = read
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|event| event["content"].as_str())
            .collect();
        assert!(contents.contains(&"@agent-1 run it"), "{read}");
    }
}
