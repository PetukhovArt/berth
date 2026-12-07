use std::collections::{HashMap, HashSet};

use anyhow::Result;
use berth_core::rules::filter::RuleEvent;
use berth_core::rules::{
    NewAgent, Reaction, Rule, ScheduleSource, Scope, SendPrompt, SourceSpec, Span, Step, Target,
    Template, Trigger, WebhookSource, MIN_INTERVAL_FLOOR_SECS, RULE_VERSION,
};
use berth_core::watcher::Source;
use berth_core::{
    AgentId, AgentKind, PromptTrigger, TriggerId, TriggerTarget, TriggerWhen, WorktreeId,
};
use berth_hub::client::HubClient;
use berth_hub::RuleView;
use rusqlite::{params, OptionalExtension};

use crate::store::Store;
use crate::triggers::next_run;

fn rule_name(trigger: &PromptTrigger) -> String {
    format!("{} ({})", trigger.name, trigger.id.0)
}

fn rule_of(trigger: &PromptTrigger) -> Rule {
    let (on, source, min_interval) = match &trigger.when {
        TriggerWhen::At {
            run_at,
            repeat_secs,
        } => {
            let every = repeat_secs.map(|secs| Span { secs });
            let schedule = ScheduleSource {
                at_ms: Some(*run_at),
                every,
            };
            ("schedule.due", SourceSpec::Schedule(schedule), None)
        }
        TriggerWhen::Webhook => (
            "webhook.called",
            SourceSpec::Webhook(WebhookSource {}),
            Some(Span {
                secs: MIN_INTERVAL_FLOOR_SECS,
            }),
        ),
    };
    let to = match &trigger.target {
        TriggerTarget::Agent(id) => Target::Agent(id.0.clone()),
        TriggerTarget::NewAgent { worktree, kind } => Target::NewAgent(NewAgent {
            worktree: worktree.0.clone(),
            kind: Some(kind.as_str().to_owned()),
        }),
    };
    let send = SendPrompt {
        id: None,
        note: None,
        to,
        text: Template(trigger.prompt.clone()),
    };
    Rule {
        v: RULE_VERSION,
        name: rule_name(trigger),
        note: None,
        scope: Scope::Personal,
        trigger: Trigger {
            on: on.to_owned(),
            source,
            filter: None,
            min_interval,
            work_item: None,
            note: None,
        },
        reaction: Reaction {
            steps: vec![Step::SendPrompt(send)],
            on_error: Default::default(),
            on_restart: Default::default(),
            concurrency: Default::default(),
        },
    }
}

fn trigger_of(trigger: &str, view: &RuleView, now: i64) -> Option<PromptTrigger> {
    let rule: Rule = serde_json::from_value(view.ast.clone()).ok()?;
    let [Step::SendPrompt(send)] = rule.reaction.steps.as_slice() else {
        return None;
    };
    let when = match &rule.trigger.source {
        SourceSpec::Schedule(schedule) => {
            let at = schedule.at_ms?;
            let every = schedule.every.map(|every| every.secs);
            if every.is_none() && view.last_run_at.is_some() {
                return None;
            }
            TriggerWhen::At {
                run_at: next_run(at, every, now).filter(|_| at < now).unwrap_or(at),
                repeat_secs: every,
            }
        }
        SourceSpec::Webhook(_) => TriggerWhen::Webhook,
        _ => return None,
    };
    let target = match &send.to {
        Target::Agent(id) => TriggerTarget::Agent(AgentId(id.clone())),
        Target::NewAgent(new) => TriggerTarget::NewAgent {
            worktree: WorktreeId(new.worktree.clone()),
            kind: new
                .kind
                .as_deref()
                .and_then(AgentKind::parse)
                .unwrap_or_default(),
        },
        Target::AgentOnBranch(_) => return None,
    };
    let suffix = format!(" ({trigger})");
    Some(PromptTrigger {
        id: TriggerId(trigger.to_owned()),
        name: rule
            .name
            .strip_suffix(&suffix)
            .unwrap_or(&rule.name)
            .to_owned(),
        when,
        target,
        prompt: send.text.0.clone(),
        last_fired_at: view.last_run_at,
    })
}

