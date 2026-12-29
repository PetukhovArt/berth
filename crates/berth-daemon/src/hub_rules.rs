use anyhow::{anyhow, bail, Context, Result};
use berth_core::rules::{Rule, Scope, SourceSpec};
use berth_core::{host_text, AgentId, ServerEvent};
use berth_hub::client::HubClient;
use berth_hub::FactoryActor;
use berth_hub::{BERTH_VERSION, CAPABILITY_RULE_EDIT, EVENT_TAG, KIND_ANSWER};
use serde_json::{json, Value};

use crate::channel_posts::{save_pending, Pending};
use crate::config::Config;
use crate::embedded_hub;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

pub(crate) const HUB_PERSONAL: &str = "personal";
pub(crate) const HUB_TEAM: &str = "team";
pub(crate) const RULES_CHANNEL: &str = "rules";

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

pub(crate) async fn retry_work_item(key: &str, by: FactoryActor) -> Result<String> {
    personal_then_team_hub(|hub| async move { hub.retry_work_item(key, by).await }).await
}

pub(crate) async fn decide_work_item(key: &str, text: &str, by: FactoryActor) -> Result<String> {
    personal_then_team_hub(|hub| async move { hub.decide_work_item(key, text, by).await }).await
}

pub(crate) async fn personal_then_team_hub<F, Fut>(call: F) -> Result<String>
where
    F: Fn(HubClient) -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
{
    let hubs = RuleHubs::now();
    let personal = match hubs.embedded() {
        Ok(hub) => call(hub.clone()).await,
        Err(e) => Err(e),
    };
    let reply = match (personal, hubs.team()) {
        (Ok(reply), _) => reply,
        (Err(e), None) => return Err(e),
        (Err(_), Some(team)) => call(team?.1.clone()).await?,
    };
    Ok(reply.to_string())
}

pub(crate) async fn delete(store: &Store, id: &str) -> Result<String> {
    delete_in(store, &RuleHubs::now(), id).await
}

async fn delete_in(store: &Store, hubs: &RuleHubs, id: &str) -> Result<String> {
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
    crate::trigger_rules::forget_rule(store, id)?;
    Ok(json!({ "id": id }).to_string())
}

pub(crate) fn check(rule_json: &str) -> Result<String> {
    Ok(serde_json::to_string(&berth_core::rules::check(rule_json))?)
}

pub(crate) fn named<'a>(hubs: &'a RuleHubs, hub: &str) -> Result<(&'a str, &'a HubClient)> {
    match hub {
        HUB_PERSONAL => Ok((embedded_hub::KEY, hubs.embedded()?)),
        HUB_TEAM => hubs.team().ok_or_else(|| {
            anyhow!(host_text!(
                "daemon.ruleNeedsTeamHub",
                "no team hub is set: sign in to one with `berth hub` first"
            ))
        })?,
        other => Err(anyhow!(host_text!(
            "daemon.ruleHubUnknown",
            "no rule hub `{hub}`: name `personal` or `team`",
            hub = other
        ))),
    }
}

async fn require_edit(hub_key: &str, hub: &HubClient) -> Result<()> {
    let found = hub.hub_version().await?;
    if found.capabilities.iter().any(|c| c == CAPABILITY_RULE_EDIT) {
        return Ok(());
    }
    bail!(host_text!(
        "daemon.ruleHubTooOld",
        "the hub {hub} runs berth {version}, which cannot edit rules: update it to berth {ours} or newer",
        hub = hub_key,
        version = found.version,
        ours = BERTH_VERSION
    ))
}

fn is_webhook(ast: &Value) -> bool {
    serde_json::from_value::<Rule>(ast.clone())
        .is_ok_and(|rule| matches!(rule.trigger.source, SourceSpec::Webhook(_)))
}

pub(crate) async fn publish(
    store: &Store,
    hub: &str,
    id: Option<&str>,
    base: Option<&str>,
    rule_json: &str,
) -> Result<String> {
    publish_in(store, &RuleHubs::now(), hub, id, base, rule_json).await
}

