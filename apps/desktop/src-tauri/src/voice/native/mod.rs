mod capture;
mod models;
mod run;
mod transcribe;
mod wake;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::watch;
use whisper_rs::WhisperContext;

use super::{Issue, ModelId, RunEvent, VoiceModels, MODELS_EVENT};
use models::{Failure, Models};
use run::Signal;
use wake::Spotter;

const MODEL_DIR: &str = "voice";
const UNLOAD_AFTER: Duration = Duration::from_secs(10 * 60);

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

type WhisperResult = Result<Arc<WhisperContext>, Failure>;

enum WhisperSlot {
    Empty,
    Loading(watch::Receiver<Option<WhisperResult>>),
    Loaded(Arc<WhisperContext>),
}

pub enum WhisperHandle {
    Ready(Arc<WhisperContext>),
    Pending(watch::Receiver<Option<WhisperResult>>),
}

impl WhisperHandle {
    pub async fn wait(self) -> WhisperResult {
        match self {
            Self::Ready(context) => Ok(context),
            Self::Pending(mut rx) => loop {
                if let Some(result) = rx.borrow_and_update().clone() {
                    return result;
                }
                if rx.changed().await.is_err() {
                    return Err((Issue::Failed, "the speech model stopped loading".to_owned()));
                }
            },
        }
    }
}

struct Inner {
    app: AppHandle,
    models: Models,
    active: Mutex<HashMap<u32, watch::Sender<Signal>>>,
    next_run: AtomicU32,
    idle: AtomicU64,
    whisper: Mutex<WhisperSlot>,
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
                models: Models::new(dir),
                active: Mutex::new(HashMap::new()),
                next_run: AtomicU32::new(1),
                idle: AtomicU64::new(0),
                whisper: Mutex::new(WhisperSlot::Empty),
                spotter: Mutex::new(None),
            }),
        }
    }

    pub fn models(&self) -> VoiceModels {
        self.inner.snapshot()
    }

    pub fn listen(
        &self,
        wake_phrase: Option<String>,
        hands_free: bool,
        sink: Channel<RunEvent>,
    ) -> Result<u32, String> {
        let id = self.inner.next_run.fetch_add(1, Ordering::Relaxed);
        let (signal, rx) = watch::channel(Signal::Go);
        self.inner
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, signal);
        self.inner.idle.fetch_add(1, Ordering::Relaxed);
        let request = run::Request {
            wake_phrase: wake_phrase
                .map(|phrase| phrase.trim().to_owned())
                .filter(|phrase| !phrase.is_empty()),
            hands_free,
        };
        let inner = self.inner.clone();
        tauri::async_runtime::spawn(async move {
            run::run(&inner, request, &sink, rx).await;
            inner.finish(id);
        });
        Ok(id)
    }

    pub fn stop(&self, run: u32) {
        self.inner.signal(run, Signal::Stop);
    }

    pub fn cancel(&self, run: u32) {
        self.inner.signal(run, Signal::Cancel);
    }

    pub fn remove_models(&self) -> Result<VoiceModels, String> {
        let active = self.inner.active.lock().unwrap_or_else(|e| e.into_inner());
        if !active.is_empty() {
            return Err(crate::host_text!("voiceListening"));
        }
        self.inner.unload();
        self.inner.models.remove()?;
        self.inner.publish();
        Ok(self.inner.snapshot())
    }
}

impl Inner {
    fn snapshot(&self) -> VoiceModels {
        self.models.settle();
        VoiceModels {
            supported: true,
            dir: self
                .models
                .dir()
                .map(|dir| dir.to_string_lossy().into_owned()),
            models: self.models.states(),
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

    fn finish(self: &Arc<Self>, run: u32) {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&run);
        let ticket = self.idle.fetch_add(1, Ordering::Relaxed) + 1;
        let inner = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(UNLOAD_AFTER).await;
            let idle = inner.idle.load(Ordering::Relaxed) == ticket;
            let quiet = inner
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty();
            if idle && quiet {
                inner.unload();
            }
        });
    }

    fn unload(&self) {
        *self.whisper.lock().unwrap_or_else(|e| e.into_inner()) = WhisperSlot::Empty;
        self.spotter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }

    async fn ensure(self: &Arc<Self>, id: ModelId) -> Result<(), Failure> {
        let inner = self.clone();
        let outcome = self.models.ensure(id, move || inner.publish()).await;
        self.publish();
        outcome
    }

    fn cached_whisper(&self) -> Option<Arc<WhisperContext>> {
        match &*self.whisper.lock().unwrap_or_else(|e| e.into_inner()) {
            WhisperSlot::Loaded(context) => Some(context.clone()),
            _ => None,
        }
    }

    fn start_whisper(self: &Arc<Self>) -> Result<WhisperHandle, Failure> {
        let mut slot = self.whisper.lock().unwrap_or_else(|e| e.into_inner());
        match &*slot {
            WhisperSlot::Loaded(context) => return Ok(WhisperHandle::Ready(context.clone())),
            WhisperSlot::Loading(rx) => return Ok(WhisperHandle::Pending(rx.clone())),
            WhisperSlot::Empty => {}
        }
        let path = self.models.dictation_path()?;
        let (tx, rx) = watch::channel(None);
        *slot = WhisperSlot::Loading(rx.clone());
        drop(slot);
        let inner = self.clone();
        tauri::async_runtime::spawn(async move {
            let loaded = tokio::task::spawn_blocking(move || transcribe::load(&path))
                .await
                .map_err(|error| (Issue::Failed, error.to_string()))
                .and_then(|result| {
                    result
                        .map(Arc::new)
                        .map_err(|message| (Issue::Failed, message))
                });
            {
                let mut slot = inner.whisper.lock().unwrap_or_else(|e| e.into_inner());
                if matches!(*slot, WhisperSlot::Loading(_)) {
                    *slot = match &loaded {
                        Ok(context) => WhisperSlot::Loaded(context.clone()),
                        Err(_) => WhisperSlot::Empty,
                    };
                }
            }
            let _ = tx.send(Some(loaded));
        });
        Ok(WhisperHandle::Pending(rx))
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
        let files = self.models.wake_files()?;
        let phrase = phrase.to_owned();
        let spotter = tokio::task::spawn_blocking(move || Spotter::load(&files, &phrase))
            .await
            .map_err(|error| (Issue::Failed, error.to_string()))??;
        let spotter = Arc::new(spotter);
        *self.spotter.lock().unwrap_or_else(|e| e.into_inner()) = Some(spotter.clone());
        Ok(spotter)
    }
}
