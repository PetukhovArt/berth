mod capture;
#[path = "engine.rs"]
mod inference;
mod run;
mod store;
mod upgrade;
mod wake;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::watch;
use transcribe_cpp::Model;

use super::catalog;
use super::{Issue, ListenOptions, RunEvent, VoiceModels, MODELS_EVENT};
use run::Signal;
use store::{Failure, Store, WakeFiles};
use upgrade::{model_for_dictation, LEGACY_WHISPER_ID};
use wake::Spotter;

const MODEL_DIR: &str = "voice";

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

type AsrResult = Result<Arc<Model>, Failure>;

struct LoadedAsr {
    model_id: String,
    path: PathBuf,
    acceleration: String,
    backend: String,
    model: Arc<Model>,
}

enum AsrSlot {
    Empty,
    Loading {
        model_id: String,
        path: PathBuf,
        acceleration: String,
        rx: watch::Receiver<Option<AsrResult>>,
    },
    Loaded(LoadedAsr),
}

pub enum AsrHandle {
    Ready(Arc<Model>),
    Pending(watch::Receiver<Option<AsrResult>>),
}

impl AsrHandle {
    pub async fn ready(&mut self) -> AsrResult {
        match self {
            Self::Ready(model) => Ok(model.clone()),
            Self::Pending(rx) => loop {
                if let Some(result) = rx.borrow_and_update().clone() {
                    return result;
                }
                if rx.changed().await.is_err() {
                    return Err((Issue::Failed, crate::host_text!("voiceLoadStopped")));
                }
            },
        }
    }

    pub async fn wait(mut self) -> AsrResult {
        self.ready().await
    }
}

struct Inner {
    app: AppHandle,
    store: Store,
    active: Mutex<HashMap<u32, watch::Sender<Signal>>>,
    next_run: AtomicU32,
    idle: AtomicU64,
    asr: Mutex<AsrSlot>,
    vad: Mutex<Option<Arc<Model>>>,
    spotter: Mutex<Option<Arc<Spotter>>>,
}

impl Engine {
    pub fn new(app: AppHandle) -> Self {
        let dir = app
            .path()
            .app_local_data_dir()
            .ok()
            .map(|dir| dir.join(MODEL_DIR));
        Self {
            inner: Arc::new(Inner {
                app,
                store: Store::new(dir),
                active: Mutex::new(HashMap::new()),
                next_run: AtomicU32::new(1),
                idle: AtomicU64::new(0),
                asr: Mutex::new(AsrSlot::Empty),
                vad: Mutex::new(None),
                spotter: Mutex::new(None),
            }),
        }
    }

    pub fn models(&self) -> VoiceModels {
        self.inner.store.refresh_external_cache();
        self.inner.snapshot()
    }

