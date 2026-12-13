use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;

use super::super::catalog::{self, CatalogModel};
use super::super::{AuxModelState, Issue, VoiceCatalogEntry};
use super::inference;
use super::upgrade::{
    LEGACY_WHISPER_FILE, LEGACY_WHISPER_ID, LEGACY_WHISPER_SHA256, LEGACY_WHISPER_SIZE,
};

pub type Failure = (Issue, String);

const WAKE_DIR: &str = "kws";
const VAD_FILE: &str = catalog::SILERO_VAD_FILENAME;
const LINKS_FILE: &str = "links.json";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const DOWNLOAD_ATTEMPTS: usize = 3;

pub struct WakeFiles {
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
    pub tokens: PathBuf,
}

impl WakeFiles {
    fn in_dir(dir: &Path) -> Self {
        Self {
            encoder: dir.join("encoder.onnx"),
            decoder: dir.join("decoder.onnx"),
            joiner: dir.join("joiner.onnx"),
            tokens: dir.join("tokens.txt"),
        }
    }

    fn verified(&self) -> bool {
        [
            (
                &self.encoder,
                4_807_159,
                "1e721676515bcd42a186979733981213c66c80db680e1cc582dfedf3be76e678",
            ),
            (
                &self.decoder,
                1_063_189,
                "f61ebd3eed3773a44d088d53dfae92dbb6aec4839f4dcaee2d402414741663a3",
            ),
            (
                &self.joiner,
                163_380,
                "eae9da0c7e1e6c6a3f4cc42d167899c388f6c6701b94cb96320e4f55df79624c",
            ),
            (
                &self.tokens,
                5_006,
                "fd2ded4050a55d2b1578870ba8697d02371980217806b7558bd0a5cc60f3ba53",
            ),
        ]
        .into_iter()
        .all(|(path, size, hash)| is_verified_file(path, size, hash))
    }

