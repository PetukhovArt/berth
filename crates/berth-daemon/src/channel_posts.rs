use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Result};
use berth_core::{host_text, AgentId, ChannelEvent, EntryKind};
use berth_hub::client::HubClient;
use berth_hub::{
    Event, FactoryActor, EVENT_TAG, KIND_ANSWER, KIND_MESSAGE, KIND_REQUEST, KIND_SETTLED,
};
use rusqlite::params;

use crate::channel_requests::wake_event;
use crate::channels::{hub, hub_key, mark, own, Own};
use crate::embedded_hub;
use crate::hub_stream::HubPush;
use crate::registry::Daemon;
use crate::rule_hubs::RuleHubs;
use crate::store::Store;

pub const POST_GUIDANCE: &str = "[berth] When you need the person on this task, post to its \
Channel: `berth post --kind question <text>` (add `--option <answer>` per choice) or `berth post \
--kind approval <text>`. It does not block you: the answer arrives later as a new prompt. When \
the task is done, run `berth post --kind result <text>`. Do not post a summary each turn: berth \
posts one.";

pub fn post_guidance() -> Option<&'static str> {
    let unit_test_ignores_own_config = cfg!(test);
    (unit_test_ignores_own_config || crate::config::Config::load().channels)
        .then_some(POST_GUIDANCE)
}

pub const POST_TAG: &str = "post";
const FALLBACK_POLL: Duration = Duration::from_secs(15);
const FREE_TEXT_MAX_CHARS: usize = 4000;
const APPROVAL_OPTIONS: [&str; 2] = ["Approve", "Reject"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub channel: String,
    pub seq: i64,
    pub agent: AgentId,
    pub member: String,
    pub title: String,
    pub options: Vec<String>,
}

pub fn save_pending(store: &Store, hub_key: &str, p: &Pending) -> Result<()> {
    store.conn().execute(
        "INSERT OR REPLACE INTO channel_posts_pending
         (hub_url, channel, seq, agent_id, member, title, options) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            hub_key,
            p.channel,
            p.seq,
            p.agent.as_str(),
            p.member,
            p.title,
            serde_json::to_string(&p.options)?
        ],
    )?;
    Ok(())
}

pub fn forget_pending(store: &Store, hub_key: &str, channel: &str, seq: i64) {
    if let Err(e) = store.conn().execute(
        "DELETE FROM channel_posts_pending WHERE hub_url = ?1 AND channel = ?2 AND seq = ?3",
        params![hub_key, channel, seq],
    ) {
        tracing::warn!(channel, seq, error = %e, "forgetting a posted question failed");
    }
}

fn pending_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Pending>> {
    let options: String = r.get(5)?;
    let Ok(options) = serde_json::from_str(&options) else {
        return Ok(None);
    };
    Ok(Some(Pending {
        channel: r.get(0)?,
        seq: r.get(1)?,
        agent: AgentId(r.get(2)?),
        member: r.get(3)?,
        title: r.get(4)?,
        options,
    }))
}

const PENDING_COLUMNS: &str = "channel, seq, agent_id, member, title, options";

pub fn load_pending(store: &Store, hub_key: &str) -> Result<Vec<Pending>> {
    let conn = store.conn();
    let mut st = conn.prepare(&format!(
        "SELECT {PENDING_COLUMNS} FROM channel_posts_pending WHERE hub_url = ?1 ORDER BY seq"
    ))?;
    let rows = st.query_map(params![hub_key], pending_from_row)?;
    let mut out = Vec::new();
    for row in rows {
        out.extend(row?);
    }
    Ok(out)
}

pub fn find_pending(
    store: &Store,
    hub_key: &str,
    channel: &str,
    seq: i64,
) -> Result<Option<Pending>> {
    let conn = store.conn();
    let mut st = conn.prepare(&format!(
        "SELECT {PENDING_COLUMNS} FROM channel_posts_pending
         WHERE hub_url = ?1 AND channel = ?2 AND seq = ?3"
    ))?;
    let mut rows = st.query_map(params![hub_key, channel, seq], pending_from_row)?;
    Ok(rows.next().transpose()?.flatten())
}

