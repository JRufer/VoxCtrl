use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;
use tauri::Emitter;
use tokio::sync::Mutex;
use voxctrl_hotkeys::GestureKind;

use crate::state::AppState;
#[cfg(target_os = "linux")]
use crate::tray::update_tray_for_setup;
use crate::window::{setup_blocker, show_setup_window, SETUP_NOTICE_INTERVAL};
// Only `spawn_setup_watcher` uses these, and it is Linux-only: it polls for a
// desktop portal that has bound nothing, a failure the Windows hook cannot have.
#[cfg(target_os = "linux")]
use crate::window::{BLIND_ALERT_INTERVAL, SETUP_POLL_INTERVAL};
use voxctrl_inference::InferenceOutput;

/// Finish a remote (streamed) transcription the way the local worker finishes
/// its own — same noise gate, post-processing and per-hotkey rewrite, from the
/// shared `voxctrl_inference::finalize` — and hand the result to delivery.
/// What to do with a dictation the remote server did not transcribe.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RemoteFailure {
    /// Hand the recording to the on-device fallback engine.
    UseFallback,
    /// There is no fallback: report the failure to the user.
    Report,
}

pub(crate) fn remote_failure_action(cfg: &voxctrl_config::AppConfig) -> RemoteFailure {
    if voxctrl_inference::is_standby_config(cfg) {
        RemoteFailure::UseFallback
    } else {
        RemoteFailure::Report
    }
}

/// Whether a recording that is just starting should skip the server and go
/// straight to the fallback engine: one is configured, and the server is
/// already known to be unreachable. Asking it anyway would make the user wait
/// out a connection attempt on every dictation of an outage.
/// A dictation on its way to the remote server, by whichever protocol the
/// settings choose (`engine.remote_openai.protocol`).
enum RemoteDictation {
    /// Uploaded to `/v1/audio/transcriptions` while the user talks.
    Http(voxctrl_inference::RemoteStreamingSession),
    /// Streamed to `/v1/realtime`, which sends the transcript (and the live
    /// text) back as it goes. See docs/realtime-engine.md.
    Realtime(voxctrl_inference::RealtimeSession),
}

impl RemoteDictation {
    fn send_chunk(&self, chunk: Vec<f32>) {
        match self {
            Self::Http(s) => s.send_chunk(chunk),
            Self::Realtime(s) => s.send_chunk(chunk),
        }
    }

    async fn finish(self) -> anyhow::Result<voxctrl_inference::backend::TranscriptionResult> {
        match self {
            Self::Http(s) => s.finish().await,
            Self::Realtime(s) => s.finish().await,
        }
    }
}

/// Whether this recording goes to the server over the realtime protocol.
/// Then the server's own events drive the live text, and no interim passes
/// are run: they would send the same audio to the server a second time.
pub(crate) fn realtime_for(cfg: &voxctrl_config::AppConfig, server_offline: bool) -> bool {
    cfg.engine.backend == voxctrl_config::BackendChoice::RemoteOpenAi
        && cfg.engine.remote_openai.protocol == voxctrl_config::RemoteProtocol::Realtime
        && !skip_server_for(cfg, server_offline)
}

pub(crate) fn skip_server_for(cfg: &voxctrl_config::AppConfig, server_offline: bool) -> bool {
    server_offline && voxctrl_inference::is_standby_config(cfg)
}

async fn process_remote_transcription(
    res: anyhow::Result<voxctrl_inference::backend::TranscriptionResult>,
    audio: Vec<f32>,
    ctx: RecordingContext,
    session_id: u64,
    state: Arc<AppState>,
    inference_tx: crossbeam_channel::Sender<voxctrl_inference::InferenceRequest>,
    text_tx: crossbeam_channel::Sender<InferenceOutput>,
) {
    use voxctrl_inference::{finalize, remote_status};

    let result = match res {
        Ok(res) => {
            remote_status::set_online();
            res
        }
        Err(e) => {
            remote_status::set_offline(voxctrl_inference::remote_openai::failure_reason(&e));
            let action = remote_failure_action(&state.config.lock().await.data);
            match action {
                RemoteFailure::UseFallback => {
                    // The whole recording is still in `audio`, so nothing the
                    // user said is lost: the fallback engine transcribes it
                    // and the result is delivered as any local dictation is.
                    tracing::warn!("Remote speech engine failed ({e:#}); transcribing with the fallback engine");
                    let cfg = state.config.lock().await.data.clone();
                    send_final(cfg, &inference_tx, ctx.request(audio, false, session_id), None);
                }
                RemoteFailure::Report => {
                    let e = e.context(
                        "The speech server could not be used, and no fallback engine is set (Settings → Engine)",
                    );
                    let _ = text_tx.send(InferenceOutput::failed(
                        ctx.target_id,
                        Some(ctx.binding_id),
                        &e,
                        false,
                        session_id,
                    ));
                }
            }
            return;
        }
    };
    let RecordingContext { target_id, binding_id, processing, binding } = ctx;

    let app_cfg = state.config.lock().await.data.clone();

    // ── Noise Gate (VAD) ──────────────────────────────────────────────────
    let rms = finalize::rms(&audio);
    let rms_threshold = finalize::noise_gate_threshold(app_cfg.audio.vad_threshold);
    if rms < rms_threshold {
        tracing::info!(
            "Remote audio skipped by noise gate: RMS is {rms:.5} (threshold is {rms_threshold:.5}, vad_threshold={:.2})",
            app_cfg.audio.vad_threshold
        );
        let _ = text_tx.send(InferenceOutput {
            inference_ms: result.inference_ms,
            language: result.language,
            ..InferenceOutput::empty(target_id, Some(binding_id), false, session_id)
        });
        return;
    }

    let mut processed = finalize::post_process(&result.text, rms, &processing, &app_cfg);

    // ── Hotkey-Specific OpenAI Post-Processing ────────────────────────────
    if !processed.is_empty() {
        if let Some(client) = finalize::binding_llm_client(binding.as_ref(), &app_cfg) {
            processed = client.process(&processed).await;
        }
    }

    let _ = text_tx.send(InferenceOutput {
        text: processed,
        target_id,
        binding_id: Some(binding_id),
        raw_text: result.text,
        inference_ms: result.inference_ms,
        language: result.language,
        error: None,
        is_interim: false,
        // The recording's own id, as a local final pass carries: the overlay
        // matches it to replace this recording's live text with the final
        // transcript, and per-app cleanup styling looks the focused app up by it.
        session_id,
        island: None,
    });
}

/// Hand a finished recording to the local engine, with only the user's voice
/// left in it when voice isolation is on (`crate::voice_isolation`).
///
/// A recording made for a local engine was isolated while it was recorded
/// (`isolating`), so only its last moment is left. One that was not (the
/// fallback engine taking over from the server) is isolated whole, which
/// takes a moment: about a third of its length on one CPU core, much less on
/// a GPU. Either runs on a thread of its own: the audio thread goes straight
/// back to listening for the next recording.
/// Live-text passes are not isolated here; with the speech server, the
/// server isolates those too.
fn send_final(
    cfg: voxctrl_config::AppConfig,
    inference_tx: &crossbeam_channel::Sender<voxctrl_inference::InferenceRequest>,
    mut req: voxctrl_inference::InferenceRequest,
    isolating: Option<crate::voice_isolation::WhileRecording>,
) {
    if isolating.is_none() && !crate::voice_isolation::applies_locally(&cfg) {
        let _ = inference_tx.send(req);
        return;
    }
    let tx = inference_tx.clone();
    std::thread::spawn(move || {
        let audio = std::mem::take(&mut req.audio);
        req.audio = match isolating {
            // Isolated while it was recorded: only its last moment is left.
            Some(isolating) => isolating.end(&cfg, audio),
            None => crate::voice_isolation::isolate_for_local(&cfg, audio),
        };
        let _ = tx.send(req);
    });
}

