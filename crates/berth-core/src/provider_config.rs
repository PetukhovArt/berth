use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;

use crate::acp::{BUILT_IN_PROVIDERS, RETIRED_GEMINI_PROVIDER};
use crate::AgentKind;
use serde::Serialize;
use serde_json::{Map, Value};

const PROVIDERS_KEY: &str = "providers";
pub static PROFILE_WRITE: Mutex<()> = Mutex::new(());

pub fn read_text(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    }
}

pub fn read_object(path: &Path) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let text = read_text(path)
        .map_err(|e| crate::host_text!("readFailed", path = path.display(), error = e))?;
    if text.trim().is_empty() {
        return Ok(serde_json::Map::new());
    }
    match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(serde_json::Value::Object(map)) => Ok(map),
        Ok(_) => Err(crate::host_text!("notJsonObject", path = path.display())),
        Err(e) => Err(crate::host_text!(
            "corrupted",
            path = path.display(),
            error = e
        )),
    }
}

pub fn write(path: &Path, key: &str, value: Value) -> Result<(), String> {
    update(path, &[(key, Some(value))])
}

static BERTH_CONFIG_WRITE: Mutex<()> = Mutex::new(());

pub fn update(path: &Path, changes: &[(&str, Option<Value>)]) -> Result<(), String> {
    let _guard = BERTH_CONFIG_WRITE
        .lock()
        .map_err(|error| error.to_string())?;
    let mut map = read_object(path)?;
    let mut changed = false;
    for (key, value) in changes {
        match value {
            Some(value) if map.get(*key) != Some(value) => {
                map.insert((*key).to_owned(), value.clone());
                changed = true;
            }
            None if map.remove(*key).is_some() => changed = true,
            _ => {}
        }
    }
    if !changed {
        return Ok(());
    }
    let mut text = serde_json::to_string_pretty(&map).map_err(|e| e.to_string())?;
    text.push('\n');
    let temp = path.with_extension("json.berth-tmp");
    let write = || -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&temp, text.as_bytes())?;
        fs::rename(&temp, path)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&temp);
        crate::host_text!("writeFailed", path = path.display(), error = e)
    })
}

pub fn providers_object(path: &Path) -> Result<Map<String, Value>, String> {
    let config = read_object(path)?;
    match config.get("providers") {
        None => Ok(Map::new()),
        Some(Value::Object(providers)) => Ok(providers.clone()),
        Some(_) => Err(crate::host_text!("notJsonObject", path = "providers")),
    }
}

#[derive(Debug, Serialize)]
pub struct ProviderRow {
    id: String,
    name: String,
    acp: bool,
    enabled: bool,
    command: Option<String>,
    program: Option<String>,
    args: Option<Vec<String>>,
    built_in: bool,
    on_by_default: bool,
    found: Option<bool>,
}

fn enabled_in(entry: Option<&Value>) -> Option<bool> {
    entry?.get("enabled")?.as_bool()
}

fn command_line(command: &str, args: &[String]) -> String {
    std::iter::once(command.to_string())
        .chain(args.iter().cloned())
        .collect::<Vec<_>>()
        .join(" ")
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    value?
        .as_array()?
        .iter()
        .map(|arg| arg.as_str().map(str::to_string))
        .collect()
}

fn acp_row(id: &str, entry: Option<&Value>) -> Option<ProviderRow> {
    if id == RETIRED_GEMINI_PROVIDER {
        return None;
    }
    let built_in = BUILT_IN_PROVIDERS.iter().find(|b| b.id == id);
    let text = |key: &str| entry.and_then(|e| e.get(key)).and_then(Value::as_str);
    let command = text("command")
        .map(str::to_string)
        .or_else(|| built_in.map(|b| b.command.to_string()))?;
    let args = strings(entry.and_then(|e| e.get("args"))).unwrap_or_else(|| {
        built_in
            .map(|b| b.args.iter().map(|a| a.to_string()).collect())
            .unwrap_or_default()
    });
    let name = text("name")
        .map(str::to_string)
        .or_else(|| built_in.map(|b| b.name.to_string()))
        .unwrap_or_else(|| id.to_string());
    Some(ProviderRow {
        id: id.to_string(),
        name,
        acp: true,
        enabled: enabled_in(entry).unwrap_or(built_in.is_none_or(|b| b.on_by_default)),
        found: Some(crate::platform::resolve_program(&command).is_some()),
        command: Some(command_line(&command, &args)),
        program: Some(command),
        args: Some(args),
        built_in: built_in.is_some(),
        on_by_default: built_in.is_some_and(|b| b.on_by_default),
    })
}

