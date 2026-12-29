use std::path::Path;

use anyhow::{bail, Context, Result};
use berth_core::rules::decide::{
    advance, rule_version, run_id, Awaiting, Input, InputKind, RunState,
};
use berth_core::rules::filter::{
    filter_holds, source_matches, work_item_key, RuleEvent, WORK_ITEM_NEW,
};
use berth_core::rules::{self, Diagnostic, Rule, Step};
use berth_core::{ClientRequest, ServerEvent};
use serde_json::{json, Value};

use crate::channel::call;
use crate::client::{runtime, ONE_SHOT_REQ_ID};

fn read_rule(file: &Path) -> Result<Rule> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
    rules::parse_rule(&text).or_else(|errors| {
        for error in &errors {
            eprintln!("{}", located(file, error));
        }
        bail!(
            "{} is not a valid rule: {} problem{}",
            file.display(),
            errors.len(),
            if errors.len() == 1 { "" } else { "s" }
        )
    })
}

fn located(file: &Path, error: &Diagnostic) -> String {
    if error.line > 0 {
        format!("{}:{error}", file.display())
    } else {
        format!("{}: {error}", file.display())
    }
}

fn read_event(event: &str) -> Result<RuleEvent> {
    let text = if event.trim_start().starts_with('{') {
        event.to_owned()
    } else {
        std::fs::read_to_string(event).with_context(|| format!("cannot read {event}"))?
    };
    let value: Value = serde_json::from_str(&text).context("the Event is not JSON")?;
    RuleEvent::from_json(value).map_err(anyhow::Error::msg)
}

const DRY_RUN_STEPS: usize = 200;

pub fn run_test(file: &Path, event: &str, answer: Option<String>) -> Result<()> {
    let rule = read_rule(file)?;
    let event = read_event(event)?;
    let work_item = work_item_key(&rule.trigger, &event);
    if rule.trigger.work_item.is_some() && work_item.is_none() {
        bail!(
            "the Event does not start rule `{}`: it names no Work Item",
            rule.name
        );
    }
    let matched = source_matches(&rule.trigger, &event).and_then(|()| {
        let fresh = work_item.as_deref().map(|key| (key, WORK_ITEM_NEW));
        filter_holds(&rule.trigger, &event, fresh)
    });
    if let Err(reason) = matched {
        bail!("the Event does not start rule `{}`: {reason}", rule.name);
    }
    let version = rule_version(&rule);
    let mut state = RunState::new(
        run_id(&file.display().to_string(), &version, &event.id),
        version,
    );
    state.work_item = work_item;
    let mut next = Some(Input {
        at_ms: event.at_ms,
        kind: InputKind::Started { event },
    });
    for _ in 0..DRY_RUN_STEPS {
        let Some(input) = next.take() else { break };
        let (after, commands) = advance(&rule, &state, &input);
        println!(
            "{}",
            serde_json::to_string(&json!({ "input": input, "commands": commands }))?
        );
        state = after;
        next = stub_reply(&rule, &state, input.at_ms, answer.as_deref());
    }
    Ok(())
}

fn stub_reply(rule: &Rule, state: &RunState, now: i64, answer: Option<&str>) -> Option<Input> {
    let pending = state.pending.as_ref()?;
    if let Some((step, _)) = pending.reviews.iter().find(|(_, result)| result.is_none()) {
        return Some(Input {
            at_ms: now,
            kind: InputKind::StepDone {
                step: step.clone(),
                output: json!({"report":{"status":"blocked","summary":"Dry run: no review report"}}),
            },
        });
    }
    let step = pending.step.clone();
    let due = pending.due_at_ms.unwrap_or(now);
    let kind = match pending.awaiting {
        Awaiting::Result => InputKind::StepDone {
            step,
            output: json!({ "outcome": "done" }),
        },
        Awaiting::Timer | Awaiting::Match => {
            return Some(Input {
                at_ms: due,
                kind: InputKind::TimerDue { step },
            });
        }
        Awaiting::Answer => {
            let options = ask_options(&rule.reaction.steps, &step);
            match answer.or(options.first().map(String::as_str)) {
                Some(option) => InputKind::Answered {
                    step,
                    option: option.to_owned(),
                },
                None if pending.due_at_ms.is_some() => {
                    return Some(Input {
                        at_ms: due,
                        kind: InputKind::TimerDue { step },
                    });
                }
                None => InputKind::Answered {
                    step,
                    option: "ok".to_owned(),
                },
            }
        }
    };
    Some(Input { at_ms: now, kind })
}