    pub fn listen(&self, options: ListenOptions, sink: Channel<RunEvent>) -> Result<u32, String> {
        let id = self.inner.next_run.fetch_add(1, Ordering::Relaxed);
        let (signal, rx) = watch::channel(Signal::Go);
        self.inner
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, signal);
        self.inner.idle.fetch_add(1, Ordering::Relaxed);
        let model_id = options
            .model_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(catalog::DEFAULT_MODEL_ID)
            .to_owned();
        let acceleration = options
            .acceleration
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("auto")
            .to_owned();
        let unload_after = options.unload_after_secs;
        let require_exact_model = options.require_exact_model;
        let mut request = run::Request {
            model_id,
            language: options.language,
            wake_phrase: options
                .wake_phrase
                .map(|phrase| phrase.trim().to_owned())
                .filter(|phrase| !phrase.is_empty()),
            hands_free: options.hands_free,
            streaming: options.streaming,
            filter_silence: options.filter_silence,
            remove_fillers: options.remove_fillers,
            acceleration,
            microphone: options.microphone,
            dictionary: options.dictionary,
            repo_dir: options.repo_dir,
            cleanup: options.cleanup,
        };
        let inner = self.inner.clone();
        tauri::async_runtime::spawn(async move {
            if !require_exact_model && request.model_id == catalog::DEFAULT_MODEL_ID {
                let store = inner.clone();
                // Verifying an existing file can hash hundreds of MB on first use.
                let effective = tokio::task::spawn_blocking(move || {
                    model_for_dictation(
                        catalog::DEFAULT_MODEL_ID,
                        catalog::DEFAULT_MODEL_ID,
                        true,
                        || store.store.is_model_ready(catalog::DEFAULT_MODEL_ID),
                        || store.store.is_model_ready(LEGACY_WHISPER_ID),
                    )
                })
                .await;
                match effective {
                    Ok(model_id) => request.model_id = model_id.to_owned(),
                    Err(_) => {
                        if *rx.borrow() != Signal::Cancel {
                            let _ = sink.send(RunEvent::Failed {
                                issue: Issue::Failed,
                                message: crate::host_text!("voiceLoadStopped"),
                            });
                        }
                        inner.finish(id, unload_after);
                        return;
                    }
                }
            }
            if *rx.borrow() == Signal::Cancel {
                inner.finish(id, unload_after);
                return;
            }
            if request.model_id == LEGACY_WHISPER_ID {
                // Don't start an auxiliary download merely because an offline
                // upgrade selected the existing model.
                request.filter_silence &= inner.store.is_vad_ready();
                if request.wake_phrase.is_some() && !inner.store.is_wake_ready() {
                    let _ = sink.send(RunEvent::Failed {
                        issue: Issue::Failed,
                        message: crate::host_text!("voiceWakeOfflineUnavailable"),
                    });
                    inner.finish(id, unload_after);
                    return;
                }
            }
            run::run(&inner, request, &sink, rx).await;
            inner.finish(id, unload_after);
        });
        Ok(id)
    }

    pub fn stop(&self, run: u32) {
        self.inner.signal(run, Signal::Stop);
    }

    pub fn cancel(&self, run: u32) {
        self.inner.signal(run, Signal::Cancel);
    }

    pub fn download_model(&self, model_id: String) -> Result<VoiceModels, String> {
        let inner = self.inner.clone();
        self.inner
            .store
            .start_model_download(&model_id, move || inner.publish())
            .map_err(|(_, msg)| msg)?;
        self.inner.publish();
        Ok(self.inner.snapshot())
    }

    pub fn cancel_download(&self, model_id: String) -> Result<VoiceModels, String> {
        self.inner.store.cancel_download(&model_id);
        self.inner.publish();
        Ok(self.inner.snapshot())
    }

    pub fn remove_model(&self, model_id: String) -> Result<VoiceModels, String> {
        let active = self.inner.active.lock().unwrap_or_else(|e| e.into_inner());
        if !active.is_empty() {
            return Err(crate::host_text!("voiceListening"));
        }
        drop(active);
        {
            let mut slot = self.inner.asr.lock().unwrap_or_else(|e| e.into_inner());
            let matches = match &*slot {
                AsrSlot::Loaded(loaded) => loaded.model_id == model_id,
                AsrSlot::Loading { model_id: id, .. } => id == &model_id,
                AsrSlot::Empty => false,
            };
            if matches {
                *slot = AsrSlot::Empty;
            }
        }
        self.inner.store.remove_model(&model_id)?;
        self.inner.publish();
        Ok(self.inner.snapshot())
    }

    pub fn remove_models(&self) -> Result<VoiceModels, String> {
        let active = self.inner.active.lock().unwrap_or_else(|e| e.into_inner());
        if !active.is_empty() {
            return Err(crate::host_text!("voiceListening"));
        }
        drop(active);
        self.inner.unload();
        self.inner.store.remove_all()?;
        self.inner.publish();
        Ok(self.inner.snapshot())
    }

    pub fn link_local(&self, path: String) -> Result<VoiceModels, String> {
        self.inner.store.link_local(&path)?;
        self.inner.publish();
        Ok(self.inner.snapshot())
    }

    pub fn unload_now(&self) -> Result<VoiceModels, String> {
        let active = self.inner.active.lock().unwrap_or_else(|e| e.into_inner());
        if !active.is_empty() {
            return Err(crate::host_text!("voiceListening"));
        }
        drop(active);
        self.inner.unload();
        self.inner.publish();
        Ok(self.inner.snapshot())
    }
}

