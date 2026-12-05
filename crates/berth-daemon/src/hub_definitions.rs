use anyhow::{anyhow, Context, Result};
use berth_core::definitions::{self, Definition, Scope};
use berth_core::{host_text, AgentId};
use berth_hub::client::HubClient;
use berth_hub::StoreChange;
use serde::Serialize;
use serde_json::json;

use crate::config::Config;
use crate::embedded_hub;
use crate::hub_store_clone::{fetch_hub, Clones};
use crate::rule_hubs::RuleHubs;

#[derive(Debug, Serialize)]
struct Listed {
    hub: String,
    scope: String,
    name: String,
    path: String,
    title: Option<String>,
    harness: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    setup: Option<String>,
    version: Option<String>,
    error: Option<String>,
}

fn folder_scope(path: &str) -> Option<(Scope, &str)> {
    let parts: Vec<&str> = path.split('/').collect();
    let (scope, file) = match parts.as_slice() {
        ["org", "definitions", file] => (Scope::Org, *file),
        ["workspaces", id, "definitions", file] => (Scope::Workspace((*id).to_owned()), *file),
        ["members", _, "definitions", file] => (Scope::Personal, *file),
        _ => return None,
    };
    Some((scope, file.strip_suffix(".yaml")?))
}

fn listed(clones: &Clones, hub: &str, path: &str, scope: Scope, stem: &str) -> Listed {
    let mut entry = Listed {
        hub: hub.to_owned(),
        scope: scope.to_string(),
        name: stem.to_owned(),
        path: path.to_owned(),
        title: None,
        harness: None,
        model: None,
        effort: None,
        setup: None,
        version: None,
        error: None,
    };
    let parsed = clones.read(hub, path).and_then(|text| {
        definitions::parse_definition(&text, Some(stem)).map_err(|errors| {
            let reasons: Vec<String> = errors.iter().map(ToString::to_string).collect();
            anyhow!("{}", reasons.join("; "))
        })
    });
    match parsed {
        Ok(definition) if definition.scope != scope => {
            entry.error = Some(format!(
                "scope `{}` does not match its folder, which takes `{scope}`",
                definition.scope
            ));
        }
        Ok(definition) => {
            entry.version = Some(definitions::definition_version(&definition));
            entry.title = definition.title;
            entry.harness = Some(definition.harness);
            entry.model = definition.model;
            entry.effort = definition.effort;
            entry.setup = definition.setup;
        }
        Err(e) => entry.error = Some(format!("{e:#}")),
    }
    entry
}

fn list_in(clones: &Clones, team: Option<&str>) -> Vec<Listed> {
    let mut found = Vec::new();
    let mut hubs = vec![(embedded_hub::KEY, true)];
    if let Some(team) = team {
        hubs.push((team, false));
    }
    for (hub, with_members) in hubs {
        for path in clones.tree(hub) {
            let Some((scope, stem)) = folder_scope(&path) else {
                continue;
            };
            if scope == Scope::Personal && !with_members {
                continue;
            }
            found.push(listed(clones, hub, &path, scope, stem));
        }
    }
    found
}

pub(crate) async fn list() -> Result<String> {
    let team = embedded_hub::team(&Config::load()).map(|team| team.url);
    let found = list_in(&Clones::here(), team.as_deref());
    Ok(serde_json::to_string(&found)?)
}

fn hub_for<'a>(hubs: &'a RuleHubs, scope: &Scope) -> Result<(&'a str, &'a HubClient)> {
    match scope {
        Scope::Personal => Ok((embedded_hub::KEY, hubs.embedded()?)),
        _ => hubs.team().ok_or_else(|| {
            anyhow!(host_text!(
                "daemon.definitionNeedsTeamHub",
                "a {scope} Definition lives on the team hub: sign in to one with `berth hub` first",
                scope = scope
            ))
        })?,
    }
}

async fn path_of(hub: &HubClient, scope: &Scope, name: &str) -> Result<String> {
    Ok(match scope {
        Scope::Personal => format!("members/{}/definitions/{name}.yaml", hub.me().await?.id),
        Scope::Workspace(id) => format!("workspaces/{id}/definitions/{name}.yaml"),
        Scope::Org => format!("org/definitions/{name}.yaml"),
    })
}

fn invalid(reason: &str) -> anyhow::Error {
    anyhow!(host_text!(
        "daemon.definitionInvalid",
        "the Definition is not valid: {reason}",
        reason = reason
    ))
}

pub(crate) async fn apply(definition_json: &str, agent: Option<AgentId>) -> Result<String> {
    let (hub, reply) = apply_in(&RuleHubs::now(), definition_json, agent).await?;
    fetch_hub(&hub).await;
    Ok(reply)
}

async fn apply_in(
    hubs: &RuleHubs,
    definition_json: &str,
    agent: Option<AgentId>,
) -> Result<(String, String)> {
    let definition: Definition =
        serde_json::from_str(definition_json).map_err(|e| invalid(&e.to_string()))?;
    let yaml = definitions::to_yaml(&definition);
    definitions::parse_definition(&yaml, None).map_err(|errors| {
        let reasons: Vec<String> = errors.iter().map(ToString::to_string).collect();
        invalid(&reasons.join("; "))
    })?;
    let (hub_key, hub) = hub_for(hubs, &definition.scope)?;
    let path = path_of(hub, &definition.scope, &definition.name).await?;
    let member = match &agent {
        Some(agent) => Some(hub.agent(agent.as_str()).await?),
        None => None,
    };
    let committed = hub
        .store_commit_as(
            &[StoreChange {
                path: path.clone(),
                content: Some(yaml),
            }],
            None,
            member.as_deref(),
        )
        .await?;
    let reply = json!({
        "hub": hub_key,
        "scope": definition.scope.to_string(),
        "name": definition.name,
        "path": path,
        "commit": committed.commit,
        "version": definitions::definition_version(&definition),
    });
    Ok((hub_key.to_owned(), reply.to_string()))
}