/// Who a recording is for, captured once when it starts: where it goes, which
/// hotkey started it, and the settings those imply for finishing it. Taken
/// from the in-memory caches, so no config file is read per recording.
#[derive(Clone, Default)]
struct RecordingContext {
    target_id: String,
    binding_id: String,
    /// The primary target's post-processing overrides.
    processing: voxctrl_routing::TargetProcessingConfig,
    /// The saved binding behind `binding_id`, if any.
    binding: Option<voxctrl_routing::HotkeyBinding>,
}

impl RecordingContext {
    /// Snapshot the active target and hotkey. Blocking: pipeline threads only.
    fn capture(state: &AppState) -> Self {
        let target_id = state.active_target.blocking_lock().clone();
        let binding_id = state.active_binding_id.blocking_lock().clone();
        Self {
            processing: voxctrl_inference::finalize::target_processing(&target_id, &state.targets.blocking_lock()),
            binding: state.binding(&binding_id),
            target_id,
            binding_id,
        }
    }

    fn request(&self, audio: Vec<f32>, is_interim: bool, session_id: u64) -> voxctrl_inference::InferenceRequest {
        voxctrl_inference::InferenceRequest {
            audio,
            target_id: self.target_id.clone(),
            binding_id: Some(self.binding_id.clone()),
            is_interim,
            session_id,
            processing: self.processing.clone(),
            binding: self.binding.clone(),
            island: None,
            reply: None,
        }
    }

    /// A hands-free island (`crate::hands_free`): transcribed on the device
    /// only, to hear whether it said the end phrase.
    fn island_request(&self, audio: Vec<f32>, id: u64, session_id: u64) -> voxctrl_inference::InferenceRequest {
        voxctrl_inference::InferenceRequest { island: Some(id), ..self.request(audio, false, session_id) }
    }
}

/// Open the connection a dictation streams to the server over, for the
/// recording (or hands-free part) `session_id`.
fn start_remote_dictation(
    cfg: &voxctrl_config::AppConfig,
    realtime: bool,
    live_text_enabled: bool,
    session_id: u64,
    rt_handle: &tokio::runtime::Handle,
) -> RemoteDictation {
    let prompt =
        Some(voxctrl_inference::finalize::initial_prompt(&cfg.features.custom_vocabulary, &cfg.features.snippets));
    if realtime {
        let on_live: Option<voxctrl_inference::remote_realtime::LiveCallback> = live_text_enabled.then(|| {
            let cb: voxctrl_inference::remote_realtime::LiveCallback =
                Arc::new(move |live: voxctrl_inference::RealtimeLiveText| {
                    let view = crate::live_text::LiveView { committed: live.committed, tentative: live.tentative };
                    emit_live_transcript(session_id, &view, false);
                });
            cb
        });
        RemoteDictation::Realtime(voxctrl_inference::RealtimeSession::start(
            cfg.engine.remote_openai.clone(),
            prompt,
            on_live,
            rt_handle,
        ))
    } else {
        RemoteDictation::Http(voxctrl_inference::RemoteStreamingSession::start(
            cfg.engine.remote_openai.clone(),
            prompt,
            rt_handle,
        ))
    }
}

/// Send a finished recording, or a hands-free part, to be transcribed where
/// dictation goes: the server it was streamed to, or the local engine.
#[allow(clippy::too_many_arguments)]
fn dispatch_final(
    state: &Arc<AppState>,
    remote: Option<RemoteDictation>,
    audio: Vec<f32>,
    ctx: &RecordingContext,
    session_id: u64,
    inference_tx: &crossbeam_channel::Sender<voxctrl_inference::InferenceRequest>,
    text_tx: &crossbeam_channel::Sender<InferenceOutput>,
    rt_handle: &tokio::runtime::Handle,
    mark_processing: bool,
    isolating: Option<crate::voice_isolation::WhileRecording>,
) {
    if audio.is_empty() {
        return;
    }
    if mark_processing {
        state.set_processing(true);
    }
    match remote {
        Some(session) => {
            let state_clone = state.clone();
            let text_tx_clone = text_tx.clone();
            let inference_tx_clone = inference_tx.clone();
            let ctx = ctx.clone();
            rt_handle.spawn(async move {
                let res = session.finish().await;
                process_remote_transcription(
                    res,
                    audio,
                    ctx,
                    session_id,
                    state_clone,
                    inference_tx_clone,
                    text_tx_clone,
                )
                .await;
            });
        }
        None => {
            let cfg = state.config.blocking_lock().data.clone();
            send_final(cfg, inference_tx, ctx.request(audio, false, session_id), isolating);
        }
    }
}

/// Without live text, interim passes only feed early command detection, and
/// only the opening of a recording is transcribed: the trigger and the target
/// name come first ("Hey Vox, add this to my notes"), and capping the window
/// keeps each pass short, so the final transcription never waits long behind
/// one and long dictations don't keep the model busy the whole time.
/// (With live text, `live_text.rs` decides what each pass covers.)
const INTERIM_MAX_SAMPLES: usize = 6 * 16_000;

/// Whether the current speech engine can produce live text mid-recording,
/// right now. The overlays read this (as `live_text_capable` in the status)
/// to decide whether to make room for live text at all, so when it is false
/// they show their plain layout rather than an empty text area.
///
/// With a remote engine the answer follows the server: see
/// [`live_text_capable_with`]. `remote_monitor` refreshes the status flag
/// whenever the server is lost or comes back.
pub fn live_text_capable(cfg: &voxctrl_config::AppConfig) -> bool {
    live_text_capable_with(cfg, voxctrl_inference::remote_status::is_offline())
}

/// [`live_text_capable`] for a given state of the remote server.
///
/// - A local engine can, unless it is a heavy Whisper model running without a
///   GPU: each pass would take longer than the speech it transcribes.
/// - A remote engine can while its server answers: live passes are sent there.
/// - With the server unreachable, live passes fall to the fallback engine, so
///   the answer is the fallback's — and with no fallback there is nothing to
///   run them on.
pub fn live_text_capable_with(cfg: &voxctrl_config::AppConfig, server_offline: bool) -> bool {
    use voxctrl_config::BackendChoice;
    let engine = match cfg.engine.backend {
        BackendChoice::RemoteOpenAi if !server_offline => return true,
        BackendChoice::RemoteOpenAi => match cfg.engine.remote_openai.fallback.backend() {
            Some(fallback) => fallback,
            None => return false,
        },
        ref local => local.clone(),
    };
    let heavy_model = engine == BackendChoice::WhisperCpp
        && voxctrl_inference::whisper_gpu_backend().is_none()
        && (cfg.engine.whisper_cpp.model_size.starts_with("medium")
            || cfg.engine.whisper_cpp.model_size.starts_with("large"));
    !heavy_model
}

/// Whether the overlay should get live text this recording: the user wants
/// it, the engine can make it, and the overlay style shows it (any built-in
/// style, or a custom overlay with a live-text element).
fn live_text_for(cfg: &voxctrl_config::AppConfig) -> bool {
    cfg.ui.show_overlay
        && cfg.ui.show_live_text
        && cfg.ui.overlay_style != "none"
        && live_text_capable(cfg)
        && crate::commands::overlay_has_live_text(&cfg.ui.overlay_style)
}

