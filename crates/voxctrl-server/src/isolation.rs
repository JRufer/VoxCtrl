//! Voice isolation: each client enrolls its user's voice once, and the
//! server removes every other voice from that client's recordings before the
//! speech model hears them. See docs/voice-isolation.md.
//!
//! The model sits behind [`Isolate`], so everything here (the sample store,
//! the cache, when isolation applies and what it does to the transcript) is
//! tested without loading it.

use std::any::Any;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use tracing::warn;

use crate::audio;

/// Shortest and longest voice sample accepted, in seconds. The model takes
/// three seconds; a longer sample lets it pick the clearest three.
pub const MIN_SAMPLE_SECS: f32 = 3.0;
pub const MAX_SAMPLE_SECS: f32 = 30.0;

/// Below this the sample is silence, not a voice.
const SILENT_SAMPLE_RMS: f32 = 1e-3;

/// When isolation leaves less than this share of the recording's level
/// (−30 dB), nobody it knows spoke: what is left is the model's residue of
/// other voices, around −75 dBFS, which Whisper turns into "Thank you." The
/// recording is then treated as silence and the transcript is empty.
const NOT_YOU_RATIO: f32 = 0.031_6;

/// What enrollment made of a sample, opaque outside the model.
pub type VoiceHandle = Arc<dyn Any + Send + Sync>;

/// The model. `enroll` also checks a sample: an error means it is unusable.
pub trait Isolate: Send + Sync {
    fn enroll(&self, sample: &[f32]) -> Result<VoiceHandle>;
    /// `stop` is asked now and then; once it says true the call may give up
    /// with an error.
    fn isolate(&self, voice: &VoiceHandle, audio: &[f32], stop: &dyn Fn() -> bool) -> Result<Vec<f32>>;
}

/// What happened to one recording, sent back as `X-VoxCtrl-Isolation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Only the client's voice was kept.
    Applied,
    /// Isolated, and nothing of the client's voice was left: transcribed as silence.
    NotYou,
    /// The client has no voice sample here; the recording is unchanged.
    NoSample,
    /// Isolation is off for this kind of request (live passes, by setting).
    Skipped,
    /// The model failed; the recording is unchanged and the log says why.
    Failed,
    /// A dictation needed the isolator; this live pass was given up.
    Stopped,
}

impl Outcome {
    pub fn header_value(self) -> &'static str {
        match self {
            Outcome::Applied => "applied",
            Outcome::NotYou => "no-voice",
            Outcome::NoSample => "no-sample",
            Outcome::Skipped => "skipped",
            Outcome::Failed => "failed",
            Outcome::Stopped => "stopped",
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum SampleError {
    #[error("{0}")]
    Audio(String),
    #[error("The voice sample is {0:.1} s long. Record {MIN_SAMPLE_SECS:.0} to {MAX_SAMPLE_SECS:.0} seconds of yourself talking.")]
    Length(f32),
    #[error("The voice sample is silent. Check the microphone and record yourself talking.")]
    Silent,
    #[error("The voice sample could not be used: {0}")]
    Unusable(String),
}

/// The voice samples clients uploaded: one WAV per client id, in a folder of
/// their own beside the uploaded TTS voices.
#[derive(Debug, Clone)]
pub struct SampleStore {
    root: PathBuf,
}

impl SampleStore {
    // Built only by the real model at startup, and by tests.
    #[cfg_attr(not(feature = "voice-isolation"), allow(dead_code))]
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// `<data>/voxctrl/client-voice-samples`.
    // Built only by the real model at startup, and by tests.
    #[cfg_attr(not(feature = "voice-isolation"), allow(dead_code))]
    pub fn default_root() -> PathBuf {
        dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("voxctrl").join("client-voice-samples")
    }

    fn path(&self, client: &str) -> Option<PathBuf> {
        crate::voices::valid_client_id(client).then(|| self.root.join(format!("{}.wav", client.to_ascii_lowercase())))
    }

    pub fn read(&self, client: &str) -> Option<Vec<u8>> {
        std::fs::read(self.path(client)?).ok()
    }

    fn write(&self, client: &str, wav: &[u8]) -> Result<()> {
        let path = self.path(client).context("not a valid client id")?;
        std::fs::create_dir_all(&self.root).with_context(|| format!("create {}", self.root.display()))?;
        let tmp = path.with_extension("part");
        std::fs::write(&tmp, wav).with_context(|| format!("write {}", tmp.display()))?;
        std::fs::rename(&tmp, &path).with_context(|| format!("finalize {}", path.display()))
    }

    fn remove(&self, client: &str) -> Result<bool> {
        let Some(path) = self.path(client) else { return Ok(false) };
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e).with_context(|| format!("remove {}", path.display())),
        }
    }
}

