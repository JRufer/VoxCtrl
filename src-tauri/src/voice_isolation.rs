//! Voice isolation in the app: the user's voice sample, the local model, and
//! keeping a speech server's copy of the sample in step.
//!
//! With the speech server as the engine, the server does the isolating: this
//! client uploads its sample there (see `voxctrl_tts::remote::put_voice_sample`)
//! and names itself on every transcription. With a local engine, or the
//! fallback engine while the server is unreachable, the app isolates the
//! finished recording itself before it is transcribed. See
//! docs/voice-isolation.md.

use std::path::PathBuf;

use anyhow::{Context, Result};
use voxctrl_audio::voice_sample::{self, SampleReport};
use voxctrl_config::{AppConfig, BackendChoice};

/// `<data>/voxctrl/voice-sample.wav`: the user's voice sample, 16 kHz mono.
pub fn sample_path() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("voxctrl").join("voice-sample.wav")
}

/// `<data>/voxctrl/models`, where the isolation model is downloaded.
#[cfg_attr(not(feature = "voice-isolation"), allow(dead_code))]
fn models_root() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("voxctrl").join("models")
}

/// The stored sample, if there is one.
pub fn read_sample() -> Option<Vec<f32>> {
    voice_sample::from_wav(&std::fs::read(sample_path()).ok()?)
}

/// The stored sample's report, if there is one.
pub fn sample_report() -> Option<SampleReport> {
    read_sample().map(|s| voice_sample::assess(&s))
}

/// Keep `samples` as the user's voice sample. Refuses one that is not good
/// enough, so the setting can never be switched on with a poor sample.
pub fn store_sample(samples: &[f32]) -> Result<SampleReport> {
    let report = voice_sample::assess(samples);
    if !report.adequate() {
        return Ok(report);
    }
    let path = sample_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, voice_sample::to_wav(samples)).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, &path).with_context(|| format!("save {}", path.display()))?;
    local::forget_voice();
    Ok(report)
}

/// Forget the voice sample.
pub fn delete_sample() -> Result<bool> {
    local::forget_voice();
    match std::fs::remove_file(sample_path()) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).context("remove the voice sample"),
    }
}

// ── The local model ───────────────────────────────────────────────────────────

pub use local::{ensure_model, gpu_backend, local_device, model_ready};

#[cfg(feature = "voice-isolation")]
mod local {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Local {
        /// The loaded model, and whether it was loaded asking for the GPU.
        isolator: Option<(Arc<voxctrl_isolate::Isolator>, bool)>,
        /// The enrolled sample, made on first use after the sample changes.
        voice: Option<Arc<voxctrl_isolate::Voice>>,
    }

    static LOCAL: Mutex<Local> = Mutex::new(Local { isolator: None, voice: None });

    fn precision(gpu: bool) -> voxctrl_isolate::Precision {
        voxctrl_isolate::Precision::auto(gpu && voxctrl_isolate::gpu_backend().is_some())
    }

    /// Whether the model the app would use is on disk.
    pub fn model_ready(gpu: bool) -> bool {
        voxctrl_isolate::model::is_downloaded(&voxctrl_isolate::model::model_dir(&models_root()), precision(gpu))
    }

    /// Download the model for this machine if it is missing.
    pub async fn ensure_model(gpu: bool) -> Result<()> {
        let dir = voxctrl_isolate::model::model_dir(&models_root());
        voxctrl_isolate::model::download(&dir, precision(gpu))
            .await
            .context("Could not download the voice isolation model")
    }