pub fn spawn_audio_coordinator(
    state_for_audio: Arc<AppState>,
    audio_rx: crossbeam_channel::Receiver<voxctrl_audio::AudioChunk>,
    inference_tx: crossbeam_channel::Sender<voxctrl_inference::InferenceRequest>,
    text_tx: crossbeam_channel::Sender<voxctrl_inference::InferenceOutput>,
    rt_handle: tokio::runtime::Handle,
) {
    std::thread::spawn(move || {
        let mut accumulated_audio = Vec::<f32>::new();
        let mut was_recording = false;
        let mut ctx = RecordingContext::default();
        let mut remote_session: Option<RemoteDictation> = None;
        // A recording for a local engine, isolated while it is made.
        let mut isolating: Option<crate::voice_isolation::WhileRecording> = None;
        let mut is_remote_backend = false;
        let mut interim_enabled = false;
        let mut live_text_enabled = false;
        let mut session_id: u64 = 0;
        let mut last_interim_sample_count: usize = 0;
        let mut last_interim_instant = std::time::Instant::now();
        // The most samples one recording may hold (`audio.max_recording_secs`).
        let mut recording_limit: Option<usize> = None;
        // Hands-free mode (`crate::hands_free`): set for a recording that
        // keeps listening after "send".
        let mut hands_free: Option<crate::hands_free::Recording> = None;
        // Its echo canceller, once it is in a conversation with the agent
        // (`crate::echo_cancel`), and whether the settings want one.
        let mut echo = crate::echo_cancel::Session::Off;
        let mut echo_wanted = false;
        let mut realtime = false;
        let mut live_text_enabled_for_parts = false;

        while let Ok(chunk) = audio_rx.recv() {
            let mut is_recording = state_for_audio.is_recording();

            // A recording for notes has the microphone to itself. A dictation
            // that ended just before it is still finished below first.
            if !was_recording {
                let (taken, ended) = state_for_audio.notes.take(&chunk);
                if let Some(why) = ended {
                    state_for_audio.end_recording_from_audio_thread();
                    voxctrl_inject::show_notification("VoxCtrl notes", why);
                }
                if taken {
                    continue;
                }
            }

            if is_recording {
                if !was_recording {
                    accumulated_audio.clear();
                    ctx = RecordingContext::capture(&state_for_audio);
                    was_recording = true;
                    session_id = session_id.wrapping_add(1);
                    last_interim_sample_count = 0;
                    last_interim_instant = std::time::Instant::now();
                    state_for_audio.set_interim_in_flight(false);

                    let cfg = state_for_audio.config.blocking_lock().data.clone();
                    recording_limit = cfg.audio.max_recording_samples();
                    // Early command detection only pays off when a command
                    // could match (some non-router target exists) and the
                    // local model is fast enough to transcribe mid-recording.
                    let has_command_targets = state_for_audio
                        .targets
                        .blocking_lock()
                        .iter()
                        .any(|t| t.delivery != voxctrl_routing::DeliveryType::Command);
                    let commands_enabled =
                        cfg.features.early_command_detection && live_text_capable(&cfg) && has_command_targets;
                    // Live text is only worth its transcription cost while an
                    // overlay that shows it is on screen.
                    live_text_enabled = live_text_for(&cfg);
                    state_for_audio.live_text_wanted.store(live_text_enabled, std::sync::atomic::Ordering::SeqCst);
                    *state_for_audio.live_session.lock().unwrap_or_else(|e| e.into_inner()) =
                        crate::live_text::LiveSession::new(session_id);
                    // Per-app cleanup styling: note which app this dictation is
                    // going into, now, while it still has focus. Only when there
                    // are rules to match, so nobody else pays for the lookup.
                    *state_for_audio.focused_app.lock().unwrap_or_else(|e| e.into_inner()) = (session_id, None);
                    if !cfg.engine.s1_mini.app_styles.is_empty() {
                        let focused = state_for_audio.focused_app.clone();
                        let sid = session_id;
                        rt_handle.spawn(async move {
                            let app = voxctrl_inject::focused_app().await;
                            let mut slot = focused.lock().unwrap_or_else(|e| e.into_inner());
                            if slot.0 == sid {
                                slot.1 = app;
                            }
                        });
                    }
                    let server_offline = voxctrl_inference::remote_status::is_offline();
                    // Over the realtime protocol the server writes the live
                    // text itself, and early command detection is off (it
                    // would need interim passes): see docs/realtime-engine.md.
                    realtime = realtime_for(&cfg, server_offline);
                    live_text_enabled_for_parts = live_text_enabled;
                    hands_free =
                        crate::hands_free::applies(&cfg, ctx.binding.as_ref(), state_for_audio.is_mcp_recording())
                            .then(|| {
                                crate::hands_free::Recording::start(&state_for_audio.hands_free, &cfg, session_id)
                            });
                    if hands_free.is_some() {
                        tracing::info!("Hands-free recording: a lone \"send\" delivers what was said so far");
                    }
                    echo = crate::echo_cancel::Session::Off;
                    echo_wanted = cfg.features.hands_free_echo_cancel;
                    let commands_enabled = commands_enabled && !realtime;
                    interim_enabled = !realtime && (commands_enabled || live_text_enabled);
                    state_for_audio.interim_for_commands.store(commands_enabled, std::sync::atomic::Ordering::SeqCst);
                    if cfg.engine.backend == voxctrl_config::BackendChoice::RemoteOpenAi
                        && !skip_server_for(&cfg, server_offline)
                    {
                        is_remote_backend = true;
                        remote_session =
                            Some(start_remote_dictation(&cfg, realtime, live_text_enabled, session_id, &rt_handle));
                    } else {
                        is_remote_backend = false;
                        remote_session = None;
                    }
                    isolating =
                        if is_remote_backend { None } else { crate::voice_isolation::begin_while_recording(&cfg) };
                }

                // In a hands-free conversation the agent's reply must not be
                // heard as the person: the echo-cancelled microphone replaces
                // the chunk once the canceller runs, and without one the
                // microphone is silent while the reply plays.
                let mut chunk = chunk;
                let mut echo_cancelled = false;
                if hands_free.as_ref().is_some_and(|hf| hf.in_conversation(&state_for_audio.hands_free)) {
                    if echo_wanted {
                        echo.start();
                    }
                    (chunk, echo_cancelled) = echo.audio(chunk);
                    if !echo_cancelled && state_for_audio.is_speaking() {
                        chunk.iter_mut().for_each(|s| *s = 0.0);
                    }
                }
                if let Some(ref session) = remote_session {
                    session.send_chunk(chunk.clone());
                }
                if let Some(isolating) = isolating.as_mut() {
                    isolating.push(&chunk);
                }
                let chunk_from = accumulated_audio.len();
                accumulated_audio.extend(chunk);

                // Hands-free: find the island after a pause, have it heard on
                // the device, and cut the part when "send" ended it.
                let mut cut_now = None;
                if let Some(hf) = hands_free.as_mut() {
                    let steps = hf.push(
                        &state_for_audio.hands_free,
                        &accumulated_audio,
                        chunk_from,
                        state_for_audio.is_speaking(),
                        echo_cancelled,
                        session_id,
                    );
                    for step in steps {
                        match step {
                            crate::hands_free::Step::Island { id, range } => {
                                let audio = accumulated_audio[range].to_vec();
                                let _ = inference_tx.send(ctx.island_request(audio, id, session_id));
                            }
                            crate::hands_free::Step::Cut(ending) => cut_now = Some(ending),
                            crate::hands_free::Step::Interrupt => {
                                tracing::info!("Hands-free: spoken over the agent's reply; stopping it");
                                let state = state_for_audio.clone();
                                rt_handle.spawn(async move { crate::agent::interrupt(&state).await });
                            }
                            crate::hands_free::Step::Stop => {
                                tracing::info!("Hands-free recording stopped: no speech for the idle time");
                                state_for_audio.end_recording_from_audio_thread();
                                is_recording = false;
                            }
                        }
                    }
                }
                if let (Some(ending), true) = (cut_now, is_recording) {
                    if let Some(hf) = hands_free.as_mut() {
                        // This part is done: stop its live passes, send it
                        // where dictation goes, and carry on with a new part
                        // under a new session id, so everything keyed on it
                        // (live text, the early-command pill, the focused
                        // app, interim cancelling) starts afresh.
                        voxctrl_inference::cancel_interim_passes(session_id);
                        let audio = std::mem::take(&mut accumulated_audio);
                        // Its live text stays on screen in front of the next part's.
                        let shown = {
                            let live = state_for_audio.live_session.lock().unwrap_or_else(|e| e.into_inner());
                            if live.session_id == session_id {
                                live.view().full_text()
                            } else {
                                String::new()
                            }
                        };
                        hf.cut(&state_for_audio.hands_free, session_id, audio.len(), ending, shown);
                        dispatch_final(
                            &state_for_audio,
                            remote_session.take(),
                            audio,
                            &ctx,
                            session_id,
                            &inference_tx,
                            &text_tx,
                            &rt_handle,
                            false,
                            isolating.take(),
                        );
                        session_id = session_id.wrapping_add(1);
                        last_interim_sample_count = 0;
                        last_interim_instant = std::time::Instant::now();
                        state_for_audio.set_interim_in_flight(false);
                        *state_for_audio.live_session.lock().unwrap_or_else(|e| e.into_inner()) =
                            crate::live_text::LiveSession::new(session_id);
                        {
                            let mut slot = state_for_audio.focused_app.lock().unwrap_or_else(|e| e.into_inner());
                            slot.0 = session_id;
                        }
                        if !is_remote_backend {
                            let cfg = state_for_audio.config.blocking_lock().data.clone();
                            isolating = crate::voice_isolation::begin_while_recording(&cfg);
                        }
                        if is_remote_backend {
                            let cfg = state_for_audio.config.blocking_lock().data.clone();
                            remote_session = Some(start_remote_dictation(
                                &cfg,
                                realtime,
                                live_text_enabled_for_parts,
                                session_id,
                                &rt_handle,
                            ));
                        }
                    }
                }

                // Mid-recording passes: live text for the overlay and/or early
                // detection of a voice command while the user is still talking.
                let total = accumulated_audio.len();
                if interim_enabled
                    && crate::live_text::pass_due(
                        total,
                        last_interim_sample_count,
                        last_interim_instant.elapsed().as_millis(),
                        crate::live_text::pass_interval_ms_for(
                            is_remote_backend && !voxctrl_inference::remote_status::is_offline(),
                            state_for_audio.last_interim_ms.load(std::sync::atomic::Ordering::Relaxed),
                        ),
                        state_for_audio.is_interim_in_flight(),
                    )
                {
                    // Live text transcribes the uncommitted tail (or commits a
                    // piece of it); command detection alone reads the opening.
                    let range = if live_text_enabled {
                        let mut live = state_for_audio.live_session.lock().unwrap_or_else(|e| e.into_inner());
                        live.start_pass(&accumulated_audio).0
                    } else {
                        0..total.min(INTERIM_MAX_SAMPLES)
                    };
                    // Command detection has read everything it needs once the
                    // opening is covered; without live text, stop there.
                    if live_text_enabled || range.end > last_interim_sample_count.min(INTERIM_MAX_SAMPLES) {
                        state_for_audio.set_interim_in_flight(true);
                        last_interim_sample_count = total;
                        last_interim_instant = std::time::Instant::now();
                        state_for_audio.interim_from_start.store(range.start == 0, std::sync::atomic::Ordering::SeqCst);
                        let _ = inference_tx.send(ctx.request(accumulated_audio[range].to_vec(), true, session_id));
                    }
                }

                // A recording nobody stops (a toggle pressed once and
                // forgotten, a recording started over D-Bus) would otherwise
                // grow until memory ran out. At the limit it ends as if the
                // shortcut had been released: what was said is transcribed
                // below, in this same pass.
                if recording_limit.is_some_and(|limit| accumulated_audio.len() >= limit) {
                    let minutes = accumulated_audio.len() / 16_000 / 60;
                    tracing::warn!("Recording stopped at its limit of {minutes} min (audio.max_recording_secs)");
                    voxctrl_inject::show_notification("VoxCtrl", &recording_limit_notice(accumulated_audio.len()));
                    state_for_audio.end_recording_from_audio_thread();
                    is_recording = false;
                }
            }
            if !is_recording && was_recording {
                // The key is up: live text and early command detection
                // have nothing left to do, and a pass still running would
                // make the final one below wait for it. Stop them first.
                // The overlay keeps the words it already shows until the
                // final transcript replaces them, as before.
                voxctrl_inference::cancel_interim_passes(session_id);
                // Hands-free: what is left is the last part, delivered with
                // any carried text without needing "send". With nothing left
                // to transcribe, an empty result still has to reach the
                // delivery thread to let the carried text go.
                echo = crate::echo_cancel::Session::Off;
                if let Some(mut hf) = hands_free.take() {
                    hf.finish(&state_for_audio.hands_free, session_id);
                    let sends_nothing = accumulated_audio.is_empty() || (is_remote_backend && remote_session.is_none());
                    if sends_nothing {
                        let _ = text_tx.send(InferenceOutput::empty(
                            ctx.target_id.clone(),
                            Some(ctx.binding_id.clone()),
                            false,
                            session_id,
                        ));
                    }
                }
                let audio = std::mem::take(&mut accumulated_audio);
                // A remote dictation whose stream is gone has nothing to send
                // (as before: its audio was only ever for that stream).
                if !is_remote_backend || remote_session.is_some() {
                    dispatch_final(
                        &state_for_audio,
                        remote_session.take(),
                        audio,
                        &ctx,
                        session_id,
                        &inference_tx,
                        &text_tx,
                        &rt_handle,
                        true,
                        isolating.take(),
                    );
                }
                isolating = None;
                was_recording = false;
            }
        }
    });
}

