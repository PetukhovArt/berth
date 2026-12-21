use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tauri::ipc::Channel;
use tokio::sync::{mpsc, watch};
use transcribe_cpp::{CancelToken, Model, SessionOptions};

use super::super::post;
use super::super::{CleanupOptions, DictionaryEntry, Issue, RunEvent};
use super::capture::{self, Captured, SAMPLE_RATE};
use super::inference;
use super::store::Failure;
use super::{AsrHandle, AsrResult, Inner};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Go,
    Stop,
    Cancel,
}

pub struct Request {
    pub model_id: String,
    pub local_only: bool,
    pub language: Option<String>,
    pub wake_phrase: Option<String>,
    pub hands_free: bool,
    pub streaming: bool,
    pub filter_silence: bool,
    pub remove_fillers: bool,
    pub acceleration: String,
    pub microphone: Option<String>,
    pub dictionary: Vec<DictionaryEntry>,
    pub repo_dir: Option<String>,
    pub cleanup: Option<CleanupOptions>,
}

const FRAME: usize = SAMPLE_RATE as usize * 30 / 1000;
const PAUSE: Duration = Duration::from_millis(1600);
const NO_SPEECH: Duration = Duration::from_secs(10);
const HANDS_FREE_LIMIT: Duration = Duration::from_secs(60);
const HOLD_LIMIT: Duration = Duration::from_secs(120);
const PRE_ROLL: Duration = Duration::from_millis(500);
const MIN_LEVEL: f32 = 0.006;
const LEVEL_OVER_NOISE: f32 = 3.0;
const NOISE_WINDOW: usize = 100;

fn samples(duration: Duration) -> usize {
    (duration.as_millis() as usize) * SAMPLE_RATE as usize / 1000
}

enum Outcome {
    Heard {
        text: String,
        raw_text: Option<String>,
        cleanup_notice: Option<String>,
    },
    Cancelled,
}

pub async fn run(
    inner: &Arc<Inner>,
    request: Request,
    sink: &Channel<RunEvent>,
    mut signal: watch::Receiver<Signal>,
) {
    let event = match drive(inner, &request, sink, &mut signal).await {
        Ok(Outcome::Heard {
            text,
            raw_text,
            cleanup_notice,
        }) => RunEvent::Finished {
            text,
            raw_text,
            cleanup_notice,
        },
        Ok(Outcome::Cancelled) => return,
        Err(_) if *signal.borrow() == Signal::Cancel => return,
        Err((issue, message)) => RunEvent::Failed { issue, message },
    };
    let _ = sink.send(event);
}

async fn interrupted(signal: &mut watch::Receiver<Signal>) -> Signal {
    loop {
        let now = *signal.borrow_and_update();
        if now != Signal::Go {
            return now;
        }
        if signal.changed().await.is_err() {
            return Signal::Cancel;
        }
    }
}

async fn cancelled(signal: &mut watch::Receiver<Signal>) {
    loop {
        if *signal.borrow_and_update() == Signal::Cancel {
            return;
        }
        if signal.changed().await.is_err() {
            return;
        }
    }
}

