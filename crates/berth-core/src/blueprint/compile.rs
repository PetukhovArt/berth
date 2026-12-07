use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::check::CLOSED;
use super::{Blueprint, EventOn, Exit, Stage, StateKind};
use crate::rules::validate::{validate, Problem, Seg};
use crate::rules::Rule;

const NEW: &str = "new";
const KEY: &str = "{{work_item.key}}";
const ENTERED: &str = "work_item.entered";
const ANSWERED: &str = "work_item.answered";
const OF_PAYLOAD: &str = "{{payload.work_item}}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runner {
    pub project: String,
    pub isolation: String,
    pub branch: String,
    pub semaphores: Vec<String>,
    pub skip_gates: bool,
}

impl Runner {
    pub fn new(project: &str) -> Self {
        Self {
            project: project.to_owned(),
            isolation: "host".into(),
            branch: format!("factory/{KEY}"),
            semaphores: Vec::new(),
            skip_gates: true,
        }
    }
}

pub(crate) fn berth_name(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Started {
    Entered,
    Answered,
    Outside { merge_request: bool },
}

struct Compiler<'a> {
    blueprint: &'a Blueprint,
    runner: &'a Runner,
    problems: Vec<Problem>,
}

fn eq(path: &str, value: &str) -> Value {
    json!({ "eq": [path, value] })
}

fn transition(from: &str, to: &str) -> Value {
    json!({ "transition": { "from": berth_name(from), "to": berth_name(to) } })
}

fn post(text: String) -> Value {
    json!({ "post": { "channel": KEY, "text": text } })
}

fn report_of(stage: &str) -> String {
    format!("payload.reports.{}.report", berth_name(stage))
}

fn trigger_of(on: EventOn) -> (&'static str, &'static str) {
    match on {
        EventOn::TicketTaken => ("tracker.issue_taken", "{{payload.issue.key}}"),
        EventOn::TicketEdited => ("tracker.issue_edited", "{{payload.issue.key}}"),
        EventOn::TicketClosed => ("tracker.issue_closed", "{{payload.issue.key}}"),
        EventOn::MrReturned => ("forge.returned", OF_PAYLOAD),
        EventOn::MrMerged => ("forge.merge_request_merged", OF_PAYLOAD),
        EventOn::MrReviewRequested => (
            "forge.review_requested",
            "{{payload.merge_request.project}}!{{payload.merge_request.number}}",
        ),
    }
}