pub(crate) async fn delete(scope: &str, name: &str) -> Result<String> {
    let (hub, reply) = delete_in(&RuleHubs::now(), scope, name).await?;
    fetch_hub(&hub).await;
    Ok(reply)
}

async fn delete_in(hubs: &RuleHubs, scope_text: &str, name: &str) -> Result<(String, String)> {
    let scope: Scope = serde_json::from_value(serde_json::Value::String(scope_text.to_owned()))
        .map_err(|_| {
            anyhow!(host_text!(
                "daemon.definitionScope",
                "scope `{scope}` is not `personal`, `workspace:<id>` or `org`",
                scope = scope_text
            ))
        })?;
    let missing = || {
        host_text!(
            "daemon.noDefinition",
            "no Definition `{name}` in {scope}",
            name = name,
            scope = scope_text
        )
    };
    let plain_name = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !plain_name {
        return Err(anyhow!(missing()));
    }
    let (hub_key, hub) = hub_for(hubs, &scope)?;
    let path = path_of(hub, &scope, name).await?;
    hub.store_file(&path).await.with_context(missing)?;
    let committed = hub
        .store_commit(
            &[StoreChange {
                path: path.clone(),
                content: None,
            }],
            None,
        )
        .await?;
    let reply = json!({
        "hub": hub_key,
        "scope": scope.to_string(),
        "name": name,
        "path": path,
        "commit": committed.commit,
    });
    Ok((hub_key.to_owned(), reply.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub_rules::tests::{hubs, test_hub, workspace, TEAM};

    fn definition_json(name: &str, scope: &str) -> String {
        let text = format!("v: 1\nname: {name}\nscope: {scope}\nharness: claude\nmodel: opus\n");
        serde_json::to_string(&definitions::parse_definition(&text, Some(name)).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn personal_goes_to_the_embedded_hub_and_workspace_to_the_team_hub() {
        let dir = tempfile::tempdir().unwrap();
        let (_embedded_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let (_team_hub, team) = test_hub(dir.path(), "team").await;
        let shop = workspace(&team, "shop").await;
        let hubs = hubs(&embedded, &team);

        let (hub, _) = apply_in(&hubs, &definition_json("mine", "personal"), None)
            .await
            .unwrap();
        assert_eq!(hub, embedded_hub::KEY);
        let scope = format!("workspace:{shop}");
        let (hub, _) = apply_in(&hubs, &definition_json("fixer", &scope), None)
            .await
            .unwrap();
        assert_eq!(hub, TEAM);

        let me = embedded.me().await.unwrap();
        let personal = format!("members/{}/definitions/mine.yaml", me.id);
        assert!(embedded.store_file(&personal).await.is_ok());
        let shared = format!("workspaces/{shop}/definitions/fixer.yaml");
        assert!(team.store_file(&shared).await.is_ok());
        assert!(embedded.store_file(&shared).await.is_err());

        let by_agent = apply_in(
            &hubs,
            &definition_json("helper", "personal"),
            Some(AgentId("a-1".into())),
        )
        .await
        .unwrap_err();
        assert!(by_agent.to_string().contains("Agent"), "{by_agent}");

        delete_in(&hubs, &scope, "fixer").await.unwrap();
        assert!(team.store_file(&shared).await.is_err());
    }

    #[test]
    fn an_unreadable_file_is_listed_with_its_reason() {
        let dir = tempfile::tempdir().unwrap();
        let clones = Clones::at(dir.path().to_path_buf());
        let write = |hub: &str, path: &str, text: &str| {
            let file = clones.dir(hub).join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        std::fs::create_dir_all(clones.dir(embedded_hub::KEY).join(".git")).unwrap();
        std::fs::create_dir_all(clones.dir(TEAM).join(".git")).unwrap();
        write(
            embedded_hub::KEY,
            "members/m-1/definitions/mine.yaml",
            "v: 1\nname: mine\nscope: personal\nharness: claude\nmodel: opus\n",
        );
        write(
            embedded_hub::KEY,
            "members/m-1/definitions/broken.yaml",
            "v: 1\nname: broken\nscope: personal\nharness: claude\nmodle: opus\n",
        );
        write(
            TEAM,
            "org/definitions/reviewer.yaml",
            "v: 1\nname: reviewer\nscope: org\nharness: codex\nsetup: review-tools\n",
        );
        write(
            TEAM,
            "members/m-2/definitions/theirs.yaml",
            "v: 1\nname: theirs\nscope: personal\nharness: claude\n",
        );

        let found = list_in(&clones, Some(TEAM));
        let names: Vec<&str> = found.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["broken", "mine", "reviewer"]);
        assert!(found[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("modle")));
        assert_eq!(found[1].model.as_deref(), Some("opus"));
        assert_eq!(found[2].setup.as_deref(), Some("review-tools"));
        assert_eq!(found[2].scope, "org");
    }
}