/// What the user is told when a recording of `samples` 16 kHz samples was
/// ended by `audio.max_recording_secs`.
pub(crate) fn recording_limit_notice(samples: usize) -> String {
    let secs = samples / 16_000;
    let length = if secs >= 120 { format!("{} minutes", secs / 60) } else { format!("{secs} seconds") };
    format!(
        "Recording stopped at its {length} limit. What you said is being transcribed. \
         The limit is Settings → Audio → Longest recording."
    )
}

fn live_text_wanted_now(state: &AppState) -> bool {
    state.live_text_wanted.load(std::sync::atomic::Ordering::SeqCst)
}

/// Push the live transcript to the overlay: committed words, tentative ones,
/// and the whole text for overlays written before the split existed. `final`
/// marks the finished transcript replacing the live guess.
fn emit_live_transcript(session_id: u64, view: &crate::live_text::LiveView, is_final: bool) {
    if let Some(app) = crate::window::get_app_handle() {
        let _ = app.emit(
            "live-transcript",
            serde_json::json!({
                "session_id": session_id,
                "committed": view.committed,
                "tentative": view.tentative,
                "text": view.full_text(),
                "final": is_final,
            }),
        );
    }
}

pub fn spawn_text_delivery_worker(
    state: Arc<AppState>,
    text_rx: crossbeam_channel::Receiver<voxctrl_inference::InferenceOutput>,
    rt_handle: tokio::runtime::Handle,
) {
    std::thread::spawn(move || {
        // (session, target) already announced from an interim pass, so the
        // overlay and TTS preload fire once per command, not once per pass.
        let mut announced: Option<(u64, String)> = None;
        // Hands-free parts in order, and only what "send" ends let through.
        let mut hands_free = crate::hands_free::Deliveries::default();

        while let Ok(output) = text_rx.recv() {
            // Text a pause ended outside a conversation goes on now if it is
            // for the agent ("Hey Carl, …", the reply window, talking straight
            // to it); dictation waits for "send".
            let for_agent = |target_id: &str, text: &str| {
                let agent_cfg = rt_handle.block_on(async { state.config.lock().await.data.agent.clone() });
                let targets = state.targets.blocking_lock().clone();
                is_vox_ai_chat(&targets, target_id)
                    || voxctrl_routing::after_wake_word(text, &state.agent.wake_words(&agent_cfg)).is_some()
                    || state.agent.intercept(&agent_cfg, false, text, &targets, false).is_some()
            };
            let routed = hands_free.route(&state.hands_free, output, &for_agent);
            // An earlier hands-free part was carried or delivered: the overlay
            // shows the live text again with the earlier parts as they are now.
            if let Some(session) = state.hands_free.take_screen_change() {
                if live_text_wanted_now(&state) {
                    let live = state.live_session.lock().unwrap_or_else(|e| e.into_inner());
                    if live.session_id == session && state.is_recording() {
                        let view = state.hands_free.on_screen(session, live.view());
                        emit_live_transcript(session, &view, false);
                    }
                }
            }
            for output in routed {
                // A part of a hands-free recording, maybe in a conversation
                // with the agent (`crate::hands_free`).
                let handed = hands_free.recording_of(output.session_id);
                if output.is_interim {
                    state.set_interim_in_flight(false);
                    // A pass that finished after its recording ended (an engine
                    // that cannot stop part-way, or one that was nearly done) is
                    // stale: the final transcript is on its way.
                    if voxctrl_inference::interim_cancelled(output.session_id) {
                        if live_text_wanted_now(&state) {
                            let mut live = state.live_session.lock().unwrap_or_else(|e| e.into_inner());
                            if live.session_id == output.session_id {
                                live.abandon_pass();
                            }
                        }
                        continue;
                    }
                    state.last_interim_ms.store(output.inference_ms, std::sync::atomic::Ordering::Relaxed);
                    // Live text: fold this pass into the session's committed and
                    // tentative words. An empty result still counts (a commit
                    // pass over a pause moves the tail on); a failed one doesn't.
                    if live_text_wanted_now(&state) {
                        let mut live = state.live_session.lock().unwrap_or_else(|e| e.into_inner());
                        if live.session_id == output.session_id {
                            if output.error.is_some() {
                                live.abandon_pass();
                            } else {
                                let view = live.finish_pass(output.text.trim()).clone();
                                let view = state.hands_free.on_screen(output.session_id, &view);
                                emit_live_transcript(output.session_id, &view, false);
                            }
                        }
                    }
                    if output.error.is_some() || output.text.trim().is_empty() {
                        continue;
                    }
                    // Early command detection: surface the command overlay and
                    // start loading the TTS model while the user is still talking.
                    // This is only a head start — routing is decided solely by the
                    // final transcript below, which must carry the trigger itself.
                    let commands = state.interim_for_commands.load(std::sync::atomic::Ordering::SeqCst)
                        && state.interim_from_start.load(std::sync::atomic::Ordering::SeqCst);
                    if !commands {
                        continue;
                    }
                    let targets = state.targets.blocking_lock().clone();
                    if let Some(parsed) = voxctrl_routing::targets::parse_voice_command(&output.text, &targets) {
                        let key = (output.session_id, parsed.matched_target_id);
                        if announced.as_ref() != Some(&key) {
                            let matched_target = targets.iter().find(|t| t.id == key.1);
                            let matched_label = voxctrl_routing::targets_display_label(&key.1, &targets);
                            tracing::info!(
                                "Early command detected during speech: '{matched_label}' (target: {})",
                                key.1
                            );
                            voxctrl_routing::targets::notify_command_trigger(&matched_label, &parsed.payload);

                            let leads_to_speech = matched_target.is_some_and(|t| {
                                matches!(
                                    t.delivery,
                                    voxctrl_routing::DeliveryType::Speak | voxctrl_routing::DeliveryType::Answer
                                ) || t.response_pipe.as_deref().is_some_and(|p| !p.trim().is_empty())
                            });
                            if leads_to_speech {
                                let state_c = state.clone();
                                rt_handle.spawn(async move { state_c.preload_tts().await });
                            }
                            announced = Some(key);
                        }
                    }
                    continue;
                }

                // A final transcript ends its own recording's live passes (one
                // may have been dropped from the queue to make way for it). It
                // says nothing about a later recording's: a server's answer to
                // the previous dictation can arrive after the next one has begun,
                // and clearing the flag then let a second live pass start while
                // the first was still out, so the two results were taken for each
                // other's audio and the overlay showed words twice.
                let recording_now = state.live_session.lock().unwrap_or_else(|e| e.into_inner()).session_id;
                if recording_now <= output.session_id {
                    state.set_interim_in_flight(false);
                }
                state.set_processing(false);

                // The final transcript replaces the live guess in the overlay,
                // committed in full, before it goes away.
                if live_text_wanted_now(&state) && output.error.is_none() {
                    let mut live = state.live_session.lock().unwrap_or_else(|e| e.into_inner());
                    if live.session_id == output.session_id {
                        live.abandon_pass();
                        let view = crate::live_text::LiveView {
                            committed: output.text.trim().to_string(),
                            tentative: String::new(),
                        };
                        emit_live_transcript(output.session_id, &view, true);
                    }
                }

                // A command announced from an interim pass stands only if the
                // final transcript confirms it; otherwise take its overlay down.
                let announced_early = announced.take().is_some_and(|(session, _)| session == output.session_id);
                let withdraw_early_command = || {
                    if announced_early {
                        voxctrl_routing::targets::notify_command_withdrawn();
                    }
                };

                if let Some(ref err) = output.error {
                    withdraw_early_command();
                    // Always surface transcription failures — without this a
                    // fresh install with no Whisper model records audio and
                    // then silently drops it, which reads as "hotkeys broken".
                    tracing::error!("Transcription failed: {err}");
                    voxctrl_inject::show_notification("VoxCtrl — transcription failed", err);
                    continue;
                }
                if output.text.trim().is_empty() {
                    withdraw_early_command();
                    continue;
                }

                // ── S1-mini & Command Processing ──────────────────────────────────
                // Command resolution runs first to prevent S1-mini from altering the
                // trigger word or command syntax. If a command matches, the remaining
                // text (payload) is cleaned by S1-mini before delivery to the matched target.
                // If dictation starts with the trigger word but does not match a command
                // (e.g. "VoxCtrl is a great app."), the full sentence including the
                // trigger word is retained as the result text and cleaned by S1-mini.
                // The app this dictation went into, if it was looked up for it.
                let focused_app = {
                    let slot = state.focused_app.lock().unwrap_or_else(|e| e.into_inner());
                    (slot.0 == output.session_id).then(|| slot.1.clone()).flatten()
                };
                let (global_s1_mini_enabled, s1_mini_styling, s1_mini_gpu, show_notif, cleanup_server) = {
                    let cfg_lock = state.config.blocking_lock();
                    let cleanup_server = cfg_lock.data.engine.server_cleanup().cloned();
                    let s1 = &cfg_lock.data.engine.s1_mini;
                    let styling = s1.styling_for(focused_app.as_deref()).to_string();
                    if styling != s1.styling {
                        tracing::info!(
                            "Cleanup styling '{styling}' for app '{}'",
                            focused_app.as_deref().unwrap_or_default()
                        );
                    }
                    (s1.enabled, styling, s1.gpu, cfg_lock.data.ui.show_notification, cleanup_server)
                };

                let s1_mini_enabled = output
                    .binding_id
                    .as_deref()
                    .and_then(|bid| state.binding(bid))
                    .and_then(|b| b.s1_mini_enabled)
                    .unwrap_or(global_s1_mini_enabled);

                // The in-memory cache `save_targets` keeps current — the same set
                // the router delivers to, so a matched target is always deliverable.
                let targets = state.targets.blocking_lock().clone();
                // A dictation meant for the AI agent ("Hey Carl, …", a reply
                // inside the reply window, a yes or no to an approval) goes to it
                // and nowhere else: it is never typed. "Hey Carl, notes, …" names
                // a target and is left for the match below.
                let agent_cfg = rt_handle.block_on(async { state.config.lock().await.data.agent.clone() });
                let conversing = handed.is_some_and(|h| state.hands_free.in_conversation(h.recording));
                // A hands-free recording bound to a Vox AI chat target ("Chat
                // with Carl") talks to the agent from its first part, so it
                // becomes a conversation as "Hey Carl, …" would.
                let to_agent = handed.is_some() && is_vox_ai_chat(&targets, &output.target_id);
                let action = if conversing {
                    state.agent.conversation_turn(&agent_cfg, state.is_speaking(), &output.text, &targets)
                } else {
                    state.agent.intercept(&agent_cfg, state.is_speaking(), &output.text, &targets, to_agent)
                };
                if let Some(h) = handed {
                    if h.last {
                        state.hands_free.end_conversation(h.recording);
                    }
                }
                // "Write …" (said to the agent): the rest is typed as a
                // dictation, exactly as said, and never reaches the agent.
                // One of the user's own commands, said without the wake phrase in
                // the middle of talking to the agent, runs as it would with it.
                let (action, written, named) = match action {
                    Some(crate::agent::Action::Write { text }) => (None, Some(text), None),
                    Some(crate::agent::Action::Command { target_id, payload }) => {
                        let named = voxctrl_routing::VoiceCommandParseResult { matched_target_id: target_id, payload };
                        (None, None, Some(named))
                    }
                    other => (other, None, None),
                };
                if let Some(action) = action {
                    withdraw_early_command();
                    if let Some(h) = handed {
                        match &action {
                            // A turn for the agent from a hands-free recording:
                            // the rest of it is a conversation.
                            crate::agent::Action::Send { .. } if !h.last => {
                                state.hands_free.start_conversation(h.recording)
                            }
                            // "We're done": the conversation and its recording end.
                            crate::agent::Action::End if conversing && !h.last => {
                                state.hands_free.end_conversation(h.recording);
                                if state.is_recording() {
                                    tracing::info!("Hands-free: the conversation is over; stopping the recording");
                                    state.set_recording(false);
                                }
                            }
                            _ => {}
                        }
                    }
                    crate::agent::act(state.clone(), &rt_handle, action);
                    continue;
                }
                // An ordinary dictation takes a pinned reply off the overlay.
                state.agent.dismiss_pinned();

                // "Scratch that", on its own, bound for the focused window: the
                // last dictation comes back out. Anywhere else (a file, a chat)
                // there is nothing to take back, and it is text like any other.
                if written.is_none()
                    && named.is_none()
                    && voxctrl_commands::is_scratch_that(&output.text)
                    && types_into_window(&targets, &output.target_id)
                {
                    withdraw_early_command();
                    rt_handle.spawn(async {
                        let kept = match voxctrl_inject::scratch_last().await {
                            Ok(voxctrl_inject::Scratched::Removed) => {
                                tracing::info!("\"Scratch that\": the last dictation was removed");
                                return;
                            }
                            Ok(voxctrl_inject::Scratched::Kept(reason)) => reason,
                            Err(e) => {
                                tracing::warn!("\"Scratch that\" failed: {e:#}");
                                "VoxCtrl couldn't check the text before the cursor."
                            }
                        };
                        voxctrl_inject::show_notification("VoxCtrl: nothing was removed", kept);
                    });
                    continue;
                }

                // A command said by name alone ("Hey Vox, lock my screen").
                let mut runs_on_name = false;
                let (target_id, raw_text) = if let Some(text) = written {
                    withdraw_early_command();
                    (output.target_id.clone(), text)
                } else if let Some(parsed) =
                    named.or_else(|| voxctrl_routing::targets::parse_voice_command(&output.text, &targets))
                {
                    let matched_label = voxctrl_routing::targets_display_label(&parsed.matched_target_id, &targets);
                    if parsed.payload.trim().is_empty() && needs_words(&targets, &parsed.matched_target_id) {
                        withdraw_early_command();
                        voxctrl_inject::show_notification(
                            "VoxCtrl: nothing was sent",
                            &format!("Say what to send after “{matched_label}”."),
                        );
                        continue;
                    }
                    runs_on_name = parsed.payload.trim().is_empty();
                    voxctrl_routing::targets::notify_command_trigger(&matched_label, &parsed.payload);
                    (parsed.matched_target_id, parsed.payload)
                } else {
                    withdraw_early_command();
                    // Meant as a command, but it names none. It is still
                    // delivered as text, which shows nothing where there is no
                    // text field.
                    if let Some(notice) = voxctrl_routing::targets::unmatched_command_notice(&output.text, &targets) {
                        voxctrl_inject::show_notification("VoxCtrl: no command matches", &notice);
                    }
                    (output.target_id.clone(), output.text.clone())
                };

                // Text bound for a Speak target is read aloud verbatim: S1-mini
                // would add latency before the first word and may rewrite what
                // the user meant to have spoken.
                let is_speak_target =
                    targets.iter().any(|t| t.id == target_id && t.delivery == voxctrl_routing::DeliveryType::Speak);
                let transcript_after_release = state.ms_since_release();
                let cleanup_started = std::time::Instant::now();
                // A snippet said on its own is typed exactly as it was saved.
                let is_snippet =
                    state.config.blocking_lock().data.features.snippets.values().any(|saved| *saved == raw_text);
                let cleaned = !is_speak_target && !is_snippet && s1_mini_enabled && !raw_text.trim().is_empty();
                let text = match (cleaned, cleanup_server) {
                    (false, _) => raw_text,
                    (true, None) => {
                        voxctrl_inference::s1_mini::clean_dictation(&raw_text, &s1_mini_styling, None, s1_mini_gpu)
                    }
                    // Cleanup has been handed to the server. When the server
                    // can't do it the transcript goes out as it was said: this
                    // machine is not meant to load a cleanup model of its own.
                    (true, Some(server)) => {
                        if voxctrl_inference::remote_status::is_offline() {
                            tracing::info!("Server is unreachable: delivering this dictation without cleanup");
                            raw_text
                        } else {
                            match rt_handle.block_on(voxctrl_inference::remote_cleanup::clean_on_server(
                                &server,
                                &raw_text,
                                &s1_mini_styling,
                            )) {
                                Ok(cleaned_text) => cleaned_text,
                                Err(e) => {
                                    tracing::warn!(
                                        "Server cleanup failed ({e:#}); delivering the transcript as it was"
                                    );
                                    raw_text
                                }
                            }
                        }
                    }
                };
                // Where the wait between releasing the key and the text appearing
                // goes. Counts only, never the text. "Transcript ready" includes
                // any live-text pass the final one had to wait behind.
                tracing::info!(
                    transcript_ready_ms = ?transcript_after_release,
                    transcription_ms = output.inference_ms,
                    cleanup_ms = cleaned.then(|| cleanup_started.elapsed().as_millis()),
                    "dictation timing after key release"
                );

                if text.trim().is_empty() && !runs_on_name {
                    continue;
                }

                // Never the text itself: logs end up in the journal and in bug
                // reports, and dictation can be private.
                let words = text.split_whitespace().count() as u32;
                tracing::info!(
                    "Received transcription: {words} words for target '{}' (took {}ms)",
                    target_id,
                    output.inference_ms
                );
                state.increment_words(words);

                // Deliver text via the output target router.
                // Write last_text BEFORE launching deliveries so that MCP
                // transcribe_voice can detect the result without waiting for
                // potentially slow targets (webhooks, sockets, etc.).
                let router = state.router.clone();
                let state_lt = state.clone();
                let text_lt = text.clone();
                let text_to_deliver = text.clone();
                let target_to_deliver = target_id.clone();
                let targets_lt = targets.clone();
                rt_handle.spawn(async move {
                if !runs_on_name {
                    let mut lt = state_lt.last_text.lock().await;
                    *lt = text_lt;
                    state_lt
                        .last_text_version
                        .fetch_add(1, Ordering::SeqCst);
                }
                let target_ids: Vec<String> = target_to_deliver
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                for tid in target_ids {
                    let result = router.deliver_direct(&tid, &text_to_deliver).await;
                    if let Some(problem) = delivery_problem(&targets_lt, &tid, &result) {
                        voxctrl_inject::show_notification("VoxCtrl: a command didn't work", &problem);
                    }
                }
                tracing::info!(delivered_ms = ?state_lt.ms_since_release(), "dictation delivered after key release (includes putting the clipboard back, which happens after the paste)");
            });

                if !runs_on_name {
                    record_history(&state, &targets, &target_id, &text);
                }

                if show_notif && !runs_on_name {
                    voxctrl_inject::show_notification("VoxCtrl", &text);
                }
            }
        }
    });
}