async fn drive(
    inner: &Arc<Inner>,
    request: &Request,
    sink: &Channel<RunEvent>,
    signal: &mut watch::Receiver<Signal>,
) -> Result<Outcome, Failure> {
    let model_path = if request.local_only {
        inner
            .store
            .resolve_model_path(&request.model_id)?
            .map(|(path, _)| path)
            .ok_or_else(|| (Issue::Failed, crate::host_text!("voiceLocalModelRequired")))?
    } else {
        tokio::select! {
            ready = inner.ensure_model(&request.model_id, || {
                let _ = sink.send(RunEvent::Downloading {
                    model_id: request.model_id.clone(),
                    role: "dictation".to_owned(),
                });
            }) => ready?,
            now = interrupted(signal) => return halted_downloading(now),
        }
    };
    if !request.local_only && request.filter_silence && !inner.store.is_vad_ready() {
        inner.prefetch_vad();
    }

    if request.wake_phrase.is_some() {
        tokio::select! {
            ready = inner.ensure_wake(|| {
                let _ = sink.send(RunEvent::Downloading {
                    model_id: super::super::catalog::WAKE_MODEL_ID.to_owned(),
                    role: "wake".to_owned(),
                });
            }) => { ready?; }
            now = interrupted(signal) => return halted_downloading(now),
        };
    }

    let streaming = request.streaming && !request.filter_silence;
    let needs_load = inner
        .cached_asr(&request.model_id, &request.acceleration, &model_path)
        .is_none();
    if needs_load {
        let _ = sink.send(RunEvent::Loading {
            model_id: request.model_id.clone(),
        });
    }
    let mut asr_handle =
        Some(inner.start_asr(&request.model_id, &request.acceleration, model_path.clone()));
    let mut loaded_model: Option<Arc<Model>> = None;

    let spotter = match request.wake_phrase.as_deref() {
        Some(phrase) => Some(tokio::select! {
            loaded = inner.spotter(phrase) => loaded?,
            now = interrupted(signal) => return halted_loading(now),
        }),
        None => None,
    };

    let mic = request.microphone.clone();
    let (capture, mut audio) = tokio::task::spawn_blocking(move || capture::open(mic))
        .await
        .map_err(|_| (Issue::Failed, crate::host_text!("voiceMicOpenFailed")))??;
    let _ = sink.send(RunEvent::Listening);

    if let Some(spotter) = spotter.as_deref() {
        let listener = spotter.listener();
        loop {
            tokio::select! {
                chunk = audio.recv() => match chunk {
                    Some(Captured::Samples(samples)) => {
                        if listener.heard(&samples) {
                            break;
                        }
                    }
                    Some(Captured::Lost(message)) => return Err((Issue::Failed, message)),
                    None => return Err((Issue::Failed, crate::host_text!("voiceMicStopped"))),
                },
                now = interrupted(signal) => return match now {
                    Signal::Stop => Ok(empty_outcome()),
                    _ => Ok(Outcome::Cancelled),
                },
            }
        }
        let _ = sink.send(RunEvent::Woke);
    }

    let shared_entries = request
        .repo_dir
        .as_deref()
        .map(|dir| post::read_shared_dictionary(Path::new(dir)).entries)
        .unwrap_or_default();
    let merged_dict = post::merge_dictionaries(&request.dictionary, &shared_entries);
    let vocab = post::vocabulary_terms(&merged_dict);

    let hands_free = request.hands_free || spotter.is_some();
    let mut recorder = Recorder::new(hands_free);

    let mut stream_tx: Option<mpsc::UnboundedSender<Vec<f32>>> = None;
    let mut stream_partial_rx: Option<mpsc::UnboundedReceiver<String>> = None;
    let mut stream_done_rx: Option<tokio::sync::oneshot::Receiver<Result<String, String>>> = None;
    let mut stream_cancel: Option<CancelToken> = None;
    let mut stream_worker: Option<tokio::task::JoinHandle<()>> = None;
    let mut pending_stream_pcm: Vec<Vec<f32>> = Vec::new();
    let mut preview = None;
    let mut preview_cancel: Option<CancelToken> = None;
    let mut preview_at = 0;
    let mut preview_emitted = false;
    let mut fast_retries = 2;

    if streaming {
        if let Some(model) = inner.cached_asr(&request.model_id, &request.acceleration, &model_path)
        {
            asr_handle = None;
            loaded_model = Some(model.clone());
            if inference::supports_streaming(&model) {
                let (pcm_tx, pcm_rx) = mpsc::unbounded_channel();
                let (part_tx, part_rx) = mpsc::unbounded_channel();
                let (done_tx, done_rx) = tokio::sync::oneshot::channel();
                let cancel_token = CancelToken::new();
                let handle = spawn_stream_worker(
                    model,
                    request.language.clone(),
                    vocab.clone(),
                    cancel_token.clone(),
                    pcm_rx,
                    part_tx,
                    done_tx,
                );
                stream_tx = Some(pcm_tx);
                stream_partial_rx = Some(part_rx);
                stream_done_rx = Some(done_rx);
                stream_cancel = Some(cancel_token);
                stream_worker = Some(handle);
            }
        }
    }

    let outcome = loop {
        tokio::select! {
            chunk = audio.recv() => match chunk {
                Some(Captured::Samples(chunk)) => {
                    if let Some(tx) = &stream_tx {
                        let _ = tx.send(chunk.clone());
                    } else if streaming && asr_handle.is_some() {
                        pending_stream_pcm.push(chunk.clone());
                    }
                    if recorder.push(&chunk) {
                        let _ = sink.send(RunEvent::Speech);
                    }
                    if !hands_free && stream_tx.is_none() && preview.is_none() {
                        if let (Some(first), Some(model)) = (recorder.first_voice, loaded_model.as_ref()) {
                            let end = recorder.last_voice;
                            let fast_retry = preview_at > 0 && !preview_emitted && fast_retries > 0;
                            let interval = if preview_at == 0 {
                                Duration::from_millis(1200)
                            } else if fast_retry {
                                Duration::from_millis(450)
                            } else {
                                Duration::from_millis(1500)
                            };
                            let from = if preview_at == 0 { first } else { preview_at };
                            let start = first.saturating_sub(samples(PRE_ROLL));
                            let after_pause = recorder.audio.len() - end >= samples(Duration::from_millis(350))
                                && end - from >= samples(Duration::from_millis(if preview_emitted { 450 } else { 850 }));
                            if end - start <= samples(Duration::from_secs(30))
                                && (end - from >= samples(interval) || after_pause)
                            {
                                let clip = recorder.audio[start..end].to_vec();
                                let model = model.clone();
                                let lang = request.language.clone();
                                let vocab = vocab.clone();
                                let cancel = CancelToken::new();
                                preview_cancel = Some(cancel.clone());
                                preview_at = end;
                                if fast_retry {
                                    fast_retries -= 1;
                                }
                                preview = Some(tokio::task::spawn_blocking(move || {
                                    inference::transcribe_clip(&model, &clip, lang.as_deref(), &vocab, Some(&cancel))
                                }));
                            }
                        }
                    }
                    if recorder.done() {
                        break None;
                    }
                }
                Some(Captured::Lost(message)) => break Some(Err((Issue::Failed, message))),
                None => break Some(Err((Issue::Failed, crate::host_text!("voiceMicStopped")))),
            },
            res = wait_asr_for_stream(&mut asr_handle, streaming || !hands_free) => {
                asr_handle = None;
                match res {
                    Ok(model) => {
                        loaded_model = Some(model.clone());
                        if streaming && inference::supports_streaming(&model) {
                            let (pcm_tx, pcm_rx) = mpsc::unbounded_channel();
                            let (part_tx, part_rx) = mpsc::unbounded_channel();
                            let (done_tx, done_rx) = tokio::sync::oneshot::channel();
                            let cancel_token = CancelToken::new();
                            for buffered in pending_stream_pcm.drain(..) {
                                let _ = pcm_tx.send(buffered);
                            }
                            let handle = spawn_stream_worker(
                                model,
                                request.language.clone(),
                                vocab.clone(),
                                cancel_token.clone(),
                                pcm_rx,
                                part_tx,
                                done_tx,
                            );
                            stream_tx = Some(pcm_tx);
                            stream_partial_rx = Some(part_rx);
                            stream_done_rx = Some(done_rx);
                            stream_cancel = Some(cancel_token);
                            stream_worker = Some(handle);
                        } else {
                            pending_stream_pcm.clear();
                        }
                    }
                    Err(err) => break Some(Err(err)),
                }
            }
            result = async {
                match preview.as_mut() {
                    Some(job) => job.await,
                    None => std::future::pending().await,
                }
            } => {
                preview = None;
                preview_cancel = None;
                if let Ok(Ok(text)) = result {
                    if !text.trim().is_empty() {
                        preview_emitted = true;
                        let _ = sink.send(RunEvent::Partial { text });
                    }
                }
            }
            Some(text) = recv_optional(&mut stream_partial_rx) => {
                let _ = sink.send(RunEvent::Partial { text });
            }
            now = interrupted(signal) => match now {
                Signal::Stop => break None,
                _ => break Some(Ok(Outcome::Cancelled)),
            },
        }
    };
    if let Some(cancel) = preview_cancel {
        cancel.cancel();
    }
    drop(capture);
    drop(stream_tx);
    pending_stream_pcm.clear();

    if let Some(outcome) = outcome {
        abort_stream_worker(stream_cancel, stream_worker).await;
        return outcome;
    }
    if !recorder.heard() {
        abort_stream_worker(stream_cancel, stream_worker).await;
        return Ok(empty_outcome());
    }

    let raw_recognized = if let Some(done_rx) = stream_done_rx {
        let streamed = tokio::select! {
            res = done_rx => {
                if let Some(handle) = stream_worker.take() {
                    let _ = handle.await;
                }
                res.ok().and_then(Result::ok)
            }
            () = cancelled(signal) => {
                abort_stream_worker(stream_cancel, stream_worker).await;
                return Ok(Outcome::Cancelled);
            }
        };
        if let Some(text) = streamed.filter(|t| !t.trim().is_empty()) {
            text
        } else {
            let model = match loaded_model.take() {
                Some(model) => model,
                None => tokio::select! {
                    loaded = wait_asr_handle(asr_handle.take()) => loaded?,
                    () = cancelled(signal) => return Ok(Outcome::Cancelled),
                },
            };
            match transcribe_batch(inner, request, model, recorder, &vocab, signal).await? {
                Some(text) => text,
                None => return Ok(Outcome::Cancelled),
            }
        }
    } else {
        let model = match loaded_model.take() {
            Some(model) => model,
            None => tokio::select! {
                loaded = wait_asr_handle(asr_handle.take()) => loaded?,
                () = cancelled(signal) => return Ok(Outcome::Cancelled),
            },
        };
        match transcribe_batch(inner, request, model, recorder, &vocab, signal).await? {
            Some(text) => text,
            None => return Ok(Outcome::Cancelled),
        }
    };

    let cleaned = post::clean_transcript(&raw_recognized, request.remove_fillers, &merged_dict);
    if cleaned.is_empty() {
        return Ok(empty_outcome());
    }
    if let Some(cleanup) = request.cleanup.as_ref().filter(|c| c.enabled) {
        let result = tokio::select! {
            res = post::cleanup_transcript(&cleaned, cleanup, &merged_dict) => res,
            () = cancelled(signal) => return Ok(Outcome::Cancelled),
        };
        match result {
            Ok(polished) => {
                return Ok(Outcome::Heard {
                    text: polished,
                    raw_text: Some(cleaned),
                    cleanup_notice: None,
                });
            }
            Err(notice) => {
                return Ok(Outcome::Heard {
                    text: cleaned.clone(),
                    raw_text: Some(cleaned),
                    cleanup_notice: Some(notice),
                });
            }
        }
    }
    Ok(Outcome::Heard {
        text: cleaned,
        raw_text: None,
        cleanup_notice: None,
    })
}

