use crate::context_fill::{Reading, Source, Windows};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

const SHORT_WINDOW: u64 = 200_000;
const LONG_WINDOW: u64 = 1_000_000;
const AUTO_WINDOW_OF_NATIVE_LONG: u64 = 400_000;
const SMALLEST_COMPACT_WINDOW: u64 = 100_000;
const COMPACT_HEADROOM: u64 = 33_000;
const LONG_MARK: &str = "[1m]";
const NATIVE_LONG_FAMILIES: [&str; 5] = ["opus", "sonnet", "haiku", "fable", "mythos"];

pub(crate) struct Inputs<'a> {
    pub transcript_model: Option<&'a str>,
    pub launch_model: Option<&'a str>,
    pub used: u64,
    pub env: &'a dyn Fn(&str) -> Option<String>,
    pub args: &'a [String],
    pub cwd: &'a Path,
    pub user_dir: Option<&'a Path>,
    pub managed: &'a [PathBuf],
}

static WINDOWS_SEEN_BY_CHATS: LazyLock<Mutex<HashMap<String, u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn learn_claude_window(model: &str, window: u64) {
    if model.is_empty() || window == 0 {
        return;
    }
    WINDOWS_SEEN_BY_CHATS
        .lock()
        .unwrap()
        .insert(model.to_string(), window);
}

fn learned_window(model: &str) -> Option<u64> {
    WINDOWS_SEEN_BY_CHATS.lock().unwrap().get(model).copied()
}

pub(crate) fn claude_window(model: Option<&str>, launch_model: Option<&str>, used: u64) -> u64 {
    model_window(model, launch_model, used, &daemon_env).size
}

pub(crate) fn resolve(reading: &Reading, source: &Source) -> Option<Windows> {
    let user_dir = user_dir_unless_testing();
    let managed = managed_settings_unless_testing();
    Some(windows(&Inputs {
        transcript_model: reading.model.as_deref(),
        launch_model: source.launch_model.as_deref(),
        used: reading.used,
        env: &daemon_env,
        args: &source.launch_args,
        cwd: &source.cwd,
        user_dir: user_dir.as_deref(),
        managed: &managed,
    }))
}

pub(crate) fn windows(inputs: &Inputs) -> Windows {
    let settings = settings_highest_first(inputs);
    let env = |name: &str| {
        settings
            .iter()
            .find_map(|s| s.get("env")?.get(name)?.as_str().map(str::to_string))
            .or_else(|| (inputs.env)(name))
            .filter(|value| !value.is_empty())
    };
    let model = model_window(
        inputs.transcript_model,
        inputs.launch_model,
        inputs.used,
        &env,
    );
    let compaction_off = ["DISABLE_AUTO_COMPACT", "DISABLE_COMPACT"]
        .into_iter()
        .any(|name| env(name).is_some_and(|v| is_truthy(&v)))
        || settings
            .iter()
            .find_map(|s| s.get("autoCompactEnabled")?.as_bool())
            == Some(false);
    if compaction_off {
        return Windows {
            size: model.size,
            model: Some(model.size),
            compact_at: None,
        };
    }
    let canonical = inputs
        .transcript_model
        .or(inputs.launch_model)
        .map(|id| id.replace(LONG_MARK, ""));
    let chosen = env("CLAUDE_CODE_AUTO_COMPACT_WINDOW")
        .and_then(|v| tokens(&v))
        .map(CompactWindow::Tokens)
        .or_else(|| flag_value(inputs.args, "--autocompact").and_then(|v| compact_window(&v)))
        .or_else(|| {
            settings.iter().find_map(|s| {
                canonical
                    .as_deref()
                    .and_then(|id| s.get("modelSettings")?.get(id)?.get("autoCompactWindow"))
                    .and_then(compact_window_setting)
                    .or_else(|| s.get("autoCompactWindow").and_then(compact_window_setting))
            })
        });
    let auto = if model.native_long {
        AUTO_WINDOW_OF_NATIVE_LONG
    } else {
        model.size
    };
    let window = match chosen {
        Some(CompactWindow::Tokens(n)) => n,
        Some(CompactWindow::Auto) | None => auto,
    }
    .min(model.size);
    let size = if inputs.used > window {
        model.size
    } else {
        window
    };
    Windows {
        size,
        model: Some(model.size),
        compact_at: Some(size.saturating_sub(COMPACT_HEADROOM)),
    }
}

struct ModelWindow {
    size: u64,
    native_long: bool,
}

