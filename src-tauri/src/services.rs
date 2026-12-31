use std::sync::Arc;
use tauri::{Emitter, Manager};
use voxctrl_config::AppConfig;
use voxctrl_mcp::McpCallbacks;

use crate::state::AppState;

impl McpCallbacks for AppState {
    async fn transcribe_voice(&self, timeout_secs: f64) -> anyhow::Result<String> {
        use std::sync::atomic::Ordering;
        use tokio::time::{sleep, Duration};

        // Snapshot the current version counter BEFORE starting. The delivery
        // thread increments it each time a new result is written to last_text.
        // Polling for version > baseline_version guarantees we only accept a
        // result from THIS recording session, never a stale prior-session value.
        let baseline_version = self.last_text_version.load(Ordering::SeqCst);

        if self.notes.active() {
            anyhow::bail!("VoxCtrl is recording notes, so the microphone is in use. Stop the recording first.");
        }

        self.set_mcp_recording(true);

        // Start recording, interrupting any response being spoken.
        self.begin_recording().await;

        // Spawn a timer to automatically stop recording after timeout_secs.
        let (recording, notes) = (self.recording.clone(), self.notes.clone());
        let audio_tx = self.audio_tx.clone();
        tokio::spawn(async move {
            sleep(Duration::from_secs_f64(timeout_secs)).await;
            // Ended earlier by hand, and the microphone is recording notes now.
            if notes.active() {
                return;
            }
            recording.store(false, Ordering::SeqCst);
            voxctrl_hotkeys::set_recording(false);
            let _ = audio_tx.send(Vec::new());
        });

        // Wait until recording stops (timer or manual stop).
        while self.is_recording() {
            sleep(Duration::from_millis(50)).await;
        }

        self.set_mcp_recording(false);

        // Wait for inference + delivery to produce a new last_text.
        // last_text is now written BEFORE delivery targets run, so this poll
        // completes as soon as inference finishes rather than waiting for slow
        // delivery targets.  3 s budget is kept as a safety net.
        let poll_limit = 60; // 60 × 50 ms = 3.0 s
        let mut text = String::new();
        for _ in 0..poll_limit {
            sleep(Duration::from_millis(50)).await;
            if self.last_text_version.load(Ordering::SeqCst) > baseline_version {
                text = self.last_text.lock().await.clone();
                break;
            }
        }

        if text.is_empty() {
            Ok("(no speech detected)".to_string())
        } else {
            Ok(text)
        }
    }

    async fn speak_text(&self, text: String) -> anyhow::Result<()> {
        let handle = self.tts_handle.lock().await;
        if let Some(ref tts) = *handle {
            tts.speak(text);
        }
        Ok(())
    }

    async fn get_status(&self) -> (bool, bool) {
        (self.is_recording(), self.is_speaking())
    }

    async fn default_record_timeout(&self) -> f64 {
        let configured = self.config.lock().await.data.mcp.record_timeout;
        // A zero or negative timeout would stop the recording before the
        // user could say anything, so fall back to the config default
        // rather than trusting a hand-edited config.json.
        if configured.is_finite() && configured > 0.0 {
            configured
        } else {
            voxctrl_config::McpConfig::default().record_timeout
        }
    }

    async fn recent_transcripts(&self, limit: usize, query: String) -> Option<Vec<voxctrl_mcp::Transcript>> {
        if !self.history.mcp_access() {
            return None;
        }
        Some(
            self.history
                .search(&query, limit)
                .into_iter()
                .map(|e| voxctrl_mcp::Transcript {
                    at: chrono::DateTime::from_timestamp(e.at, 0).map(|t| t.to_rfc3339()).unwrap_or_default(),
                    target: e.target_label,
                    text: e.text,
                })
                .collect(),
        )
    }

    async fn wait_for_speech(
        &self,
        after: Option<u64>,
        timeout: std::time::Duration,
    ) -> Option<voxctrl_mcp::SpeechBatch> {
        if !self.is_speech_feed_on() {
            return None;
        }
        Some(self.speech_feed.wait(after, timeout).await)
    }

    async fn speech_feed_enabled(&self) -> bool {
        self.is_speech_feed_on()
    }

    async fn server_enabled(&self) -> bool {
        self.is_mcp_enabled()
    }

    async fn list_targets(&self) -> Vec<voxctrl_mcp::TargetInfo> {
        self.targets
            .lock()
            .await
            .iter()
            .map(|t| voxctrl_mcp::TargetInfo { id: t.id.clone(), label: t.label.clone() })
            .collect()
    }