    fn all(&self) -> [&PathBuf; 4] {
        [&self.encoder, &self.decoder, &self.joiner, &self.tokens]
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct VerifiedSidecar {
    size: u64,
    mtime_ms: u128,
    sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkedModel {
    id: String,
    path: String,
    name: String,
    filename: String,
    size: u64,
    languages: Vec<String>,
    supports_streaming: bool,
    supports_language_detection: bool,
    custom: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct LinksManifest {
    #[serde(default)]
    links: Vec<LinkedModel>,
    #[serde(default)]
    ignored_external: Vec<String>,
}

#[derive(Clone, Debug)]
enum Progress {
    Pending,
    Downloading(u64, u64),
    Verifying(u64),
    Done,
    Cancelled,
    Failed(Issue, String),
}

struct ActiveTransfer {
    tx: watch::Sender<Progress>,
    rx: watch::Receiver<Progress>,
    cancel: watch::Sender<bool>,
}

pub struct Store {
    dir: Option<PathBuf>,
    transfers: Mutex<HashMap<String, ActiveTransfer>>,
    file_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    errors: Mutex<HashMap<String, String>>,
    links: Mutex<LinksManifest>,
    external_cache: Mutex<HashMap<String, PathBuf>>,
}

impl Store {
    pub fn new(dir: Option<PathBuf>) -> Self {
        let manifest = dir.as_deref().map(load_links).unwrap_or_default();
        let external = scan_external_caches();
        Self {
            dir,
            transfers: Mutex::new(HashMap::new()),
            file_locks: Mutex::new(HashMap::new()),
            errors: Mutex::new(HashMap::new()),
            links: Mutex::new(manifest),
            external_cache: Mutex::new(external),
        }
    }

    fn file_lock(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.file_locks.lock().unwrap_or_else(|e| e.into_inner());
        locks
            .entry(id.to_owned())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    pub fn refresh_external_cache(&self) {
        let external = scan_external_caches();
        *self
            .external_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = external;
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    fn root(&self) -> Result<&Path, Failure> {
        self.dir
            .as_deref()
            .ok_or_else(|| (Issue::Failed, crate::host_text!("voiceNoDataDir")))
    }

    fn managed_model_path(&self, model: &CatalogModel) -> Result<PathBuf, Failure> {
        Ok(self.root()?.join(&model.filename))
    }

    pub fn vad_path(&self) -> Result<PathBuf, Failure> {
        Ok(self.root()?.join(VAD_FILE))
    }

    pub fn wake_files(&self) -> Result<WakeFiles, Failure> {
        Ok(WakeFiles::in_dir(&self.root()?.join(WAKE_DIR)))
    }

    pub fn resolve_model_path(&self, model_id: &str) -> Result<Option<(PathBuf, bool)>, Failure> {
        if model_id == LEGACY_WHISPER_ID {
            // The original, complete model installed by the previous Berth release.
            let path = self.root()?.join(LEGACY_WHISPER_FILE);
            return Ok(
                is_verified_file(&path, LEGACY_WHISPER_SIZE, LEGACY_WHISPER_SHA256)
                    .then_some((path, false)),
            );
        }
        let links = self.links.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(entry) = links.links.iter().find(|item| item.id == model_id) {
            let path = PathBuf::from(&entry.path);
            if linked_model_is_ready(entry, &path) {
                return Ok(Some((path, true)));
            }
        }
        if let Some(spec) = catalog::find_model(model_id) {
            let managed = self.managed_model_path(spec)?;
            if is_verified_file(&managed, spec.size, &spec.sha256) {
                return Ok(Some((managed, false)));
            }
            if !links.ignored_external.iter().any(|id| id == model_id) {
                let cached = self
                    .external_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(model_id)
                    .cloned();
                if let Some(external) =
                    cached.filter(|p| is_verified_file(p, spec.size, &spec.sha256))
                {
                    return Ok(Some((external, true)));
                }
                if let Some(external) = discover_external_cache(spec) {
                    self.external_cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(model_id.to_owned(), external.clone());
                    return Ok(Some((external, true)));
                }
            }
        }
        Ok(None)
    }

    pub fn is_model_ready(&self, model_id: &str) -> bool {
        self.resolve_model_path(model_id).ok().flatten().is_some()
    }

    pub fn is_vad_ready(&self) -> bool {
        self.vad_path().is_ok_and(|path| {
            is_verified_file(&path, catalog::SILERO_VAD_SIZE, catalog::SILERO_VAD_SHA256)
        })
    }

    pub fn is_wake_ready(&self) -> bool {
        self.wake_files().is_ok_and(|files| files.verified())
    }

    pub fn is_downloading(&self, id: &str) -> bool {
        let transfers = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
        transfers.get(id).is_some_and(|t| {
            matches!(
                *t.rx.borrow(),
                Progress::Pending | Progress::Downloading(_, _) | Progress::Verifying(_)
            )
        })
    }

    pub fn any_downloading(&self) -> bool {
        let transfers = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
        transfers.values().any(|t| {
            matches!(
                *t.rx.borrow(),
                Progress::Pending | Progress::Downloading(_, _) | Progress::Verifying(_)
            )
        })
    }

    pub fn settle(&self) {
        let mut transfers = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
        let mut errors = self.errors.lock().unwrap_or_else(|e| e.into_inner());
        transfers.retain(|id, transfer| match &*transfer.rx.borrow() {
            Progress::Pending | Progress::Downloading(_, _) | Progress::Verifying(_) => true,
            Progress::Done | Progress::Cancelled => false,
            Progress::Failed(_, message) => {
                errors.insert(id.clone(), message.clone());
                false
            }
        });
    }

    pub fn catalog_entries(&self) -> Vec<VoiceCatalogEntry> {
        let transfer_snapshot: HashMap<String, Progress> = {
            let transfers = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
            transfers
                .iter()
                .map(|(id, t)| (id.clone(), t.rx.borrow().clone()))
                .collect()
        };
        let errors = self
            .errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let links = self.links.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let external = self
            .external_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut entries = Vec::new();
        for model in &catalog::catalog().models {
            let resolved = self.resolve_model_path_snapshot(model, &links, &external);
            let (installed, linked, local_path) = match resolved {
                Some((path, is_link)) => (true, is_link, Some(path.to_string_lossy().into_owned())),
                None => (false, false, None),
            };
            let (downloading, verifying, received, total) =
                progress_state(transfer_snapshot.get(&model.id), model.size);
            entries.push(VoiceCatalogEntry {
                id: model.id.clone(),
                name: model.name.clone(),
                description: model.description.clone(),
                filename: model.filename.clone(),
                size: model.size,
                license: model.license.clone(),
                languages: model.languages.clone(),
                benchmark: model.benchmark.clone(),
                recommended: model.recommended,
                supports_streaming: model.supports_streaming,
                supports_language_detection: model.supports_language_detection,
                supports_translation: model.supports_translation,
                installed,
                linked,
                local_path,
                downloading,
                verifying,
                received,
                total,
                error: errors.get(&model.id).cloned(),
                custom: false,
            });
        }
        for custom in links.links.iter().filter(|item| item.custom) {
            let path = PathBuf::from(&custom.path);
            let exists = path.is_file();
            entries.push(VoiceCatalogEntry {
                id: custom.id.clone(),
                name: custom.name.clone(),
                description: String::new(),
                filename: custom.filename.clone(),
                size: custom.size,
                license: "local".to_owned(),
                languages: custom.languages.clone(),
                benchmark: None,
                recommended: false,
                supports_streaming: custom.supports_streaming,
                supports_language_detection: custom.supports_language_detection,
                supports_translation: false,
                installed: exists,
                linked: true,
                local_path: Some(custom.path.clone()),
                downloading: false,
                verifying: false,
                received: None,
                total: custom.size,
                error: if exists {
                    None
                } else {
                    Some(crate::host_text!(
                        "voiceCustomModelMissing",
                        path = &custom.path
                    ))
                },
                custom: true,
            });
        }
        entries
    }

    fn resolve_model_path_snapshot(
        &self,
        model: &CatalogModel,
        links: &LinksManifest,
        external: &HashMap<String, PathBuf>,
    ) -> Option<(PathBuf, bool)> {
        if let Some(entry) = links.links.iter().find(|item| item.id == model.id) {
            let path = PathBuf::from(&entry.path);
            if linked_model_is_ready(entry, &path) {
                return Some((path, true));
            }
        }
        if let Ok(managed) = self.managed_model_path(model) {
            if is_verified_file(&managed, model.size, &model.sha256) {
                return Some((managed, false));
            }
        }
        if !links.ignored_external.iter().any(|id| id == &model.id) {
            if let Some(ext) = external.get(&model.id) {
                if is_verified_file(ext, model.size, &model.sha256) {
                    return Some((ext.clone(), true));
                }
            }
        }
        None
    }

    pub fn wake_state(&self) -> AuxModelState {
        let transfers = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
        let errors = self.errors.lock().unwrap_or_else(|e| e.into_inner());
        let ready = self.is_wake_ready();
        let (_, verifying, received, total) = transfer_state(
            transfers.get(catalog::WAKE_MODEL_ID),
            catalog::WAKE_MODEL_SIZE,
        );
        AuxModelState {
            id: catalog::WAKE_MODEL_ID.to_owned(),
            ready,
            bytes: if ready { self.wake_on_disk() } else { total },
            received,
            verifying,
            error: errors.get(catalog::WAKE_MODEL_ID).cloned(),
        }
    }

    pub fn vad_state(&self) -> AuxModelState {
        let transfers = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
        let errors = self.errors.lock().unwrap_or_else(|e| e.into_inner());
        let ready = self.is_vad_ready();
        let (_, verifying, received, total) = transfer_state(
            transfers.get(catalog::SILERO_VAD_ID),
            catalog::SILERO_VAD_SIZE,
        );
        AuxModelState {
            id: catalog::SILERO_VAD_ID.to_owned(),
            ready,
            bytes: total,
            received,
            verifying,
            error: errors.get(catalog::SILERO_VAD_ID).cloned(),
        }
    }

    fn wake_on_disk(&self) -> u64 {
        self.wake_files()
            .map(|files| {
                files
                    .all()
                    .iter()
                    .filter_map(|path| fs::metadata(path).ok())
                    .map(|meta| meta.len())
                    .sum()
            })
            .unwrap_or(0)
    }

    pub fn start_model_download(
        &self,
        model_id: &str,
        on_progress: impl Fn() + Send + Sync + 'static,
    ) -> Result<(), Failure> {
        if model_id == catalog::WAKE_MODEL_ID {
            return self.start_wake_download(on_progress).map(|_| ());
        }
        if self.is_model_ready(model_id) {
            return Ok(());
        }
        self.start_model_download_rx(model_id, on_progress)
            .map(|_| ())
    }

    fn start_model_download_rx(
        &self,
        model_id: &str,
        on_progress: impl Fn() + Send + Sync + 'static,
    ) -> Result<watch::Receiver<Progress>, Failure> {
        let spec = catalog::find_model(model_id).ok_or_else(|| {
            (
                Issue::Failed,
                crate::host_text!("voiceModelUnknown", id = model_id),
            )
        })?;
        let url = catalog::download_url(&spec.id, &spec.revision, &spec.filename);
        self.start_file_transfer(
            spec.id.clone(),
            url,
            spec.filename.clone(),
            spec.size,
            spec.sha256.clone(),
            false,
            on_progress,
        )
    }

    pub async fn ensure_model(
        &self,
        model_id: &str,
        on_progress: impl Fn() + Send + Sync + 'static,
        on_download: impl FnOnce(),
    ) -> Result<PathBuf, Failure> {
        if let Some((path, _)) = self.resolve_model_path(model_id)? {
            return Ok(path);
        }
        if let Some(custom_path) = {
            let links = self.links.lock().unwrap_or_else(|e| e.into_inner());
            links
                .links
                .iter()
                .find(|item| item.id == model_id && item.custom)
                .map(|item| item.path.clone())
        } {
            return Err((
                Issue::Failed,
                crate::host_text!("voiceCustomModelMissing", path = custom_path),
            ));
        }
        let rx = self.start_model_download_rx(model_id, on_progress)?;
        wait_transfer(rx, on_download).await?;
        self.resolve_model_path(model_id)?
            .map(|(path, _)| path)
            .ok_or_else(|| {
                (
                    Issue::Failed,
                    crate::host_text!("voiceModelMissingAfterDownload"),
                )
            })
    }

    pub fn start_vad_download(&self, on_progress: impl Fn() + Send + Sync + 'static) {
        if self.is_vad_ready() {
            return;
        }
        let url = catalog::download_url(
            catalog::SILERO_VAD_ID,
            catalog::SILERO_VAD_REVISION,
            catalog::SILERO_VAD_FILENAME,
        );
        let _ = self.start_file_transfer(
            catalog::SILERO_VAD_ID.to_owned(),
            url,
            VAD_FILE.to_owned(),
            catalog::SILERO_VAD_SIZE,
            catalog::SILERO_VAD_SHA256.to_owned(),
            false,
            on_progress,
        );
    }

    pub async fn ensure_wake(
        &self,
        on_progress: impl Fn() + Send + Sync + 'static,
        on_download: impl FnOnce(),
    ) -> Result<WakeFiles, Failure> {
        if self.is_wake_ready() {
            return self.wake_files();
        }
        let rx = self.start_wake_download(on_progress)?;
        wait_transfer(rx, on_download).await?;
        self.wake_files()
    }

    fn start_wake_download(
        &self,
        on_progress: impl Fn() + Send + Sync + 'static,
    ) -> Result<watch::Receiver<Progress>, Failure> {
        self.start_file_transfer(
            catalog::WAKE_MODEL_ID.to_owned(),
            catalog::WAKE_MODEL_URL.to_owned(),
            WAKE_DIR.to_owned(),
            catalog::WAKE_MODEL_SIZE,
            catalog::WAKE_MODEL_SHA256.to_owned(),
            true,
            on_progress,
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal download launcher takes explicit spec fields"
    )]
    fn start_file_transfer(
        &self,
        id: String,
        url: String,
        target_name: String,
        expected_bytes: u64,
        expected_sha256: String,
        is_wake_archive: bool,
        on_progress: impl Fn() + Send + Sync + 'static,
    ) -> Result<watch::Receiver<Progress>, Failure> {
        let mut transfers = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = transfers.get(&id) {
            if matches!(
                *active.rx.borrow(),
                Progress::Pending | Progress::Downloading(_, _) | Progress::Verifying(_)
            ) {
                return Ok(active.rx.clone());
            }
        }
        let root = self.root()?.to_path_buf();
        let (tx, rx) = watch::channel(Progress::Pending);
        let (cancel_tx, cancel_rx) = watch::channel(false);
        transfers.insert(
            id.clone(),
            ActiveTransfer {
                tx: tx.clone(),
                rx: rx.clone(),
                cancel: cancel_tx,
            },
        );
        self.errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        let file_lock = self.file_lock(&id);
        tauri::async_runtime::spawn(async move {
            let _guard = file_lock.lock().await;
            if *cancel_rx.borrow() {
                on_progress();
                return;
            }
            let target = root.join(&target_name);
            let cached = if is_wake_archive {
                WakeFiles::in_dir(&target).verified()
            } else {
                is_verified_file(&target, expected_bytes, &expected_sha256)
            };
            if cached {
                tx.send_replace(Progress::Done);
                on_progress();
                return;
            }
            tx.send_replace(Progress::Downloading(0, expected_bytes));
            on_progress();
            let outcome = fetch_with_resume(
                &url,
                &root,
                &target_name,
                expected_bytes,
                &expected_sha256,
                is_wake_archive,
                &tx,
                cancel_rx.clone(),
                &on_progress,
            )
            .await;
            if !*cancel_rx.borrow() {
                let next = match outcome {
                    Ok(()) => Progress::Done,
                    Err((issue, message)) => Progress::Failed(issue, message),
                };
                tx.send_replace(next);
            }
            on_progress();
        });
        Ok(rx)
    }

    pub fn cancel_download(&self, id: &str) {
        let mut transfers = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = transfers.remove(id) {
            let _ = active.cancel.send(true);
            active.tx.send_replace(Progress::Cancelled);
        }
    }

    pub fn remove_model(&self, model_id: &str) -> Result<(), String> {
        if self.is_downloading(model_id) {
            return Err(crate::host_text!("speechModelDownloading"));
        }
        self.errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(model_id);
        let mut links_changed = false;
        let mut links_guard = self.links.lock().unwrap_or_else(|e| e.into_inner());
        let mut next_links = links_guard.clone();
        if next_links.links.iter().any(|item| item.id == model_id) {
            next_links.links.retain(|item| item.id != model_id);
            links_changed = true;
        }
        if let Some(spec) = catalog::find_model(model_id) {
            if let Ok(path) = self.managed_model_path(spec) {
                if path.exists() || sidecar_path(&path).exists() || part_path(&path).exists() {
                    remove_file_if_exists(&path)?;
                    remove_file_if_exists(&sidecar_path(&path))?;
                    remove_file_if_exists(&part_path(&path))?;
                }
            }
            let has_external = self
                .external_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(model_id)
                || discover_external_cache(spec).is_some();
            if has_external {
                if !next_links.ignored_external.iter().any(|id| id == model_id) {
                    next_links.ignored_external.push(model_id.to_owned());
                    links_changed = true;
                }
                self.external_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(model_id);
            }
        }
        if links_changed {
            if let Some(root) = self.dir.as_deref() {
                save_links(root, &next_links)?;
            }
            *links_guard = next_links;
        }
        Ok(())
    }

    pub fn remove_all(&self) -> Result<(), String> {
        if self.any_downloading() {
            return Err(crate::host_text!("speechModelDownloading"));
        }
        self.errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let Some(root) = self.dir.as_deref() else {
            return Ok(());
        };
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(crate::host_text!("voiceModelRemoveFailed")),
        };
        for entry in entries {
            let entry = entry.map_err(|_| crate::host_text!("voiceModelRemoveFailed"))?;
            let path = entry.path();
            if matches!(
                path.file_name().and_then(|n| n.to_str()),
                Some(LINKS_FILE | LEGACY_WHISPER | "ggml-base.bin.part")
            ) {
                continue;
            }
            if path.is_dir() {
                fs::remove_dir_all(&path)
                    .map_err(|_| crate::host_text!("voiceModelRemoveFailed"))?;
            } else {
                remove_file_if_exists(&path)?;
            }
        }
        Ok(())
    }

    pub fn link_local(&self, raw_path: &str) -> Result<usize, String> {
        let trimmed = raw_path.trim().trim_matches('"');
        if trimmed.is_empty() {
            return Err(crate::host_text!("voiceLinkPathInvalid"));
        }
        let target = PathBuf::from(trimmed);
        let candidates: Vec<PathBuf> = if target.is_file() {
            vec![target]
        } else if target.is_dir() {
            collect_gguf_files(&target)
        } else {
            return Err(crate::host_text!("voiceLinkPathMissing", path = trimmed));
        };
        if candidates.is_empty() {
            return Err(crate::host_text!("voiceLinkNoModels", path = trimmed));
        }
        let root = self
            .dir
            .as_deref()
            .ok_or_else(|| crate::host_text!("voiceNoDataDir"))?;
        let mut added = 0usize;
        let mut linked_ids = Vec::new();
        let mut links = self.links.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = links.clone();
        for candidate in candidates {
            let Some(linked) = classify_local_gguf(&candidate)? else {
                continue;
            };
            linked_ids.push(linked.id.clone());
            next.ignored_external.retain(|id| id != &linked.id);
            next.links.retain(|item| item.id != linked.id);
            next.links.push(linked);
            added += 1;
        }
        if added == 0 {
            return Err(crate::host_text!("voiceLinkNoModels", path = trimmed));
        }
        save_links(root, &next)?;
        *links = next;
        drop(links);
        let mut errors = self.errors.lock().unwrap_or_else(|e| e.into_inner());
        for id in linked_ids {
            errors.remove(&id);
        }
        Ok(added)
    }
}

fn progress_state(
    progress: Option<&Progress>,
    default_total: u64,
) -> (bool, bool, Option<u64>, u64) {
    match progress {
        Some(Progress::Downloading(received, total)) => {
            (true, false, Some(*received), (*total).max(default_total))
        }
        Some(Progress::Verifying(total)) => (true, true, Some(*total), (*total).max(default_total)),
        _ => (false, false, None, default_total),
    }
}

fn transfer_state(
    active: Option<&ActiveTransfer>,
    default_total: u64,
) -> (bool, bool, Option<u64>, u64) {
    let progress = active.map(|t| t.rx.borrow().clone());
    progress_state(progress.as_ref(), default_total)
}

async fn wait_transfer(
    mut rx: watch::Receiver<Progress>,
    on_download: impl FnOnce(),
) -> Result<(), Failure> {
    let mut on_download = Some(on_download);
    loop {
        match rx.borrow_and_update().clone() {
            Progress::Done => return Ok(()),
            Progress::Cancelled => {
                return Err((Issue::Failed, crate::host_text!("voiceDownloadCancelled")))
            }
            Progress::Failed(issue, message) => return Err((issue, message)),
            Progress::Pending => {}
            Progress::Downloading(_, _) | Progress::Verifying(_) => {
                if let Some(notify) = on_download.take() {
                    notify();
                }
            }
        }
        if rx.changed().await.is_err() {
            return Err((Issue::Failed, crate::host_text!("voiceDownloadStopped")));
        }
    }
}

async fn wait_cancel(cancel: &mut watch::Receiver<bool>) {
    loop {
        if *cancel.borrow_and_update() {
            return;
        }
        if cancel.changed().await.is_err() {
            return;
        }
    }
}

fn cancelled_error() -> Failure {
    (Issue::Failed, crate::host_text!("voiceDownloadCancelled"))
}

#[allow(
    clippy::too_many_arguments,
    reason = "download worker takes explicit file and progress handles"
)]
async fn fetch_with_resume(
    url: &str,
    root: &Path,
    target_name: &str,
    expected_bytes: u64,
    expected_sha256: &str,
    is_wake_archive: bool,
    progress: &watch::Sender<Progress>,
    mut cancel: watch::Receiver<bool>,
    on_progress: &(impl Fn() + Send + Sync),
) -> Result<(), Failure> {
    tokio::fs::create_dir_all(root).await.map_err(io_failed)?;
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .build()
        .map_err(transport)?;
    let part = root.join(format!("{target_name}.part"));
    let mut last_error: Option<Failure> = None;

    for attempt in 0..DOWNLOAD_ATTEMPTS {
        if *cancel.borrow() {
            return Err(cancelled_error());
        }
        let existing_len = tokio::fs::metadata(&part)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        let mut already_verified = false;
        let resume_from = if existing_len > 0 && existing_len < expected_bytes {
            existing_len
        } else if existing_len == expected_bytes && expected_bytes > 0 {
            progress.send_replace(Progress::Verifying(expected_bytes));
            on_progress();
            let part_for_hash = part.clone();
            let digest = tokio::select! {
                res = tokio::task::spawn_blocking(move || sha256_file(&part_for_hash)) => {
                    res.map_err(|_| (Issue::Failed, crate::host_text!("voiceDownloadStopped")))??
                }
                () = wait_cancel(&mut cancel) => return Err(cancelled_error()),
            };
            if *cancel.borrow() {
                return Err(cancelled_error());
            }
            if digest == expected_sha256 {
                already_verified = true;
                expected_bytes
            } else {
                let _ = tokio::fs::remove_file(&part).await;
                0
            }
        } else {
            if existing_len > expected_bytes {
                let _ = tokio::fs::remove_file(&part).await;
            }
            0
        };

        if !already_verified {
            let mut request = client.get(url);
            if resume_from > 0 {
                request = request.header(reqwest::header::RANGE, format!("bytes={resume_from}-"));
            }
            let response = tokio::select! {
                res = request.send() => match res {
                    Ok(resp) => resp,
                    Err(error) => {
                        last_error = Some(transport(error));
                        if attempt + 1 < DOWNLOAD_ATTEMPTS {
                            tokio::select! {
                                () = tokio::time::sleep(Duration::from_secs((attempt + 1) as u64)) => {}
                                () = wait_cancel(&mut cancel) => return Err(cancelled_error()),
                            }
                        }
                        continue;
                    }
                },
                () = wait_cancel(&mut cancel) => return Err(cancelled_error()),
            };
            let status = response.status();
            if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && resume_from > 0 {
                let _ = tokio::fs::remove_file(&part).await;
                last_error = Some((
                    Issue::Failed,
                    crate::host_text!("voiceDownloadHttpStatus", status = status.as_u16()),
                ));
                if attempt + 1 < DOWNLOAD_ATTEMPTS {
                    continue;
                }
                return Err(last_error.unwrap());
            }
            let resuming = status == reqwest::StatusCode::PARTIAL_CONTENT && resume_from > 0;
            if !status.is_success() && !resuming {
                let err = (
                    Issue::Failed,
                    crate::host_text!("voiceDownloadHttpStatus", status = status.as_u16()),
                );
                last_error = Some(err);
                if status.is_server_error() && attempt + 1 < DOWNLOAD_ATTEMPTS {
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_secs((attempt + 1) as u64)) => {}
                        () = wait_cancel(&mut cancel) => return Err(cancelled_error()),
                    }
                    continue;
                }
                return Err(last_error.unwrap());
            }
            let mut file = if resuming {
                tokio::fs::OpenOptions::new()
                    .append(true)
                    .open(&part)
                    .await
                    .map_err(io_failed)?
            } else {
                tokio::fs::File::create(&part).await.map_err(io_failed)?
            };
            let mut received = if resuming { resume_from } else { 0 };
            let total = expected_bytes.max(received);
            let mut shown = received * 100 / total.max(1);
            progress.send_replace(Progress::Downloading(received, total));
            on_progress();

            let mut resp = response;
            let mut chunk_failed = false;
            loop {
                let next_chunk = tokio::select! {
                    res = resp.chunk() => res,
                    () = wait_cancel(&mut cancel) => return Err(cancelled_error()),
                };
                match next_chunk {
                    Ok(Some(chunk)) => {
                        file.write_all(&chunk).await.map_err(io_failed)?;
                        received += chunk.len() as u64;
                        progress.send_replace(Progress::Downloading(received, total));
                        let pct = received * 100 / total.max(1);
                        if pct > shown {
                            shown = pct;
                            on_progress();
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        last_error = Some(transport(error));
                        chunk_failed = true;
                        break;
                    }
                }
            }
            let _ = file.flush().await;
            drop(file);
            if chunk_failed {
                if attempt + 1 < DOWNLOAD_ATTEMPTS {
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_secs((attempt + 1) as u64)) => {}
                        () = wait_cancel(&mut cancel) => return Err(cancelled_error()),
                    }
                }
                continue;
            }
            progress.send_replace(Progress::Verifying(total));
            on_progress();

            let part_for_hash = part.clone();
            let expected_sha = expected_sha256.to_owned();
            let digest = tokio::select! {
                res = tokio::task::spawn_blocking(move || sha256_file(&part_for_hash)) => {
                    res.map_err(|_| (Issue::Failed, crate::host_text!("voiceDownloadStopped")))??
                }
                () = wait_cancel(&mut cancel) => return Err(cancelled_error()),
            };
            if *cancel.borrow() {
                return Err(cancelled_error());
            }
            if digest != expected_sha {
                let _ = tokio::fs::remove_file(&part).await;
                last_error = Some((Issue::Failed, crate::host_text!("voiceChecksumMismatch")));
                if attempt + 1 < DOWNLOAD_ATTEMPTS {
                    continue;
                }
                return Err(last_error.unwrap());
            }
        }

        if *cancel.borrow() {
            return Err(cancelled_error());
        }
        let root_buf = root.to_path_buf();
        let target_owned = target_name.to_owned();
        let sha_owned = expected_sha256.to_owned();
        let part_install = part.clone();
        let cancel_install = cancel.clone();
        tokio::task::spawn_blocking(move || {
            if *cancel_install.borrow() {
                return Err(cancelled_error());
            }
            if is_wake_archive {
                install_wake(&part_install, &root_buf)
            } else {
                install_file(&part_install, &root_buf.join(target_owned), &sha_owned)
            }
        })
        .await
        .map_err(|_| (Issue::Failed, crate::host_text!("voiceDownloadStopped")))??;
        return Ok(());
    }
    Err(last_error.unwrap_or_else(|| (Issue::Offline, crate::host_text!("voiceDownloadStopped"))))
}

