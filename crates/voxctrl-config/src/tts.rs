//! Text-to-speech settings, per engine.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TtsEngine {
    #[default]
    Piper,
    Espeak,
    PocketTts,
    InflectMicro,
    #[serde(rename = "breeze_tts_2", alias = "breeze_tts2")]
    BreezeTts2,
    #[serde(rename = "vox_cpm_2", alias = "voxcpm2", alias = "vox_cpm2")]
    VoxCpm2,
    #[serde(rename = "kitten_tts_2", alias = "kitten_tts2", alias = "kittentts2")]
    KittenTts2,
    #[serde(rename = "reverb", alias = "reverb_tts", alias = "reverb-tts")]
    Reverb,
    /// Qwen3-TTS 0.6B Base (Alibaba Qwen), through audio.cpp's `qwen3_tts`
    /// family: ten languages, every voice cloned from a reference clip.
    #[serde(rename = "qwen3_tts", alias = "qwen3tts", alias = "qwen3-tts", alias = "qwen_tts")]
    Qwen3Tts,
    /// Phonon (Gradium), run in-process by the `ptts` crate: small, fast,
    /// English, streamed frame by frame.
    Phonon,
    /// NeuTTS Mini 1 (Neuphonic), run by `voxctrl-neutts-sidecar`: seven
    /// languages, small, clones from a short clip. Experimental.
    #[serde(rename = "neutts", alias = "neu_tts", alias = "neutts_mini")]
    NeuTts,
    /// Speak on the VoxCtrl server set as the Remote Speech Engine, with the
    /// engine and voice chosen there; this machine only plays the audio.
    Server,
}

/// How the TTS engine manages the memory of model-backed engines (currently
/// Inflect-Micro-v2, plus the resident `audiocpp_server` process behind the
/// audio.cpp-backed engines: Pocket-TTS, Breeze-TTS-2, VoxCPM2, Kitten TTS 2,
/// Reverb-TTS and Qwen3-TTS.
/// Piper and eSpeak shell out per utterance and hold nothing).
///
/// * `AlwaysLoaded` — once loaded, the model stays resident for the lifetime of
///   the TTS worker. Fastest, but the weights sit in RAM even when unused.
/// * `OnDemand` — the model is loaded the moment VoxCtrl knows it will be
///   needed, kept "primed" while it keeps getting used, and dropped again after
///   [`TtsConfig::idle_unload_secs`] of inactivity to give the memory back.
#[derive(Default, Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TtsMemoryMode {
    /// The default: existing installs keep the behaviour they already had;
    /// opting into the memory saving is a deliberate choice (it costs
    /// first-word latency).
    #[default]
    AlwaysLoaded,
    OnDemand,
}

/// 15 minutes — long enough that a back-and-forth conversation never pays the
/// reload cost twice, short enough that an idle session gives the RAM back.
pub const DEFAULT_TTS_IDLE_UNLOAD_SECS: u64 = 900;

fn default_tts_idle_unload_secs() -> u64 {
    DEFAULT_TTS_IDLE_UNLOAD_SECS
}

fn default_pocket_tts_voice() -> String {
    "alba".into()
}

fn default_breeze_tts_2_speaker_prompt() -> String {
    "A calm and clear female voice speaking at a natural pace".into()
}

fn default_tts_speed() -> f32 {
    1.0
}

fn default_tts_volume() -> f32 {
    1.0
}

