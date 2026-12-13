use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

pub const DEFAULT_MODEL_ID: &str = "handy-computer/parakeet-ultra-gguf";
pub const SILERO_VAD_ID: &str = "handy-computer/silero-vad-v6.2-gguf";
pub const SILERO_VAD_REVISION: &str = "97bbd75179f535e4708bccdf61e9278b8b60dfc7";
pub const SILERO_VAD_FILENAME: &str = "silero-vad-v6.2-F32.gguf";
pub const SILERO_VAD_SIZE: u64 = 1_241_056;
pub const SILERO_VAD_SHA256: &str =
    "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6";

pub const WAKE_MODEL_ID: &str = "sherpa-onnx/kws-zipformer-gigaspeech";
pub const WAKE_MODEL_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2";
pub const WAKE_MODEL_SHA256: &str =
    "f170013b4716e41b62b9bfd809687c207cef798ef9bc6534d524e17af9b6561a";
pub const WAKE_MODEL_SIZE: u64 = 17_626_723;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccuracyEntry {
    pub grade: String,
    pub error_percent: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedEntry {
    pub cpu: Option<f64>,
    pub accelerated: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelBenchmark {
    pub accuracy: BTreeMap<String, AccuracyEntry>,
    pub seconds_per_30s: SpeedEntry,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
    pub id: String,
    pub revision: String,
    pub name: String,
    pub description: String,
    pub filename: String,
    pub size: u64,
    pub sha256: String,
    pub license: String,
    pub languages: Vec<String>,
    pub benchmark: Option<ModelBenchmark>,
    pub recommended: bool,
    pub supports_streaming: bool,
    pub supports_language_detection: bool,
    pub supports_translation: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub source: String,
    pub source_version: String,
    pub models: Vec<CatalogModel>,
}

static CATALOG: OnceLock<Catalog> = OnceLock::new();

pub fn catalog() -> &'static Catalog {
    CATALOG.get_or_init(|| {
        let mut parsed: Catalog =
            serde_json::from_str(include_str!("catalog.json")).expect("valid voice catalog.json");
        if let Some(pos) = parsed.models.iter().position(|m| m.id == DEFAULT_MODEL_ID) {
            let mut default_model = parsed.models.remove(pos);
            default_model.recommended = true;
            parsed.models.insert(0, default_model);
        }
        parsed
    })
}

pub fn find_model(id: &str) -> Option<&'static CatalogModel> {
    catalog().models.iter().find(|m| m.id == id)
}

pub fn download_url(id: &str, revision: &str, filename: &str) -> String {
    format!("https://huggingface.co/{id}/resolve/{revision}/{filename}")
}