impl Inner {
    fn snapshot(&self) -> VoiceModels {
        self.store.settle();
        let cat = catalog::catalog();
        let hw = inference::discover_hardware();
        let (loaded_model_id, loaded_backend) =
            match &*self.asr.lock().unwrap_or_else(|e| e.into_inner()) {
                AsrSlot::Loaded(loaded) => {
                    (Some(loaded.model_id.clone()), Some(loaded.backend.clone()))
                }
                _ => (None, None),
            };
        let benchmark_tier = if hw.gpu_available {
            "accelerated"
        } else {
            "cpu"
        };
        VoiceModels {
            supported: true,
            dir: self
                .store
                .dir()
                .map(|dir| dir.to_string_lossy().into_owned()),
            default_model_id: catalog::DEFAULT_MODEL_ID.to_owned(),
            benchmark_source: format!("{} {}", cat.source, cat.source_version),
            benchmark_tier: benchmark_tier.to_owned(),
            loaded_model_id,
            loaded_backend,
            gpu_compiled: hw.gpu_compiled,
            gpu_available: hw.gpu_available,
            gpu_unavailable_reason: hw.gpu_unavailable_reason,
            devices: hw.devices,
            microphones: capture::list_devices(),
            catalog: self.store.catalog_entries(),
            wake: self.store.wake_state(),
            vad: self.store.vad_state(),
        }
    }

    fn publish(&self) {
        let _ = self.app.emit(MODELS_EVENT, self.snapshot());
    }