/// The loudest [`TtsConfig::volume`] honoured: 150%. Past that, the louder
/// engines clip.
pub const MAX_TTS_VOLUME: f32 = 1.5;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PocketTtsConfig {
    /// Bundled reference voice name, e.g. "alba", "anna", "vera", "charles", "michael",
    /// or the filename stem of a custom clip dropped into `voice_dir`.
    #[serde(default = "default_pocket_tts_voice")]
    pub voice: String,
    /// Pre-warm model on startup so the first synthesis is instant
    #[serde(default)]
    pub prewarm: bool,
    /// Where this engine's token used to live, kept only so a config written
    /// before `tts.hf_token` existed can be migrated. Cleared once lifted, and
    /// never written back.
    #[serde(default, rename = "hf_token", skip_serializing_if = "Option::is_none")]
    pub legacy_hf_token: Option<String>,
    /// Directory scanned for custom voice clips (`<id>.wav`). Empty = platform default
    /// (`~/.local/share/voxctrl/cloned-tts-voices/`).
    #[serde(default)]
    pub voice_dir: String,
    /// Enable Vulkan GPU acceleration (via audio.cpp's `--backend vulkan`).
    /// Falls back to CPU whenever no usable Vulkan device can be opened.
    #[serde(default)]
    pub gpu: bool,
}

impl Default for PocketTtsConfig {
    fn default() -> Self {
        Self {
            voice: default_pocket_tts_voice(),
            prewarm: false,
            gpu: false,
            legacy_hf_token: None,
            voice_dir: String::new(),
        }
    }
}

/// Breeze-TTS-2 (BreezeBlue) — bilingual neural text-to-speech with natural-language
/// voice design speaker prompts. Model weights are gated on HuggingFace under a
/// non-commercial research license.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BreezeTts2Config {
    /// Voice selection mode: "prompt" (Voice Design) or "clone" (Cloned Voice Clip)
    #[serde(default = "default_breeze_voice_mode")]
    pub voice_mode: String,
    /// Selected cloned voice ID from the shared voice folder (e.g. "alba", "my_voice")
    #[serde(default = "default_breeze_tts_2_cloned_voice")]
    pub cloned_voice: String,
    /// Shared voice directory for custom clips (empty = platform default `~/.local/share/voxctrl/cloned-tts-voices/`)
    #[serde(default)]
    pub voice_dir: String,
    /// Text prompt describing the voice of the speaker (Voice Design)
    #[serde(default = "default_breeze_tts_2_speaker_prompt")]
    pub speaker_prompt: String,
    /// Directory containing model weights & tokenizer. Empty = platform default
    /// (`~/.local/share/voxctrl/models/breeze-tts-2/`).
    #[serde(default)]
    pub model_dir: String,
    /// Where this engine's token used to live; see
    /// [`PocketTtsConfig::legacy_hf_token`].
    #[serde(default, rename = "hf_token", skip_serializing_if = "Option::is_none")]
    pub legacy_hf_token: Option<String>,
    /// Pre-warm model on startup so the first synthesis is instant
    #[serde(default)]
    pub prewarm: bool,
    /// Enable Vulkan GPU acceleration (via audio.cpp's `--backend vulkan`). Falls
    /// back to CPU whenever no usable Vulkan device can be opened.
    #[serde(default)]
    pub gpu: bool,
}

fn default_breeze_voice_mode() -> String {
    "prompt".into()
}

fn default_breeze_tts_2_cloned_voice() -> String {
    "alba".into()
}

impl Default for BreezeTts2Config {
    fn default() -> Self {
        Self {
            voice_mode: default_breeze_voice_mode(),
            cloned_voice: default_breeze_tts_2_cloned_voice(),
            voice_dir: String::new(),
            speaker_prompt: default_breeze_tts_2_speaker_prompt(),
            model_dir: String::new(),
            legacy_hf_token: None,
            prewarm: false,
            gpu: false,
        }
    }
}

