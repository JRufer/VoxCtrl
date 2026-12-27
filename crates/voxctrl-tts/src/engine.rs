//! The utterance queue, worker thread, and Piper/eSpeak synthesis. Pocket-TTS
//! synthesis lives in `pocket.rs` (called from [`TtsEngineWorker::run`]) since
//! it needs no access to this module's private fields.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender};
use tracing::{debug, info, warn};
use voxctrl_config::{TtsConfig, TtsEngine};
use voxctrl_text::{correct_custom_vocabulary, expand_snippets};

use crate::audiocpp::AudioCppSession;
use crate::breeze::{ensure_breeze_tts_2_loaded, speak_breeze_tts_2};
use crate::inflect::{ensure_inflect_micro_loaded, speak_inflect_micro};
use crate::kitten::{ensure_kitten_tts_2_loaded, speak_kitten_tts_2};
use crate::neutts::{ensure_neutts_loaded, speak_neutts, NeuTtsSession};
use crate::phonon::{ensure_phonon_loaded, speak_phonon, PhononModel};
use crate::pocket::{ensure_pocket_tts_loaded, speak_pocket_tts};
use crate::qwen3::{ensure_qwen3_tts_loaded, speak_qwen3_tts};
use crate::reverb::{ensure_reverb_loaded, speak_reverb};
use crate::voxcpm::{ensure_vox_cpm_2_loaded, speak_vox_cpm_2};

/// How long the worker parks in `recv_timeout` when there is nothing to expire.
/// Only a wake-up interval — the channel still wakes it immediately on a command.
const IDLE_PARK: Duration = Duration::from_secs(3600);

/// The worker's cached Inflect-Micro-v2 sessions. Without the `inflect-micro`
/// feature there is no model type to cache, so the slot degenerates to `()` and
/// `speak_inflect_micro` reports that the engine wasn't compiled in.
#[cfg(feature = "inflect-micro")]
type InflectModelSlot = Option<crate::inflect::model::InflectModel>;
#[cfg(not(feature = "inflect-micro"))]
type InflectModelSlot = Option<()>;

// ── Utterance queue ───────────────────────────────────────────────────────────

pub use crate::utterance::{
    playing_time, ErrorCallback, PlaybackCallback, PlaybackStartCallback, Utterance, UtteranceCallback,
};

#[derive(Debug, Clone)]
pub enum TtsCommand {
    Play {
        utterance: Utterance,
        generation: u32,
    },
    /// Live config swap — also how the memory policy reaches a running worker,
    /// so the tray toggle never has to tear down the engine (and its audio
    /// device) just to change it.
    /// Boxed: the config is by far the largest payload, and unboxed it would
    /// make every command on the queue that size.
    UpdateConfig(Box<TtsConfig>),
    /// Load the model now (and restart the idle countdown) without speaking.
    /// Sent as soon as VoxCtrl knows speech is likely — e.g. the moment a
    /// recording starts — so the load overlaps with the user still talking.
    Preload,
    /// Where the `Server` engine sends text, or `None` when no server is set.
    SetServer(Option<crate::remote::ServerLink>),
    Shutdown,
}

static ACTIVE_SINK: std::sync::Mutex<Option<std::sync::Arc<rodio::Sink>>> = std::sync::Mutex::new(None);

pub fn stop_current_playback() {
    let mut guard = ACTIVE_SINK.lock().unwrap();
    if let Some(ref sink) = *guard {
        sink.stop();
    }
    *guard = None;
}

/// Change the volume of whatever is playing right now, so moving the slider
/// while VoxCtrl is talking is heard at once instead of on the next utterance.
fn set_current_playback_volume(volume: f32) {
    if let Some(ref sink) = *ACTIVE_SINK.lock().unwrap() {
        sink.set_volume(volume);
    }
}

#[derive(Clone)]
pub struct TtsEngineHandle {
    tx: Sender<TtsCommand>,
    generation: Arc<AtomicU32>,
    /// Mirrors whether the worker currently holds a model in memory, so the UI
    /// and tray can show the state without interrogating the worker thread.
    model_loaded: Arc<AtomicBool>,
}

impl TtsEngineHandle {
    pub fn speak(&self, text: impl Into<String>) {
        let gen = self.generation.load(std::sync::atomic::Ordering::SeqCst);
        let _ = self.tx.send(TtsCommand::Play {
            utterance: Utterance { text: text.into(), voice: None, source_label: None },
            generation: gen,
        });
    }

    pub fn speak_utterance(&self, u: Utterance) {
        let gen = self.generation.load(std::sync::atomic::Ordering::SeqCst);
        let _ = self.tx.send(TtsCommand::Play { utterance: u, generation: gen });
    }

