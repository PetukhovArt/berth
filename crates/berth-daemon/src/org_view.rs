use anyhow::Result;
use berth_hub::OrgView;
use serde::Serialize;

use crate::embedded_hub::KEY;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;
use crate::workspace_hub;

#[derive(Serialize)]
struct Orgs {
    personal: Option<OrgView>,
    team: Option<TeamOrg>,
    checkouts: Vec<Checkout>,
    workspaces: Vec<MappedWorkspace>,
}

#[derive(Serialize)]
struct TeamOrg {
    url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    org: Option<OrgView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct Checkout {
    project: String,
    hub: String,
    hub_project: String,
}

#[derive(Serialize)]
struct MappedWorkspace {
    workspace: String,
    hub_workspace: String,
}

pub(crate) async fn get(store: &Store) -> Result<String> {
    get_in(store, &RuleHubs::now()).await
}

async fn get_in(store: &Store, hubs: &RuleHubs) -> Result<String> {
    let personal = match async { hubs.embedded()?.org().await }.await {
        Ok(org) => Some(org),
        Err(e) => {
            tracing::warn!(error = %e, "reading the Organization of the embedded hub failed");
            None
        }
    };
    let team = match (hubs.team_key(), hubs.team()) {
        (Some(url), Some(team)) => Some(match async { team?.1.org().await }.await {
            Ok(org) => TeamOrg {
                url: url.to_owned(),
                org: Some(org),
                error: None,
            },
            Err(e) => TeamOrg {
                url: url.to_owned(),
                org: None,
                error: Some(format!("{e:#}")),
            },
        }),
        _ => None,
    };
    let checkouts = checkouts(store, hubs.team_key())?;
    let mut workspaces: Vec<MappedWorkspace> = workspace_hub::mapped(store)?
        .into_iter()
        .map(|(workspace, hub_workspace)| MappedWorkspace {
            workspace,
            hub_workspace,
        })
        .collect();
    workspaces.sort_by(|a, b| a.workspace.cmp(&b.workspace));
    Ok(serde_json::to_string(&Orgs {
        personal,
        team,
        checkouts,
        workspaces,
    })?)
}

fn checkouts(store: &Store, team_key: Option<&str>) -> Result<Vec<Checkout>> {
    let conn = store.conn();
    let mut st = conn.prepare(
        "SELECT project_id, hub_key, hub_project FROM hub_projects
         WHERE hub_key = ?1 OR hub_key = ?2
         ORDER BY project_id, hub_key",
    )?;
    let rows = st
        .query_map(rusqlite::params![KEY, team_key], |r| {
            Ok(Checkout {
                project: r.get(0)?,
                hub: r.get(1)?,
                hub_project: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use berth_core::{Project, ProjectId, Workspace, WorkspaceId};
    use berth_hub::client::HubClient;
    use rusqlite::params;
    use serde_json::{json, Value};

    use super::*;
    use crate::hub_rules::tests::{hubs, test_hub, workspace, TEAM};

    fn linked(store: &Store, project: &str, hub_key: &str, hub_project: &str) {
        store
            .conn()
            .execute(
                "INSERT INTO hub_projects (project_id, hub_key, hub_project) VALUES (?1, ?2, ?3)",
                params![project, hub_key, hub_project],
            )
            .unwrap();
    }

    #[tokio::test]
    async fn the_view_holds_both_hubs_and_which_checkout_is_which_project() {
        let dir = tempfile::tempdir().unwrap();
        let (_embedded_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let (team_hub, team) = test_hub(dir.path(), "team").await;
        let home = workspace(&embedded, "home").await;
        let shop = workspace(&team, "shop").await;

        let store = Store::open_in_memory().unwrap();
        store
            .insert_workspace(&Workspace {
                id: WorkspaceId("w1".into()),
                name: "home".into(),
            })
            .unwrap();
        store
            .insert_project(&Project {
                workspace_id: WorkspaceId("w1".into()),
                id: ProjectId("p1".into()),
                name: "p1".into(),
                repo_path: std::path::PathBuf::from("/repos/p1"),
                sort_order: 0,
                pin_order: None,
            })
            .unwrap();
        linked(&store, "p1", KEY, "hp-home");
        linked(&store, "p1", TEAM, "hp-team");
        linked(&store, "p1", "https://old.example", "hp-old");
        store
            .conn()
            .execute(
                "INSERT INTO hub_workspaces (workspace_id, hub_key, hub_workspace) VALUES (?1, ?2, ?3)",
                params!["w1", KEY, home],
            )
            .unwrap();

        let both: Value =
            serde_json::from_str(&get_in(&store, &hubs(&embedded, &team)).await.unwrap()).unwrap();
        assert_eq!(both["personal"]["workspaces"][0]["id"], home, "{both}");
        assert_eq!(both["team"]["url"], TEAM);
        assert_eq!(both["team"]["org"]["workspaces"][0]["id"], shop, "{both}");
        assert_eq!(
            both["checkouts"],
            json!([
                {"project": "p1", "hub": KEY, "hub_project": "hp-home"},
                {"project": "p1", "hub": TEAM, "hub_project": "hp-team"},
            ])
        );
        assert_eq!(
            both["workspaces"],
            json!([{"workspace": "w1", "hub_workspace": home}])
        );

        let url = format!("http://{}", team_hub.addr);
        let refusing = RuleHubs {
            embedded: Ok(embedded.clone()),
            team: Some((TEAM.to_owned(), HubClient::new(&url, "not-a-token"))),
        };
        let half: Value = serde_json::from_str(&get_in(&store, &refusing).await.unwrap()).unwrap();
        assert_eq!(half["personal"]["workspaces"][0]["id"], home, "{half}");
        assert!(half["team"]["org"].is_null(), "{half}");
        assert!(
            !half["team"]["error"].as_str().unwrap().is_empty(),
            "{half}"
        );

        let alone = RuleHubs {
            embedded: Ok(embedded.clone()),
            team: None,
        };
        let alone: Value = serde_json::from_str(&get_in(&store, &alone).await.unwrap()).unwrap();
        assert!(alone["team"].is_null(), "{alone}");
        assert_eq!(
            alone["checkouts"],
            json!([{"project": "p1", "hub": KEY, "hub_project": "hp-home"}])
        );
    }
}