pub fn entry_tags(kind: EntryKind, title: &str, options: &[String]) -> Vec<Vec<String>> {
    let post = vec![POST_TAG.to_string(), kind.as_str().to_string()];
    if !kind.asks() {
        return vec![post];
    }
    let mut tags = vec![
        vec!["request".to_string(), kind.as_str().to_string()],
        post,
        vec!["title".to_string(), title.to_string()],
    ];
    tags.extend(
        options
            .iter()
            .map(|option| vec!["option".to_string(), option.clone()]),
    );
    tags
}

pub fn entry_options(kind: EntryKind, options: Vec<String>) -> Result<Vec<String>> {
    let options: Vec<String> = options
        .into_iter()
        .map(|option| option.trim().to_string())
        .filter(|option| !option.is_empty())
        .collect();
    if !kind.asks() {
        if !options.is_empty() {
            bail!(host_text!(
                "daemon.entryOptionsNeedQuestion",
                "options belong to a question or an approval"
            ));
        }
        return Ok(options);
    }
    if options.is_empty() && kind == EntryKind::Approval {
        return Ok(APPROVAL_OPTIONS.map(String::from).to_vec());
    }
    Ok(options)
}

pub fn resolve_answer(options: &[String], content: &str) -> Option<(String, String)> {
    let content = content.trim();
    if content.is_empty() {
        return None;
    }
    if options.is_empty() {
        return (content.chars().count() <= FREE_TEXT_MAX_CHARS)
            .then(|| (content.to_string(), content.to_string()));
    }
    let number: usize = content.parse().ok().filter(|n| *n >= 1)?;
    options
        .get(number - 1)
        .map(|option| (number.to_string(), option.clone()))
}

fn rule_decision(channel: &str, options: &[String], token: &str) -> bool {
    channel == crate::hub_rules::RULES_CHANNEL
        && options == APPROVAL_OPTIONS
        && matches!(token, "allow" | "deny")
}

fn owner_reply(events: &[Event], seq: i64, owner: &str, options: &[String]) -> Option<Reply> {
    let seq = seq.to_string();
    events
        .iter()
        .filter(|e| {
            e.kind == KIND_ANSWER
                && e.author == owner
                && e.tags
                    .iter()
                    .any(|t| t.len() == 2 && t[0] == EVENT_TAG && t[1] == seq)
        })
        .find_map(|e| {
            if rule_decision(&e.channel, options, &e.content) {
                return Some(Reply {
                    token: e.content.clone(),
                    text: e.content.clone(),
                    by: e.author_name.clone(),
                });
            }
            resolve_answer(options, &e.content).map(|(token, text)| Reply {
                token,
                text,
                by: e.author_name.clone(),
            })
        })
}

#[derive(Debug, PartialEq, Eq)]
pub struct Reply {
    pub token: String,
    pub text: String,
    pub by: String,
}

async fn waiting_reply(hub: &HubClient, owner: &str, p: &Pending) -> Option<Reply> {
    let events = hub.read(&p.channel, p.seq, Some(&p.member)).await.ok()?;
    owner_reply(&events, p.seq, owner, &p.options)
}

async fn open_cards(hub: &HubClient, owner: &str) -> Vec<Pending> {
    let Ok(items) = hub.work_items().await else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| item.card)
        .filter(|card| !card.channel.is_empty())
        .map(|card| Pending {
            channel: card.channel,
            seq: card.seq,
            agent: AgentId(String::new()),
            member: owner.to_owned(),
            title: String::new(),
            options: Vec::new(),
        })
        .collect()
}

fn asker_alive(store: &Store, agent: &AgentId) -> bool {
    store
        .get_agent(agent)
        .ok()
        .flatten()
        .is_some_and(|agent| !agent.archived && !agent.is_ended())
}

fn open_request(events: &[Event], p: &Pending, owner: &str) -> Option<Event> {
    if owner_reply(events, p.seq, owner, &p.options).is_some() {
        return None;
    }
    events.iter().find(|e| e.seq == p.seq).cloned()
}

pub const HUB_MARK_TAG: &str = "hub";

pub(crate) fn asking_keys_team_first(hubs: &RuleHubs) -> Vec<&str> {
    let mut keys: Vec<&str> = hubs.team_key().into_iter().collect();
    keys.push(embedded_hub::KEY);
    keys
}

