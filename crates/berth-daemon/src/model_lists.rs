use crate::acp::providers::{native_enabled, resolve_enabled, ProvidersConfig};
use berth_core::acp::{ConfigOption, OptionCategory};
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
    efforts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct List {
    models: Vec<Model>,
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
        let mut lists = self.by_provider.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(before) = lists.get(provider) {
            keep_efforts_of_other_models(&mut models, &before.models);
            if before.models == models {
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
                let (source, models, updated_at_ms) = match lists.get(&provider) {
                    Some(list) => ("session", list.models.clone(), Some(list.updated_at_ms)),
                    None => {
                        let models = builtin_models(kind);
                        let source = if models.is_empty() { "none" } else { "builtin" };
                        (source, models, None)
                    }
                };
                json!({
                    "provider": provider,
                    "kind": kind.as_str(),
                    "source": source,
                    "updated_at_ms": updated_at_ms,
                    "models": models,
                })
            })
            .collect();
        json!({ "providers": rows })
    }
}

fn save(path: &Path, lists: &BTreeMap<String, List>) -> std::io::Result<()> {
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, serde_json::to_vec(lists)?)?;
    std::fs::rename(&temp, path)
}

fn keep_efforts_of_other_models(models: &mut [Model], before: &[Model]) {
    for model in models.iter_mut().filter(|m| m.efforts.is_empty()) {
        if let Some(known) = before.iter().find(|m| m.model == model.model) {
            model.efforts = known.efforts.clone();
        }
    }
}

fn builtin_models(kind: AgentKind) -> Vec<Model> {
    crate::acp::builtin_models(kind)
        .into_iter()
        .map(|m| Model {
            model: m.value,
            name: m.name,
            efforts: m.efforts,
        })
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
}
