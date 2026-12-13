use tauri::ipc::Channel;
use tauri::AppHandle;

use super::catalog;
use super::{AuxModelState, ListenOptions, RunEvent, VoiceCatalogEntry, VoiceModels};

#[derive(Clone)]
pub struct Engine;

impl Engine {
    pub fn new(_app: AppHandle) -> Self {
        Self
    }

    pub fn models(&self) -> VoiceModels {
        let cat = catalog::catalog();
        VoiceModels {
            supported: false,
            dir: None,
            default_model_id: catalog::DEFAULT_MODEL_ID.to_owned(),
            benchmark_source: format!("{} {}", cat.source, cat.source_version),
            benchmark_tier: "cpu".to_owned(),
            loaded_model_id: None,
            loaded_backend: None,
            gpu_compiled: false,
            gpu_available: false,
            gpu_unavailable_reason: Some(crate::platform::unsupported()),
            devices: Vec::new(),
            microphones: Vec::new(),
            catalog: cat
                .models
                .iter()
                .map(|m| VoiceCatalogEntry {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    description: m.description.clone(),
                    filename: m.filename.clone(),
                    size: m.size,
                    license: m.license.clone(),
                    languages: m.languages.clone(),
                    benchmark: m.benchmark.clone(),
                    recommended: m.recommended,
                    supports_streaming: m.supports_streaming,
                    supports_language_detection: m.supports_language_detection,
                    supports_translation: m.supports_translation,
                    installed: false,
                    linked: false,
                    local_path: None,
                    downloading: false,
                    verifying: false,
                    received: None,
                    total: m.size,
                    error: None,
                    custom: false,
                })
                .collect(),
            wake: AuxModelState {
                id: catalog::WAKE_MODEL_ID.to_owned(),
                ready: false,
                bytes: catalog::WAKE_MODEL_SIZE,
                received: None,
                verifying: false,
                error: None,
            },
            vad: AuxModelState {
                id: catalog::SILERO_VAD_ID.to_owned(),
                ready: false,
                bytes: catalog::SILERO_VAD_SIZE,
                received: None,
                verifying: false,
                error: None,
            },
        }
    }

    pub fn listen(&self, _options: ListenOptions, _sink: Channel<RunEvent>) -> Result<u32, String> {
        Err(crate::platform::unsupported())
    }

    pub fn stop(&self, _run: u32) {}

    pub fn cancel(&self, _run: u32) {}

    pub fn download_model(&self, _model_id: String) -> Result<VoiceModels, String> {
        Err(crate::platform::unsupported())
    }

    pub fn cancel_download(&self, _model_id: String) -> Result<VoiceModels, String> {
        Ok(self.models())
    }

    pub fn remove_model(&self, _model_id: String) -> Result<VoiceModels, String> {
        Ok(self.models())
    }

    pub fn remove_models(&self) -> Result<VoiceModels, String> {
        Ok(self.models())
    }

    pub fn link_local(&self, _path: String) -> Result<VoiceModels, String> {
        Err(crate::platform::unsupported())
    }

    pub fn unload_now(&self) -> Result<VoiceModels, String> {
        Ok(self.models())
    }
}