    async fn set_target(&self, target_id: String) -> anyhow::Result<String> {
        let targets = self.targets.lock().await.clone();
        let Some(target) = targets.iter().find(|t| t.id == target_id) else {
            let ids: Vec<&str> = targets.iter().map(|t| t.id.as_str()).collect();
            anyhow::bail!("No output target '{target_id}'. Available: {}", ids.join(", "));
        };
        // Like pressing a hotkey bound to that target, minus the hotkey: no
        // binding's per-hotkey settings apply.
        *self.active_target.lock().await = target.id.clone();
        self.active_binding_id.lock().await.clear();
        *self.active_binding_label.lock().await = target.label.clone();
        Ok(target.label.clone())
    }
}

/// Whether the MCP sockets have been opened in this process. They are opened
/// at most once and then stay bound; `AppState::mcp_enabled` decides whether
/// they answer.
static MCP_SERVER_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Apply Settings → General → "Enable MCP JSON-RPC server" now, at launch or
/// on save: open the sockets the first time it is on, and stop answering
/// (closing open connections at their next request) while it is off.
pub fn set_mcp_server_enabled(state: &Arc<AppState>, enabled: bool) {
    state.mcp_enabled.store(enabled, std::sync::atomic::Ordering::SeqCst);
    if enabled && !MCP_SERVER_STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        start_mcp_server(state.clone());
    }
}

fn start_mcp_server(callbacks: Arc<AppState>) {
    tokio::spawn(async move {
        tracing::info!("Starting MCP server...");
        if let Err(e) = voxctrl_mcp::run_server(callbacks).await {
            tracing::error!("MCP server error: {:?}", e);
        }
    });
}

/// The D-Bus connection, kept for emitting signals from outside the service
/// loop. Set once the name is owned; it lives as long as the process, as the
/// connection must anyway (see `start_dbus_service`).
#[cfg(target_os = "linux")]
static DBUS_CONN: std::sync::OnceLock<zbus::Connection> = std::sync::OnceLock::new();

/// Emit `UpdateAvailable` with the version a check found. A no-op until the
/// D-Bus service is up, or when it never came up.
#[cfg(target_os = "linux")]
pub fn emit_update_available(version: String) {
    let Some(conn) = DBUS_CONN.get().cloned() else { return };
    tauri::async_runtime::spawn(async move {
        if let Err(e) = voxctrl_dbus::emit_update_available(&conn, &version).await {
            tracing::warn!("Could not emit UpdateAvailable on D-Bus: {e}");
        }
    });
}

#[cfg(target_os = "linux")]
pub fn start_dbus_service(app_state: Arc<AppState>) {
    let dbus_state = Arc::new(tokio::sync::Mutex::new(voxctrl_dbus::AppState::default()));
    let (start_tx, mut start_rx) = tokio::sync::mpsc::channel::<String>(4);
    let (stop_tx, mut stop_rx) = tokio::sync::mpsc::channel::<()>(4);
    let (update_tx, mut update_rx) = tokio::sync::mpsc::channel::<voxctrl_dbus::UpdateReply>(4);
    let app_state_dbus = app_state.clone();
    let dbus_state_clone = dbus_state.clone();

    tokio::spawn(async move {
        // Bound to a name that outlives this scope: zbus closes the connection
        // when the last `Connection` handle drops, and closing it releases
        // `ai.voxctrl.Dictation` and tears down the object server. Dropping it
        // here is why the name was never actually on the bus even though startup
        // logged it as registered — and why a Cinnamon/MATE native shortcut,
        // which can only reach VoxCtrl through `ToggleBinding`, did nothing.
        let _conn = match voxctrl_dbus::start_service(dbus_state, start_tx, stop_tx, update_tx).await {
            Ok(conn) => conn,
            Err(e) => {
                tracing::error!("DBus service error: {e}");
                return;
            }
        };
        let _ = DBUS_CONN.set(_conn.clone());

        loop {
            tokio::select! {
                v = start_rx.recv() => {
                    let Some(binding_id) = v else { break };
                    // A desktop shortcut names the binding it stands for, so
                    // the transcription reaches the same targets it would have
                    // if VoxCtrl had seen the keys itself. Without this every
                    // shortcut would dictate into the default target no matter
                    // which one the user pressed.
                    apply_dbus_binding(&app_state_dbus, &binding_id).await;
                    app_state_dbus.begin_recording().await;
                    let mut st = dbus_state_clone.lock().await;
                    st.status = voxctrl_dbus::DictationStatus::Recording;
                }
                v = stop_rx.recv() => {
                    if v.is_some() {
                        app_state_dbus.set_recording(false);
                        let mut st = dbus_state_clone.lock().await;
                        st.status = voxctrl_dbus::DictationStatus::Idle;
                    } else {
                        break;
                    }
                }
                v = update_rx.recv() => {
                    let Some(reply) = v else { break };
                    // A script asking is the user asking, so this runs whatever
                    // `updates.check_automatically` says. Off the loop, so a
                    // slow GitHub does not hold up start/stop.
                    let state = app_state_dbus.clone();
                    tokio::spawn(async move {
                        let result = crate::updater::check(&state)
                            .await
                            .map(|p| p.update.map(|u| u.version).unwrap_or_default());
                        let _ = reply.send(result);
                    });
                }
            }
        }
    });
}

