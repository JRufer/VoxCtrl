//! Qwen3-TTS neural text-to-speech engine support, via the shared audio.cpp
//! runtime (see `audiocpp.rs`) and its `qwen3_tts` family.
//!
//! Model: <https://huggingface.co/Qwen/Qwen3-TTS-12Hz-0.6B-Base> by Alibaba's
//! Qwen team — a 0.6B-parameter multi-codebook speech language model with its
//! own 12 Hz audio codec, for Chinese, English, Japanese, Korean, German,
//! French, Russian, Portuguese, Spanish and Italian. VoxCtrl downloads the
//! audio.cpp GGUF conversion (generator and codec in one file) from the
//! ungated `audio-cpp/audio.cpp-gguf` mirror. Weights are Apache 2.0.
//!
//! The Base model has no voices of its own: every voice is cloned from a
//! reference clip. VoxCtrl uses the shared voice picker — the built-in
//! `hf://` clips (Alba, Anna, ...) or a clip in the shared voice folder. With
//! the clip's exact transcript next to it (`<id>.txt`), the clip is cloned in
//! full (audio.cpp's in-context mode); without one, `x_vector_only_mode` takes
//! only the speaker embedding from it, which needs no transcript.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use tracing::info;
use voxctrl_config::{Qwen3TtsConfig, TtsConfig};

use crate::audiocpp::{
    self, resolve_hf_reference_blocking, resolve_model_dir, AudioCppRuntime, AudioCppSession, SpeakRequest, SpeakerRef,
};
use crate::pocket::resolve_wav_reference_clip;
use crate::utterance::{PlaybackCallback, Utterance};

pub const QWEN3_TTS_SAMPLE_RATE: u32 = 24_000;
const QWEN3_TTS_GGUF_REPO: &str = "audio-cpp/audio.cpp-gguf";
const QWEN3_TTS_GGUF_FILE: &str = "Qwen3-TTS-12Hz-0.6B-Base-GGUF/qwen3-tts-12hz-0.6b-base-q8_0.gguf";
const QWEN3_TTS_MODEL_FILENAME: &str = "qwen3-tts-12hz-0.6b-base-q8_0.gguf";
pub const QWEN3_TTS_DOWNLOAD_BYTES: u64 = 1_991_217_728;

/// Shown by Settings and the setup wizard before a Qwen3-TTS download, and on
/// the About tab. Apache 2.0 needs no warning; cloning still deserves one.
pub const QWEN3_TTS_LICENSE_NOTE: &str = "Qwen3-TTS model weights by Alibaba's Qwen team are released under the \
     Apache 2.0 license, free for commercial use. Clone only voices you have the right to use, and tell \
     listeners when speech is synthetic.";

/// The languages Qwen3-TTS speaks, as audio.cpp's `language` option takes them.
pub const QWEN3_TTS_LANGUAGES: &[&str] = &["zh", "en", "ja", "ko", "de", "fr", "ru", "pt", "es", "it"];

/// The built-in voices: the shared picker's reference clips (Kyutai's
/// `tts-voices`, fetched once on first use), the same five Breeze-TTS-2 and
/// VoxCPM2 clone from.
pub const QWEN3_TTS_VOICES: &[&str] = &["alba", "anna", "vera", "charles", "michael"];

/// The shared picker's default voice, a built-in clip.
const DEFAULT_VOICE: &str = "alba";

pub fn qwen3_tts_model_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("voxctrl").join("models").join("qwen3-tts")
}

pub fn resolve_qwen3_tts_dir(model_dir: &str) -> PathBuf {
    resolve_model_dir(model_dir, qwen3_tts_model_dir)
}

fn model_file(model_dir: &str) -> PathBuf {
    resolve_qwen3_tts_dir(model_dir).join(QWEN3_TTS_MODEL_FILENAME)
}

/// Ready means the model is on disk *and* a runtime that can run it is
/// installed: VoxCtrl's own at the pinned release, or one the user supplied
/// (trusted, as VoxCtrl can't know what it supports). An outdated managed
/// install is replaced by the Download button without re-fetching the model.
pub fn is_qwen3_tts_ready(model_dir: &str) -> bool {
    model_file(model_dir).exists() && runtime_can_run_qwen3(audiocpp::audiocpp_runtime())
}

fn runtime_can_run_qwen3(runtime: AudioCppRuntime) -> bool {
    matches!(
        runtime,
        AudioCppRuntime::Current | AudioCppRuntime::System | AudioCppRuntime::Custom | AudioCppRuntime::Bundled
    )
}

