//! Phonon (Gradium) text-to-speech, run in-process by the `ptts` crate.
//!
//! Model: <https://huggingface.co/gradium/phonon-31m-en>, a 31M-parameter
//! English model built on Kyutai's Pocket TTS and the Mimi codec. Weights and
//! the voice catalog (<https://huggingface.co/gradium/phonon-voices>) are
//! Apache 2.0; the runtime is MIT or Apache 2.0. It needs no subprocess, no
//! downloaded runtime and no GPU, and it streams audio frame by frame (80 ms),
//! so the first words play while the rest is still being made.
//!
//! The checkpoint (about 65 MB) goes into `models/phonon-31m-en/`; each
//! catalog voice (about 256 KB) is fetched on first use into VoxCtrl's clip
//! cache. Both are pinned to one commit, the ones `ptts` itself defaults to.

use std::path::PathBuf;

use anyhow::{Context, Result};
use tracing::info;
use voxctrl_config::TtsConfig;

use crate::audiocpp::{self, resolve_model_dir};

pub const PHONON_SAMPLE_RATE: u32 = 24_000;
const MODEL_REPO: &str = "gradium/phonon-31m-en";
/// The commit `ptts` 0.8.5 pins as its default model.
const MODEL_REVISION: &str = "92741c5b07d085ff840e26fea8ce43110b87852f";
const MODEL_FILES: &[&str] = &["config.json", "tokenizer.json", "model.q8.gguf", "default-voice.safetensors"];
const VOICE_REPO: &str = "gradium/phonon-voices";
/// The catalog commit `ptts` 0.8.5 pins.
const VOICE_REVISION: &str = "a0637bef1714e5a42545a52932fedd71ed9ed522";
pub const PHONON_DOWNLOAD_BYTES: u64 = 65_100_000;
/// The model's own voice, from `default-voice.safetensors`.
pub const PHONON_DEFAULT_VOICE: &str = "default";
/// Two threads measured faster than four on a four-core machine (8.5x and
/// 5.5x real time), and leave the rest of the CPU to dictation.
const DEFAULT_THREADS: usize = 2;

pub const PHONON_LICENSE_NOTE: &str = "Phonon 31m and its voices are released by Gradium under the Apache 2.0 \
     license, free for personal and commercial use.";

/// One voice of Gradium's catalog.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct PhononVoice {
    pub name: &'static str,
    /// The catalog's voice ID: the file is `voices/<id>.safetensors`.
    pub id: &'static str,
    /// "US" or "UK".
    pub accent: &'static str,
    pub gender: &'static str,
}

const fn voice(name: &'static str, id: &'static str, accent: &'static str, gender: &'static str) -> PhononVoice {
    PhononVoice { name, id, accent, gender }
}

/// The catalog's English voices, as listed in its `voices.jsonl`.
pub static PHONON_VOICES: &[PhononVoice] = &[
    voice("Zoey", "NbpkqMVS3CJeq2j8", "US", "female"),
    voice("Juniper", "NIWIOv5vTi5eRMj8", "US", "female"),
    voice("Everly", "vjFyp2BcCyTlUmYb", "US", "female"),
    voice("Harper", "4SZHfMpw-p46Ywgs", "US", "female"),
    voice("Hadley", "bXwrkHhURL1VFJdG", "US", "female"),
    voice("Delia", "nGzMHMPAWGaJFHOo", "US", "female"),
    voice("Easton", "LMDIYE0Oa377Qh6Z", "US", "male"),
    voice("Micah", "40QrMVgAxFiUnP9f", "US", "male"),
    voice("Trevor", "0zLApsZfVLLNaEGl", "US", "male"),
    voice("Russell", "_6Aslh2DxfmnRLmP", "US", "male"),
    voice("Preston", "qIxlZ7Ei8KvWlyQH", "US", "male"),
    voice("Miles", "d9XCyhjo4JhkHF1d", "US", "male"),
    voice("Maeve", "6PWnV0Nq4wu7RVBT", "UK", "female"),
    voice("Freya", "GgfEkEJtxZR7gnpy", "UK", "female"),
    voice("Pippa", "uem82D50GRv2Dwma", "UK", "female"),
    voice("Elodie-Rose", "y9bQqIDnyxwqK01t", "UK", "female"),
    voice("Imogen", "gDT1nz7Ie36ZhL-C", "UK", "female"),
    voice("Lottie", "m9MxpY6IUGXtWp76", "UK", "female"),
    voice("Alfie", "X6NceqF285Gr04gb", "UK", "male"),
    voice("Hugh", "YyKcxPG7iIgS3jsK", "UK", "male"),
    voice("Edwin", "zUCxzrOrugTSis03", "UK", "male"),
    voice("Spencer", "JOW0vchyswkQUMDS", "UK", "male"),
    voice("Toby", "dME3IWyZBvmh1n1q", "UK", "male"),
    voice("Teddy", "Zn7g6NxLqXlJb7Qi", "UK", "male"),
];

