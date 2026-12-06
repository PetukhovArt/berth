use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, SystemTime};

use berth_core::daemon_defaults::daemon_defaults;
use serde::{Deserialize, Serialize};
use tokio::task::JoinHandle;

use crate::sink::BoxSink;

const POLL_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigFile {
    #[default]
    Settings,
    Keymap,
    Layout,
}

impl ConfigFile {
    fn file_name(self) -> &'static str {
        match self {
            Self::Settings => "settings.json",
            Self::Keymap => "keymap.json",
            Self::Layout => "layout.json",
        }
    }

    fn temp_name(self) -> &'static str {
        match self {
            Self::Settings => "settings.json.tmp",
            Self::Keymap => "keymap.json.tmp",
            Self::Layout => "layout.json.tmp",
        }
    }

    fn empty_text(self) -> &'static str {
        match self {
            Self::Settings | Self::Layout => "{}\n",
            Self::Keymap => "[]\n",
        }
    }
}

#[derive(Default)]
pub struct SettingsWatch(Mutex<HashMap<ConfigFile, JoinHandle<()>>>);

impl Drop for SettingsWatch {
    fn drop(&mut self) {
        let slots = self.0.get_mut().unwrap_or_else(|e| e.into_inner());
        for (_, task) in slots.drain() {
            task.abort();
        }
    }
}

#[derive(Debug, Serialize)]
pub struct SettingsChanged {
    text: String,
}

#[derive(Debug, PartialEq, Eq)]
struct Signature {
    modified: Option<SystemTime>,
    len: u64,
}

const DIR_NAME: &str = ".berth";
pub const HOME_VAR: &str = "BERTH_HOME";

static BERTH_DIR: OnceLock<PathBuf> = OnceLock::new();
static ADOPTED: Once = Once::new();

pub fn set_berth_dir(dir: PathBuf) -> bool {
    BERTH_DIR.set(dir).is_ok()
}

pub fn default_berth_dir() -> Result<PathBuf, String> {
    let home = berth_core::platform::profile_home().ok_or_else(|| {
        crate::host_text!("envVarUnset", name = berth_core::platform::PROFILE_HOME_VAR)
    })?;
    let dir = home.join(DIR_NAME);
    ADOPTED.call_once(|| crate::legacy::adopt_dir(&home.join(crate::legacy::DIR_NAME), &dir));
    Ok(dir)
}

pub fn berth_dir() -> Result<PathBuf, String> {
    if let Some(dir) = BERTH_DIR.get() {
        return Ok(dir.clone());
    }
    match crate::legacy::env(HOME_VAR) {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => default_berth_dir(),
    }
}

fn config_path(file: ConfigFile) -> Result<PathBuf, String> {
    Ok(berth_dir()?.join(file.file_name()))
}

fn read_text(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    }
}

pub fn settings_text() -> String {
    config_path(ConfigFile::Settings)
        .ok()
        .and_then(|path| read_text(&path).ok())
        .unwrap_or_default()
}

