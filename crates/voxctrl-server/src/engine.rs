//! The speech model this server runs: fetching it, loading it once per
//! worker, and transcribing with it, one request per worker at a time.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{bail, Context, Result};
use tracing::info;
use voxctrl_config::BackendChoice;
use voxctrl_inference::backend::{TranscribeRequest, TranscriptionBackend, TranscriptionResult};

use crate::config::ServerConfig;
#[cfg(test)]
use crate::queue::Limits;
use crate::queue::{Entry, Pool, Refusal, Slot, Wait};

/// Below this level a clip is digital silence or close to it, and the model is
/// not run at all. Far under the desktop app's own noise gate (0.003 at its
/// default sensitivity), so it only catches what no model could transcribe —
/// including the 0.2 s of zeros the app's "Test connection" button sends.
const SILENCE_RMS: f32 = 1e-4;

/// What the server is running, for `/v1/models`, `/health` and the logs.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineInfo {
    /// The backend's config name: `whisper-cpp`, `moonshine`, `parakeet` or `cohere`.
    pub backend: String,
    /// The model within it, e.g. `large-v3-turbo` or `tdt-0.6b-v3`.
    pub model: String,
    /// The configured language, or `auto`.
    pub language: String,
}

impl EngineInfo {
    pub fn from_config(cfg: &ServerConfig) -> Self {
        let e = &cfg.engine;
        let (backend, model, language) = match e.backend {
            BackendChoice::WhisperCpp => ("whisper-cpp", &e.whisper_cpp.model_size, &e.whisper_cpp.language),
            BackendChoice::Moonshine => ("moonshine", &e.moonshine.model_size, &e.moonshine.language),
            BackendChoice::Parakeet => ("parakeet", &e.parakeet.model_size, &e.parakeet.language),
            BackendChoice::Cohere => ("cohere", &e.cohere.model_size, &e.cohere.language),
            // `ServerConfig::validate` refuses this before an engine is built.
            BackendChoice::RemoteOpenAi => ("remote-openai", &e.whisper_cpp.model_size, &e.whisper_cpp.language),
        };
        Self { backend: backend.into(), model: model_name(model), language: language.clone() }
    }

    /// The id listed by `/v1/models`: `<backend>/<model>`.
    pub fn model_id(&self) -> String {
        format!("{}/{}", self.backend, self.model)
    }
}

/// Most dictations that may wait for the model by default (per worker).
/// Past the queue's limit the server answers 503 rather than let the queue,
/// and every client's wait, grow without end: a dictation that would start
/// minutes from now is better handed to the client's fallback engine
/// straight away. `[capacity] max_waiting` changes it.
pub const MAX_WAITING_DICTATIONS: usize = 8;

/// What a transcription is for, which decides how it waits for the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Someone has finished speaking and is waiting for the text. Queued.
    Dictation,
    /// A live-text pass over a recording still in progress. Its result is
    /// replaced by the next pass, so it is never worth a dictation's wait:
    /// it runs only when a worker is free and nothing is queued.
    Live,
}

/// Why a transcription did not run.
#[derive(Debug)]
pub enum TranscribeError {
    /// Every worker is busy: with anything (a live pass), or with a full
    /// queue or too long a wait (a dictation). Nothing was run; the client
    /// may try again after `retry_after` seconds.
    Busy { purpose: Purpose, retry_after: u64 },
    /// This key already has as many dictations waiting as one key may.
    KeyBusy { retry_after: u64 },
    /// The model ran and failed.
    Failed(anyhow::Error),
}

impl TranscribeError {
    fn refused(purpose: Purpose, refusal: Refusal) -> Self {
        match refusal {
            Refusal::Busy { retry_after } => Self::Busy { purpose, retry_after },
            Refusal::KeyBusy { retry_after } => Self::KeyBusy { retry_after },
        }
    }
}

impl std::fmt::Display for TranscribeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy { purpose: Purpose::Live, .. } => f.write_str("busy: live pass skipped"),
            Self::Busy { purpose: Purpose::Dictation, .. } => f.write_str("busy: dictation queue full"),
            Self::KeyBusy { .. } => f.write_str("busy: too many dictations waiting for this key"),
            Self::Failed(e) => write!(f, "{e:#}"),
        }
    }
}

/// Numbers live passes across the whole process, so each can be told to stop
/// on its own (see [`Engine::live_ticket`]). Process-wide because the record
/// of cancelled passes the backends poll is.
static LIVE_TICKETS: AtomicU64 = AtomicU64::new(voxctrl_inference::FIRST_SINGLE_PASS);

/// One loaded copy of the model.
struct Worker {
    backend: Mutex<Box<dyn TranscriptionBackend>>,
    /// The ticket of the live pass running on this worker now, or 0.
    running_live: AtomicU64,
}

pub struct Engine {
    /// Who gets a worker next: see `queue.rs`. Dictations queue; live passes
    /// run only on an idle worker.
    pool: Arc<Pool>,
    /// `[capacity] transcription_workers` copies of the model. Each backend
    /// holds a single inference state, so one copy runs one request at a time.
    /// [`Engine::resize`] adds and removes copies while the server runs; a
    /// request holds its copy's `Arc`, so one removed mid-request finishes.
    workers: std::sync::RwLock<Vec<Arc<Worker>>>,
    /// The settings the copies were loaded with, to load more. `None` for
    /// engines built from test backends.
    config: Option<Box<ServerConfig>>,
    /// One resize at a time.
    resizing: tokio::sync::Mutex<()>,
    /// The newest live pass a dictation told to stop, so that pass's error
    /// is reported as "busy" and not as a failure of the model.
    preempted_live: AtomicU64,
    info: EngineInfo,
    /// The model runs on the CPU, so its copies compete for the cores.
    on_cpu: bool,
    /// The cores, to lend the idle ones to requests (`cores.rs`). `None`
    /// off the CPU, or with `[capacity] lend_idle_cores = false`.
    cores: Option<crate::cores::Cores>,
    /// Kept text of recordings in progress, so a live clip is transcribed
    /// from its last pause on (`live_tail.rs`).
    live_tails: crate::live_tail::LiveTails,
    /// whisper.cpp takes its language per request; the ONNX backends read
    /// theirs from their own config when they are built.
    whisper_language: Option<String>,
}

