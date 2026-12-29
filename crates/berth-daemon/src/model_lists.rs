use crate::acp::providers::{native_enabled, resolve_enabled, ProvidersConfig};
use berth_core::acp::{Applies, Choice, ConfigOption, OptionCategory};
use berth_core::AgentKind;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Model {
    model: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    efforts: Vec<String>,
}

const ORCHESTRATOR_OPTION_IDS: &[&str] = &["orchestrator_planner", "orchestrator_executor"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct List {
    models: Vec<Model>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    extra_options: Vec<ConfigOption>,
    updated_at_ms: i64,
}

#[derive(Default)]
pub struct ModelLists {
    path: Option<PathBuf>,
    by_provider: Mutex<BTreeMap<String, List>>,
}

impl ModelLists {
    pub fn at(path: &Path) -> Self {
        let by_provider = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path: Some(path.to_path_buf()),
            by_provider: Mutex::new(by_provider),
        }
    }

    pub fn record(&self, provider: &str, options: &[ConfigOption]) {
        let mut models = offered(options);
        if models.is_empty() {
            return;
        }
        let mut extra_options = extra(options);
        let mut lists = self.by_provider.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(before) = lists.get(provider) {
            keep_efforts_of_other_models(&mut models, &before.models);
            if extra_options.is_empty() && !before.extra_options.is_empty() {
                extra_options = before.extra_options.clone();
            }
            if before.models == models && before.extra_options == extra_options {
                return;
            }
        }
        let updated_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        lists.insert(
            provider.to_owned(),
            List {
                models,
                extra_options,
                updated_at_ms,
            },
        );
        if let Some(path) = &self.path {
            if let Err(e) = save(path, &lists) {
                tracing::warn!(error = %e, "couldn't save the model lists");
            }
        }
    }

    pub fn document(&self, config: &ProvidersConfig) -> Value {
        let lists = self.by_provider.lock().unwrap_or_else(|e| e.into_inner());
        let native = AgentKind::NATIVE
            .into_iter()
            .filter(|kind| native_enabled(config, *kind))
            .map(|kind| kind.as_str().to_owned());
        let reported = lists
            .keys()
            .filter(|id| resolve_enabled(config, id).is_ok())
            .cloned();
        let providers: BTreeSet<String> = native.chain(reported).collect();
        let rows: Vec<Value> = providers
            .into_iter()
            .map(|provider| {
                let kind = AgentKind::of_provider(&provider);
                let (source, models, extra_options, updated_at_ms) = match lists.get(&provider) {
                    Some(list) => (
                        "session",
                        list.models.clone(),
                        list.extra_options.clone(),
                        Some(list.updated_at_ms),
                    ),
                    None => {
                        let models = builtin_models(kind);
                        let source = if models.is_empty() { "none" } else { "builtin" };
                        (source, models, Vec::new(), None)
                    }
                };
                json!({
                    "provider": provider,
                    "kind": kind.as_str(),
                    "source": source,
                    "updated_at_ms": updated_at_ms,
                    "models": models,
                    "extra_options": extra_options,
                })
            })
            .collect();
        let profiles: Vec<_> = crate::acp::providers::chat_profiles(config)
            .map(|p| json!({"id": p.id, "name": p.name, "kind": AgentKind::of_provider(&p.id)}))
            .collect();
        json!({ "providers": rows, "profiles": profiles })
    }

    pub fn cached_options(
        &self,
        provider: &str,
        current_model: Option<&str>,
        current_effort: Option<&str>,
    ) -> Vec<ConfigOption> {
        let recorded = self
            .by_provider
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(provider)
            .map(|list| list.models.clone())
            .filter(|models| !models.is_empty());
        let mut models =
            recorded.unwrap_or_else(|| builtin_models(AgentKind::of_provider(provider)));
        let remembered_model = current_model.map(str::trim).filter(|m| !m.is_empty());
        let chosen_model = match remembered_model {
            Some(model) => model.to_string(),
            None => match models.first() {
                Some(first) => first.model.clone(),
                None => return Vec::new(),
            },
        };
        if !models.iter().any(|entry| entry.model == chosen_model) {
            models.insert(
                0,
                Model {
                    model: chosen_model.clone(),
                    name: chosen_model.clone(),
                    description: None,
                    efforts: Vec::new(),
                },
            );
        }
        let choices = models
            .iter()
            .map(|entry| Choice {
                value: entry.model.clone(),
                name: entry.name.clone(),
                description: entry.description.clone(),
                efforts: entry.efforts.clone(),
            })
            .collect();
        let mut options = vec![ConfigOption {
            id: "model".into(),
            name: "Model".into(),
            category: OptionCategory::Model,
            current: chosen_model.clone(),
            choices,
            applies: Applies::default(),
        }];
        let efforts = models
            .iter()
            .find(|entry| entry.model == chosen_model)
            .map(|entry| entry.efforts.as_slice())
            .unwrap_or_default();
        if !efforts.is_empty() {
            let effort_current = current_effort
                .map(str::trim)
                .filter(|wanted| !wanted.is_empty())
                .and_then(|wanted| {
                    efforts
                        .iter()
                        .find(|candidate| candidate.eq_ignore_ascii_case(wanted))
                })
                .or_else(|| {
                    efforts
                        .iter()
                        .find(|candidate| candidate.as_str() == "medium")
                })
                .unwrap_or(&efforts[0])
                .clone();
            options.push(ConfigOption {
                id: "effort".into(),
                name: "Effort".into(),
                category: OptionCategory::ThoughtLevel,
                current: effort_current,
                choices: efforts
                    .iter()
                    .map(|effort| Choice {
                        value: effort.clone(),
                        name: effort.clone(),
                        description: None,
                        efforts: Vec::new(),
                    })
                    .collect(),
                applies: Applies::default(),
            });
        }
        options
    }
}