async fn wait_asr_for_stream(handle: &mut Option<AsrHandle>, enabled: bool) -> AsrResult {
    if !enabled {
        return std::future::pending().await;
    }
    match handle {
        Some(h) => h.ready().await,
        None => std::future::pending().await,
    }
}

async fn wait_asr_handle(handle: Option<AsrHandle>) -> AsrResult {
    match handle {
        Some(h) => h.wait().await,
        None => Err((Issue::Failed, crate::host_text!("voiceLoadStopped"))),
    }
}

async fn abort_stream_worker(
    cancel: Option<CancelToken>,
    worker: Option<tokio::task::JoinHandle<()>>,
) {
    if let Some(token) = cancel {
        token.cancel();
    }
    if let Some(handle) = worker {
        let _ = handle.await;
    }
}

async fn transcribe_batch(
    inner: &Arc<Inner>,
    request: &Request,
    model: Arc<Model>,
    recorder: Recorder,
    vocab: &[String],
    signal: &mut watch::Receiver<Signal>,
) -> Result<Option<String>, Failure> {
    let mut clip = recorder.into_clip();
    if request.filter_silence {
        let vad_loaded = tokio::select! {
            res = inner.load_ready_vad() => res.ok().flatten(),
            () = cancelled(signal) => return Ok(None),
        };
        if let Some(vad_model) = vad_loaded {
            let clip_for_vad = clip.clone();
            let vad_filtered = tokio::select! {
                res = tokio::task::spawn_blocking(move || {
                    inference::filter_silence_vad(&vad_model, &clip_for_vad)
                }) => res.ok().and_then(Result::ok),
                () = cancelled(signal) => return Ok(None),
            };
            if let Some(filtered) = vad_filtered {
                if !filtered.is_empty() {
                    clip = filtered;
                }
            }
        }
    }
    let cancel_token = CancelToken::new();
    let cancel_trigger = cancel_token.clone();
    let lang = request.language.clone();
    let vocab_owned = vocab.to_vec();
    let finished = tokio::task::spawn_blocking(move || {
        inference::transcribe_clip(
            &model,
            &clip,
            lang.as_deref(),
            &vocab_owned,
            Some(&cancel_token),
        )
    });
    tokio::select! {
        text = finished => text
            .map_err(|_| (Issue::Failed, crate::host_text!("speechTranscribeFailedPlain")))?
            .map_err(|message| (Issue::Failed, message))
            .map(Some),
        () = cancelled(signal) => {
            cancel_trigger.cancel();
            Ok(None)
        }
    }
}