impl Engine {
    /// Download the configured model if it is missing, then load it once
    /// per worker.
    pub async fn prepare(cfg: &ServerConfig) -> Result<Self> {
        let info = EngineInfo::from_config(cfg);
        require_compiled(&cfg.engine.backend)?;
        ensure_model_downloaded(cfg).await?;

        if let Some(warning) = gpu_left_unused(cfg, voxctrl_inference::ONNX_GPU_COMPILED) {
            tracing::warn!("{warning}");
        }
        let limits = cfg.capacity.limits(cfg.capacity.transcription_workers);
        // On a CPU the copies share its cores rather than each taking all of
        // them; on a GPU this only sizes the little host-side work.
        voxctrl_inference::set_inference_thread_share(limits.workers);
        let mut workers = Vec::with_capacity(limits.workers);
        for n in 0..limits.workers {
            workers.push(Arc::new(load_copy(cfg, &info, n, limits.workers).await?));
        }

        let on_cpu = runs_on_cpu(cfg);
        for warning in crate::advice::Machine::measure(on_cpu, limits.workers).advice().warnings {
            tracing::warn!("{warning}");
        }

        let whisper_language = (cfg.engine.backend == BackendChoice::WhisperCpp)
            .then(|| normalize_language(&cfg.engine.whisper_cpp.language))
            .flatten();

        Ok(Self {
            pool: Pool::new("transcription", limits),
            workers: std::sync::RwLock::new(workers),
            config: Some(Box::new(cfg.clone())),
            resizing: tokio::sync::Mutex::new(()),
            preempted_live: AtomicU64::new(0),
            info,
            on_cpu,
            cores: (on_cpu && cfg.capacity.lend_idle_cores)
                .then(|| crate::cores::Cores::new(voxctrl_inference::physical_cores())),
            live_tails: crate::live_tail::LiveTails::new(cfg.capacity.live_tail_secs),
            whisper_language,
        })
    }

    /// Wrap backends that are already loaded, one per worker. For tests.
    #[cfg(test)]
    pub fn from_backends(backends: Vec<Box<dyn TranscriptionBackend>>, info: EngineInfo, limits: Limits) -> Self {
        let limits = Limits { workers: backends.len(), ..limits };
        Self {
            pool: Pool::new("transcription", limits),
            workers: std::sync::RwLock::new(
                backends
                    .into_iter()
                    .map(|backend| Arc::new(Worker { backend: Mutex::new(backend), running_live: AtomicU64::new(0) }))
                    .collect(),
            ),
            config: None,
            resizing: tokio::sync::Mutex::new(()),
            preempted_live: AtomicU64::new(0),
            info,
            on_cpu: false,
            cores: None,
            live_tails: crate::live_tail::LiveTails::new(0),
            whisper_language: None,
        }
    }

    /// Wrap one backend that is already loaded. For tests.
    #[cfg(test)]
    pub fn from_backend(backend: Box<dyn TranscriptionBackend>, info: EngineInfo) -> Self {
        Self::from_backends(vec![backend], info, Limits::default())
    }

    pub fn info(&self) -> &EngineInfo {
        &self.info
    }

    /// The kept text of live recordings: see `live_tail.rs`.
    pub fn live_tails(&self) -> &crate::live_tail::LiveTails {
        &self.live_tails
    }

    /// Turn on live tails and core lending as a server on a CPU has them.
    #[cfg(test)]
    pub fn with_capacity_features(mut self, live_tail_secs: u64, cores: usize) -> Self {
        self.live_tails = crate::live_tail::LiveTails::new(live_tail_secs);
        self.cores = Some(crate::cores::Cores::new(cores));
        self
    }

    /// Whether the model runs on the CPU (see [`runs_on_cpu`]).
    pub fn on_cpu(&self) -> bool {
        self.on_cpu
    }