async fn publish_in(
    store: &Store,
    hubs: &RuleHubs,
    hub_name: &str,
    id: Option<&str>,
    base: Option<&str>,
    rule_json: &str,
) -> Result<String> {
    let ast: Value = serde_json::from_str(rule_json).context("the rule is not JSON")?;
    let (hub_key, hub) = named(hubs, hub_name)?;
    let webhook = is_webhook(&ast);
    if webhook && hub_name != HUB_PERSONAL {
        bail!(host_text!(
            "daemon.webhookRulePersonal",
            "a webhook rule is personal: its calls reach only the hub on this machine"
        ));
    }
    require_edit(hub_key, hub).await?;
    let published = match id {
        Some(id) => hub.publish_rule_edit(&ast, id, base).await?,
        None => hub.publish_rule(&ast).await?,
    };
    let mut reply = serde_json::to_value(&published)?;
    if webhook {
        if let Some(minted) = crate::trigger_rules::mint_hook(store, &published.rule.id)? {
            let config = Config::load();
            reply["hook"] = json!({
                "path": format!("/hooks/{}", minted.trigger),
                "port": config.webhook_port,
                "secret": minted.secret,
                "listening": config.webhooks,
            });
        }
    }
    Ok(reply.to_string())
}

pub(crate) async fn set_status(hub: &str, id: &str, enabled: bool) -> Result<String> {
    set_status_in(&RuleHubs::now(), hub, id, enabled).await
}

async fn set_status_in(hubs: &RuleHubs, hub_name: &str, id: &str, enabled: bool) -> Result<String> {
    let (hub_key, hub) = named(hubs, hub_name)?;
    require_edit(hub_key, hub).await?;
    Ok(serde_json::to_string(
        &hub.set_rule_status(id, enabled).await?,
    )?)
}

pub(crate) async fn answer_approval(hub: &str, rule: &str, allow: bool) -> Result<String> {
    answer_approval_in(&RuleHubs::now(), hub, rule, allow).await
}

