mod check;
mod compile;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_saphyr::Spanned;

use crate::rules::parse::{locate, yaml_diagnostic, Node};
use crate::rules::validate::{Problem, Seg};
use crate::rules::{Diagnostic, Rule};

pub use compile::{Binding, Runner};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installation {
    pub projects: Vec<ProjectBinding>,
    pub coordinator: Option<Coordinator>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coordinator {
    pub harness: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectBinding {
    pub coordinator: Option<Coordinator>,
    pub project: String,
    pub workspace: String,
    pub tracker: String,
    pub forge: Option<String>,
    #[serde(rename = "override")]
    pub overlay: Option<std::path::PathBuf>,
    #[serde(default)]
    pub team_review: bool,
    pub to: Option<String>,
    #[serde(default)]
    pub semaphores: Vec<String>,
    #[serde(default)]
    pub allow_skip: bool,
}

impl ProjectBinding {
    pub fn runner(&self, default_coordinator: Option<&Coordinator>) -> Result<Runner, String> {
        use crate::tracker::{TrackerKind, TrackerProject};
        let tracker = TrackerProject::parse(&self.tracker)?;
        let forge = self
            .forge
            .as_deref()
            .map(TrackerProject::parse)
            .transpose()?
            .unwrap_or_else(|| tracker.clone());
        if forge.kind == TrackerKind::Jira {
            return Err("a Jira binding needs a GitHub or GitLab forge".into());
        }
        if self.project.trim().is_empty()
            || self.workspace.trim().is_empty()
            || self
                .to
                .as_ref()
                .is_some_and(|s| !self.team_review || s.trim().is_empty())
        {
            return Err("set project and workspace, and use to only with team_review".into());
        }
        Ok(Runner {
            coordinator: self.coordinator.as_ref().or(default_coordinator).cloned(),
            binding: Some(Binding {
                workspace: self.workspace.clone(),
                tracker: tracker.project,
                forge: forge.project,
            }),
            semaphores: self.semaphores.clone(),
            team_review: self.team_review,
            to: self.to.clone(),
            skip_gates: self.allow_skip,
            ..Runner::new(&self.project)
        })
    }
}

pub const SUPPORTED_VERSION: u64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionMode {
    #[default]
    Single,
    PerStage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Blueprint {
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    pub blueprint: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub states: Vec<State>,
    pub stages: Vec<Stage>,
    pub gates: Vec<Gate>,
    pub events: Vec<Event>,
    #[serde(flatten, default)]
    pub extensions: BTreeMap<String, Value>,
}

impl Blueprint {
    pub fn execution(&self) -> Option<(&str, &str)> {
        let value = self.extensions.get("x-execution")?;
        Some((
            value.get("profile")?.as_str()?,
            value.get("start")?.as_str()?,
        ))
    }

    fn coordinator_assets(&self) -> Result<(&str, &str), &'static str> {
        let Some(value) = self.extensions.get("x-coordinator") else {
            return Ok(("flows/factory.md", "blueprints/factory.json"));
        };
        let fields = value
            .as_object()
            .filter(|fields| fields.len() == 2)
            .ok_or("x-coordinator must contain only flow and blueprint")?;
        let path = |key: &str, prefix: &str, extension: &str| {
            let value = fields.get(key)?.as_str()?;
            let name = value.strip_prefix(prefix)?.strip_suffix(extension)?;
            (!name.is_empty()
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')))
            .then_some(value)
        };
        Ok((
            path("flow", "flows/", ".md").ok_or("x-coordinator.flow must be flows/<name>.md")?,
            path("blueprint", "blueprints/", ".json")
                .ok_or("x-coordinator.blueprint must be blueprints/<name>.json")?,
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub id: String,
    pub kind: StateKind,
    pub description: String,
    #[serde(flatten, default)]
    pub extensions: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateKind {
    Work,
    Human,
    End,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stage {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    pub role: String,
    pub report: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub inputs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readers: Option<Vec<String>>,
    pub exits: Vec<Exit>,
    #[serde(flatten, default)]
    pub extensions: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Exit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stay: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rounds: Option<u32>,
    #[serde(flatten, default)]
    pub extensions: BTreeMap<String, Value>,
}

impl Exit {
    fn on_exhausted(&self) -> Option<&str> {
        self.extensions
            .get("x-berth")?
            .get("on_exhausted")?
            .as_str()
    }

    fn asks_owner(&self) -> bool {
        self.ask == Some(true) || (self.rounds.is_some() && self.on_exhausted().is_none())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct When {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    pub field: String,
    #[serde(rename = "in")]
    pub values: Vec<String>,
    #[serde(flatten, default)]
    pub extensions: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    pub state: String,
    pub shows: Vec<String>,
    pub approve: String,
    pub reject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<When>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
    #[serde(flatten, default)]
    pub extensions: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub on: EventOn,
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub states: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<String>,
    #[serde(flatten, default)]
    pub extensions: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventOn {
    #[serde(rename = "ticket.taken")]
    TicketTaken,
    #[serde(rename = "ticket.edited")]
    TicketEdited,
    #[serde(rename = "ticket.closed")]
    TicketClosed,
    #[serde(rename = "mr.returned")]
    MrReturned,
    #[serde(rename = "mr.review_requested")]
    MrReviewRequested,
    #[serde(rename = "mr.merged")]
    MrMerged,
}

impl EventOn {
    pub fn name(self) -> &'static str {
        match self {
            EventOn::TicketTaken => "ticket.taken",
            EventOn::TicketEdited => "ticket.edited",
            EventOn::TicketClosed => "ticket.closed",
            EventOn::MrReturned => "mr.returned",
            EventOn::MrReviewRequested => "mr.review_requested",
            EventOn::MrMerged => "mr.merged",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Blueprint,
    Override,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub origin: Origin,
    pub diagnostic: Diagnostic,
}

struct EntryOrigin {
    list: String,
    merged_index: usize,
    origin: Origin,
    file_index: usize,
}

pub struct Source {
    pub blueprint: Blueprint,
    base_tree: Option<Spanned<Node>>,
    override_tree: Option<Spanned<Node>>,
    entries: Vec<EntryOrigin>,
    root_overrides: BTreeSet<String>,
}

const KEYED_LISTS: [(&str, &str); 3] = [("states", "id"), ("stages", "id"), ("gates", "state")];

fn shape_error(origin: Origin, error: &serde_saphyr::Error) -> Vec<Located> {
    vec![Located {
        origin,
        diagnostic: yaml_diagnostic(error),
    }]
}

pub fn read(text: &str, override_text: Option<&str>) -> Result<Source, Vec<Located>> {
    let base: Value =
        serde_saphyr::from_str(text).map_err(|e| shape_error(Origin::Blueprint, &e))?;
    let mut entries = Vec::new();
    for list in ["states", "stages", "gates", "events"] {
        for i in 0..base[list].as_array().map_or(0, Vec::len) {
            entries.push(EntryOrigin {
                list: list.to_owned(),
                merged_index: i,
                origin: Origin::Blueprint,
                file_index: i,
            });
        }
    }
    let Some(override_text) = override_text else {
        let blueprint =
            serde_saphyr::from_str(text).map_err(|e| shape_error(Origin::Blueprint, &e))?;
        return Ok(Source {
            blueprint,
            base_tree: serde_saphyr::from_str(text).ok(),
            override_tree: None,
            entries,
            root_overrides: BTreeSet::new(),
        });
    };
    let over: Value =
        serde_saphyr::from_str(override_text).map_err(|e| shape_error(Origin::Override, &e))?;
    let mut merged = base;
    let mut root_overrides = BTreeSet::new();
    apply_override(&mut merged, &over, &mut entries, &mut root_overrides);
    let blueprint = serde_json::from_value(merged).map_err(|e| {
        vec![Located {
            origin: Origin::Override,
            diagnostic: Diagnostic {
                line: 0,
                column: 0,
                path: String::new(),
                message: format!("the blueprint with this override is not a blueprint: {e}"),
            },
        }]
    })?;
    Ok(Source {
        blueprint,
        base_tree: serde_saphyr::from_str(text).ok(),
        override_tree: serde_saphyr::from_str(override_text).ok(),
        entries,
        root_overrides,
    })
}

fn merge_extensions(base: &Value, over: &Value) -> Value {
    let mut out = over.clone();
    if let (Some(base_map), Some(out_map)) = (base.as_object(), out.as_object_mut()) {
        for (key, value) in base_map {
            if key.starts_with("x-") && !out_map.contains_key(key) {
                out_map.insert(key.clone(), value.clone());
            }
        }
    }
    out
}

fn apply_override(
    merged: &mut Value,
    over: &Value,
    entries: &mut Vec<EntryOrigin>,
    root_overrides: &mut BTreeSet<String>,
) {
    let Some(fields) = over.as_object() else {
        return;
    };
    for (field, value) in fields {
        let keyed = KEYED_LISTS.iter().find(|(list, _)| list == field);
        match (keyed, field.as_str()) {
            (Some((list, key)), _) => {
                for (file_index, entry) in value.as_array().into_iter().flatten().enumerate() {
                    let Some(items) = merged[*list].as_array_mut() else {
                        continue;
                    };
                    let merged_index = match items.iter().position(|i| i[*key] == entry[*key]) {
                        Some(at) => {
                            items[at] = merge_extensions(&items[at], entry);
                            at
                        }
                        None => {
                            items.push(entry.clone());
                            items.len() - 1
                        }
                    };
                    entries.retain(|e| !(e.list == *list && e.merged_index == merged_index));
                    entries.push(EntryOrigin {
                        list: list.to_string(),
                        merged_index,
                        origin: Origin::Override,
                        file_index,
                    });
                }
            }
            (None, "events") => {
                let replaced: Vec<&Value> = value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|e| &e["on"])
                    .collect();
                let kept = merged["events"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter(|(_, e)| !replaced.contains(&&e["on"]))
                    .map(|(i, e)| (e.clone(), Origin::Blueprint, i));
                let added = value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(|(i, e)| (e.clone(), Origin::Override, i));
                let events: Vec<_> = kept.chain(added).collect();
                entries.retain(|e| e.list != "events");
                for (merged_index, (_, origin, file_index)) in events.iter().enumerate() {
                    entries.push(EntryOrigin {
                        list: "events".into(),
                        merged_index,
                        origin: *origin,
                        file_index: *file_index,
                    });
                }
                merged["events"] = Value::Array(events.into_iter().map(|(e, ..)| e).collect());
            }
            _ => {
                merged[field] = value.clone();
                root_overrides.insert(field.clone());
            }
        }
    }
}

impl Source {
    fn locate(&self, problem: Problem) -> Located {
        let entry = match problem.path.as_slice() {
            [Seg::Key(list), Seg::Index(i), ..] => self
                .entries
                .iter()
                .find(|e| e.list == *list && e.merged_index == *i),
            _ => None,
        };
        let (origin, file_path) = match entry {
            Some(entry) => {
                let mut path = problem.path.clone();
                path[1] = Seg::Index(entry.file_index);
                (entry.origin, path)
            }
            None => {
                let origin = match problem.path.first() {
                    Some(Seg::Key(key)) if self.root_overrides.contains(key) => Origin::Override,
                    _ => Origin::Blueprint,
                };
                (origin, problem.path.clone())
            }
        };
        let tree = match origin {
            Origin::Blueprint => self.base_tree.as_ref(),
            Origin::Override => self.override_tree.as_ref(),
        };
        let path_text = problem.path_text();
        let mut diagnostic = locate(
            tree,
            Problem {
                path: file_path,
                message: problem.message,
            },
        );
        diagnostic.path = path_text;
        Located { origin, diagnostic }
    }

    pub fn check(&self, repository: Option<&std::path::Path>) -> Vec<Located> {
        check::check(&self.blueprint, repository)
            .into_iter()
            .map(|problem| self.locate(problem))
            .collect()
    }

    pub fn compile(&self, runner: &Runner) -> Result<Vec<Rule>, Vec<Located>> {
        compile::compile(&self.blueprint, runner)
            .map_err(|problems| problems.into_iter().map(|p| self.locate(p)).collect())
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