fn install_file(part: &Path, target: &Path, sha256: &str) -> Result<(), Failure> {
    if target.exists() {
        let _ = fs::remove_file(target);
    }
    fs::rename(part, target).map_err(io_failed)?;
    write_verified_sidecar(target, sha256);
    Ok(())
}

fn install_wake(part: &Path, root: &Path) -> Result<(), Failure> {
    let staging = root.join(format!("{WAKE_DIR}.new"));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(io_failed)?;
    let unpacked = unpack_wake(part, &WakeFiles::in_dir(&staging));
    let _ = fs::remove_file(part);
    unpacked?;
    let target = root.join(WAKE_DIR);
    let _ = fs::remove_dir_all(&target);
    fs::rename(&staging, &target).map_err(io_failed)
}

fn wake_target<'a>(name: &str, files: &'a WakeFiles) -> Option<&'a PathBuf> {
    let int8 = name.ends_with(".int8.onnx");
    if name == "tokens.txt" {
        Some(&files.tokens)
    } else if name.starts_with("encoder-") && int8 {
        Some(&files.encoder)
    } else if name.starts_with("decoder-") && name.ends_with(".onnx") && !int8 {
        Some(&files.decoder)
    } else if name.starts_with("joiner-") && int8 {
        Some(&files.joiner)
    } else {
        None
    }
}