    fn signal(&self, run: u32, signal: Signal) {
        let active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sender) = active.get(&run) {
            sender.send_replace(signal);
        }
    }

    fn finish(self: &Arc<Self>, run: u32, unload_after_secs: Option<u64>) {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&run);
        let ticket = self.idle.fetch_add(1, Ordering::Relaxed) + 1;
        let Some(delay_secs) = unload_after_secs else {
            return;
        };
        if delay_secs == u64::MAX {
            return;
        }
        if delay_secs == 0 {
            let quiet = self
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty();
            if quiet {
                self.unload();
                self.publish();
            }
            return;
        }
        let inner = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(delay_secs)).await;
            let idle = inner.idle.load(Ordering::Relaxed) == ticket;
            let quiet = inner
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty();
            if idle && quiet {
                inner.unload();
                inner.publish();
            }
        });
    }

    fn unload(&self) {
        *self.asr.lock().unwrap_or_else(|e| e.into_inner()) = AsrSlot::Empty;
        self.vad.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.spotter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }

    async fn ensure_model(
        self: &Arc<Self>,
        model_id: &str,
        on_download: impl FnOnce(),
    ) -> Result<PathBuf, Failure> {
        let inner = self.clone();
        let outcome = self
            .store
            .ensure_model(model_id, move || inner.publish(), on_download)
            .await;
        self.publish();
        outcome
    }

    async fn ensure_wake(
        self: &Arc<Self>,
        on_download: impl FnOnce(),
    ) -> Result<WakeFiles, Failure> {
        let inner = self.clone();
        let outcome = self
            .store
            .ensure_wake(move || inner.publish(), on_download)
            .await;
        self.publish();
        outcome
    }

    fn prefetch_vad(self: &Arc<Self>) {
        let inner = self.clone();
        self.store.start_vad_download(move || inner.publish());
    }

    async fn load_ready_vad(self: &Arc<Self>) -> Result<Option<Arc<Model>>, Failure> {
        if let Some(model) = self.vad.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            return Ok(Some(model));
        }
        if !self.store.is_vad_ready() {
            return Ok(None);
        }
        let path = self.store.vad_path()?;
        let model = tokio::task::spawn_blocking(move || inference::load_vad(&path))
            .await
            .map_err(|_| (Issue::Failed, crate::host_text!("voiceLoadStopped")))?
            .map_err(|message| (Issue::Failed, message))?;
        let arc = Arc::new(model);
        *self.vad.lock().unwrap_or_else(|e| e.into_inner()) = Some(arc.clone());
        Ok(Some(arc))
    }

    fn cached_asr(
        &self,
        model_id: &str,
        acceleration: &str,
        path: &std::path::Path,
    ) -> Option<Arc<Model>> {
        match &*self.asr.lock().unwrap_or_else(|e| e.into_inner()) {
            AsrSlot::Loaded(loaded)
                if loaded.model_id == model_id
                    && loaded.acceleration == acceleration
                    && loaded.path == path =>
            {
                Some(loaded.model.clone())
            }
            _ => None,
        }
    }

    fn start_asr(self: &Arc<Self>, model_id: &str, acceleration: &str, path: PathBuf) -> AsrHandle {
        let mut slot = self.asr.lock().unwrap_or_else(|e| e.into_inner());
        match &*slot {
            AsrSlot::Loaded(loaded)
                if loaded.model_id == model_id
                    && loaded.acceleration == acceleration
                    && loaded.path == path =>
            {
                return AsrHandle::Ready(loaded.model.clone());
            }
            AsrSlot::Loading {
                model_id: id,
                path: loading_path,
                acceleration: acc,
                rx,
            } if id == model_id && acc == acceleration && loading_path == &path => {
                return AsrHandle::Pending(rx.clone());
            }
            _ => {}
        }
        let (tx, rx) = watch::channel(None);
        *slot = AsrSlot::Loading {
            model_id: model_id.to_owned(),
            path: path.clone(),
            acceleration: acceleration.to_owned(),
            rx: rx.clone(),
        };
        drop(slot);
        let inner = self.clone();
        let id_owned = model_id.to_owned();
        let acc_owned = acceleration.to_owned();
        tauri::async_runtime::spawn(async move {
            let acc_for_load = acc_owned.clone();
            let path_for_load = path.clone();
            let loaded = tokio::task::spawn_blocking(move || {
                inference::load_asr(&path_for_load, &acc_for_load)
            })
            .await
            .map_err(|_| (Issue::Failed, crate::host_text!("voiceLoadStopped")))
            .and_then(|result| result.map_err(|message| (Issue::Failed, message)));
            let handle_result: AsrResult = match loaded {
                Ok((model, backend)) => {
                    let arc = Arc::new(model);
                    {
                        let mut slot = inner.asr.lock().unwrap_or_else(|e| e.into_inner());
                        if matches!(
                            &*slot,
                            AsrSlot::Loading {
                                model_id,
                                path: loading_path,
                                acceleration,
                                ..
                            } if model_id == &id_owned && acceleration == &acc_owned && loading_path == &path
                        ) {
                            *slot = AsrSlot::Loaded(LoadedAsr {
                                model_id: id_owned.clone(),
                                path: path.clone(),
                                acceleration: acc_owned.clone(),
                                backend,
                                model: arc.clone(),
                            });
                        }
                    }
                    inner.publish();
                    Ok(arc)
                }
                Err(err) => {
                    let mut slot = inner.asr.lock().unwrap_or_else(|e| e.into_inner());
                    if matches!(
                        &*slot,
                        AsrSlot::Loading {
                            model_id,
                            path: loading_path,
                            acceleration,
                            ..
                        } if model_id == &id_owned && acceleration == &acc_owned && loading_path == &path
                    ) {
                        *slot = AsrSlot::Empty;
                    }
                    Err(err)
                }
            };
            let _ = tx.send(Some(handle_result));
        });
        AsrHandle::Pending(rx)
    }

    async fn spotter(&self, phrase: &str) -> Result<Arc<Spotter>, Failure> {
        if let Some(spotter) = self
            .spotter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .filter(|spotter| spotter.phrase() == phrase)
        {
            return Ok(spotter);
        }
        let files = self.store.wake_files()?;
        let phrase = phrase.to_owned();
        let spotter = tokio::task::spawn_blocking(move || Spotter::load(&files, &phrase))
            .await
            .map_err(|_| (Issue::Failed, crate::host_text!("voiceWakeLoadFailed")))??;
        let spotter = Arc::new(spotter);
        *self.spotter.lock().unwrap_or_else(|e| e.into_inner()) = Some(spotter.clone());
        Ok(spotter)
    }
}