pub fn phonon_voice(name: &str) -> Option<&'static PhononVoice> {
    PHONON_VOICES.iter().find(|v| v.name.eq_ignore_ascii_case(name))
}

/// A voice of the user's own, made from their recording by the account
/// service (Gradium) and kept in `voices/custom/<id>.safetensors` beside the
/// model: `custom:<id>`.
pub const PHONON_CUSTOM_PREFIX: &str = "custom:";

/// The id of a `custom:<id>` voice, if `voice` is one with a usable id.
pub fn phonon_custom_id(voice: &str) -> Option<&str> {
    let id = voice.trim().strip_prefix(PHONON_CUSTOM_PREFIX)?;
    (!id.is_empty() && id.len() <= 64 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'))
        .then_some(id)
}

/// Where the voice file of the user's own voice `id` is kept.
pub fn phonon_custom_voice_path(model_dir: &str, id: &str) -> PathBuf {
    resolve_phonon_dir(model_dir).join("voices").join("custom").join(format!("{id}.safetensors"))
}

/// The voice to speak with: the utterance's own, else the configured one,
/// else the model's. An unknown name is an error, not a silent fallback.
fn chosen_voice<'a>(config: &'a TtsConfig, requested: Option<&'a str>) -> Result<&'a str> {
    let name = requested.map(str::trim).filter(|v| !v.is_empty()).unwrap_or_else(|| config.phonon.voice.trim());
    if name.is_empty() || name.eq_ignore_ascii_case(PHONON_DEFAULT_VOICE) {
        return Ok(PHONON_DEFAULT_VOICE);
    }
    if name.starts_with(PHONON_CUSTOM_PREFIX) {
        return match phonon_custom_id(name) {
            Some(_) => Ok(name),
            None => anyhow::bail!("'{name}' is not a voice of yours. Pick one in TTS settings."),
        };
    }
    match phonon_voice(name) {
        Some(v) => Ok(v.name),
        None => anyhow::bail!("Phonon has no voice named '{name}'. Pick one in TTS settings."),
    }
}

fn voice_reference(v: &PhononVoice) -> String {
    format!("hf://{VOICE_REPO}/voices/{}.safetensors@{VOICE_REVISION}", v.id)
}

pub fn phonon_model_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("voxctrl").join("models").join("phonon-31m-en")
}

pub fn resolve_phonon_dir(model_dir: &str) -> PathBuf {
    resolve_model_dir(model_dir, phonon_model_dir)
}

/// Every checkpoint file is on disk. Voices are fetched when first used.
pub fn is_phonon_ready(model_dir: &str) -> bool {
    let dir = resolve_phonon_dir(model_dir);
    MODEL_FILES.iter().all(|f| dir.join(f).exists())
}