/// Downloads the Qwen3-TTS GGUF into `model_dir`, installing or upgrading the
/// managed audio.cpp runtime first (left alone when `tts.audiocpp_server` is
/// set). The repository is not gated; `hf_token` is accepted for parity.
pub async fn download_qwen3_tts_assets(model_dir: &str, hf_token: Option<String>) -> Result<()> {
    audiocpp::ensure_audiocpp_runtime().await?;

    let dir = resolve_qwen3_tts_dir(model_dir);
    tokio::fs::create_dir_all(&dir).await.with_context(|| format!("create qwen3-tts model dir {}", dir.display()))?;

    let dest = dir.join(QWEN3_TTS_MODEL_FILENAME);
    if !dest.exists() {
        info!("Downloading Qwen3-TTS model ({QWEN3_TTS_GGUF_FILE}, ~2.0 GB)...");
        audiocpp::download_hf_file(
            &format!("hf://{QWEN3_TTS_GGUF_REPO}/{QWEN3_TTS_GGUF_FILE}"),
            &dest,
            hf_token.as_deref(),
        )
        .await
        .context("download qwen3-tts model")?;
    }

    info!("Qwen3-TTS assets ready in {}", dir.display());
    Ok(())
}

fn read_voice_transcript_file(wav_path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(wav_path.with_extension("txt")).ok()?;
    let trimmed = content.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn voice(cfg: &Qwen3TtsConfig) -> &str {
    let v = cfg.voice.trim();
    if v.is_empty() {
        DEFAULT_VOICE
    } else {
        v
    }
}

/// The configured language when it is one Qwen3-TTS speaks; otherwise `None`,
/// and the model works the language out from the text.
fn language(cfg: &Qwen3TtsConfig) -> Option<&str> {
    let configured = cfg.language.trim();
    QWEN3_TTS_LANGUAGES.contains(&configured).then_some(configured)
}

/// The reference clip for the selected voice, and its transcript when one sits
/// next to it.
fn resolve_reference(cfg: &Qwen3TtsConfig, hf_token: Option<&str>) -> Result<(PathBuf, Option<String>)> {
    let voice_id = voice(cfg);
    let reference = resolve_wav_reference_clip(voice_id, &cfg.voice_dir)
        .ok_or_else(|| anyhow::anyhow!("Qwen3-TTS voice '{voice_id}' was not found in the voice folder."))?;
    let path = resolve_hf_reference_blocking(&reference, hf_token).context("resolve Qwen3-TTS reference voice clip")?;
    let transcript = read_voice_transcript_file(&path);
    Ok((path, transcript))
}

/// The `options` VoxCtrl sends for this family: the language when set, and
/// speaker-embedding-only cloning when the clip has no transcript (in-context
/// cloning needs one).
fn request_options(cfg: &Qwen3TtsConfig, has_transcript: bool) -> Vec<(&str, &str)> {
    let mut options = Vec::new();
    if let Some(language) = language(cfg) {
        options.push(("language", language));
    }
    if !has_transcript {
        options.push(("x_vector_only_mode", "true"));
    }
    options
}

fn ensure_session<'a>(config: &TtsConfig, session: &'a mut Option<AudioCppSession>) -> Result<&'a AudioCppSession> {
    let cfg = &config.qwen3_tts;
    if !model_file(&cfg.model_dir).exists() {
        anyhow::bail!("Qwen3-TTS model not found. Download it from TTS settings.");
    }
    // Before the check below, so an out-of-date runtime is replaced rather
    // than reported, whenever it can be.
    audiocpp::upgrade_outdated_runtime_blocking();
    if audiocpp::audiocpp_runtime() == AudioCppRuntime::Outdated {
        anyhow::bail!(
            "Qwen3-TTS needs a newer audio.cpp runtime ({}). Click Download in TTS settings to update it.",
            audiocpp::AUDIOCPP_RELEASE_VERSION
        );
    }
    // The GGUF itself, not its folder, so a second conversion dropped next to
    // it can't make the folder ambiguous to audio.cpp.
    AudioCppSession::ensure(session, audiocpp::FAMILY_QWEN3_TTS, &model_file(&cfg.model_dir), cfg.gpu)?;
    Ok(session.as_ref().expect("ensure() fills the session"))
}

fn synthesize(config: &TtsConfig, session: &AudioCppSession, text: &str) -> Result<Vec<u8>> {
    let cfg = &config.qwen3_tts;
    let (clip, transcript) = resolve_reference(cfg, config.hf_token.as_deref())?;
    let options = request_options(cfg, transcript.is_some());
    session.speak(&SpeakRequest {
        text,
        speaker: Some(SpeakerRef::Clone(&clip)),
        reference_text: transcript.as_deref(),
        options: &options,
    })
}

/// Ensures a resident audio.cpp session is loaded and warm for Qwen3-TTS.
/// Called from `TtsCommand::Preload` — the server loads lazily, so only a real
/// (short) request actually pulls the weights into memory.
pub(crate) fn ensure_qwen3_tts_loaded(config: &TtsConfig, session: &mut Option<AudioCppSession>) -> Result<()> {
    let s = ensure_session(config, session)?;
    synthesize(config, s, "Hi.")?;
    Ok(())
}

/// Called from `TtsEngineWorker::run` when `config.engine == TtsEngine::Qwen3Tts`.
/// The session persists across calls (keeping the model loaded) for the
/// worker's lifetime, or until idle-unload drops it.
pub(crate) fn synth_qwen3_tts(
    config: &TtsConfig,
    u: &Utterance,
    session: &mut Option<AudioCppSession>,
) -> Result<Vec<u8>> {
    let cfg = &config.qwen3_tts;
    let s = ensure_session(config, session)?;

    info!(
        "Synthesizing text with Qwen3-TTS (voice={}, language={}, gpu={})...",
        voice(cfg),
        language(cfg).unwrap_or("auto"),
        cfg.gpu
    );
    let text = if u.text.trim().is_empty() { "Hi." } else { u.text.as_str() };
    synthesize(config, s, text)
}