pub(crate) fn asking_hubs_team_first(hubs: &RuleHubs) -> Vec<(&str, &HubClient)> {
    let mut asking = Vec::new();
    if let Some(Ok(team)) = hubs.team() {
        asking.push(team);
    }
    if let Ok(embedded) = hubs.embedded() {
        asking.push((embedded_hub::KEY, embedded));
    }
    asking
}

fn hub_mark(hubs: &RuleHubs, key: &str) -> Option<&'static str> {
    hubs.team_key()?;
    Some(if key == embedded_hub::KEY {
        crate::hub_rules::HUB_PERSONAL
    } else {
        crate::hub_rules::HUB_TEAM
    })
}

pub async fn open_questions(store: &Store) -> Result<Vec<ChannelEvent>> {
    open_questions_in(store, &RuleHubs::now()).await
}

pub(crate) async fn open_questions_in(store: &Store, hubs: &RuleHubs) -> Result<Vec<ChannelEvent>> {
    let mut out = Vec::new();
    for (key, hub) in asking_hubs_team_first(hubs) {
        let mut pending: Vec<Pending> = load_pending(store, key)?
            .into_iter()
            .filter(|p| asker_alive(store, &p.agent))
            .collect();
        let owner = match hub.me().await {
            Ok(me) => me.id,
            Err(e) => {
                tracing::debug!(hub = %key, error = %format!("{e:#}"), "reading the open questions failed");
                continue;
            }
        };
        let askers = pending
            .iter()
            .map(|p| (p.member.clone(), p.agent.clone()))
            .collect();
        pending.extend(open_cards(hub, &owner).await);
        let own = Own::new(owner.clone(), askers);
        let marked = hub_mark(hubs, key);
        for p in &pending {
            let as_agent = (!p.agent.as_str().is_empty()).then_some(p.member.as_str());
            let Ok(events) = hub.read(&p.channel, p.seq - 1, as_agent).await else {
                continue;
            };
            if let Some(event) = open_request(&events, p, &owner) {
                let mut event = mark(event, &own)?;
                if let Some(hub_name) = marked {
                    event
                        .tags
                        .push(vec![HUB_MARK_TAG.to_owned(), hub_name.to_owned()]);
                }
                out.push(event);
            }
        }
    }
    Ok(out)
}

pub async fn reply_to(p: &Pending) -> Result<Option<Reply>> {
    let hub = hub()?;
    let owner = hub.me().await?.id;
    Ok(waiting_reply(&hub, &owner, p).await)
}

fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .collect()
}

pub fn answer_prompt(title: &str, answer: &str) -> String {
    format!("Answer to \"{}\": {}", plain(title), plain(answer))
}

pub async fn answer_posted(
    store: &Store,
    channel: &str,
    request: i64,
    answer: &str,
) -> Result<Option<ChannelEvent>> {
    answer_posted_in(store, &RuleHubs::now(), channel, request, answer).await
}

pub(crate) async fn answer_posted_in(
    store: &Store,
    hubs: &RuleHubs,
    channel: &str,
    request: i64,
    answer: &str,
) -> Result<Option<ChannelEvent>> {
    let mut held = None;
    for (key, hub) in asking_hubs_team_first(hubs) {
        if let Some(pending) = find_pending(store, key, channel, request)? {
            held = Some((hub, pending));
            break;
        }
    }
    if held.is_none() {
        for (_, hub) in asking_hubs_team_first(hubs) {
            let Ok(me) = hub.me().await else { continue };
            let card = open_cards(hub, &me.id)
                .await
                .into_iter()
                .find(|card| card.channel == channel && card.seq == request);
            if let Some(card) = card {
                held = Some((hub, card));
                break;
            }
        }
    }
    let Some((hub, pending)) = held else {
        return Ok(None);
    };
    if resolve_answer(&pending.options, answer).is_none() {
        bail!(if pending.options.is_empty() {
            host_text!("daemon.answerEmpty", "write the answer")
        } else {
            host_text!(
                "daemon.answerNotAnOption",
                "answer with the number of one of the options"
            )
        });
    }
    let event = hub
        .publish(
            channel,
            KIND_ANSWER,
            answer.trim(),
            &[vec![EVENT_TAG.to_string(), request.to_string()]],
            None,
        )
        .await?;
    let me = event.author.clone();
    Ok(Some(mark(event, &Own::new(me, HashMap::new()))?))
}