/// Point the pipeline at the binding a D-Bus caller named, so its targets and
/// its label are the ones used for this dictation.
///
/// An unknown or empty id leaves whatever the app already had, which is the
/// "Focused Window" default on a fresh start.
#[cfg(target_os = "linux")]
async fn apply_dbus_binding(state: &Arc<AppState>, binding_id: &str) {
    if binding_id.is_empty() {
        return;
    }
    let bindings = voxctrl_routing::load_bindings(&voxctrl_routing::config_dir()).unwrap_or_default();
    let Some(binding) = bindings.into_iter().find(|b| b.id == binding_id) else {
        tracing::warn!(binding = %binding_id, "D-Bus asked for an unknown binding; using the current target");
        return;
    };

    *state.active_target.lock().await = binding.target_id.clone();
    *state.active_binding_id.lock().await = binding.id.clone();
    *state.active_binding_label.lock().await = binding.label.clone();
}

/// Start a TTS worker wired to the app: its playback callbacks drive the
/// `speaking` flag (and with it the stop-key arbiter and the overlay) and the
/// frontend's playback events.
///
/// Every place that starts a worker goes through here, so none can start one
/// that plays audio the rest of the app never hears about.
/// The server the TTS `Server` engine speaks through: the Remote Speech
/// Engine's address and key, whichever speech engine is selected. `None`
/// until an address has been entered.
pub fn tts_server_link(cfg: &voxctrl_config::AppConfig) -> Option<voxctrl_tts::remote::ServerLink> {
    let remote = &cfg.engine.remote_openai;
    let chosen = |value: &str| Some(value.trim().to_string()).filter(|v| !v.is_empty());
    (!remote.endpoint.trim().is_empty()).then(|| voxctrl_tts::remote::ServerLink {
        endpoint: remote.endpoint.clone(),
        api_key: remote.api_key.clone(),
        tls_fingerprint: remote.tls_fingerprint.clone(),
        client_id: voxctrl_tts::remote::default_client_id(),
        engine: chosen(&cfg.tts.server_engine),
        voice: chosen(&cfg.tts.server_voice),
    })
}

pub fn start_tts_worker(
    app_handle: &tauri::AppHandle,
    state: &Arc<AppState>,
    cfg: &voxctrl_config::AppConfig,
) -> voxctrl_tts::TtsEngineHandle {
    // An update can leave the installed audio.cpp runtime behind (a newer
    // release, or a build that runs on more CPUs). Models already on disk
    // never trigger the download that would replace it, so do it here. The
    // worker does the same before starting a helper; whichever asks first
    // does the work.
    let tts_cfg = cfg.tts.clone();
    tauri::async_runtime::spawn(async move {
        match voxctrl_tts::update_audiocpp_runtime_if_outdated(&tts_cfg).await {
            Ok(true) => tracing::info!("Updated the audio.cpp runtime"),
            Ok(false) => {}
            Err(e) => tracing::warn!("Could not update the audio.cpp runtime: {e:#}"),
        }
    });

    let (app_start, app_end, app_err) = (app_handle.clone(), app_handle.clone(), app_handle.clone());
    let (state_start, state_end) = (state.clone(), state.clone());
    voxctrl_tts::TtsEngineWorker::start(
        cfg.tts.clone(),
        tts_server_link(cfg),
        cfg.features.custom_vocabulary.clone(),
        Some(Arc::new(move |utterance: &voxctrl_tts::Utterance, length: Option<std::time::Duration>| {
            state_start.set_speaking(true);
            state_start.speech_started(utterance, length);
            let _ = app_start.emit("tts-playback-start", ());
        })),
        Some(Arc::new(move || {
            state_end.set_speaking(false);
            state_end.speech_ended();
            let _ = app_end.emit("tts-playback-end", ());
        })),
        Some(Arc::new(move |msg: String| {
            let _ = app_err.emit("tts-error", msg);
        })),
    )
}