    /// Ask the worker to load the model now. Cheap and idempotent when the model
    /// is already resident — it just restarts the idle countdown.
    pub fn preload(&self) {
        let _ = self.tx.try_send(TtsCommand::Preload);
    }

    /// Whether a model is currently resident in memory.
    pub fn is_model_loaded(&self) -> bool {
        self.model_loaded.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        stop_current_playback();
    }

    /// Tell the worker which server the `Server` engine speaks through. Sent
    /// alongside every config update, since the address lives outside the
    /// TTS settings.
    pub fn set_server(&self, server: Option<crate::remote::ServerLink>) {
        let _ = self.tx.try_send(TtsCommand::SetServer(server));
    }

    pub fn update_config(&self, config: TtsConfig) {
        // The worker only reads a new config between utterances; volume is
        // the one setting worth applying to the utterance already playing.
        set_current_playback_volume(config.playback_volume());
        let _ = self.tx.send(TtsCommand::UpdateConfig(Box::new(config)));
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(TtsCommand::Shutdown);
    }
}

/// Whether the selected engine's `prewarm` setting asks for its model to be
/// loaded up front.
fn prewarm_enabled(config: &TtsConfig) -> bool {
    match config.engine {
        TtsEngine::PocketTts => config.pocket_tts.prewarm,
        TtsEngine::InflectMicro => config.inflect_micro.prewarm,
        TtsEngine::BreezeTts2 => config.breeze_tts_2.prewarm,
        TtsEngine::VoxCpm2 => config.vox_cpm_2.prewarm,
        TtsEngine::KittenTts2 => config.kitten_tts_2.prewarm,
        TtsEngine::Reverb => config.reverb.prewarm,
        TtsEngine::Qwen3Tts => config.qwen3_tts.prewarm,
        TtsEngine::Phonon => config.phonon.prewarm,
        TtsEngine::NeuTts => config.neutts.prewarm,
        _ => false,
    }
}

/// Load the selected engine's model if it is not resident yet. `None` when
/// there was nothing to do: already loaded, or an engine that holds no model.
fn load_selected_engine(
    config: &TtsConfig,
    inflect_model: &mut InflectModelSlot,
    audiocpp_session: &mut Option<AudioCppSession>,
    phonon_model: &mut Option<PhononModel>,
    neutts_session: &mut Option<NeuTtsSession>,
) -> Option<Result<()>> {
    match config.engine {
        TtsEngine::Phonon if phonon_model.is_none() => Some(ensure_phonon_loaded(config, phonon_model)),
        TtsEngine::NeuTts if neutts_session.is_none() => Some(ensure_neutts_loaded(config, neutts_session)),
        TtsEngine::InflectMicro if inflect_model.is_none() => Some(ensure_inflect_micro_loaded(config, inflect_model)),
        TtsEngine::PocketTts if audiocpp_session.is_none() => Some(ensure_pocket_tts_loaded(config, audiocpp_session)),
        TtsEngine::BreezeTts2 if audiocpp_session.is_none() => {
            Some(ensure_breeze_tts_2_loaded(config, audiocpp_session))
        }
        TtsEngine::VoxCpm2 if audiocpp_session.is_none() => Some(ensure_vox_cpm_2_loaded(config, audiocpp_session)),
        TtsEngine::KittenTts2 if audiocpp_session.is_none() => {
            Some(ensure_kitten_tts_2_loaded(config, audiocpp_session))
        }
        TtsEngine::Reverb if audiocpp_session.is_none() => Some(ensure_reverb_loaded(config, audiocpp_session)),
        TtsEngine::Qwen3Tts if audiocpp_session.is_none() => Some(ensure_qwen3_tts_loaded(config, audiocpp_session)),
        _ => None,
    }
}

// ── TTS engine worker ─────────────────────────────────────────────────────────

pub struct TtsEngineWorker {
    /// The server the `Server` engine speaks through, as of startup.
    server: Option<crate::remote::ServerLink>,
    config: TtsConfig,
    custom_vocabulary: Vec<String>,
    rx: Receiver<TtsCommand>,
    generation: Arc<AtomicU32>,
    model_loaded: Arc<AtomicBool>,
    on_playback_start: Option<UtteranceCallback>,
    on_playback_end: Option<PlaybackCallback>,
    on_error: Option<ErrorCallback>,
}