    fn copies(&self) -> std::sync::RwLockReadGuard<'_, Vec<Arc<Worker>>> {
        self.workers.read().unwrap_or_else(|e| e.into_inner())
    }

    /// Change how many copies of the model run, while the server runs: load
    /// the new copies first, then hand them to the queue; or take copies out
    /// of the queue at once and unload each when its request (if any) ends.
    /// Returns the number now running. Only the model the server started
    /// with is loaded; the queue's other limits follow `capacity`.
    pub async fn resize(&self, capacity: &crate::config::CapacityConfig, workers: usize) -> Result<usize> {
        let _one_at_a_time = self.resizing.lock().await;
        let limits = capacity.limits(workers);
        let have = self.copies().len();
        if limits.workers > have {
            let cfg = self.config.as_deref().context("This engine cannot load more copies of its model")?;
            voxctrl_inference::set_inference_thread_share(limits.workers);
            for n in have..limits.workers {
                let copy = Arc::new(load_copy(cfg, &self.info, n, limits.workers).await?);
                // Each copy goes to work as soon as it is loaded.
                self.workers.write().unwrap_or_else(|e| e.into_inner()).push(copy);
                self.pool.resize(crate::queue::Limits { workers: n + 1, ..limits });
            }
        } else {
            self.pool.resize(limits);
            if limits.workers < have {
                voxctrl_inference::set_inference_thread_share(limits.workers);
            }
            // The pool hands these out no more. Requests already given one
            // finish on it first; then it is unloaded.
            while self.pool.retiring() > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            self.workers.write().unwrap_or_else(|e| e.into_inner()).truncate(limits.workers);
        }
        info!("Now running {} transcription worker(s)", limits.workers);
        Ok(limits.workers)
    }

    /// The queue in front of the workers, for `/metrics`.
    pub fn pool(&self) -> &Pool {
        &self.pool
    }

    /// The same queue, to be watched by `system.rs`.
    pub fn pool_arc(&self) -> Arc<Pool> {
        self.pool.clone()
    }

    /// A number for a live pass about to be made, by which it can be stopped:
    /// `voxctrl_inference::cancel_interim_pass(ticket)` ends it between two
    /// steps of the model. The HTTP layer does that when the client that asked
    /// for the pass has hung up, so the server does not finish work nobody is
    /// waiting for while a dictation queues behind it.
    pub fn live_ticket(&self) -> u64 {
        LIVE_TICKETS.fetch_add(1, Ordering::SeqCst)
    }

    /// What to answer without running the model at all: digital silence.
    /// Checked before queueing, so the app's "Test connection" (0.2 s of
    /// zeros) answers at once even on a busy server.
    pub fn silent(&self, audio: &[f32], language: Option<&str>) -> Option<TranscriptionResult> {
        if crate::audio::rms(audio) >= SILENCE_RMS {
            return None;
        }
        let language = language.and_then(normalize_language).or_else(|| self.whisper_language.clone());
        Some(TranscriptionResult {
            text: String::new(),
            language: language.unwrap_or_else(|| "en".into()),
            language_probability: 0.0,
            duration_ms: (audio.len() / 16) as u32,
            inference_ms: 0,
            word_timestamps: None,
        })
    }

    /// Ask for a worker for `key` (a per-user key's id, or the client). A
    /// dictation that has to wait stops a live pass that has a worker, if
    /// any does: that pass only feeds an overlay, and its result is about to
    /// be replaced (often by this very dictation).
    pub fn enter(&self, key: &str, purpose: Purpose) -> Result<Entry, TranscribeError> {
        let wait = match purpose {
            Purpose::Dictation => Wait::Queue,
            Purpose::Live => Wait::IfIdle,
        };
        let entry = self.pool.enter(key, wait).map_err(|r| TranscribeError::refused(purpose, r))?;
        if matches!(entry, Entry::Queued(_)) {
            if let Some(running) =
                self.copies().iter().map(|w| w.running_live.load(Ordering::SeqCst)).filter(|t| *t != 0).max()
            {
                self.preempted_live.fetch_max(running, Ordering::SeqCst);
                voxctrl_inference::cancel_interim_pass(running);
            }
        }
        Ok(entry)
    }

    /// Wait for the worker `entry` stands in line for.
    pub async fn ready(&self, entry: Entry, purpose: Purpose) -> Result<Slot, TranscribeError> {
        entry.ready().await.map_err(|r| TranscribeError::refused(purpose, r))
    }

    /// [`transcribe_as`](Self::transcribe_as) with a ticket of its own for a
    /// live pass. For tests, which have no client that could hang up.
    #[cfg(test)]
    pub fn transcribe(
        &self,
        audio: Vec<f32>,
        language: Option<String>,
        prompt: Option<String>,
        purpose: Purpose,
    ) -> Result<TranscriptionResult, TranscribeError> {
        let ticket = (purpose == Purpose::Live).then(|| self.live_ticket());
        self.transcribe_as(audio, language, prompt, purpose, ticket)
    }

    /// Queue (on this thread) and transcribe, all in one. For tests; the
    /// HTTP layer waits for its worker without holding a thread.
    #[cfg(test)]
    pub fn transcribe_as(
        &self,
        audio: Vec<f32>,
        language: Option<String>,
        prompt: Option<String>,
        purpose: Purpose,
        live_ticket: Option<u64>,
    ) -> Result<TranscriptionResult, TranscribeError> {
        if let Some(silent) = self.silent(&audio, language.as_deref()) {
            return Ok(silent);
        }
        let slot = self.enter("test", purpose)?.ready_blocking().map_err(|r| TranscribeError::refused(purpose, r))?;
        self.transcribe_on(slot, audio, language, prompt, purpose, live_ticket)
    }

    /// Transcribe 16 kHz mono audio on the worker `slot` holds, then give
    /// the worker up. Blocking: call it off the async runtime.
    ///
    /// `language` is the request's own choice and wins over the configured one;
    /// `prompt` is the client's vocabulary hint. `live_ticket` is the number
    /// the caller took from [`live_ticket`](Self::live_ticket) to be able to
    /// stop a live pass; it is ignored for a dictation, which nothing may stop.
    pub fn transcribe_on(
        &self,
        slot: Slot,
        audio: Vec<f32>,
        language: Option<String>,
        prompt: Option<String>,
        purpose: Purpose,
        live_ticket: Option<u64>,
    ) -> Result<TranscriptionResult, TranscribeError> {
        self.transcribe_parts_on(slot, vec![audio], language, prompt, purpose, live_ticket)
            .map(|mut results| results.pop().expect("one result per part"))
    }

    /// [`transcribe_on`](Self::transcribe_on) for several stretches of audio
    /// in a row on the same worker, each transcribed on its own: one result
    /// per part, in order. A live clip cut at a pause is two parts
    /// (`live_tail.rs`). If any part fails or is stopped, so is the whole.
    pub fn transcribe_parts_on(
        &self,
        mut slot: Slot,
        parts: Vec<Vec<f32>>,
        language: Option<String>,
        prompt: Option<String>,
        purpose: Purpose,
        live_ticket: Option<u64>,
    ) -> Result<Vec<TranscriptionResult>, TranscribeError> {
        let live_ticket = live_ticket.filter(|_| purpose == Purpose::Live);
        // Cores nothing else is using, for as long as this request runs. A
        // dictation, which someone is waiting for, may take up to half the
        // machine; a live clip two cores, so live text never crowds the
        // cores a dictation arriving next could have had.
        let lease = self.cores.as_ref().map(|cores| {
            let share = (cores.total() / self.pool.load().workers.max(1)).max(1);
            let cap = match purpose {
                Purpose::Dictation => cores.total().div_ceil(2),
                Purpose::Live => 2,
            };
            cores.lend(share, cap)
        });
        let threads = lease.as_ref().map(|l| l.threads());
        let mut results = Vec::with_capacity(parts.len());
        let mut outcome = Ok(());
        for audio in parts {
            match self.run(&mut slot, audio, language.clone(), prompt.clone(), live_ticket, threads) {
                Ok(result) => results.push(result),
                Err(e) => {
                    outcome = Err(e);
                    break;
                }
            }
        }
        drop(lease);
        drop(slot);
        // The pass is over, so nothing will ask again whether it was stopped.
        if let Some(ticket) = live_ticket {
            voxctrl_inference::forget_interim_pass(ticket);
        }
        outcome.map(|()| results)
    }

    fn run(
        &self,
        slot: &mut Slot,
        audio: Vec<f32>,
        language: Option<String>,
        prompt: Option<String>,
        live_ticket: Option<u64>,
        threads: Option<usize>,
    ) -> Result<TranscriptionResult, TranscribeError> {
        if let Some(silent) = self.silent(&audio, language.as_deref()) {
            slot.untimed();
            return Ok(silent);
        }
        let language = language.as_deref().and_then(normalize_language).or_else(|| self.whisper_language.clone());
        let request = TranscribeRequest {
            audio,
            language,
            word_timestamps: false,
            initial_prompt: prompt.filter(|p| !p.trim().is_empty()),
            // What lets a live pass be stopped part-way. `None` for a dictation.
            interim_session: live_ticket,
            threads,
        };
        let worker = self.copies()[slot.worker()].clone();
        // A panic in an earlier request must not take the server down for
        // every later one, so a poisoned lock is recovered rather than unwrapped.
        let backend = worker.backend.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        worker.running_live.store(live_ticket.unwrap_or(0), Ordering::SeqCst);
        let outcome = backend.transcribe(&request);
        worker.running_live.store(0, Ordering::SeqCst);
        drop(backend);
        let mut result = outcome.map_err(|e| match live_ticket {
            // Stopped to let a dictation through: routine, and to the client
            // the same as having found the model busy.
            Some(ticket) if ticket <= self.preempted_live.load(Ordering::SeqCst) => {
                slot.untimed();
                TranscribeError::Busy { purpose: Purpose::Live, retry_after: 1 }
            }
            _ => TranscribeError::Failed(e),
        })?;
        // The server otherwise serves the model's words untouched, and leaves
        // post-processing to the client. A decoder stuck on one word is the
        // exception: it is the model's fault, not a matter of the client's
        // taste, and a client that is not the VoxCtrl app has no guard for it.
        if let std::borrow::Cow::Owned(fixed) =
            voxctrl_inference::finalize::without_repetition_loops(&result.text, "transcript")
        {
            result.text = fixed;
        }
        Ok(result)
    }
}