/// Voice isolation as the HTTP layer uses it.
pub struct Isolation {
    model: Arc<dyn Isolate>,
    samples: SampleStore,
    /// Enrolled voices by client id, made on upload or on first use.
    voices: Mutex<HashMap<String, VoiceHandle>>,
    /// Whether live-text passes are isolated too.
    pub live: bool,
    /// Dictations isolating or waiting to. While there is one, a live pass
    /// does not start, and one that has the model gives it up at its next
    /// step: the dictation is what someone is waiting for.
    dictations: Arc<AtomicUsize>,
}

impl Isolation {
    // Built only by the real model at startup, and by tests.
    #[cfg_attr(not(feature = "voice-isolation"), allow(dead_code))]
    pub fn new(model: Arc<dyn Isolate>, samples: SampleStore, live: bool) -> Self {
        Self { model, samples, voices: Mutex::default(), live, dictations: Arc::default() }
    }

    /// Whether `client` has a sample here, and how long it is.
    pub fn status(&self, client: &str) -> Option<f32> {
        let wav = self.samples.read(client)?;
        audio::decode_wav(&wav).ok().map(|s| s.len() as f32 / audio::TARGET_RATE as f32)
    }

    /// Check, enroll and store `client`'s sample. Blocking: it runs the
    /// enrollment graph. Returns the sample's length in seconds.
    pub fn put(&self, client: &str, wav: &[u8]) -> Result<f32, SampleError> {
        let samples = audio::decode_wav(wav).map_err(|e| SampleError::Audio(e.to_string()))?;
        let secs = samples.len() as f32 / audio::TARGET_RATE as f32;
        if !(MIN_SAMPLE_SECS..=MAX_SAMPLE_SECS).contains(&secs) {
            return Err(SampleError::Length(secs));
        }
        if audio::rms(&samples) < SILENT_SAMPLE_RMS {
            return Err(SampleError::Silent);
        }
        let voice = self.model.enroll(&samples).map_err(|e| SampleError::Unusable(format!("{e:#}")))?;
        self.samples.write(client, wav).map_err(|e| {
            warn!("Could not store a voice sample: {e:#}");
            SampleError::Unusable("the server could not store it; see the server log".into())
        })?;
        self.voices.lock().unwrap_or_else(|p| p.into_inner()).insert(client.to_ascii_lowercase(), voice);
        Ok(secs)
    }

    /// Forget `client`'s sample and its enrolled voice.
    pub fn delete(&self, client: &str) -> Result<bool> {
        self.voices.lock().unwrap_or_else(|p| p.into_inner()).remove(&client.to_ascii_lowercase());
        self.samples.remove(client)
    }