/// Downloads the checkpoint into `model_dir`, and `voice` when it is a
/// catalog voice. The repositories are public, so `hf_token` is optional.
pub async fn download_phonon_assets(model_dir: &str, voice: &str, hf_token: Option<String>) -> Result<()> {
    let dir = resolve_phonon_dir(model_dir);
    tokio::fs::create_dir_all(&dir).await.with_context(|| format!("create Phonon model dir {}", dir.display()))?;
    for file in MODEL_FILES {
        let dest = dir.join(file);
        if dest.exists() {
            continue;
        }
        info!("Downloading Phonon {file}...");
        audiocpp::download_hf_file(&format!("hf://{MODEL_REPO}/{file}@{MODEL_REVISION}"), &dest, hf_token.as_deref())
            .await
            .with_context(|| format!("download Phonon {file}"))?;
    }
    if let Some(v) = phonon_voice(voice) {
        audiocpp::resolve_hf_reference(&voice_reference(v), hf_token.as_deref())
            .await
            .with_context(|| format!("download the Phonon voice {}", v.name))?;
    }
    info!("Phonon assets ready in {}", dir.display());
    Ok(())
}

#[cfg(feature = "phonon")]
pub(crate) use model::PhononModel;

#[cfg(feature = "phonon")]
mod model {
    use std::collections::HashSet;
    use std::path::PathBuf;

    use anyhow::{Context, Result};
    use ptts::checkpoint::{Checkpoint, ResolveOptions};
    use ptts::preprocess::Lang;
    use ptts::synth::{DeviceKind, Quant, SpeechOptions, Synth};
    use tracing::info;
    use voxctrl_config::TtsConfig;

    use super::*;

    /// A loaded Phonon checkpoint, with the voices registered so far.
    pub struct PhononModel {
        synth: Synth,
        dir: PathBuf,
        voices: HashSet<String>,
    }

    impl PhononModel {
        pub(crate) fn load(config: &TtsConfig) -> Result<Self> {
            let cfg = &config.phonon;
            if !is_phonon_ready(&cfg.model_dir) {
                anyhow::bail!("Phonon model not found. Download it from TTS settings.");
            }
            let dir = resolve_phonon_dir(&cfg.model_dir);
            let threads = if cfg.threads == 0 { DEFAULT_THREADS } else { cfg.threads as usize };
            // Process-wide, and only this engine uses xn.
            xn::set_num_threads(threads);
            let started = std::time::Instant::now();
            let checkpoint = Checkpoint::resolve(&dir, ResolveOptions { quant: Quant::Q80, weights: None })
                .with_context(|| format!("open the Phonon checkpoint in {}", dir.display()))?;
            let mut synth = checkpoint.builder(Lang::En).device(DeviceKind::Cpu).build().context("load Phonon")?;
            checkpoint.register_voices(&mut synth);
            let voices = synth.voices().into_iter().collect();
            info!("Phonon loaded from {} in {:?} ({threads} threads)", dir.display(), started.elapsed());
            Ok(Self { synth, dir, voices })
        }

        pub(crate) fn is_for(&self, config: &TtsConfig) -> bool {
            self.dir == resolve_phonon_dir(&config.phonon.model_dir)
        }

        /// Options that speak in `voice`, registering it first if needed.
        fn options(&mut self, config: &TtsConfig, voice: &str) -> Result<SpeechOptions> {
            if let Some(id) = phonon_custom_id(voice) {
                if !self.voices.contains(voice) {
                    let path = phonon_custom_voice_path(&config.phonon.model_dir, id);
                    if !path.exists() {
                        anyhow::bail!("Your voice is still downloading from your account. Try again in a moment.");
                    }
                    self.synth.add_voice_file(voice, &path).with_context(|| format!("load your voice {id}"))?;
                    self.voices.insert(voice.to_string());
                }
            } else if voice != PHONON_DEFAULT_VOICE && !self.voices.contains(voice) {
                let v = phonon_voice(voice).expect("chosen_voice returns catalog names");
                let path =
                    crate::audiocpp::resolve_hf_reference_blocking(&voice_reference(v), config.hf_token.as_deref())
                        .with_context(|| format!("download the Phonon voice {voice}"))?;
                self.synth.add_voice_file(voice, &path).with_context(|| format!("load the Phonon voice {voice}"))?;
                self.voices.insert(voice.to_string());
            }
            Ok(if self.voices.contains(voice) {
                SpeechOptions::default().voice(voice)
            } else {
                SpeechOptions::default()
            })
        }