fn unpack_wake(archive: &Path, files: &WakeFiles) -> Result<(), Failure> {
    let reader = bzip2::read::BzDecoder::new(fs::File::open(archive).map_err(io_failed)?);
    let mut tar = tar::Archive::new(reader);
    for entry in tar.entries().map_err(io_failed)? {
        let mut entry = entry.map_err(io_failed)?;
        let path = entry.path().map_err(io_failed)?.into_owned();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(target) = wake_target(name, files) else {
            continue;
        };
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).map_err(io_failed)?;
        fs::write(target, bytes).map_err(io_failed)?;
    }
    if !files.verified() {
        return Err((Issue::Failed, crate::host_text!("voiceWakeFilesMissing")));
    }
    Ok(())
}

fn sidecar_path(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_os_string();
    name.push(".verified");
    PathBuf::from(name)
}

fn part_path(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

fn file_mtime_ms(meta: &fs::Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn write_verified_sidecar(path: &Path, sha256: &str) {
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    let sidecar = VerifiedSidecar {
        size: meta.len(),
        mtime_ms: file_mtime_ms(&meta),
        sha256: sha256.to_owned(),
    };
    if let Ok(text) = serde_json::to_string(&sidecar) {
        let _ = fs::write(sidecar_path(path), text);
    }
}

fn is_verified_file(path: &Path, expected_size: u64, expected_sha256: &str) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() != expected_size {
        return false;
    }
    let mtime = file_mtime_ms(&meta);
    if let Ok(raw) = fs::read_to_string(sidecar_path(path)) {
        if let Ok(sidecar) = serde_json::from_str::<VerifiedSidecar>(&raw) {
            if sidecar.size == expected_size
                && sidecar.mtime_ms == mtime
                && sidecar.sha256 == expected_sha256
            {
                return true;
            }
        }
    }
    if let Ok(digest) = sha256_file(path) {
        if digest == expected_sha256 {
            write_verified_sidecar(path, expected_sha256);
            return true;
        }
    }
    false
}

fn sha256_file(path: &Path) -> Result<String, Failure> {
    let mut file = fs::File::open(path).map_err(io_failed)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).map_err(io_failed)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn scan_external_caches() -> HashMap<String, PathBuf> {
    let mut found = HashMap::new();
    for spec in &catalog::catalog().models {
        if let Some(path) = discover_external_cache(spec) {
            found.insert(spec.id.clone(), path);
        }
    }
    found
}

fn discover_external_cache(spec: &CatalogModel) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(home) = berth_core::platform::profile_home() {
        let repo_slug = format!("models--{}", spec.id.replace('/', "--"));
        let hf_snapshots = home
            .join(".cache")
            .join("huggingface")
            .join("hub")
            .join(repo_slug)
            .join("snapshots");
        candidates.push(hf_snapshots.join(&spec.revision).join(&spec.filename));
        if let Ok(read) = fs::read_dir(&hf_snapshots) {
            for entry in read.flatten() {
                candidates.push(entry.path().join(&spec.filename));
            }
        }
        #[cfg(target_os = "macos")]
        {
            candidates.push(
                home.join("Library")
                    .join("Application Support")
                    .join("com.pais.handy")
                    .join("models")
                    .join(&spec.filename),
            );
        }
    }
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local)
                .join("com.pais.handy")
                .join("models")
                .join(&spec.filename),
        );
    }
    candidates
        .into_iter()
        .find(|path| is_verified_file(path, spec.size, &spec.sha256))
}