    /// Forget every sample stored under a user key (see
    /// `voices::in_scope`). Returns how many were removed.
    pub fn forget_scope(&self, scope: &str) -> Result<usize> {
        self.voices.lock().unwrap_or_else(|p| p.into_inner()).retain(|id, _| !crate::voices::in_scope(id, scope));
        let Ok(entries) = std::fs::read_dir(&self.samples.root) else { return Ok(0) };
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".wav")) else { continue };
            if crate::voices::in_scope(id, scope) {
                std::fs::remove_file(entry.path()).with_context(|| format!("remove {}", entry.path().display()))?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// `client`'s voice, enrolling its stored sample on first use.
    fn voice(&self, client: &str) -> Result<Option<VoiceHandle>> {
        let key = client.to_ascii_lowercase();
        if let Some(v) = self.voices.lock().unwrap_or_else(|p| p.into_inner()).get(&key) {
            return Ok(Some(v.clone()));
        }
        let Some(wav) = self.samples.read(client) else { return Ok(None) };
        let samples = audio::decode_wav(&wav).map_err(|e| anyhow::anyhow!("stored voice sample: {e}"))?;
        let voice = self.model.enroll(&samples)?;
        self.voices.lock().unwrap_or_else(|p| p.into_inner()).insert(key, voice.clone());
        Ok(Some(voice))
    }

    /// The recording as the speech model should get it. Blocking.
    ///
    /// Isolation never loses a dictation: when it fails the recording goes on
    /// unchanged. A live pass, which a dictation may preempt, is the one case
    /// that can come back [`Outcome::Stopped`]; its audio is then unchanged
    /// too, and the caller reports the pass as skipped.
    pub fn apply(&self, client: Option<&str>, audio: Vec<f32>, live: bool) -> (Vec<f32>, Outcome) {
        if live && !self.live {
            return (audio, Outcome::Skipped);
        }
        let Some(client) = client else { return (audio, Outcome::NoSample) };
        let voice = match self.voice(client) {
            Ok(Some(voice)) => voice,
            Ok(None) => return (audio, Outcome::NoSample),
            Err(e) => {
                warn!("Voice isolation could not use a client's sample: {e:#}");
                return (audio, Outcome::Failed);
            }
        };
        let stop = || live && self.dictations.load(Ordering::SeqCst) > 0;
        if stop() {
            return (audio, Outcome::Stopped);
        }
        let _dictation = (!live).then(|| Waiting::new(&self.dictations));
        let started = std::time::Instant::now();
        let outcome = self.model.isolate(&voice, &audio, &stop);
        // Durations only, never content: this log stays on disk.
        tracing::info!(
            "Voice isolation of {:.1}s of audio ({}) took {} ms",
            audio.len() as f32 / audio::TARGET_RATE as f32,
            if live { "live pass" } else { "dictation" },
            started.elapsed().as_millis()
        );
        match outcome {
            Ok(isolated) => {
                let level = audio::rms(&isolated);
                if level < NOT_YOU_RATIO * audio::rms(&audio) {
                    (vec![0.0; isolated.len()], Outcome::NotYou)
                } else {
                    (isolated, Outcome::Applied)
                }
            }
            Err(_) if stop() => (audio, Outcome::Stopped),
            Err(e) => {
                warn!("Voice isolation failed; transcribing the recording unchanged: {e:#}");
                (audio, Outcome::Failed)
            }
        }
    }
}

/// Counts a dictation in for as long as it lives.
struct Waiting<'a>(&'a AtomicUsize);

