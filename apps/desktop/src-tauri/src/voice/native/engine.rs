use std::borrow::Cow;
use std::path::Path;
use std::sync::Once;

use transcribe_cpp::{
    Backend, CancelToken, DeviceType, Feature, Model, ModelOptions, Role, RunOptions,
    SessionOptions, StreamOptions, VadOptions, VadSessionOptions,
};

use super::super::ComputeDevice;
use super::capture::SAMPLE_RATE;

const MIN_SAMPLES: usize = SAMPLE_RATE as usize * 6 / 10;
const MAX_THREADS: i32 = 8;

static INIT: Once = Once::new();

pub struct GgufMeta {
    pub is_asr: bool,
    pub languages: Vec<String>,
    pub supports_streaming: bool,
    pub supports_language_detection: bool,
}

pub struct HardwareSnapshot {
    pub gpu_compiled: bool,
    pub gpu_available: bool,
    pub gpu_unavailable_reason: Option<String>,
    pub devices: Vec<ComputeDevice>,
}

fn init_once() {
    INIT.call_once(|| {
        transcribe_cpp::disable_logging();
        #[cfg(all(windows, feature = "voice-vulkan"))]
        if !vulkan_runtime_ok() {
            let _ = transcribe_cpp::init_backends_with(
                None::<&Path>,
                transcribe_cpp::BackendMask::for_backend(Backend::Cpu),
            );
            return;
        }
        let _ = transcribe_cpp::init_backends_default();
    });
}

pub fn gpu_compiled() -> bool {
    cfg!(target_os = "macos") || cfg!(feature = "voice-vulkan")
}

#[cfg(all(windows, feature = "voice-vulkan"))]
fn vulkan_runtime_ok() -> bool {
    crate::platform::vulkan_loads()
}

pub fn discover_hardware() -> HardwareSnapshot {
    init_once();
    #[cfg(all(windows, feature = "voice-vulkan"))]
    if !vulkan_runtime_ok() {
        return HardwareSnapshot {
            gpu_compiled: true,
            gpu_available: false,
            gpu_unavailable_reason: Some(crate::host_text!("voiceGpuVulkanMissing")),
            devices: Vec::new(),
        };
    }
    #[cfg(all(windows, not(feature = "voice-vulkan")))]
    {
        return HardwareSnapshot {
            gpu_compiled: false,
            gpu_available: false,
            gpu_unavailable_reason: Some(crate::host_text!("voiceGpuNotBuilt")),
            devices: Vec::new(),
        };
    }
    #[allow(unreachable_code, reason = "Windows non-vulkan returns early above")]
    let compiled = gpu_compiled();
    let raw_devices = transcribe_cpp::devices();
    let mut devices = Vec::new();
    for dev in raw_devices {
        if matches!(dev.device_type, DeviceType::Cpu) {
            continue;
        }
        let id = dev
            .device_uuid
            .clone()
            .or_else(|| dev.device_id.clone())
            .unwrap_or_else(|| dev.name.clone());
        devices.push(ComputeDevice {
            id,
            name: dev.name,
            description: dev.description,
            kind: dev.kind,
            available: true,
            reason: None,
        });
    }
    let gpu_available = !devices.is_empty();
    let reason = if !compiled {
        Some(crate::host_text!("voiceGpuNotBuilt"))
    } else if !gpu_available {
        Some(crate::host_text!("voiceGpuNoDevice"))
    } else {
        None
    };
    HardwareSnapshot {
        gpu_compiled: compiled,
        gpu_available,
        gpu_unavailable_reason: reason,
        devices,
    }
}

pub fn inspect_gguf(path: &Path) -> Result<GgufMeta, String> {
    init_once();
    let options = ModelOptions {
        backend: Backend::Cpu,
        metadata_only: true,
        ..Default::default()
    };
    let model = Model::load_with(path, &options)
        .map_err(|error| crate::host_text!("speechModelLoadFailed", error = error))?;
    let is_asr = model.roles().contains(Role::Asr);
    if !is_asr {
        return Ok(GgufMeta {
            is_asr: false,
            languages: Vec::new(),
            supports_streaming: false,
            supports_language_detection: false,
        });
    }
    let caps = model.capabilities().ok();
    Ok(GgufMeta {
        is_asr: true,
        languages: caps
            .as_ref()
            .map(|c| c.languages.clone())
            .unwrap_or_default(),
        supports_streaming: caps.as_ref().is_some_and(|c| c.supports_streaming),
        supports_language_detection: caps.as_ref().is_some_and(|c| c.supports_language_detect),
    })
}

pub fn load_asr(path: &Path, acceleration: &str) -> Result<(Model, String), String> {
    init_once();
    let options = resolve_model_options(acceleration);
    let model = Model::load_with(path, &options)
        .map_err(|error| crate::host_text!("speechModelLoadFailed", error = error))?;
    let backend = model.backend();
    Ok((model, backend))
}

pub fn load_vad(path: &Path) -> Result<Model, String> {
    init_once();
    let options = ModelOptions {
        backend: Backend::Cpu,
        ..Default::default()
    };
    Model::load_with(path, &options)
        .map_err(|error| crate::host_text!("speechModelLoadFailed", error = error))
}