impl TtsEngineWorker {
    pub fn start(
        config: TtsConfig,
        server: Option<crate::remote::ServerLink>,
        custom_vocabulary: Vec<String>,
        on_playback_start: Option<UtteranceCallback>,
        on_playback_end: Option<PlaybackCallback>,
        on_error: Option<ErrorCallback>,
    ) -> TtsEngineHandle {
        let (tx, rx) = bounded(32);
        let generation = Arc::new(AtomicU32::new(0));
        let model_loaded = Arc::new(AtomicBool::new(false));
        let handle = TtsEngineHandle { tx, generation: generation.clone(), model_loaded: model_loaded.clone() };

        let prewarm = prewarm_enabled(&config);
        // Pre-warming loads the model at startup and keeps it there, which is
        // exactly what the on-demand memory mode exists to avoid — so the two
        // settings do not fight: on-demand wins and the model waits for its
        // first real use (or a `preload()`).
        if prewarm && !config.unloads_when_idle() {
            let _ = handle.tx.send(TtsCommand::Play {
                utterance: Utterance { text: " ".into(), voice: None, source_label: Some("prewarm".into()) },
                generation: 0,
            });
        }

        let worker = Self {
            config,
            server,
            custom_vocabulary,
            rx,
            generation,
            model_loaded,
            on_playback_start,
            on_playback_end,
            on_error,
        };
        std::thread::Builder::new().name("voxctrl-tts".into()).spawn(move || worker.run()).expect("spawn tts thread");

        handle
    }

