use std::path::Path;

use anyhow::{bail, Context, Result};
use berth_core::rules::decide::{
    advance, rule_version, run_id, Awaiting, Input, InputKind, RunState,
};
use berth_core::rules::filter::{trigger_matches, RuleEvent};
use berth_core::rules::{self, Diagnostic, Rule, Step};
use serde_json::{json, Value};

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
    if let Err(reason) = trigger_matches(&rule.trigger, &event) {
        bail!("the Event does not start rule `{}`: {reason}", rule.name);
    }
    let version = rule_version(&rule);
    let mut state = RunState::new(
        run_id(&file.display().to_string(), &version, &event.id),
        version,
    );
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

pub fn run_check(file: &Path) -> Result<()> {
    let rule = read_rule(file)?;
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