impl<'a> Waiting<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The real model.
#[cfg(feature = "voice-isolation")]
pub struct VoxLock(voxctrl_isolate::Isolator, &'static str);

#[cfg(feature = "voice-isolation")]
impl VoxLock {
    /// Download the model if it is missing, then load it.
    pub async fn prepare(cfg: &crate::config::VoiceIsolationConfig) -> Result<Self> {
        use voxctrl_isolate::model;
        let gpu = cfg.gpu && voxctrl_isolate::gpu_backend().is_some();
        let precision = model::Precision::resolve(&cfg.precision, gpu)
            .with_context(|| format!("voice_isolation.precision '{}' is not a known precision", cfg.precision))?;
        let models = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("voxctrl").join("models");
        let dir = model::model_dir(&models);
        if !model::is_downloaded(&dir, precision) {
            model::download(&dir, precision).await.context("Could not download the voice isolation model")?;
        }
        let threads = match cfg.threads {
            // Isolation runs before the speech model, not beside it: the cores
            // are free while it runs. Past 4 the model gains little, and past
            // the core count it loses.
            0 => std::thread::available_parallelism().map_or(1, |n| n.get()).min(4),
            n => n,
        };
        let isolator =
            tokio::task::spawn_blocking(move || voxctrl_isolate::Isolator::load(&dir, precision, threads, gpu))
                .await
                .context("The voice isolation loading task stopped unexpectedly")?
                .context("Could not load the voice isolation model")?;
        tracing::debug!("Voice isolation uses {threads} CPU thread(s)");
        Ok(Self(isolator, precision.name()))
    }

    /// Where the model runs and at what precision, for the startup log.
    pub fn describe(&self) -> String {
        format!("{} on {}", self.1, self.0.device())
    }

    /// Whether the model runs on a GPU.
    pub fn on_gpu(&self) -> bool {
        self.0.device() != "CPU"
    }
}

#[cfg(feature = "voice-isolation")]
impl Isolate for VoxLock {
    fn enroll(&self, sample: &[f32]) -> Result<VoiceHandle> {
        Ok(Arc::new(self.0.enroll(sample)?))
    }

    fn isolate(&self, voice: &VoiceHandle, audio: &[f32], stop: &dyn Fn() -> bool) -> Result<Vec<f32>> {
        let voice =
            voice.downcast_ref::<voxctrl_isolate::Voice>().context("a voice that was not made by this model")?;
        self.0.isolate_until(voice, audio, stop)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    /// A model that keeps the first half of every recording and silences the
    /// rest, and remembers what it was asked to do.
    #[derive(Default)]
    pub struct FakeModel {
        pub enrolled: Mutex<usize>,
        pub isolated: Mutex<usize>,
        pub fail: AtomicBool,
        pub silence_all: AtomicBool,
    }

    impl Isolate for FakeModel {
        fn enroll(&self, sample: &[f32]) -> Result<VoiceHandle> {
            *self.enrolled.lock().unwrap() += 1;
            Ok(Arc::new(sample.len()))
        }

        fn isolate(&self, voice: &VoiceHandle, audio: &[f32], stop: &dyn Fn() -> bool) -> Result<Vec<f32>> {
            assert!(voice.downcast_ref::<usize>().is_some());
            *self.isolated.lock().unwrap() += 1;
            if stop() {
                anyhow::bail!("stopped");
            }
            if self.fail.load(Ordering::SeqCst) {
                anyhow::bail!("the model broke");
            }
            if self.silence_all.load(Ordering::SeqCst) {
                return Ok(vec![1e-5; audio.len()]);
            }
            let half = audio.len() / 2;
            Ok(audio.iter().enumerate().map(|(i, &s)| if i < half { s } else { 0.0 }).collect())
        }
    }

    pub const CLIENT: &str = "0123456789abcdef0123456789abcdef";

    /// 16 kHz mono 16-bit PCM WAV of `secs` seconds of a tone at `level`.
    pub fn wav(secs: f32, level: f32) -> Vec<u8> {
        let n = (secs * 16_000.0) as usize;
        let data: Vec<u8> =
            (0..n).flat_map(|i| (((i as f32 * 0.07).sin() * level * 32_767.0) as i16).to_le_bytes()).collect();
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&16_000u32.to_le_bytes());
        out.extend_from_slice(&32_000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    fn setup(live: bool) -> (Isolation, Arc<FakeModel>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let model = Arc::new(FakeModel::default());
        let iso = Isolation::new(model.clone(), SampleStore::new(dir.path().to_path_buf()), live);
        (iso, model, dir)
    }

    fn tone(n: usize) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * 0.07).sin() * 0.3).collect()
    }

    #[test]
    fn a_sample_is_checked_stored_and_enrolled_once() {
        let (iso, model, dir) = setup(true);
        assert_eq!(iso.status(CLIENT), None);
        let secs = iso.put(CLIENT, &wav(10.0, 0.3)).unwrap();
        assert!((secs - 10.0).abs() < 0.01);
        assert!(dir.path().join(format!("{CLIENT}.wav")).exists());
        assert!((iso.status(CLIENT).unwrap() - 10.0).abs() < 0.01);

        let (_, outcome) = iso.apply(Some(CLIENT), tone(16_000), false);
        assert_eq!(outcome, Outcome::Applied);
        let (_, outcome) = iso.apply(Some(CLIENT), tone(16_000), false);
        assert_eq!(outcome, Outcome::Applied);
        assert_eq!(*model.enrolled.lock().unwrap(), 1, "the voice is cached, not enrolled per request");
    }

    #[test]
    fn samples_that_are_too_short_too_long_silent_or_not_wav_are_refused() {
        let (iso, _, dir) = setup(true);
        assert!(matches!(iso.put(CLIENT, &wav(2.5, 0.3)), Err(SampleError::Length(_))));
        assert!(matches!(iso.put(CLIENT, &wav(31.0, 0.3)), Err(SampleError::Length(_))));
        assert_eq!(iso.put(CLIENT, &wav(5.0, 0.0)), Err(SampleError::Silent));
        assert!(matches!(iso.put(CLIENT, b"ID3 not a wav at all"), Err(SampleError::Audio(_))));
        assert_eq!(std::fs::read_dir(dir.path()).map(|d| d.count()).unwrap_or(0), 0, "nothing stored");
    }

    #[test]
    fn a_restarted_server_enrolls_the_stored_sample_on_first_use() {
        let (iso, _, dir) = setup(true);
        iso.put(CLIENT, &wav(5.0, 0.3)).unwrap();
        let model = Arc::new(FakeModel::default());
        let restarted = Isolation::new(model.clone(), SampleStore::new(dir.path().to_path_buf()), true);
        assert_eq!(restarted.apply(Some(CLIENT), tone(16_000), false).1, Outcome::Applied);
        assert_eq!(*model.enrolled.lock().unwrap(), 1);
    }

    #[test]
    fn without_a_sample_the_recording_is_unchanged() {
        let (iso, model, _) = setup(true);
        let audio = tone(16_000);
        assert_eq!(iso.apply(Some(CLIENT), audio.clone(), false), (audio.clone(), Outcome::NoSample));
        assert_eq!(iso.apply(None, audio.clone(), false), (audio, Outcome::NoSample));
        assert_eq!(*model.isolated.lock().unwrap(), 0);
    }

    #[test]
    fn one_clients_sample_is_never_used_for_another() {
        let (iso, _, _) = setup(true);
        iso.put(CLIENT, &wav(5.0, 0.3)).unwrap();
        let other = "fedcba9876543210fedcba9876543210";
        assert_eq!(iso.apply(Some(other), tone(16_000), false).1, Outcome::NoSample);
    }

    #[test]
    fn the_isolated_audio_is_what_is_transcribed() {
        let (iso, _, _) = setup(true);
        iso.put(CLIENT, &wav(5.0, 0.3)).unwrap();
        let (out, outcome) = iso.apply(Some(CLIENT), tone(16_000), false);
        assert_eq!(outcome, Outcome::Applied);
        assert!(out[8_000..].iter().all(|&s| s == 0.0));
        assert_eq!(out[..8_000], tone(16_000)[..8_000]);
    }

    #[test]
    fn when_only_someone_else_spoke_the_recording_becomes_silence() {
        let (iso, model, _) = setup(true);
        iso.put(CLIENT, &wav(5.0, 0.3)).unwrap();
        model.silence_all.store(true, Ordering::SeqCst);
        let (out, outcome) = iso.apply(Some(CLIENT), tone(16_000), false);
        assert_eq!(outcome, Outcome::NotYou);
        assert_eq!(out.len(), 16_000);
        assert!(out.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn a_failure_keeps_the_dictation() {
        let (iso, model, _) = setup(true);
        iso.put(CLIENT, &wav(5.0, 0.3)).unwrap();
        model.fail.store(true, Ordering::SeqCst);
        let audio = tone(16_000);
        assert_eq!(iso.apply(Some(CLIENT), audio.clone(), false), (audio, Outcome::Failed));
    }

    #[test]
    fn live_passes_follow_their_setting() {
        let (iso, model, _) = setup(false);
        iso.put(CLIENT, &wav(5.0, 0.3)).unwrap();
        assert_eq!(iso.apply(Some(CLIENT), tone(16_000), true).1, Outcome::Skipped);
        assert_eq!(iso.apply(Some(CLIENT), tone(16_000), false).1, Outcome::Applied);
        assert_eq!(*model.isolated.lock().unwrap(), 1);

        let (iso, _, _) = setup(true);
        iso.put(CLIENT, &wav(5.0, 0.3)).unwrap();
        assert_eq!(iso.apply(Some(CLIENT), tone(16_000), true).1, Outcome::Applied);
    }

    #[test]
    fn a_live_pass_gives_way_to_a_dictation() {
        let (iso, model, _) = setup(true);
        iso.put(CLIENT, &wav(5.0, 0.3)).unwrap();
        // While a dictation is isolating, a live pass does not start.
        {
            let _dictation = Waiting::new(&iso.dictations);
            let audio = tone(16_000);
            assert_eq!(iso.apply(Some(CLIENT), audio.clone(), true), (audio, Outcome::Stopped));
            assert_eq!(*model.isolated.lock().unwrap(), 0);
            // The dictation itself is never stopped.
            assert_eq!(iso.apply(Some(CLIENT), tone(16_000), false).1, Outcome::Applied);
        }
        assert_eq!(iso.dictations.load(Ordering::SeqCst), 0, "counted out again");
        assert_eq!(iso.apply(Some(CLIENT), tone(16_000), true).1, Outcome::Applied);
    }

    #[test]
    fn a_live_pass_already_running_stops_when_a_dictation_arrives() {
        /// A model during whose run a dictation turns up.
        struct Interrupted(Arc<AtomicUsize>);
        impl Isolate for Interrupted {
            fn enroll(&self, _: &[f32]) -> Result<VoiceHandle> {
                Ok(Arc::new(0usize))
            }
            fn isolate(&self, _: &VoiceHandle, audio: &[f32], stop: &dyn Fn() -> bool) -> Result<Vec<f32>> {
                assert!(!stop(), "nothing is waiting yet");
                self.0.fetch_add(1, Ordering::SeqCst);
                if stop() {
                    anyhow::bail!("stopped");
                }
                Ok(audio.to_vec())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let dictations = Arc::new(AtomicUsize::new(0));
        let mut iso =
            Isolation::new(Arc::new(Interrupted(dictations.clone())), SampleStore::new(dir.path().to_path_buf()), true);
        iso.dictations = dictations;
        iso.put(CLIENT, &wav(5.0, 0.3)).unwrap();
        let audio = tone(16_000);
        assert_eq!(iso.apply(Some(CLIENT), audio.clone(), true), (audio, Outcome::Stopped));
    }

    #[test]
    fn deleting_forgets_the_sample_and_the_voice() {
        let (iso, model, _) = setup(true);
        iso.put(CLIENT, &wav(5.0, 0.3)).unwrap();
        assert!(iso.delete(CLIENT).unwrap());
        assert!(!iso.delete(CLIENT).unwrap());
        assert_eq!(iso.status(CLIENT), None);
        assert_eq!(iso.apply(Some(CLIENT), tone(16_000), false).1, Outcome::NoSample);
        assert_eq!(*model.isolated.lock().unwrap(), 0);
    }

    #[test]
    fn a_keys_samples_are_forgotten_together_and_no_one_elses() {
        let (iso, _, dir) = setup(true);
        let mine = format!("aaaaaaaaaaaa{}", "1".repeat(52));
        iso.put(&mine, &wav(5.0, 0.3)).unwrap();
        iso.put(CLIENT, &wav(5.0, 0.3)).unwrap();
        assert_eq!(iso.forget_scope("aaaaaaaaaaaa").unwrap(), 1);
        assert_eq!(iso.status(&mine), None);
        assert_eq!(iso.apply(Some(&mine), tone(16_000), false).1, Outcome::NoSample);
        assert!(iso.status(CLIENT).is_some());
        assert!(dir.path().join(format!("{CLIENT}.wav")).exists());
    }
}