fn signature(path: &Path) -> Option<Signature> {
    let meta = fs::metadata(path).ok()?;
    Some(Signature {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

fn write_atomic(dir: &Path, file: ConfigFile, text: &str) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let temp = dir.join(file.temp_name());
    fs::write(&temp, text.as_bytes())?;
    fs::rename(&temp, dir.join(file.file_name())).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

pub async fn settings_read(file: Option<ConfigFile>) -> Result<String, String> {
    let path = config_path(file.unwrap_or_default())?;
    read_text(&path).map_err(|e| crate::host_text!("readFailed", path = path.display(), error = e))
}

pub async fn settings_write(text: String, file: Option<ConfigFile>) -> Result<(), String> {
    let file = file.unwrap_or_default();
    let dir = berth_dir()?;
    write_atomic(&dir, file, &text).map_err(|e| {
        crate::host_text!(
            "writeFailed",
            path = dir.join(file.file_name()).display(),
            error = e
        )
    })
}

const IDLE_KEY: &str = "session_idle_timeout";
const IDLE_CHOICES: [&str; 6] = ["off", "1m", "5m", "15m", "30m", "1h"];

pub(crate) fn berth_config_object(
    path: &Path,
) -> Result<serde_json::Map<String, serde_json::Value>, String> {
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

pub async fn berth_idle_timeout_read() -> Result<String, String> {
    let map = berth_config_object(&berth_core::paths::config_path())?;
    Ok(map
        .get(IDLE_KEY)
        .and_then(|value| value.as_str())
        .unwrap_or(&daemon_defaults().session_idle_timeout)
        .to_owned())
}

pub async fn berth_idle_timeout_write(value: String) -> Result<(), String> {
    if !IDLE_CHOICES.contains(&value.as_str()) {
        return Err(crate::host_text!("invalidValue", value = value));
    }
    berth_config_write(IDLE_KEY, serde_json::Value::String(value))
}

const ARCHIVE_AFTER_KEY: &str = "session_archive_after";
const ARCHIVE_AFTER_CHOICES: [&str; 6] = ["off", "1d", "3d", "7d", "14d", "30d"];

pub async fn berth_session_archive_after_read() -> Result<String, String> {
    let map = berth_config_object(&berth_core::paths::config_path())?;
    Ok(map
        .get(ARCHIVE_AFTER_KEY)
        .and_then(|value| value.as_str())
        .unwrap_or(&daemon_defaults().session_archive_after)
        .to_owned())
}

pub async fn berth_session_archive_after_write(value: String) -> Result<(), String> {
    if !ARCHIVE_AFTER_CHOICES.contains(&value.as_str()) {
        return Err(crate::host_text!("invalidValue", value = value));
    }
    berth_config_write(ARCHIVE_AFTER_KEY, serde_json::Value::String(value))
}

const RESTORE_KEY: &str = "restore_sessions";

pub async fn berth_restore_sessions_read() -> Result<bool, String> {
    let map = berth_config_object(&berth_core::paths::config_path())?;
    Ok(map
        .get(RESTORE_KEY)
        .and_then(|value| value.as_bool())
        .unwrap_or(daemon_defaults().restore_sessions))
}

pub async fn berth_restore_sessions_write(value: bool) -> Result<(), String> {
    berth_config_write(RESTORE_KEY, serde_json::Value::Bool(value))
}

fn daemon_flag(key: &str) -> Result<(&'static str, bool), String> {
    let shared = daemon_defaults();
    [
        ("git_init_on_create", shared.git_init_on_create),
        ("prewarm", shared.prewarm),
        ("claude_limits", shared.claude_limits),
        ("grok_limits", shared.grok_limits),
        ("checkpoints_claude", shared.checkpoints_claude),
        ("turn_summary", shared.turn_summary),
        ("channels", shared.channels),
        ("continue_after_limit", shared.continue_after_limit),
        ("suggested_prompts", shared.suggested_prompts),
    ]
    .into_iter()
    .find(|(flag, _)| *flag == key)
    .ok_or_else(|| crate::host_text!("unknownSetting", key = key))
}

pub async fn berth_flag_read(key: String) -> Result<bool, String> {
    let (key, default) = daemon_flag(&key)?;
    let map = berth_config_object(&berth_core::paths::config_path())?;
    Ok(map
        .get(key)
        .and_then(|value| value.as_bool())
        .unwrap_or(default))
}

pub async fn berth_flag_write(key: String, value: bool) -> Result<(), String> {
    berth_config_write(daemon_flag(&key)?.0, serde_json::Value::Bool(value))
}

const WORKTREE_BASE_KEY: &str = "worktree_base";

pub async fn berth_worktree_base_read() -> Result<Option<BTreeMap<String, String>>, String> {
    let map = berth_config_object(&berth_core::paths::config_path())?;
    Ok(map
        .get(WORKTREE_BASE_KEY)
        .and_then(|value| serde_json::from_value(value.clone()).ok()))
}

pub async fn berth_worktree_base_write(value: BTreeMap<String, String>) -> Result<(), String> {
    let value = serde_json::to_value(value).map_err(|e| e.to_string())?;
    berth_config_write(WORKTREE_BASE_KEY, value)
}

const MODEL_RATES_KEY: &str = "model_rates";

pub async fn berth_model_rates_read() -> Result<berth_core::model_access::ModelRates, String> {
    let map = berth_config_object(&berth_core::paths::config_path())?;
    Ok(map
        .get(MODEL_RATES_KEY)
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default())
}

pub async fn berth_model_rates_write(
    value: berth_core::model_access::ModelRates,
) -> Result<(), String> {
    let value = serde_json::to_value(value).map_err(|e| e.to_string())?;
    berth_config_write(MODEL_RATES_KEY, value)
}

pub(crate) fn berth_config_write(key: &str, value: serde_json::Value) -> Result<(), String> {
    berth_config_update(&[(key, Some(value))])
}

pub(crate) fn berth_config_update(
    changes: &[(&str, Option<serde_json::Value>)],
) -> Result<(), String> {
    let path = berth_core::paths::config_path();
    let mut map = berth_config_object(&path)?;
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
        fs::rename(&temp, &path)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&temp);
        crate::host_text!("writeFailed", path = path.display(), error = e)
    })
}

pub fn settings_watch(
    watch: &SettingsWatch,
    on_event: BoxSink<SettingsChanged>,
    file: Option<ConfigFile>,
) {
    let file = file.unwrap_or_default();
    let task = tokio::spawn(async move {
        let Ok(path) = config_path(file) else { return };
        let mut seen = signature(&path);
        loop {
            tokio::time::sleep(POLL_INTERVAL).await;
            let current = signature(&path);
            if current == seen {
                continue;
            }
            let Ok(text) = read_text(&path) else { continue };
            seen = current;
            if !on_event.send(SettingsChanged { text }) {
                return;
            }
        }
    });
    let mut slot = watch.0.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(previous) = slot.insert(file, task) {
        previous.abort();
    }
}

pub async fn settings_open_external(file: Option<ConfigFile>) -> Result<(), String> {
    let file = file.unwrap_or_default();
    let dir = berth_dir()?;
    let path = dir.join(file.file_name());
    if !path.exists() {
        write_atomic(&dir, file, file.empty_text())
            .map_err(|e| crate::host_text!("createFailed", path = path.display(), error = e))?;
    }
    open_in_default_app(&path).map_err(|e| crate::host_text!("editorOpenFailed", error = e))
}

fn open_in_default_app(path: &Path) -> io::Result<()> {
    berth_core::platform::open_path(path)
}