fn save(path: &Path, lists: &BTreeMap<String, List>) -> std::io::Result<()> {
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, serde_json::to_vec(lists)?)?;
    std::fs::rename(&temp, path)
}

fn keep_efforts_of_other_models(models: &mut [Model], before: &[Model]) {
    for model in models.iter_mut() {
        if let Some(known) = before.iter().find(|m| m.model == model.model) {
            if model.efforts.is_empty() {
                model.efforts = known.efforts.clone();
            }
            if model.description.is_none() {
                model.description = known.description.clone();
            }
        }
    }
}

fn builtin_models(kind: AgentKind) -> Vec<Model> {
    crate::acp::builtin_models(kind)
        .into_iter()
        .map(|m| Model {
            model: m.value,
            name: m.name,
            description: m.description,
            efforts: m.efforts,
        })
        .collect()
}

fn extra(options: &[ConfigOption]) -> Vec<ConfigOption> {
    options
        .iter()
        .filter(|option| ORCHESTRATOR_OPTION_IDS.contains(&option.id.as_str()))
        .cloned()
        .collect()
}

fn offered(options: &[ConfigOption]) -> Vec<Model> {
    let of = |category| options.iter().find(|o| o.category == category);
    let Some(models) = of(OptionCategory::Model) else {
        return Vec::new();
    };
    let current_efforts: Vec<String> = of(OptionCategory::ThoughtLevel)
        .map(|o| o.choices.iter().map(|c| c.value.clone()).collect())
        .unwrap_or_default();
    models
        .choices
        .iter()
        .map(|choice| Model {
            model: choice.value.clone(),
            name: choice.name.clone(),
            description: choice.description.clone(),
            efforts: if choice.efforts.is_empty() && choice.value == models.current {
                current_efforts.clone()
            } else {
                choice.efforts.clone()
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use berth_core::acp::Choice;

    fn option(category: OptionCategory, current: &str, values: &[&str]) -> ConfigOption {
        ConfigOption {
            id: current.into(),
            name: current.into(),
            category,
            current: current.into(),
            choices: values
                .iter()
                .map(|v| Choice {
                    value: (*v).into(),
                    name: (*v).into(),
                    description: None,
                    efforts: Vec::new(),
                })
                .collect(),
            applies: Default::default(),
        }
    }

    fn row<'a>(document: &'a Value, provider: &str) -> &'a Value {
        document["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["provider"] == provider)
            .unwrap()
    }

    #[test]
    fn a_reported_list_survives_a_restart_and_keeps_efforts_across_model_switches() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let lists = ModelLists::at(&path);
        for (model, effort) in [("a", "high"), ("b", "low")] {
            lists.record(
                "grok",
                &[
                    option(OptionCategory::Model, model, &["a", "b"]),
                    option(OptionCategory::ThoughtLevel, effort, &[effort]),
                ],
            );
        }
        let document = ModelLists::at(&path).document(&ProvidersConfig::default());
        let grok = row(&document, "grok");
        assert_eq!(grok["source"], "session");
        assert_eq!(grok["models"][0]["efforts"], json!(["high"]));
        assert_eq!(grok["models"][1]["efforts"], json!(["low"]));
        assert_eq!(row(&document, "claude")["source"], "builtin");
        assert_eq!(row(&document, "codex")["source"], "none");
    }

    #[test]
    fn cached_options_hydrate_cold_sessions_from_recorded_or_remembered_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        let lists = ModelLists::at(&path);
        lists.record(
            "antigravity",
            &[
                option(
                    OptionCategory::Model,
                    "gemini-3-pro",
                    &["gemini-3-pro", "gemini-4-neon"],
                ),
                option(
                    OptionCategory::ThoughtLevel,
                    "high",
                    &["low", "medium", "high"],
                ),
            ],
        );
        let hydrated =
            ModelLists::at(&path).cached_options("antigravity", Some("gemini-3-pro"), Some("HIGH"));
        assert_eq!(hydrated.len(), 2);
        assert_eq!(hydrated[0].category, OptionCategory::Model);
        assert_eq!(hydrated[0].current, "gemini-3-pro");
        assert_eq!(hydrated[0].choices.len(), 2);
        assert_eq!(hydrated[1].category, OptionCategory::ThoughtLevel);
        assert_eq!(hydrated[1].current, "high");

        let cold = ModelLists::at(&path).cached_options(
            "antigravity",
            Some("custom-remembered-model"),
            None,
        );
        assert_eq!(cold.len(), 1);
        assert_eq!(cold[0].current, "custom-remembered-model");
        assert_eq!(cold[0].choices.len(), 3);
    }
}