        /// Make the voice ready, so the first sentence does not pay for it.
        pub(crate) fn prime(&mut self, config: &TtsConfig) -> Result<()> {
            let voice = chosen_voice(config, None)?;
            let options = self.options(config, voice)?;
            self.synth.say_with(".", &options).map(|_| ()).context("prime Phonon")
        }

        /// Speak `text`, handing each piece of 24 kHz mono audio to `chunk`
        /// as it is made. `chunk` returns false to stop.
        pub(crate) fn stream(
            &mut self,
            config: &TtsConfig,
            text: &str,
            voice: Option<&str>,
            mut chunk: impl FnMut(Vec<f32>) -> bool,
        ) -> Result<()> {
            let voice = chosen_voice(config, voice)?;
            let options = self.options(config, voice)?;
            for pcm in self.synth.stream_with(text, &options).context("Phonon synthesis")? {
                let pcm = pcm.context("Phonon synthesis")?;
                if !chunk(pcm) {
                    break;
                }
            }
            Ok(())
        }
    }
}

/// Loads the model into `slot` unless the right one is already there, and
/// primes the configured voice.
#[cfg(feature = "phonon")]
pub(crate) fn ensure_phonon_loaded(config: &TtsConfig, slot: &mut Option<PhononModel>) -> Result<()> {
    if slot.as_ref().is_some_and(|m| m.is_for(config)) {
        return Ok(());
    }
    *slot = None;
    let mut model = PhononModel::load(config)?;
    model.prime(config)?;
    *slot = Some(model);
    Ok(())
}

/// Text in, a 16-bit WAV out, for the server.
#[cfg(feature = "phonon")]
pub(crate) fn synth_phonon(
    config: &TtsConfig,
    u: &crate::utterance::Utterance,
    slot: &mut Option<PhononModel>,
) -> Result<Vec<u8>> {
    ensure_phonon_loaded(config, slot)?;
    let model = slot.as_mut().expect("loaded above");
    let mut samples: Vec<f32> = Vec::new();
    model.stream(config, &prepare_text(&u.text), u.voice.as_deref(), |pcm| {
        samples.extend_from_slice(&pcm);
        true
    })?;
    let pcm: Vec<u8> =
        samples.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes()).collect();
    Ok(crate::synth::pcm16_to_wav(&pcm, PHONON_SAMPLE_RATE))
}

/// Text as Phonon should get it. Its own normalizer spells out numbers,
/// times and amounts, so this only trims.
fn prepare_text(text: &str) -> String {
    text.trim().to_string()
}

/// Speaks through `sink`, starting playback at the first piece of audio.
#[cfg(all(feature = "phonon", feature = "playback"))]
pub(crate) fn speak_phonon(
    config: &TtsConfig,
    u: &crate::utterance::Utterance,
    slot: &mut Option<PhononModel>,
    on_playback_start: &Option<crate::utterance::PlaybackStartCallback>,
    sink: &rodio::Sink,
    generation_counter: &std::sync::Arc<std::sync::atomic::AtomicU32>,
    generation: u32,
) -> Result<()> {
    use std::sync::atomic::Ordering;

    ensure_phonon_loaded(config, slot)?;
    if u.source_label.as_deref() == Some("prewarm") {
        return Ok(());
    }
    let text = prepare_text(&u.text);
    if text.is_empty() {
        return Ok(());
    }
    let model = slot.as_mut().expect("loaded above");
    let mut started = false;
    model.stream(config, &text, u.voice.as_deref(), |pcm| {
        // Checked before appending: a stop lands mid-generation, and
        // appending would restart a stopped sink.
        if generation_counter.load(Ordering::SeqCst) != generation {
            return false;
        }
        if !started {
            started = true;
            // Streamed: the length isn't known until the last piece.
            if let Some(ref cb) = on_playback_start {
                cb(None);
            }
        }
        sink.append(rodio::buffer::SamplesBuffer::new(1, PHONON_SAMPLE_RATE, pcm));
        true
    })?;
    sink.sleep_until_end();
    Ok(())
}