/// Whether `id` is a target that does nothing until something is said after
/// its name.
fn needs_words(targets: &[voxctrl_routing::OutputTarget], id: &str) -> bool {
    targets.iter().find(|t| t.id == id).is_none_or(|t| t.words == voxctrl_routing::SpokenWords::Required)
}

/// What to tell the user about a delivery that failed. Typing into the
/// focused window is left out: a paste that fails is typed instead.
fn delivery_problem(
    targets: &[voxctrl_routing::OutputTarget],
    id: &str,
    result: &voxctrl_routing::DeliveryResult,
) -> Option<String> {
    use voxctrl_routing::DeliveryType::{Command, Inject};
    if result.success || targets.iter().any(|t| t.id == id && matches!(t.delivery, Command | Inject)) {
        return None;
    }
    let label = voxctrl_routing::targets_display_label(id, targets);
    Some(format!("{label}: {}", result.error.as_deref().unwrap_or("it gave no reason")))
}

/// Add a delivered dictation to the history, unless every target it went to
/// opted out ("Don't keep in history"). A dictation to several targets is
/// kept once, under all their names, if any of them allows it.
pub(crate) fn record_history(state: &AppState, targets: &[voxctrl_routing::OutputTarget], target_id: &str, text: &str) {
    let ids: Vec<&str> = target_id.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    let kept: Vec<&str> =
        ids.iter().copied().filter(|id| !targets.iter().any(|t| t.id == *id && t.skip_history)).collect();
    if kept.is_empty() {
        return;
    }
    let label =
        kept.iter().map(|id| voxctrl_routing::targets_display_label(id, targets)).collect::<Vec<_>>().join(", ");
    if state.history.record(&kept.join(","), &label, text).is_some() {
        if let Some(app) = crate::window::get_app_handle() {
            use tauri::Emitter;
            let _ = app.emit("history-changed", ());
        }
    }
}