/// [`synth_qwen3_tts`], then played on `sink`. A pre-warm utterance is
/// synthesized, to load the model, and not played.
#[cfg(feature = "playback")]
pub(crate) fn speak_qwen3_tts(
    config: &TtsConfig,
    u: &Utterance,
    session: &mut Option<AudioCppSession>,
    on_playback_start: &Option<PlaybackCallback>,
    sink: &rodio::Sink,
    _generation_counter: &Arc<std::sync::atomic::AtomicU32>,
    _generation: u32,
) -> Result<()> {
    let is_prewarm = u.source_label.as_deref() == Some("prewarm");
    let audio = synth_qwen3_tts(config, u, session)?;
    if is_prewarm {
        return Ok(());
    }
    if let Some(ref cb) = on_playback_start {
        cb();
    }
    audiocpp::play_wav_bytes(sink, audio)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_qwen3_tts_model_dir() {
        assert!(qwen3_tts_model_dir().ends_with("qwen3-tts"));
        assert_eq!(resolve_qwen3_tts_dir(""), qwen3_tts_model_dir());
        assert_eq!(resolve_qwen3_tts_dir("/tmp/qwen"), PathBuf::from("/tmp/qwen"));
    }

    #[test]
    fn test_not_ready_without_the_model() {
        let dir = tempdir().unwrap();
        assert!(!is_qwen3_tts_ready(dir.path().to_str().unwrap()));
    }

    #[test]
    fn test_only_a_current_system_or_custom_runtime_can_run_qwen3() {
        assert!(runtime_can_run_qwen3(AudioCppRuntime::Current));
        assert!(runtime_can_run_qwen3(AudioCppRuntime::System));
        assert!(runtime_can_run_qwen3(AudioCppRuntime::Custom));
        assert!(runtime_can_run_qwen3(AudioCppRuntime::Bundled));
        assert!(!runtime_can_run_qwen3(AudioCppRuntime::Outdated));
        assert!(!runtime_can_run_qwen3(AudioCppRuntime::Missing));
    }

    #[test]
    fn test_blank_voice_falls_back_to_the_default() {
        assert_eq!(voice(&Qwen3TtsConfig::default()), DEFAULT_VOICE);
        let blank = Qwen3TtsConfig { voice: "  ".into(), ..Default::default() };
        assert_eq!(voice(&blank), DEFAULT_VOICE);
        assert!(QWEN3_TTS_VOICES.contains(&DEFAULT_VOICE));
        let empty = tempdir().unwrap();
        for v in QWEN3_TTS_VOICES {
            let clip = resolve_wav_reference_clip(v, empty.path().to_str().unwrap());
            assert!(clip.is_some_and(|c| c.starts_with("hf://")), "{v} is a built-in clip");
        }
    }

    #[test]
    fn test_language_is_sent_only_when_qwen_speaks_it() {
        let mut cfg = Qwen3TtsConfig::default();
        assert_eq!(language(&cfg), None);
        cfg.language = "ja".into();
        assert_eq!(language(&cfg), Some("ja"));
        cfg.language = "nl".into();
        assert_eq!(language(&cfg), None);
    }

    #[test]
    fn test_options_use_speaker_embedding_only_without_a_transcript() {
        let cfg = Qwen3TtsConfig::default();
        assert_eq!(request_options(&cfg, false), vec![("x_vector_only_mode", "true")]);
        assert!(request_options(&cfg, true).is_empty());
        let german = Qwen3TtsConfig { language: "de".into(), ..Default::default() };
        assert_eq!(request_options(&german, true), vec![("language", "de")]);
    }

    #[test]
    fn test_custom_clip_with_and_without_transcript() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("me.wav"), b"RIFF").unwrap();
        let cfg = Qwen3TtsConfig {
            voice: "me".into(),
            voice_dir: dir.path().to_string_lossy().into_owned(),
            ..Default::default()
        };
        let (path, transcript) = resolve_reference(&cfg, None).unwrap();
        assert!(path.ends_with("me.wav"));
        assert_eq!(transcript, None);
        std::fs::write(dir.path().join("me.txt"), "  Hello, this is me.\n").unwrap();
        let (_, transcript) = resolve_reference(&cfg, None).unwrap();
        assert_eq!(transcript.as_deref(), Some("Hello, this is me."));
    }

    #[test]
    fn test_unknown_voice_is_an_error() {
        let dir = tempdir().unwrap();
        let cfg = Qwen3TtsConfig {
            voice: "nobody".into(),
            voice_dir: dir.path().to_string_lossy().into_owned(),
            ..Default::default()
        };
        let err = resolve_reference(&cfg, None).unwrap_err().to_string();
        assert!(err.contains("not found"), "{err}");
    }
}
