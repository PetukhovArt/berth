use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use berth_core::blueprint::{self, Blueprint, Coordinator, ProjectBinding};
use berth_core::git_remote::GitRemote;
use berth_core::platform::NoWindow;
use berth_core::rules::{Rule, SourceSpec};
use berth_core::tracker::{Mirror, TaskLink, TrackerBinding, TrackerProject};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::settings::{berth_config_object, berth_config_write};

const FACTORY_PROFILE_KEY: &str = "factory_profile";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredBlueprint {
    pub path: String,
    pub name: String,
    pub profile: String,
    pub snapshot: bool,
    pub revision: Option<String>,
    pub blueprint: Blueprint,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FactorySetupInfo {
    pub profiles: BTreeMap<String, String>,
    pub blueprints: Vec<DiscoveredBlueprint>,
    pub detected_trackers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryProjectInput {
    pub workspace: String,
    pub project: String,
    pub revision: Option<String>,
    pub installed_semaphores: Option<Vec<String>>,
    #[serde(default)]
    pub allow_skip: bool,
    pub tracker: String,
    pub forge: Option<String>,
    pub label: Option<String>,
    pub mirror_labels: bool,
    pub mirror_comments: bool,
    pub profile: String,
    pub blueprint_path: Option<String>,
    pub blueprint: Option<Blueprint>,
    pub harness: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub team_review: bool,
    pub base: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompiledFactoryProject {
    pub tracker_binding: TrackerBinding,
    pub rules: Vec<Rule>,
    pub intake_rule_name: String,
    pub revision: String,
    pub blueprint_path: String,
}

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn read_blueprint(path: &Path) -> Result<(blueprint::Source, Option<String>, Value), String> {
    let raw = std::fs::read_to_string(path).map_err(|error| {
        crate::host_text!(
            "factoryBlueprintRead",
            path = path.display().to_string(),
            reason = error.to_string()
        )
    })?;
    let parsed = serde_json::from_str::<Value>(&raw).unwrap_or_default();
    let base = parsed["blueprint"].as_str();
    let source = decode_blueprint(base.unwrap_or(&raw), parsed["override"].as_str())?;
    let revision = base.and_then(|_| {
        let revision = path.file_stem()?.to_str()?;
        let scope = &parsed["rules"][0]["trigger"]["source"]["blueprint"];
        (revision.len() == 64
            && revision.bytes().all(|c| c.is_ascii_hexdigit())
            && scope["revision"] == revision)
            .then(|| revision.to_owned())
    });
    Ok((source, revision, parsed))
}

fn installed_step<'a>(snapshot: &'a Value, name: &str, revision: &str) -> Option<&'a Value> {
    let suffix = format!(": {name} {revision}");
    let rule = snapshot["rules"].as_array()?.iter().find(|rule| {
        rule["trigger"]["on"] == "work_item.entered"
            && rule["name"].as_str().is_some_and(|s| s.ends_with(&suffix))
    })?;
    rule.pointer("/reaction/steps/0")
}

fn project_semaphores(
    revision: Option<&str>,
    workspace: &str,
    project: &str,
    fallback: Option<Vec<String>>,
) -> Result<Vec<String>, String> {
    let Some(revision) = revision else {
        return Ok(Vec::new());
    };
    let invalid = || {
        crate::host_text!(
            "factoryBlueprintInvalid",
            reason = "invalid installed revision"
        )
    };
    if revision.len() != 64 || !revision.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    let path = berth_core::paths::data_dir()
        .join("blueprints")
        .join(format!("{revision}.json"));
    if !path.try_exists().map_err(|_| invalid())? {
        return fallback.ok_or_else(invalid);
    }
    let (source, found, snapshot) = read_blueprint(&path)?;
    if found.as_deref() != Some(revision)
        || snapshot["rules"][0]["trigger"]["source"]["blueprint"]["workspace"] != workspace
        || !snapshot["rules"].as_array().is_some_and(|rules| {
            rules
                .iter()
                .any(|rule| rule["reaction"]["steps"][0]["run_agent"]["project"] == project)
        })
    {
        return Err(invalid());
    }
    if let Some(names) = snapshot.get("semaphores") {
        return serde_json::from_value(names.clone()).map_err(|_| invalid());
    }
    let mut names = BTreeSet::new();
    for stage in source
        .blueprint
        .stages
        .iter()
        .filter(|s| s.inputs.iter().any(|i| i == "worktree"))
    {
        let Some(step) = installed_step(&snapshot, &stage.id, revision) else {
            continue;
        };
        let extra = stage
            .extensions
            .get("x-berth")
            .and_then(|v| v["semaphores"].as_array());
        for name in step["run_agent"]["semaphores"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if !extra.is_some_and(|values| values.contains(name)) {
                names.insert(name.as_str().ok_or_else(invalid)?.to_owned());
            }
        }
    }
    Ok(names.into_iter().collect())
}

fn decode_blueprint(text: &str, overlay: Option<&str>) -> Result<blueprint::Source, String> {
    blueprint::read(text, overlay).map_err(|problems| {
        let detail = problems
            .first()
            .map(|p| p.diagnostic.to_string())
            .unwrap_or_default();
        crate::host_text!("factoryBlueprintInvalid", reason = detail)
    })
}

fn blueprint_meta(path: &Path) -> Option<DiscoveredBlueprint> {
    let (mut source, revision, snapshot) = read_blueprint(path).ok()?;
    if let Some(rev) = revision.as_deref() {
        let granted = snapshot["allow_skip"].as_bool().unwrap_or_else(|| {
            source.blueprint.gates.iter().any(|gate| {
                gate.skip.is_some()
                    && installed_step(&snapshot, &format!("gate {}", gate.state), rev)
                        .is_some_and(|step| step["if"]["then"][0]["transition"].is_object())
            })
        });
        if granted || source.blueprint.extensions.contains_key("x-berth") {
            let hints = source
                .blueprint
                .extensions
                .entry("x-berth".into())
                .or_insert_with(|| json!({}));
            if let Some(map) = hints.as_object_mut() {
                if granted {
                    map.insert("allow_skip".into(), json!(true));
                } else {
                    map.remove("allow_skip");
                }
            }
        }
    }
    let profile = if let Some((profile, _)) = source.blueprint.execution() {
        profile
    } else if source.blueprint.states.iter().any(|s| s.id == "lite-plan") {
        "lite"
    } else {
        "full"
    };
    Some(DiscoveredBlueprint {
        path: path.to_string_lossy().into_owned(),
        name: source.blueprint.name.clone(),
        profile: profile.to_owned(),
        snapshot: revision.is_some(),
        revision,
        blueprint: source.blueprint,
    })
}

fn plugin_blueprint_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
    {
        dirs.push(
            home.join(".claude")
                .join("local-plugins")
                .join("jig")
                .join("blueprints"),
        );
        dirs.push(
            home.join(".gemini")
                .join("config")
                .join("plugins")
                .join("jig")
                .join("blueprints"),
        );
        dirs.push(
            home.join(".codex")
                .join("plugins")
                .join("jig")
                .join("blueprints"),
        );
    }
    dirs.push(berth_core::paths::data_dir().join("blueprints"));
    dirs
}