/// VoxCPM2 — neural text-to-speech with natural-language voice design speaker
/// prompts and reference voice cloning (including Ultimate Cloning with paired audio + transcript).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VoxCpm2Config {
    /// Voice selection mode: "prompt" (Voice Design) or "clone" (Voice Cloning)
    #[serde(default = "default_vox_cpm_2_voice_mode")]
    pub voice_mode: String,
    /// Selected cloned voice ID from the shared voice folder (e.g. "alba", "my_voice")
    #[serde(default = "default_vox_cpm_2_cloned_voice")]
    pub cloned_voice: String,
    /// Shared voice directory for custom clips (empty = platform default `~/.local/share/voxctrl/cloned-tts-voices/`)
    #[serde(default)]
    pub voice_dir: String,
    /// Text prompt describing speaker characteristics (for Voice Design)
    #[serde(default = "default_vox_cpm_2_speaker_prompt")]
    pub speaker_prompt: String,
    /// Enable Ultimate Cloning (requires reference audio + transcript in the same folder)
    #[serde(default)]
    pub ultimate_cloning: bool,
    /// Directory containing downloaded model weights & tokenizer. Empty = platform default
    /// (`~/.local/share/voxctrl/models/voxcpm2/`).
    #[serde(default)]
    pub model_dir: String,
    /// Pre-warm model on startup so first synthesis is instant
    #[serde(default)]
    pub prewarm: bool,
    /// Enable Vulkan GPU acceleration (via audio.cpp's `--backend vulkan`). Falls
    /// back to CPU whenever no usable Vulkan device can be opened.
    #[serde(default)]
    pub gpu: bool,
}

fn default_vox_cpm_2_voice_mode() -> String {
    "prompt".into()
}

fn default_vox_cpm_2_cloned_voice() -> String {
    "alba".into()
}

fn default_vox_cpm_2_speaker_prompt() -> String {
    "A calm young female voice speaking clearly with a gentle tone.".into()
}

impl Default for VoxCpm2Config {
    fn default() -> Self {
        Self {
            voice_mode: default_vox_cpm_2_voice_mode(),
            cloned_voice: default_vox_cpm_2_cloned_voice(),
            voice_dir: String::new(),
            speaker_prompt: default_vox_cpm_2_speaker_prompt(),
            ultimate_cloning: false,
            model_dir: String::new(),
            prewarm: false,
            gpu: false,
        }
    }
}

/// Kitten TTS 2 (KittenML / Stellon Labs) — a 1.7B-parameter multilingual
/// speech language model, run through audio.cpp's `kitten_tts2` family. It
/// has built-in preset voices (named in the GGUF) and clones from a 1–30 s
/// reference clip plus its exact transcript. Weights are under the Stellon
/// Labs Community License, not VoxCtrl's MIT license.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KittenTts2Config {
    /// Voice selection mode: "preset" (a voice built into the model) or
    /// "clone" (a reference clip from the shared voice folder).
    #[serde(default = "default_kitten_tts_2_voice_mode")]
    pub voice_mode: String,
    /// Built-in voice name, e.g. "Bruno", "Luna", "German". Case-sensitive —
    /// it must match a name in the downloaded model package.
    #[serde(default = "default_kitten_tts_2_voice")]
    pub voice: String,
    /// Clip ID from the shared voice folder, for "clone" mode. Needs a
    /// matching `<id>.txt` transcript next to `<id>.wav`.
    #[serde(default)]
    pub cloned_voice: String,
    /// Shared voice directory for custom clips (empty = platform default
    /// `~/.local/share/voxctrl/cloned-tts-voices/`).
    #[serde(default)]
    pub voice_dir: String,
    /// Sampling preset: "stable" (default, steadier delivery) or "expressive"
    /// (more varied, follows emotion tags like `[excited]` more readily).
    #[serde(default = "default_kitten_tts_2_preset")]
    pub preset: String,
    /// Directory holding the GGUF. Empty = platform default
    /// (`~/.local/share/voxctrl/models/kitten-tts-2/`).
    #[serde(default)]
    pub model_dir: String,
    /// Pre-warm model on startup so the first synthesis is instant
    #[serde(default)]
    pub prewarm: bool,
    /// Enable Vulkan GPU acceleration (via audio.cpp's `--backend vulkan`).
    /// audio.cpp has validated this family on CPU and CUDA only, so Vulkan is
    /// opt-in and still experimental here.
    #[serde(default)]
    pub gpu: bool,
}