/// Start the TTS worker (when enabled) and the response-pipe listeners.
///
/// This is the only place a worker is started at launch: it needs the app
/// handle for its callbacks, which does not exist until Tauri's setup runs.
pub fn setup_tts_and_fifos(app_handle: &tauri::AppHandle, state: Arc<AppState>) {
    let Some(cfg) = state.config.try_lock().ok().map(|g| g.data.clone()) else {
        tracing::warn!("Config was locked during startup; TTS starts on the next settings save");
        return;
    };

    if cfg.tts.enabled {
        match state.tts_handle.try_lock() {
            Ok(mut handle) => {
                if let Some(ref old) = *handle {
                    old.shutdown();
                }
                *handle = Some(start_tts_worker(app_handle, &state, &cfg));
            }
            Err(_) => tracing::warn!("TTS handle was locked during startup; TTS not started"),
        }
    }

    tauri::async_runtime::spawn(async move {
        state.spawn_fifo_responders().await;
    });
}

/// `chat` targets set to Vox AI hand their text to the agent ("Chat with LLM").
pub fn register_vox_ai_target(app_handle: &tauri::AppHandle) {
    let state = app_handle.state::<Arc<AppState>>().inner().clone();
    voxctrl_routing::targets::set_vox_ai_callback(std::sync::Arc::new(move |text| {
        crate::agent::send_from_target(state.clone(), text)
    }));
}

/// `answer` commands say their answer and show it on the overlay's card.
pub fn register_answers(app_handle: &tauri::AppHandle) {
    use voxctrl_routing::answers::{set_answer_callback, Answered};
    let app = app_handle.clone();
    let state = app_handle.state::<Arc<AppState>>().inner().clone();
    set_answer_callback(std::sync::Arc::new(move |answered| match answered {
        Answered::ShowCommands => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                crate::window::open_from_main_thread(&handle, |app| {
                    if let Err(e) = crate::window::open_commands_window(app) {
                        tracing::error!("{e}");
                    }
                });
            });
        }
        Answered::Say { label, text, speak, show } => {
            tauri::async_runtime::spawn(crate::agent::answer(state.clone(), label, text, speak, show));
        }
    }));
}

pub fn register_speak_target(app_handle: &tauri::AppHandle) {
    let state = app_handle.state::<Arc<AppState>>().inner().clone();
    voxctrl_routing::targets::set_speak_callback(std::sync::Arc::new(move |text| {
        let text_str = text.to_string();
        if let Ok(handle) = state.tts_handle.try_lock() {
            if let Some(ref tts) = *handle {
                tts.speak(text_str);
                return;
            }
        }
        let state = state.clone();
        tauri::async_runtime::spawn(async move {
            let handle = state.tts_handle.lock().await;
            if let Some(ref tts) = *handle {
                tts.speak(text_str);
            } else {
                tracing::warn!("Speak target triggered but TTS is disabled or not initialized");
            }
        });
    }));
}

/// Re-send the command pill that is still due on screen, if any, to an
/// overlay window that has only just become able to receive it (#187).
///
/// The pill is announced by a one-shot `command-executed` event the moment
/// the command fires. Without a compositing manager the overlay window is
/// built on first use and unmapped whenever it has nothing to show (#181),
/// so that event can be emitted before there is a window listening for it —
/// and nothing replays it, which left the window coming up blank.
///
/// Called by the status ticker when it builds or maps an overlay window. A
/// window that already existed is listening and gets the pill straight away;
/// one built from scratch here is not, so the other half of this is
/// `commands::display::active_command_overlay`, which a freshly mounted
/// overlay calls to ask for whatever it missed once its own listener is
/// actually registered.
///
/// A no-op with a compositor (the window is mapped for the whole session, so
/// the ticker never makes either transition) and once the pill's time is up.
pub fn replay_command_overlay(app: &tauri::AppHandle, state: &AppState) {
    let Some((command, summary, duration_secs)) = state.active_command_overlay() else {
        return;
    };
    let _ = app.emit(
        "command-executed",
        serde_json::json!({
            "command": command,
            "summary": summary,
            "duration_secs": duration_secs,
        }),
    );
}

