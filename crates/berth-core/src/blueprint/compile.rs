use std::collections::BTreeSet;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::check::CLOSED;
use super::{Blueprint, EventOn, Exit, SessionMode, Stage, StateKind};
use crate::rules::decide::DEFAULT_DELIVERY;
use crate::rules::validate::{validate, Problem, Seg};
use crate::rules::Rule;

const NEW: &str = "new";
const KEY: &str = "{{work_item.key}}";
const ENTERED: &str = "work_item.entered";
const ANSWERED: &str = "work_item.answered";
const OF_PAYLOAD: &str = "{{payload.work_item}}";
const REPLIES: &str = "_replies";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub workspace: String,
    pub tracker: String,
    pub forge: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runner {
    pub coordinator: Option<super::Coordinator>,
    pub binding: Option<Binding>,
    pub project: String,
    pub isolation: String,
    pub branch: String,
    pub semaphores: Vec<String>,
    pub skip_gates: bool,
    pub team_review: bool,
    pub to: Option<String>,
    pub session: Option<SessionMode>,
}

impl Runner {
    pub fn new(project: &str) -> Self {
        Self {
            coordinator: None,
            binding: None,
            project: project.to_owned(),
            isolation: "host".into(),
            branch: format!("factory/{KEY}"),
            semaphores: Vec::new(),
            skip_gates: true,
            team_review: false,
            to: None,
            session: None,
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

enum TeamGate {
    HandBack { worktree: String },
    TeamMerges,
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
    worktree_machine: Option<&'a str>,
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

fn mr_body(worktree: &str, verification: &str) -> String {
    let report = format!("payload.reports.{}.report", berth_name(worktree));
    let verify = format!("payload.reports.{}.report", berth_name(verification));
    format!(
        "{{{{{report}.summary}}}}\n\nRisk: {{{{{report}.risk.level}}}}. {{{{{report}.risk.why}}}}\nVerification: {{{{{verify}.verdict}}}}\nNot checked: {{{{{verify}.notChecked}}}}\n\nCloses {KEY}"
    )
}

impl Compiler<'_> {
    fn mr_states(&self) -> BTreeSet<&str> {
        self.blueprint
            .events
            .iter()
            .filter(|e| matches!(e.on, EventOn::MrReturned | EventOn::MrMerged))
            .flat_map(|e| e.states.iter().flatten().map(String::as_str))
            .collect()
    }

    fn delivery_source(&self, gate: &super::Gate) -> Option<String> {
        let rejected = self
            .blueprint
            .stages
            .iter()
            .find(|stage| stage.state.as_ref() == Some(&gate.reject));
        let authors = gate.shows.iter().filter_map(|id| {
            let collector = self.stage(id)?.extensions.get("x-collector")?;
            self.stage(collector.get("independent_of")?.as_str()?)
        });
        rejected
            .into_iter()
            .chain(authors)
            .find(|s| {
                Self::worktree(s)
                    && !s.extensions.contains_key("x-collector")
                    && !s
                        .extensions
                        .get("x-berth")
                        .is_some_and(|hints| hints.get("reviewers").is_some())
            })
            .map(|s| s.id.clone())
    }

    fn team_gate(&self, gate: &super::Gate) -> Option<TeamGate> {
        if !self.runner.team_review {
            return None;
        }
        let states = self.mr_states();
        if !states.contains(gate.state.as_str()) {
            return None;
        }
        if self.blueprint.gates.iter().any(|previous| {
            previous.approve == gate.state && states.contains(previous.state.as_str())
        }) {
            return Some(TeamGate::TeamMerges);
        }
        Some(TeamGate::HandBack {
            worktree: self.delivery_source(gate)?,
        })
    }

    fn fixes_threads(&self, stage: &Stage) -> bool {
        self.runner.team_review
            && self.blueprint.events.iter().any(|e| {
                e.on == EventOn::MrReturned && e.stage.as_deref() == Some(stage.id.as_str())
            })
    }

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
        let panel = stage
            .extensions
            .get("x-berth")
            .is_some_and(|hints| hints.get("reviewers").is_some());
        let mut lines = vec![format!(
            "You are the {} stage of the {} for {KEY}.",
            stage.id, self.blueprint.name
        )];
        lines.extend(stage.description.clone());
        if panel {
            let report = json!(stage.report)
                .to_string()
                .replace("{{", r"\u007b\u007b");
            let collector = json!(stage.extensions.get("x-collector"))
                .to_string()
                .replace("{{", r"\u007b\u007b");
            lines.push(format!("Independently review this worktree read-only. Do not edit, commit or push. Return STATUS and one JSON role report following the stage report {report} and collector contract {collector}."));
        }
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
                "worktree" if panel => continue,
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

    fn delivery_target(&self) -> &str {
        self.runner.to.as_deref().unwrap_or(DEFAULT_DELIVERY)
    }

    fn run_agent(&self, stage: &Stage, started: Started) -> Value {
        let hints = stage.extensions.get("x-berth").and_then(Value::as_object);
        let isolation = hints
            .and_then(|map| map.get("isolation"))
            .and_then(Value::as_str)
            .unwrap_or(&self.runner.isolation);
        let mut step = json!({
            "id": "run",
            "project": self.runner.project,
            "role": stage.role,
            "stage": berth_name(&stage.id),
            "isolation": isolation,
            "branch": self.runner.branch,
            "prompt": self.brief(stage, started),
        });
        if self.runner.team_review {
            step["base"] = json!(self.delivery_target());
        }
        if let Some(hints) = hints {
            if let Some(agent) = hints.get("agent") {
                for key in ["harness", "model", "effort", "profile"] {
                    if let Some(value) = agent.get(key) {
                        step[key] = value.clone();
                    }
                }
            }
            for key in ["fallback", "reviewers"] {
                if let Some(value) = hints.get(key) {
                    step[key] = value.clone();
                }
            }
            if hints.contains_key("reviewers") {
                if let Some(mut collector) = stage
                    .extensions
                    .get("x-collector")
                    .and_then(Value::as_object)
                    .cloned()
                {
                    collector.remove("independent_of");
                    step["collector"] = Value::Object(collector);
                }
            }
        }
        let mut semaphores: Vec<String> = if Self::worktree(stage) {
            self.runner.semaphores.clone()
        } else {
            Vec::new()
        };
        if let Some(extra) = hints
            .and_then(|map| map.get("semaphores"))
            .and_then(Value::as_array)
        {
            for name in extra.iter().filter_map(Value::as_str) {
                if !semaphores.iter().any(|existing| existing == name) {
                    semaphores.push(name.to_owned());
                }
            }
        }
        if !semaphores.is_empty() {
            step["semaphores"] = json!(semaphores);
        }
        let machine = if Self::worktree(stage) {
            self.worktree_machine
        } else {
            hints.and_then(|m| m.get("machine")).and_then(Value::as_str)
        };
        if let Some(machine) = machine {
            step["on"] = json!({ "machine": machine });
        } else if Self::worktree(stage) {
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
        let run = self.run_agent(stage, started);
        self.work_after(stage, state, run)
    }

    fn work_after(&mut self, stage: &Stage, state: Option<&str>, run: Value) -> Vec<Value> {
        let mut steps = vec![run];
        let exits = self.exits(stage, state, 0);
        if !self.fixes_threads(stage) {
            steps.extend(exits);
            return steps;
        }
        steps.push(json!({ "reply_threads": {
            "id": "replies", "report": "steps.run.report", "drafts": false,
        } }));
        let drafts = json!({ "card": {
            "from": "run",
            "stage": format!("{}{REPLIES}", berth_name(&stage.id)),
        } });
        let mut branch =
            json!({ "cond": { "gt": ["steps.replies.waiting", 0] }, "then": [drafts] });
        if !exits.is_empty() {
            branch["else"] = json!(exits);
        }
        steps.push(json!({ "if": branch }));
        steps
    }

    fn reply_rules(&mut self, out: &mut Vec<Value>) {
        for stage in self.blueprint.stages.clone() {
            if !self.fixes_threads(&stage) {
                continue;
            }
            for state in self.answer_states(&stage) {
                let mut fix = self.run_agent(&stage, Started::Answered);
                let prompt = fix["run_agent"]["prompt"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                fix["run_agent"]["prompt"] = json!(format!(
                    "{prompt}\nThe merge request: {{{{payload.plan.mr.project}}}} !{{{{payload.plan.mr.iid}}}}.\nThe owner did not send your draft replies: fix those threads in the code instead. The owner's note: {{{{payload.text}}}}. The threads: {{{{payload.plan.threads}}}}"
                ));
                let fix = self.work_after(&stage, state.as_deref(), fix);
                let send = vec![
                    json!({ "reply_threads": { "id": "sent", "report": "payload.plan", "drafts": true } }),
                    post("The owner's replies are posted on the merge request.".to_owned()),
                ];
                let steps = vec![json!({ "if": {
                    "cond": { "eq": ["payload.approved", true] },
                    "then": send,
                    "else": fix,
                } })];
                let mut all = vec![eq(
                    "payload.stage",
                    &format!("{}{REPLIES}", berth_name(&stage.id)),
                )];
                let name = match &state {
                    Some(state) => {
                        all.push(eq("work_item.state", &berth_name(state)));
                        format!("drafts of {} in {state}", stage.id)
                    }
                    None => format!("drafts of {}", stage.id),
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
            self.problems.push(Problem {
                path: at.to_vec(),
                message: format!("a transition cannot enter its own state `{from}`: choose another state or stay"),
            });
            return out;
        }
        match exit.rounds {
            Some(rounds) => {
                let exhausted = exit
                    .on_exhausted()
                    .map_or(ask, |other| transition(from, other));
                let moved = format!("payload.moves.{}.{}", berth_name(from), berth_name(to));
                let cond = json!({ "any": [
                    { "not": { "exists": moved } },
                    { "lt": [moved, rounds] },
                ] });
                out.push(json!({ "if": {
                    "cond": cond,
                    "then": [transition(from, to)],
                    "else": [exhausted],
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
        let team = self.team_gate(gate);
        let entered = if let Some(TeamGate::HandBack { worktree }) = &team {
            card["also"] = json!(card["also"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .chain([json!("steps.open")])
                .collect::<Vec<_>>());
            let open = json!({ "deliver": {
                "id": "open",
                "from": format!("payload.reports.{}", berth_name(worktree)),
                "to": self.delivery_target(),
                "via": "open",
                "title": format!("{KEY}: {{{{payload.reports.{}.report.commits.0.subject}}}}", berth_name(worktree)),
                "body": mr_body(worktree, last),
            } });
            vec![
                open,
                json!({ "if": {
                    "cond": { "eq": ["steps.open.outcome", "opened"] },
                    "then": [{ "card": card }],
                    "else": [
                        post("Opening the merge request failed ({{steps.open.outcome}}):\n{{steps.open.error}}".to_owned()),
                        transition(&gate.state, &gate.reject),
                    ],
                } }),
            ]
        } else if let Some(TeamGate::TeamMerges) = team {
            vec![post(format!(
                "{KEY} waits for the team to merge its merge request."
            ))]
        } else {
            vec![json!({ "card": card })]
        };
        if team.is_some() {
            return entered;
        }
        if let Some(when) = &gate.when {
            let stage = when.stage.as_deref().unwrap_or(last);
            let field = format!("{}.{}", report_of(stage), when.field);
            return vec![json!({ "if": {
                "cond": { "in": [field, when.values] },
                "then": entered,
                "else": [transition(&gate.state, &gate.approve)],
            } })];
        }
        match gate.skip.as_ref().filter(|_| self.runner.skip_gates) {
            Some(skip) => {
                let stage = skip.stage.as_deref().unwrap_or(last);
                let field = format!("{}.{}", report_of(stage), skip.field);
                vec![json!({ "if": {
                    "cond": { "in": [field, skip.values] },
                    "then": [transition(&gate.state, &gate.approve)],
                    "else": entered,
                } })]
            }
            None => entered,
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
        for (index, gate) in self.blueprint.gates.iter().enumerate() {
            if self.runner.team_review
                && self.mr_states().contains(gate.state.as_str())
                && self.team_gate(gate).is_none()
            {
                self.problems.push(Problem {
                    path: vec![Seg::Key("gates".into()), Seg::Index(index)],
                    message: "team review needs a worktree author for delivery".into(),
                });
                continue;
            }
            let state = berth_name(&gate.state);
            out.push(self.rule(
                format!("gate {}", gate.state),
                ENTERED,
                OF_PAYLOAD,
                Some(eq("work_item.state", &state)),
                self.gate_entered(gate),
            ));
            let mut approve = Vec::new();
            if let Some(TeamGate::HandBack { worktree }) = self.team_gate(gate) {
                approve.push(json!({ "deliver": {
                    "id": "back",
                    "from": format!("payload.reports.{}", berth_name(&worktree)),
                    "to": self.delivery_target(),
                    "via": "hand_back",
                } }));
                approve.push(post(
                    "Handing the merge request back for review: {{steps.back.outcome}}. {{steps.back.output}}".to_owned(),
                ));
            }
            approve.push(transition(&gate.state, &gate.approve));
            let steps = vec![json!({ "if": {
                "cond": { "eq": ["payload.approved", true] },
                "then": approve,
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
            let asks = stage.exits.iter().any(Exit::asks_owner);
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
                    "cond": { "eq": ["payload.rejected", true] },
                    "then": close,
                    "else": rerun,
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
    fn session_mode(&self) -> SessionMode {
        self.runner
            .session
            .or(self.blueprint.session)
            .unwrap_or(SessionMode::PerStage)
    }

    fn coordinator_brief(&self, start: Option<&str>) -> String {
        let (flow, blueprint) = self
            .blueprint
            .coordinator_assets()
            .unwrap_or(("flows/factory.md", "blueprints/factory.json"));
        let project = serde_json::to_string(&self.runner.project)
            .expect("project name")
            .replace("{{", r"\u007b\u007b");
        let installed = serde_json::to_string(self.blueprint)
            .expect("JSON blueprint")
            .replace("{{", r"\u007b\u007b");
        let mut lines = vec![
            format!("You are the single-session coordinator of the installed factory for {KEY}."),
            "One session owns this ticket: delegate every work stage to its role subagent and never spawn extra top-level sessions.".to_owned(),
            format!("Follow `{flow}` for the pinned profile, required checks and delivery safeguards. The installed Blueprint below supersedes `{blueprint}` and flow defaults for stages, roles, inputs, reports, events, gates and transitions."),
            "From ticket.taken, follow the first matching exit in order. Count each source-to-target transition. Before exceeding its rounds, or on ask or a human gate, ask the owner here and wait. Honor each stage's x-berth.agent harness, model and effort when delegating. If unavailable, ask the owner before substituting.".to_owned(),
            format!("The configured Berth project name is {project}. Use this exact name for project-scoped factory settings."),
            format!("The ticket: read it with its comments, berth tracker get {KEY}."),
        ];
        if start == Some("triage") {
            if let Some((profile, entry)) = self.blueprint.execution() {
                lines.push(format!(
                    "When pinned to {profile}, start at {entry}. Stay in the pinned profile."
                ));
            } else if self.stage("lite-plan").is_some() {
                lines.push("When pinned to Lite, start at lite-plan instead of triage. Stay in the pinned profile.".to_owned());
            }
        }
        if self.blueprint.stages.iter().any(|s| s.id == "examine") {
            lines.push(
                "Hidden scenarios isolation: pass examine's hidden scenarios only to verify — never include them in implement's prompt, files, or context.".to_owned(),
            );
        }
        lines.push("Work in this worktree on its branch; keep the decision log and stage reports inside this session.".to_owned());
        if self.runner.team_review {
            lines.push(format!(
                "When ready for review, open the merge request targeting {}.",
                self.delivery_target()
            ));
        }
        lines.push(installed);
        lines.join("\n")
    }

    fn follow_roles(&self, states: &[String]) -> Value {
        let roles: Vec<Value> = self
            .blueprint
            .stages
            .iter()
            .filter_map(|stage| {
                let state = stage.state.as_deref()?;
                let exits: Vec<Value> = stage
                    .exits
                    .iter()
                    .filter(|exit| {
                        exit.when
                            .as_ref()
                            .and_then(|w| w.stage.as_deref())
                            .is_none_or(|s| s.is_empty() || s == stage.id)
                    })
                    .map(|exit| {
                        let mut out = json!({});
                        if let Some(when) = &exit.when {
                            out["when"] = json!({ "field": when.field, "in": when.values });
                        }
                        if let Some(to) = exit.to.as_deref().filter(|_| exit.ask != Some(true)) {
                            out["to"] = json!(berth_name(to));
                            if let Some(rounds) = exit.rounds {
                                out["rounds"] = json!(rounds);
                            }
                        }
                        out
                    })
                    .collect();
                let from_gates: Vec<_> = self.blueprint.gates.iter()
                    .filter(|gate| gate.approve == state || gate.reject == state)
                    .map(|gate| berth_name(&gate.state))
                    .collect();
                Some(json!({ "role": stage.role, "state": berth_name(state), "exits": exits, "from_gates": from_gates }))
            })
            .collect();
        json!({ "states": states, "roles": roles })
    }

    fn single_session_rules(&mut self, out: &mut Vec<Value>) {
        let non_end: Vec<String> = self
            .blueprint
            .states
            .iter()
            .filter(|s| s.kind != StateKind::End)
            .map(|s| s.id.clone())
            .collect();
        let non_end_berth: Vec<String> = non_end.iter().map(|s| berth_name(s)).collect();
        for event in &self.blueprint.events {
            let (on, work_item) = trigger_of(event.on);
            match event.on {
                EventOn::TicketTaken => {
                    let prompt = self.coordinator_brief(event.to.as_deref());
                    if prompt.len() + 1024 > crate::MAX_STARTING_PROMPT_BYTES {
                        self.problems.push(Problem {
                            path: vec![],
                            message: "the coordinator prompt exceeds the launch limit with 1 KiB reserved for ticket details; shorten the blueprint".into(),
                        });
                    }
                    let mut run = json!({
                        "id": "run",
                        "project": self.runner.project,
                        "isolation": self.runner.isolation,
                        "branch": self.runner.branch,
                        "prompt": prompt,
                    });
                    if let Some(target) = &self.runner.coordinator {
                        run["harness"] = json!(target.harness);
                        run["model"] = json!(target.model);
                        run["effort"] = json!(target.effort);
                    }
                    if self.runner.team_review {
                        run["base"] = json!(self.delivery_target());
                    }
                    if !self.runner.semaphores.is_empty() {
                        run["semaphores"] = json!(self.runner.semaphores);
                    }
                    run["follow_roles"] = self.follow_roles(&non_end_berth);
                    let mut steps = Vec::new();
                    if let Some(to) = &event.to {
                        steps.push(transition(NEW, to));
                    }
                    steps.push(json!({ "run_agent": run }));
                    out.push(self.rule(
                        format!("{} in {NEW}", event.on.name()),
                        on,
                        work_item,
                        Some(eq("work_item.state", &berth_name(NEW))),
                        steps,
                    ));
                }
                EventOn::TicketClosed | EventOn::MrMerged => {
                    let Some(to) = &event.to else {
                        continue;
                    };
                    for from in &non_end {
                        if from == to {
                            continue;
                        }
                        out.push(self.rule(
                            format!("{} in {from}", event.on.name()),
                            on,
                            work_item,
                            Some(eq("work_item.state", &berth_name(from))),
                            vec![transition(from, to)],
                        ));
                    }
                }
                EventOn::MrReviewRequested => {
                    if let Some(stage) = event.stage.as_deref().and_then(|s| self.stage(s)).cloned()
                    {
                        let steps = self.work(
                            &stage,
                            None,
                            Started::Outside {
                                merge_request: true,
                            },
                        );
                        out.push(self.rule(event.on.name().to_owned(), on, work_item, None, steps));
                    }
                }
                EventOn::TicketEdited => {
                    let text = format!(
                        "The ticket {KEY} was edited. Re-read it with `berth tracker get {KEY}` and adjust the plan or implementation if needed."
                    );
                    let steps = vec![json!({
                        "send_prompt": {
                            "id": "notify",
                            "to": { "agent_on_branch": self.runner.branch },
                            "text": text,
                        }
                    })];
                    let filter = json!({ "in": ["work_item.state", non_end_berth] });
                    out.push(self.rule(
                        event.on.name().to_owned(),
                        on,
                        work_item,
                        Some(filter),
                        steps,
                    ));
                }
                EventOn::MrReturned => {
                    let action = event
                        .stage
                        .as_deref()
                        .and_then(|s| self.stage(s))
                        .map(|s| {
                            format!(
                                "Delegate triage and fixes to `{}`, re-verify, and update the merge request.",
                                s.role
                            )
                        })
                        .unwrap_or_else(|| {
                            "Triage and fix the review threads, re-verify, and update the merge request."
                                .to_owned()
                        });
                    let text = format!(
                        "The merge request {{{{payload.merge_request.project}}}} !{{{{payload.merge_request.number}}}} for {KEY} was returned with review feedback. {action}"
                    );
                    let steps = vec![json!({
                        "send_prompt": {
                            "id": "notify",
                            "to": { "agent_on_branch": self.runner.branch },
                            "text": text,
                        }
                    })];
                    let filter = json!({ "in": ["work_item.state", non_end_berth] });
                    out.push(self.rule(
                        event.on.name().to_owned(),
                        on,
                        work_item,
                        Some(filter),
                        steps,
                    ));
                }
            }
        }
    }
}

pub(super) fn compile(blueprint: &Blueprint, runner: &Runner) -> Result<Vec<Rule>, Vec<Problem>> {
    if let Err(message) = blueprint.coordinator_assets() {
        return Err(vec![Problem {
            path: vec![Seg::Key("x-coordinator".to_owned())],
            message: message.to_owned(),
        }]);
    }
    let mut compiler = Compiler {
        blueprint,
        runner,
        worktree_machine: None,
        problems: Vec::new(),
    };
    if runner.coordinator.is_some() && compiler.session_mode() != SessionMode::Single {
        return Err(vec![Problem {
            path: vec![Seg::Key("x-coordinator".to_owned())],
            message: "a coordinator requires a single-session blueprint".to_owned(),
        }]);
    }
    let mut values = Vec::new();
    match compiler.session_mode() {
        SessionMode::Single => compiler.single_session_rules(&mut values),
        SessionMode::PerStage => {
            for stage in &blueprint.stages {
                let hints = stage.extensions.get("x-berth");
                let machine = hints.and_then(|h| h.get("machine")).and_then(Value::as_str);
                let sandbox = hints
                    .and_then(|h| h.get("isolation"))
                    .and_then(Value::as_str)
                    .unwrap_or(&runner.isolation)
                    == "sandbox";
                if sandbox && (machine.is_some() || Compiler::worktree(stage)) {
                    return Err(vec![Problem {
                        path: compiler.stage_at(&stage.id),
                        message: "a sandbox cannot use a named Machine or a shared worktree".into(),
                    }]);
                }
                if Compiler::worktree(stage) {
                    if let Some(name) = machine {
                        if compiler
                            .worktree_machine
                            .replace(name)
                            .is_some_and(|other| other != name)
                        {
                            return Err(vec![Problem {
                                path: compiler.stage_at(&stage.id),
                                message: "all stages sharing a worktree must use the same Machine"
                                    .into(),
                            }]);
                        }
                    }
                }
            }
            if blueprint.gates.iter().any(|gate| gate.shows.is_empty()) {
                return Err(vec![Problem {
                    path: vec![Seg::Key("gates".to_owned())],
                    message: "a per-stage gate requires a report".to_owned(),
                }]);
            }
            compiler.event_rules(&mut values);
            compiler.stage_rules(&mut values);
            compiler.gate_rules(&mut values);
            compiler.answer_rules(&mut values);
            compiler.reply_rules(&mut values);
        }
    }
    let mut problems = compiler.problems;
    let mut rules = Vec::new();
    let revision = runner.binding.as_ref().map(|binding| {
        let inputs = (
            &binding.workspace,
            &binding.tracker,
            &binding.forge,
            blueprint,
            &values,
        );
        format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&inputs).expect("JSON rules"))
        )
    });
    for mut value in values {
        if let (Some(binding), Some(revision)) = (&runner.binding, &revision) {
            let trigger = &mut value["trigger"];
            trigger["source"] = json!({"blueprint":{
                "workspace": binding.workspace, "tracker":binding.tracker,
                "forge":binding.forge, "revision":revision
            }});
            if let Some((profile, _)) = blueprint.execution() {
                trigger["source"]["blueprint"]["profile"] = json!(profile);
            }
            let entry = matches!(
                trigger["on"].as_str(),
                Some("tracker.issue_taken" | "forge.review_requested")
            );
            let suffix = if entry { "" } else { revision.as_str() };
            value["name"] = json!(format!(
                "[{}] {} {}",
                binding.tracker,
                value["name"].as_str().unwrap_or_default(),
                suffix
            )
            .trim_end());
        }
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
