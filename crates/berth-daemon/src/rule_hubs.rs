use std::path::Path;

use anyhow::{anyhow, Result};
use berth_hub::client::HubClient;

use crate::config::Config;
use crate::embedded_hub;

pub(crate) struct RuleHubs {
    pub(crate) embedded: Result<HubClient>,
    pub(crate) team: Option<(String, Result<HubClient>)>,
}

impl RuleHubs {
    pub(crate) fn now() -> RuleHubs {
        let config = Config::load();
        let team = embedded_hub::team(&config).map(|team| {
            let ca = config.hub_ca.as_deref().map(Path::new);
            let client = HubClient::trusting(&team.url, &team.token, ca);
            (team.url, client)
        });
        RuleHubs {
            embedded: embedded_hub::client(),
            team,
        }
    }

    pub(crate) fn embedded(&self) -> Result<&HubClient> {
        self.embedded.as_ref().map_err(|e| anyhow!("{e:#}"))
    }

    pub(crate) fn team(&self) -> Option<Result<(&str, &HubClient)>> {
        self.team.as_ref().map(|(key, client)| {
            client
                .as_ref()
                .map(|client| (key.as_str(), client))
                .map_err(|e| anyhow!("{e:#}"))
        })
    }

    pub(crate) fn team_key(&self) -> Option<&str> {
        self.team.as_ref().map(|(key, _)| key.as_str())
    }

    pub(crate) fn reachable(&self) -> Vec<(&str, &HubClient)> {
        let mut hubs = Vec::new();
        if let Ok(client) = &self.embedded {
            hubs.push((embedded_hub::KEY, client));
        }
        if let Some(Ok(team)) = self.team() {
            hubs.push(team);
        }
        hubs
    }
}
