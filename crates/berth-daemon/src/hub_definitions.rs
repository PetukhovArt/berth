use anyhow::{anyhow, Context, Result};
use berth_core::definitions::{self, Definition, Scope};
use berth_core::{host_text, AgentId, ProjectId};
use berth_hub::client::HubClient;
use berth_hub::{StoreChange, StoreCommitted};
use serde::Serialize;
use serde_json::{json, Value};

use crate::channel_posts::{save_pending, Pending};
use crate::config::Config;
use crate::definition_start::{missing_bundle, DefinitionRef};
use crate::embedded_hub;
use crate::hub_store_clone::{fetch_hub, Clones};
use crate::rule_hubs::RuleHubs;
use crate::shared_setup::finds_bundle;
use crate::store::Store;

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
    unavailable: Option<String>,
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
        unavailable: None,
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

fn mark_unavailable(clones: &Clones, project_id: &str, found: &mut [Listed]) {
    for entry in found.iter_mut().filter(|entry| entry.error.is_none()) {
        let Some(bundle) = entry.setup.clone() else {
            continue;
        };
        let Ok(scope) = serde_json::from_value::<Scope>(Value::String(entry.scope.clone())) else {
            continue;
        };
        let reference = DefinitionRef {
            scope,
            name: entry.name.clone(),
        };
        entry.unavailable =
            match finds_bundle(clones, project_id, &entry.hub, &reference.scope, &bundle) {
                Ok(true) => None,
                Ok(false) => Some(missing_bundle(&reference, &bundle, &entry.hub)),
                Err(e) => Some(format!("{e:#}")),
            };
    }
}

