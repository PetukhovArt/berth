use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::ast::*;
use super::decide::rule_version;
use super::parse::to_yaml;
use super::template::placeholders;
use crate::watcher::EVENT_KINDS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seg {
    Key(String),
    Index(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub path: Vec<Seg>,
    pub message: String,
}

impl Problem {
    pub fn path_text(&self) -> String {
        path_text(&self.path)
    }
}

fn path_text(path: &[Seg]) -> String {
    let mut out = String::new();
    for seg in path {
        match seg {
            Seg::Key(key) if out.is_empty() => out.push_str(key),
            Seg::Key(key) => {
                out.push('.');
                out.push_str(key);
            }
            Seg::Index(index) => out.push_str(&format!("[{index}]")),
        }
    }
    out
}

pub fn node_of(path: &[Seg]) -> (String, String) {
    let key = |at: usize| match path.get(at) {
        Some(Seg::Key(key)) => Some(key.as_str()),
        _ => None,
    };
    match (key(0), key(1)) {
        (Some("trigger"), _) => return ("trigger".to_owned(), path_text(&path[1..])),
        (Some("reaction"), Some("steps")) if matches!(path.get(2), Some(Seg::Index(_))) => {}
        _ => return ("rule".to_owned(), path_text(path)),
    }
    let mut node = String::new();
    let mut at = 2;
    while let Some(Seg::Index(index)) = path.get(at) {
        node.push_str(&index.to_string());
        at += 1;
        let kind = key(at);
        if kind.is_some() {
            at += 1;
        }
        match key(at) {
            Some(arm @ ("then" | "else"))
                if kind == Some("if") && matches!(path.get(at + 1), Some(Seg::Index(_))) =>
            {
                node.push('.');
                node.push_str(arm);
                node.push('.');
                at += 1;
            }
            _ => break,
        }
    }
    (node, path_text(&path[at..]))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeProblem {
    pub node: String,
    pub field: String,
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checked {
    pub problems: Vec<NodeProblem>,
    pub yaml: String,
    pub version: String,
}

pub fn check(json: &str) -> Checked {
    let rule: Rule = match serde_json::from_str(json) {
        Ok(rule) => rule,
        Err(e) => {
            return Checked {
                problems: vec![NodeProblem {
                    node: "rule".to_owned(),
                    field: String::new(),
                    path: String::new(),
                    message: format!("not a rule: {e}"),
                }],
                yaml: String::new(),
                version: String::new(),
            }
        }
    };
    let problems = validate(&rule)
        .into_iter()
        .map(|problem| {
            let (node, field) = node_of(&problem.path);
            NodeProblem {
                node,
                field,
                path: problem.path_text(),
                message: problem.message,
            }
        })
        .collect();
    Checked {
        problems,
        yaml: to_yaml(&rule),
        version: rule_version(&rule),
    }
}

const EVENT_FIELDS: [&str; 5] = ["id", "kind", "at_ms", "source", "v"];
const SOURCE_FIELDS: [&str; 2] = ["watcher", "instance"];
const RESERVED_OUTCOMES: [&str; 1] = ["timeout"];

pub fn validate(rule: &Rule) -> Vec<Problem> {
    let mut v = Validator {
        at: Vec::new(),
        problems: Vec::new(),
        ids: BTreeSet::new(),
        work_item: rule.trigger.work_item.is_some(),
        personal: rule.scope == Scope::Personal,
    };
    v.rule(rule);
    v.problems
}

struct Validator {
    at: Vec<Seg>,
    problems: Vec<Problem>,
    ids: BTreeSet<String>,
    work_item: bool,
    personal: bool,
}

impl Validator {
    fn key<R>(&mut self, key: &str, f: impl FnOnce(&mut Self) -> R) -> R {
        self.at.push(Seg::Key(key.to_owned()));
        let out = f(self);
        self.at.pop();
        out
    }

    fn index<R>(&mut self, index: usize, f: impl FnOnce(&mut Self) -> R) -> R {
        self.at.push(Seg::Index(index));
        let out = f(self);
        self.at.pop();
        out
    }

    fn report(&mut self, message: impl Into<String>) {
        self.problems.push(Problem {
            path: self.at.clone(),
            message: message.into(),
        });
    }

    fn report_at(&mut self, key: &str, message: impl Into<String>) {
        let message = message.into();
        self.key(key, |v| v.report(message));
    }

    fn rule(&mut self, rule: &Rule) {
        if rule.v != RULE_VERSION {
            self.report_at(
                "v",
                format!(
                    "rule version {} is not one this berth reads; it reads v{RULE_VERSION}",
                    rule.v
                ),
            );
        }
        if rule.name.trim().is_empty() {
            self.report_at("name", "the rule has no name");
        }
        self.key("trigger", |v| v.trigger(&rule.trigger));
        self.key("reaction", |v| v.reaction(&rule.reaction));
    }

    fn trigger(&mut self, trigger: &Trigger) {
        self.key("on", |v| v.event_kind(&trigger.on));
        let fits = match &trigger.source {
            SourceSpec::Any => true,
            SourceSpec::Schedule(_) => trigger.on == "schedule.due",
            SourceSpec::Webhook(_) => trigger.on == "webhook.called",
            SourceSpec::Forge(_) => trigger.on.starts_with("forge."),
            SourceSpec::Blueprint(binding) => {
                trigger.work_item.is_some()
                    && [
                        &binding.workspace,
                        &binding.tracker,
                        &binding.forge,
                        &binding.revision,
                    ]
                    .iter()
                    .all(|value| !value.trim().is_empty())
            }
        };
        if !fits {
            self.report_at(
                "source",
                format!(
                    "a {} source never sends `{}` Events",
                    trigger.source.watcher().unwrap_or("any"),
                    trigger.on
                ),
            );
        }
        if let SourceSpec::Schedule(schedule) = &trigger.source {
            self.key("source", |v| {
                v.key("schedule", |v| {
                    if schedule.at_ms.is_none() && schedule.every.is_none() {
                        v.report("a schedule needs `at_ms`, `every` or both");
                    }
                    if let Some(every) = schedule
                        .every
                        .filter(|every| every.secs < MIN_SCHEDULE_EVERY_SECS)
                    {
                        v.report_at(
                            "every",
                            format!(
                                "`every` is {every}, below the floor of {MIN_SCHEDULE_EVERY_SECS}s"
                            ),
                        );
                    }
                })
            });
        }
        if let Some(filter) = &trigger.filter {
            self.key("filter", |v| v.filter(filter, false));
        }
        if let Some(key) = &trigger.work_item {
            self.key("work_item", |v| v.work_item(&trigger.source, key));
        }
        if let Some(span) = trigger
            .min_interval
            .filter(|span| span.secs < MIN_INTERVAL_FLOOR_SECS)
        {
            self.report_at(
                "min_interval",
                format!("`min_interval` is {span}, below the floor of {MIN_INTERVAL_FLOOR_SECS}s"),
            );
        }
    }

    fn work_item(&mut self, source: &SourceSpec, key: &Template) {
        if matches!(source, SourceSpec::Schedule(_)) {
            self.report("a schedule Event is about no Work Item");
            return;
        }
        match placeholders(&key.0) {
            Err(message) => self.report(message),
            Ok(paths) if paths.is_empty() => self.report(
                "the key reads no `{{path}}` of the Event, so every Event would share one Work Item",
            ),
            Ok(paths) => {
                for path in paths {
                    let of_event = matches!(path.segments().next(), Some("payload" | "event"));
                    if !of_event {
                        self.report(format!("`{}` is not a part of the Event", path.0));
                    } else if let Err(message) = self.path_problem(&path, false) {
                        self.report(message);
                    }
                }
            }
        }
    }

    fn profile(&mut self, run: &RunAgent, harness: Option<&str>, profile: Option<&str>) {
        let Some(profile) = profile else { return };
        if !self.personal
            || run.role.is_none()
            || run
                .isolation
                .is_some_and(|isolation| isolation != crate::machines::Isolation::Host)
        {
            self.report_at(
                "profile",
                "named profiles require a personal role on the owner's host",
            );
        }
        if !crate::AgentKind::is_named_profile(profile)
            || Some(crate::AgentKind::of_provider(profile).as_str()) != harness
        {
            self.report_at("profile", "the named profile must belong to this harness");
        }
    }

    fn agent_target(&mut self, run: &RunAgent, target: &AgentTarget) {
        if !crate::AgentKind::NATIVE
            .iter()
            .any(|kind| kind.as_str() == target.harness)
        {
            self.report_at("harness", "the target needs a native harness");
        }
        self.profile(run, Some(&target.harness), target.profile.as_deref());
    }

    fn state_name(&mut self, key: &str, state: &str) {
        let well_formed = !state.is_empty()
            && state
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !well_formed {
            self.report_at(key, format!("`{state}` may hold only a-z, 0-9 and _"));
        }
    }

    fn event_kind(&mut self, kind: &str) {
        if !EVENT_KINDS.contains(&kind) {
            self.report(format!(
                "`{kind}` is not an Event kind; the kinds are {}",
                EVENT_KINDS.join(", ")
            ));
        }
    }

    fn reaction(&mut self, reaction: &Reaction) {
        if reaction.steps.is_empty() {
            self.report_at("steps", "a Reaction needs at least one step");
        }
        self.key("steps", |v| v.steps(&reaction.steps));
        let count = reaction.step_count();
        if count > MAX_STEPS_IN_REACTION {
            self.report_at(
                "steps",
                format!(
                    "the Reaction has {} steps, more than {MAX_STEPS_IN_REACTION}",
                    count
                ),
            );
        }
    }

    fn steps(&mut self, steps: &[Step]) {
        for (index, step) in steps.iter().enumerate() {
            self.index(index, |v| v.key(step.name(), |v| v.step(step)));
        }
    }

    fn step(&mut self, step: &Step) {
        match step {
            Step::Post(post) => {
                self.template("channel", &post.channel);
                self.template("text", &post.text);
            }
            Step::Ask(ask) => {
                self.template("text", &ask.text);
                let mut seen = BTreeSet::new();
                for (index, option) in ask.options.iter().enumerate() {
                    let problem = if option.trim().is_empty() {
                        Some("an option is empty".to_owned())
                    } else if RESERVED_OUTCOMES.contains(&option.as_str()) {
                        Some(format!("`{option}` is the outcome of an unanswered ask"))
                    } else if !seen.insert(option) {
                        Some(format!("`{option}` is listed twice"))
                    } else {
                        None
                    };
                    if let Some(problem) = problem {
                        self.key("options", |v| v.index(index, |v| v.report(problem)));
                    }
                }
            }
            Step::Wait(wait) => match (&wait.for_span, &wait.until) {
                (Some(_), Some(_)) => self.report("a wait has `for` or `until`, not both"),
                (None, None) => self.report("a wait needs `for` or `until`"),
                (Some(_), None) if wait.timeout.is_some() => {
                    self.report_at("timeout", "a wait `for` a span has no `timeout`")
                }
                (Some(_), None) => {}
                (None, Some(until)) => {
                    if wait.timeout.is_none() {
                        self.report("a wait `until` an Event needs a `timeout`");
                    }
                    self.key("until", |v| {
                        v.key("on", |v| v.event_kind(&until.on));
                        if let Some(filter) = &until.filter {
                            v.key("filter", |v| v.filter(filter, true));
                        }
                    });
                }
            },
            Step::If(branch) => {
                self.key("cond", |v| v.filter(&branch.cond, true));
                if branch.then.is_empty() {
                    self.report_at("then", "`then` needs at least one step");
                }
                let before = self.ids.clone();
                self.key("then", |v| v.steps(&branch.then));
                let after_then = std::mem::replace(&mut self.ids, before);
                self.key("else", |v| v.steps(&branch.otherwise));
                self.ids.extend(after_then);
            }
            Step::SendPrompt(send) => {
                self.key("to", |v| match &send.to {
                    Target::Agent(id) if id.trim().is_empty() => {
                        v.report_at("agent", "the Agent id is empty")
                    }
                    Target::Agent(_) => {}
                    Target::AgentOnBranch(branch) => v.template("agent_on_branch", branch),
                    Target::NewAgent(new) => v.key("new_agent", |v| {
                        if new.worktree.trim().is_empty() {
                            v.report_at("worktree", "the Worktree id is empty");
                        }
                        if let Some(kind) = new.kind.as_ref().filter(|kind| {
                            serde_json::from_value::<crate::AgentKind>(serde_json::Value::String(
                                (*kind).clone(),
                            ))
                            .is_err()
                        }) {
                            v.report_at("kind", format!("`{kind}` is not an Agent Kind"));
                        }
                    }),
                });
                self.template("text", &send.text);
            }
            Step::RunAgent(run) => {
                self.template("project", &run.project);
                if let Some(branch) = &run.branch {
                    self.template("branch", branch);
                }
                if let Some(base) = &run.base {
                    self.template("base", base);
                }
                self.template("prompt", &run.prompt);
                self.profile(run, run.harness.as_deref(), run.profile.as_deref());
                if let Some(target) = &run.fallback {
                    if run.role.is_none() {
                        self.report_at("fallback", "a retry target requires a role");
                    }
                    self.key("fallback", |v| v.agent_target(run, target));
                }
                if let Some(collector) = &run.collector {
                    if run.reviewers.is_empty() {
                        self.report_at("collector", "a collector requires reviewers");
                    }
                    if let Err(message) = collector.check() {
                        self.report_at("collector", message);
                    }
                } else if !run.reviewers.is_empty() {
                    self.report_at("collector", "parallel review requires a collector");
                }
                if !run.reviewers.is_empty() {
                    if !(2..=3).contains(&run.reviewers.len())
                        || run.stage.is_none()
                        || run.follow_roles.is_some()
                    {
                        self.report_at(
                            "reviewers",
                            "parallel review needs a stage, two or three reviewers and no coordinator",
                        );
                    }
                    self.key("reviewers", |v| {
                        for (index, reviewer) in run.reviewers.iter().enumerate() {
                            v.index(index, |v| {
                                if reviewer.role.trim().is_empty() {
                                    v.report_at("role", "the role is empty");
                                }
                                v.agent_target(run, &reviewer.target);
                            });
                        }
                    });
                }
                if let Some(harness) = run.harness.as_ref().filter(|harness| {
                    serde_json::from_value::<crate::AgentKind>(serde_json::Value::String(
                        (*harness).clone(),
                    ))
                    .is_err()
                }) {
                    self.report_at("harness", format!("`{harness}` is not an Agent Kind"));
                }
                if run.role.as_ref().is_some_and(|role| role.trim().is_empty()) {
                    self.report_at("role", "the role is empty");
                }
                if run.semaphores.iter().any(|name| name.trim().is_empty()) {
                    self.report_at("semaphores", "a semaphore has no name");
                }
                if let Some(host) = run
                    .reaches
                    .iter()
                    .find(|host| crate::machines::endpoint(host).is_none())
                {
                    self.report_at("reaches", format!("`{host}` names no host"));
                }
                if let Some(stage) = &run.stage {
                    if run.role.is_none() {
                        self.report_at(
                            "stage",
                            "a `stage` resumes a role's session: name the `role`",
                        );
                    }
                    if !self.work_item {
                        self.report_at(
                            "stage",
                            "a `stage` belongs to a Work Item: the Trigger needs `work_item`",
                        );
                    }
                    self.state_name("stage", stage);
                }
                match &run.on {
                    Some(RunOn::Machine(name)) if name.trim().is_empty() => self.key("on", |v| {
                        v.report_at("machine", "the Machine name is empty")
                    }),
                    Some(RunOn::Label(labels)) if labels.iter().any(|l| l.trim().is_empty()) => {
                        self.key("on", |v| v.report_at("label", "a label is empty"))
                    }
                    _ => {}
                }
            }
            Step::Transition(transition) => {
                if !self.work_item {
                    self.report(
                        "a `transition` moves the run's Work Item: the Trigger needs `work_item`",
                    );
                }
                self.state_name("from", &transition.from);
                self.state_name("to", &transition.to);
                if transition.from == transition.to {
                    self.report_at("to", "`to` is the same state as `from`");
                }
            }
            Step::Deliver(deliver) => {
                let a_path = deliver.from.starts_with("payload.") && !deliver.from.contains("{{");
                if !a_path && !self.ids.contains(&deliver.from) {
                    self.report_at(
                        "from",
                        format!(
                            "`{}` is neither an earlier step id nor a path such as `payload.reports.implement`",
                            deliver.from
                        ),
                    );
                }
                if deliver.to.as_ref().is_some_and(|to| to.trim().is_empty()) {
                    self.report_at("to", "the branch is empty");
                }
                for (index, condition) in deliver.require.iter().enumerate() {
                    self.key("require", |v| {
                        v.index(index, |v| {
                            if condition.name.trim().is_empty() {
                                v.report_at("name", "the condition has no name");
                            }
                            v.key("cond", |v| v.filter(&condition.cond, true));
                        })
                    });
                }
            }
            Step::ReplyThreads(reply) => {
                if reply.report.trim().is_empty() || reply.report.contains("{{") {
                    self.report_at(
                        "report",
                        "name a path such as `steps.fix.report`, not a template",
                    );
                }
            }
            Step::CreateIssues(create) => {
                if create.parent.0.trim().is_empty() {
                    self.report_at("parent", "the parent is empty");
                }
                if create.slices.trim().is_empty() || create.slices.contains("{{") {
                    self.report_at(
                        "slices",
                        "name a path such as `payload.plan.slices`, not a template",
                    );
                }
            }
            Step::Card(card) => {
                if !self.work_item {
                    self.report("a `card` belongs to a Work Item: the Trigger needs `work_item`");
                }
                match (&card.from, &card.report) {
                    (Some(_), Some(_)) | (None, None) => {
                        self.report("a `card` takes either `from` or `report`")
                    }
                    (None, Some(path)) if path.trim().is_empty() || path.contains("{{") => self
                        .report_at(
                            "report",
                            "name a path such as `payload.plan`, not a template",
                        ),
                    _ => {}
                }
                if let Some(id) = &card.from {
                    if !self.ids.contains(id) {
                        self.report_at("from", format!("`{id}` is no earlier step id"));
                    }
                }
                if card
                    .also
                    .iter()
                    .any(|path| path.trim().is_empty() || path.contains("{{"))
                {
                    self.report_at(
                        "also",
                        "name paths such as `payload.reports.implement.report`",
                    );
                }
            }
        }
        if let Some(id) = step.id() {
            self.step_id(id);
        }
    }

    fn step_id(&mut self, id: &str) {
        let well_formed = !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !well_formed {
            self.report_at("id", format!("step id `{id}` may hold only a-z, 0-9 and _"));
        } else if !self.ids.insert(id.to_owned()) {
            self.report_at("id", format!("step id `{id}` is used twice"));
        }
    }

    fn template(&mut self, key: &str, template: &Template) {
        self.key(key, |v| {
            if template.0.trim().is_empty() {
                v.report("the text is empty");
                return;
            }
            match placeholders(&template.0) {
                Err(message) => v.report(message),
                Ok(paths) => {
                    for path in paths {
                        if let Err(message) = v.path_problem(&path, true) {
                            v.report(message);
                        }
                    }
                }
            }
        });
    }

    fn filter(&mut self, filter: &Filter, steps_visible: bool) {
        let path = match filter {
            Filter::All(items) | Filter::Any(items) => {
                let key = if matches!(filter, Filter::All(_)) {
                    "all"
                } else {
                    "any"
                };
                self.key(key, |v| {
                    for (index, item) in items.iter().enumerate() {
                        v.index(index, |v| v.filter(item, steps_visible));
                    }
                });
                return;
            }
            Filter::Not(inner) => {
                self.key("not", |v| v.filter(inner, steps_visible));
                return;
            }
            Filter::Eq(path, _) => ("eq", path),
            Filter::In(path, _) => ("in", path),
            Filter::Glob(path, _) => ("glob", path),
            Filter::Gt(path, _) => ("gt", path),
            Filter::Lt(path, _) => ("lt", path),
            Filter::Exists(path) => ("exists", path),
        };
        let (key, path) = path;
        if let Err(message) = self.path_problem(path, steps_visible) {
            self.key(key, |v| v.report(message));
        }
        let literals: Vec<&str> = match filter {
            Filter::Eq(_, value) => value.as_str().into_iter().collect(),
            Filter::In(_, values) => values.iter().filter_map(|v| v.as_str()).collect(),
            Filter::Glob(_, pattern) => vec![pattern.as_str()],
            _ => Vec::new(),
        };
        for literal in literals {
            let problem = match placeholders(literal) {
                Ok(paths) if paths.is_empty() => None,
                Ok(_) if !steps_visible => {
                    Some("a Trigger filter compares with fixed values, not `{{path}}`".to_owned())
                }
                Ok(paths) => paths
                    .iter()
                    .find_map(|path| self.path_problem(path, true).err()),
                Err(message) => Some(message),
            };
            if let Some(message) = problem {
                self.key(key, |v| v.report(message));
            }
        }
    }

    fn path_problem(&self, path: &Path, steps_visible: bool) -> Result<(), String> {
        let segs: Vec<&str> = path.segments().collect();
        if segs.iter().any(|seg| seg.trim().is_empty()) {
            return Err(format!("`{}` has an empty part", path.0));
        }
        match segs.as_slice() {
            ["payload", ..] => Ok(()),
            ["event"] => Ok(()),
            ["event", field] if EVENT_FIELDS.contains(field) => Ok(()),
            ["event", "source", field] if SOURCE_FIELDS.contains(field) => Ok(()),
            ["event", ..] => Err(format!(
                "`{}` is not a field of the Event; it has {}",
                path.0,
                EVENT_FIELDS.join(", ")
            )),
            ["steps", ..] if !steps_visible => Err(format!(
                "`{}` reads a step, but a Trigger runs before any step",
                path.0
            )),
            ["steps", id, ..] if self.ids.contains(*id) => Ok(()),
            ["steps", id, ..] => Err(format!("no step before this one has the id `{id}`")),
            ["work_item", ..] if !self.work_item => Err(format!(
                "`{}` reads the Work Item, but the Trigger names no `work_item`",
                path.0
            )),
            ["work_item"] | ["work_item", "key"] => Ok(()),
            ["work_item", "state"] if !steps_visible => Ok(()),
            ["work_item", "state"] => Err(
                "only the Trigger filter reads `work_item.state`; a step reads the outcome of its `transition`"
                    .to_owned(),
            ),
            ["work_item", ..] => Err(format!(
                "`{}` is not a field of the Work Item; it has key and state",
                path.0
            )),
            _ => Err(format!(
                "`{}` starts with neither `payload`, `event`, `work_item` nor `steps`",
                path.0
            )),
        }
    }
}