fn default_kitten_tts_2_voice_mode() -> String {
    "preset".into()
}

fn default_kitten_tts_2_voice() -> String {
    "Bruno".into()
}

fn default_kitten_tts_2_preset() -> String {
    "stable".into()
}

/// Phonon 31m (Gradium) — a 31M-parameter English model run in-process by
/// the `ptts` crate on the CPU. Weights and voices are Apache 2.0. Voices
/// come from Gradium's catalog (`gradium/phonon-voices`), one small file each.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PhononConfig {
    /// A catalog voice name, e.g. "Easton", or "default" for the model's own.
    #[serde(default = "default_phonon_voice")]
    pub voice: String,
    /// Directory holding the checkpoint. Empty = platform default
    /// (`~/.local/share/voxctrl/models/phonon-31m-en/`).
    #[serde(default)]
    pub model_dir: String,
    /// CPU threads for synthesis. 0 = VoxCtrl's choice (two, which measured
    /// faster than four on a four-core machine).
    #[serde(default)]
    pub threads: u32,
    /// Pre-warm the model on startup so the first synthesis is instant.
    #[serde(default)]
    pub prewarm: bool,
}

fn default_phonon_voice() -> String {
    "default".into()
}

impl Default for PhononConfig {
    fn default() -> Self {
        Self { voice: default_phonon_voice(), model_dir: String::new(), threads: 0, prewarm: false }
    }
}

/// Reverb-TTS (Software Mansion) — a 297M-parameter zero-shot voice-cloning
/// model for English, German, French, Spanish, Italian, Polish and Portuguese,
/// run through audio.cpp's `reverb` family. Preset voices are built into the
/// GGUF; a clone needs the clip's exact transcript, like Kitten TTS 2.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReverbConfig {
    /// Voice selection mode: "preset" (a voice built into the model) or
    /// "clone" (a reference clip from the shared voice folder).
    #[serde(default = "default_reverb_voice_mode")]
    pub voice_mode: String,
    /// Built-in voice, e.g. "en_female_narrator" or "fr_female_standard".
    #[serde(default = "default_reverb_voice")]
    pub voice: String,
    /// Clip ID from the shared voice folder, for "clone" mode. Needs a
    /// matching `<id>.txt` transcript next to `<id>.wav`.
    #[serde(default)]
    pub cloned_voice: String,
    /// Shared voice directory for custom clips (empty = platform default
    /// `~/.local/share/voxctrl/cloned-tts-voices/`).
    #[serde(default)]
    pub voice_dir: String,
    /// Language of the text: "de", "en", "es", "fr", "it", "pl" or "pt".
    /// Empty = the preset voice's own language (English for a clone).
    #[serde(default)]
    pub language: String,
    /// Directory holding the GGUF. Empty = platform default
    /// (`~/.local/share/voxctrl/models/reverb-tts/`).
    #[serde(default)]
    pub model_dir: String,
    /// Pre-warm model on startup so the first synthesis is instant
    #[serde(default)]
    pub prewarm: bool,
    /// Enable Vulkan GPU acceleration (via audio.cpp's `--backend vulkan`).
    #[serde(default)]
    pub gpu: bool,
}

fn default_reverb_voice_mode() -> String {
    "preset".into()
}

fn default_reverb_voice() -> String {
    "en_female_narrator".into()
}

impl Default for ReverbConfig {
    fn default() -> Self {
        Self {
            voice_mode: default_reverb_voice_mode(),
            voice: default_reverb_voice(),
            cloned_voice: String::new(),
            voice_dir: String::new(),
            language: String::new(),
            model_dir: String::new(),
            prewarm: false,
            gpu: false,
        }
    }
}