/// Load copy `n` (from 0) of `total` of the configured model.
async fn load_copy(cfg: &ServerConfig, info: &EngineInfo, n: usize, total: usize) -> Result<Worker> {
    let app_config = cfg.to_app_config();
    if total == 1 {
        info!("Loading {} — this can take a while for a large model", info.model_id());
    } else {
        info!("Loading {} ({} of {}) — this can take a while for a large model", info.model_id(), n + 1, total);
    }
    let backend = tokio::task::spawn_blocking(move || -> Result<Box<dyn TranscriptionBackend>> {
        let mut backend = voxctrl_inference::build_backend(&app_config);
        backend.load()?;
        Ok(backend)
    })
    .await
    .context("The model loading task stopped unexpectedly")?
    .with_context(|| {
        if n == 0 {
            format!("Could not load {}", info.model_id())
        } else {
            format!(
                "Could not load copy {} of {}; the machine may not have the memory for {} copies. \
                 Lower transcription_workers under [capacity].",
                n + 1,
                info.model_id(),
                total
            )
        }
    })?;
    Ok(Worker { backend: Mutex::new(backend), running_live: AtomicU64::new(0) })
}

/// A warning for a server built to run Moonshine or Parakeet on a GPU but
/// told to keep them on the CPU, which is their default: on a GPU box that
/// is easy to miss, and the model then runs on the CPU with the GPU idle.
fn gpu_left_unused(cfg: &ServerConfig, onnx_gpu_compiled: bool) -> Option<String> {
    let (name, section, device) = match cfg.engine.backend {
        BackendChoice::Parakeet => ("Parakeet", "engine.parakeet", &cfg.engine.parakeet.device),
        BackendChoice::Moonshine => ("Moonshine", "engine.moonshine", &cfg.engine.moonshine.device),
        _ => return None,
    };
    (onnx_gpu_compiled && device.trim().eq_ignore_ascii_case("cpu")).then(|| {
        format!(
            "This server was built with GPU support, but {name} is set to run on the CPU (the default). \
             To use the GPU, set device = \"auto\" under [{section}] (or VOXCTRL_SERVER_DEVICE=auto)."
        )
    })
}