pub fn spawn_hotkey_gesture_handler(state_for_gesture: Arc<AppState>, gesture_rx: voxctrl_hotkeys::GestureReceiver) {
    // Notices for the silent failure modes of a fresh install: dictating with
    // an unfinished setup, and recording with a mic stream that never delivers
    // audio. The setup notice repeats (throttled) rather than firing once —
    // a single toast at the very first keypress is easy to miss, and the user
    // will keep pressing the shortcut until something explains itself.
    //
    // They live out here so a restarted loop does not start nagging again.
    let last_setup_notice = Arc::new(Mutex::new(None::<std::time::Instant>));
    let mic_notice_shown = Arc::new(AtomicBool::new(false));
    let gesture_rx = Arc::new(Mutex::new(gesture_rx));

    // Supervised, because every shortcut in the app is delivered by this one
    // task: a panic anywhere inside it — in a notification, an injection, a
    // lock — would take every hotkey down with it for the rest of the session,
    // silently, with the app still running and apparently healthy. That is
    // indistinguishable from a desktop that stopped delivering shortcuts, and
    // it is the shape of "my keybind stopped working and a restart fixed it".
    tokio::spawn(async move {
        loop {
            let task = tokio::spawn(run_gesture_loop(
                state_for_gesture.clone(),
                gesture_rx.clone(),
                last_setup_notice.clone(),
                mic_notice_shown.clone(),
            ));
            match task.await {
                Ok(()) => {
                    tracing::warn!(
                        "Hotkey gesture loop ended: the listener's channel closed. No \
                         shortcut can fire until VoxCtrl is restarted."
                    );
                    return;
                }
                Err(e) if e.is_panic() => {
                    tracing::error!(
                        "Hotkey gesture loop panicked ({e}); restarting it so shortcuts \
                         keep working. Please report this with the backtrace above."
                    );
                }
                Err(e) => {
                    tracing::warn!("Hotkey gesture loop stopped: {e}");
                    return;
                }
            }
        }
    });
}