fn mapped(store: &Store) -> Result<HashMap<String, String>> {
    let conn = store.conn();
    let mut st = conn.prepare("SELECT trigger, rule FROM trigger_rules")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn hook(store: &Store, trigger: &str) -> Result<Option<(String, String)>> {
    Ok(store
        .conn()
        .query_row(
            "SELECT rule, secret FROM trigger_rules WHERE trigger = ?1 AND secret IS NOT NULL",
            [trigger],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

pub(crate) fn webhook_event(
    rule: &str,
    trigger: &str,
    delivery: Option<&str>,
    at_ms: i64,
) -> RuleEvent {
    let delivery_id = delivery.map_or_else(|| ulid::Ulid::generate().to_string(), str::to_owned);
    RuleEvent {
        id: format!("webhook:{trigger}:{delivery_id}"),
        source: Source::new("webhook", rule),
        at_ms,
        kind: "webhook.called".into(),
        payload: serde_json::json!({ "trigger": trigger, "delivery": delivery }),
    }
}

pub(crate) async fn publish(
    store: &Store,
    hub: &HubClient,
    trigger: &PromptTrigger,
    secret: Option<&str>,
) -> Result<()> {
    let ast = serde_json::to_value(rule_of(trigger))?;
    let published = hub.publish_rule(&ast).await?;
    store.conn().execute(
        "INSERT OR REPLACE INTO trigger_rules (trigger, rule, secret) VALUES (?1, ?2, ?3)",
        params![trigger.id.0, published.rule.id, secret],
    )?;
    Ok(())
}

pub(crate) struct MintedHook {
    pub(crate) trigger: String,
    pub(crate) secret: String,
}

pub(crate) fn mint_hook(store: &Store, rule: &str) -> Result<Option<MintedHook>> {
    let conn = store.conn();
    let minted: Option<String> = conn
        .query_row(
            "SELECT trigger FROM trigger_rules WHERE rule = ?1 AND secret IS NOT NULL",
            [rule],
            |r| r.get(0),
        )
        .optional()?;
    if minted.is_some() {
        return Ok(None);
    }
    let hook = MintedHook {
        trigger: ulid::Ulid::generate().to_string(),
        secret: crate::triggers::generate_secret(),
    };
    conn.execute(
        "INSERT INTO trigger_rules (trigger, rule, secret) VALUES (?1, ?2, ?3)",
        params![hook.trigger, rule, hook.secret],
    )?;
    Ok(Some(hook))
}

pub(crate) fn forget_rule(store: &Store, rule: &str) -> Result<()> {
    let triggers: Vec<String> = {
        let conn = store.conn();
        let mut st = conn.prepare("SELECT trigger FROM trigger_rules WHERE rule = ?1")?;
        let rows = st.query_map([rule], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for trigger in triggers {
        store.delete_trigger(&TriggerId(trigger.clone()))?;
        store
            .conn()
            .execute("DELETE FROM trigger_rules WHERE trigger = ?1", [&trigger])?;
    }
    Ok(())
}

pub(crate) async fn migrate(store: &Store, hub: &HubClient) {
    let pending = mapped(store).and_then(|mapped| {
        let mut pending = Vec::new();
        for trigger in store.list_triggers()? {
            if mapped.contains_key(&trigger.id.0) {
                continue;
            }
            let secret = match trigger.when {
                TriggerWhen::Webhook => store.trigger_with_secret(&trigger.id)?.map(|(_, s)| s),
                TriggerWhen::At { .. } => None,
            };
            pending.push((trigger, secret));
        }
        Ok(pending)
    });
    let pending = match pending {
        Ok(pending) => pending,
        Err(e) => {
            tracing::warn!(error = %e, "reading the triggers to turn into rules failed");
            return;
        }
    };
    for (trigger, secret) in pending {
        match publish(store, hub, &trigger, secret.as_deref()).await {
            Ok(()) => tracing::info!(trigger = %trigger.id.0, "trigger now runs as a rule"),
            Err(e) => tracing::warn!(
                trigger = %trigger.id.0,
                error = %e,
                "trigger stays on its old path: turning it into a rule failed"
            ),
        }
    }
}

pub(crate) async fn list(store: &Store, hub: Option<HubClient>) -> Result<Vec<PromptTrigger>> {
    let mapped = mapped(store)?;
    let mut triggers: Vec<PromptTrigger> = store
        .list_triggers()?
        .into_iter()
        .filter(|t| !mapped.contains_key(&t.id.0))
        .collect();
    let views = match hub {
        Some(hub) => hub.rules().await?,
        None => Vec::new(),
    };
    let views: HashMap<&str, &RuleView> = views.iter().map(|v| (v.id.as_str(), v)).collect();
    let now = crate::triggers::now_ms();
    triggers.extend(
        mapped
            .iter()
            .filter_map(|(trigger, rule)| trigger_of(trigger, views.get(rule.as_str())?, now)),
    );
    triggers.sort_by(|a, b| a.id.0.cmp(&b.id.0));
    Ok(triggers)
}

pub(crate) async fn delete(
    store: &Store,
    hub: impl FnOnce() -> Result<HubClient>,
    id: &TriggerId,
) -> Result<bool> {
    let Some(rule) = mapped(store)?.remove(&id.0) else {
        return Ok(false);
    };
    let hub = hub()?;
    if let Err(e) = hub.delete_rule(&rule).await {
        let live: HashSet<String> = hub.rules().await?.into_iter().map(|r| r.id).collect();
        if live.contains(&rule) {
            return Err(e);
        }
    }
    store
        .conn()
        .execute("DELETE FROM trigger_rules WHERE trigger = ?1", [&id.0])?;
    store.delete_trigger(id)?;
    Ok(true)
}