/// Qwen3-TTS 0.6B Base (Alibaba Qwen) — a 0.6B-parameter multilingual model
/// for Chinese, English, Japanese, Korean, German, French, Russian,
/// Portuguese, Spanish and Italian, run through audio.cpp's `qwen3_tts`
/// family. The Base model has no voices of its own: every voice is cloned
/// from a reference clip. Weights are Apache 2.0.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Qwen3TtsConfig {
    /// A voice from the shared picker: a built-in clip ("alba", "anna",
    /// "vera", "charles", "michael") or a clip ID from the shared voice
    /// folder. A clip with a matching `<id>.txt` transcript is cloned in full;
    /// without one, only the speaker's timbre is taken from it.
    #[serde(default = "default_qwen3_tts_voice")]
    pub voice: String,
    /// Shared voice directory for custom clips (empty = platform default
    /// `~/.local/share/voxctrl/cloned-tts-voices/`).
    #[serde(default)]
    pub voice_dir: String,
    /// Language of the text: "zh", "en", "ja", "ko", "de", "fr", "ru", "pt",
    /// "es" or "it". Empty = the model works it out from the text.
    #[serde(default)]
    pub language: String,
    /// Directory holding the GGUF. Empty = platform default
    /// (`~/.local/share/voxctrl/models/qwen3-tts/`).
    #[serde(default)]
    pub model_dir: String,
    /// Pre-warm model on startup so the first synthesis is instant
    #[serde(default)]
    pub prewarm: bool,
    /// Enable Vulkan GPU acceleration (via audio.cpp's `--backend vulkan`).
    #[serde(default)]
    pub gpu: bool,
}

fn default_qwen3_tts_voice() -> String {
    "alba".into()
}

impl Default for Qwen3TtsConfig {
    fn default() -> Self {
        Self {
            voice: default_qwen3_tts_voice(),
            voice_dir: String::new(),
            language: String::new(),
            model_dir: String::new(),
            prewarm: false,
            gpu: false,
        }
    }
}

/// NeuTTS Mini 1 (Neuphonic) — a 37M-parameter model for English, French,
/// German, Spanish, Portuguese, Italian and Korean, run on the CPU by
/// `voxctrl-neutts-sidecar`. It has 17 voices and makes one from a clip and
/// the words said in it. Under the NeuTTS Open License 1.1.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NeuTtsConfig {
    /// Voice selection mode: "preset" (a voice that comes with it) or "clone"
    /// (a clip from the shared voice folder).
    #[serde(default = "default_neutts_voice_mode")]
    pub voice_mode: String,
    /// A voice that comes with it, e.g. "Amelia".
    #[serde(default = "default_neutts_voice")]
    pub voice: String,
    /// Clip ID from the shared voice folder, for "clone" mode. Needs a
    /// matching `<id>.txt` transcript next to `<id>.wav`.
    #[serde(default)]
    pub cloned_voice: String,
    /// Shared voice directory for custom clips (empty = platform default
    /// `~/.local/share/voxctrl/cloned-tts-voices/`).
    #[serde(default)]
    pub voice_dir: String,
    /// Language of the text: "en", "fr", "de", "es", "pt", "it" or "ko". For
    /// a clone, also the language spoken in the clip. Empty = the voice's own
    /// language (English for a clone).
    #[serde(default)]
    pub language: String,
    /// Directory holding the model. Empty = platform default
    /// (`~/.local/share/voxctrl/models/neutts-mini-1/`).
    #[serde(default)]
    pub model_dir: String,
    /// CPU threads for synthesis. 0 = VoxCtrl's choice (two).
    #[serde(default)]
    pub threads: u32,
    /// Pre-warm the model on startup so the first synthesis is instant.
    #[serde(default)]
    pub prewarm: bool,
}

fn default_neutts_voice_mode() -> String {
    "preset".into()
}

fn default_neutts_voice() -> String {
    "Amelia".into()
}

impl Default for NeuTtsConfig {
    fn default() -> Self {
        Self {
            voice_mode: default_neutts_voice_mode(),
            voice: default_neutts_voice(),
            cloned_voice: String::new(),
            voice_dir: String::new(),
            language: String::new(),
            model_dir: String::new(),
            threads: 0,
            prewarm: false,
        }
    }
}