    /// Where the local model runs, once loaded: "CPU", "CUDA", "WebGPU", …
    pub fn local_device() -> Option<&'static str> {
        LOCAL.lock().unwrap_or_else(|p| p.into_inner()).isolator.as_ref().map(|(i, _)| i.device())
    }

    fn loaded(gpu: bool) -> Result<(Arc<voxctrl_isolate::Isolator>, Arc<voxctrl_isolate::Voice>)> {
        let mut local = LOCAL.lock().unwrap_or_else(|p| p.into_inner());
        if local.isolator.as_ref().is_none_or(|(_, g)| *g != gpu) {
            let dir = voxctrl_isolate::model::model_dir(&models_root());
            // As many threads as cores, at most 4. While recording it runs a
            // batch about every 0.8 s and is idle in between, and the last
            // batch finishes before the speech model starts.
            let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4);
            let isolator = voxctrl_isolate::Isolator::load(&dir, precision(gpu), threads, gpu)?;
            tracing::info!("Voice isolation model loaded on {}", isolator.device());
            local.isolator = Some((Arc::new(isolator), gpu));
            local.voice = None;
        }
        let isolator = local.isolator.as_ref().map(|(i, _)| i.clone()).expect("loaded above");
        if local.voice.is_none() {
            let sample = read_sample().context("no voice sample is recorded")?;
            local.voice = Some(Arc::new(isolator.enroll(&sample)?));
        }
        Ok((isolator, local.voice.clone().expect("enrolled above")))
    }

    /// This build's GPU provider for voice isolation, if any.
    pub fn gpu_backend() -> Option<&'static str> {
        voxctrl_isolate::gpu_backend()
    }

    pub(super) fn isolate(gpu: bool, audio: &[f32]) -> Result<Vec<f32>> {
        let (isolator, voice) = loaded(gpu)?;
        isolator.isolate(&voice, audio)
    }

    pub(super) fn forget_voice() {
        LOCAL.lock().unwrap_or_else(|p| p.into_inner()).voice = None;
    }

    /// See [`super::WhileRecording`]. The model is loaded, if it is not yet,
    /// on the isolating thread, so the audio thread never waits for it.
    pub struct WhileRecording {
        tx: Option<std::sync::mpsc::Sender<Vec<f32>>>,
        worker: Option<std::thread::JoinHandle<Result<Vec<f32>>>>,
        pushed: usize,
    }

    pub(super) fn begin(gpu: bool) -> Option<WhileRecording> {
        let (tx, rx) = std::sync::mpsc::channel::<Vec<f32>>();
        let worker = std::thread::Builder::new()
            .name("voice-isolation".into())
            .spawn(move || {
                let (isolator, voice) = loaded(gpu)?;
                let mut stream = isolator.stream();
                // Ends when the recording does (the sender is dropped).
                while let Ok(piece) = rx.recv() {
                    stream.push(&isolator, &voice, &piece, &|| false)?;
                }
                stream.finish(&isolator, &voice, &|| false)
            })
            .map_err(|e| tracing::warn!("Voice isolation could not start a thread: {e}"))
            .ok()?;
        Some(WhileRecording { tx: Some(tx), worker: Some(worker), pushed: 0 })
    }

    impl WhileRecording {
        pub fn push(&mut self, audio: &[f32]) {
            self.pushed += audio.len();
            if let Some(tx) = &self.tx {
                // A worker that has stopped has failed: `finish` finds out.
                let _ = tx.send(audio.to_vec());
            }
        }

        /// The isolated recording, if every sample of `audio` went through.
        pub(super) fn finish(mut self, audio: &[f32]) -> Result<Vec<f32>> {
            self.tx = None;
            let worker = self.worker.take().context("no isolating thread")?;
            let isolated =
                worker.join().map_err(|_| anyhow::anyhow!("the voice isolation thread stopped unexpectedly"))??;
            if self.pushed != audio.len() || isolated.len() != audio.len() {
                anyhow::bail!("isolated {} of {} samples while recording", isolated.len(), audio.len());
            }
            Ok(isolated)
        }
    }
}

/// A build without voice isolation: only a speech server can isolate.
#[cfg(not(feature = "voice-isolation"))]
mod local {
    use anyhow::{bail, Result};

    pub fn model_ready(_gpu: bool) -> bool {
        false
    }

    pub async fn ensure_model(_gpu: bool) -> Result<()> {
        bail!("This build of VoxCtrl has no voice isolation of its own; use it through a VoxCtrl speech server.")
    }

    pub fn local_device() -> Option<&'static str> {
        None
    }

    pub fn gpu_backend() -> Option<&'static str> {
        None
    }

    pub(super) fn isolate(_gpu: bool, _audio: &[f32]) -> Result<Vec<f32>> {
        bail!("this build has no voice isolation")
    }

    pub(super) fn forget_voice() {}

    pub struct WhileRecording;

    pub(super) fn begin(_gpu: bool) -> Option<WhileRecording> {
        None
    }

    impl WhileRecording {
        pub fn push(&mut self, _audio: &[f32]) {}

        pub(super) fn finish(self, _audio: &[f32]) -> Result<Vec<f32>> {
            bail!("this build has no voice isolation")
        }
    }
}

/// Whether this recording should be isolated here, by the app.
pub fn applies_locally(cfg: &AppConfig) -> bool {
    cfg.audio.voice_isolation && sample_path().exists() && model_ready(cfg.audio.voice_isolation_gpu)
}

