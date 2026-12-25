use crate::config::Config;
use crate::embedded_hub;
use crate::hub_session::TeamHub;
use crate::registry::Daemon;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;
use anyhow::{bail, Result};
use berth_core::{
    host_text, AgentId, ChannelEvent, ChannelOperation, ChannelPresent, ChannelScope,
    ChannelSummary, ChannelTouching,
};
use berth_hub::client::HubClient;
use berth_hub::{Event, MENTION_TAG};
use serde::{de::DeserializeOwned, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

pub(crate) fn hub() -> Result<HubClient> {
    let config = Config::load();
    match embedded_hub::team(&config) {
        Some(team) => team_client(&team, &config),
        None => embedded_hub::client(),
    }
}

pub(crate) fn team_client(team: &TeamHub, config: &Config) -> Result<HubClient> {
    let ca = config.hub_ca.as_deref().map(Path::new);
    Ok(HubClient::trusting(&team.url, &team.token, ca)?.with_channel_write_check(check_writes))
}

pub(crate) fn check_writes() -> Result<()> {
    if !Config::load().channels {
        bail!(host_text!(
            "daemon.channelsOff",
            "Channels are off in Berth settings"
        ));
    }
    Ok(())
}

pub(crate) fn hub_key() -> String {
    let config = Config::load();
    embedded_hub::team(&config).map_or_else(|| embedded_hub::KEY.to_string(), |team| team.url)
}

pub(crate) fn convert<T: Serialize, U: DeserializeOwned>(value: T) -> Result<U> {
    Ok(serde_json::from_value(serde_json::to_value(value)?)?)
}

async fn agent_member(hub: &HubClient, agent: &Option<AgentId>) -> Result<Option<String>> {
    match agent {
        Some(id) => Ok(Some(hub.agent(id.as_str()).await?)),
        None => Ok(None),
    }
}

struct HubIds {
    hub: String,
    me: String,
    agents: HashMap<AgentId, String>,
}

static HUB_IDS: Mutex<Option<HubIds>> = Mutex::new(None);

#[derive(Default)]
pub(crate) struct Own {
    me: String,
    agents: HashMap<String, AgentId>,
}

impl Own {
    pub(crate) fn new(me: String, agents: HashMap<String, AgentId>) -> Own {
        Own { me, agents }
    }
}

pub(crate) fn live_agents(store: &Store) -> Vec<AgentId> {
    live_agents_in(store, false).unwrap_or_default()
}

fn live_agents_in(store: &Store, required: bool) -> Result<Vec<AgentId>> {
    let conn = store.conn();
    let mut st = conn.prepare("SELECT id FROM agents WHERE archived = 0")?;
    let rows = st.query_map([], |r| r.get::<_, String>(0).map(AgentId))?;
    let mut agents = Vec::new();
    for row in rows {
        match row {
            Ok(id) => agents.push(id),
            Err(error) if required => return Err(error.into()),
            Err(_) => {}
        }
    }
    Ok(agents)
}

pub(crate) async fn own(store: &Store, hub: &HubClient) -> Own {
    let config = Config::load();
    let key = match embedded_hub::team(&config) {
        Some(team) => format!("{}\n{}", team.url, team.holder),
        None => embedded_hub::KEY.to_string(),
    };
    own_for(store, hub, key, None).await.unwrap_or_default()
}

async fn own_for(
    store: &Store,
    hub: &HubClient,
    key: String,
    verified_member: Option<String>,
) -> Result<Own> {
    let strict = verified_member.is_some();
    let cached = HUB_IDS
        .lock()
        .unwrap()
        .as_ref()
        .filter(|ids| ids.hub == key)
        .map(|ids| (ids.me.clone(), ids.agents.clone()));
    let (me, mut members) = match cached {
        Some(cached) => cached,
        None => (
            match verified_member {
                Some(id) => id,
                None => hub.me().await?.id,
            },
            HashMap::new(),
        ),
    };
    let local = if strict {
        live_agents_in(store, true)?
    } else {
        live_agents(store)
    };
    let mut agents = HashMap::new();
    for agent in local {
        let member = match members.get(&agent) {
            Some(member) => member.clone(),
            None => match hub.agent(agent.as_str()).await {
                Ok(member) if !member.is_empty() => {
                    members.insert(agent.clone(), member.clone());
                    member
                }
                Err(error) if strict => return Err(error),
                Ok(_) if strict => bail!("Hub returned no identity for a local Agent"),
                _ => continue,
            },
        };
        agents.insert(member, agent);
    }
    *HUB_IDS.lock().unwrap() = Some(HubIds {
        hub: key,
        me: me.clone(),
        agents: members,
    });
    Ok(Own { me, agents })
}

pub(crate) fn mark(event: Event, own: &Own) -> Result<ChannelEvent> {
    let mut marked: ChannelEvent = convert(&event)?;
    marked.from_me = !own.me.is_empty() && event.author == own.me;
    marked.author_agent = own.agents.get(&event.author).cloned();
    marked.mentioned_agents = event
        .tags
        .iter()
        .filter(|t| t.len() == 2 && t[0] == MENTION_TAG)
        .filter_map(|t| own.agents.get(&t[1]).cloned())
        .collect();
    Ok(marked)
}

pub async fn leave_channel(key: &str) -> Result<()> {
    hub()?.leave_channel(key).await
}

pub async fn delete_channel(key: &str) -> Result<()> {
    hub()?.delete_channel(key).await
}

pub async fn list_channels() -> Result<Vec<ChannelSummary>> {
    convert(hub()?.channels().await?)
}

/// The Channels of the hub on this machine while a team hub is set: they stay
/// there, and every other channel call talks to the team hub. Empty with no
/// team hub, since `list_channels` lists them then.
pub async fn list_local_channels() -> Result<Vec<ChannelSummary>> {
    if embedded_hub::team(&Config::load()).is_none() {
        return Ok(Vec::new());
    }
    convert(embedded_hub::client()?.channels().await?)
}

/// Reads a Channel of the hub on this machine. It moves the read mark there
/// only, which fires no notice, and never touches the team hub.
pub async fn read_local_channel(channel: &str, after: i64) -> Result<Vec<ChannelEvent>> {
    let hub = embedded_hub::client()?;
    let events = hub.read(channel, after, None).await?;
    let own = Own {
        me: hub.me().await.map(|me| me.id).unwrap_or_default(),
        agents: HashMap::new(),
    };
    events.into_iter().map(|e| mark(e, &own)).collect()
}

pub async fn read_channel(
    store: &Store,
    channel: &str,
    after: i64,
    agent: &Option<AgentId>,
) -> Result<Vec<ChannelEvent>> {
    let hub = hub()?;
    let events = read_from(&hub, channel, after, agent).await?;
    let own = own(store, &hub).await;
    events.into_iter().map(|e| mark(e, &own)).collect()
}

async fn read_from(
    hub: &HubClient,
    channel: &str,
    after: i64,
    agent: &Option<AgentId>,
) -> Result<Vec<Event>> {
    let member = agent_member(hub, agent).await?;
    hub.read(channel, after, member.as_deref()).await
}

pub async fn post_to_channel(
    store: &Store,
    channel: &str,
    content: &str,
    agent: &Option<AgentId>,
) -> Result<ChannelEvent> {
    let hub = hub()?;
    let event = post_to(&hub, channel, content, agent).await?;
    mark(event, &own(store, &hub).await)
}

async fn post_to(
    hub: &HubClient,
    channel: &str,
    content: &str,
    agent: &Option<AgentId>,
) -> Result<Event> {
    let member = agent_member(hub, agent).await?;
    let event = hub.post(channel, content, member.as_deref()).await?;
    if let Some(agent) = agent {
        crate::turn_summary::note_post(agent);
    }
    Ok(event)
}

pub(crate) async fn scoped_channel(
    store: &Store,
    hubs: &RuleHubs,
    scope: &ChannelScope,
    channel: &str,
    agent: &Option<AgentId>,
    operation: ChannelOperation,
) -> Result<Vec<ChannelEvent>> {
    if !scope.store.is_absolute()
        || store.conn().path().and_then(|db| Path::new(db).parent()) != Some(scope.store.as_path())
        || hubs.team_key().unwrap_or(embedded_hub::KEY) != scope.hub
    {
        bail!("Channel scope does not match the active store and Hub");
    }
    let hub = match hubs.team() {
        Some(team) => team?.1,
        None => hubs.embedded()?,
    };
    let verified_member = hub.me().await?.id;
    if verified_member.is_empty() {
        bail!("Hub returned no member identity");
    }
    let key = format!("scoped\n{}\n{}", hub.url_with_port(), verified_member);
    let own = own_for(store, hub, key, Some(verified_member)).await?;
    let events = match operation {
        ChannelOperation::Read { after } => read_from(hub, channel, after, agent).await?,
        ChannelOperation::Post { content } => vec![post_to(hub, channel, &content, agent).await?],
    };
    events.into_iter().map(|event| mark(event, &own)).collect()
}

pub async fn post_channel_note(
    store: &Store,
    channel: &str,
    content: &str,
    agent: &Option<AgentId>,
) -> Result<ChannelEvent> {
    let hub = hub()?;
    let member = agent_member(&hub, agent).await?;
    let event = hub.post_note(channel, content, member.as_deref()).await?;
    mark(event, &own(store, &hub).await)
}

pub async fn channel_touched(channel: &str) -> Result<Vec<ChannelTouching>> {
    convert(hub()?.touched(channel).await?)
}

pub async fn channel_presence(channel: &str) -> Result<Vec<ChannelPresent>> {
    convert(hub()?.presence(channel).await?)
}

pub fn issue_key_in(text: &str) -> Option<String> {
    let upper = text.to_uppercase();
    let bytes = upper.as_bytes();
    (0..bytes.len()).find_map(|start| {
        if !bytes[start].is_ascii_uppercase() {
            return None;
        }
        let word_end = start
            + 1
            + bytes[start + 1..]
                .iter()
                .take_while(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                .count();
        let digits = bytes[word_end..].strip_prefix(b"-").map_or(0, |rest| {
            rest.iter().take_while(|b| b.is_ascii_digit()).count()
        });
        (word_end > start + 1 && digits > 0)
            .then(|| upper[start..word_end + 1 + digits].to_string())
    })
}

impl Daemon {
    pub async fn open_channel(
        &self,
        key: Option<String>,
        agent: Option<AgentId>,
        shared: bool,
    ) -> Result<String> {
        let key = match (key, agent) {
            (Some(key), _) => key,
            (None, Some(agent)) => self.agent_channel_key(&agent)?,
            (None, None) => bail!("name a channel key, or run this inside a session"),
        };
        if shared {
            hub()?.create_shared_channel(&key).await?;
        } else {
            hub()?.create_channel(&key).await?;
        }
        Ok(key)
    }
}

#[cfg(test)]
mod tests {
    use super::{issue_key_in, mark, Own};
    use berth_core::AgentId;
    use berth_hub::Event;
    use std::collections::HashMap;

    #[tokio::test]
    async fn scoped_posts_and_reads_stay_on_the_granted_store_and_active_hub() {
        use super::{scoped_channel, RuleHubs, Store};
        use crate::hub_rules::tests::test_hub;
        use berth_core::{ChannelOperation, ChannelScope};

        let dir = tempfile::tempdir().unwrap();
        let other_store = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("berth.db")).unwrap();
        let (_local, local) = test_hub(dir.path(), "local").await;
        let (_team, team) = test_hub(dir.path(), "team").await;
        let key = "SAME-1";
        for client in [&local, &team] {
            client.create_channel(key).await.unwrap();
        }
        let source = ChannelScope {
            store: dir.path().to_owned(),
            hub: "embedded".into(),
        };
        let team_source = ChannelScope {
            hub: team.url_with_port(),
            ..source.clone()
        };
        let switched = RuleHubs {
            embedded: Ok(local.clone()),
            team: Some((team_source.hub.clone(), Ok(team.clone()))),
        };
        let before = RuleHubs {
            embedded: Ok(local.clone()),
            team: None,
        };
        let write = |content: &str| ChannelOperation::Post {
            content: content.into(),
        };
        let read = || ChannelOperation::Read { after: 0 };
        let wrong_store = ChannelScope {
            store: other_store.path().into(),
            ..team_source.clone()
        };
        for scope in [&source, &wrong_store] {
            for op in [read(), write("wrong destination")] {
                let err = scoped_channel(&store, &switched, scope, key, &None, op)
                    .await
                    .unwrap_err();
                assert!(err.to_string().contains("does not match"), "{err}");
            }
        }
        scoped_channel(&store, &before, &source, key, &None, write("local only"))
            .await
            .unwrap();
        scoped_channel(
            &store,
            &switched,
            &team_source,
            key,
            &None,
            write("team only"),
        )
        .await
        .unwrap();
        for (hubs, scope, client, expected) in [
            (&before, source, &local, "local only"),
            (&switched, team_source, &team, "team only"),
        ] {
            let events = scoped_channel(&store, hubs, &scope, key, &None, read())
                .await
                .unwrap();
            let own_posts: Vec<_> = events
                .iter()
                .filter(|e| e.kind == 1 && e.from_me)
                .map(|e| e.content.as_str())
                .collect();
            assert_eq!(own_posts, [expected]);
            let messages: Vec<_> = client
                .read(key, 0, None)
                .await
                .unwrap()
                .into_iter()
                .filter(|e| e.kind == 1)
                .map(|e| e.content)
                .collect();
            assert_eq!(messages, [expected]);
        }
    }

    #[tokio::test]
    async fn scoped_attribution_failure_retries_without_losing_a_page_or_posting() {
        use super::{scoped_channel, RuleHubs, Store};
        use crate::hub_rules::tests::test_hub;
        use crate::registry::tests::{seed_agent, seed_projects, seed_worktree};
        use crate::{hooks::HookEnv, registry::Daemon};
        use berth_core::{ChannelOperation, ChannelScope};
        use berth_hub::{client::HubClient, AdminChange};
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(&dir.path().join("berth.db")).unwrap());
        let daemon = Daemon::new(
            store.clone(),
            HookEnv {
                port: 0,
                token: String::new(),
            },
        );
        seed_projects(&daemon, &["p"]);
        seed_worktree(&daemon, "p", "w", "fixture", true);
        seed_agent(&daemon, "source-local", "w", None);
        let (_served, admin) = test_hub(dir.path(), "scope").await;
        let url = admin.url_with_port();
        let (member, token) = HubClient::pair(&url, "reader").await.unwrap();
        let role = |name: &str| AdminChange::SetRole {
            member: member.clone(),
            role: name.into(),
        };
        admin.admin_change(&role("member")).await.unwrap();
        let client = HubClient::new(&url, &token).unwrap();
        let channel = "ATTEST-1";
        client.create_channel(channel).await.unwrap();
        for name in ["source-local", "not-a-local-session"] {
            let author = client.agent(name).await.unwrap();
            client.post(channel, name, Some(&author)).await.unwrap();
        }
        let hubs = RuleHubs {
            embedded: Ok(client.clone()),
            team: None,
        };
        let scope = ChannelScope {
            store: dir.path().into(),
            hub: "embedded".into(),
        };
        store
            .conn()
            .execute("ALTER TABLE agents RENAME TO agents_for_retry", [])
            .unwrap();
        for op in [
            ChannelOperation::Read { after: 0 },
            ChannelOperation::Post {
                content: "must not appear".into(),
            },
        ] {
            let error = scoped_channel(&store, &hubs, &scope, channel, &None, op)
                .await
                .unwrap_err();
            assert!(error.to_string().contains("no such table"), "{error}");
        }
        store
            .conn()
            .execute("ALTER TABLE agents_for_retry RENAME TO agents", [])
            .unwrap();
        admin.admin_change(&role("guest")).await.unwrap();
        assert!(client.read(channel, 0, None).await.is_ok());
        let read = || ChannelOperation::Read { after: 0 };
        let error = scoped_channel(&store, &hubs, &scope, channel, &None, read())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("agents.join"), "{error}");
        admin.admin_change(&role("member")).await.unwrap();
        let events = scoped_channel(&store, &hubs, &scope, channel, &None, read())
            .await
            .unwrap();
        let posts: Vec<_> = events
            .iter()
            .filter(|e| e.kind == 1)
            .map(|e| {
                (
                    e.content.as_str(),
                    e.author_agent.as_ref().map(AgentId::as_str),
                )
            })
            .collect();
        assert_eq!(
            posts,
            [
                ("source-local", Some("source-local")),
                ("not-a-local-session", None)
            ]
        );
    }

    #[test]
    fn marks_this_devices_author_and_agents_by_hub_id_not_by_name() {
        let own = Own {
            me: "m-me".into(),
            agents: HashMap::from([("a-mine".to_string(), AgentId("agent-1".into()))]),
        };
        let event = |author: &str| Event {
            seq: 1,
            kind: 1,
            author: author.into(),
            author_name: "fix login".into(),
            author_kind: "agent".into(),
            channel: "PROJ-1".into(),
            tags: vec![
                vec!["p".into(), "a-mine".into()],
                vec!["p".into(), "a-theirs".into()],
            ],
            content: "@fix-login look".into(),
            created_at: 0,
        };
        let mine = mark(event("a-mine"), &own).unwrap();
        assert_eq!(mine.author_agent, Some(AgentId("agent-1".into())));
        assert_eq!(mine.mentioned_agents, vec![AgentId("agent-1".into())]);
        assert!(!mine.from_me);
        let theirs = mark(event("a-theirs"), &own).unwrap();
        assert_eq!(theirs.author_agent, None);
        assert!(mark(event("m-me"), &own).unwrap().from_me);
    }

    #[test]
    fn finds_the_issue_key_the_project_tree_would() {
        assert_eq!(
            issue_key_in("feature/proj-12-orders").as_deref(),
            Some("PROJ-12")
        );
        assert_eq!(
            issue_key_in("fix the A-1 and ABC-34").as_deref(),
            Some("ABC-34")
        );
        assert_eq!(issue_key_in("main"), None);
        assert_eq!(issue_key_in("feature/login-form"), None);
    }
}