pub(crate) async fn publish_settled(hub: &HubClient, p: &Pending, reply: &Reply, content: &str) {
    let tags = vec![
        vec![EVENT_TAG.to_string(), p.seq.to_string()],
        vec!["answer".to_string(), reply.token.clone()],
        vec!["by".to_string(), reply.by.clone()],
    ];
    if let Err(e) = hub
        .publish(&p.channel, KIND_SETTLED, content, &tags, Some(&p.member))
        .await
    {
        tracing::warn!(channel = %p.channel, error = %e, "settling a posted question failed");
    }
}

impl Daemon {
    pub async fn post_entry(
        &self,
        channel: Option<String>,
        kind: EntryKind,
        content: String,
        options: Vec<String>,
        agent: Option<AgentId>,
    ) -> Result<ChannelEvent> {
        let content = content.trim().to_string();
        if content.is_empty() {
            bail!(host_text!("daemon.entryEmpty", "the post is empty"));
        }
        let options = entry_options(kind, options)?;
        if kind.asks() && agent.is_none() {
            bail!(host_text!(
                "daemon.entryNeedsSession",
                "a question or an approval is asked from inside a session, so the answer has somewhere to go"
            ));
        }
        let key = match (channel, &agent) {
            (Some(key), _) => key,
            (None, Some(agent)) => self.agent_channel_key(agent)?,
            (None, None) => bail!(host_text!(
                "daemon.entryNeedsChannel",
                "name a channel with --channel, or run this inside a session"
            )),
        };
        let hub = hub()?;
        let member = match &agent {
            Some(agent) => {
                hub.create_channel(&key).await?;
                Some(hub.agent(agent.as_str()).await?)
            }
            None => None,
        };
        let tags = entry_tags(kind, &content, &options);
        let wire_kind = if kind.asks() {
            KIND_REQUEST
        } else {
            KIND_MESSAGE
        };
        let event = hub
            .publish(&key, wire_kind, &content, &tags, member.as_deref())
            .await?;
        if let Some(agent) = &agent {
            crate::turn_summary::note_post(agent);
        }
        if let (true, Some(agent), Some(member)) = (kind.asks(), agent, member) {
            let pending = Pending {
                channel: key,
                seq: event.seq,
                agent,
                member,
                title: content,
                options,
            };
            if let Err(e) = save_pending(&self.store, &hub_key(), &pending) {
                tracing::warn!(error = %e, "saving a posted question failed");
            }
        }
        mark(event, &own(&self.store, &hub).await)
    }