/// A finished recording with only the user's voice left in it, for a local
/// engine. Blocking. Never loses the recording: if isolation cannot run, the
/// recording comes back unchanged and the log says why. When nothing of the
/// user's voice is left, it comes back as silence, which the noise gate then
/// drops instead of transcribing someone else.
pub fn isolate_for_local(cfg: &AppConfig, audio: Vec<f32>) -> Vec<f32> {
    if !applies_locally(cfg) {
        return audio;
    }
    let started = std::time::Instant::now();
    let result = local::isolate(cfg.audio.voice_isolation_gpu, &audio);
    match result {
        Ok(isolated) => {
            tracing::info!(
                "Voice isolation: {:.1} s isolated in {} ms",
                audio.len() as f32 / 16_000.0,
                started.elapsed().as_millis()
            );
            keep_or_silence(&audio, isolated)
        }
        Err(e) => {
            tracing::warn!("Voice isolation failed; transcribing the recording unchanged: {e:#}");
            audio
        }
    }
}

/// `isolated`, or silence when none of the user's voice is left in it.
fn keep_or_silence(audio: &[f32], isolated: Vec<f32>) -> Vec<f32> {
    if voxctrl_inference::finalize::rms(&isolated) < 0.0316 * voxctrl_inference::finalize::rms(audio) {
        tracing::info!("Voice isolation: none of your voice in this recording");
        vec![0.0; isolated.len()]
    } else {
        isolated
    }
}

/// A recording for a local engine, isolated while it is being made: each
/// piece of audio goes to the model as it is recorded, so once the key is
/// released only the last fraction of a second is left to isolate instead of
/// the whole recording. The result is the same as [`isolate_for_local`] on
/// the finished recording, which is also what [`WhileRecording::finish`]
/// falls back to if anything went wrong.
pub use local::WhileRecording;

/// Start isolating a recording as it is made, when this recording will be
/// isolated here. `None` otherwise, and in a build without voice isolation.
pub fn begin_while_recording(cfg: &AppConfig) -> Option<WhileRecording> {
    if !applies_locally(cfg) {
        return None;
    }
    local::begin(cfg.audio.voice_isolation_gpu)
}

impl WhileRecording {
    /// The finished recording, `audio`, with only the user's voice left in
    /// it: as [`isolate_for_local`] gives it. Blocking.
    pub fn end(self, cfg: &AppConfig, audio: Vec<f32>) -> Vec<f32> {
        let started = std::time::Instant::now();
        match self.finish(&audio) {
            Ok(isolated) => {
                tracing::info!(
                    "Voice isolation: {:.1} s isolated while recording, {} ms after it ended",
                    audio.len() as f32 / 16_000.0,
                    started.elapsed().as_millis()
                );
                keep_or_silence(&audio, isolated)
            }
            Err(e) => {
                tracing::warn!("Voice isolation while recording did not work ({e:#}); isolating the recording now");
                isolate_for_local(cfg, audio)
            }
        }
    }
}

// ── The speech server's copy ──────────────────────────────────────────────────

/// Whether the app talks to a speech server at all.
pub fn uses_server(cfg: &AppConfig) -> bool {
    cfg.engine.backend == BackendChoice::RemoteOpenAi && !cfg.engine.remote_openai.endpoint.trim().is_empty()
}

fn link(cfg: &AppConfig) -> voxctrl_tts::remote::ServerLink {
    let remote = &cfg.engine.remote_openai;
    voxctrl_tts::remote::ServerLink {
        endpoint: remote.endpoint.clone(),
        api_key: remote.api_key.clone(),
        tls_fingerprint: remote.tls_fingerprint.clone(),
        client_id: voxctrl_tts::remote::default_client_id(),
        ..Default::default()
    }
}

/// What the server says, when the app uses one. Blocking.
pub fn server_status(cfg: &AppConfig) -> Option<Result<voxctrl_tts::remote::ServerVoiceSample>> {
    uses_server(cfg).then(|| voxctrl_tts::remote::voice_sample_status(&link(cfg)))
}

/// Make the server match the setting: the sample there while voice
/// isolation is on, gone while it is off. Blocking.
pub fn sync_server(cfg: &AppConfig) -> Result<()> {
    if !uses_server(cfg) {
        return Ok(());
    }
    let link = link(cfg);
    match (cfg.audio.voice_isolation, std::fs::read(sample_path()).ok()) {
        (true, Some(wav)) => {
            let status = voxctrl_tts::remote::voice_sample_status(&link)?;
            if !status.available {
                anyhow::bail!(
                    "Your speech server does not have voice isolation turned on. On the server, run \
                     `voxctrl-server --voice-isolation on` (or set VOXCTRL_SERVER_VOICE_ISOLATION=true) and restart it."
                );
            }
            voxctrl_tts::remote::put_voice_sample(&link, wav)
        }
        _ => voxctrl_tts::remote::delete_voice_sample(&link),
    }
}