fn ask_options(steps: &[Step], path: &str) -> Vec<String> {
    let mut parts = path.split('.');
    let Some(step) = parts
        .next()
        .and_then(|index| index.parse::<usize>().ok())
        .and_then(|index| steps.get(index))
    else {
        return Vec::new();
    };
    match (step, parts.next()) {
        (Step::Ask(ask), None) => ask.options.clone(),
        (Step::If(branch), Some(side)) => {
            let rest: Vec<&str> = parts.collect();
            let steps = if side == "then" {
                &branch.then
            } else {
                &branch.otherwise
            };
            ask_options(steps, &rest.join("."))
        }
        _ => Vec::new(),
    }
}

fn hub_reply(request: ClientRequest) -> Result<Value> {
    runtime()?.block_on(async {
        let ServerEvent::Hub { json, .. } = call(request).await? else {
            bail!("unexpected reply");
        };
        Ok(serde_json::from_str(&json)?)
    })
}

fn short(version: &Value) -> &str {
    let text = version.as_str().unwrap_or_default();
    &text[..text.len().min(12)]
}

pub fn run_apply(file: &Path, json: bool) -> Result<()> {
    let rule = read_rule(file)?;
    let published = publish_value(&rule)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": true, "result": published }))?
        );
    } else {
        print_published(&rule, &published);
    }
    Ok(())
}

pub fn publish_json(rule: &Rule) -> Result<Value> {
    publish_value(rule)
}

pub fn publish(rule: &Rule) -> Result<()> {
    publish_version(rule).map(|_| ())
}

pub fn publish_version(rule: &Rule) -> Result<bool> {
    let published = publish_value(rule)?;
    print_published(rule, &published);
    Ok(!published["approval"].is_object())
}

fn publish_value(rule: &Rule) -> Result<Value> {
    hub_reply(ClientRequest::ApplyRule {
        req_id: ONE_SHOT_REQ_ID,
        rule_json: serde_json::to_string(rule)?,
        agent: crate::channel::own_agent(),
    })
}

fn print_published(rule: &Rule, published: &Value) {
    let stored = &published["rule"];
    let id = stored["id"].as_str().unwrap_or_default();
    let version = short(&stored["version"]);
    if published["approval"].is_object() {
        let wanted = rule_version(rule);
        println!(
            "rule `{}` ({id}) version {} waits for your owner to approve it in the Inbox",
            rule.name,
            &wanted[..wanted.len().min(12)]
        );
    } else if published["changed"].as_bool() == Some(true) {
        println!("published rule `{}` as {id}, version {version}", rule.name);
    } else {
        println!(
            "rule `{}` ({id}) already holds version {version}",
            rule.name
        );
    }
}

pub fn published_rules() -> Result<Vec<Value>> {
    let rows = hub_reply(ClientRequest::ListRules {
        req_id: ONE_SHOT_REQ_ID,
    })?;
    serde_json::from_value(rows).context("invalid rule inventory")
}