impl Compiler<'_> {
    fn stage_at(&self, id: &str) -> Vec<Seg> {
        let index = self
            .blueprint
            .stages
            .iter()
            .position(|s| s.id == id)
            .unwrap_or_default();
        vec![Seg::Key("stages".into()), Seg::Index(index)]
    }

    fn stage(&self, id: &str) -> Option<&Stage> {
        self.blueprint.stages.iter().find(|s| s.id == id)
    }

    fn worktree(stage: &Stage) -> bool {
        stage.inputs.iter().any(|i| i == "worktree")
    }

    fn brief(&self, stage: &Stage, started: Started) -> String {
        let mut lines = vec![format!(
            "You are the {} stage of the {} for {KEY}.",
            stage.id, self.blueprint.name
        )];
        lines.extend(stage.description.clone());
        let answer = match started {
            Started::Answered => "payload",
            _ => "payload.answer",
        };
        for input in &stage.inputs {
            let line = match input.as_str() {
                "ticket" => format!(
                    "The ticket: read it with its comments, berth tracker get {KEY}."
                ),
                "answers" => format!(
                    "The owner's last answer, if any: {{{{{answer}.text}}}} {{{{{answer}.answers}}}}"
                ),
                "decisions" => format!(
                    "Decisions the owner changed, if any: {{{{{answer}.overrides}}}}"
                ),
                "worktree" => {
                    "Work in this worktree on its branch: commit there and do not push.".to_owned()
                }
                "rules" => "Follow the project's rules for the files you change.".to_owned(),
                "mr" => match started {
                    Started::Outside { merge_request: true } => "The merge request: {{payload.merge_request.project}} !{{payload.merge_request.number}}.".to_owned(),
                    _ => continue,
                },
                other => format!(
                    "The {other} report, if any: {{{{payload.reports.{}.text}}}}",
                    berth_name(other)
                ),
            };
            lines.push(line);
        }
        lines.join("\n")
    }

    fn run_agent(&self, stage: &Stage, started: Started) -> Value {
        let mut step = json!({
            "id": "run",
            "project": self.runner.project,
            "role": stage.role,
            "stage": berth_name(&stage.id),
            "isolation": self.runner.isolation,
            "prompt": self.brief(stage, started),
        });
        if Self::worktree(stage) {
            step["branch"] = json!(self.runner.branch);
            if !self.runner.semaphores.is_empty() {
                step["semaphores"] = json!(self.runner.semaphores);
            }
            let pinned = stage
                .inputs
                .iter()
                .filter_map(|input| self.stage(input))
                .find(|input| Self::worktree(input));
            if let Some(pinned) = pinned {
                step["on"] = json!({ "machine": format!("{{{{payload.reports.{}.machine}}}}", berth_name(&pinned.id)) });
            }
        }
        json!({ "run_agent": step })
    }

    fn work(&mut self, stage: &Stage, state: Option<&str>, started: Started) -> Vec<Value> {
        let mut steps = vec![self.run_agent(stage, started)];
        steps.extend(self.exits(stage, state, 0));
        steps
    }

    fn exits(&mut self, stage: &Stage, state: Option<&str>, index: usize) -> Vec<Value> {
        let Some(exit) = stage.exits.get(index) else {
            return Vec::new();
        };
        let mut at = self.stage_at(&stage.id);
        at.extend([Seg::Key("exits".into()), Seg::Index(index)]);
        let body = self.exit(stage, state, exit, &at);
        let Some(when) = &exit.when else {
            return body;
        };
        let field = match when.stage.as_deref() {
            None | Some("") => format!("steps.run.report.{}", when.field),
            Some(other) if other == stage.id => format!("steps.run.report.{}", when.field),
            Some(other) => format!("{}.{}", report_of(other), when.field),
        };
        let otherwise = self.exits(stage, state, index + 1);
        let mut branch = json!({ "cond": { "in": [field, when.values] }, "then": body });
        if !otherwise.is_empty() {
            branch["else"] = json!(otherwise);
        }
        vec![json!({ "if": branch })]
    }

    fn exit(&mut self, stage: &Stage, state: Option<&str>, exit: &Exit, at: &[Seg]) -> Vec<Value> {
        let mut out = Vec::new();
        if let Some(field) = &exit.post {
            out.push(post(format!("{{{{steps.run.report.{field}}}}}")));
        }
        let ask = json!({ "card": { "from": "run", "stage": berth_name(&stage.id) } });
        if exit.ask == Some(true) {
            out.push(ask);
            return out;
        }
        let Some(to) = &exit.to else {
            return out;
        };
        let Some(from) = state else {
            let mut to_at = at.to_vec();
            to_at.push(Seg::Key("to".into()));
            self.problems.push(Problem {
                path: to_at,
                message: format!(
                    "the stage `{}` runs with no state of its own, so it cannot move the ticket to `{to}`: give the event that starts it `in`",
                    stage.id
                ),
            });
            return out;
        };
        if from == to {
            return out;
        }
        match exit.rounds {
            Some(rounds) => {
                let moved = format!("payload.moves.{}.{}", berth_name(from), berth_name(to));
                let cond = json!({ "any": [
                    { "not": { "exists": moved } },
                    { "lt": [moved, rounds] },
                ] });
                out.push(json!({ "if": {
                    "cond": cond,
                    "then": [transition(from, to)],
                    "else": [ask],
                } }));
            }
            None => out.push(transition(from, to)),
        }
        out
    }

    fn gate_entered(&self, gate: &super::Gate) -> Vec<Value> {
        let Some((last, others)) = gate.shows.split_last() else {
            return Vec::new();
        };
        let mut card = json!({ "report": report_of(last), "stage": berth_name(last) });
        if !others.is_empty() {
            card["also"] = json!(others
                .iter()
                .rev()
                .map(|s| report_of(s))
                .collect::<Vec<_>>());
        }
        let card = json!({ "card": card });
        match gate.skip.as_ref().filter(|_| self.runner.skip_gates) {
            Some(skip) => {
                let stage = skip.stage.as_deref().unwrap_or(last);
                let field = format!("{}.{}", report_of(stage), skip.field);
                vec![json!({ "if": {
                    "cond": { "in": [field, skip.values] },
                    "then": [transition(&gate.state, &gate.approve)],
                    "else": [card],
                } })]
            }
            None => vec![card],
        }
    }

    fn rule(
        &self,
        name: String,
        on: &str,
        work_item: &str,
        filter: Option<Value>,
        steps: Vec<Value>,
    ) -> Value {
        let mut trigger = json!({ "on": on, "work_item": work_item });
        if let Some(filter) = filter {
            trigger["filter"] = filter;
        }
        json!({
            "v": 1,
            "name": format!("{}: {name}", self.blueprint.name),
            "note": format!("Compiled from the blueprint `{}`.", self.blueprint.name),
            "trigger": trigger,
            "reaction": { "steps": steps },
        })
    }

    fn event_rules(&mut self, out: &mut Vec<Value>) {
        let non_end: Vec<String> = self
            .blueprint
            .states
            .iter()
            .filter(|s| s.kind != StateKind::End)
            .map(|s| s.id.clone())
            .collect();
        for event in &self.blueprint.events {
            let (on, work_item) = trigger_of(event.on);
            let started = Started::Outside {
                merge_request: matches!(
                    event.on,
                    EventOn::MrReturned | EventOn::MrMerged | EventOn::MrReviewRequested
                ),
            };
            let states: Vec<Option<String>> = match (&event.states, event.on, &event.to) {
                (Some(states), ..) => states.iter().cloned().map(Some).collect(),
                (None, EventOn::TicketTaken, _) => vec![Some(NEW.to_owned())],
                (None, _, Some(_)) => non_end.iter().cloned().map(Some).collect(),
                (None, _, None) => vec![None],
            };
            for state in states {
                let steps = match (&event.to, event.stage.as_deref().and_then(|s| self.stage(s))) {
                    (Some(to), _) => match &state {
                        Some(from) if from != to => vec![transition(from, to)],
                        _ => Vec::new(),
                    },
                    (None, Some(stage)) => {
                        let stage = stage.clone();
                        self.work(&stage, state.as_deref(), started)
                    }
                    (None, None) => event
                        .ask
                        .iter()
                        .map(|q| json!({ "ask": { "text": format!("{KEY}: {q}"), "options": ["ok"] } }))
                        .collect(),
                };
                if steps.is_empty() {
                    continue;
                }
                let (name, filter) = match &state {
                    Some(state) => (
                        format!("{} in {state}", event.on.name()),
                        Some(eq("work_item.state", &berth_name(state))),
                    ),
                    None => (event.on.name().to_owned(), None),
                };
                out.push(self.rule(name, on, work_item, filter, steps));
            }
        }
    }

    fn stage_rules(&mut self, out: &mut Vec<Value>) {
        for stage in self.blueprint.stages.clone() {
            let Some(state) = stage.state.clone() else {
                continue;
            };
            let steps = self.work(&stage, Some(&state), Started::Entered);
            let filter = eq("work_item.state", &berth_name(&state));
            out.push(self.rule(stage.id.clone(), ENTERED, OF_PAYLOAD, Some(filter), steps));
        }
    }

    fn gate_rules(&mut self, out: &mut Vec<Value>) {
        for gate in &self.blueprint.gates {
            let state = berth_name(&gate.state);
            out.push(self.rule(
                format!("gate {}", gate.state),
                ENTERED,
                OF_PAYLOAD,
                Some(eq("work_item.state", &state)),
                self.gate_entered(gate),
            ));
            let steps = vec![json!({ "if": {
                "cond": { "eq": ["payload.approved", true] },
                "then": [transition(&gate.state, &gate.approve)],
                "else": [transition(&gate.state, &gate.reject)],
            } })];
            let filter = json!({ "all": [
                eq("work_item.state", &state),
                { "in": ["payload.stage", gate.shows.iter().map(|s| berth_name(s)).collect::<Vec<_>>()] },
            ] });
            out.push(self.rule(
                format!("answer at gate {}", gate.state),
                ANSWERED,
                OF_PAYLOAD,
                Some(filter),
                steps,
            ));
        }
    }

    fn answer_states(&self, stage: &Stage) -> Vec<Option<String>> {
        if let Some(state) = &stage.state {
            return vec![Some(state.clone())];
        }
        let starting: Vec<&super::Event> = self
            .blueprint
            .events
            .iter()
            .filter(|e| e.stage.as_deref() == Some(stage.id.as_str()))
            .collect();
        if starting.is_empty() || starting.iter().any(|e| e.states.is_none()) {
            return vec![None];
        }
        let states: BTreeSet<String> = starting
            .iter()
            .flat_map(|e| e.states.iter().flatten().cloned())
            .collect();
        states.into_iter().map(Some).collect()
    }

    fn answer_rules(&mut self, out: &mut Vec<Value>) {
        for stage in self.blueprint.stages.clone() {
            let asks = stage
                .exits
                .iter()
                .any(|e| e.ask == Some(true) || e.rounds.is_some());
            if !asks {
                continue;
            }
            for state in self.answer_states(&stage) {
                let rerun = self.work(&stage, state.as_deref(), Started::Answered);
                let close = match &state {
                    Some(state) => vec![transition(state, CLOSED)],
                    None => vec![post(format!("The owner closed {KEY}."))],
                };
                let steps = vec![json!({ "if": {
                    "cond": { "eq": ["payload.approved", true] },
                    "then": rerun,
                    "else": close,
                } })];
                let mut all = vec![eq("payload.stage", &berth_name(&stage.id))];
                let name = match &state {
                    Some(state) => {
                        all.push(eq("work_item.state", &berth_name(state)));
                        format!("answer to {} in {state}", stage.id)
                    }
                    None => format!("answer to {}", stage.id),
                };
                out.push(self.rule(
                    name,
                    ANSWERED,
                    OF_PAYLOAD,
                    Some(json!({ "all": all })),
                    steps,
                ));
            }
        }
    }
}

pub(super) fn compile(blueprint: &Blueprint, runner: &Runner) -> Result<Vec<Rule>, Vec<Problem>> {
    let mut compiler = Compiler {
        blueprint,
        runner,
        problems: Vec::new(),
    };
    let mut values = Vec::new();
    compiler.event_rules(&mut values);
    compiler.stage_rules(&mut values);
    compiler.gate_rules(&mut values);
    compiler.answer_rules(&mut values);
    let mut problems = compiler.problems;
    let mut rules = Vec::new();
    for value in values {
        let name = value["name"].as_str().unwrap_or_default().to_owned();
        match serde_json::from_value::<Rule>(value) {
            Ok(rule) => {
                for problem in validate(&rule) {
                    problems.push(Problem {
                        path: Vec::new(),
                        message: format!(
                            "the compiled rule `{name}` is not valid at {}: {}",
                            problem.path_text(),
                            problem.message
                        ),
                    });
                }
                rules.push(rule);
            }
            Err(e) => problems.push(Problem {
                path: Vec::new(),
                message: format!("the compiled rule `{name}` is not a rule: {e}"),
            }),
        }
    }
    problems.dedup();
    if problems.is_empty() {
        Ok(rules)
    } else {
        Err(problems)
    }
}