    fn run(self) {
        info!("TTS engine started (engine={:?}, memory_mode={:?})", self.config.engine, self.config.memory_mode);
        let mut current_config = self.config.clone();
        let mut current_server = self.server.clone();
        crate::audiocpp::set_audiocpp_server_override(&current_config.audiocpp_server);

        // Inflect-Micro-v2 ONNX sessions, cached for the worker's lifetime.
        let mut inflect_model: InflectModelSlot = None;
        // Resident audio.cpp server session backing whichever of Pocket-TTS,
        // Breeze-TTS-2, or VoxCPM2 is active — at most one at a time, since
        // only one engine is selected. `AudioCppSession::ensure` respawns it
        // when the family/model directory/GPU setting changes underneath it.
        let mut audiocpp_session: Option<AudioCppSession> = None;
        // The loaded Phonon checkpoint, in-process.
        let mut phonon_model: Option<PhononModel> = None;
        // The NeuTTS sidecar, with its model loaded.
        let mut neutts_session: Option<NeuTtsSession> = None;

        // Persistent Rodio Output Stream - kept alive for the lifetime of this thread!
        let mut audio_context: Option<(rodio::OutputStream, rodio::OutputStreamHandle, Arc<rodio::Sink>)> = None;

        let init_audio = |ctx: &mut Option<(rodio::OutputStream, rodio::OutputStreamHandle, Arc<rodio::Sink>)>| -> Result<Arc<rodio::Sink>> {
            if let Some((_, _, ref sink)) = ctx {
                return Ok(sink.clone());
            }
            let (stream, handle) = rodio::OutputStream::try_default()
                .map_err(|e| anyhow::anyhow!("audio output device: {e}"))?;
            let sink = Arc::new(rodio::Sink::try_new(&handle)
                .map_err(|e| anyhow::anyhow!("audio sink: {e}"))?);
            *ctx = Some((stream, handle, sink.clone()));
            Ok(sink)
        };

        // ── Idle-unload bookkeeping ──────────────────────────────────────────
        // In on-demand mode a model is loaded when it is first needed (or
        // pre-loaded via `TtsCommand::Preload`) and dropped again once it has
        // gone unused for the configured window. Every use — a spoken utterance
        // or a preload — restarts the countdown, so an active conversation never
        // pays the reload cost twice. Read from `current_config` each time round
        // so an `UpdateConfig` takes effect on the next iteration.
        let mut last_used = Instant::now();

        loop {
            let unload_when_idle = current_config.unloads_when_idle();
            let idle = current_config.idle_unload_duration();
            // Piper and eSpeak shell out per utterance and hold nothing;
            // Inflect-Micro-v2 keeps an in-process model, and the
            // audio.cpp-backed engines keep a resident server session —
            // both count as "resident" for the idle-unload countdown.
            let model_resident = inflect_model.is_some()
                || audiocpp_session.is_some()
                || phonon_model.is_some()
                || neutts_session.is_some();

            // Park until the next command, or until the idle window expires.
            let wait = if unload_when_idle && model_resident {
                match idle.checked_sub(last_used.elapsed()) {
                    Some(remaining) if !remaining.is_zero() => remaining,
                    _ => {
                        info!("Unloading TTS model after {}s idle (memory mode: on-demand)", idle.as_secs());
                        // Dropping these is the whole of the resident
                        // footprint (dropping `audiocpp_session` kills its
                        // child `audiocpp_server` process); the worker
                        // thread, its audio device and the queue stay up.
                        inflect_model = None;
                        audiocpp_session = None;
                        phonon_model = None;
                        neutts_session = None;
                        self.model_loaded.store(false, Ordering::SeqCst);
                        continue;
                    }
                }
            } else {
                IDLE_PARK
            };

            let cmd = match self.rx.recv_timeout(wait) {
                Ok(cmd) => cmd,
                // Nothing arrived in the window — go round again so the unload
                // branch above can run.
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };

            match cmd {
                TtsCommand::UpdateConfig(new_cfg) => {
                    info!(
                        "TTS worker config dynamically updated (engine={:?}, memory_mode={:?})",
                        new_cfg.engine, new_cfg.memory_mode
                    );
                    let was_unloading = current_config.unloads_when_idle();
                    current_config = *new_cfg;
                    crate::audiocpp::set_audiocpp_server_override(&current_config.audiocpp_server);
                    // Switching to on-demand starts the clock now rather than
                    // dropping a model that may be about to be used again.
                    last_used = Instant::now();

                    // Switching to always-loaded (e.g. from the tray) with
                    // pre-warming on: load now, as a startup in this mode would.
                    if was_unloading && !current_config.unloads_when_idle() && prewarm_enabled(&current_config) {
                        if let Some(Err(e)) = load_selected_engine(
                            &current_config,
                            &mut inflect_model,
                            &mut audiocpp_session,
                            &mut phonon_model,
                            &mut neutts_session,
                        ) {
                            warn!("TTS pre-warm after switching to always-loaded failed: {e:#}");
                        }
                        self.model_loaded.store(
                            inflect_model.is_some()
                                || audiocpp_session.is_some()
                                || phonon_model.is_some()
                                || neutts_session.is_some(),
                            Ordering::SeqCst,
                        );
                    }
                }
                TtsCommand::Play { mut utterance, generation } => {
                    // Synthesis is about to touch the model; hold off the idle
                    // unload for the whole utterance and restart the countdown
                    // when it ends (below).
                    last_used = Instant::now();
                    let current_gen = self.generation.load(std::sync::atomic::Ordering::SeqCst);
                    if generation < current_gen {
                        debug!("Discarding stale utterance: generation={generation} (current={current_gen})");
                        continue;
                    }

                    let is_prewarm = utterance.source_label.as_deref() == Some("prewarm");

                    // The start callback hears the utterance as it was queued:
                    // what follows only changes how it is pronounced.
                    let on_playback_start: Option<PlaybackStartCallback> = self.on_playback_start.as_ref().map(|cb| {
                        let cb = cb.clone();
                        let queued = utterance.clone();
                        Arc::new(move |length: Option<std::time::Duration>| cb(&queued, length))
                            as PlaybackStartCallback
                    });

                    if !is_prewarm {
                        let mut snips = current_config.snippets.clone();
                        // Guarantee explicit subword phonetic boundaries so Pocket-TTS
                        // never omits the 'Con' syllable or slurs into 'crol'.
                        snips.entry("VoxCtrl".to_string()).or_insert_with(|| "Voks Con-trol".to_string());
                        snips.entry("voxctrl".to_string()).or_insert_with(|| "Voks Con-trol".to_string());
                        snips.entry("Vox Control".to_string()).or_insert_with(|| "Voks Con-trol".to_string());
                        snips.entry("vox control".to_string()).or_insert_with(|| "Voks Con-trol".to_string());

                        utterance.text = expand_snippets(&utterance.text, &snips);
                        if !self.custom_vocabulary.is_empty() {
                            utterance.text = correct_custom_vocabulary(&utterance.text, &self.custom_vocabulary);
                        }
                    }

                    let sink_res = init_audio(&mut audio_context);
                    if let Err(e) = sink_res {
                        warn!("TTS audio init error: {e}");
                        if !is_prewarm {
                            if let Some(ref cb) = self.on_error {
                                cb(format!("Audio output unavailable: {e}"));
                            }
                        }
                        continue;
                    }
                    let sink = sink_res.unwrap();
                    let speed = if current_config.speed <= 0.0 { 1.0 } else { current_config.speed };
                    sink.set_speed(speed.clamp(0.5, 2.5));
                    sink.set_volume(current_config.playback_volume());

                    {
                        let mut guard = ACTIVE_SINK.lock().unwrap();
                        *guard = Some(sink.clone());
                    }

                    // Caught rather than allowed to unwind: a panic here kills the
                    // worker thread outright, and because the channel sender lives on
                    // in the handle, every later `speak()` succeeds silently. The UI
                    // then waits forever for callbacks that can never fire, which
                    // presents as the app hanging rather than as a failure. ONNX
                    // Runtime can panic during session creation when its shared
                    // library cannot be resolved, so this path is reachable.
                    let result =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match current_config.engine {
                            TtsEngine::Piper => self.speak_piper(&utterance, &sink, &on_playback_start),
                            TtsEngine::Espeak => self.speak_espeak(&current_config, &utterance, &on_playback_start),
                            TtsEngine::PocketTts => speak_pocket_tts(
                                &current_config,
                                &utterance,
                                &mut audiocpp_session,
                                &on_playback_start,
                                &sink,
                                &self.generation,
                                generation,
                            ),
                            TtsEngine::InflectMicro => speak_inflect_micro(
                                &current_config,
                                &utterance,
                                &mut inflect_model,
                                &on_playback_start,
                                &sink,
                                &self.generation,
                                generation,
                            ),
                            TtsEngine::BreezeTts2 => speak_breeze_tts_2(
                                &current_config,
                                &utterance,
                                &mut audiocpp_session,
                                &on_playback_start,
                                &sink,
                                &self.generation,
                                generation,
                            ),
                            TtsEngine::VoxCpm2 => speak_vox_cpm_2(
                                &current_config,
                                &utterance,
                                &mut audiocpp_session,
                                &on_playback_start,
                                &sink,
                                &self.generation,
                                generation,
                            ),
                            TtsEngine::Server => speak_on_server(
                                current_server.as_ref(),
                                &utterance,
                                &on_playback_start,
                                &sink,
                                &self.generation,
                                generation,
                            ),
                            TtsEngine::KittenTts2 => speak_kitten_tts_2(
                                &current_config,
                                &utterance,
                                &mut audiocpp_session,
                                &on_playback_start,
                                &sink,
                                &self.generation,
                                generation,
                            ),
                            // Until the model has downloaded (hosted mode turns Phonon on at
                            // sign-in), a configured VoxCtrl server speaks instead.
                            TtsEngine::Phonon
                                if current_server.is_some()
                                    && !crate::phonon::is_phonon_ready(&current_config.phonon.model_dir) =>
                            {
                                speak_on_server(
                                    current_server.as_ref(),
                                    &utterance,
                                    &on_playback_start,
                                    &sink,
                                    &self.generation,
                                    generation,
                                )
                            }
                            TtsEngine::Phonon => speak_phonon(
                                &current_config,
                                &utterance,
                                &mut phonon_model,
                                &on_playback_start,
                                &sink,
                                &self.generation,
                                generation,
                            ),
                            TtsEngine::NeuTts => speak_neutts(
                                &current_config,
                                &utterance,
                                &mut neutts_session,
                                &on_playback_start,
                                &sink,
                                &self.generation,
                                generation,
                            ),
                            TtsEngine::Reverb => speak_reverb(
                                &current_config,
                                &utterance,
                                &mut audiocpp_session,
                                &on_playback_start,
                                &sink,
                                &self.generation,
                                generation,
                            ),
                            TtsEngine::Qwen3Tts => speak_qwen3_tts(
                                &current_config,
                                &utterance,
                                &mut audiocpp_session,
                                &on_playback_start,
                                &sink,
                                &self.generation,
                                generation,
                            ),
                        }))
                        .unwrap_or_else(|payload| {
                            let detail = payload
                                .downcast_ref::<&str>()
                                .map(|s| (*s).to_string())
                                .or_else(|| payload.downcast_ref::<String>().cloned())
                                .unwrap_or_else(|| "unknown panic".into());
                            Err(anyhow::anyhow!(
                                "TTS engine panicked: {detail}. For the Inflect-Micro-v2 \
                             engine this usually means ONNX Runtime could not be \
                             loaded — this build resolves libonnxruntime at runtime."
                            ))
                        });

                    {
                        let mut guard = ACTIVE_SINK.lock().unwrap();
                        *guard = None;
                    }

                    if let Err(e) = result {
                        warn!("TTS speak error: {e:#}");
                        if !is_prewarm {
                            if let Some(ref cb) = self.on_error {
                                cb(format!("{e:#}"));
                            }
                        }
                    }
                    if !is_prewarm {
                        if let Some(ref cb) = self.on_playback_end {
                            cb();
                        }
                    }

                    self.model_loaded.store(
                        inflect_model.is_some()
                            || audiocpp_session.is_some()
                            || phonon_model.is_some()
                            || neutts_session.is_some(),
                        Ordering::SeqCst,
                    );
                    // A long utterance must not count against the idle window.
                    last_used = Instant::now();
                }
                TtsCommand::SetServer(server) => {
                    current_server = server;
                }
                TtsCommand::Preload => {
                    // Speculative: failures are logged, not surfaced. The same
                    // error is reported properly (with a toast) if an utterance
                    // actually arrives.
                    let outcome = load_selected_engine(
                        &current_config,
                        &mut inflect_model,
                        &mut audiocpp_session,
                        &mut phonon_model,
                        &mut neutts_session,
                    );
                    match outcome {
                        Some(Err(e)) => debug!("TTS preload skipped: {e:#}"),
                        Some(Ok(())) => debug!("TTS model pre-loaded and primed"),
                        None => {}
                    }
                    self.model_loaded.store(
                        inflect_model.is_some()
                            || audiocpp_session.is_some()
                            || phonon_model.is_some()
                            || neutts_session.is_some(),
                        Ordering::SeqCst,
                    );
                    last_used = Instant::now();
                }
                TtsCommand::Shutdown => {
                    debug!("TTS shutdown signal received");
                    stop_current_playback();
                    break;
                }
            }
        }
    }

    fn speak_piper(
        &self,
        u: &Utterance,
        sink: &rodio::Sink,
        on_playback_start: &Option<PlaybackStartCallback>,
    ) -> Result<()> {
        let (raw, sample_rate) = crate::synth::synth_piper(&self.config, u)?;

        if u.source_label.as_deref() != Some("prewarm") {
            if let Some(ref cb) = on_playback_start {
                cb(Some(playing_time(raw_audio_length(raw.len(), sample_rate), sink.speed())));
            }
        }

        play_raw_audio(sink, &raw, sample_rate)?;
        Ok(())
    }

    fn speak_espeak(
        &self,
        config: &TtsConfig,
        u: &Utterance,
        on_playback_start: &Option<PlaybackStartCallback>,
    ) -> Result<()> {
        if voxctrl_config::find_in_path("espeak-ng").is_none() {
            anyhow::bail!(
                "espeak-ng is not installed on this system. Install it with your \
                 package manager (e.g. `sudo pacman -S espeak-ng` or `sudo apt \
                 install espeak-ng`) or switch to another TTS engine."
            );
        }

        // eSpeak plays to its own output as it goes: no length ahead of time.
        if u.source_label.as_deref() != Some("prewarm") {
            if let Some(ref cb) = on_playback_start {
                cb(None);
            }
        }

        // eSpeak plays through its own audio output, not the Rodio sink, so
        // speed and volume go to it as arguments. Read from the live config:
        // `self.config` is only the one the worker started with.
        let wpm = (175.0 * config.speed) as i32;
        let status = std::process::Command::new("espeak-ng")
            .arg("-s")
            .arg(wpm.to_string())
            .arg("-a")
            .arg(espeak_amplitude(config.playback_volume()).to_string())
            .arg(&u.text)
            .status()
            .context("spawn espeak-ng")?;
        if !status.success() {
            anyhow::bail!("espeak-ng exited with status {:?}", status.code());
        }
        Ok(())
    }
}

