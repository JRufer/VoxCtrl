//! Settings → Audio → Voice isolation: recording the user's voice sample and
//! switching isolation on and off. See `crate::voice_isolation`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tauri::{Emitter, State};
use tracing::{info, warn};
use voxctrl_audio::voice_sample::{self, SampleReport};

use crate::state::AppState;
use crate::voice_isolation as vi;

/// Set while a sample is being recorded; cleared to stop it early.
static RECORDING: AtomicBool = AtomicBool::new(false);
static CANCEL: std::sync::OnceLock<Arc<AtomicBool>> = std::sync::OnceLock::new();

fn cancel_flag() -> Arc<AtomicBool> {
    CANCEL.get_or_init(|| Arc::new(AtomicBool::new(false))).clone()
}

/// Everything the Voice isolation area shows.
#[derive(serde::Serialize)]
pub struct VoiceIsolationStatus {
    /// The stored sample's report; `None` when none is recorded.
    pub sample: Option<SampleReport>,
    /// Whether the setting is on.
    pub enabled: bool,
    /// The app talks to a speech server, which then does the isolating.
    pub uses_server: bool,
    /// The server's answer, when the app uses one and could reach it.
    pub server_available: Option<bool>,
    pub server_enrolled: Option<bool>,
    /// Why the server could not be asked, if it could not.
    pub server_error: Option<String>,
    /// The local model is downloaded.
    pub model_ready: bool,
    /// This build's GPU provider for isolation ("CUDA", "WebGPU", …).
    pub gpu_backend: Option<String>,
    /// Where the local model runs, once it has been loaded.
    pub device: Option<String>,
    /// How long the sample recording runs, and the least speech it needs.
    pub record_secs: f32,
    pub min_speech_secs: f32,
}

#[derive(Clone, serde::Serialize)]
struct Progress {
    seconds: f32,
    total: f32,
    level: f32,
}

async fn status(state: &AppState) -> Result<VoiceIsolationStatus, String> {
    let cfg = state.config.lock().await.data.clone();
    let gpu = cfg.audio.voice_isolation_gpu;
    let server_cfg = cfg.clone();
    let (server, sample) = tokio::task::spawn_blocking(move || (vi::server_status(&server_cfg), vi::sample_report()))
        .await
        .map_err(|e| e.to_string())?;
    let (server_available, server_enrolled, server_error) = match server {
        None => (None, None, None),
        Some(Ok(s)) => (Some(s.available), Some(s.enrolled), None),
        Some(Err(e)) => (None, None, Some(format!("{e:#}"))),
    };
    Ok(VoiceIsolationStatus {
        sample,
        enabled: cfg.audio.voice_isolation,
        uses_server: vi::uses_server(&cfg),
        server_available,
        server_enrolled,
        server_error,
        model_ready: vi::model_ready(gpu),
        gpu_backend: vi::gpu_backend().map(str::to_string),
        device: vi::local_device().map(str::to_string),
        record_secs: voice_sample::RECORD_SECS,
        min_speech_secs: voice_sample::MIN_SPEECH_SECS,
    })
}

#[tauri::command]
pub async fn get_voice_isolation_status(state: State<'_, Arc<AppState>>) -> Result<VoiceIsolationStatus, String> {
    status(&state).await
}