pub(crate) async fn list(project: Option<ProjectId>) -> Result<String> {
    let team = embedded_hub::team(&Config::load()).map(|team| team.url);
    let clones = Clones::here();
    let mut found = list_in(&clones, team.as_deref());
    if let Some(project) = project {
        mark_unavailable(&clones, project.as_str(), &mut found);
    }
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

pub(crate) struct Saved {
    pub(crate) hub: String,
    pub(crate) reply: Value,
    pub(crate) proposed: bool,
}

pub(crate) async fn fetched(saved: Saved) -> String {
    if !saved.proposed {
        fetch_hub(&saved.hub).await;
    }
    saved.reply.to_string()
}

pub(crate) async fn as_member(hub: &HubClient, agent: &Option<AgentId>) -> Result<Option<String>> {
    match agent {
        Some(agent) => Ok(Some(hub.agent(agent.as_str()).await?)),
        None => Ok(None),
    }
}

fn wait_for_owner(
    store: &Store,
    hub_key: &str,
    agent: Option<AgentId>,
    member: Option<String>,
    committed: &StoreCommitted,
    reply: &mut Value,
) -> bool {
    let waits = host_text!(
        "daemon.definitionWaitsForOwner",
        "the change to Definition `{name}` ({scope}) waits for your owner to approve it in the Inbox",
        name = reply["name"].as_str().unwrap_or_default().to_owned(),
        scope = reply["scope"].as_str().unwrap_or_default().to_owned()
    );
    hold_for_owner(store, hub_key, (agent, member), committed, reply, waits)
}

pub(crate) fn hold_for_owner(
    store: &Store,
    hub_key: &str,
    (agent, member): (Option<AgentId>, Option<String>),
    committed: &StoreCommitted,
    reply: &mut Value,
    waits: String,
) -> bool {
    let (Some(agent), Some(member), Some(approval)) = (agent, member, &committed.approval) else {
        return false;
    };
    let asked = Pending {
        channel: approval.channel.clone(),
        seq: approval.seq,
        agent,
        member,
        title: approval.title.clone(),
        options: approval.options.clone(),
    };
    if let Err(e) = save_pending(store, hub_key, &asked) {
        tracing::warn!(error = %e, "saving the approval request of a Hub Store change failed");
    }
    reply["approval"] = json!(approval);
    reply["branch"] = json!(committed.branch);
    reply["waits"] = json!(waits);
    true
}

pub(crate) async fn apply(
    store: &Store,
    definition_json: &str,
    agent: Option<AgentId>,
) -> Result<String> {
    let saved = apply_in(store, &RuleHubs::now(), definition_json, agent).await?;
    Ok(fetched(saved).await)
}

async fn apply_in(
    store: &Store,
    hubs: &RuleHubs,
    definition_json: &str,
    agent: Option<AgentId>,
) -> Result<Saved> {
    let definition: Definition =
        serde_json::from_str(definition_json).map_err(|e| invalid(&e.to_string()))?;
    let yaml = definitions::to_yaml(&definition);
    definitions::parse_definition(&yaml, None).map_err(|errors| {
        let reasons: Vec<String> = errors.iter().map(ToString::to_string).collect();
        invalid(&reasons.join("; "))
    })?;
    let (hub_key, hub) = hub_for(hubs, &definition.scope)?;
    let path = path_of(hub, &definition.scope, &definition.name).await?;
    let member = as_member(hub, &agent).await?;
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
    let mut reply = json!({
        "hub": hub_key,
        "scope": definition.scope.to_string(),
        "name": definition.name,
        "path": path,
        "commit": committed.commit,
        "version": definitions::definition_version(&definition),
    });
    let proposed = wait_for_owner(store, hub_key, agent, member, &committed, &mut reply);
    Ok(Saved {
        hub: hub_key.to_owned(),
        reply,
        proposed,
    })
}

pub(crate) async fn delete(
    store: &Store,
    scope: &str,
    name: &str,
    agent: Option<AgentId>,
) -> Result<String> {
    let saved = delete_in(store, &RuleHubs::now(), scope, name, agent).await?;
    Ok(fetched(saved).await)
}

async fn delete_in(
    store: &Store,
    hubs: &RuleHubs,
    scope_text: &str,
    name: &str,
    agent: Option<AgentId>,
) -> Result<Saved> {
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
    let member = as_member(hub, &agent).await?;
    let committed = hub
        .store_commit_as(
            &[StoreChange {
                path: path.clone(),
                content: None,
            }],
            None,
            member.as_deref(),
        )
        .await?;
    let mut reply = json!({
        "hub": hub_key,
        "scope": scope.to_string(),
        "name": name,
        "path": path,
        "commit": committed.commit,
    });
    let proposed = wait_for_owner(store, hub_key, agent, member, &committed, &mut reply);
    Ok(Saved {
        hub: hub_key.to_owned(),
        reply,
        proposed,
    })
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
        let store = Store::open_in_memory().unwrap();

        let saved = apply_in(&store, &hubs, &definition_json("mine", "personal"), None)
            .await
            .unwrap();
        assert_eq!(saved.hub, embedded_hub::KEY);
        let scope = format!("workspace:{shop}");
        let saved = apply_in(&store, &hubs, &definition_json("fixer", &scope), None)
            .await
            .unwrap();
        assert_eq!(saved.hub, TEAM);

        let me = embedded.me().await.unwrap();
        let personal = format!("members/{}/definitions/mine.yaml", me.id);
        assert!(embedded.store_file(&personal).await.is_ok());
        let shared = format!("workspaces/{shop}/definitions/fixer.yaml");
        assert!(team.store_file(&shared).await.is_ok());
        assert!(embedded.store_file(&shared).await.is_err());

        let by_agent = apply_in(
            &store,
            &hubs,
            &definition_json("helper", "personal"),
            Some(AgentId("a-1".into())),
        )
        .await
        .unwrap();
        assert!(by_agent.proposed, "{}", by_agent.reply);
        assert!(by_agent.reply["approval"].is_object(), "{}", by_agent.reply);
        let waits = berth_core::host_text::plain(by_agent.reply["waits"].as_str().unwrap());
        assert!(
            waits.contains("helper") && waits.contains("approve"),
            "{waits}"
        );
        let helper = format!("members/{}/definitions/helper.yaml", me.id);
        assert!(
            embedded.store_file(&helper).await.is_err(),
            "an Agent's change reached main before its owner approved it"
        );
        assert_eq!(
            crate::channel_posts::load_pending(&store, embedded_hub::KEY)
                .unwrap()
                .len(),
            1
        );

        delete_in(&store, &hubs, &scope, "fixer", None)
            .await
            .unwrap();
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

    #[test]
    fn a_definition_whose_bundle_is_not_fetched_cannot_start_in_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let clones = Clones::at(dir.path().to_path_buf());
        let write = |path: &str, text: &str| {
            let file = clones.dir(TEAM).join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        std::fs::create_dir_all(clones.dir(TEAM).join(".git")).unwrap();
        write(
            "org/definitions/reviewer.yaml",
            "v: 1\nname: reviewer\nscope: org\nharness: codex\nsetup: review-tools\n",
        );
        write(
            "org/definitions/plain.yaml",
            "v: 1\nname: plain\nscope: org\nharness: claude\n",
        );

        let mut found = list_in(&clones, Some(TEAM));
        mark_unavailable(&clones, "p-1", &mut found);
        let names: Vec<&str> = found.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["plain", "reviewer"]);
        assert_eq!(found[0].unavailable, None);
        let reason = berth_core::host_text::plain(found[1].unavailable.as_deref().unwrap());
        assert!(reason.contains("review-tools"), "{reason}");
    }
}
