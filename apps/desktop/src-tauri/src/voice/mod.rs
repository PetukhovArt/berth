#![cfg_attr(
    not(all(feature = "voice", any(windows, target_os = "macos"))),
    allow(
        dead_code,
        reason = "voice engine types and helpers are only invoked when the voice feature is enabled"
    )
)]

pub mod catalog;
pub mod post;
pub mod setup;

use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::State;

#[cfg(all(feature = "voice", any(windows, target_os = "macos")))]
#[path = "native/mod.rs"]
mod engine;

#[cfg(not(all(feature = "voice", any(windows, target_os = "macos"))))]
#[path = "unsupported.rs"]
mod engine;

pub use engine::Engine as Voice;

pub const MODELS_EVENT: &str = "voice-models";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceCatalogEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub filename: String,
    pub size: u64,
    pub license: String,
    pub languages: Vec<String>,
    pub benchmark: Option<catalog::ModelBenchmark>,
    pub recommended: bool,
    pub supports_streaming: bool,
    pub supports_language_detection: bool,
    pub supports_translation: bool,
    pub installed: bool,
    pub linked: bool,
    pub local_path: Option<String>,
    pub downloading: bool,
    pub verifying: bool,
    pub received: Option<u64>,
    pub total: u64,
    pub error: Option<String>,
    pub custom: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuxModelState {
    pub id: String,
    pub ready: bool,
    pub bytes: u64,
    pub received: Option<u64>,
    pub verifying: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputeDevice {
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: String,
    pub available: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioInputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceModels {
    pub supported: bool,
    pub dir: Option<String>,
    pub default_model_id: String,
    pub benchmark_source: String,
    pub benchmark_tier: String,
    pub loaded_model_id: Option<String>,
    pub loaded_backend: Option<String>,
    pub gpu_compiled: bool,
    pub gpu_available: bool,
    pub gpu_unavailable_reason: Option<String>,
    pub devices: Vec<ComputeDevice>,
    pub microphones: Vec<AudioInputDevice>,
    pub catalog: Vec<VoiceCatalogEntry>,
    pub wake: AuxModelState,
    pub vad: AuxModelState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Issue {
    Denied,
    Offline,
    Downloading,
    Loading,
    Phrase,
    Failed,
}

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RunEvent {
    Downloading {
        model_id: String,
        role: String,
    },
    Loading {
        model_id: String,
    },
    Listening,
    Woke,
    Speech,
    Partial {
        text: String,
    },
    Finished {
        text: String,
        raw_text: Option<String>,
        cleanup_notice: Option<String>,
    },
    Failed {
        issue: Issue,
        message: String,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryEntry {
    pub term: String,
    #[serde(default)]
    pub aliases: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupOptions {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub provider: String,
    pub model: Option<String>,
    pub custom_url: Option<String>,
    pub custom_key: Option<String>,
    pub prompt: Option<String>,
    pub draft_before: Option<String>,
    pub draft_after: Option<String>,
    pub selected_text: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenOptions {
    pub model_id: Option<String>,
    #[serde(default)]
    pub require_exact_model: bool,
    #[serde(default)]
    pub local_only: bool,
    pub language: Option<String>,
    pub wake_phrase: Option<String>,
    #[serde(default)]
    pub hands_free: bool,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default = "default_true")]
    pub filter_silence: bool,
    #[serde(default)]
    pub remove_fillers: bool,
    pub acceleration: Option<String>,
    pub unload_after_secs: Option<u64>,
    pub microphone: Option<String>,
    #[serde(default)]
    pub dictionary: Vec<DictionaryEntry>,
    pub repo_dir: Option<String>,
    pub cleanup: Option<CleanupOptions>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedDictionaryResult {
    pub path: String,
    pub entries: Vec<DictionaryEntry>,
    pub error: Option<String>,
}

#[tauri::command]
pub fn voice_models(voice: State<'_, Voice>) -> VoiceModels {
    voice.models()
}

#[tauri::command]
pub fn voice_listen(
    voice: State<'_, Voice>,
    options: ListenOptions,
    on_event: Channel<RunEvent>,
) -> Result<u32, String> {
    voice.listen(options, on_event)
}

#[tauri::command]
pub fn voice_stop(voice: State<'_, Voice>, run: u32) {
    voice.stop(run);
}

#[tauri::command]
pub fn voice_cancel(voice: State<'_, Voice>, run: u32) {
    voice.cancel(run);
}

#[tauri::command]
pub fn voice_download_model(
    voice: State<'_, Voice>,
    model_id: String,
) -> Result<VoiceModels, String> {
    voice.download_model(model_id)
}

#[tauri::command]
pub fn voice_cancel_download(
    voice: State<'_, Voice>,
    model_id: String,
) -> Result<VoiceModels, String> {
    voice.cancel_download(model_id)
}

#[tauri::command]
pub fn voice_remove_model(
    voice: State<'_, Voice>,
    model_id: String,
) -> Result<VoiceModels, String> {
    voice.remove_model(model_id)
}

#[tauri::command]
pub fn voice_remove_models(voice: State<'_, Voice>) -> Result<VoiceModels, String> {
    voice.remove_models()
}

#[tauri::command]
pub fn voice_link_local(voice: State<'_, Voice>, path: String) -> Result<VoiceModels, String> {
    voice.link_local(path)
}

#[tauri::command]
pub fn voice_unload(voice: State<'_, Voice>) -> Result<VoiceModels, String> {
    voice.unload_now()
}

#[tauri::command]
pub fn voice_shared_dictionary_read(repo_dir: String) -> SharedDictionaryResult {
    post::read_shared_dictionary(std::path::Path::new(&repo_dir))
}

#[tauri::command]
pub fn voice_shared_dictionary_write(
    repo_dir: String,
    entries: Vec<DictionaryEntry>,
) -> Result<(), String> {
    post::write_shared_dictionary(std::path::Path::new(&repo_dir), &entries)
}

#[tauri::command]
pub async fn voice_setup_status() -> setup::VoiceSetupStatus {
    setup::status().await
}

#[tauri::command]
pub async fn voice_setup_install() -> Result<setup::VoiceSetupStatus, String> {
    setup::install().await
}