    pub(crate) async fn settle_posted(
        self: &Arc<Self>,
        hub: &HubClient,
        owner: &str,
        key: &str,
        p: Pending,
    ) {
        if !asker_alive(&self.store, &p.agent) {
            forget_pending(&self.store, key, &p.channel, p.seq);
            return;
        }
        let Some(reply) = waiting_reply(hub, owner, &p).await else {
            return;
        };
        if rule_decision(&p.channel, &p.options, &reply.token) {
            forget_pending(&self.store, key, &p.channel, p.seq);
            let content = format!("{} answered the rule request", reply.by);
            publish_settled(hub, &p, &reply, &content).await;
            return;
        }
        match self.settle_proposal(hub, key, &p, &reply).await {
            Ok(true) => return,
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(channel = %p.channel, error = %e, "settling a proposed card answer failed");
                return;
            }
        }
        if let Err(e) = self
            .deliver_prompt(&p.agent, &answer_prompt(&p.title, &reply.text))
            .await
        {
            tracing::warn!(agent = %p.agent.0, error = %e, "typing the answer from the channel failed");
            return;
        }
        self.note_answer(&p.agent, FactoryActor::Owner);
        forget_pending(&self.store, key, &p.channel, p.seq);
        let content = format!("{} answered from the Channel", reply.by);
        publish_settled(hub, &p, &reply, &content).await;
    }

    async fn posts_pass(self: &Arc<Self>) {
        let hubs = RuleHubs::now();
        for (key, hub) in asking_hubs_team_first(&hubs) {
            let pending = match load_pending(&self.store, key) {
                Ok(pending) => pending,
                Err(e) => {
                    tracing::warn!(error = %e, "reading posted questions failed");
                    return;
                }
            };
            if pending.is_empty() {
                continue;
            }
            let Ok(me) = hub.me().await else { continue };
            for p in pending {
                self.settle_posted(hub, &me.id, key, p).await;
            }
        }
    }

    pub(crate) async fn run_channel_posts(self: Arc<Self>, push: Arc<HubPush>) {
        let mut events = self.events.subscribe();
        let mut live = push.watch_live();
        loop {
            self.posts_pass().await;
            let streamed = *live.borrow_and_update();
            let fallback = async move {
                if streamed {
                    std::future::pending::<()>().await
                } else {
                    tokio::time::sleep(FALLBACK_POLL).await
                }
            };
            tokio::select! {
                _ = self.shutdown.cancelled() => break,
                _ = fallback => {}
                _ = live.changed() => {}
                woke = wake_event(&mut events) => if !woke { break },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_summary_and_a_result_are_plain_messages_tagged_with_their_kind() {
        assert_eq!(
            entry_tags(EntryKind::Summary, "done", &[]),
            [vec!["post", "summary"]]
        );
        assert_eq!(
            entry_tags(EntryKind::Result, "done", &[]),
            [vec!["post", "result"]]
        );
    }

    #[test]
    fn a_question_is_a_request_carrying_its_title_and_options() {
        assert_eq!(
            entry_tags(EntryKind::Question, "Which?", &options(&["A", "B"])),
            [
                vec!["request", "question"],
                vec!["post", "question"],
                vec!["title", "Which?"],
                vec!["option", "A"],
                vec!["option", "B"],
            ]
        );
    }

    #[test]
    fn an_approval_without_options_gets_approve_and_reject() {
        assert_eq!(
            entry_options(EntryKind::Approval, vec![]).unwrap(),
            ["Approve", "Reject"]
        );
        assert_eq!(
            entry_options(EntryKind::Question, vec![" ".into()]).unwrap(),
            Vec::<String>::new()
        );
        assert!(entry_options(EntryKind::Summary, options(&["A"])).is_err());
    }

    #[test]
    fn an_answer_is_an_option_number_or_free_text_when_there_are_no_options() {
        let two = options(&["Half up", "Half even"]);
        assert_eq!(
            resolve_answer(&two, " 2 "),
            Some(("2".into(), "Half even".into()))
        );
        assert_eq!(resolve_answer(&two, "3"), None);
        assert_eq!(resolve_answer(&two, "half up"), None);
        assert_eq!(
            resolve_answer(&[], "use bankers rounding"),
            Some(("use bankers rounding".into(), "use bankers rounding".into()))
        );
        assert_eq!(resolve_answer(&[], "  "), None);
    }

    #[test]
    fn the_prompt_typed_into_the_session_names_the_question() {
        assert_eq!(
            answer_prompt("Which rounding?", "Half even"),
            "Answer to \"Which rounding?\": Half even"
        );
        assert_eq!(
            answer_prompt("Q", "a\u{1b}[31mb"),
            "Answer to \"Q\": a[31mb"
        );
    }

    #[test]
    fn a_posted_question_survives_a_restart_until_it_is_settled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("berth.db");
        let pending = Pending {
            channel: "PROJ-1".into(),
            seq: 7,
            agent: AgentId("agent-1".into()),
            member: "a-1".into(),
            title: "Which?".into(),
            options: options(&["A", "B"]),
        };
        {
            let store = Store::open(&path).unwrap();
            save_pending(&store, "embedded", &pending).unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert!(load_pending(&store, "https://other.example")
            .unwrap()
            .is_empty());
        assert_eq!(
            load_pending(&store, "embedded").unwrap(),
            std::slice::from_ref(&pending)
        );
        assert_eq!(
            find_pending(&store, "embedded", "PROJ-1", 7).unwrap(),
            Some(pending)
        );
        forget_pending(&store, "embedded", "PROJ-1", 7);
        assert!(load_pending(&store, "embedded").unwrap().is_empty());
    }
}