fn spawn_stream_worker(
    model: Arc<Model>,
    language: Option<String>,
    vocabulary: Vec<String>,
    cancel: CancelToken,
    mut pcm_rx: mpsc::UnboundedReceiver<Vec<f32>>,
    partial_tx: mpsc::UnboundedSender<String>,
    done_tx: tokio::sync::oneshot::Sender<Result<String, String>>,
) -> tokio::task::JoinHandle<()> {
    tokio::task::spawn_blocking(move || {
        let session_opts = SessionOptions {
            n_threads: inference::thread_count(),
            ..Default::default()
        };
        let mut session = match model.session_with(&session_opts) {
            Ok(s) => s,
            Err(_) => {
                let _ = done_tx.send(Err(crate::host_text!("speechTranscribeFailedPlain")));
                return;
            }
        };
        session.set_cancel_token(&cancel);
        let run_opts = inference::build_run_options(&model, language.as_deref(), &vocabulary);
        let stream_opts = inference::default_stream_options();
        let mut stream = match session.stream(&run_opts, &stream_opts) {
            Ok(s) => s,
            Err(_) => {
                let _ = done_tx.send(Err(crate::host_text!("speechTranscribeFailedPlain")));
                return;
            }
        };
        let mut last_sent = String::new();
        while let Some(chunk) = pcm_rx.blocking_recv() {
            if cancel.is_cancelled() {
                return;
            }
            if let Ok(update) = stream.feed(&chunk) {
                if update.result_changed {
                    let text = stream.text().full;
                    if text != last_sent {
                        last_sent = text.clone();
                        let _ = partial_tx.send(text);
                    }
                }
            }
        }
        if cancel.is_cancelled() {
            return;
        }
        let outcome = stream
            .finalize()
            .map(|_| stream.text().full)
            .map_err(|_| crate::host_text!("speechTranscribeFailedPlain"));
        let _ = done_tx.send(outcome);
    })
}