pub fn run_list(json: bool) -> Result<()> {
    let rules = published_rules()?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "ok": true, "rules": rules }))?
        );
        return Ok(());
    }
    if rules.is_empty() {
        println!("no rules: publish one with `berth rules apply <file>`");
    }
    for rule in &rules {
        let text = |key: &str| rule[key].as_str().unwrap_or_default().to_owned();
        println!(
            "{}  {}  {}  {}  {}",
            text("id"),
            text("status"),
            short(&rule["version"]),
            text("scope"),
            text("name")
        );
        let skip = &rule["last_skip"];
        if skip.is_object() && skip["at"].as_i64() >= rule["last_run_at"].as_i64() {
            println!(
                "    last Event that started no run: {}, {}",
                skip["event"].as_str().unwrap_or_default(),
                skip["reason"].as_str().unwrap_or_default()
            );
        }
    }
    Ok(())
}

pub fn run_rm(id: String, json: bool) -> Result<()> {
    hub_reply(ClientRequest::DeleteRule {
        req_id: ONE_SHOT_REQ_ID,
        id: id.clone(),
    })?;
    if json {
        println!("{}", json!({ "ok": true, "deleted": id }));
    } else {
        println!("deleted rule {id}");
    }
    Ok(())
}

pub fn run_retry(key: String, json: bool) -> Result<()> {
    let reply = hub_reply(ClientRequest::RetryWorkItem {
        req_id: ONE_SHOT_REQ_ID,
        key: key.clone(),
    })?;
    if json {
        println!(
            "{}",
            json!({ "ok": true, "key": key, "retried": reply["retried"] })
        );
    } else {
        println!(
            "{key}: run {} failed, its stage runs again",
            reply["retried"].as_str().unwrap_or_default()
        );
    }
    Ok(())
}

pub fn run_decide(key: String, text: String, json: bool) -> Result<()> {
    hub_reply(ClientRequest::DecideWorkItem {
        req_id: ONE_SHOT_REQ_ID,
        key: key.clone(),
        text,
    })?;
    if json {
        println!("{}", json!({ "ok": true, "key": key }));
    } else {
        println!("{key}: the decision is in its log");
    }
    Ok(())
}

pub fn run_tell(key: String, text: String, json: bool) -> Result<()> {
    let reply = hub_reply(ClientRequest::TellWorkItemStage {
        req_id: ONE_SHOT_REQ_ID,
        key: key.clone(),
        text,
        agent: crate::channel::own_agent(),
    })?;
    if json {
        println!("{}", json!({ "ok": true, "key": key, "result": reply }));
    } else {
        println!("{key}: sent to its live stage");
    }
    Ok(())
}

pub fn run_propose(key: String, answer: String, json: bool) -> Result<()> {
    let agent = crate::channel::own_agent().with_context(|| {
        format!(
            "{} is not set: `berth factory propose` works from inside the coordinator's session",
            berth_core::env::AGENT_ID
        )
    })?;
    hub_reply(ClientRequest::ProposeCardAnswer {
        req_id: ONE_SHOT_REQ_ID,
        key: key.clone(),
        answer,
        agent,
    })?;
    if json {
        println!("{}", json!({ "ok": true, "key": key }));
    } else {
        println!("{key}: the answer waits for the owner's confirmation in its Channel");
    }
    Ok(())
}

pub fn run_check(file: &Path, json: bool) -> Result<()> {
    let rule = read_rule(file)?;
    if json {
        println!(
            "{}",
            json!({
                "ok": true,
                "file": file.display().to_string(),
                "name": rule.name,
                "scope": rule.scope,
                "on": rule.trigger.on,
                "steps": rule.reaction.step_count(),
            })
        );
        return Ok(());
    }
    println!(
        "{}: rule `{}` is valid, {} on `{}`, {} step{}",
        file.display(),
        rule.name,
        rule.scope,
        rule.trigger.on,
        rule.reaction.step_count(),
        if rule.reaction.step_count() == 1 {
            ""
        } else {
            "s"
        }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_factory_rules_of_this_repository_are_valid() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../factory/rules");
        let files = std::fs::read_dir(&dir).unwrap().collect::<Vec<_>>();
        assert!(!files.is_empty());
        for file in files {
            super::read_rule(&file.unwrap().path()).unwrap();
        }
    }
}