pub fn providers_read(path: &Path) -> Result<Vec<ProviderRow>, String> {
    let providers = providers_object(path)?;
    let native = AgentKind::NATIVE.iter().map(|kind| ProviderRow {
        id: kind.as_str().to_string(),
        name: kind.label().to_string(),
        acp: false,
        enabled: enabled_in(providers.get(kind.as_str())).unwrap_or(true),
        command: None,
        program: None,
        args: None,
        built_in: true,
        on_by_default: false,
        found: None,
    });
    let acp_entries = match providers.get("acp") {
        Some(Value::Object(entries)) => entries.clone(),
        _ => Map::new(),
    };
    let custom = acp_entries
        .keys()
        .filter(|id| !BUILT_IN_PROVIDERS.iter().any(|b| b.id == id.as_str()))
        .cloned();
    let acp = BUILT_IN_PROVIDERS
        .iter()
        .filter(|b| !b.hidden)
        .map(|b| b.id.to_string())
        .chain(custom)
        .filter_map(|id| acp_row(&id, acp_entries.get(&id)));
    Ok(native.chain(acp).collect())
}

pub fn providers_write(path: &Path, id: String, acp: bool, enabled: bool) -> Result<(), String> {
    let known_native = AgentKind::NATIVE.iter().any(|kind| kind.as_str() == id);
    if id == RETIRED_GEMINI_PROVIDER || (!acp && !known_native) {
        return Err(crate::host_text!("unknownProvider", id = id));
    }
    let _guard = PROFILE_WRITE.lock().map_err(|error| error.to_string())?;
    let mut providers = providers_object(path)?;
    let scope = if acp {
        acp_entries(&mut providers)?
    } else {
        &mut providers
    };
    let entry = scope.entry(id).or_insert_with(|| Value::Object(Map::new()));
    match entry {
        Value::Object(fields) => {
            fields.insert("enabled".into(), Value::Bool(enabled));
        }
        _ => *entry = serde_json::json!({ "enabled": enabled }),
    }
    write(path, PROVIDERS_KEY, Value::Object(providers))
}

fn acp_entries(providers: &mut Map<String, Value>) -> Result<&mut Map<String, Value>, String> {
    match providers
        .entry("acp")
        .or_insert_with(|| Value::Object(Map::new()))
    {
        Value::Object(entries) => Ok(entries),
        _ => Err(crate::host_text!("notJsonObject", path = "providers.acp")),
    }
}

fn valid_acp_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

pub fn providers_save_acp(
    path: &Path,
    id: String,
    name: String,
    command: String,
    args: Vec<String>,
    create_only: Option<bool>,
) -> Result<(), String> {
    let create_only = create_only.unwrap_or(false);
    if !create_only && id == RETIRED_GEMINI_PROVIDER {
        return Err(crate::host_text!("unknownProvider", id = id));
    }
    let built_in = BUILT_IN_PROVIDERS.iter().find(|b| b.id == id);
    let _guard = PROFILE_WRITE.lock().map_err(|error| error.to_string())?;
    let mut providers = providers_object(path)?;
    if create_only
        && (built_in.is_some()
            || id == RETIRED_GEMINI_PROVIDER
            || AgentKind::parse(&id).is_some()
            || AgentKind::is_named_profile(&id)
            || ["acp", "claude_profiles", "codex_profiles"]
                .into_iter()
                .chain(
                    crate::cli_profiles::FAMILIES
                        .into_iter()
                        .map(crate::cli_profiles::config_key),
                )
                .any(|key| {
                    providers
                        .get(key)
                        .and_then(Value::as_object)
                        .is_some_and(|entries| entries.contains_key(&id))
                }))
    {
        return Err(crate::host_text!(
            "duplicateProviderId",
            "Provider ID `{id}` already exists or is reserved.",
            id = id
        ));
    }
    if !valid_acp_id(&id) {
        return Err(crate::host_text!("invalidProviderId", id = id));
    }
    let command = command.trim().to_string();
    if command.is_empty() {
        return Err(crate::host_text!("emptyCommand"));
    }
    let entries = acp_entries(&mut providers)?;
    let entry = entries
        .entry(id)
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    let Value::Object(fields) = entry else {
        unreachable!()
    };
    let args: Vec<String> = args
        .into_iter()
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty())
        .collect();
    match built_in {
        Some(b) => {
            fields.remove("name");
            if command == b.command {
                fields.remove("command");
            } else {
                fields.insert("command".into(), Value::String(command));
            }
            if args.iter().map(String::as_str).eq(b.args.iter().copied()) {
                fields.remove("args");
            } else {
                fields.insert("args".into(), serde_json::json!(args));
            }
        }
        None => {
            let name = name.trim();
            if name.is_empty() {
                fields.remove("name");
            } else {
                fields.insert("name".into(), Value::String(name.to_string()));
            }
            fields.insert("command".into(), Value::String(command));
            fields.insert("args".into(), serde_json::json!(args));
        }
    }
    write(path, PROVIDERS_KEY, Value::Object(providers))
}

