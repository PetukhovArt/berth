use std::sync::Arc;

use anyhow::{bail, Result};
use berth_core::{AgentId, EntryKind};
use berth_hub::client::HubClient;
use berth_hub::{EVENT_TAG, KIND_ANSWER, KIND_REQUEST, VIA_COORDINATOR};

use crate::channel_posts::{
    asking_hubs_team_first, entry_tags, forget_pending, publish_settled, save_pending, Pending,
    Reply,
};
use crate::registry::Daemon;
use crate::rule_hubs::RuleHubs;

const ANSWERS_TAG: &str = "answers";
const DETAIL_TAG: &str = "detail";
const TITLE: &str = "Отправить ответ на карточку?";
const OPTIONS: [&str; 2] = ["Да, отправить", "Нет"];
const CONFIRM: &str = "1";
const CONFIRMED: &str = "The owner confirmed; your answer went to the plan card.";
const DECLINED: &str = "The owner declined your proposed answer.";
const CARD_GONE: &str =
    "The owner confirmed your proposed answer, but the plan card is no longer open, so nothing was sent.";

impl Daemon {
    pub(crate) async fn propose_card_answer(
        &self,
        agent: AgentId,
        key: &str,
        answer: &str,
    ) -> Result<String> {
        let answer = answer.trim();
        if answer.is_empty() {
            bail!("write the answer to propose");
        }
        if crate::coordinator::work_item(&self.store, &agent).as_deref() != Some(key) {
            bail!("only the coordinator of `{key}` proposes an answer to its plan card");
        }
        let hubs = RuleHubs::now();
        let own_hub = crate::coordinator::hub_of(&self.store, &agent)?;
        let mut found = None;
        for (hub_key, hub) in asking_hubs_team_first(&hubs) {
            if own_hub.as_deref() != Some(hub_key) {
                continue;
            }
            let card = hub
                .work_items()
                .await
                .ok()
                .into_iter()
                .flatten()
                .find(|item| item.key == key)
                .and_then(|item| item.card)
                .filter(|card| !card.channel.is_empty());
            if let Some(card) = card {
                found = Some((hub_key, hub, card));
                break;
            }
        }
        let Some((hub_key, hub, card)) = found else {
            bail!("`{key}` has no open plan card to answer");
        };
        hub.create_channel(&card.channel).await?;
        let member = hub.agent(agent.as_str()).await?;
        let options = OPTIONS.map(String::from).to_vec();
        let mut tags = entry_tags(EntryKind::Approval, TITLE, &options);
        tags.push(vec![DETAIL_TAG.to_owned(), answer.to_owned()]);
        tags.push(vec![ANSWERS_TAG.to_owned(), card.seq.to_string()]);
        let event = hub
            .publish(&card.channel, KIND_REQUEST, answer, &tags, Some(&member))
            .await?;
        let pending = Pending {
            channel: card.channel,
            seq: event.seq,
            agent,
            member,
            title: TITLE.to_owned(),
            options,
        };
        save_pending(&self.store, hub_key, &pending)?;
        Ok(serde_json::json!({ "channel": pending.channel, "seq": event.seq }).to_string())
    }

    pub(crate) async fn settle_proposal(
        self: &Arc<Self>,
        hub: &HubClient,
        key: &str,
        p: &Pending,
        reply: &Reply,
    ) -> Result<bool> {
        if crate::coordinator::work_item(&self.store, &p.agent).is_none() {
            return Ok(false);
        }
        let events = hub.read(&p.channel, p.seq - 1, Some(&p.member)).await?;
        let Some(request) = events.iter().find(|e| e.seq == p.seq) else {
            return Ok(false);
        };
        let tag = |name: &str| {
            request
                .tags
                .iter()
                .find(|t| t.len() == 2 && t[0] == name)
                .map(|t| t[1].clone())
        };
        let (Some(card), Some(answer)) = (
            tag(ANSWERS_TAG).and_then(|seq| seq.parse::<i64>().ok()),
            tag(DETAIL_TAG),
        ) else {
            return Ok(false);
        };
        let (prompt, note) = if reply.token != CONFIRM {
            (
                DECLINED,
                format!("{} declined the proposed answer", reply.by),
            )
        } else if hub
            .work_items()
            .await?
            .iter()
            .filter_map(|item| item.card.as_ref())
            .any(|open| open.channel == p.channel && open.seq == card)
        {
            hub.publish(
                &p.channel,
                KIND_ANSWER,
                &answer,
                &[
                    vec![EVENT_TAG.to_owned(), card.to_string()],
                    VIA_COORDINATOR.map(str::to_owned).to_vec(),
                ],
                None,
            )
            .await?;
            (
                CONFIRMED,
                format!("{} confirmed; the answer went to the plan card", reply.by),
            )
        } else {
            (
                CARD_GONE,
                "The plan card is no longer open, so nothing was sent".to_owned(),
            )
        };
        forget_pending(&self.store, key, &p.channel, p.seq);
        publish_settled(hub, p, reply, &note).await;
        if let Err(e) = self.deliver_prompt(&p.agent, prompt).await {
            tracing::warn!(agent = %p.agent.0, error = %e, "telling the coordinator about its proposal failed");
        }
        Ok(true)
    }
}
