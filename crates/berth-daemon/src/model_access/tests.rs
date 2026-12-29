use std::cell::RefCell;

use berth_core::host_text::plain;
use berth_core::model_access::{AccessKind, AccessPolicy, PolicyScope};
use berth_hub::OrgChange;
use rusqlite::params;

use super::*;
use crate::hub_rules::tests::{test_hub, workspace, TEAM};
use crate::registry::tests::{seed_projects, seed_worktree, test_daemon};
use crate::registry::CreateAgentSpec;

thread_local! {
    pub(super) static HUBS: RefCell<Option<(HubClient, HubClient)>> = const { RefCell::new(None) };
}

pub(super) fn hubs_override() -> Option<RuleHubs> {
    HUBS.with(|hubs| {
        hubs.borrow().as_ref().map(|(embedded, team)| RuleHubs {
            embedded: Ok(embedded.clone()),
            team: Some((TEAM.to_owned(), Ok(team.clone()))),
        })
    })
}

async fn hub_project(hub: &HubClient, remote: &str) -> String {
    hub.resolve_projects(&[remote.to_owned()]).await.unwrap()[0]
        .project
        .clone()
        .unwrap()
}

fn linked(store: &Store, project: &str, hub_project: &str) {
    store
        .conn()
        .execute(
            "INSERT INTO hub_projects (project_id, hub_key, hub_project) VALUES (?1, ?2, ?3)",
            params![project, TEAM, hub_project],
        )
        .unwrap();
}

fn spec(worktree: &str) -> CreateAgentSpec {
    CreateAgentSpec {
        creation_source: None,
        worktree: WorktreeId(worktree.into()),
        name: "a".into(),
        kind: AgentKind::Claude,
        model: None,
        effort: None,
        auto_title: false,
        starting_prompt: None,
        definition: None,
        access: None,
        role: None,
    }
}

#[tokio::test]
async fn a_workspace_without_personal_refuses_a_start_in_its_project_also_with_the_hub_down() {
    let dir = tempfile::tempdir().unwrap();
    let (_embedded_hub, embedded) = test_hub(dir.path(), "embedded").await;
    let (mut team_hub, team) = test_hub(dir.path(), "team").await;
    let shop = workspace(&team, "shop").await;
    let in_shop = hub_project(&team, "git@example.com:org/shop.git").await;
    let elsewhere = hub_project(&team, "git@example.com:org/other.git").await;
    team.org_change(&OrgChange::AssignProject {
        project: in_shop.clone(),
        workspace: Some(shop.clone()),
    })
    .await
    .unwrap();
    team.models_change(&ModelChange::SetPolicy(AccessPolicy {
        scope: PolicyScope::Workspace(shop),
        kinds: vec![AccessKind::Gateway],
        default_account: None,
    }))
    .await
    .unwrap();
    HUBS.with(|hubs| *hubs.borrow_mut() = Some((embedded.clone(), team.clone())));

    let daemon = test_daemon();
    seed_projects(&daemon, &["shop", "other"]);
    seed_worktree(&daemon, "shop", "w-shop", "/tmp/shop", true);
    seed_worktree(&daemon, "other", "w-other", "/tmp/other", true);
    linked(&daemon.store, "shop", &in_shop);
    linked(&daemon.store, "other", &elsewhere);

    let refused = plain(&format!(
        "{:#}",
        daemon.create_agent(spec("w-shop")).await.unwrap_err()
    ));
    assert!(refused.contains("Workspace `shop`"), "{refused}");
    assert!(refused.contains("your own sign-in"), "{refused}");
    assert!(daemon.store.load_tree().unwrap().2.is_empty());
    gate(
        &daemon.store,
        &WorktreeId("w-other".into()),
        AgentKind::Claude,
        None,
        None,
    )
    .await
    .unwrap();

    team_hub.task.abort();
    let _ = (&mut team_hub.task).await;
    let offline = plain(&format!(
        "{:#}",
        daemon.create_agent(spec("w-shop")).await.unwrap_err()
    ));
    assert_eq!(offline, refused);
    assert!(daemon.store.load_tree().unwrap().2.is_empty());
}
