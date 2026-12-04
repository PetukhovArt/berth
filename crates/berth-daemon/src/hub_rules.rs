use anyhow::{anyhow, Context, Result};
use berth_core::rules::Scope;
use berth_core::{AgentId, ServerEvent};
use berth_hub::client::HubClient;
use serde_json::Value;

use crate::channel_posts::{save_pending, Pending};
use crate::embedded_hub;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

pub(crate) async fn list() -> Result<String> {
    list_in(&RuleHubs::now()).await
}

async fn list_in(hubs: &RuleHubs) -> Result<String> {
    let mut rules = hubs.embedded()?.rules().await?;
    if let Some(team) = hubs.team() {
        match async { team?.1.rules().await }.await {
            Ok(team_rules) => rules.extend(team_rules),
            Err(e) => tracing::debug!(error = %e, "reading the rules on the team hub failed"),
        }
    }
    Ok(serde_json::to_string(&rules)?)
}

fn hub_for<'a>(hubs: &'a RuleHubs, ast: &Value) -> Result<(&'a str, &'a HubClient)> {
    let scope = ast
        .get("scope")
        .and_then(|scope| serde_json::from_value::<Scope>(scope.clone()).ok());
    match scope {
        Some(Scope::Workspace(_)) => hubs.team().ok_or_else(|| {
            anyhow!("a workspace rule lives on the team hub: sign in to one with `berth hub` first")
        })?,
        _ => Ok((embedded_hub::KEY, hubs.embedded()?)),
    }
}

pub(crate) async fn apply(
    store: &Store,
    rule_json: &str,
    agent: Option<AgentId>,
) -> Result<String> {
    apply_in(store, &RuleHubs::now(), rule_json, agent).await
}

async fn apply_in(
    store: &Store,
    hubs: &RuleHubs,
    rule_json: &str,
    agent: Option<AgentId>,
) -> Result<String> {
    let ast: Value = serde_json::from_str(rule_json).context("the rule is not JSON")?;
    let (hub_key, hub) = hub_for(hubs, &ast)?;
    let member = match &agent {
        Some(agent) => Some(hub.agent(agent.as_str()).await?),
        None => None,
    };
    let published = hub.publish_rule_as(&ast, member.as_deref()).await?;
    if let (Some(agent), Some(member), Some(approval)) = (agent, member, &published.approval) {
        let asked = Pending {
            channel: approval.channel.clone(),
            seq: approval.seq,
            agent,
            member,
            title: approval.title.clone(),
            options: approval.options.clone(),
        };
        if let Err(e) = save_pending(store, hub_key, &asked) {
            tracing::warn!(error = %e, "saving the approval request of a rule failed");
        }
    }
    Ok(serde_json::to_string(&published)?)
}

pub(crate) async fn delete(id: &str) -> Result<String> {
    delete_in(&RuleHubs::now(), id).await
}

async fn delete_in(hubs: &RuleHubs, id: &str) -> Result<String> {
    let personal = match hubs.embedded() {
        Ok(hub) => hub.delete_rule(id).await,
        Err(e) => Err(e),
    };
    if let Err(e) = personal {
        let Some(team) = hubs.team() else {
            return Err(e);
        };
        team?
            .1
            .delete_rule(id)
            .await
            .map_err(|team| anyhow!("{e:#}; on the team hub: {team:#}"))?;
    }
    Ok(serde_json::json!({ "id": id }).to_string())
}

pub(crate) fn reply(req_id: u64, result: Result<String>) -> ServerEvent {
    match result {
        Ok(json) => ServerEvent::Hub { req_id, json },
        Err(e) => ServerEvent::Error {
            req_id: Some(req_id),
            message: format!("{e:#}"),
        },
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use berth_core::rules::parse_rule;
    use berth_hub::{Hub, OrgChange};

    use super::*;
    use crate::channel_posts::load_pending;

    pub(crate) async fn test_hub(dir: &std::path::Path, name: &str) -> (Hub, HubClient) {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
        let served = berth_hub::serve(&dir.join(format!("{name}.db")), addr, None, None)
            .await
            .unwrap();
        let owner = Store::open_in_memory().unwrap();
        let client = embedded_hub::owner(&owner, &served).await.unwrap();
        (served, client)
    }

    pub(crate) async fn workspace(hub: &HubClient, slug: &str) -> String {
        let org = hub
            .org_change(&OrgChange::SaveWorkspace {
                id: None,
                name: slug.into(),
                slug: slug.into(),
            })
            .await
            .unwrap();
        org.workspaces
            .into_iter()
            .find(|w| w.slug == slug)
            .unwrap()
            .id
    }

    pub(crate) fn mention_rule(name: &str, scope: &str) -> String {
        let text = format!(
            "v: 1
name: {name}
scope: {scope}
trigger: {{ on: hub.mention }}
reaction:
  steps:
    - send_prompt: {{ to: {{ agent: a }}, text: go }}
"
        );
        serde_json::to_string(&parse_rule(&text).unwrap()).unwrap()
    }

    pub(crate) const TEAM: &str = "https://team.example";

    pub(crate) fn hubs(embedded: &HubClient, team: &HubClient) -> RuleHubs {
        RuleHubs {
            embedded: Ok(embedded.clone()),
            team: Some((TEAM.to_owned(), Ok(team.clone()))),
        }
    }

    #[tokio::test]
    async fn a_workspace_rule_from_apply_lands_on_the_team_hub() {
        let dir = tempfile::tempdir().unwrap();
        let (_embedded_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let (_team_hub, team) = test_hub(dir.path(), "team").await;
        let shop = workspace(&team, "shop").await;
        let store = Store::open_in_memory().unwrap();
        let hubs = hubs(&embedded, &team);

        let rule = mention_rule("team", &format!("workspace:{shop}"));
        apply_in(&store, &hubs, &rule, None).await.unwrap();
        apply_in(&store, &hubs, &mention_rule("mine", "personal"), None)
            .await
            .unwrap();

        let on_team: Vec<String> = team
            .rules()
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.name)
            .collect();
        let at_home: Vec<String> = embedded
            .rules()
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(on_team, ["team"]);
        assert_eq!(at_home, ["mine"]);

        let agent_rule = mention_rule("by an agent", &format!("workspace:{shop}"));
        let asked = apply_in(&store, &hubs, &agent_rule, Some(AgentId("a-1".into())))
            .await
            .unwrap();
        assert!(asked.contains("\"approval\":{"), "{asked}");
        assert_eq!(load_pending(&store, TEAM).unwrap().len(), 1);
        assert!(load_pending(&store, embedded_hub::KEY).unwrap().is_empty());

        let listed = list_in(&hubs).await.unwrap();
        assert!(
            listed.contains("\"team\"") && listed.contains("\"mine\""),
            "{listed}"
        );
        let rules = team.rules().await.unwrap();
        let id = rules.iter().find(|r| r.name == "team").unwrap().id.clone();
        delete_in(&hubs, &id).await.unwrap();
        let left: Vec<String> = team
            .rules()
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(left, ["by an agent"], "only the pending one is left");

        let alone = RuleHubs {
            embedded: Ok(embedded.clone()),
            team: None,
        };
        let refused = apply_in(&store, &alone, &rule, None).await.unwrap_err();
        assert!(refused.to_string().contains("team hub"), "{refused}");
    }
}