/// Without the `phonon` feature the engine is listed but cannot speak.
#[cfg(not(feature = "phonon"))]
pub(crate) type PhononModel = ();

#[cfg(not(feature = "phonon"))]
fn not_compiled() -> anyhow::Error {
    anyhow::anyhow!("This build of VoxCtrl was made without the Phonon engine. Choose another engine.")
}

#[cfg(not(feature = "phonon"))]
pub(crate) fn ensure_phonon_loaded(_config: &TtsConfig, _slot: &mut Option<PhononModel>) -> Result<()> {
    Err(not_compiled())
}

#[cfg(not(feature = "phonon"))]
pub(crate) fn synth_phonon(
    _config: &TtsConfig,
    _u: &crate::utterance::Utterance,
    _slot: &mut Option<PhononModel>,
) -> Result<Vec<u8>> {
    Err(not_compiled())
}

#[cfg(all(not(feature = "phonon"), feature = "playback"))]
pub(crate) fn speak_phonon(
    _config: &TtsConfig,
    _u: &crate::utterance::Utterance,
    _slot: &mut Option<PhononModel>,
    _on_playback_start: &Option<crate::utterance::PlaybackStartCallback>,
    _sink: &rodio::Sink,
    _generation_counter: &std::sync::Arc<std::sync::atomic::AtomicU32>,
    _generation: u32,
) -> Result<()> {
    Err(not_compiled())
}

/// Whether this build can speak with Phonon.
pub const PHONON_COMPILED: bool = cfg!(feature = "phonon");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_lives_in_its_own_folder() {
        assert!(phonon_model_dir().ends_with("phonon-31m-en"));
        assert_eq!(resolve_phonon_dir(""), phonon_model_dir());
        assert_eq!(resolve_phonon_dir("/tmp/phonon"), PathBuf::from("/tmp/phonon"));
    }

    #[test]
    fn an_empty_folder_is_not_ready() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_phonon_ready(dir.path().to_str().unwrap()));
        for f in MODEL_FILES {
            std::fs::write(dir.path().join(f), b"x").unwrap();
        }
        assert!(is_phonon_ready(dir.path().to_str().unwrap()));
    }

    #[test]
    fn the_voice_comes_from_the_utterance_then_the_config_then_the_model() {
        let mut config = TtsConfig::default();
        assert_eq!(chosen_voice(&config, None).unwrap(), PHONON_DEFAULT_VOICE);
        config.phonon.voice = "easton".into();
        assert_eq!(chosen_voice(&config, None).unwrap(), "Easton");
        assert_eq!(chosen_voice(&config, Some("Maeve")).unwrap(), "Maeve");
        assert_eq!(chosen_voice(&config, Some("  ")).unwrap(), "Easton");
        assert!(chosen_voice(&config, Some("Nobody")).is_err());
        assert_eq!(chosen_voice(&config, Some("custom:Gv0ice_1")).unwrap(), "custom:Gv0ice_1");
        assert!(chosen_voice(&config, Some("custom:../x")).is_err());
    }

    #[test]
    fn own_voices_are_kept_beside_the_model() {
        assert_eq!(phonon_custom_id("custom:abc-1"), Some("abc-1"));
        assert_eq!(phonon_custom_id("custom:"), None);
        assert_eq!(phonon_custom_id("custom:a/b"), None);
        assert_eq!(phonon_custom_id("Maeve"), None);
        assert_eq!(phonon_custom_voice_path("/m", "abc"), PathBuf::from("/m/voices/custom/abc.safetensors"));
    }

    #[test]
    fn voices_are_pinned_catalog_files() {
        let v = phonon_voice("Easton").unwrap();
        assert_eq!(
            voice_reference(v),
            "hf://gradium/phonon-voices/voices/LMDIYE0Oa377Qh6Z.safetensors@a0637bef1714e5a42545a52932fedd71ed9ed522"
        );
        let names: HashSet<_> = PHONON_VOICES.iter().map(|v| v.name.to_lowercase()).collect();
        assert_eq!(names.len(), PHONON_VOICES.len(), "voice names are unique");
    }

    use std::collections::HashSet;
}