async fn run_gesture_loop(
    state_for_gesture: Arc<AppState>,
    gesture_rx: Arc<Mutex<voxctrl_hotkeys::GestureReceiver>>,
    last_setup_notice: Arc<Mutex<Option<std::time::Instant>>>,
    mic_notice_shown: Arc<AtomicBool>,
) {
    // Held for the life of the loop; a restart takes it back and carries on
    // with whatever the listener queued in between.
    let mut gesture_rx = gesture_rx.lock().await;
    while let Some(event) = gesture_rx.recv().await {
        // TTS stop key: fires on key-down (Start), not release.
        // Only stop the active Rodio sink — do NOT send None to the worker
        // channel (that would kill the thread and break all future TTS).
        if event.binding_id == voxctrl_routing::TTS_STOP_BINDING_ID {
            if event.kind == GestureKind::Start {
                // Through the handle's stop() (not the raw
                // stop_current_playback()) so the generation counter is bumped
                // too — otherwise a streaming engine like Pocket-TTS keeps
                // appending the frames it already had in flight and audio
                // resumes. `agent::interrupt` also silences the rest of an
                // agent reply, whose later sentences are still to be queued.
                tracing::info!("TTS stop key pressed: stopping playback");
                crate::agent::interrupt(&state_for_gesture).await;
            }
            continue;
        }

        // The notes shortcut: each press starts or stops the recording.
        if event.binding_id == voxctrl_routing::NOTES_BINDING_ID {
            if event.kind == GestureKind::Start && !state_for_gesture.is_hotkeys_inhibited() {
                crate::notes::toggle(&state_for_gesture).await;
            }
            continue;
        }

        match event.kind {
            GestureKind::Start => {
                // Drop gestures while the keybind recorder is open. The user
                // is pressing keys to configure a new binding — acting on them
                // would start an unwanted dictation session mid-setup.
                if state_for_gesture.is_hotkeys_inhibited() {
                    tracing::debug!("Hotkey '{}' gesture suppressed: keybind recorder is active", event.binding_id);
                    continue;
                }

                *state_for_gesture.active_target.lock().await = event.target_id.clone();
                *state_for_gesture.active_binding_label.lock().await = event.binding_label.clone();
                *state_for_gesture.active_binding_id.lock().await = event.binding_id.clone();
                state_for_gesture.begin_recording().await;

                // Earliest point at which we know speech is probably coming.
                // In the on-demand memory mode the model is not resident, so
                // start pulling it in now — the load runs while the user is
                // still talking instead of after they stop.
                let preload_state = state_for_gesture.clone();
                let preload_target = event.target_id.clone();
                tokio::spawn(async move {
                    preload_state.preload_tts_for_target(&preload_target).await;
                });

                // Same for the cleanup model, when this hotkey's dictation will
                // be cleaned: otherwise its first use loads it after the key
                // is released, and that load is what the user waits through.
                // Not when cleanup runs on the server: there is no local
                // model to have ready.
                let (s1_enabled_globally, s1_gpu, s1_local) = {
                    let cfg = state_for_gesture.config.lock().await;
                    let engine = &cfg.data.engine;
                    (engine.s1_mini.enabled, engine.s1_mini.gpu, engine.server_cleanup().is_none())
                };
                // The async lock: `AppState::binding` blocks, which this
                // runtime thread must not.
                let s1_enabled = state_for_gesture
                    .bindings
                    .lock()
                    .await
                    .iter()
                    .find(|b| !event.binding_id.is_empty() && b.id == event.binding_id)
                    .and_then(|b| b.s1_mini_enabled)
                    .unwrap_or(s1_enabled_globally);
                if s1_enabled && s1_local {
                    tokio::task::spawn_blocking(move || voxctrl_inference::s1_mini::preload(None, s1_gpu));
                }

                // The user just tried to dictate. If the install is not
                // finished, say so now — otherwise the shortcut records
                // audio that can never become text, which reads as
                // "VoxCtrl is broken" rather than "setup is incomplete".
                if let Some(msg) = setup_blocker(&state_for_gesture).await {
                    let now = std::time::Instant::now();
                    let stale = {
                        let last = last_setup_notice.lock().await;
                        last.map(|t: std::time::Instant| now.duration_since(t) > SETUP_NOTICE_INTERVAL).unwrap_or(true)
                    };
                    if stale {
                        *last_setup_notice.lock().await = Some(now);
                        voxctrl_inject::show_notification("VoxCtrl — setup unfinished", &msg);
                        show_setup_window();
                    }
                }

                // Warn if the microphone stream never comes up while the
                // user is recording (dead input device, audio stack issue).
                let st = state_for_gesture.clone();
                let mic_shown = mic_notice_shown.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    if st.is_recording() && !st.is_audio_ready() && !mic_shown.swap(true, Ordering::SeqCst) {
                        voxctrl_inject::show_notification(
                            "VoxCtrl",
                            "Recording is active but no microphone audio is arriving. Check the input device in Settings → Audio.",
                        );
                    }
                });
            }
            GestureKind::Stop => {
                state_for_gesture.set_recording(false);
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub fn spawn_setup_watcher(app_handle: tauri::AppHandle, health: Arc<voxctrl_hotkeys::ListenerHealth>) {
    tauri::async_runtime::spawn(async move {
        // Give the listener one scan before judging it.
        tokio::time::sleep(Duration::from_millis(500)).await;

        let mut first_pass = true;
        let mut was_active: Option<bool> = None;
        let mut last_alert: Option<std::time::Instant> = None;
        loop {
            // Deliberately only the listener's own health: it is a
            // pair of atomics, and "a keyboard is open right now"
            // is the ground truth anyway. Re-deriving it from udev
            // rules and group lookups would spawn subprocesses on
            // every tick for the life of the app, and would still
            // be a worse answer.
            let active = health.is_active();

            if active && was_active == Some(false) {
                voxctrl_inject::show_notification("VoxCtrl", "Your global shortcuts are registered and working now.");
            }

            if !active {
                // No shortcut can reach the app in this state, so
                // the alert cannot wait for a keypress. The window
                // is the alert the first time; after that a toast,
                // since the window may be buried behind whatever
                // the user is actually working in.
                let due = last_alert.map(|t| t.elapsed() >= BLIND_ALERT_INTERVAL).unwrap_or(true);
                if due {
                    last_alert = Some(std::time::Instant::now());
                    if first_pass {
                        show_setup_window();
                    } else {
                        voxctrl_inject::show_notification(
                            "VoxCtrl — global shortcuts unavailable",
                            "Nothing on this desktop can deliver VoxCtrl's \
                             shortcuts, so pressing them does nothing. Open \
                             VoxCtrl to see why.",
                        );
                    }
                }
            } else if first_pass && crate::commands::missing_injection_tool().is_some() {
                // Hotkeys work but nothing can be typed anywhere —
                // just as broken, and just as invisible.
                show_setup_window();
            }

            if was_active != Some(active) {
                was_active = Some(active);
                let _ = app_handle.emit("setup-status-changed", active);
                update_tray_for_setup(&app_handle, active);
            }

            first_pass = false;
            tokio::time::sleep(SETUP_POLL_INTERVAL).await;
        }
    });
}

pub fn spawn_audio_level_forwarder(
    handle: tauri::AppHandle,
    state_for_audio_level: Arc<AppState>,
    audio_level_rx: crossbeam_channel::Receiver<f32>,
) {
    // The capture callback produces a level for every buffer the device
    // delivers — well over a hundred a second on a small buffer size. Nothing
    // downstream can show more than the display refreshes, so levels are
    // coalesced to this interval: the newest value wins and the ones that
    // arrived in between are dropped instead of each costing a Tauri event,
    // a JSON encode and a message to the overlay process.
    const MIN_INTERVAL: Duration = Duration::from_millis(16);

    // How often the overlay window's always-on-top state is re-sent to the
    // window manager while a dictation is active — a window manager
    // restacking the overlay behind another window never recovers on its
    // own, so this has to be reasserted periodically, not just once at
    // window creation. A no-op before the overlay window exists.
    const TOPMOST_REASSERT_INTERVAL: Duration = Duration::from_secs(1);

    std::thread::spawn(move || {
        let mut last_sent = std::time::Instant::now() - MIN_INTERVAL;
        let mut last_topmost_reassert = std::time::Instant::now() - TOPMOST_REASSERT_INTERVAL;
        while let Ok(mut level) = audio_level_rx.recv() {
            // Drain whatever queued up behind this one and keep the latest.
            while let Ok(newer) = audio_level_rx.try_recv() {
                level = newer;
            }
            let now = std::time::Instant::now();
            if now.duration_since(last_sent) < MIN_INTERVAL {
                continue;
            }
            last_sent = now;

            let _ = handle.emit("audio-level", level);

            // The overlay window gets recording/processing/speaking state and
            // the target label from the status-tick / audio-level Tauri
            // events directly (see src/lib/Overlay/Overlay.svelte) — only the
            // always-on-top reassertion below still needs it here.
            let overlay_on = state_for_audio_level.is_overlay_enabled();
            let is_recording = overlay_on && state_for_audio_level.is_recording();
            let is_processing = overlay_on && state_for_audio_level.is_processing();
            let is_speaking = overlay_on && state_for_audio_level.is_speaking();

            if (is_recording || is_processing || is_speaking)
                && now.duration_since(last_topmost_reassert) >= TOPMOST_REASSERT_INTERVAL
            {
                last_topmost_reassert = now;
                crate::window::reassert_overlay_topmost(&handle);
            }
        }
    });
}

/// Whether a dictation to `target_ids` is typed into the focused window.
fn types_into_window(targets: &[voxctrl_routing::OutputTarget], target_ids: &str) -> bool {
    target_ids
        .split(',')
        .map(str::trim)
        .any(|id| targets.iter().any(|t| t.id == id && t.delivery == voxctrl_routing::DeliveryType::Inject))
}

/// Whether `target_id` is a `chat` target the Vox AI Agent answers.
fn is_vox_ai_chat(targets: &[voxctrl_routing::OutputTarget], target_id: &str) -> bool {
    targets.iter().any(|t| t.id == target_id && t.is_vox_ai_chat())
}
