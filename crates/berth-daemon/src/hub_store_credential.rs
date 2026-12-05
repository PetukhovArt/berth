use std::path::Path;

use anyhow::Result;
use berth_core::AgentId;
use berth_hub::client::HubClient;
use serde::Serialize;

use crate::config::Config;
use crate::embedded_hub;
use crate::hub_store_clone::embedded_repository;
use crate::rule_hubs::RuleHubs;

const STORE_PATH: &str = "store/org.git";
const PERSON_USER: &str = "berth";
const AGENT_USER: &str = "agent:";

#[derive(Serialize)]
struct CloneSource {
    hub: String,
    url: String,
    ca: Option<String>,
}

#[derive(Serialize)]
struct Credential {
    hub: String,
    username: String,
    password: String,
}

fn store_url(client: &HubClient) -> String {
    format!("{}/{STORE_PATH}", client.url_with_port())
}

fn origin(url: &str) -> Option<(String, String, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "https" => "443",
        "http" => "80",
        _ => return None,
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if host.is_empty() {
        return None;
    }
    let host = host.to_ascii_lowercase();
    let has_port = host
        .rsplit_once(':')
        .is_some_and(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
    let authority = if has_port {
        host
    } else {
        format!("{host}:{default_port}")
    };
    Some((scheme, authority, path.trim_matches('/')))
}

pub(crate) fn stores() -> Result<String> {
    let team_ca = Config::load().hub_ca;
    Ok(serde_json::to_string(&stores_in(
        &RuleHubs::now(),
        &embedded_repository(),
        team_ca.as_deref(),
    ))?)
}

fn stores_in(hubs: &RuleHubs, embedded_repo: &Path, team_ca: Option<&str>) -> Vec<CloneSource> {
    let mut stores = Vec::new();
    if embedded_repo.join("HEAD").is_file() {
        stores.push(CloneSource {
            hub: embedded_hub::KEY.to_owned(),
            url: embedded_repo.display().to_string(),
            ca: None,
        });
    }
    if let Some(Ok((hub, client))) = hubs.team() {
        stores.push(CloneSource {
            hub: hub.to_owned(),
            url: store_url(client),
            ca: team_ca.map(str::to_owned),
        });
    }
    stores
}

pub(crate) async fn credential(url: &str, agent: Option<AgentId>) -> Result<String> {
    let found = credential_in(&RuleHubs::now(), url, agent.as_ref()).await?;
    Ok(serde_json::to_string(&found)?)
}

async fn credential_in(
    hubs: &RuleHubs,
    url: &str,
    agent: Option<&AgentId>,
) -> Result<Option<Credential>> {
    let Some((scheme, authority, path)) = origin(url) else {
        return Ok(None);
    };
    if !path.is_empty() && path != STORE_PATH {
        return Ok(None);
    }
    let Some(Ok((hub, client))) = hubs.team() else {
        return Ok(None);
    };
    let same_hub =
        origin(&client.url_with_port()).is_some_and(|(s, a, _)| s == scheme && a == authority);
    if !same_hub {
        return Ok(None);
    }
    let username = match agent {
        Some(agent) => format!("{AGENT_USER}{}", client.agent(agent.as_str()).await?),
        None => PERSON_USER.to_owned(),
    };
    Ok(Some(Credential {
        hub: hub.to_owned(),
        username,
        password: client.token().to_owned(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub_rules::tests::{hubs, test_hub, TEAM};

    #[tokio::test]
    async fn inside_an_agent_session_the_credential_names_the_agent_and_outside_it_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let (_embedded_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let (_team_hub, team) = test_hub(dir.path(), "team").await;
        let hubs = hubs(&embedded, &team);
        let url = store_url(&team);

        let person = credential_in(&hubs, &url, None).await.unwrap().unwrap();
        assert_eq!(person.hub, TEAM);
        assert_eq!(person.username, PERSON_USER);
        assert!(person.password == team.token());

        let agent = AgentId("a-1".into());
        let by_agent = credential_in(&hubs, &url, Some(&agent))
            .await
            .unwrap()
            .unwrap();
        let member = team.agent("a-1").await.unwrap();
        assert_eq!(by_agent.username, format!("agent:{member}"));
        assert!(by_agent.password == team.token());

        assert!(credential_in(&hubs, &store_url(&embedded), None)
            .await
            .unwrap()
            .is_none());

        let elsewhere = "https://elsewhere.example/store/org.git";
        assert!(credential_in(&hubs, elsewhere, None)
            .await
            .unwrap()
            .is_none());
        let other_path = format!("{}/other.git", team.url_with_port());
        assert!(credential_in(&hubs, &other_path, None)
            .await
            .unwrap()
            .is_none());
    }
}