/// Bring the server's copy of this computer's voice clips up to date, unless
/// that was already done for these clips on this server (`force` skips that
/// check). Reading the clips to compare them costs a disk read per utterance,
/// so the comparison goes by their names, sizes and modification times.
fn sync_own_voices(server: &crate::remote::ServerLink, force: bool) -> Result<()> {
    static SYNCED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let dir = crate::pocket::cloned_tts_voices_dir();
    let mut state = format!("{}|{}", server.endpoint.trim(), server.client_id);
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| {
                    let meta = e.metadata().ok()?;
                    Some(format!("{}:{}:{:?}", e.file_name().to_string_lossy(), meta.len(), meta.modified().ok()))
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    state.push_str(&files.join("|"));

    let mut synced = SYNCED.lock().unwrap_or_else(|e| e.into_inner());
    if !force && synced.as_deref() == Some(state.as_str()) {
        return Ok(());
    }
    let report = crate::remote::sync_voices(server, &crate::remote::local_custom_voices(&dir))?;
    if !report.uploaded.is_empty() || !report.removed.is_empty() {
        info!("Synced voices with the server: {} uploaded, {} removed", report.uploaded.len(), report.removed.len());
    }
    *synced = Some(state);
    Ok(())
}

/// The `Server` engine: the server synthesizes, this machine plays.
fn speak_on_server(
    server: Option<&crate::remote::ServerLink>,
    u: &Utterance,
    on_playback_start: &Option<PlaybackStartCallback>,
    sink: &rodio::Sink,
    generation_counter: &Arc<AtomicU32>,
    generation: u32,
) -> Result<()> {
    // Nothing to warm up on this machine.
    if u.source_label.as_deref() == Some("prewarm") {
        return Ok(());
    }
    let server = server.ok_or_else(|| {
        anyhow::anyhow!("No server is set. Enter its address under Settings → Engine → My own server.")
    })?;
    let custom = server.voice.as_deref().is_some_and(|v| v.starts_with(crate::remote::CUSTOM_VOICE_PREFIX));
    if custom {
        sync_own_voices(server, false)?;
    }
    // Stopped while the server is still working (the user started talking
    // again, or pressed the stop key): give the request up at once. Waiting
    // it out would hold this thread, and everything queued behind it, for as
    // long as the server takes.
    let stopped = || generation_counter.load(Ordering::SeqCst) != generation;
    let audio = match crate::remote::fetch_speech_unless(server, &u.text, &stopped) {
        // The server no longer has the clip (its storage was cleared, or it
        // is a different server at the same address): send it and try once more.
        Err(e) if custom && e.to_string().contains("has not been uploaded") => {
            sync_own_voices(server, true)?;
            crate::remote::fetch_speech_unless(server, &u.text, &stopped)?
        }
        other => other?,
    };
    // `None`: stopped. Also checked after a reply, for a stop that landed
    // just as the audio arrived: `stop()` had nothing to stop then.
    let Some(audio) = audio.filter(|_| !stopped()) else {
        debug!("Gave up on server speech that was stopped before it arrived");
        return Ok(());
    };
    crate::audiocpp::play_wav_bytes(sink, audio, on_playback_start)
}

// ── Audio playback ────────────────────────────────────────────────────────────

/// eSpeak's `-a` amplitude for a volume multiplier: 100 is its default level
/// and 200 its maximum.
fn espeak_amplitude(volume: f32) -> u32 {
    (volume * 100.0).round().clamp(0.0, 200.0) as u32
}

/// How long `bytes` of 16-bit mono audio at `sample_rate` lasts.
fn raw_audio_length(bytes: usize, sample_rate: u32) -> std::time::Duration {
    std::time::Duration::from_secs_f64((bytes / 2) as f64 / f64::from(sample_rate.max(1)))
}

fn play_raw_audio(sink: &rodio::Sink, raw: &[u8], sample_rate: u32) -> Result<()> {
    let samples: Vec<i16> = raw.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();

    sink.append(rodio::buffer::SamplesBuffer::new(1, sample_rate, samples));
    sink.sleep_until_end();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── stop() must bump the generation counter ──────────────────────────────
    //
    // Regression test for a bug where the global stop-key hotkey called the raw
    // `stop_current_playback()` free function instead of `TtsEngineHandle::stop()`.
    // That stopped the Rodio sink but left the generation counter unchanged, so
    // Pocket-TTS's frame-by-frame streaming loop (which only checks the counter
    // between frames) kept appending new audio — and `Sink::append()` resets the
    // sink's `stopped` flag, so playback silently resumed after the "stop".

    #[test]
    fn raw_audio_length_counts_16_bit_samples() {
        assert_eq!(raw_audio_length(44_100, 22_050), std::time::Duration::from_secs(1));
        assert_eq!(raw_audio_length(0, 22_050), std::time::Duration::ZERO);
        assert_eq!(raw_audio_length(4, 0), std::time::Duration::from_secs(2));
    }

    #[test]
    fn espeak_amplitude_follows_the_volume() {
        assert_eq!(espeak_amplitude(1.0), 100);
        assert_eq!(espeak_amplitude(0.0), 0);
        assert_eq!(espeak_amplitude(0.5), 50);
        assert_eq!(espeak_amplitude(1.5), 150);
        assert_eq!(espeak_amplitude(9.0), 200);
    }

    #[test]
    fn test_handle_stop_increments_generation_counter() {
        let (tx, _rx) = bounded(32);
        let generation = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let handle =
            TtsEngineHandle { tx, generation: generation.clone(), model_loaded: Arc::new(AtomicBool::new(false)) };

        assert_eq!(generation.load(std::sync::atomic::Ordering::SeqCst), 0);
        handle.stop();
        assert_eq!(generation.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn test_raw_stop_current_playback_does_not_bump_generation() {
        // Documents the exact gap that caused the regression: calling the free
        // function alone never advances any generation counter, since it has no
        // knowledge of one. Callers MUST go through TtsEngineHandle::stop().
        let generation = Arc::new(std::sync::atomic::AtomicU32::new(0));
        stop_current_playback();
        assert_eq!(generation.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn test_streaming_loop_cancellation_check_breaks_on_stale_generation() {
        // Documents the generation-counter cancellation pattern itself: once
        // stop() bumps the live counter past a snapshotted generation, a loop
        // checking it between steps must stop rather than run to completion.
        // (Pocket-TTS/Breeze-TTS-2/VoxCPM2 now synthesize a whole utterance in
        // one audio.cpp subprocess call rather than a frame-by-frame Rust
        // loop, so this pattern no longer applies to them specifically — Piper
        // has the same one-shot limitation today.)
        let generation_counter = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let snapshotted_generation = 0u32;

        let mut frames_processed = 0;
        for _ in 0..5 {
            if generation_counter.load(std::sync::atomic::Ordering::SeqCst) != snapshotted_generation {
                break;
            }
            frames_processed += 1;
            if frames_processed == 2 {
                // Simulate stop() firing mid-stream.
                generation_counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }

        assert_eq!(frames_processed, 2, "loop must abandon remaining frames after stop()");
    }

    // ── Idle-unload memory mode ──────────────────────────────────────────────

    fn test_handle() -> (TtsEngineHandle, Receiver<TtsCommand>) {
        let (tx, rx) = bounded(32);
        let handle = TtsEngineHandle {
            tx,
            generation: Arc::new(AtomicU32::new(0)),
            model_loaded: Arc::new(AtomicBool::new(false)),
        };
        (handle, rx)
    }

    #[test]
    fn test_preload_sends_preload_command() {
        let (handle, rx) = test_handle();
        handle.preload();
        assert!(matches!(rx.try_recv(), Ok(TtsCommand::Preload)));
    }

    #[test]
    fn test_update_config_carries_memory_policy_to_worker() {
        let (handle, rx) = test_handle();
        let cfg = TtsConfig {
            memory_mode: voxctrl_config::TtsMemoryMode::OnDemand,
            idle_unload_secs: 900,
            ..TtsConfig::default()
        };
        handle.update_config(cfg);
        match rx.try_recv() {
            Ok(TtsCommand::UpdateConfig(cfg)) => {
                assert!(cfg.unloads_when_idle());
                assert_eq!(cfg.idle_unload_duration(), Duration::from_secs(900));
            }
            other => panic!("expected UpdateConfig, got {other:?}"),
        }
    }

    #[test]
    fn test_model_loaded_flag_defaults_false() {
        let (handle, _rx) = test_handle();
        assert!(!handle.is_model_loaded());
    }

    // Mirrors the worker's park-duration decision: while the model is resident
    // the worker must wake exactly when the idle window runs out, and once it
    // has expired the remaining time is None (which is the unload trigger).
    #[test]
    fn test_idle_window_expiry_arithmetic() {
        let idle = Duration::from_secs(900);

        let fresh = Duration::from_secs(10);
        assert_eq!(idle.checked_sub(fresh), Some(Duration::from_secs(890)));

        let expired = Duration::from_secs(901);
        assert_eq!(idle.checked_sub(expired), None);

        // Exactly at the boundary the remaining window is zero, which the worker
        // treats as expired rather than parking for 0ns in a tight loop.
        let boundary = idle.checked_sub(idle).unwrap();
        assert!(boundary.is_zero());
    }

    // A use part-way through the window must push the deadline out rather than
    // letting the original one stand — "the time is reset if it is used again".
    #[test]
    fn test_use_resets_idle_countdown() {
        let idle = Duration::from_secs(900);
        let first_use = Instant::now();
        let elapsed_at_second_use = Duration::from_secs(600);

        // Without a reset the model would have 300s left ...
        assert_eq!(idle.checked_sub(elapsed_at_second_use), Some(Duration::from_secs(300)));

        // ... but the worker stamps `last_used` again, so the full window is back.
        let last_used = first_use + elapsed_at_second_use;
        let remaining = idle.checked_sub(last_used.duration_since(last_used)).unwrap();
        assert_eq!(remaining, idle);
    }

    #[test]
    fn test_config_idle_duration_defaults_to_fifteen_minutes() {
        let cfg = TtsConfig::default();
        assert_eq!(cfg.idle_unload_secs, 900);
        assert_eq!(cfg.idle_unload_duration(), Duration::from_secs(900));
    }

    #[test]
    fn test_config_defaults_to_always_loaded() {
        assert!(!TtsConfig::default().unloads_when_idle());
    }

    #[test]
    fn test_config_idle_duration_is_floored() {
        // A 0 (or 1s) setting would drop the model between two sentences of the
        // same reply; the config floors it instead of honouring it literally.
        let cfg = TtsConfig { idle_unload_secs: 0, ..TtsConfig::default() };
        assert_eq!(cfg.idle_unload_duration(), Duration::from_secs(30));
    }

    #[test]
    fn test_on_demand_mode_reported_by_config() {
        let cfg = TtsConfig { memory_mode: voxctrl_config::TtsMemoryMode::OnDemand, ..TtsConfig::default() };
        assert!(cfg.unloads_when_idle());
    }
}