async fn recv_optional(rx: &mut Option<mpsc::UnboundedReceiver<String>>) -> Option<String> {
    match rx {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

fn empty_outcome() -> Outcome {
    Outcome::Heard {
        text: String::new(),
        raw_text: None,
        cleanup_notice: None,
    }
}

fn halted_downloading(now: Signal) -> Result<Outcome, Failure> {
    match now {
        Signal::Stop => Err((
            Issue::Downloading,
            crate::host_text!("voiceStillDownloading"),
        )),
        _ => Ok(Outcome::Cancelled),
    }
}

fn halted_loading(now: Signal) -> Result<Outcome, Failure> {
    match now {
        Signal::Stop => Err((Issue::Loading, crate::host_text!("voiceStillLoading"))),
        _ => Ok(Outcome::Cancelled),
    }
}

struct Recorder {
    hands_free: bool,
    audio: Vec<f32>,
    pending: Vec<f32>,
    levels: VecDeque<f32>,
    first_voice: Option<usize>,
    last_voice: usize,
}

impl Recorder {
    fn new(hands_free: bool) -> Self {
        Self {
            hands_free,
            audio: Vec::new(),
            pending: Vec::new(),
            levels: VecDeque::from([MIN_LEVEL / LEVEL_OVER_NOISE]),
            first_voice: None,
            last_voice: 0,
        }
    }

    fn push(&mut self, samples: &[f32]) -> bool {
        let was_quiet = self.first_voice.is_none();
        self.pending.extend_from_slice(samples);
        let frames = self.pending.len() / FRAME;
        for frame in self.pending.as_chunks::<FRAME>().0 {
            let level = (frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt();
            if self.levels.len() == NOISE_WINDOW {
                self.levels.pop_front();
            }
            self.levels.push_back(level);
            let noise = self.levels.iter().copied().fold(f32::MAX, f32::min);
            let voiced = level > MIN_LEVEL.max(noise * LEVEL_OVER_NOISE);
            self.audio.extend_from_slice(frame);
            if voiced {
                self.first_voice.get_or_insert(self.audio.len() - FRAME);
                self.last_voice = self.audio.len();
            }
        }
        self.pending.drain(..frames * FRAME);
        was_quiet && self.first_voice.is_some()
    }

    fn heard(&self) -> bool {
        self.first_voice.is_some()
    }

    fn done(&self) -> bool {
        let len = self.audio.len();
        if !self.hands_free {
            return len >= samples(HOLD_LIMIT);
        }
        if len >= samples(HANDS_FREE_LIMIT) {
            return true;
        }
        match self.first_voice {
            Some(_) => len - self.last_voice >= samples(PAUSE),
            None => len >= samples(NO_SPEECH),
        }
    }

    fn into_clip(mut self) -> Vec<f32> {
        if !self.hands_free {
            return self.audio;
        }
        let start = self
            .first_voice
            .map_or(0, |first| first.saturating_sub(samples(PRE_ROLL)));
        let end = (self.last_voice + samples(PRE_ROLL)).min(self.audio.len());
        self.audio.truncate(end);
        self.audio.split_off(start)
    }
}
