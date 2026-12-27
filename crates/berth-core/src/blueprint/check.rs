use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use super::{Blueprint, StateKind, When, SUPPORTED_VERSION};
use crate::rules::validate::{Problem, Seg};
use crate::{machines::Isolation, AgentKind};

pub(super) const RUNNER_INPUTS: [&str; 6] =
    ["ticket", "decisions", "answers", "worktree", "rules", "mr"];
pub(super) const CLOSED: &str = "closed";

fn is_identifier(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

struct Checker<'a> {
    blueprint: &'a Blueprint,
    problems: Vec<Problem>,
}

fn path(segs: &[(&str, Option<usize>)]) -> Vec<Seg> {
    let mut out = Vec::new();
    for (key, index) in segs {
        out.push(Seg::Key((*key).to_owned()));
        if let Some(index) = index {
            out.push(Seg::Index(*index));
        }
    }
    out
}

impl Checker<'_> {
    fn report(&mut self, at: Vec<Seg>, message: String) {
        self.problems.push(Problem { path: at, message });
    }

    fn state_kind(&self, id: &str) -> Option<StateKind> {
        self.blueprint
            .states
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.kind)
    }

    fn has_stage(&self, id: &str) -> bool {
        self.blueprint.stages.iter().any(|s| s.id == id)
    }

    fn state(&mut self, at: Vec<Seg>, id: &str) {
        if self.state_kind(id).is_none() {
            self.report(at, format!("`{id}` is no state of this blueprint"));
        }
    }

    fn stage(&mut self, at: Vec<Seg>, id: &str) {
        if !self.has_stage(id) {
            self.report(at, format!("`{id}` is no stage of this blueprint"));
        }
    }

    fn extensions(&mut self, at: &[Seg], ext: &BTreeMap<String, Value>) {
        for key in ext.keys() {
            if !key.starts_with("x-") {
                let mut key_at = at.to_vec();
                key_at.push(Seg::Key(key.clone()));
                self.report(
                    key_at,
                    format!("unknown field `{key}`; extension keys must start with `x-`"),
                );
            }
        }
    }

    fn stage_berth_hints(&mut self, at: &[Seg], value: &Value) {
        let mut berth_at = at.to_vec();
        berth_at.push(Seg::Key("x-berth".into()));
        let Some(map) = value.as_object() else {
            self.report(berth_at, "`x-berth` must be an object".into());
            return;
        };
        if let Some(machine) = map.get("machine") {
            if !machine
                .as_str()
                .is_some_and(|s| !s.trim().is_empty() && !s.contains("{{"))
            {
                self.report(berth_at.clone(), "`machine` must name a Machine".into());
            }
        }
        let reviewers = map.get("reviewers").and_then(Value::as_array);
        if map.contains_key("reviewers")
            && !reviewers.is_some_and(|roles| (2..=3).contains(&roles.len()))
        {
            self.report(
                berth_at.clone(),
                "a review panel needs two or three reviewers".into(),
            );
        }
        for target in map
            .get("agent")
            .into_iter()
            .chain(map.get("fallback"))
            .chain(reviewers.into_iter().flatten())
        {
            let kind = target["harness"].as_str().and_then(AgentKind::parse);
            if !kind.is_some_and(|k| AgentKind::NATIVE.contains(&k)) {
                self.report(
                    berth_at.clone(),
                    "choose a supported harness for each agent".into(),
                );
            }
            if let Some(profile) = target.get("profile").filter(|p| !p.is_null()) {
                if !profile.as_str().is_some_and(|id| {
                    AgentKind::is_named_profile(id) && Some(AgentKind::of_provider(id)) == kind
                }) || map.get("isolation").is_some_and(|i| i != "host")
                {
                    self.report(
                        berth_at.clone(),
                        "an account must match its harness and run on the host".into(),
                    );
                }
            }
        }
        if let Some(semaphores) = map.get("semaphores") {
            let mut sem_at = berth_at.clone();
            sem_at.push(Seg::Key("semaphores".into()));
            match semaphores.as_array() {
                None => self.report(
                    sem_at,
                    "`x-berth.semaphores` must be an array of strings".into(),
                ),
                Some(items) => {
                    for (i, item) in items.iter().enumerate() {
                        if !item.as_str().is_some_and(|s| !s.trim().is_empty()) {
                            let mut item_at = sem_at.clone();
                            item_at.push(Seg::Index(i));
                            self.report(
                                item_at,
                                "`x-berth.semaphores` entries must be non-empty strings".into(),
                            );
                        }
                    }
                }
            }
        }
        if let Some(isolation) = map.get("isolation") {
            let mut iso_at = berth_at.clone();
            iso_at.push(Seg::Key("isolation".into()));
            let valid = serde_json::from_value::<Isolation>(isolation.clone()).is_ok();
            if !valid {
                self.report(
                    iso_at,
                    "`x-berth.isolation` must be `host`, `container` or `sandbox`".into(),
                );
            }
        }
    }

    fn when(&mut self, at: Vec<Seg>, when: &When) {
        self.extensions(&at, &when.extensions);
        if let Some(stage) = &when.stage {
            let mut at = at.clone();
            at.push(Seg::Key("stage".into()));
            self.stage(at, stage);
        }
    }

    fn unique<'b>(&mut self, list: &str, ids: impl Iterator<Item = &'b str>) {
        let mut seen = BTreeSet::new();
        for (i, id) in ids.enumerate() {
            if !seen.insert(id) {
                self.report(path(&[(list, Some(i))]), format!("`{id}` is named twice"));
            }
        }
    }
}