fn discover_blueprints() -> Vec<DiscoveredBlueprint> {
    let mut seen = BTreeSet::new();
    let mut direct = Vec::new();
    let mut snapshots = Vec::new();
    for dir in plugin_blueprint_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect();
        paths.sort();
        for path in paths {
            let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if !seen.insert(key) {
                continue;
            }
            if let Some(meta) = blueprint_meta(&path) {
                if meta.snapshot {
                    snapshots.push(meta);
                } else {
                    direct.push(meta);
                }
            }
        }
    }
    direct.extend(snapshots);
    direct
}

fn detect_tracker_for_repo(repo: &Path) -> Option<String> {
    let result = std::process::Command::new("git")
        .current_dir(repo)
        .args(["remote", "get-url", "origin"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .no_window()
        .output()
        .ok()?;
    if !result.status.success() {
        return None;
    }
    let raw = std::str::from_utf8(&result.stdout).ok()?.trim();
    let remote = GitRemote::parse(raw)?;
    let candidate = if remote.host == "github.com" || remote.host == "ssh.github.com" {
        format!("github:{}", remote.path)
    } else if raw.starts_with("http://") {
        format!("gitlab:http://{}/{}", remote.host, remote.path)
    } else {
        format!("gitlab:{}/{}", remote.host, remote.path)
    };
    TrackerProject::parse(&candidate).ok()?;
    Some(candidate)
}

fn read_factory_profiles() -> Result<BTreeMap<String, String>, String> {
    let map = berth_config_object(&berth_core::paths::config_path())?;
    Ok(map
        .get(FACTORY_PROFILE_KEY)
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default())
}

fn entry_rule(rule: &Rule) -> bool {
    matches!(
        rule.trigger.on.as_str(),
        "tracker.issue_taken" | "forge.review_requested"
    )
}

fn unique_rules(rules: Vec<Rule>) -> Result<Vec<Rule>, String> {
    let mut by_name = BTreeMap::new();
    for rule in rules {
        if let Some(previous) = by_name.get(&rule.name) {
            if previous != &rule {
                return Err(crate::host_text!(
                    "factoryBlueprintInvalid",
                    reason = rule.name
                ));
            }
        } else {
            by_name.insert(rule.name.clone(), rule);
        }
    }
    Ok(by_name.into_values().collect())
}

pub async fn factory_setup_read(
    repos: BTreeMap<String, String>,
) -> Result<FactorySetupInfo, String> {
    tokio::task::spawn_blocking(move || {
        let profiles = read_factory_profiles()?;
        let blueprints = discover_blueprints();
        let mut detected_trackers = BTreeMap::new();
        for (id, repo_path) in repos {
            if let Some(tracker) = detect_tracker_for_repo(Path::new(&repo_path)) {
                detected_trackers.insert(id, tracker);
            }
        }
        Ok(FactorySetupInfo {
            profiles,
            blueprints,
            detected_trackers,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

pub async fn factory_compile_project(
    input: FactoryProjectInput,
) -> Result<CompiledFactoryProject, String> {
    tokio::task::spawn_blocking(move || compile_project(input))
        .await
        .map_err(|error| error.to_string())?
}

pub async fn factory_remove_project(project: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let name = project.trim();
        if name.is_empty() {
            return Ok(());
        }
        let mut profiles = read_factory_profiles()?;
        if profiles.remove(name).is_some() {
            let value = serde_json::to_value(profiles).map_err(|error| error.to_string())?;
            berth_config_write(FACTORY_PROFILE_KEY, value)?;
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

fn compile_project(input: FactoryProjectInput) -> Result<CompiledFactoryProject, String> {
    let tracker_text = input.tracker.trim();
    let tracker_project = TrackerProject::parse(tracker_text)
        .map_err(|reason| crate::host_text!("factoryInvalidTracker", reason = reason))?;
    let forge_text = non_empty(input.forge);
    let forge_project = forge_text
        .as_deref()
        .map(|text| {
            TrackerProject::parse(text)
                .map_err(|reason| crate::host_text!("factoryInvalidForge", reason = reason))
        })
        .transpose()?;
    let profile = if input.profile.eq_ignore_ascii_case("lite") {
        "lite"
    } else {
        "full"
    };
    let (source, blueprint_path) = if let Some(blueprint) = input.blueprint {
        let text = serde_json::to_string(&blueprint).map_err(|error| error.to_string())?;
        (decode_blueprint(&text, None)?, None)
    } else {
        let path = if let Some(path) = non_empty(input.blueprint_path) {
            PathBuf::from(path)
        } else {
            let discovered = discover_blueprints();
            let chosen = discovered
                .iter()
                .find(|bp| !bp.snapshot && bp.profile == profile)
                .or_else(|| discovered.iter().find(|bp| bp.profile == profile))
                .or_else(|| discovered.first())
                .ok_or_else(|| crate::host_text!("factoryBlueprintMissing"))?;
            PathBuf::from(&chosen.path)
        };
        (read_blueprint(&path)?.0, Some(path))
    };
    let harness = non_empty(Some(input.harness)).unwrap_or_else(|| "codex".to_owned());
    let base = if input.team_review {
        non_empty(input.base)
    } else {
        None
    };
    let per_stage = source.blueprint.session != Some(blueprint::SessionMode::Single);
    if per_stage
        && source.blueprint.stages.iter().any(|stage| {
            stage
                .extensions
                .get("x-berth")
                .and_then(|v| v.get("isolation"))
                .is_some_and(|v| v == "container" || v == "sandbox")
        })
    {
        return Err(crate::host_text!(
            "factoryBlueprintInvalid",
            reason = "Factory steps on a personal Hub require host isolation"
        ));
    }
    let project_binding = ProjectBinding {
        coordinator: (!per_stage).then_some(Coordinator {
            harness,
            model: non_empty(input.model),
            effort: non_empty(input.effort),
        }),
        project: input.project.trim().to_owned(),
        workspace: input.workspace.trim().to_owned(),
        tracker: tracker_text.to_owned(),
        forge: forge_text,
        overlay: None,
        team_review: input.team_review,
        to: base,
        semaphores: project_semaphores(
            input.revision.as_deref(),
            input.workspace.trim(),
            input.project.trim(),
            input.installed_semaphores,
        )?,
        allow_skip: per_stage && input.allow_skip,
    };
    let runner = project_binding
        .runner(None)
        .map_err(|reason| crate::host_text!("factoryInvalidBinding", reason = reason))?;
    let problems = source.check(None);
    if !problems.is_empty() {
        let detail = problems[0].diagnostic.to_string();
        return Err(crate::host_text!(
            "factoryBlueprintInvalid",
            reason = detail
        ));
    }
    let compiled = source.compile(&runner).map_err(|problems| {
        let detail = problems
            .first()
            .map(|p| p.diagnostic.to_string())
            .unwrap_or_default();
        crate::host_text!("factoryBlueprintInvalid", reason = detail)
    })?;
    let mut rules = unique_rules(compiled)?;
    rules.sort_by_key(entry_rule);
    let intake = rules
        .iter()
        .find(|rule| rule.trigger.on == "tracker.issue_taken")
        .ok_or_else(|| {
            crate::host_text!("factoryBlueprintInvalid", reason = "missing intake rule")
        })?;
    let SourceSpec::Blueprint(scope) = &intake.trigger.source else {
        return Err(crate::host_text!(
            "factoryBlueprintInvalid",
            reason = "missing blueprint scope"
        ));
    };
    let revision = scope.revision.clone();
    let intake_rule_name = intake.name.clone();

    let dir = berth_core::paths::data_dir().join("blueprints");
    std::fs::create_dir_all(&dir)
        .map_err(|error| crate::host_text!("factoryBlueprintWrite", reason = error.to_string()))?;
    let snapshot_path = dir.join(format!("{revision}.json"));
    if !snapshot_path.exists() {
        let blueprint_text =
            serde_json::to_string(&source.blueprint).map_err(|error| error.to_string())?;
        let snapshot = json!({
            "blueprint": blueprint_text,
            "override": Value::Null,
            "rules": rules,
            "semaphores": project_binding.semaphores,
            "allow_skip": project_binding.allow_skip,
        });
        let tmp = snapshot_path.with_extension(format!("{}.tmp", std::process::id()));
        let bytes = serde_json::to_vec_pretty(&snapshot).map_err(|error| error.to_string())?;
        std::fs::write(&tmp, bytes).map_err(|error| {
            crate::host_text!("factoryBlueprintWrite", reason = error.to_string())
        })?;
        std::fs::rename(&tmp, &snapshot_path).map_err(|error| {
            crate::host_text!("factoryBlueprintWrite", reason = error.to_string())
        })?;
    }

    let mut profiles = read_factory_profiles()?;
    profiles.insert(project_binding.project.clone(), profile.to_owned());
    let value = serde_json::to_value(profiles).map_err(|error| error.to_string())?;
    berth_config_write(FACTORY_PROFILE_KEY, value)?;

    let tracker_binding = TrackerBinding {
        tracker: tracker_project,
        forges: forge_project.into_iter().collect(),
        link: TaskLink::KeyInBranch,
        mirror: Mirror {
            labels: input.mirror_labels,
            comments: input.mirror_comments,
        },
        allow: Vec::new(),
        label: non_empty(input.label),
    };

    Ok(CompiledFactoryProject {
        tracker_binding,
        rules,
        intake_rule_name,
        revision,
        blueprint_path: blueprint_path
            .unwrap_or(snapshot_path)
            .to_string_lossy()
            .into_owned(),
    })
}