const MAX_SCAN_DEPTH: usize = 3;
const MAX_SCAN_FILES: usize = 256;

fn collect_gguf_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    collect_gguf_recursive(dir, 0, &mut found);
    found
}

fn collect_gguf_recursive(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > MAX_SCAN_DEPTH || found.len() >= MAX_SCAN_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if found.len() >= MAX_SCAN_FILES {
            return;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            if let Ok(target_meta) = fs::metadata(&path) {
                if target_meta.is_file()
                    && path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"))
                {
                    found.push(path);
                }
            }
            continue;
        }
        if meta.is_dir() {
            if depth < MAX_SCAN_DEPTH {
                collect_gguf_recursive(&path, depth + 1, found);
            }
        } else if meta.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"))
        {
            found.push(path);
        }
    }
}

fn short_path_hash(path: &str) -> String {
    let digest = Sha256::digest(path.as_bytes());
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    )
}

fn classify_local_gguf(path: &Path) -> Result<Option<LinkedModel>, String> {
    let meta = fs::metadata(path).map_err(|_| crate::host_text!("voiceLinkReadFailed"))?;
    let size = meta.len();
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("model.gguf")
        .to_owned();
    let abs = path.to_string_lossy().into_owned();
    if let Some(spec) = catalog::catalog()
        .models
        .iter()
        .find(|m| m.filename == filename && m.size == size)
    {
        if !is_verified_file(path, spec.size, &spec.sha256) {
            return Ok(None);
        }
        return Ok(Some(LinkedModel {
            id: spec.id.clone(),
            path: abs,
            name: spec.name.clone(),
            filename,
            size,
            languages: spec.languages.clone(),
            supports_streaming: spec.supports_streaming,
            supports_language_detection: spec.supports_language_detection,
            custom: false,
        }));
    }
    let inspected = match inference::inspect_gguf(path) {
        Ok(info) => info,
        Err(_) => return Ok(None),
    };
    if !inspected.is_asr {
        return Ok(None);
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&filename)
        .to_owned();
    let id = format!("local/{stem}-{}", short_path_hash(&abs));
    Ok(Some(LinkedModel {
        id,
        path: abs,
        name: stem,
        filename,
        size,
        languages: inspected.languages,
        supports_streaming: inspected.supports_streaming,
        supports_language_detection: inspected.supports_language_detection,
        custom: true,
    }))
}