pub fn register_command_trigger_target(app_handle: &tauri::AppHandle) {
    let state = app_handle.state::<Arc<AppState>>().inner().clone();
    let app_handle_clone = app_handle.clone();

    let withdraw_state = state.clone();
    let withdraw_handle = app_handle.clone();
    voxctrl_routing::targets::set_command_withdrawn_callback(std::sync::Arc::new(move || {
        withdraw_state.clear_command_overlay();
        let _ = withdraw_handle.emit("command-withdrawn", ());
    }));

    voxctrl_routing::targets::set_command_trigger_callback(std::sync::Arc::new(move |command_name, text_summary| {
        let (show_overlay, duration_secs) = if let Ok(cfg) = state.config.try_lock() {
            (cfg.data.ui.show_command_overlay, cfg.data.ui.command_overlay_duration_secs)
        } else {
            (true, 3)
        };

        if show_overlay {
            let cmd_name = command_name.to_string();
            let summary = text_summary.to_string();
            // Recorded before the emit below, so that if the overlay
            // window is not up yet to receive the event the status
            // ticker can replay it once the window is (#187).
            state.activate_command_overlay(&cmd_name, &summary, std::time::Duration::from_secs(duration_secs as u64));
            let _ = app_handle_clone.emit(
                "command-executed",
                serde_json::json!({
                    "command": cmd_name,
                    "summary": summary,
                    "duration_secs": duration_secs,
                }),
            );

            let overlay_msg = serde_json::json!({
                "type": "command",
                "command": cmd_name,
                "summary": summary,
                "duration_secs": duration_secs,
            });
            if let Ok(json_str) = serde_json::to_string(&overlay_msg) {
                let _ = state.overlay_tx.send(json_str);
            }
        }
    }));
}

pub fn auto_download_speech_model_if_needed(app: &tauri::App, cfg_data: &Arc<AppConfig>) {
    // A machine that has never run the wizard gets the wizard and nothing else.
    // Every decision this function would make for the user — which model to
    // fetch, whether to open Settings — is a step the wizard asks about, so
    // making them here first would download the wrong model and bury the
    // wizard behind a window the user did not ask for.
    //
    // Without a wizard window in this build, fall through to the old behaviour
    // rather than leaving a new install with no visible setup at all.
    if !cfg_data.ui.setup_completed && app.get_webview_window(crate::window::WIZARD_WINDOW).is_some() {
        if let Err(e) = crate::window::open_wizard_window(app.handle()) {
            tracing::error!("Could not open the setup wizard: {e}");
        }
        return;
    }

    let show_settings = cfg_data.ui.auto_show_settings;
    // Only the whisper-cpp path needs a GGUF model on disk. A Moonshine
    // or Parakeet selection uses whisper-cpp (and thus its model) unless their
    // backend is actually compiled into this build.
    let uses_whisper_model = cfg_data.engine.backend != voxctrl_config::BackendChoice::RemoteOpenAi
        && (cfg_data.engine.backend != voxctrl_config::BackendChoice::Moonshine
            || !voxctrl_inference::MOONSHINE_COMPILED)
        && (cfg_data.engine.backend != voxctrl_config::BackendChoice::Parakeet
            || !voxctrl_inference::PARAKEET_COMPILED)
        && (cfg_data.engine.backend != voxctrl_config::BackendChoice::Cohere || !voxctrl_inference::cohere_available());
    if uses_whisper_model {
        let model_size = cfg_data.engine.whisper_cpp.model_size.clone();
        let model_dir = cfg_data.engine.whisper_cpp.model_dir.clone();
        if !voxctrl_inference::whisper_cpp::is_model_downloaded(&model_size, &model_dir) {
            if voxctrl_inference::whisper_cpp::is_small_auto_downloadable(&model_size) {
                // The inference worker independently retries loading
                // the model on every dictation request (see
                // voxctrl-inference::run_worker), so transcription
                // starts working the moment this finishes — no app
                // restart needed.
                tauri::async_runtime::spawn(async move {
                    voxctrl_inject::show_notification(
                        "VoxCtrl",
                        &format!("Downloading the default speech model ({model_size})..."),
                    );
                    match voxctrl_inference::whisper_cpp::download_model(&model_size, &model_dir).await {
                        Ok(()) => {
                            voxctrl_inject::show_notification(
                                "VoxCtrl",
                                "Speech model ready — dictation is now available.",
                            );
                        }
                        Err(e) => {
                            tracing::error!("Auto-download of default speech model failed: {e:#}");
                            voxctrl_inject::show_notification(
                                "VoxCtrl",
                                &format!(
                                    "Could not download the default speech model: {e:#}. Open Settings → Engine to retry."
                                ),
                            );
                        }
                    }
                });
            } else if !show_settings {
                voxctrl_inject::show_notification(
                    "VoxCtrl",
                    &format!("Speech model '{model_size}' is not downloaded. Open Settings → Engine to download it."),
                );
            }
        }
    }

    if show_settings {
        if let Err(e) = crate::window::open_settings_window(&app.handle().clone()) {
            tracing::error!("Could not open Settings at startup: {e}");
        }
    }
}