/// Whether the configured model runs on the CPU: it was told to, or this
/// build has no GPU path for it. Decides whether copies beyond the cores are
/// worth warning about (`advice.rs`).
fn runs_on_cpu(cfg: &ServerConfig) -> bool {
    let e = &cfg.engine;
    let (device, gpu_backend) = match e.backend {
        BackendChoice::WhisperCpp => (&e.whisper_cpp.device, voxctrl_inference::whisper_gpu_backend()),
        BackendChoice::Moonshine => (&e.moonshine.device, voxctrl_inference::moonshine_gpu_backend()),
        BackendChoice::Parakeet => (&e.parakeet.device, voxctrl_inference::parakeet_gpu_backend()),
        BackendChoice::Cohere => (&e.cohere.device, voxctrl_inference::cohere::gpu_backend()),
        BackendChoice::RemoteOpenAi => return false,
    };
    device.trim().eq_ignore_ascii_case("cpu") || gpu_backend.is_none()
}

/// A model given as a path to a file is named by the file, without its
/// directory or extension, so a server does not publish its filesystem layout
/// in `/v1/models`. A plain model name is returned as is.
fn model_name(model: &str) -> String {
    let path = std::path::Path::new(model);
    if path.is_absolute() || model.ends_with(".bin") {
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            return stem.to_string();
        }
    }
    model.to_string()
}