fn load_links(root: &Path) -> LinksManifest {
    let raw = match fs::read_to_string(root.join(LINKS_FILE)) {
        Ok(text) => text,
        Err(_) => return LinksManifest::default(),
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn save_links(root: &Path, manifest: &LinksManifest) -> Result<(), String> {
    fs::create_dir_all(root).map_err(|_| crate::host_text!("voiceLinkSaveFailed"))?;
    let text = serde_json::to_string_pretty(manifest)
        .map_err(|_| crate::host_text!("voiceLinkSaveFailed"))?;
    fs::write(root.join(LINKS_FILE), format!("{text}\n"))
        .map_err(|_| crate::host_text!("voiceLinkSaveFailed"))
}

fn linked_model_is_ready(model: &LinkedModel, path: &Path) -> bool {
    if let Some(spec) = catalog::find_model(&model.id) {
        return is_verified_file(path, spec.size, &spec.sha256);
    }
    path.is_file()
}

fn remove_file_if_exists(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(crate::host_text!("voiceModelRemoveFailed")),
    }
}

fn transport(error: reqwest::Error) -> Failure {
    let message = if error.is_timeout() {
        crate::host_text!("voiceDownloadTimeout")
    } else if error.is_connect() {
        crate::host_text!("voiceDownloadConnectFailed")
    } else {
        crate::host_text!("voiceDownloadNetwork")
    };
    (Issue::Offline, message)
}

fn io_failed(error: std::io::Error) -> Failure {
    let message = match error.kind() {
        std::io::ErrorKind::PermissionDenied => crate::host_text!("voiceDownloadPermissionDenied"),
        std::io::ErrorKind::NotFound => crate::host_text!("voiceDownloadFileMissing"),
        _ => crate::host_text!("voiceDownloadWriteFailed"),
    };
    (Issue::Failed, message)
}