impl Default for KittenTts2Config {
    fn default() -> Self {
        Self {
            voice_mode: default_kitten_tts_2_voice_mode(),
            voice: default_kitten_tts_2_voice(),
            cloned_voice: String::new(),
            voice_dir: String::new(),
            preset: default_kitten_tts_2_preset(),
            model_dir: String::new(),
            prewarm: false,
            gpu: false,
        }
    }
}

fn default_inflect_micro_seed() -> u64 {
    0
}

fn default_inflect_micro_noise_scale() -> f32 {
    0.667
}

/// Inflect-Micro-v2 (<https://huggingface.co/owensong/Inflect-Micro-v2>) — a
/// ~9.4M-parameter VITS-family model with a single fixed English voice, so
/// unlike Piper and Pocket-TTS there is no voice to pick. Speaking rate comes
/// from the shared [`TtsConfig::speed`]; what remains model-specific is the
/// sampling seed and the two VITS noise scales.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InflectMicroConfig {
    /// Directory holding the ONNX graphs and phoneme vocabulary. Empty = platform
    /// default (`~/.local/share/voxctrl/models/inflect-micro/`).
    #[serde(default)]
    pub model_dir: String,
    /// Seed for the stochastic duration predictor and latent sampling. The model
    /// is deterministic for a fixed seed, so a stable value keeps repeated
    /// synthesis of the same text identical.
    #[serde(default = "default_inflect_micro_seed")]
    pub seed: u64,
    /// Latent sampling temperature, fed to `decode.onnx` as `noise_scale`.
    /// Higher is more varied, lower is flatter. Valid range is 0.0 to 1.0.
    #[serde(default = "default_inflect_micro_noise_scale")]
    pub noise_scale: f32,
    /// Pre-warm the ONNX sessions on startup so the first synthesis is instant.
    #[serde(default)]
    pub prewarm: bool,
}