fn report_schema(repository: &Path, report: &str) -> bool {
    repository.join(report).is_file()
}

pub(super) fn check(blueprint: &Blueprint, repository: Option<&Path>) -> Vec<Problem> {
    let mut c = Checker {
        blueprint,
        problems: Vec::new(),
    };
    if blueprint.blueprint != SUPPORTED_VERSION {
        c.report(
            path(&[("blueprint", None)]),
            format!(
                "blueprint version {} is not one this Berth compiles: it reads version {SUPPORTED_VERSION}",
                blueprint.blueprint
            ),
        );
    }
    c.extensions(&[], &blueprint.extensions);
    if blueprint.extensions.contains_key("x-execution")
        && !blueprint.execution().is_some_and(|(profile, start)| {
            is_identifier(profile) && blueprint.states.iter().any(|state| state.id == start)
        })
    {
        c.report(
            path(&[("x-execution", None)]),
            "expected a profile of up to 64 letters, digits, `-` or `_` and an existing start state".into(),
        );
    }
    if let Err(message) = blueprint.coordinator_assets() {
        c.report(path(&[("x-coordinator", None)]), message.into());
    }
    c.unique("states", blueprint.states.iter().map(|s| s.id.as_str()));
    c.unique("stages", blueprint.stages.iter().map(|s| s.id.as_str()));
    c.unique("gates", blueprint.gates.iter().map(|g| g.state.as_str()));
    let mut asks = false;
    for (si, stage) in blueprint.stages.iter().enumerate() {
        let stage_at = path(&[("stages", Some(si))]);
        c.extensions(&stage_at, &stage.extensions);
        if let Some(hints) = stage.extensions.get("x-berth") {
            c.stage_berth_hints(&stage_at, hints);
            if hints.get("reviewers").is_some()
                && !stage
                    .extensions
                    .get("x-collector")
                    .is_some_and(Value::is_object)
            {
                c.report(
                    stage_at.clone(),
                    "a review panel requires x-collector".into(),
                );
            }
        }
        let at = |field: &str, index: Option<usize>| path(&[("stages", Some(si)), (field, index)]);
        if let Some(state) = &stage.state {
            match c.state_kind(state) {
                None => c.report(
                    at("state", None),
                    format!("`{state}` is no state of this blueprint"),
                ),
                Some(StateKind::Work) => {}
                Some(_) => c.report(
                    at("state", None),
                    format!("`{state}` is not a work state, so no stage runs in it"),
                ),
            }
            let first = blueprint
                .stages
                .iter()
                .position(|s| s.state.as_deref() == Some(state));
            if first != Some(si) {
                c.report(
                    at("state", None),
                    format!("another stage already runs in `{state}`"),
                );
            }
        }
        let well_formed = stage
            .role
            .split_once(':')
            .is_some_and(|(ns, name)| !ns.is_empty() && !name.is_empty());
        if !well_formed {
            c.report(
                at("role", None),
                format!("`{}` is no role: a role is `<harness>:<name>`", stage.role),
            );
        } else if let Some(repository) = repository {
            if !report_schema(repository, &stage.report) {
                c.report(
                    at("role", None),
                    format!(
                        "role `{}` is unknown: its report schema `{}` is not in the blueprint's repository",
                        stage.role, stage.report
                    ),
                );
            }
        }
        for (ii, input) in stage.inputs.iter().enumerate() {
            if RUNNER_INPUTS.contains(&input.as_str()) {
                continue;
            }
            match blueprint.stages.iter().find(|s| s.id == *input) {
                None => c.report(
                    at("inputs", Some(ii)),
                    format!(
                        "`{input}` is neither a stage nor one of {}",
                        RUNNER_INPUTS.join(", ")
                    ),
                ),
                Some(source) => {
                    let hidden = source
                        .readers
                        .as_ref()
                        .is_some_and(|readers| !readers.contains(&stage.id));
                    if hidden {
                        c.report(
                            at("inputs", Some(ii)),
                            format!("the report of `{input}` reaches only its `readers`"),
                        );
                    }
                }
            }
        }
        for (ri, reader) in stage.readers.iter().flatten().enumerate() {
            c.stage(at("readers", Some(ri)), reader);
        }
        if stage.exits.is_empty() {
            c.report(at("exits", None), "a stage needs at least one exit".into());
        }
        for (ei, exit) in stage.exits.iter().enumerate() {
            let exit_at = at("exits", Some(ei));
            c.extensions(&exit_at, &exit.extensions);
            let moves = [
                exit.to.is_some(),
                exit.ask == Some(true),
                exit.stay == Some(true),
            ];
            if moves.iter().filter(|m| **m).count() != 1 {
                c.report(
                    exit_at.clone(),
                    "an exit moves the ticket `to` a state, `ask`s the owner or lets it `stay`: one of them".into(),
                );
            }
            if let Some(to) = &exit.to {
                let mut to_at = exit_at.clone();
                to_at.push(Seg::Key("to".into()));
                c.state(to_at, to);
            }
            if let Some(when) = &exit.when {
                let mut when_at = exit_at.clone();
                when_at.push(Seg::Key("when".into()));
                c.when(when_at, when);
            }
            if exit.rounds == Some(0) {
                let mut rounds_at = exit_at.clone();
                rounds_at.push(Seg::Key("rounds".into()));
                c.report(rounds_at, "`rounds` is at least 1".into());
            }
            if exit
                .extensions
                .get("x-berth")
                .is_some_and(|v| v.get("on_exhausted").is_some())
            {
                let mut exhausted_at = exit_at.clone();
                exhausted_at.extend([Seg::Key("x-berth".into()), Seg::Key("on_exhausted".into())]);
                match exit.on_exhausted() {
                    Some(target)
                        if exit.rounds.is_some()
                            && exit.to.is_some()
                            && Some(target) != stage.state.as_deref()
                            && Some(target) != exit.to.as_deref() =>
                    {
                        c.state(exhausted_at, target)
                    }
                    _ => c.report(
                        exhausted_at,
                        "choose a different state after a transition reaches its iteration limit"
                            .into(),
                    ),
                }
            }
            asks |= exit.asks_owner();
        }
    }
    for (gi, gate) in blueprint.gates.iter().enumerate() {
        let gate_at = path(&[("gates", Some(gi))]);
        c.extensions(&gate_at, &gate.extensions);
        let at = |field: &str, index: Option<usize>| path(&[("gates", Some(gi)), (field, index)]);
        match c.state_kind(&gate.state) {
            None => c.report(
                at("state", None),
                format!("`{}` is no state of this blueprint", gate.state),
            ),
            Some(StateKind::Human) => {}
            Some(_) => c.report(
                at("state", None),
                format!(
                    "`{}` is not a human state, so no gate waits in it",
                    gate.state
                ),
            ),
        }
        if gate.shows.is_empty() && blueprint.session != Some(super::SessionMode::Single) {
            c.report(
                at("shows", None),
                "a per-stage gate requires a report".into(),
            );
        }
        for (i, shown) in gate.shows.iter().enumerate() {
            c.stage(at("shows", Some(i)), shown);
        }
        c.state(at("approve", None), &gate.approve);
        c.state(at("reject", None), &gate.reject);
        if gate.skip.is_some() && gate.when.is_some() {
            c.report(
                at("when", None),
                "a gate cannot set both `skip` and `when`".into(),
            );
        }
        if let Some(skip) = &gate.skip {
            c.when(at("skip", None), skip);
        }
        if let Some(when) = &gate.when {
            if when.stage.as_deref().is_some_and(|s| !s.is_empty()) {
                c.when(at("when", None), when);
            } else {
                let when_at = at("when", None);
                c.extensions(&when_at, &when.extensions);
                let mut stage_at = when_at;
                stage_at.push(Seg::Key("stage".into()));
                c.report(
                    stage_at,
                    "a gate `when` must name the `stage` whose report it checks".into(),
                );
            }
        }
    }
    for (si, state) in blueprint.states.iter().enumerate() {
        let state_at = path(&[("states", Some(si))]);
        c.extensions(&state_at, &state.extensions);
        if state.kind == StateKind::Human && !blueprint.gates.iter().any(|g| g.state == state.id) {
            c.report(
                state_at,
                format!("the human state `{}` has no gate", state.id),
            );
        }
    }
    for (ei, event) in blueprint.events.iter().enumerate() {
        let event_at = path(&[("events", Some(ei))]);
        c.extensions(&event_at, &event.extensions);
        let at = |field: &str, index: Option<usize>| path(&[("events", Some(ei)), (field, index)]);
        for (i, state) in event.states.iter().flatten().enumerate() {
            c.state(at("in", Some(i)), state);
        }
        let acts = [
            event.to.is_some(),
            event.stage.is_some(),
            event.ask.is_some(),
        ];
        if acts.iter().filter(|a| **a).count() != 1 {
            c.report(
                path(&[("events", Some(ei))]),
                "an event moves the ticket `to` a state, starts a `stage` or puts an `ask`: one of them"
                    .into(),
            );
        }
        if let Some(to) = &event.to {
            c.state(at("to", None), to);
        }
        if let Some(stage) = &event.stage {
            c.stage(at("stage", None), stage);
        }
    }
    if asks && c.state_kind(CLOSED) != Some(StateKind::End) {
        c.report(
            path(&[("states", None)]),
            format!("an exit asks the owner, whose `close` ends the ticket in an end state `{CLOSED}` that is missing"),
        );
    }
    c.problems
}