fn resolve_model_options(acceleration: &str) -> ModelOptions {
    let trimmed = acceleration.trim();
    if trimmed.eq_ignore_ascii_case("cpu") {
        return ModelOptions {
            backend: Backend::Cpu,
            ..Default::default()
        };
    }
    #[cfg(all(windows, not(feature = "voice-vulkan")))]
    {
        return ModelOptions {
            backend: Backend::Cpu,
            ..Default::default()
        };
    }
    #[cfg(all(windows, feature = "voice-vulkan"))]
    if !vulkan_runtime_ok() {
        return ModelOptions {
            backend: Backend::Cpu,
            ..Default::default()
        };
    }
    #[allow(unreachable_code, reason = "Windows non-vulkan returns early above")]
    if let Some(wanted_id) = trimmed.strip_prefix("gpu:") {
        for dev in transcribe_cpp::devices() {
            if matches!(dev.device_type, DeviceType::Cpu) {
                continue;
            }
            let matches_id = dev.device_uuid.as_deref() == Some(wanted_id)
                || dev.device_id.as_deref() == Some(wanted_id)
                || dev.name == wanted_id;
            if matches_id {
                let backend = match dev.kind.as_str() {
                    "metal" => Backend::Metal,
                    "vulkan" => Backend::Vulkan,
                    "cuda" => Backend::Cuda,
                    "rocm" => Backend::Rocm,
                    _ => Backend::Auto,
                };
                return ModelOptions {
                    backend,
                    device: Some(dev),
                    ..Default::default()
                };
            }
        }
    }
    ModelOptions {
        backend: Backend::Auto,
        ..Default::default()
    }
}

pub fn thread_count() -> i32 {
    std::thread::available_parallelism()
        .map(|n| n.get() as i32)
        .unwrap_or(4)
        .clamp(1, MAX_THREADS)
}

pub fn build_run_options(
    model: &Model,
    language: Option<&str>,
    vocabulary: &[String],
) -> RunOptions {
    let mut options = RunOptions::default();
    let lang = language
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("auto"));
    let caps = model.capabilities().ok();
    match (lang, caps.as_ref()) {
        (Some(code), Some(c)) if !c.languages.is_empty() => {
            if let Some(matched) = c.languages.iter().find(|l| l.eq_ignore_ascii_case(code)) {
                options.language = Some(matched.clone());
            } else if !c.supports_language_detect {
                options.language = c.languages.first().cloned();
            }
        }
        (Some(code), _) => {
            options.language = Some(code.to_owned());
        }
        (None, Some(c)) if !c.supports_language_detect && !c.languages.is_empty() => {
            options.language = c.languages.first().cloned();
        }
        (None, _) => {}
    }
    if !vocabulary.is_empty() && model.supports(Feature::Vocabulary) {
        options.vocabulary = vocabulary.to_vec();
    }
    options
}

pub fn transcribe_clip(
    model: &Model,
    samples: &[f32],
    language: Option<&str>,
    vocabulary: &[String],
    cancel: Option<&CancelToken>,
) -> Result<String, String> {
    let session_opts = SessionOptions {
        n_threads: thread_count(),
        ..Default::default()
    };
    let mut session = model
        .session_with(&session_opts)
        .map_err(|error| crate::host_text!("speechTranscribeFailed", error = error))?;
    if let Some(token) = cancel {
        session.set_cancel_token(token);
    }
    let run_opts = build_run_options(model, language, vocabulary);
    let audio: Cow<'_, [f32]> = if samples.len() < MIN_SAMPLES {
        let mut padded = samples.to_vec();
        padded.resize(MIN_SAMPLES, 0.0);
        Cow::Owned(padded)
    } else {
        Cow::Borrowed(samples)
    };
    let transcript = session
        .run(&audio, &run_opts)
        .map_err(|error| crate::host_text!("speechTranscribeFailed", error = error))?;
    Ok(transcript.text)
}

pub fn filter_silence_vad(vad_model: &Model, samples: &[f32]) -> Result<Vec<f32>, String> {
    let session_opts = VadSessionOptions { n_threads: 1 };
    let mut session = vad_model
        .vad_session_with(&session_opts)
        .map_err(|error| error.to_string())?;
    let options = VadOptions {
        threshold: 0.35,
        min_speech_ms: 120,
        min_silence_ms: 300,
        speech_pad_ms: 200,
        ..Default::default()
    };
    let result = session
        .run(samples, &options)
        .map_err(|error| error.to_string())?;
    if result.segments.is_empty() {
        return Ok(Vec::new());
    }
    let mut filtered = Vec::new();
    for seg in result.segments {
        let start = (seg.start_sample.max(0) as usize).min(samples.len());
        let end = (seg.end_sample.max(0) as usize).min(samples.len());
        if end > start {
            filtered.extend_from_slice(&samples[start..end]);
        }
    }
    Ok(filtered)
}

pub fn supports_streaming(model: &Model) -> bool {
    model
        .capabilities()
        .map(|caps| caps.supports_streaming)
        .unwrap_or(false)
}

pub fn default_stream_options() -> StreamOptions {
    StreamOptions::default()
}