pub fn providers_remove_acp(path: &Path, id: String) -> Result<(), String> {
    let built_in = BUILT_IN_PROVIDERS.iter().any(|b| b.id == id);
    let _guard = PROFILE_WRITE.lock().map_err(|error| error.to_string())?;
    let mut providers = providers_object(path)?;
    let entries = acp_entries(&mut providers)?;
    if built_in {
        if let Some(Value::Object(fields)) = entries.get_mut(&id) {
            fields.retain(|key, _| key == "enabled");
        }
    } else {
        entries.remove(&id);
    }
    write(path, PROVIDERS_KEY, Value::Object(providers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_only_refuses_existing_ids_and_concurrent_duplicate_writes() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.json");
        let profile = "claude-profile-00000000000000000000000001";
        let fixture = serde_json::json!({"prewarm": true, "providers": {
            "acp": {"duplicate": {"name":"Old","command":"original-command","args":["old"],"enabled":false,"custom":"preserve"}, "hidden-missing-command": {"enabled":false}, "null-entry": null},
            "claude_profiles": {(profile): "Work", "malformed-existing": null},
            "codex_profiles": {"malformed-codex": null},
            "grok_profiles": {"malformed-grok": null},
            "antigravity_profiles": {"malformed-antigravity": null},
            "claude_profile_git_hosts": {(profile): ["github.com/owner/*"]}
        }});
        let bytes = serde_json::to_vec_pretty(&fixture).unwrap();
        let save = |id: &str, command: &str| {
            providers_save_acp(
                &path,
                id.into(),
                "Draft".into(),
                command.into(),
                vec![],
                Some(true),
            )
        };
        let mut race_seen = false;
        for _ in 0..12 {
            std::fs::write(&path, &bytes).unwrap();
            let barrier = std::sync::Barrier::new(2);
            let (left, right) = std::thread::scope(|s| {
                let left = s.spawn(|| {
                    barrier.wait();
                    save("left-distinct", "left-command")
                });
                let right = s.spawn(|| {
                    barrier.wait();
                    save("right-distinct", "right-command")
                });
                (left.join().unwrap(), right.join().unwrap())
            });
            let preserved = read_object(&path).ok().is_some_and(|map| {
                map.get("providers")
                    .and_then(|p| p.get("acp"))
                    .is_some_and(|acp| {
                        acp.get("left-distinct").is_some() && acp.get("right-distinct").is_some()
                    })
            });
            if left.is_err() || right.is_err() || !preserved {
                race_seen = true;
                println!(
                    "concurrent distinct creates: left_ok={} right_ok={} both_preserved={}",
                    left.is_ok(),
                    right.is_ok(),
                    preserved
                );
                break;
            }
        }
        println!("read-modify-write race observed={race_seen}");
        std::fs::write(&path, &bytes).unwrap();
        let result = save("duplicate", "replacement-command");
        let unchanged = std::fs::read(&path).unwrap() == bytes;
        println!(
            "duplicate_rejected={} config_unchanged={unchanged}",
            result.is_err()
        );
        assert!(result.is_err());
        assert!(unchanged);
        assert!(!race_seen);
        for id in [
            "duplicate",
            "hidden-missing-command",
            "null-entry",
            "malformed-existing",
            "malformed-codex",
            "malformed-grok",
            "malformed-antigravity",
            "claude",
            "codex",
            "grok",
            "antigravity",
            "cursor",
            "opencode",
            "acp",
            RETIRED_GEMINI_PROVIDER,
            profile,
        ]
        .into_iter()
        .chain(BUILT_IN_PROVIDERS.iter().map(|b| b.id))
        {
            let error = save(id, "replacement-command").unwrap_err();
            assert!(error.contains("duplicateProviderId"), "{id}: {error}");
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{id}");
        }
        println!("reserved and hidden/raw duplicate IDs rejected without config changes");
        for (malformed, field) in [
            (serde_json::json!({"providers": null}), "providers"),
            (
                serde_json::json!({"providers": {"acp": null}}),
                "providers.acp",
            ),
        ] {
            let malformed_bytes = serde_json::to_vec_pretty(&malformed).unwrap();
            std::fs::write(&path, &malformed_bytes).unwrap();
            assert_eq!(
                save("fresh-id", "new-command").unwrap_err(),
                crate::host_text!("notJsonObject", path = field)
            );
            assert_eq!(std::fs::read(&path).unwrap(), malformed_bytes);
        }
        std::fs::write(&path, &bytes).unwrap();
        println!("malformed providers/config ACP maps rejected without mutation");
        let barrier = std::sync::Barrier::new(2);
        let (left, right) = std::thread::scope(|s| {
            let left = s.spawn(|| {
                barrier.wait();
                save("same-id", "left-command")
            });
            let right = s.spawn(|| {
                barrier.wait();
                save("same-id", "right-command")
            });
            (left.join().unwrap(), right.join().unwrap())
        });
        assert_ne!(left.is_ok(), right.is_ok());
        let (winner, loser) = if left.is_ok() {
            ("left-command", right)
        } else {
            ("right-command", left)
        };
        assert!(loser.unwrap_err().contains("duplicateProviderId"));
        let config: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(config["providers"]["acp"]["same-id"]["command"], winner);
        for (key, original) in fixture["providers"]["acp"].as_object().unwrap() {
            assert_eq!(&config["providers"]["acp"][key], original);
        }
        assert_eq!(
            config["providers"]["claude_profiles"],
            fixture["providers"]["claude_profiles"]
        );
        println!("concurrent same-id creates: one winner={winner}, loser rejected, unrelated raw rows preserved");
        providers_save_acp(
            &path,
            "duplicate".into(),
            "Edited".into(),
            "edited-command".into(),
            vec!["new".into()],
            None,
        )
        .unwrap();
        let config: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            config["providers"]["acp"]["duplicate"],
            serde_json::json!({"name":"Edited","command":"edited-command","args":["new"],"enabled":false,"custom":"preserve"})
        );
        println!(
            "omitted createOnly still updates existing entry, preserving enabled and custom fields"
        );
        let barrier = std::sync::Barrier::new(3);
        std::thread::scope(|s| {
            let create = s.spawn(|| {
                barrier.wait();
                save("new-provider", "new-command")
            });
            let rename = s.spawn(|| {
                barrier.wait();
                crate::claude_profiles::save_profile(
                    &path,
                    Some(profile.into()),
                    "Renamed".into(),
                    None,
                    None,
                    |_, _| Ok(()),
                )
            });
            let setting = s.spawn(|| {
                barrier.wait();
                write(&path, "prewarm", Value::Bool(false))
            });
            create.join().unwrap().unwrap();
            assert_eq!(rename.join().unwrap().unwrap(), profile);
            setting.join().unwrap().unwrap();
        });
        let config: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(config["prewarm"], false);
        assert_eq!(config["providers"]["claude_profiles"][profile], "Renamed");
        assert_eq!(
            config["providers"]["claude_profile_git_hosts"],
            fixture["providers"]["claude_profile_git_hosts"]
        );
        assert_eq!(
            config["providers"]["acp"]["new-provider"]["command"],
            "new-command"
        );
        assert_eq!(config["providers"]["acp"]["same-id"]["command"], winner);
        assert_eq!(
            config["providers"]["acp"]["duplicate"]["command"],
            "edited-command"
        );
        println!("concurrent ACP/profile/settings writes: ACP rows, profile rename/scope, and prewarm all preserved");
        let persisted = std::fs::read(&path).unwrap();
        let failed = crate::claude_profiles::save_profile(
            &path,
            Some(profile.into()),
            "Must not be saved".into(),
            Some(vec!["gitlab.example.com/group/*".into()]),
            None,
            |_, _| Err(crate::host_text!("quotaInvalidBudget")),
        );
        assert_eq!(failed.unwrap_err(), crate::host_text!("quotaInvalidBudget"));
        assert_eq!(std::fs::read(&path).unwrap(), persisted);
        println!("profile name and scope unchanged when quota configuration fails");
    }

    #[test]
    fn a_retired_gemini_override_is_not_listed_as_a_custom_provider() {
        let config = serde_json::json!({"enabled": true, "command": "gemini"});
        assert!(acp_row(RETIRED_GEMINI_PROVIDER, Some(&config)).is_none());
        assert!(acp_row("antigravity", None).is_some());
    }
}
