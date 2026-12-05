use anyhow::Result;
use berth_core::ids::DEFAULT_WORKSPACE_ID;
use berth_core::watcher::EVENT_KINDS;
use berth_hub::RuleCanvas;
use rusqlite::params;
use serde::Serialize;

use crate::config::Config;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

#[derive(Serialize)]
struct Canvases {
    personal: Option<RuleCanvas>,
    team: Option<TeamCanvas>,
    local: Local,
}

#[derive(Serialize)]
struct TeamCanvas {
    url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    canvas: Option<RuleCanvas>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct Local {
    hub_projects: Vec<String>,
    event_kinds: Vec<&'static str>,
    webhooks: Webhooks,
}

#[derive(Serialize)]
struct Webhooks {
    enabled: bool,
    port: u16,
    expose: bool,
}

impl Webhooks {
    fn of(config: &Config) -> Self {
        Self {
            enabled: config.webhooks,
            port: config.webhook_port,
            expose: config.webhook_expose,
        }
    }
}

pub(crate) async fn list(store: &Store, workspace: Option<String>) -> Result<String> {
    list_in(store, &RuleHubs::now(), workspace).await
}

async fn list_in(store: &Store, hubs: &RuleHubs, workspace: Option<String>) -> Result<String> {
    let hub_projects = match hubs.team_key() {
        Some(key) => hub_projects_of(store, key, workspace)?,
        None => Vec::new(),
    };
    let personal = match async { hubs.embedded()?.rule_canvas().await }.await {
        Ok(canvas) => Some(canvas),
        Err(e) => {
            tracing::warn!(error = %e, "reading the rule canvas of the embedded hub failed");
            None
        }
    };
    let team = match (hubs.team_key(), hubs.team()) {
        (Some(url), Some(team)) => Some(match async { team?.1.rule_canvas().await }.await {
            Ok(canvas) => TeamCanvas {
                url: url.to_owned(),
                canvas: Some(canvas),
                error: None,
            },
            Err(e) => TeamCanvas {
                url: url.to_owned(),
                canvas: None,
                error: Some(format!("{e:#}")),
            },
        }),
        _ => None,
    };
    Ok(serde_json::to_string(&Canvases {
        personal,
        team,
        local: Local {
            hub_projects,
            event_kinds: EVENT_KINDS.to_vec(),
            webhooks: Webhooks::of(&Config::load()),
        },
    })?)
}

fn hub_projects_of(store: &Store, hub_key: &str, workspace: Option<String>) -> Result<Vec<String>> {
    let workspace = match workspace {
        Some(id) => id,
        None => store.active_workspace_id()?.0,
    };
    let conn = store.conn();
    let mut st = conn.prepare(
        "SELECT DISTINCT h.hub_project FROM hub_projects h JOIN projects p ON p.id = h.project_id
         WHERE h.hub_key = ?1 AND COALESCE(p.workspace_id, ?3) = ?2
         ORDER BY h.hub_project",
    )?;
    let rows = st
        .query_map(params![hub_key, workspace, DEFAULT_WORKSPACE_ID], |r| {
            r.get(0)
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use berth_core::{Project, ProjectId, Workspace, WorkspaceId};
    use berth_hub::client::HubClient;
    use serde_json::Value;

    use super::*;
    use crate::embedded_hub;
    use crate::hub_rules::tests::{hubs, mention_rule, test_hub, workspace, TEAM};

    fn project(store: &Store, id: &str, workspace: &str) {
        store
            .insert_project(&Project {
                workspace_id: WorkspaceId(workspace.into()),
                id: ProjectId(id.into()),
                name: id.into(),
                repo_path: std::path::PathBuf::from(format!("/repos/{id}")),
                sort_order: 0,
                pin_order: None,
            })
            .unwrap();
    }

    fn linked(store: &Store, project: &str, hub_key: &str, hub_project: &str) {
        store
            .conn()
            .execute(
                "INSERT INTO hub_projects (project_id, hub_key, hub_project) VALUES (?1, ?2, ?3)",
                params![project, hub_key, hub_project],
            )
            .unwrap();
    }

    fn names(canvas: &Value) -> Vec<&str> {
        canvas["rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap())
            .collect()
    }

    #[tokio::test]
    async fn the_canvas_holds_both_hubs_and_the_projects_of_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let (_embedded_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let (team_hub, team) = test_hub(dir.path(), "team").await;
        let shop = workspace(&team, "shop").await;
        let mine: Value = serde_json::from_str(&mention_rule("mine", "personal")).unwrap();
        embedded.publish_rule(&mine).await.unwrap();
        let ours: Value =
            serde_json::from_str(&mention_rule("ours", &format!("workspace:{shop}"))).unwrap();
        team.publish_rule(&ours).await.unwrap();

        let store = Store::open_in_memory().unwrap();
        store
            .insert_workspace(&Workspace {
                id: WorkspaceId("w1".into()),
                name: "w1".into(),
            })
            .unwrap();
        project(&store, "p1", "w1");
        project(&store, "p2", DEFAULT_WORKSPACE_ID);
        linked(&store, "p1", TEAM, "hp-1");
        linked(&store, "p2", TEAM, "hp-2");
        linked(&store, "p1", embedded_hub::KEY, "hp-home");

        let both = list_in(&store, &hubs(&embedded, &team), Some("w1".into()))
            .await
            .unwrap();
        let both: Value = serde_json::from_str(&both).unwrap();
        assert_eq!(names(&both["personal"]), ["mine"], "{both}");
        assert_eq!(both["team"]["url"], TEAM);
        assert_eq!(names(&both["team"]["canvas"]), ["ours"], "{both}");
        assert_eq!(both["team"]["canvas"]["org"]["workspaces"][0]["id"], shop);
        assert_eq!(both["local"]["hub_projects"], serde_json::json!(["hp-1"]));

        let url = format!("http://{}", team_hub.addr);
        let refusing = RuleHubs {
            embedded: Ok(embedded.clone()),
            team: Some((TEAM.to_owned(), HubClient::new(&url, "not-a-token"))),
        };
        let half = list_in(&store, &refusing, None).await.unwrap();
        let half: Value = serde_json::from_str(&half).unwrap();
        assert_eq!(names(&half["personal"]), ["mine"], "{half}");
        assert!(half["team"]["canvas"].is_null(), "{half}");
        assert!(
            !half["team"]["error"].as_str().unwrap().is_empty(),
            "{half}"
        );
        assert_eq!(half["local"]["hub_projects"], serde_json::json!(["hp-2"]));

        let alone = RuleHubs {
            embedded: Ok(embedded.clone()),
            team: None,
        };
        let alone: Value =
            serde_json::from_str(&list_in(&store, &alone, None).await.unwrap()).unwrap();
        assert!(alone["team"].is_null(), "{alone}");
        assert_eq!(alone["local"]["hub_projects"], serde_json::json!([]));
    }
}