/// Record the voice sample from the configured microphone, emitting
/// `voice-sample-progress` as it goes. Keeps it only when it is good enough;
/// the report says what to change otherwise. Replacing the sample while
/// isolation is on also replaces the server's copy.
#[tauri::command]
pub async fn record_voice_sample(
    state: State<'_, Arc<AppState>>,
    app: tauri::AppHandle,
) -> Result<SampleReport, String> {
    if RECORDING.swap(true, Ordering::SeqCst) {
        return Err("A voice sample is already being recorded.".into());
    }
    let cancel = cancel_flag();
    cancel.store(false, Ordering::SeqCst);
    let cfg = state.config.lock().await.data.clone();
    let device = cfg.audio.input_device_index;
    let total = voice_sample::RECORD_SECS;
    let emitter = app.clone();
    let recorded = tokio::task::spawn_blocking(move || {
        voice_sample::record(device, total, cancel, |seconds, level| {
            let _ = emitter.emit("voice-sample-progress", Progress { seconds, total, level });
        })
    })
    .await;
    RECORDING.store(false, Ordering::SeqCst);
    let samples = recorded.map_err(|e| e.to_string())?.map_err(|e| format!("{e:#}"))?;
    let report = vi::store_sample(&samples).map_err(|e| format!("{e:#}"))?;
    info!(
        "Voice sample recorded: {:.1} s of speech at {:.0} dBFS ({})",
        report.speech_seconds,
        report.speech_dbfs,
        if report.adequate() { "kept" } else { "not good enough, not kept" }
    );
    if report.adequate() && cfg.audio.voice_isolation {
        if let Err(e) = tokio::task::spawn_blocking(move || vi::sync_server(&cfg)).await.map_err(|e| e.to_string())? {
            warn!("Could not give the server the new voice sample: {e:#}");
            return Err(format!("The sample was saved, but the server did not take it: {e:#}"));
        }
    }
    Ok(report)
}

#[tauri::command]
pub async fn cancel_voice_sample() -> Result<(), String> {
    cancel_flag().store(true, Ordering::SeqCst);
    Ok(())
}

/// Forget the voice sample. Voice isolation needs one, so it is switched
/// off too, here and on the server.
#[tauri::command]
pub async fn delete_voice_sample(
    state: State<'_, Arc<AppState>>,
    app: tauri::AppHandle,
) -> Result<VoiceIsolationStatus, String> {
    vi::delete_sample().map_err(|e| format!("{e:#}"))?;
    set_enabled(&state, &app, false).await?;
    status(&state).await
}

/// Switch voice isolation on or off, at once and for good: the setting is
/// saved here rather than with the rest of the Settings form, because it
/// also changes what the speech server holds.
///
/// On needs a good sample. It then downloads the model (local engines) or
/// gives the server the sample (speech server); if either fails, the setting
/// stays off and the error says why.
#[tauri::command]
pub async fn set_voice_isolation(
    state: State<'_, Arc<AppState>>,
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<VoiceIsolationStatus, String> {
    if enabled {
        let report = tokio::task::spawn_blocking(vi::sample_report).await.map_err(|e| e.to_string())?;
        match report {
            None => return Err("Record a voice sample first.".into()),
            Some(r) if !r.adequate() => return Err(r.problems.join(" ")),
            Some(_) => {}
        }
        let cfg = state.config.lock().await.data.clone();
        // A local engine, or the fallback engine used while the server is
        // away, isolates here: it needs the model either way.
        let local_needed = !vi::uses_server(&cfg) || voxctrl_inference::is_standby_config(&cfg);
        if local_needed {
            if let Err(e) = vi::ensure_model(cfg.audio.voice_isolation_gpu).await {
                if !vi::uses_server(&cfg) {
                    return Err(format!("{e:#}"));
                }
                warn!("Voice isolation: the fallback engine will not isolate: {e:#}");
            }
        }
        let mut on = cfg.clone();
        on.audio.voice_isolation = true;
        tokio::task::spawn_blocking(move || vi::sync_server(&on))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("{e:#}"))?;
    }
    set_enabled(&state, &app, enabled).await?;
    if !enabled {
        let cfg = state.config.lock().await.data.clone();
        if let Err(e) = tokio::task::spawn_blocking(move || vi::sync_server(&cfg)).await.map_err(|e| e.to_string())? {
            warn!("Could not remove the voice sample from the server: {e:#}");
        }
    }
    status(&state).await
}

async fn set_enabled(state: &AppState, app: &tauri::AppHandle, enabled: bool) -> Result<(), String> {
    let mut guard = state.config.lock().await;
    if guard.data.audio.voice_isolation == enabled {
        return Ok(());
    }
    guard.data.audio.voice_isolation = enabled;
    guard.save().map_err(|e| e.to_string())?;
    let cfg = guard.data.clone();
    drop(guard);
    let _ = state.inference_config_tx.send(Arc::new(cfg.clone()));
    let _ = app.emit("config-changed", cfg);
    info!("Voice isolation turned {}", if enabled { "on" } else { "off" });
    Ok(())
}