impl Default for InflectMicroConfig {
    fn default() -> Self {
        Self {
            model_dir: String::new(),
            seed: default_inflect_micro_seed(),
            noise_scale: default_inflect_micro_noise_scale(),
            prewarm: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TtsConfig {
    pub enabled: bool,
    pub engine: TtsEngine,
    /// Voice name for Piper, e.g. "en-us-lessac-medium"
    pub voice: String,
    /// Directory containing Piper voice files. Empty = platform default.
    #[serde(default)]
    pub voice_dir: String,
    /// Key(s) that stop TTS playback, e.g. ["KEY_ESC"]
    pub stop_key: Vec<String>,
    pub response_overlay: bool,
    #[serde(default = "default_tts_speed")]
    pub speed: f32,
    /// Playback volume for spoken output, as a multiplier: 0.0 is silent,
    /// 1.0 the engine's own level, up to [`MAX_TTS_VOLUME`]. Applied on this
    /// machine, so it covers the `server` engine too.
    #[serde(default = "default_tts_volume")]
    pub volume: f32,
    /// Enable GPU acceleration for Piper
    #[serde(default)]
    pub gpu: bool,
    /// The single HuggingFace access token for every gated model VoxCtrl
    /// downloads (Pocket-TTS and Breeze-TTS-2 today). One token, one place —
    /// entering it in Settings or in the setup wizard writes here.
    #[serde(default)]
    pub hf_token: Option<String>,
    #[serde(default)]
    pub pocket_tts: PocketTtsConfig,
    /// Whether a model-backed engine stays resident or is unloaded when idle.
    #[serde(default)]
    pub memory_mode: TtsMemoryMode,
    /// Idle time before the model is unloaded in [`TtsMemoryMode::OnDemand`].
    /// The countdown restarts every time the model is used or pre-loaded.
    #[serde(default = "default_tts_idle_unload_secs")]
    pub idle_unload_secs: u64,
    #[serde(default)]
    pub inflect_micro: InflectMicroConfig,
    #[serde(default)]
    pub breeze_tts_2: BreezeTts2Config,
    #[serde(default)]
    pub vox_cpm_2: VoxCpm2Config,
    #[serde(default)]
    pub kitten_tts_2: KittenTts2Config,
    #[serde(default)]
    pub reverb: ReverbConfig,
    #[serde(default)]
    pub qwen3_tts: Qwen3TtsConfig,
    #[serde(default)]
    pub phonon: PhononConfig,
    #[serde(default)]
    pub neutts: NeuTtsConfig,
    /// An `audiocpp_server` to run the audio.cpp engines with, in place of
    /// VoxCtrl's managed install (`~/.local/share/voxctrl/audiocpp/`) and
    /// PATH — for example one built from source with a model family no
    /// audio.cpp release has yet. Empty = the managed install, then PATH.
    #[serde(default)]
    pub audiocpp_server: String,
    /// With the `server` engine: which of the server's engines to speak
    /// with. Empty = the server's default.
    #[serde(default)]
    pub server_engine: String,
    /// With the `server` engine: a voice of that engine, or `custom:<name>`
    /// for one of this computer's own voice clips, which is uploaded to the
    /// server. Empty = the engine's default on the server.
    #[serde(default)]
    pub server_voice: String,
    #[serde(default)]
    pub snippets: std::collections::HashMap<String, String>,
}

impl Default for TtsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            // eSpeak-NG is a system package installed by the setup flow
            // (installer.rs) — it works immediately with no model download,
            // unlike Piper (needs a voice download) or Pocket-TTS (needs a
            // multi-hundred-MB gated model download).
            engine: TtsEngine::Espeak,
            voice: "en-us-lessac-medium".into(),
            voice_dir: String::new(),
            stop_key: vec!["KEY_ESC".into()],
            response_overlay: true,
            speed: 1.0,
            volume: 1.0,
            gpu: false,
            hf_token: None,
            pocket_tts: PocketTtsConfig::default(),
            memory_mode: TtsMemoryMode::default(),
            idle_unload_secs: DEFAULT_TTS_IDLE_UNLOAD_SECS,
            inflect_micro: InflectMicroConfig::default(),
            breeze_tts_2: BreezeTts2Config::default(),
            vox_cpm_2: VoxCpm2Config::default(),
            kitten_tts_2: KittenTts2Config::default(),
            reverb: ReverbConfig::default(),
            qwen3_tts: Qwen3TtsConfig::default(),
            phonon: PhononConfig::default(),
            neutts: NeuTtsConfig::default(),
            audiocpp_server: String::new(),
            server_engine: String::new(),
            server_voice: String::new(),
            snippets: {
                let mut map = std::collections::HashMap::new();
                map.insert("VoxCtrl".into(), "Voks Con-trol".into());
                map.insert("voxctrl".into(), "Voks Con-trol".into());
                map.insert("Vox Control".into(), "Voks Con-trol".into());
                map
            },
        }
    }
}

impl TtsConfig {
    /// [`Self::volume`] clamped to 0..=[`MAX_TTS_VOLUME`]; a NaN from a
    /// hand-edited file plays at the normal level rather than not at all.
    pub fn playback_volume(&self) -> f32 {
        if self.volume.is_nan() {
            1.0
        } else {
            self.volume.clamp(0.0, MAX_TTS_VOLUME)
        }
    }

    /// True when the model should be dropped after an idle period.
    pub fn unloads_when_idle(&self) -> bool {
        self.memory_mode == TtsMemoryMode::OnDemand
    }

    /// Idle window before unloading, clamped to a sane range. A zero or absurdly
    /// small value would thrash the loader (the model would be dropped between
    /// two sentences of the same reply), so the floor is 30s.
    pub fn idle_unload_duration(&self) -> std::time::Duration {
        const MIN_SECS: u64 = 30;
        std::time::Duration::from_secs(self.idle_unload_secs.max(MIN_SECS))
    }
}