fn model_window(
    model: Option<&str>,
    launch_model: Option<&str>,
    used: u64,
    env: &dyn Fn(&str) -> Option<String>,
) -> ModelWindow {
    if env("CLAUDE_CODE_DISABLE_1M_CONTEXT").is_some_and(|v| is_truthy(&v)) {
        return ModelWindow {
            size: SHORT_WINDOW,
            native_long: false,
        };
    }
    let native_long = model.or(launch_model).is_some_and(has_native_long_window);
    if let Some(size) = model.and_then(learned_window).filter(|w| *w >= used) {
        return ModelWindow { size, native_long };
    }
    let marked = [model, launch_model]
        .into_iter()
        .flatten()
        .any(|m| m.contains(LONG_MARK));
    let size = if native_long || marked || used > SHORT_WINDOW {
        LONG_WINDOW
    } else {
        SHORT_WINDOW
    };
    ModelWindow { size, native_long }
}

fn has_native_long_window(id: &str) -> bool {
    let id = id.split('[').next().unwrap_or(id);
    let mut parts = id.trim_start_matches("claude-").split(['-', '.', '@']);
    let Some(family) = parts.next().filter(|f| NATIVE_LONG_FAMILIES.contains(f)) else {
        return false;
    };
    let version: Vec<u32> = parts
        .map_while(|p| p.parse().ok())
        .filter(|n| *n < 100)
        .take(2)
        .collect();
    let (major, minor) = match version.as_slice() {
        [] => return false,
        [major] => (*major, 0),
        [major, minor, ..] => (*major, *minor),
    };
    major >= 5 || (family == "opus" && (major, minor) >= (4, 7))
}

enum CompactWindow {
    Auto,
    Tokens(u64),
}

fn compact_window(value: &str) -> Option<CompactWindow> {
    if value.trim().eq_ignore_ascii_case("auto") {
        return Some(CompactWindow::Auto);
    }
    tokens(value).map(CompactWindow::Tokens)
}

fn compact_window_setting(value: &Value) -> Option<CompactWindow> {
    match value {
        Value::Number(n) => n
            .as_u64()
            .filter(|n| *n >= SMALLEST_COMPACT_WINDOW)
            .map(CompactWindow::Tokens),
        Value::String(s) => compact_window(s),
        _ => None,
    }
}

fn tokens(value: &str) -> Option<u64> {
    let value = value.trim().to_ascii_lowercase();
    let (number, scale) = match value.strip_suffix('k') {
        Some(rest) => (rest, 1_000.0),
        None => match value.strip_suffix('m') {
            Some(rest) => (rest, 1_000_000.0),
            None => (value.as_str(), 1.0),
        },
    };
    let parsed: f64 = number.trim().parse().ok()?;
    let count = (parsed * scale).round();
    (count.is_finite() && count >= SMALLEST_COMPACT_WINDOW as f64).then_some(count as u64)
}

fn is_truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    let prefix = format!("{flag}=");
    args.iter().enumerate().find_map(|(at, arg)| {
        if arg == flag {
            args.get(at + 1).cloned()
        } else {
            arg.strip_prefix(&prefix).map(str::to_string)
        }
    })
}

fn settings_highest_first(inputs: &Inputs) -> Vec<Value> {
    let read = |path: &Path| {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    };
    let from_flag = flag_value(inputs.args, "--settings").and_then(|value| {
        if value.trim_start().starts_with('{') {
            serde_json::from_str(&value).ok()
        } else {
            read(&inputs.cwd.join(value))
        }
    });
    let managed = inputs.managed.iter().filter_map(|p| read(p));
    let files = [
        Some(inputs.cwd.join(".claude").join("settings.local.json")),
        Some(inputs.cwd.join(".claude").join("settings.json")),
        inputs.user_dir.map(|dir| dir.join("settings.json")),
    ];
    managed
        .chain(from_flag)
        .chain(files.into_iter().flatten().filter_map(|p| read(&p)))
        .filter(Value::is_object)
        .collect()
}

fn daemon_env(name: &str) -> Option<String> {
    if cfg!(test) {
        return None;
    }
    berth_core::env::non_empty(name)
}

fn user_dir_unless_testing() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    berth_core::env::non_empty("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| berth_core::env::home_dir().map(|home| home.join(".claude")))
}

fn managed_settings_unless_testing() -> Vec<PathBuf> {
    if cfg!(test) {
        return Vec::new();
    }
    crate::hooks::claude_mod::MANAGED_SETTINGS
        .iter()
        .map(PathBuf::from)
        .collect()
}
