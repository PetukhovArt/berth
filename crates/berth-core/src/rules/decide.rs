use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::ast::{AgentTarget, Filter, OnError, OnRestart, Rule, RunOn, Step, Target, Via};
use super::filter::{context, holds, resolve, RuleEvent};
use super::template::render;
use crate::machines::Isolation;

pub(crate) const DEFAULT_DELIVERY: &str = "main";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub at_ms: i64,
    #[serde(flatten)]
    pub kind: InputKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "input", rename_all = "snake_case")]
pub enum InputKind {
    Started { event: RuleEvent },
    StepDone { step: String, output: Value },
    StepFailed { step: String, error: String },
    TimerDue { step: String },
    Answered { step: String, option: String },
    Matched { step: String, event: RuleEvent },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    Post {
        key: String,
        channel: String,
        text: String,
    },
    Ask {
        key: String,
        text: String,
        options: Vec<String>,
    },
    SetTimer {
        key: String,
        due_at_ms: i64,
    },
    Subscribe {
        key: String,
        on: String,
        filter: Option<Filter>,
    },
    Dispatch {
        key: String,
        to: Recipient,
        text: String,
    },
    CreateIssues {
        key: String,
        parent: String,
        slices: Value,
    },
    ReplyThreads {
        key: String,
        merge_request: Value,
        threads: Vec<Value>,
        waiting: usize,
    },
    Place {
        key: String,
        project: String,
        branch: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        harness: Option<String>,
        model: Option<String>,
        effort: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fallback: Option<Box<AgentTarget>>,
        on: RunOn,
        isolation: Option<Isolation>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stage: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        semaphores: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        reaches: Vec<String>,
    },
    Transition {
        key: String,
        from: String,
        to: String,
    },
    Card {
        key: String,
        report: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stage: Option<String>,
    },
    Deliver {
        key: String,
        agent: Option<String>,
        machine: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
        via: Via,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        failed: Vec<String>,
    },
    Cancel {
        key: String,
    },
    NotifyOwner {
        key: String,
        text: String,
    },
    Finish {
        outcome: RunOutcome,
        reason: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Recipient {
    Agent(String),
    AgentOnBranch(String),
    NewAgent {
        worktree: String,
        kind: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    Done,
    Failed,
    Abandoned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Awaiting {
    Result,
    Answer,
    Timer,
    Match,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub step: String,
    pub awaiting: Awaiting,
    pub due_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reviews: BTreeMap<String, Option<Result<Value, String>>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunState {
    pub run_id: String,
    pub version: String,
    pub event: Option<RuleEvent>,
    pub at: usize,
    pub pending: Option<Pending>,
    pub outputs: BTreeMap<String, Value>,
    pub finished: Option<RunOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_item: Option<String>,
}

impl RunState {
    pub fn new(run_id: String, version: String) -> RunState {
        RunState {
            run_id,
            version,
            event: None,
            at: 0,
            pending: None,
            outputs: BTreeMap::new(),
            finished: None,
            work_item: None,
        }
    }
}

pub fn rule_version(rule: &Rule) -> String {
    let canonical = serde_json::to_vec(rule).unwrap_or_default();
    hex(&Sha256::digest(&canonical))
}

pub fn run_id(rule_id: &str, version: &str, event_id: &str) -> String {
    let mut hash = Sha256::new();
    for part in [rule_id, version, event_id] {
        hash.update(part.len().to_le_bytes());
        hash.update(part.as_bytes());
    }
    hex(&hash.finalize()[..16])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

enum Op<'a> {
    Run {
        step: &'a Step,
        path: String,
    },
    Branch {
        cond: &'a Filter,
        id: Option<&'a str>,
        path: String,
        otherwise: usize,
    },
    Jump(usize),
}

fn compile(rule: &Rule) -> Vec<Op<'_>> {
    fn emit<'a>(steps: &'a [Step], prefix: &str, ops: &mut Vec<Op<'a>>) {
        for (index, step) in steps.iter().enumerate() {
            let path = if prefix.is_empty() {
                index.to_string()
            } else {
                format!("{prefix}.{index}")
            };
            let Step::If(branch) = step else {
                ops.push(Op::Run { step, path });
                continue;
            };
            let at = ops.len();
            ops.push(Op::Jump(0));
            emit(&branch.then, &format!("{path}.then"), ops);
            let jump = ops.len();
            ops.push(Op::Jump(0));
            let otherwise = ops.len();
            emit(&branch.otherwise, &format!("{path}.else"), ops);
            ops[jump] = Op::Jump(ops.len());
            ops[at] = Op::Branch {
                cond: &branch.cond,
                id: branch.id.as_deref(),
                path,
                otherwise,
            };
        }
    }
    let mut ops = Vec::new();
    emit(&rule.reaction.steps, "", &mut ops);
    ops
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Done,
    Skipped,
    Waiting,
    Failed,
    Pending,
    NotReached,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepProgress {
    pub path: String,
    pub state: StepState,
}

pub fn progress(rule: &Rule, run: &RunState, ended: Option<RunOutcome>) -> Vec<StepProgress> {
    let ops = compile(rule);
    let ended = ended.or(run.finished);
    let stopped_at = match (&run.pending, run.finished, ops.get(run.at)) {
        (Some(pending), _, _) => Some(pending.step.as_str()),
        (None, Some(RunOutcome::Failed | RunOutcome::Abandoned), Some(Op::Run { path, .. })) => {
            Some(path.as_str())
        }
        _ => None,
    };
    let mut arms_not_taken = Vec::new();
    for op in &ops {
        let Op::Branch { path, .. } = op else {
            continue;
        };
        let other = match run.outputs.get(path).and_then(|o| o["outcome"].as_str()) {
            Some("then") => "else",
            Some("else") => "then",
            _ => continue,
        };
        arms_not_taken.push(format!("{path}.{other}."));
    }
    ops.iter()
        .filter_map(|op| match op {
            Op::Run { path, .. } | Op::Branch { path, .. } => Some(path),
            Op::Jump(_) => None,
        })
        .map(|path| {
            let state = if run.outputs.contains_key(path) {
                StepState::Done
            } else if arms_not_taken.iter().any(|arm| path.starts_with(arm)) {
                StepState::Skipped
            } else if stopped_at == Some(path.as_str()) {
                match ended {
                    None => StepState::Waiting,
                    Some(_) => StepState::Failed,
                }
            } else if ended.is_none() {
                StepState::Pending
            } else {
                StepState::NotReached
            };
            StepProgress {
                path: path.clone(),
                state,
            }
        })
        .collect()
}

struct Run<'a> {
    rule: &'a Rule,
    ops: Vec<Op<'a>>,
    state: RunState,
    commands: Vec<Command>,
}

pub fn advance(rule: &Rule, run: &RunState, input: &Input) -> (RunState, Vec<Command>) {
    let mut r = Run {
        rule,
        ops: compile(rule),
        state: run.clone(),
        commands: Vec::new(),
    };
    if r.apply(input) {
        (r.state, r.commands)
    } else {
        (run.clone(), Vec::new())
    }
}

pub fn restart(rule: &Rule, run: &RunState, at_ms: i64) -> (RunState, Vec<Command>) {
    let mut r = Run {
        rule,
        ops: compile(rule),
        state: run.clone(),
        commands: Vec::new(),
    };
    let Some(pending) = run.pending.clone().filter(|_| run.finished.is_none()) else {
        return (run.clone(), Vec::new());
    };
    match rule.reaction.on_restart {
        OnRestart::Abandon => {
            r.cancel(&pending.step);
            r.finish(RunOutcome::Abandoned, Some("berth restarted".to_owned()));
        }
        OnRestart::Resume => {
            r.issue(at_ms);
            for command in &mut r.commands {
                if let (Command::SetTimer { due_at_ms, .. }, Some(due)) =
                    (command, pending.due_at_ms)
                {
                    *due_at_ms = due;
                }
            }
            if pending.due_at_ms.is_some() {
                r.state.pending = Some(pending);
            }
        }
    }
    (r.state, r.commands)
}

impl Run<'_> {
    fn key(&self, step: &str) -> String {
        format!("{}/{step}", self.state.run_id)
    }

    fn context(&self) -> Value {
        let mut steps = serde_json::Map::new();
        for op in &self.ops {
            let (id, path) = match op {
                Op::Run { step, path } => (step.id(), path),
                Op::Branch { id, path, .. } => (*id, path),
                Op::Jump(_) => continue,
            };
            if let (Some(id), Some(output)) = (id, self.state.outputs.get(path)) {
                steps.insert(id.to_owned(), output.clone());
            }
        }
        let Some(event) = self.state.event.as_ref() else {
            return Value::Null;
        };
        let mut here = context(event, Value::Object(steps));
        if let Some(key) = &self.state.work_item {
            here["work_item"] = json!({ "key": key });
        }
        here
    }

    fn apply(&mut self, input: &Input) -> bool {
        if self.state.finished.is_some() {
            return false;
        }
        if let InputKind::Started { event } = &input.kind {
            if self.state.event.is_some() {
                return false;
            }
            self.state.event = Some(event.clone());
            self.go(input.at_ms);
            return true;
        }
        let Some(pending) = self.state.pending.as_mut() else {
            return false;
        };
        let step = match &input.kind {
            InputKind::StepDone { step, .. }
            | InputKind::StepFailed { step, .. }
            | InputKind::TimerDue { step }
            | InputKind::Answered { step, .. }
            | InputKind::Matched { step, .. } => step,
            InputKind::Started { .. } => return false,
        };
        let collected;
        let reply = if pending.reviews.is_empty() {
            &input.kind
        } else {
            let Some(slot @ None) = pending.reviews.get_mut(step) else {
                return false;
            };
            *slot = Some(match &input.kind {
                InputKind::StepDone { output, .. } => Ok(output.clone()),
                InputKind::StepFailed { error, .. } => Err(error.clone()),
                _ => return false,
            });
            if pending.reviews.values().any(Option::is_none) {
                return true;
            }
            let Some(Op::Run {
                step: Step::RunAgent(run),
                ..
            }) = self.ops.get(self.state.at)
            else {
                return false;
            };
            let reviews = pending.reviews.values().flatten();
            collected = match super::reviews::collect(run, reviews) {
                Ok(output) => InputKind::StepDone {
                    step: pending.step.clone(),
                    output,
                },
                Err(error) => InputKind::StepFailed {
                    step: pending.step.clone(),
                    error,
                },
            };
            &collected
        };
        let pending = self.state.pending.take().expect("pending step");
        if pending.reviews.is_empty() && *step != pending.step {
            return false;
        }
        let output = match (reply, pending.awaiting) {
            (InputKind::StepDone { output, .. }, Awaiting::Result) => with_outcome(output, "done"),
            (InputKind::StepFailed { error, .. }, Awaiting::Result) => {
                self.fail(&pending.step, error);
                return true;
            }
            (InputKind::TimerDue { .. }, awaiting) => {
                if pending.due_at_ms.is_some_and(|due| input.at_ms < due) {
                    return false;
                }
                if awaiting == Awaiting::Timer {
                    json!({ "outcome": "elapsed" })
                } else {
                    self.cancel(&pending.step);
                    json!({ "outcome": "timeout" })
                }
            }
            (InputKind::Answered { option, .. }, Awaiting::Answer) => {
                if !self.accepts_answer(option) {
                    return false;
                }
                if pending.due_at_ms.is_some() {
                    self.cancel(&pending.step);
                }
                json!({ "outcome": option })
            }
            (InputKind::Matched { event, .. }, Awaiting::Match) => {
                if !self.wait_matches(event) {
                    return false;
                }
                self.cancel(&pending.step);
                json!({
                    "outcome": "matched",
                    "event": { "id": event.id, "kind": event.kind, "at_ms": event.at_ms },
                    "payload": event.payload,
                })
            }
            _ => return false,
        };
        self.state.outputs.insert(pending.step, output);
        self.state.at += 1;
        self.go(input.at_ms);
        true
    }

    fn current(&self) -> Option<&Step> {
        match self.ops.get(self.state.at) {
            Some(Op::Run { step, .. }) => Some(step),
            _ => None,
        }
    }

    fn accepts_answer(&self, option: &str) -> bool {
        match self.current() {
            Some(Step::Ask(ask)) => {
                ask.options.is_empty() || ask.options.iter().any(|o| o == option)
            }
            _ => false,
        }
    }

    fn wait_matches(&self, event: &RuleEvent) -> bool {
        let Some(Step::Wait(wait)) = self.current() else {
            return false;
        };
        let Some(until) = &wait.until else {
            return false;
        };
        if event.kind != until.on {
            return false;
        }
        let here = self.context();
        let steps = here.get("steps").cloned().unwrap_or(Value::Null);
        until
            .filter
            .as_ref()
            .is_none_or(|filter| holds(&resolve(filter, &here), &context(event, steps)))
    }

    fn go(&mut self, now: i64) {
        loop {
            match self.ops.get(self.state.at) {
                None => {
                    self.finish(RunOutcome::Done, None);
                    return;
                }
                Some(Op::Jump(to)) => self.state.at = *to,
                Some(Op::Branch {
                    cond,
                    path,
                    otherwise,
                    ..
                }) => {
                    let here = self.context();
                    let taken = holds(&resolve(cond, &here), &here);
                    let (path, otherwise) = (path.clone(), *otherwise);
                    self.state.outputs.insert(
                        path,
                        json!({ "outcome": if taken { "then" } else { "else" } }),
                    );
                    self.state.at = if taken { self.state.at + 1 } else { otherwise };
                }
                Some(Op::Run { .. }) => {
                    self.issue(now);
                    return;
                }
            }
        }
    }

    fn issue(&mut self, now: i64) {
        let Some(Op::Run { step, path }) = self.ops.get(self.state.at) else {
            return;
        };
        let (step, path) = (*step, path.clone());
        let key = self.key(&path);
        let here = self.context();
        let mut due = None;
        let mut reviews = BTreeMap::new();
        let awaiting = match step {
            Step::Post(post) => {
                self.commands.push(Command::Post {
                    key,
                    channel: render(&post.channel.0, &here, false),
                    text: render(&post.text.0, &here, false),
                });
                Awaiting::Result
            }
            Step::Ask(ask) => {
                self.commands.push(Command::Ask {
                    key: key.clone(),
                    text: render(&ask.text.0, &here, false),
                    options: ask.options.clone(),
                });
                due = ask.timeout.map(|span| now.saturating_add(span.millis()));
                Awaiting::Answer
            }
            Step::Wait(wait) => {
                if let Some(until) = &wait.until {
                    self.commands.push(Command::Subscribe {
                        key: key.clone(),
                        on: until.on.clone(),
                        filter: until.filter.as_ref().map(|f| resolve(f, &here)),
                    });
                    due = wait.timeout.map(|span| now.saturating_add(span.millis()));
                    Awaiting::Match
                } else {
                    due = wait.for_span.map(|span| now.saturating_add(span.millis()));
                    Awaiting::Timer
                }
            }
            Step::SendPrompt(send) => {
                let to = match &send.to {
                    Target::Agent(id) => Recipient::Agent(id.clone()),
                    Target::AgentOnBranch(branch) => {
                        Recipient::AgentOnBranch(render(&branch.0, &here, false))
                    }
                    Target::NewAgent(new) => Recipient::NewAgent {
                        worktree: new.worktree.clone(),
                        kind: new.kind.clone(),
                    },
                };
                self.commands.push(Command::Dispatch {
                    key,
                    to,
                    text: render(&send.text.0, &here, true),
                });
                Awaiting::Result
            }
            Step::RunAgent(run) => {
                let place = |key, role, stage, harness, model, effort, profile| Command::Place {
                    key,
                    project: render(&run.project.0, &here, false),
                    branch: run
                        .branch
                        .as_ref()
                        .map(|branch| render(&branch.0, &here, false)),
                    base: run.base.as_ref().map(|base| render(&base.0, &here, false)),
                    prompt: render(&run.prompt.0, &here, true),
                    harness,
                    model,
                    effort,
                    profile,
                    fallback: run.fallback.clone(),
                    on: match &run.on {
                        Some(RunOn::Machine(name)) => match render(name, &here, false) {
                            pinned if pinned.trim().is_empty() => RunOn::Label(Vec::new()),
                            pinned => RunOn::Machine(pinned),
                        },
                        Some(on) => on.clone(),
                        None => RunOn::Label(Vec::new()),
                    },
                    isolation: run.isolation,
                    role,
                    stage,
                    semaphores: run.semaphores.clone(),
                    reaches: run.reaches.clone(),
                };
                if run.reviewers.is_empty() {
                    self.commands.push(place(
                        key,
                        run.role.clone(),
                        run.stage.clone(),
                        run.harness.clone(),
                        run.model.clone(),
                        run.effort.clone(),
                        run.profile.clone(),
                    ));
                } else {
                    if let Some(pending) = self.state.pending.take() {
                        reviews = pending.reviews;
                    }
                    for (i, reviewer) in run.reviewers.iter().enumerate() {
                        let number = i + 1;
                        let child = format!("{path}.reviewer.{number}");
                        if reviews.entry(child.clone()).or_default().is_some() {
                            continue;
                        }
                        let target = &reviewer.target;
                        self.commands.push(place(
                            self.key(&child),
                            Some(reviewer.role.clone()),
                            run.stage
                                .as_ref()
                                .map(|stage| format!("{stage}#reviewer-{number}")),
                            Some(target.harness.clone()),
                            target.model.clone(),
                            target.effort.clone(),
                            target.profile.clone(),
                        ));
                    }
                }
                Awaiting::Result
            }
            Step::Transition(transition) => {
                self.commands.push(Command::Transition {
                    key,
                    from: transition.from.clone(),
                    to: transition.to.clone(),
                });
                Awaiting::Result
            }
            Step::Card(card) => {
                let (mut report, mut stage) = match (&card.from, &card.report) {
                    (Some(from), _) => (
                        here["steps"][from.as_str()]["report"].clone(),
                        here["steps"][from.as_str()]["stage"]
                            .as_str()
                            .map(str::to_owned),
                    ),
                    (None, Some(path)) => (
                        super::filter::lookup(&here, &super::ast::Path(path.clone()))
                            .cloned()
                            .unwrap_or(Value::Null),
                        None,
                    ),
                    (None, None) => (Value::Null, None),
                };
                for also in &card.also {
                    let more = super::filter::lookup(&here, &super::ast::Path(also.clone()));
                    if let (Value::Object(report), Some(Value::Object(more))) = (&mut report, more)
                    {
                        for (field, value) in more {
                            report.entry(field.clone()).or_insert_with(|| value.clone());
                        }
                    }
                }
                if card.stage.is_some() {
                    stage = card.stage.clone();
                }
                self.commands.push(Command::Card { key, report, stage });
                Awaiting::Result
            }
            Step::Deliver(deliver) => {
                let from = match &here["steps"][deliver.from.as_str()] {
                    Value::Null => {
                        super::filter::lookup(&here, &super::ast::Path(deliver.from.clone()))
                            .cloned()
                            .unwrap_or(Value::Null)
                    }
                    step => step.clone(),
                };
                let text = |value: &Value| value.as_str().map(str::to_owned);
                self.commands.push(Command::Deliver {
                    key,
                    agent: text(&from["agent"]),
                    machine: text(&from["machine"]),
                    to: deliver.to.clone(),
                    via: deliver.via,
                    title: deliver.title.as_ref().map(|t| render(&t.0, &here, false)),
                    body: deliver.body.as_ref().map(|t| render(&t.0, &here, false)),
                    failed: deliver
                        .require
                        .iter()
                        .filter(|c| !holds(&c.cond, &here))
                        .map(|c| c.name.clone())
                        .collect(),
                });
                Awaiting::Result
            }
            Step::ReplyThreads(reply) => {
                let report = super::filter::lookup(&here, &super::ast::Path(reply.report.clone()))
                    .cloned()
                    .unwrap_or(Value::Null);
                let replied: Vec<&Value> = report["threads"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|t| t["reply"].as_str().is_some_and(|r| !r.trim().is_empty()))
                    .collect();
                let draft = |t: &&&Value| t["draft"].as_bool() == Some(true);
                self.commands.push(Command::ReplyThreads {
                    key,
                    merge_request: report["mr"].clone(),
                    threads: replied
                        .iter()
                        .filter(|t| draft(t) == reply.drafts)
                        .map(|t| (*t).clone())
                        .collect(),
                    waiting: if reply.drafts {
                        0
                    } else {
                        replied.iter().filter(draft).count()
                    },
                });
                Awaiting::Result
            }
            Step::CreateIssues(create) => {
                self.commands.push(Command::CreateIssues {
                    key,
                    parent: render(&create.parent.0, &here, false),
                    slices: super::filter::lookup(&here, &super::ast::Path(create.slices.clone()))
                        .cloned()
                        .unwrap_or(Value::Null),
                });
                Awaiting::Result
            }
            Step::If(_) => return,
        };
        if let Some(due_at_ms) = due {
            self.commands.push(Command::SetTimer {
                key: self.key(&path),
                due_at_ms,
            });
        }
        self.state.pending = Some(Pending {
            step: path,
            awaiting,
            due_at_ms: due,
            reviews,
        });
    }

    fn cancel(&mut self, step: &str) {
        self.commands.push(Command::Cancel {
            key: self.key(step),
        });
    }

    fn fail(&mut self, step: &str, error: &str) {
        let reason = format!("step {step} failed: {error}");
        if self.rule.reaction.on_error == OnError::NotifyOwner {
            self.commands.push(Command::NotifyOwner {
                key: self.key(step),
                text: format!("Rule `{}`: {reason}", self.rule.name),
            });
        }
        self.finish(RunOutcome::Failed, Some(reason));
    }

    fn finish(&mut self, outcome: RunOutcome, reason: Option<String>) {
        self.state.pending = None;
        self.state.finished = Some(outcome);
        self.commands.push(Command::Finish { outcome, reason });
    }
}

fn with_outcome(output: &Value, default: &str) -> Value {
    match output {
        Value::Object(map) if map.contains_key("outcome") => output.clone(),
        Value::Object(map) => {
            let mut map = map.clone();
            map.insert("outcome".to_owned(), json!(default));
            Value::Object(map)
        }
        Value::Null => json!({ "outcome": default }),
        other => json!({ "outcome": default, "value": other }),
    }
}