async fn answer_approval_in(
    hubs: &RuleHubs,
    hub_name: &str,
    rule: &str,
    allow: bool,
) -> Result<String> {
    let (_, hub) = named(hubs, hub_name)?;
    let waiting = hub
        .rule_canvas()
        .await?
        .rules
        .into_iter()
        .find(|canvas| canvas.rule.id == rule)
        .and_then(|canvas| canvas.waiting)
        .ok_or_else(|| {
            anyhow!(host_text!(
                "daemon.ruleNotWaiting",
                "no version of rule {rule} waits for approval",
                rule = rule
            ))
        })?;
    let answer = if allow { "allow" } else { "deny" };
    let refers = vec![vec![EVENT_TAG.to_owned(), waiting.seq.to_string()]];
    let posted = hub
        .publish(&waiting.channel, KIND_ANSWER, answer, &refers, None)
        .await?;
    Ok(json!({
        "rule": rule,
        "version": waiting.version,
        "allow": allow,
        "seq": posted.seq,
    })
    .to_string())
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
    use berth_core::rules::{
        parse_rule, Reaction, SendPrompt, Span, Step, Target, Template, Trigger, WebhookSource,
        MIN_INTERVAL_FLOOR_SECS, RULE_VERSION,
    };
    use berth_hub::{Hub, OrgChange};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::channel_posts::{answer_posted_in, load_pending, open_questions_in};
    use crate::registry::tests::{seed_agent, seed_projects, seed_worktree, test_daemon};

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
        delete_in(&store, &hubs, &id).await.unwrap();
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

    #[tokio::test]
    async fn an_agents_personal_rule_waits_in_the_inbox_and_is_answered_on_this_machines_hub_while_a_team_hub_is_set(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let (_embedded_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let (_team_hub, team) = test_hub(dir.path(), "team").await;
        let hubs = hubs(&embedded, &team);
        let daemon = test_daemon();
        seed_projects(&daemon, &["p"]);
        seed_worktree(&daemon, "p", "w", "/tmp", true);
        seed_agent(&daemon, "a-1", "w", None);
        let store = &daemon.store;
        let agent = AgentId("a-1".into());

        let published = apply_in(
            store,
            &hubs,
            &mention_rule("mine", "personal"),
            Some(agent.clone()),
        )
        .await
        .unwrap();
        let published: Value = serde_json::from_str(&published).unwrap();
        let rule = published["rule"]["id"].as_str().unwrap().to_owned();
        let asked = load_pending(store, embedded_hub::KEY).unwrap();
        assert_eq!(asked.len(), 1, "{published}");
        assert!(load_pending(store, TEAM).unwrap().is_empty());
        let asked = &asked[0];

        let open = open_questions_in(store, &hubs).await.unwrap();
        let listed: Vec<(&str, i64)> = open.iter().map(|e| (e.channel.as_str(), e.seq)).collect();
        assert_eq!(listed, [(asked.channel.as_str(), asked.seq)]);
        assert_eq!(open[0].author_agent, Some(agent.clone()));
        let personal = vec!["hub".to_owned(), HUB_PERSONAL.to_owned()];
        assert!(open[0].tags.contains(&personal), "{:?}", open[0].tags);
        let alone = RuleHubs {
            embedded: Ok(embedded.clone()),
            team: None,
        };
        let alone = open_questions_in(store, &alone).await.unwrap();
        assert_eq!(alone.len(), 1);
        assert!(!alone[0].tags.iter().any(|t| t[0] == "hub"));

        let answered = answer_posted_in(store, &hubs, &asked.channel, asked.seq, "1")
            .await
            .unwrap()
            .expect("the answer did not find the request held for the embedded hub");
        assert!(answered.from_me);
        assert!(
            open_questions_in(store, &hubs).await.unwrap().is_empty(),
            "an answered request stayed in the Inbox"
        );

        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let rules = embedded.rules().await.unwrap();
            let status = rules.iter().find(|r| r.id == rule).unwrap().status.clone();
            if status == "live" {
                break;
            }
            assert!(
                std::time::Instant::now() < until,
                "the embedded hub never took the answer: the rule is {status}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert!(team.rules().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn factory_answers_close_rule_requests_in_the_inbox_and_pending_store() {
        let dir = tempfile::tempdir().unwrap();
        let (_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let hubs = RuleHubs {
            embedded: Ok(embedded.clone()),
            team: None,
        };
        let daemon = test_daemon();
        seed_projects(&daemon, &["p"]);
        seed_worktree(&daemon, "p", "w", "/tmp", true);
        seed_agent(&daemon, "a-1", "w", None);
        let store = &daemon.store;
        let owner = embedded.me().await.unwrap().id;
        for (name, allow) in [("accepted", true), ("rejected", false)] {
            let published = apply_in(
                store,
                &hubs,
                &mention_rule(name, "personal"),
                Some(AgentId("a-1".into())),
            )
            .await
            .unwrap();
            let published: Value = serde_json::from_str(&published).unwrap();
            let rule = published["rule"]["id"].as_str().unwrap();
            assert_eq!(open_questions_in(store, &hubs).await.unwrap().len(), 1);
            answer_approval_in(&hubs, HUB_PERSONAL, rule, allow)
                .await
                .unwrap();
            assert!(open_questions_in(store, &hubs).await.unwrap().is_empty());
            let pending = load_pending(store, embedded_hub::KEY)
                .unwrap()
                .pop()
                .unwrap();
            daemon
                .settle_posted(&embedded, &owner, embedded_hub::KEY, pending)
                .await;
            assert!(load_pending(store, embedded_hub::KEY).unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn an_open_card_of_a_work_item_is_in_the_inbox_and_takes_a_free_text_answer() {
        let dir = tempfile::tempdir().unwrap();
        let (_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let hubs = RuleHubs {
            embedded: Ok(embedded.clone()),
            team: None,
        };
        let store = Store::open_in_memory().unwrap();
        let key = "org/app#7";
        embedded.create_channel(key).await.unwrap();
        let owner = embedded.me().await.unwrap().id;
        let db = rusqlite::Connection::open(dir.path().join("embedded.db")).unwrap();
        let tags = json!([["request", "question"]]).to_string();
        db.execute(
            "INSERT INTO events (kind, author, channel, tags, content, created_at)
             VALUES (?1, ?2, ?3, ?4, 'Plan for org/app#7', 0)",
            rusqlite::params![berth_hub::KIND_REQUEST, owner, key, tags],
        )
        .unwrap();
        let seq = db.last_insert_rowid();
        db.execute(
            "INSERT INTO work_items (key, created_at) VALUES (?1, 0)",
            [key],
        )
        .unwrap();
        db.execute(
            "INSERT INTO work_item_cards
             (work_item, seq, channel, owner, run, report, text, status, created_at)
             VALUES (?1, ?2, ?1, ?3, 'r', '{}', 'Plan', 'open', 0)",
            rusqlite::params![key, seq, owner],
        )
        .unwrap();

        let open = open_questions_in(&store, &hubs).await.unwrap();
        let listed: Vec<(&str, i64)> = open.iter().map(|e| (e.channel.as_str(), e.seq)).collect();
        assert_eq!(listed, [(key, seq)]);

        let answered = answer_posted_in(&store, &hubs, key, seq, "approve\nQ1: B")
            .await
            .unwrap()
            .expect("the answer did not find the open card");
        assert_eq!(answered.content, "approve\nQ1: B");
        assert!(
            open_questions_in(&store, &hubs).await.unwrap().is_empty(),
            "an answered card stayed in the Inbox"
        );
    }

    fn webhook_rule(name: &str) -> String {
        let rule = Rule {
            v: RULE_VERSION,
            name: name.into(),
            note: None,
            scope: Scope::Personal,
            trigger: Trigger {
                on: "webhook.called".into(),
                source: SourceSpec::Webhook(WebhookSource {}),
                filter: None,
                min_interval: Some(Span {
                    secs: MIN_INTERVAL_FLOOR_SECS,
                }),
                work_item: None,
                note: None,
            },
            reaction: Reaction {
                steps: vec![Step::SendPrompt(SendPrompt {
                    id: None,
                    note: None,
                    to: Target::Agent("a".into()),
                    text: Template("go".into()),
                })],
                on_error: Default::default(),
                on_restart: Default::default(),
                concurrency: Default::default(),
            },
        };
        serde_json::to_string(&rule).unwrap()
    }

    #[tokio::test]
    async fn a_webhook_rule_published_from_the_canvas_gets_a_hook_that_starts_a_run() {
        let dir = tempfile::tempdir().unwrap();
        let (_embedded_hub, embedded) = test_hub(dir.path(), "embedded").await;
        let store = Store::open_in_memory().unwrap();
        let alone = RuleHubs {
            embedded: Ok(embedded.clone()),
            team: None,
        };
        let rule = webhook_rule("on call");

        let reply = publish_in(&store, &alone, HUB_PERSONAL, None, None, &rule)
            .await
            .unwrap();
        let reply: Value = serde_json::from_str(&reply).unwrap();
        let id = reply["rule"]["id"].as_str().unwrap().to_owned();
        let path = reply["hook"]["path"].as_str().unwrap();
        let trigger = path.strip_prefix("/hooks/").unwrap().to_owned();
        let secret = reply["hook"]["secret"].as_str().unwrap().to_owned();
        assert_eq!(
            crate::trigger_rules::hook(&store, &trigger).unwrap(),
            Some((id.clone(), secret)),
            "the webhook listener does not know the hook"
        );

        let again = publish_in(&store, &alone, HUB_PERSONAL, Some(&id), None, &rule)
            .await
            .unwrap();
        let again: Value = serde_json::from_str(&again).unwrap();
        assert!(
            again["hook"].is_null(),
            "an edit minted a second hook: {again}"
        );

        let called = crate::trigger_rules::webhook_event(
            &id,
            &trigger,
            Some("d1"),
            crate::triggers::now_ms(),
        );
        crate::rule_outbox::queue(&store, &called).unwrap();
        crate::rule_outbox::flush(&store, embedded_hub::KEY, &embedded).await;
        assert_eq!(embedded.rule_dispatch().await.unwrap().len(), 1);

        delete_in(&store, &alone, &id).await.unwrap();
        assert!(
            crate::trigger_rules::hook(&store, &trigger)
                .unwrap()
                .is_none(),
            "the hook of a deleted rule still takes calls"
        );
    }

    async fn hub_without_rule_edit() -> String {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let body = json!({
            "protocol": berth_hub::HUB_PROTOCOL,
            "version": "0.40.0",
            "accepts": [berth_hub::HUB_PROTOCOL],
            "capabilities": [berth_hub::CAPABILITY_RULES],
        })
        .to_string();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let body = body.clone();
                tokio::spawn(async move {
                    let mut request = [0u8; 4096];
                    let _ = socket.read(&mut request).await;
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(reply.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn an_edit_for_a_team_hub_without_rule_edit_is_refused_and_names_the_hub() {
        let old = hub_without_rule_edit().await;
        let hubs = RuleHubs {
            embedded: Err(anyhow!("no hub on this machine in this test")),
            team: Some((TEAM.to_owned(), HubClient::new(&old, "token"))),
        };
        let store = Store::open_in_memory().unwrap();
        let rule = mention_rule("ours", "workspace:w-1");

        let refused = publish_in(&store, &hubs, HUB_TEAM, Some("r-1"), Some("v-1"), &rule)
            .await
            .unwrap_err();
        let said = berth_core::host_text::plain(&format!("{refused:#}"));
        assert!(said.contains(TEAM) && said.contains("update"), "{said}");

        let refused = set_status_in(&hubs, HUB_TEAM, "r-1", false)
            .await
            .unwrap_err();
        let said = berth_core::host_text::plain(&format!("{refused:#}"));
        assert!(said.contains(TEAM), "{said}");
    }
}