/// `auto` and blank mean "let the model detect it".
fn normalize_language(language: &str) -> Option<String> {
    let trimmed = language.trim();
    (!trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto")).then(|| trimmed.to_lowercase())
}

/// The inference crate quietly falls back to whisper.cpp when a backend was
/// not compiled in. On a desktop that keeps dictation working; on a server it
/// would mean running a different model than the one configured, so refuse.
fn require_compiled(backend: &BackendChoice) -> Result<()> {
    match backend {
        BackendChoice::Moonshine if !voxctrl_inference::MOONSHINE_COMPILED => bail!(
            "engine.backend is 'moonshine', but this server was built without it. \
             Rebuild with `--features moonshine`, or choose another backend."
        ),
        BackendChoice::Parakeet if !voxctrl_inference::PARAKEET_COMPILED => bail!(
            "engine.backend is 'parakeet', but this server was built without it. \
             Rebuild with `--features parakeet`, or choose another backend."
        ),
        BackendChoice::Cohere if !voxctrl_inference::cohere_available() => bail!(
            "engine.backend is 'cohere', but {} is not installed next to the server. \
             Build it with `cargo build --release -p voxctrl-cohere-sidecar` and put it beside \
             voxctrl-server, or choose another backend.",
            voxctrl_inference::cohere::SIDECAR_NAME
        ),
        _ => Ok(()),
    }
}

async fn ensure_model_downloaded(cfg: &ServerConfig) -> Result<()> {
    let e = &cfg.engine;
    match e.backend {
        BackendChoice::WhisperCpp => {
            let size = &e.whisper_cpp.model_size;
            let dir = &e.whisper_cpp.model_dir;
            // A path to a model file is used as given; there is nothing to fetch.
            let is_path = size.ends_with(".bin") || std::path::Path::new(size).is_absolute();
            if !is_path && !voxctrl_inference::whisper_cpp::is_model_downloaded(size, dir) {
                info!("Downloading the Whisper '{size}' model (first start only)");
                voxctrl_inference::whisper_cpp::download_model(size, dir)
                    .await
                    .with_context(|| format!("Could not download the Whisper '{size}' model"))?;
            }
        }
        BackendChoice::Moonshine => {
            #[cfg(feature = "moonshine")]
            {
                let size = &e.moonshine.model_size;
                if !voxctrl_inference::moonshine::is_model_downloaded(size, "") {
                    info!("Downloading the Moonshine '{size}' model (first start only)");
                    voxctrl_inference::moonshine::download_model(size, "")
                        .await
                        .with_context(|| format!("Could not download the Moonshine '{size}' model"))?;
                }
            }
        }
        BackendChoice::Parakeet => {
            #[cfg(feature = "parakeet")]
            {
                let size = &e.parakeet.model_size;
                if !voxctrl_inference::parakeet::is_model_downloaded(size, "") {
                    info!("Downloading the Parakeet '{size}' model (first start only)");
                    voxctrl_inference::parakeet::download_model(size, "")
                        .await
                        .with_context(|| format!("Could not download the Parakeet '{size}' model"))?;
                }
            }
        }
        BackendChoice::Cohere => {
            let size = &e.cohere.model_size;
            if !voxctrl_inference::cohere::is_model_downloaded(size, "") {
                info!("Downloading the Cohere Transcribe '{size}' model (first start only)");
                voxctrl_inference::cohere::download_model(size, "")
                    .await
                    .with_context(|| format!("Could not download the Cohere Transcribe '{size}' model"))?;
            }
        }
        BackendChoice::RemoteOpenAi => {}
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use std::sync::{Arc, Mutex as StdMutex};

    /// What a [`FakeBackend`] was last asked to transcribe.
    #[derive(Debug, Default, Clone)]
    pub struct Seen {
        pub samples: usize,
        pub language: Option<String>,
        pub prompt: Option<String>,
        pub calls: usize,
        /// The CPU threads the last request was given.
        pub threads: Option<usize>,
    }

    /// A backend that returns fixed text and records what it was given.
    pub struct FakeBackend {
        pub text: String,
        pub fail: bool,
        pub seen: Arc<StdMutex<Seen>>,
    }

    impl TranscriptionBackend for FakeBackend {
        fn name(&self) -> &str {
            "fake"
        }
        fn load(&mut self) -> Result<()> {
            Ok(())
        }
        fn transcribe(&self, req: &TranscribeRequest) -> Result<TranscriptionResult> {
            let mut seen = self.seen.lock().unwrap();
            seen.samples = req.audio.len();
            seen.language = req.language.clone();
            seen.prompt = req.initial_prompt.clone();
            seen.threads = req.threads;
            seen.calls += 1;
            if self.fail {
                bail!("the model fell over");
            }
            Ok(TranscriptionResult {
                text: self.text.clone(),
                language: req.language.clone().unwrap_or_else(|| "en".into()),
                language_probability: 1.0,
                duration_ms: (req.audio.len() / 16) as u32,
                inference_ms: 7,
                word_timestamps: None,
            })
        }
        fn unload(&mut self) {}
        fn is_loaded(&self) -> bool {
            true
        }
    }

    pub fn fake_engine(text: &str, fail: bool) -> (Engine, Arc<StdMutex<Seen>>) {
        let seen = Arc::new(StdMutex::new(Seen::default()));
        let backend = FakeBackend { text: text.into(), fail, seen: seen.clone() };
        let info = EngineInfo { backend: "fake".into(), model: "test".into(), language: "auto".into() };
        (Engine::from_backend(Box::new(backend), info), seen)
    }

    /// A backend whose live passes run until they are told to stop, as a real
    /// one does between steps of its model. Dictations return at once.
    pub struct StoppableBackend {
        /// Told when a live pass has the model...
        pub started: std::sync::mpsc::Sender<()>,
        /// ...and when it has been stopped.
        pub stopped: std::sync::mpsc::Sender<()>,
    }

    impl TranscriptionBackend for StoppableBackend {
        fn name(&self) -> &str {
            "stoppable"
        }
        fn load(&mut self) -> Result<()> {
            Ok(())
        }
        fn transcribe(&self, req: &TranscribeRequest) -> Result<TranscriptionResult> {
            if let Some(ticket) = req.interim_session {
                let _ = self.started.send(());
                let waited = std::time::Instant::now();
                while !voxctrl_inference::interim_cancelled(ticket) {
                    assert!(waited.elapsed() < std::time::Duration::from_secs(10), "the live pass was never stopped");
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                let _ = self.stopped.send(());
                bail!("live pass cancelled");
            }
            Ok(TranscriptionResult {
                text: "the dictation".into(),
                language: "en".into(),
                language_probability: 1.0,
                duration_ms: 0,
                inference_ms: 0,
                word_timestamps: None,
            })
        }
        fn unload(&mut self) {}
        fn is_loaded(&self) -> bool {
            true
        }
    }

    /// An engine on a [`StoppableBackend`], with its "started" and "stopped"
    /// signals.
    pub fn stoppable_engine() -> (Engine, std::sync::mpsc::Receiver<()>, std::sync::mpsc::Receiver<()>) {
        let (started_tx, started) = std::sync::mpsc::channel();
        let (stopped_tx, stopped) = std::sync::mpsc::channel();
        let backend = StoppableBackend { started: started_tx, stopped: stopped_tx };
        let info = EngineInfo { backend: "stoppable".into(), model: "test".into(), language: "auto".into() };
        (Engine::from_backend(Box::new(backend), info), started, stopped)
    }
    /// A backend that holds the model until told to let go, so a test can
    /// see what other requests do meanwhile.
    pub struct HeldBackend {
        pub started: std::sync::mpsc::Sender<()>,
        pub release: Arc<StdMutex<std::sync::mpsc::Receiver<()>>>,
    }

    impl TranscriptionBackend for HeldBackend {
        fn name(&self) -> &str {
            "held"
        }
        fn load(&mut self) -> Result<()> {
            Ok(())
        }
        fn transcribe(&self, req: &TranscribeRequest) -> Result<TranscriptionResult> {
            self.started.send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
            Ok(TranscriptionResult {
                text: format!("{} samples", req.audio.len()),
                language: "en".into(),
                language_probability: 1.0,
                duration_ms: 0,
                inference_ms: 0,
                word_timestamps: None,
            })
        }
        fn unload(&mut self) {}
        fn is_loaded(&self) -> bool {
            true
        }
    }

    /// `workers` held backends sharing one "started" and one "release"
    /// channel: each request says when it has a worker, and waits for one
    /// release message before it finishes.
    pub fn held_engine_with(
        workers: usize,
        limits: crate::queue::Limits,
    ) -> (Engine, std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (started_tx, started) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        let release_rx = Arc::new(StdMutex::new(release_rx));
        let backends: Vec<Box<dyn TranscriptionBackend>> = (0..workers)
            .map(|_| {
                Box::new(HeldBackend { started: started_tx.clone(), release: release_rx.clone() })
                    as Box<dyn TranscriptionBackend>
            })
            .collect();
        let info = EngineInfo { backend: "held".into(), model: "test".into(), language: "auto".into() };
        (Engine::from_backends(backends, info, limits), started, release)
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::fake_engine;
    use super::*;

    #[test]
    fn silence_is_answered_without_running_the_model() {
        let (engine, seen) = fake_engine("should not appear", false);
        let out = engine.transcribe(vec![0.0; 3200], None, None, Purpose::Dictation).unwrap();
        assert_eq!(out.text, "");
        assert_eq!(out.duration_ms, 200);
        assert_eq!(seen.lock().unwrap().calls, 0);
    }

    #[test]
    fn empty_audio_is_answered_without_running_the_model() {
        let (engine, seen) = fake_engine("should not appear", false);
        assert_eq!(engine.transcribe(Vec::new(), None, None, Purpose::Dictation).unwrap().text, "");
        assert_eq!(seen.lock().unwrap().calls, 0);
    }

    #[test]
    fn speech_reaches_the_model_with_its_language_and_prompt() {
        let (engine, seen) = fake_engine("hello there", false);
        let out = engine
            .transcribe(vec![0.2; 16_000], Some(" EN ".into()), Some("VoxCtrl, Parakeet".into()), Purpose::Dictation)
            .unwrap();
        assert_eq!(out.text, "hello there");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.calls, 1);
        assert_eq!(seen.samples, 16_000);
        assert_eq!(seen.language.as_deref(), Some("en"));
        assert_eq!(seen.prompt.as_deref(), Some("VoxCtrl, Parakeet"));
    }

    #[test]
    fn a_looped_transcript_is_served_once() {
        let looped = format!("call me {}back", "right ".repeat(50));
        let (engine, _) = fake_engine(&looped, false);
        let out = engine.transcribe(vec![0.2; 16_000], None, None, Purpose::Dictation).unwrap();
        assert_eq!(out.text, "call me right back");
    }

    #[test]
    fn auto_language_and_blank_prompt_are_passed_as_none() {
        let (engine, seen) = fake_engine("x", false);
        engine.transcribe(vec![0.2; 1600], Some("auto".into()), Some("   ".into()), Purpose::Dictation).unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.language, None);
        assert_eq!(seen.prompt, None);
    }

    #[test]
    fn a_model_error_is_returned_not_swallowed() {
        let (engine, _) = fake_engine("x", true);
        let err = engine.transcribe(vec![0.2; 1600], None, None, Purpose::Dictation).unwrap_err();
        assert!(err.to_string().contains("fell over"));
    }

    #[test]
    fn a_gpu_build_running_an_onnx_engine_on_the_cpu_is_warned_about() {
        let mut cfg = ServerConfig::default();
        cfg.engine.backend = BackendChoice::Parakeet;
        assert_eq!(cfg.engine.parakeet.device, "cpu", "the default this warns about");
        let warning = gpu_left_unused(&cfg, true).unwrap();
        assert!(warning.contains("[engine.parakeet]") && warning.contains("auto"), "{warning}");
        // Not on a CPU-only build, not once the GPU is allowed.
        assert_eq!(gpu_left_unused(&cfg, false), None);
        cfg.engine.parakeet.device = "auto".into();
        assert_eq!(gpu_left_unused(&cfg, true), None);
        // Moonshine likewise; whisper.cpp and Cohere default to the GPU already.
        cfg.engine.backend = BackendChoice::Moonshine;
        assert!(gpu_left_unused(&cfg, true).unwrap().contains("[engine.moonshine]"));
        cfg.engine.backend = BackendChoice::WhisperCpp;
        assert_eq!(gpu_left_unused(&cfg, true), None);
    }

    #[test]
    fn model_id_names_backend_and_model() {
        let mut cfg = ServerConfig::default();
        cfg.engine.backend = BackendChoice::Parakeet;
        cfg.engine.parakeet.model_size = "tdt-0.6b-v3".into();
        assert_eq!(EngineInfo::from_config(&cfg).model_id(), "parakeet/tdt-0.6b-v3");
    }

    #[test]
    fn a_model_given_as_a_path_is_named_by_its_file() {
        assert_eq!(model_name("large-v3-turbo"), "large-v3-turbo");
        assert_eq!(model_name("base.en"), "base.en");
        assert_eq!(model_name("/srv/models/ggml-custom-q5.bin"), "ggml-custom-q5");
        assert_eq!(model_name("my-finetune.bin"), "my-finetune");

        let mut cfg = ServerConfig::default();
        cfg.engine.whisper_cpp.model_size = "/srv/models/ggml-custom-q5.bin".into();
        assert_eq!(EngineInfo::from_config(&cfg).model_id(), "whisper-cpp/ggml-custom-q5");
    }

    fn held_engine(max_waiting: usize) -> (Arc<Engine>, std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let limits = Limits { max_waiting, ..Limits::default() };
        let (engine, started, release) = super::test_support::held_engine_with(1, limits);
        (Arc::new(engine), started, release)
    }

    #[test]
    fn each_worker_runs_a_dictation_at_the_same_time() {
        let (engine, started, release) = super::test_support::held_engine_with(3, Limits::default());
        let engine = Arc::new(engine);
        let running: Vec<_> = (1..=3)
            .map(|n| {
                let engine = engine.clone();
                std::thread::spawn(move || engine.transcribe(speech(n), None, None, Purpose::Dictation))
            })
            .collect();
        // All three reach a model before any is let go: none waited for another.
        for _ in 0..3 {
            started.recv_timeout(std::time::Duration::from_secs(5)).expect("a dictation waited for another");
        }
        assert_eq!(engine.pool.load(), crate::queue::Load { workers: 3, busy: 3, waiting: 0 });
        // A live pass finds no idle worker.
        let live = engine.transcribe(speech(9), None, None, Purpose::Live);
        assert!(matches!(live, Err(TranscribeError::Busy { purpose: Purpose::Live, .. })), "{live:?}");
        for _ in 0..3 {
            release.send(()).unwrap();
        }
        let mut done: Vec<String> = running.into_iter().map(|r| r.join().unwrap().unwrap().text).collect();
        done.sort();
        assert_eq!(done, ["1 samples", "2 samples", "3 samples"]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn removing_workers_lets_their_requests_finish_first() {
        let (engine, started, release) = super::test_support::held_engine_with(3, Limits::default());
        let engine = Arc::new(engine);
        let running: Vec<_> = (1..=3)
            .map(|n| {
                let engine = engine.clone();
                std::thread::spawn(move || engine.transcribe(speech(n), None, None, Purpose::Dictation))
            })
            .collect();
        for _ in 0..3 {
            started.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        }
        let capacity = crate::config::CapacityConfig::default();
        let shrink = {
            let engine = engine.clone();
            tokio::spawn(async move { engine.resize(&capacity, 1).await })
        };
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        // Still waiting on the two removed workers' dictations.
        assert!(!shrink.is_finished());
        assert_eq!(engine.pool.load().workers, 1);
        for _ in 0..3 {
            release.send(()).unwrap();
        }
        assert_eq!(shrink.await.unwrap().unwrap(), 1);
        assert_eq!(engine.copies().len(), 1);
        for r in running {
            r.join().unwrap().unwrap();
        }
        // Test backends cannot be loaded again: growing says so and changes nothing.
        let capacity = crate::config::CapacityConfig::default();
        assert!(engine.resize(&capacity, 2).await.is_err());
        assert_eq!(engine.pool.load().workers, 1);
    }

    use std::sync::Arc;

    fn speech(samples: usize) -> Vec<f32> {
        vec![0.2; samples]
    }

    #[test]
    fn a_live_pass_never_waits_for_the_model() {
        let (engine, started, release) = held_engine(MAX_WAITING_DICTATIONS);
        let first = {
            let engine = engine.clone();
            std::thread::spawn(move || engine.transcribe(speech(100), None, None, Purpose::Dictation))
        };
        started.recv().unwrap();

        // The model is busy with a dictation: a live pass is turned away at once.
        let live = engine.transcribe(speech(200), None, None, Purpose::Live);
        assert!(matches!(live, Err(TranscribeError::Busy { purpose: Purpose::Live, .. })), "{live:?}");

        release.send(()).unwrap();
        assert_eq!(first.join().unwrap().unwrap().text, "100 samples");

        // Free again: a live pass runs.
        let live = {
            let engine = engine.clone();
            std::thread::spawn(move || engine.transcribe(speech(300), None, None, Purpose::Live))
        };
        started.recv().unwrap();
        release.send(()).unwrap();
        assert_eq!(live.join().unwrap().unwrap().text, "300 samples");
    }

    #[test]
    fn dictations_queue_up_to_the_limit_and_live_passes_yield_to_them() {
        let (engine, started, release) = held_engine(2);
        let spawn = |samples: usize| {
            let engine = engine.clone();
            std::thread::spawn(move || engine.transcribe(speech(samples), None, None, Purpose::Dictation))
        };
        let running = spawn(1);
        started.recv().unwrap();
        let waiting: Vec<_> = (2..=3).map(spawn).collect();
        // Let both reach the queue.
        while engine.pool.load().waiting < 2 {
            std::thread::yield_now();
        }

        // The queue is full: one more dictation is refused, not queued.
        let refused = engine.transcribe(speech(4), None, None, Purpose::Dictation);
        assert!(matches!(refused, Err(TranscribeError::Busy { purpose: Purpose::Dictation, .. })), "{refused:?}");
        // A live pass may not jump the queue.
        let live = engine.transcribe(speech(5), None, None, Purpose::Live);
        assert!(matches!(live, Err(TranscribeError::Busy { purpose: Purpose::Live, .. })), "{live:?}");

        // Each queued dictation runs in turn.
        release.send(()).unwrap();
        assert_eq!(running.join().unwrap().unwrap().text, "1 samples");
        for _ in 0..2 {
            started.recv().unwrap();
            release.send(()).unwrap();
        }
        let mut done: Vec<String> = waiting.into_iter().map(|w| w.join().unwrap().unwrap().text).collect();
        done.sort();
        assert_eq!(done, ["2 samples", "3 samples"]);
        assert_eq!(engine.pool.load(), crate::queue::Load { workers: 1, busy: 0, waiting: 0 });
    }

    #[test]
    fn a_dictation_stops_the_live_pass_that_has_the_model() {
        let (engine, started, _stopped) = super::test_support::stoppable_engine();
        let engine = Arc::new(engine);
        let live = {
            let engine = engine.clone();
            std::thread::spawn(move || engine.transcribe(speech(1600), None, None, Purpose::Live))
        };
        started.recv().unwrap();

        // The live pass would run for ever; the dictation must not wait for it.
        let out = engine.transcribe(speech(1600), None, None, Purpose::Dictation).unwrap();
        assert_eq!(out.text, "the dictation");

        // To its client the stopped pass looks like any skipped one.
        let live = live.join().unwrap();
        assert!(matches!(live, Err(TranscribeError::Busy { purpose: Purpose::Live, .. })), "{live:?}");
        assert_eq!(engine.pool.load(), crate::queue::Load { workers: 1, busy: 0, waiting: 0 });
    }

    #[test]
    fn a_live_pass_stops_when_its_ticket_is_cancelled() {
        let (engine, started, _stopped) = super::test_support::stoppable_engine();
        let engine = Arc::new(engine);
        let ticket = engine.live_ticket();
        let live = {
            let engine = engine.clone();
            std::thread::spawn(move || engine.transcribe_as(speech(1600), None, None, Purpose::Live, Some(ticket)))
        };
        started.recv().unwrap();
        // What the HTTP layer does when the client has hung up.
        voxctrl_inference::cancel_interim_pass(ticket);
        // Nobody preempted it, so this is the model's own error, not "busy".
        let live = live.join().unwrap();
        assert!(matches!(live, Err(TranscribeError::Failed(_))), "{live:?}");
        // The model is free for the next request, and the ticket is spent.
        assert_eq!(engine.transcribe(speech(1600), None, None, Purpose::Dictation).unwrap().text, "the dictation");
        assert!(!voxctrl_inference::interim_cancelled(ticket));
    }

    #[test]
    fn a_failed_transcription_frees_the_model() {
        let (engine, _) = fake_engine("x", true);
        assert!(matches!(
            engine.transcribe(speech(1600), None, None, Purpose::Dictation),
            Err(TranscribeError::Failed(_))
        ));
        let live = engine.transcribe(speech(1600), None, None, Purpose::Live);
        assert!(matches!(live, Err(TranscribeError::Failed(_))), "the model is free again: {live:?}");
    }

    #[test]
    fn normalize_language_treats_auto_and_blank_as_unset() {
        assert_eq!(normalize_language("auto"), None);
        assert_eq!(normalize_language("AUTO"), None);
        assert_eq!(normalize_language("  "), None);
        assert_eq!(normalize_language("De"), Some("de".into()));
    }
}
