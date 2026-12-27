//! `server.toml`: where the server listens, the key clients present, and
//! which speech model it runs.
//!
//! The file is TOML rather than the desktop app's JSON because a person edits
//! it by hand, over SSH, on a machine with no Settings window. Every value can
//! also be set through a `VOXCTRL_SERVER_*` environment variable, which is how
//! a container is configured without mounting a file at all.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use voxctrl_config::{AppConfig, BackendChoice, CohereConfig, MoonshineConfig, ParakeetConfig, WhisperCppConfig};

/// Port chosen to stay clear of the ones a speech box usually already has in
/// use (8000 and 8080 for other model servers, 11434 for Ollama).
pub const DEFAULT_BIND: &str = "0.0.0.0:8787";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ServerConfig {
    /// Address and port to listen on.
    pub bind: String,
    /// The key clients send as `Authorization: Bearer <key>`. Left empty, one
    /// is generated on first start and written back to this file.
    pub api_key: String,
    /// `false` accepts requests with no key. Only for a trusted network: the
    /// requests are recordings of someone's microphone.
    pub require_api_key: bool,
    /// The token for the admin API (`/admin/v1/keys`), which makes and
    /// revokes per-user keys. Empty = no admin API (the default): the server
    /// has only the one key above, as before.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub admin_token: String,
    /// Where the admin API, `/metrics` and the `/status` page listen, e.g.
    /// `127.0.0.1:8789` or a tailnet address. Set, they are no longer served
    /// on `bind`, so the public port answers only clients. Empty = on `bind`
    /// as before (the server warns at start).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub admin_bind: String,
    /// The address clients reach this server at when it is behind a proxy
    /// that does HTTPS for it (Tailscale serve, Caddy), e.g.
    /// `https://vox.example.ts.net`. Given to clients with each key the admin
    /// API makes. Empty = built from `public_host` and the port.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub public_url: String,
    /// Largest upload accepted, in megabytes. 16 kHz mono 16-bit audio is
    /// about 2 MB a minute.
    pub max_upload_mb: u64,
    pub engine: ServerEngineConfig,
    pub cleanup: CleanupConfig,
    /// Text-to-speech for clients whose TTS engine is "VoxCtrl server". The
    /// same settings as the `tts` section of the app's own config; off until
    /// `enabled` is set. Left out of a file the server writes while it is
    /// untouched, so a generated `server.toml` is not filled with defaults.
    #[serde(skip_serializing_if = "tts_untouched")]
    pub tts: voxctrl_config::TtsConfig,
    pub speech: SpeechConfig,
    /// On for a new install (no `server.toml` yet). A file written before
    /// 0.9.19 that has no `[tls]` section keeps serving plain HTTP, so an
    /// upgrade never disconnects the clients already set up against it.
    #[serde(default = "TlsConfig::existing_file")]
    pub tls: TlsConfig,
    pub llm: LlmConfig,
    /// An AI agent clients can talk to by voice. Off by default; left out of a
    /// file the server writes while it is untouched.
    #[serde(skip_serializing_if = "agent_untouched")]
    pub agent: AgentConfig,
    /// The name or IP address clients use to reach this machine, put into the
    /// pairing code so a client need not type it. Empty = work it out, which
    /// a server in a container cannot do.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub public_host: String,
    /// Keep only the enrolled user's voice before transcribing. Off by
    /// default; left out of a file the server writes while it is untouched.
    #[serde(skip_serializing_if = "isolation_untouched")]
    pub voice_isolation: VoiceIsolationConfig,
    /// How many requests run at once and how many may wait (docs/server.md
    /// "Capacity"). Left out of a file the server writes while it is
    /// untouched.
    #[serde(skip_serializing_if = "capacity_untouched")]
    pub capacity: CapacityConfig,
}

/// How much work the server takes on at once. The defaults are the server
/// as it was before this section existed: one copy of each model, eight
/// dictations waiting at most.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CapacityConfig {
    /// Copies of the speech recognition model to load. Each runs one request
    /// at a time; each takes the model's memory again (GPU memory on a GPU).
    pub transcription_workers: usize,
    /// Copies of the text-to-speech engine to run, likewise.
    pub speech_workers: usize,
    /// Most requests that may wait for a worker, per worker. Past it the
    /// server answers 503 with `Retry-After`.
    pub max_waiting_per_worker: usize,
    /// Most requests one key (or, with the server's own key, one client) may
    /// have waiting at once. Past it: 429 with `Retry-After`.
    pub max_waiting_per_key: usize,
    /// Seconds a request may wait for a worker before it is given up (503).
    pub max_wait_secs: u64,
    /// With the model on the CPU, run a request on the cores no other
    /// request is using, not only on its copy's fixed share (`cores.rs`).
    pub lend_idle_cores: bool,
    /// Live text: the longest stretch of a recording, in seconds, that is
    /// transcribed again for each live clip; the text before it is kept
    /// (`live_tail.rs`). 0 transcribes every live clip whole.
    pub live_tail_secs: u64,
}

/// More copies than this is a typo, not a plan: each is a whole model.
pub const MAX_WORKERS: usize = 256;

impl Default for CapacityConfig {
    fn default() -> Self {
        Self {
            transcription_workers: 1,
            speech_workers: 1,
            max_waiting_per_worker: crate::engine::MAX_WAITING_DICTATIONS,
            max_waiting_per_key: 4,
            max_wait_secs: 30,
            lend_idle_cores: true,
            live_tail_secs: 10,
        }
    }
}

impl CapacityConfig {
    /// The queue limits for a pool of `workers`.
    pub fn limits(&self, workers: usize) -> crate::queue::Limits {
        let workers = workers.clamp(1, MAX_WORKERS);
        crate::queue::Limits {
            workers,
            max_waiting: self.max_waiting_per_worker.saturating_mul(workers),
            max_waiting_per_key: self.max_waiting_per_key.max(1),
            max_wait: std::time::Duration::from_secs(self.max_wait_secs.max(1)),
        }
    }
}

fn capacity_untouched(cfg: &CapacityConfig) -> bool {
    *cfg == CapacityConfig::default()
}

/// Voice isolation: before the speech model runs, remove every voice but the
/// one a client enrolled (docs/voice-isolation.md). The model (VoxLock) is
/// downloaded and loaded at startup only when this is on.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
///
/// Only the keys that differ from the defaults are written back to the file,
/// so `--voice-isolation on` leaves a one-line section and a later release's
/// better default is not pinned by a value nobody chose.
pub struct VoiceIsolationConfig {
    pub enabled: bool,
    /// Run the model on the GPU when this server was built with a GPU
    /// provider (CUDA or WebGPU); otherwise, and if it fails to start, on
    /// the CPU.
    #[serde(skip_serializing_if = "is_true")]
    pub gpu: bool,
    /// `auto` (the default: `fp32` on a GPU, `int8` on the CPU), `int8`
    /// (74 MB), `int8-full`, `fp16` or `fp32` (94 MB).
    #[serde(skip_serializing_if = "is_auto_precision")]
    pub precision: String,
    /// CPU threads one isolation may use; 0 (the default) uses this
    /// machine's cores, at most 4. Isolation runs before the speech model,
    /// not beside it, so the cores are free when it needs them.
    #[serde(skip_serializing_if = "is_zero")]
    pub threads: usize,
    /// Isolate live-text passes too, not only dictations: `auto` (the
    /// default) only when the model runs on a GPU, `true` or `false`. Each
    /// live pass isolates the whole recording so far, which on a CPU keeps it
    /// busy for as long as someone talks and slows their dictation down.
    /// Dictations are always isolated.
    #[serde(skip_serializing_if = "is_auto_live")]
    pub live: LiveIsolation,
}

/// Whether live-text passes are isolated: `live = "auto" | true | false`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LiveIsolation {
    /// Only when the model runs on a GPU.
    #[default]
    Auto,
    On,
    Off,
}

impl LiveIsolation {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "1" | "true" | "yes" | "on" => Some(Self::On),
            "0" | "false" | "no" | "off" => Some(Self::Off),
            _ => None,
        }
    }

    /// Whether live passes are isolated, given where the model runs.
    pub fn applies(self, on_gpu: bool) -> bool {
        match self {
            Self::Auto => on_gpu,
            Self::On => true,
            Self::Off => false,
        }
    }
}

impl Serialize for LiveIsolation {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Auto => s.serialize_str("auto"),
            Self::On => s.serialize_bool(true),
            Self::Off => s.serialize_bool(false),
        }
    }
}

impl<'de> Deserialize<'de> for LiveIsolation {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Bool(bool),
            Text(String),
        }
        match Raw::deserialize(d)? {
            Raw::Bool(true) => Ok(Self::On),
            Raw::Bool(false) => Ok(Self::Off),
            Raw::Text(t) => Self::parse(&t)
                .ok_or_else(|| serde::de::Error::custom(format!("live must be \"auto\", true or false, got \"{t}\""))),
        }
    }
}

/// The precisions the model comes in, as `precision` spells them.
pub const ISOLATION_PRECISIONS: [&str; 5] = ["auto", "int8", "int8-full", "fp16", "fp32"];

impl Default for VoiceIsolationConfig {
    fn default() -> Self {
        Self { enabled: false, gpu: true, precision: "auto".into(), threads: 0, live: LiveIsolation::Auto }
    }
}

fn is_true(v: &bool) -> bool {
    *v
}

fn is_zero(v: &usize) -> bool {
    *v == 0
}

fn is_auto_precision(v: &String) -> bool {
    v == "auto"
}

fn is_auto_live(v: &LiveIsolation) -> bool {
    *v == LiveIsolation::Auto
}

fn isolation_untouched(cfg: &VoiceIsolationConfig) -> bool {
    *cfg == VoiceIsolationConfig::default()
}

/// Encryption between clients and this server.
///
/// On for a new install since 0.9.19. Turning it on for an existing server
/// means pairing each client again, so a `server.toml` from an earlier release
/// that does not mention it is left as it was (see [`TlsConfig::existing_file`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TlsConfig {
    /// `true` serves HTTPS only, with a certificate the server makes for
    /// itself on first start and keeps beside this file.
    pub enabled: bool,
}

impl TlsConfig {
    /// What a new install starts with: encrypted.
    pub fn new_install() -> Self {
        Self { enabled: true }
    }

    /// What a `server.toml` without a `[tls]` section means: written before
    /// encryption existed or before it became the default, by a server whose
    /// clients connect over plain HTTP. Switching it on under them would
    /// disconnect every one of them on upgrade.
    pub fn existing_file() -> Self {
        Self { enabled: false }
    }
}

/// AI processing for clients: an OpenAI-compatible language model service
/// this server passes their chat requests on to. Off by default.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LlmConfig {
    pub enabled: bool,
    /// Where the service is, as this server reaches it: `http://localhost:11434`
    /// for Ollama on the same machine, or a hosted provider's base URL.
    pub endpoint: String,
    /// The service's own key, if it needs one. Clients never see it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_key: String,
    /// The model every client's request is answered with.
    pub model: String,
    /// How long one answer may take, in seconds.
    pub timeout_secs: u64,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: "http://localhost:11434".into(),
            api_key: String::new(),
            model: "llama3.2:1b".into(),
            timeout_secs: 60,
        }
    }
}

/// Voice conversations with an AI agent (docs/agents.md): a client says "Hey
/// Carl, …" (or "Hey Vox, …" for an agent without a name), this server runs the turn on the agent and
/// streams the reply back. Off until `enabled` is set and `url` and `api_key`
/// name a running agent: a Hermes you run, or the hosted VoxCtrl agent with
/// your own account's key. Either way this server holds one key and runs one
/// person's conversation; it never serves several accounts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AgentConfig {
    pub enabled: bool,
    /// Which agent's API this is: `hermes`, or `voxagent` for the hosted
    /// VoxCtrl agent (adds local actions and a usage meter).
    pub kind: String,
    /// The agent's name: what people say to wake it ("Hey Carl") and what it
    /// is told it is called. Empty = no name, so "Vox".
    pub name: String,
    /// The agent's API address as this server reaches it, without `/v1`:
    /// `http://hermes:8642` for a Hermes container on a shared Docker network,
    /// `http://127.0.0.1:8642` on the same machine, a Tailscale name otherwise.
    pub url: String,
    /// The agent's own key (Hermes's `API_SERVER_KEY`). Clients never see it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_key: String,
    /// Added to the agent's own system prompt on every turn. Empty = the
    /// built-in "your reply will be spoken aloud" instructions.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub instructions: String,
    /// Longest one turn may run, in seconds, before it is stopped.
    pub timeout_secs: u64,
    /// Minutes without a turn after which the next one starts a new
    /// conversation.
    pub idle_minutes: u64,
    /// `voxagent` only: accept the development test attestation of a hosted
    /// agent's sealed sessions, which proves nothing about what it runs. Off,
    /// a hosted agent that keeps its API inside sealed sessions is refused
    /// until VoxCtrl can check real attestation.
    pub allow_test_attestation: bool,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            kind: "hermes".into(),
            name: String::new(),
            url: "http://127.0.0.1:8642".into(),
            api_key: String::new(),
            instructions: String::new(),
            timeout_secs: 300,
            idle_minutes: 30,
            allow_test_attestation: false,
        }
    }
}

impl AgentConfig {
    /// What the agent connection needs from these settings. A hosted agent's
    /// device key is kept in `key_dir`.
    pub fn settings(&self, key_dir: &Path) -> voxctrl_agent::AgentConfig {
        voxctrl_agent::AgentConfig {
            kind: self.kind.clone(),
            name: self.name.clone(),
            url: self.url.clone(),
            api_key: self.api_key.clone(),
            instructions: self.instructions.clone(),
            timeout_secs: self.timeout_secs,
            idle_minutes: self.idle_minutes,
            allow_test_attestation: self.allow_test_attestation,
            key_dir: Some(key_dir.to_path_buf()),
        }
    }
}

fn agent_untouched(agent: &AgentConfig) -> bool {
    *agent == AgentConfig::default()
}

/// Dictation cleanup (the S1-mini model) for clients that ask this server to
/// do it. Off by default: it is a second model to download and keep in memory.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CleanupConfig {
    pub enabled: bool,
    /// Run the model on the GPU when the server's cleanup helper was built
    /// with GPU support. Has no effect otherwise.
    pub gpu: bool,
}

/// Which text-to-speech engines clients may choose between.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SpeechConfig {
    /// Engines offered besides `tts.engine`, which is always offered and is
    /// the default. Each is downloaded at startup; one is loaded at a time.
    /// Each engine's own settings are under `[tts]`, as for the default.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub engines: Vec<voxctrl_config::TtsEngine>,
}

fn parse_tts_engine(var: &str, value: &str) -> Result<voxctrl_config::TtsEngine> {
    serde_json::from_value(serde_json::Value::String(value.trim().to_string())).map_err(|_| {
        anyhow::anyhow!(
            "{var}: unknown engine '{}'. Use piper, espeak, pocket_tts, breeze_tts_2, vox_cpm_2, kitten_tts_2, reverb, qwen3_tts, phonon or neutts.",
            value.trim()
        )
    })
}

fn tts_untouched(tts: &voxctrl_config::TtsConfig) -> bool {
    *tts == voxctrl_config::TtsConfig::default()
}

impl Default for CleanupConfig {
    fn default() -> Self {
        Self { enabled: false, gpu: true }
    }
}

/// The speech engine section. Same keys and values as the desktop app's
/// `engine` settings, minus the parts that only make sense on a client.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct ServerEngineConfig {
    pub backend: BackendChoice,
    pub whisper_cpp: WhisperCppConfig,
    pub moonshine: MoonshineConfig,
    pub parakeet: ParakeetConfig,
    pub cohere: CohereConfig,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: DEFAULT_BIND.into(),
            api_key: String::new(),
            require_api_key: true,
            admin_token: String::new(),
            admin_bind: String::new(),
            public_url: String::new(),
            max_upload_mb: 256,
            engine: ServerEngineConfig::default(),
            cleanup: CleanupConfig::default(),
            tts: voxctrl_config::TtsConfig::default(),
            speech: SpeechConfig::default(),
            tls: TlsConfig::new_install(),
            llm: LlmConfig::default(),
            agent: AgentConfig::default(),
            public_host: String::new(),
            voice_isolation: VoiceIsolationConfig::default(),
            capacity: CapacityConfig::default(),
        }
    }
}

impl ServerConfig {
    /// `<config dir>/voxctrl/server.toml`, beside the desktop app's own config.
    pub fn default_path() -> PathBuf {
        dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("voxctrl").join("server.toml")
    }

    pub fn from_toml_str(text: &str) -> Result<Self> {
        toml::from_str(text).context("server.toml is not valid")
    }

    /// Read `path`, or return the defaults when it does not exist yet.
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path).with_context(|| format!("Could not read {}", path.display()))?;
        Self::from_toml_str(&text).with_context(|| format!("In {}", path.display()))
    }

    /// Write the config to `path`, readable by its owner only: it holds the key.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("Could not create {}", dir.display()))?;
        }
        let text = toml::to_string_pretty(self).context("Could not serialize the config")?;
        write_private(path, &text).with_context(|| format!("Could not write {}", path.display()))
    }

    /// Apply `VOXCTRL_SERVER_*` overrides on top of the file. `get` looks a
    /// variable up; it is a parameter so tests need not touch the process
    /// environment. Empty values are ignored, so a compose file can leave a
    /// variable blank to mean "not set".
    pub fn apply_env(&mut self, get: impl Fn(&str) -> Option<String>) -> Result<()> {
        let var = |name: &str| get(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());

        if let Some(v) = var("VOXCTRL_SERVER_BIND") {
            self.bind = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_API_KEY") {
            self.api_key = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_REQUIRE_API_KEY") {
            self.require_api_key = parse_bool("VOXCTRL_SERVER_REQUIRE_API_KEY", &v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_ADMIN_TOKEN") {
            self.admin_token = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_ADMIN_BIND") {
            self.admin_bind = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_PUBLIC_URL") {
            self.public_url = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_MAX_UPLOAD_MB") {
            self.max_upload_mb =
                v.parse().with_context(|| format!("VOXCTRL_SERVER_MAX_UPLOAD_MB must be a number, got '{v}'"))?;
        }
        // Backend first: the three below apply to whichever backend is selected.
        if let Some(v) = var("VOXCTRL_SERVER_BACKEND") {
            self.engine.backend = parse_backend(&v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_MODEL") {
            match self.engine.backend {
                BackendChoice::WhisperCpp => self.engine.whisper_cpp.model_size = v,
                BackendChoice::Moonshine => self.engine.moonshine.model_size = v,
                BackendChoice::Parakeet => self.engine.parakeet.model_size = v,
                BackendChoice::Cohere => self.engine.cohere.model_size = v,
                BackendChoice::RemoteOpenAi => {}
            }
        }
        if let Some(v) = var("VOXCTRL_SERVER_DEVICE") {
            match self.engine.backend {
                BackendChoice::WhisperCpp => self.engine.whisper_cpp.device = v,
                BackendChoice::Moonshine => self.engine.moonshine.device = v,
                BackendChoice::Parakeet => self.engine.parakeet.device = v,
                BackendChoice::Cohere => self.engine.cohere.device = v,
                BackendChoice::RemoteOpenAi => {}
            }
        }
        if let Some(v) = var("VOXCTRL_SERVER_LANGUAGE") {
            match self.engine.backend {
                BackendChoice::WhisperCpp => self.engine.whisper_cpp.language = v,
                BackendChoice::Moonshine => self.engine.moonshine.language = v,
                BackendChoice::Parakeet => self.engine.parakeet.language = v,
                BackendChoice::Cohere => self.engine.cohere.language = v,
                BackendChoice::RemoteOpenAi => {}
            }
        }
        if let Some(v) = var("VOXCTRL_SERVER_CLEANUP") {
            self.cleanup.enabled = parse_bool("VOXCTRL_SERVER_CLEANUP", &v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_TTS") {
            self.tts.enabled = parse_bool("VOXCTRL_SERVER_TTS", &v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_TTS_ENGINE") {
            self.tts.engine = parse_tts_engine("VOXCTRL_SERVER_TTS_ENGINE", &v)?;
        }
        // A comma-separated list; the first is the default unless
        // VOXCTRL_SERVER_TTS_ENGINE names one.
        if let Some(v) = var("VOXCTRL_SERVER_TTS_ENGINES") {
            let engines = v
                .split(',')
                .filter(|e| !e.trim().is_empty())
                .map(|e| parse_tts_engine("VOXCTRL_SERVER_TTS_ENGINES", e))
                .collect::<Result<Vec<_>>>()?;
            if var("VOXCTRL_SERVER_TTS_ENGINE").is_none() {
                if let Some(first) = engines.first() {
                    self.tts.engine = first.clone();
                }
            }
            self.speech.engines = engines;
        }
        // After the engine, so the voice lands on the engine just chosen.
        if let Some(v) = var("VOXCTRL_SERVER_TTS_VOICE") {
            let voice = v.trim().to_string();
            match self.tts.engine {
                voxctrl_config::TtsEngine::PocketTts => self.tts.pocket_tts.voice = voice,
                voxctrl_config::TtsEngine::KittenTts2 => self.tts.kitten_tts_2.voice = voice,
                voxctrl_config::TtsEngine::Reverb => self.tts.reverb.voice = voice,
                voxctrl_config::TtsEngine::Qwen3Tts => self.tts.qwen3_tts.voice = voice,
                voxctrl_config::TtsEngine::Phonon => self.tts.phonon.voice = voice,
                voxctrl_config::TtsEngine::NeuTts => self.tts.neutts.voice = voice,
                _ => self.tts.voice = voice,
            }
        }
        if let Some(v) = var("VOXCTRL_SERVER_AUDIOCPP_SERVER") {
            self.tts.audiocpp_server = v.trim().to_string();
        }
        if let Some(v) = var("VOXCTRL_SERVER_LLM") {
            self.llm.enabled = parse_bool("VOXCTRL_SERVER_LLM", &v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_LLM_ENDPOINT") {
            self.llm.endpoint = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_LLM_API_KEY") {
            self.llm.api_key = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_LLM_MODEL") {
            self.llm.model = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_AGENT") {
            self.agent.enabled = parse_bool("VOXCTRL_SERVER_AGENT", &v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_AGENT_KIND") {
            self.agent.kind = v.to_ascii_lowercase();
        }
        if let Some(v) = var("VOXCTRL_SERVER_AGENT_NAME") {
            self.agent.name = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_AGENT_URL") {
            self.agent.url = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_AGENT_API_KEY") {
            self.agent.api_key = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_AGENT_INSTRUCTIONS") {
            self.agent.instructions = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_AGENT_TIMEOUT_SECS") {
            self.agent.timeout_secs =
                v.parse().with_context(|| format!("VOXCTRL_SERVER_AGENT_TIMEOUT_SECS must be a number, got '{v}'"))?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_AGENT_ALLOW_TEST_ATTESTATION") {
            self.agent.allow_test_attestation = parse_bool("VOXCTRL_SERVER_AGENT_ALLOW_TEST_ATTESTATION", &v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_AGENT_IDLE_MINUTES") {
            self.agent.idle_minutes =
                v.parse().with_context(|| format!("VOXCTRL_SERVER_AGENT_IDLE_MINUTES must be a number, got '{v}'"))?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_TLS") {
            self.tls.enabled = parse_bool("VOXCTRL_SERVER_TLS", &v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_PUBLIC_HOST") {
            self.public_host = v;
        }
        if let Some(v) = var("VOXCTRL_SERVER_CLEANUP_GPU") {
            self.cleanup.gpu = parse_bool("VOXCTRL_SERVER_CLEANUP_GPU", &v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_VOICE_ISOLATION") {
            self.voice_isolation.enabled = parse_bool("VOXCTRL_SERVER_VOICE_ISOLATION", &v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_VOICE_ISOLATION_GPU") {
            self.voice_isolation.gpu = parse_bool("VOXCTRL_SERVER_VOICE_ISOLATION_GPU", &v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_VOICE_ISOLATION_PRECISION") {
            self.voice_isolation.precision = v.trim().to_ascii_lowercase();
        }
        if let Some(v) = var("VOXCTRL_SERVER_VOICE_ISOLATION_THREADS") {
            self.voice_isolation.threads = v
                .trim()
                .parse()
                .with_context(|| format!("VOXCTRL_SERVER_VOICE_ISOLATION_THREADS must be a whole number, got '{v}'"))?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_VOICE_ISOLATION_LIVE") {
            self.voice_isolation.live = LiveIsolation::parse(&v).with_context(|| {
                format!("VOXCTRL_SERVER_VOICE_ISOLATION_LIVE must be auto, true or false, got '{v}'")
            })?;
        }
        let number = |name: &str, v: &str| -> Result<u64> {
            v.trim().parse().with_context(|| format!("{name} must be a whole number, got '{v}'"))
        };
        if let Some(v) = var("VOXCTRL_SERVER_TRANSCRIPTION_WORKERS") {
            self.capacity.transcription_workers = number("VOXCTRL_SERVER_TRANSCRIPTION_WORKERS", &v)? as usize;
        }
        if let Some(v) = var("VOXCTRL_SERVER_SPEECH_WORKERS") {
            self.capacity.speech_workers = number("VOXCTRL_SERVER_SPEECH_WORKERS", &v)? as usize;
        }
        if let Some(v) = var("VOXCTRL_SERVER_MAX_WAITING_PER_WORKER") {
            self.capacity.max_waiting_per_worker = number("VOXCTRL_SERVER_MAX_WAITING_PER_WORKER", &v)? as usize;
        }
        if let Some(v) = var("VOXCTRL_SERVER_MAX_WAITING_PER_KEY") {
            self.capacity.max_waiting_per_key = number("VOXCTRL_SERVER_MAX_WAITING_PER_KEY", &v)? as usize;
        }
        if let Some(v) = var("VOXCTRL_SERVER_MAX_WAIT_SECS") {
            self.capacity.max_wait_secs = number("VOXCTRL_SERVER_MAX_WAIT_SECS", &v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_LEND_IDLE_CORES") {
            self.capacity.lend_idle_cores = parse_bool("VOXCTRL_SERVER_LEND_IDLE_CORES", &v)?;
        }
        if let Some(v) = var("VOXCTRL_SERVER_LIVE_TAIL_SECS") {
            self.capacity.live_tail_secs = number("VOXCTRL_SERVER_LIVE_TAIL_SECS", &v)?;
        }
        Ok(())
    }

    /// Reject settings the server cannot run with, before any model loads.
    pub fn validate(&self) -> Result<()> {
        if self.engine.backend == BackendChoice::RemoteOpenAi {
            bail!(
                "engine.backend is 'remote-openai', which forwards audio to another server. \
                 A VoxCtrl server runs the model itself: use 'whisper-cpp', 'moonshine', 'parakeet' or 'cohere'."
            );
        }
        if self.max_upload_mb == 0 {
            bail!("max_upload_mb must be at least 1");
        }
        let c = &self.capacity;
        for (name, n) in [("transcription_workers", c.transcription_workers), ("speech_workers", c.speech_workers)] {
            if !(1..=MAX_WORKERS).contains(&n) {
                bail!("capacity.{name} must be between 1 and {MAX_WORKERS}, got {n}");
            }
        }
        if c.max_waiting_per_key == 0 {
            bail!("capacity.max_waiting_per_key must be at least 1");
        }
        if c.max_wait_secs == 0 {
            bail!("capacity.max_wait_secs must be at least 1");
        }
        if c.live_tail_secs != 0 && !(4..=120).contains(&c.live_tail_secs) {
            bail!("capacity.live_tail_secs must be 0 (off) or between 4 and 120, got {}", c.live_tail_secs);
        }
        if !self.admin_token.is_empty() {
            if self.admin_token.trim().len() < MIN_ADMIN_TOKEN_CHARS {
                bail!(
                    "admin_token must be at least {MIN_ADMIN_TOKEN_CHARS} characters. Make one with \
                     `openssl rand -hex 32`."
                );
            }
            if self.admin_token == self.api_key {
                bail!("admin_token must differ from api_key: clients hold the api_key.");
            }
            if !self.require_api_key {
                bail!(
                    "admin_token is set but require_api_key is off: per-user keys mean nothing on a server \
                     that accepts requests with no key. Turn require_api_key on, or remove admin_token."
                );
            }
        }
        let url = self.public_url.trim();
        if !url.is_empty() && !(url.starts_with("https://") || url.starts_with("http://")) {
            bail!("public_url must start with https:// (or http://), got '{url}'");
        }
        if !ISOLATION_PRECISIONS.contains(&self.voice_isolation.precision.as_str()) {
            bail!(
                "voice_isolation.precision must be one of {}, got '{}'",
                ISOLATION_PRECISIONS.join(", "),
                self.voice_isolation.precision
            );
        }
        self.bind
            .parse::<std::net::SocketAddr>()
            .with_context(|| format!("bind must be an address and port such as {DEFAULT_BIND}, got '{}'", self.bind))?;
        if !self.admin_bind.trim().is_empty() {
            let admin = self.admin_bind.trim().parse::<std::net::SocketAddr>().with_context(|| {
                format!("admin_bind must be an address and port such as 127.0.0.1:8789, got '{}'", self.admin_bind)
            })?;
            if self.bind.parse::<std::net::SocketAddr>().is_ok_and(|b| b.port() == admin.port()) {
                bail!("admin_bind must use another port than bind");
            }
        }
        Ok(())
    }

    /// The desktop app's config shape, which is what the inference crate's
    /// backend builder reads. Everything outside `engine` stays at defaults.
    pub fn to_app_config(&self) -> AppConfig {
        let mut app = AppConfig::default();
        app.engine.backend = self.engine.backend.clone();
        app.engine.whisper_cpp = self.engine.whisper_cpp.clone();
        app.engine.moonshine = self.engine.moonshine.clone();
        app.engine.parakeet = self.engine.parakeet.clone();
        app.engine.cohere = self.engine.cohere.clone();
        app
    }
}

fn parse_bool(name: &str, value: &str) -> Result<bool> {
    match value.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        other => bail!("{name} must be true or false, got '{other}'"),
    }
}

fn parse_backend(value: &str) -> Result<BackendChoice> {
    // Through serde, so the names and aliases are exactly the config file's.
    serde_json::from_value(serde_json::Value::String(value.to_ascii_lowercase())).map_err(|_| {
        anyhow::anyhow!(
            "VOXCTRL_SERVER_BACKEND must be 'whisper-cpp', 'moonshine', 'parakeet' or 'cohere', got '{value}'"
        )
    })
}

/// Shortest admin token accepted: it unlocks every user's key.
pub const MIN_ADMIN_TOKEN_CHARS: usize = 24;

/// A new API key: 32 random bytes as hex, behind a prefix that makes it
/// recognizable in a config file or a log line.
pub fn generate_api_key() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("No random source for the API key: {e}"))?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("vx_{hex}"))
}

#[cfg(unix)]
pub(crate) fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    // `mode` only applies when the file is created; tighten one that existed.
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(text.as_bytes())
}

#[cfg(not(unix))]
pub(crate) fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    std::fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
    }

    #[test]
    fn reverb_engine_voice_and_audiocpp_server_from_env() {
        let mut cfg = ServerConfig::default();
        cfg.apply_env(env(&[
            ("VOXCTRL_SERVER_TTS_ENGINE", "reverb"),
            ("VOXCTRL_SERVER_TTS_VOICE", "fr_female_standard"),
            ("VOXCTRL_SERVER_AUDIOCPP_SERVER", " /opt/audiocpp/bin/audiocpp_server "),
        ]))
        .unwrap();
        assert_eq!(cfg.tts.engine, voxctrl_config::TtsEngine::Reverb);
        assert_eq!(cfg.tts.reverb.voice, "fr_female_standard");
        assert_eq!(cfg.tts.audiocpp_server, "/opt/audiocpp/bin/audiocpp_server");
    }

    #[test]
    fn qwen3_tts_engine_and_voice_from_env() {
        let mut cfg = ServerConfig::default();
        cfg.apply_env(env(&[("VOXCTRL_SERVER_TTS_ENGINE", "qwen3_tts"), ("VOXCTRL_SERVER_TTS_VOICE", "vera")]))
            .unwrap();
        assert_eq!(cfg.tts.engine, voxctrl_config::TtsEngine::Qwen3Tts);
        assert_eq!(cfg.tts.qwen3_tts.voice, "vera");
    }

    #[test]
    fn ai_processing_is_off_until_pointed_at_a_service() {
        let defaults = ServerConfig::default();
        assert!(!defaults.llm.enabled);

        let from_file = ServerConfig::from_toml_str(
            "[llm]\nenabled = true\nendpoint = \"http://gpu-box:8080\"\nmodel = \"qwen2.5:7b\"\n",
        )
        .unwrap();
        assert!(from_file.llm.enabled);
        assert_eq!(from_file.llm.endpoint, "http://gpu-box:8080");
        assert_eq!(from_file.llm.timeout_secs, 60);

        let mut from_env = ServerConfig::default();
        from_env
            .apply_env(env(&[
                ("VOXCTRL_SERVER_LLM", "true"),
                ("VOXCTRL_SERVER_LLM_ENDPOINT", "https://api.openai.com/v1"),
                ("VOXCTRL_SERVER_LLM_API_KEY", "sk-secret"),
                ("VOXCTRL_SERVER_LLM_MODEL", "gpt-4o-mini"),
            ]))
            .unwrap();
        assert_eq!(
            from_env.llm,
            LlmConfig {
                enabled: true,
                endpoint: "https://api.openai.com/v1".into(),
                api_key: "sk-secret".into(),
                model: "gpt-4o-mini".into(),
                timeout_secs: 60,
            }
        );
    }

    #[test]
    fn the_agent_is_off_until_pointed_at_one_from_the_file_or_the_environment() {
        let defaults = ServerConfig::default();
        assert!(!defaults.agent.enabled);
        let saved = toml::to_string_pretty(&defaults).unwrap();
        assert!(!saved.contains("[agent]"), "an untouched section is not written out: {saved}");

        let from_file =
            ServerConfig::from_toml_str("[agent]\nenabled = true\nurl = \"http://hermes:8642\"\napi_key = \"hk\"\n")
                .unwrap();
        assert!(from_file.agent.enabled);
        assert_eq!((from_file.agent.kind.as_str(), from_file.agent.name.as_str()), ("hermes", ""));
        assert_eq!((from_file.agent.timeout_secs, from_file.agent.idle_minutes), (300, 30));

        let mut from_env = ServerConfig::default();
        from_env
            .apply_env(env(&[
                ("VOXCTRL_SERVER_AGENT", "true"),
                ("VOXCTRL_SERVER_AGENT_URL", "http://gpu-box.tail1.ts.net:8642"),
                ("VOXCTRL_SERVER_AGENT_API_KEY", "secret"),
                ("VOXCTRL_SERVER_AGENT_NAME", "Carl"),
                ("VOXCTRL_SERVER_AGENT_TIMEOUT_SECS", "120"),
                ("VOXCTRL_SERVER_AGENT_IDLE_MINUTES", "10"),
            ]))
            .unwrap();
        assert_eq!(
            from_env.agent,
            AgentConfig {
                enabled: true,
                name: "Carl".into(),
                url: "http://gpu-box.tail1.ts.net:8642".into(),
                api_key: "secret".into(),
                timeout_secs: 120,
                idle_minutes: 10,
                ..AgentConfig::default()
            }
        );
        assert!(ServerConfig::default().apply_env(env(&[("VOXCTRL_SERVER_AGENT_TIMEOUT_SECS", "soon")])).is_err());
    }

    #[test]
    fn voice_isolation_is_off_until_asked_for() {
        let defaults = ServerConfig::default();
        assert!(!defaults.voice_isolation.enabled);
        // An untouched section is not written out.
        let saved = toml::to_string_pretty(&defaults).unwrap();
        assert!(!saved.contains("voice_isolation"), "{saved}");

        let from_file =
            ServerConfig::from_toml_str("[voice_isolation]\nenabled = true\nprecision = \"fp32\"\n").unwrap();
        assert_eq!(
            from_file.voice_isolation,
            VoiceIsolationConfig {
                enabled: true,
                gpu: true,
                precision: "fp32".into(),
                threads: 0,
                live: LiveIsolation::Auto
            }
        );
        from_file.validate().unwrap();
        let saved = toml::to_string_pretty(&from_file).unwrap();
        assert_eq!(ServerConfig::from_toml_str(&saved).unwrap().voice_isolation, from_file.voice_isolation);

        let mut from_env = ServerConfig::default();
        from_env
            .apply_env(env(&[
                ("VOXCTRL_SERVER_VOICE_ISOLATION", "on"),
                ("VOXCTRL_SERVER_VOICE_ISOLATION_PRECISION", " INT8-full "),
                ("VOXCTRL_SERVER_VOICE_ISOLATION_THREADS", "2"),
                ("VOXCTRL_SERVER_VOICE_ISOLATION_LIVE", "false"),
                ("VOXCTRL_SERVER_VOICE_ISOLATION_GPU", "off"),
            ]))
            .unwrap();
        assert_eq!(
            from_env.voice_isolation,
            VoiceIsolationConfig {
                enabled: true,
                gpu: false,
                precision: "int8-full".into(),
                threads: 2,
                live: LiveIsolation::Off
            }
        );
        from_env.validate().unwrap();
    }

    #[test]
    fn switching_isolation_on_writes_one_line() {
        let mut cfg = ServerConfig::default();
        cfg.voice_isolation.enabled = true;
        let saved = toml::to_string_pretty(&cfg).unwrap();
        let section = saved.split("[voice_isolation]").nth(1).unwrap().trim();
        assert_eq!(section.lines().next().unwrap(), "enabled = true", "{saved}");
        assert!(!section.contains("threads") && !section.contains("live"), "{saved}");
        assert_eq!(ServerConfig::from_toml_str(&saved).unwrap().voice_isolation, cfg.voice_isolation);
    }

    #[test]
    fn live_isolation_is_auto_true_or_false() {
        for (text, want) in
            [("\"auto\"", LiveIsolation::Auto), ("true", LiveIsolation::On), ("false", LiveIsolation::Off)]
        {
            let cfg = ServerConfig::from_toml_str(&format!("[voice_isolation]\nlive = {text}\n")).unwrap();
            assert_eq!(cfg.voice_isolation.live, want, "{text}");
            let saved = toml::to_string_pretty(&cfg).unwrap();
            assert_eq!(ServerConfig::from_toml_str(&saved).unwrap().voice_isolation.live, want, "{saved}");
        }
        assert!(ServerConfig::from_toml_str("[voice_isolation]\nlive = \"sometimes\"\n").is_err());
        assert!(LiveIsolation::Auto.applies(true));
        assert!(!LiveIsolation::Auto.applies(false));
        assert!(LiveIsolation::On.applies(false));
        assert!(!LiveIsolation::Off.applies(true));
    }

    #[test]
    fn a_bad_voice_isolation_setting_is_reported_by_name() {
        let mut cfg = ServerConfig::default();
        cfg.voice_isolation.precision = "int4".into();
        let err = cfg.validate().unwrap_err().to_string();
        assert!(err.contains("voice_isolation.precision"), "{err}");

        let err = ServerConfig::default()
            .apply_env(env(&[("VOXCTRL_SERVER_VOICE_ISOLATION_THREADS", "many")]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("VOXCTRL_SERVER_VOICE_ISOLATION_THREADS"), "{err}");
    }

    #[test]
    fn a_new_install_is_encrypted_and_an_old_file_keeps_plain_http() {
        // No server.toml yet: a new install.
        assert!(ServerConfig::default().tls.enabled);
        let missing = tempfile::tempdir().unwrap().path().join("server.toml");
        assert!(ServerConfig::load(&missing).unwrap().tls.enabled);

        // A file from before 0.9.19 with no [tls] section: its clients
        // connect over plain HTTP, and an upgrade must not cut them off.
        let old = ServerConfig::from_toml_str("api_key = \"k\"\nbind = \"0.0.0.0:8787\"\n").unwrap();
        assert!(!old.tls.enabled);

        // Whatever the file says is kept, and is written back as it was.
        let off = ServerConfig::from_toml_str("[tls]\nenabled = false\n").unwrap();
        assert!(!off.tls.enabled);
        let saved = toml::to_string_pretty(&ServerConfig::default()).unwrap();
        assert!(ServerConfig::from_toml_str(&saved).unwrap().tls.enabled, "{saved}");
        let saved = toml::to_string_pretty(&old).unwrap();
        assert!(!ServerConfig::from_toml_str(&saved).unwrap().tls.enabled, "{saved}");
    }

    #[test]
    fn encryption_can_be_set_in_the_file_or_the_environment() {
        let from_file =
            ServerConfig::from_toml_str("public_host = \"speechbox.lan\"\n[tls]\nenabled = true\n").unwrap();
        assert!(from_file.tls.enabled);
        assert_eq!(from_file.public_host, "speechbox.lan");
        let from_env_off = {
            let mut cfg = ServerConfig::default();
            cfg.apply_env(env(&[("VOXCTRL_SERVER_TLS", "false")])).unwrap();
            cfg
        };
        assert!(!from_env_off.tls.enabled);

        let mut from_env = ServerConfig { tls: TlsConfig::existing_file(), ..ServerConfig::default() };
        from_env
            .apply_env(env(&[("VOXCTRL_SERVER_TLS", "true"), ("VOXCTRL_SERVER_PUBLIC_HOST", "192.168.1.50")]))
            .unwrap();
        assert!(from_env.tls.enabled);
        assert_eq!(from_env.public_host, "192.168.1.50");
        assert!(ServerConfig::default().apply_env(env(&[("VOXCTRL_SERVER_TLS", "maybe")])).is_err());
    }

    #[test]
    fn empty_file_is_the_defaults_except_encryption() {
        let cfg = ServerConfig::from_toml_str("").unwrap();
        // A file that exists but says nothing about [tls] is an existing
        // server's: it keeps plain HTTP (see TlsConfig::existing_file).
        assert_eq!(cfg, ServerConfig { tls: TlsConfig::existing_file(), ..ServerConfig::default() });
        assert_eq!(cfg.bind, DEFAULT_BIND);
        assert!(cfg.require_api_key);
    }

    #[test]
    fn a_section_may_name_only_some_keys() {
        let cfg = ServerConfig::from_toml_str(
            "[engine]\nbackend = \"parakeet\"\n\n[engine.whisper_cpp]\nmodel_size = \"large-v3-turbo\"\n",
        )
        .unwrap();
        assert_eq!(cfg.engine.backend, BackendChoice::Parakeet);
        assert_eq!(cfg.engine.whisper_cpp.model_size, "large-v3-turbo");
        // Untouched keys keep their defaults.
        assert_eq!(cfg.engine.whisper_cpp.device, WhisperCppConfig::default().device);
        assert_eq!(cfg.engine.parakeet, ParakeetConfig::default());
    }

    #[test]
    fn saved_config_reads_back_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("server.toml");
        let mut cfg = ServerConfig { api_key: "vx_test".into(), ..Default::default() };
        cfg.engine.backend = BackendChoice::Moonshine;
        cfg.save(&path).unwrap();
        assert_eq!(ServerConfig::load(&path).unwrap(), cfg);
    }

    #[cfg(unix)]
    #[test]
    fn saved_config_is_private_to_its_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("server.toml");
        std::fs::write(&path, "").unwrap();
        ServerConfig::default().save(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn missing_file_is_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(ServerConfig::load(&dir.path().join("none.toml")).unwrap(), ServerConfig::default());
    }

    #[test]
    fn env_overrides_apply_to_the_selected_backend() {
        let mut cfg = ServerConfig::default();
        cfg.apply_env(env(&[
            ("VOXCTRL_SERVER_BIND", "127.0.0.1:9000"),
            ("VOXCTRL_SERVER_API_KEY", " secret "),
            ("VOXCTRL_SERVER_BACKEND", "Parakeet"),
            ("VOXCTRL_SERVER_MODEL", "tdt-0.6b-v3"),
            ("VOXCTRL_SERVER_DEVICE", "auto"),
            ("VOXCTRL_SERVER_LANGUAGE", "en"),
            ("VOXCTRL_SERVER_MAX_UPLOAD_MB", "64"),
        ]))
        .unwrap();
        assert_eq!(cfg.bind, "127.0.0.1:9000");
        assert_eq!(cfg.api_key, "secret");
        assert_eq!(cfg.engine.backend, BackendChoice::Parakeet);
        assert_eq!(cfg.engine.parakeet.model_size, "tdt-0.6b-v3");
        assert_eq!(cfg.engine.parakeet.device, "auto");
        assert_eq!(cfg.max_upload_mb, 64);
        // The whisper section was not the selected backend, so it is untouched.
        assert_eq!(cfg.engine.whisper_cpp, WhisperCppConfig::default());
    }

    #[test]
    fn cleanup_is_off_until_asked_for() {
        let cfg = ServerConfig::default();
        assert!(!cfg.cleanup.enabled);
        assert!(cfg.cleanup.gpu);

        let from_file = ServerConfig::from_toml_str("[cleanup]\nenabled = true\n").unwrap();
        assert!(from_file.cleanup.enabled);
        assert!(from_file.cleanup.gpu, "an unnamed key keeps its default");

        let mut from_env = ServerConfig::default();
        from_env.apply_env(env(&[("VOXCTRL_SERVER_CLEANUP", "true"), ("VOXCTRL_SERVER_CLEANUP_GPU", "off")])).unwrap();
        assert!(from_env.cleanup.enabled);
        assert!(!from_env.cleanup.gpu);

        let err = ServerConfig::default().apply_env(env(&[("VOXCTRL_SERVER_CLEANUP", "sure")])).unwrap_err();
        assert!(err.to_string().contains("VOXCTRL_SERVER_CLEANUP"), "{err}");
    }

    #[test]
    fn tts_is_off_until_asked_for_and_takes_the_apps_settings() {
        use voxctrl_config::TtsEngine;
        assert!(!ServerConfig::default().tts.enabled);

        // A few keys are enough; the rest keep their defaults.
        let cfg = ServerConfig::from_toml_str(
            "[tts]\nenabled = true\nengine = \"piper\"\nvoice = \"en-us-amy-low\"\n\n[tts.pocket_tts]\nvoice = \"alba\"\n",
        )
        .unwrap();
        assert!(cfg.tts.enabled);
        assert_eq!(cfg.tts.engine, TtsEngine::Piper);
        assert_eq!(cfg.tts.voice, "en-us-amy-low");
        assert_eq!(cfg.tts.pocket_tts.voice, "alba");

        let mut from_env = ServerConfig::default();
        from_env
            .apply_env(env(&[
                ("VOXCTRL_SERVER_TTS", "true"),
                ("VOXCTRL_SERVER_TTS_ENGINE", "pocket_tts"),
                ("VOXCTRL_SERVER_TTS_VOICE", "marius"),
            ]))
            .unwrap();
        assert!(from_env.tts.enabled);
        assert_eq!(from_env.tts.engine, TtsEngine::PocketTts);
        assert_eq!(from_env.tts.pocket_tts.voice, "marius", "the voice goes to the engine chosen");
        assert_ne!(from_env.tts.voice, "marius");

        let err = ServerConfig::default().apply_env(env(&[("VOXCTRL_SERVER_TTS_ENGINE", "robot")])).unwrap_err();
        assert!(err.to_string().contains("unknown engine 'robot'"), "{err}");
    }

    #[test]
    fn several_tts_engines_can_be_offered() {
        use voxctrl_config::TtsEngine;
        let cfg = ServerConfig::from_toml_str(
            "[tts]\nenabled = true\nengine = \"piper\"\n\n[speech]\nengines = [\"kitten_tts_2\", \"pocket_tts\"]\n",
        )
        .unwrap();
        assert_eq!(cfg.tts.engine, TtsEngine::Piper);
        assert_eq!(cfg.speech.engines, vec![TtsEngine::KittenTts2, TtsEngine::PocketTts]);

        // From the environment, the first listed is the default...
        let mut from_env = ServerConfig::default();
        from_env.apply_env(env(&[("VOXCTRL_SERVER_TTS_ENGINES", "kitten_tts_2, piper ,")])).unwrap();
        assert_eq!(from_env.tts.engine, TtsEngine::KittenTts2);
        assert_eq!(from_env.speech.engines, vec![TtsEngine::KittenTts2, TtsEngine::Piper]);

        // ...unless the default is named too.
        let mut both = ServerConfig::default();
        both.apply_env(env(&[
            ("VOXCTRL_SERVER_TTS_ENGINES", "kitten_tts_2,piper"),
            ("VOXCTRL_SERVER_TTS_ENGINE", "piper"),
        ]))
        .unwrap();
        assert_eq!(both.tts.engine, TtsEngine::Piper);

        let err = ServerConfig::default().apply_env(env(&[("VOXCTRL_SERVER_TTS_ENGINES", "piper,robot")])).unwrap_err();
        assert!(err.to_string().contains("unknown engine 'robot'"), "{err}");
    }

    #[test]
    fn blank_env_values_are_ignored() {
        let mut cfg = ServerConfig { api_key: "from-file".into(), ..Default::default() };
        cfg.apply_env(env(&[("VOXCTRL_SERVER_API_KEY", "  "), ("VOXCTRL_SERVER_BIND", "")])).unwrap();
        assert_eq!(cfg.api_key, "from-file");
        assert_eq!(cfg.bind, DEFAULT_BIND);
    }

    #[test]
    fn bad_env_values_are_reported_by_name() {
        let mut cfg = ServerConfig::default();
        let err = cfg.apply_env(env(&[("VOXCTRL_SERVER_BACKEND", "wisper")])).unwrap_err();
        assert!(err.to_string().contains("VOXCTRL_SERVER_BACKEND"), "{err}");
        let err = cfg.apply_env(env(&[("VOXCTRL_SERVER_REQUIRE_API_KEY", "maybe")])).unwrap_err();
        assert!(err.to_string().contains("VOXCTRL_SERVER_REQUIRE_API_KEY"), "{err}");
    }

    #[test]
    fn admin_bind_comes_from_the_environment_and_needs_its_own_port() {
        let mut cfg = ServerConfig::default();
        cfg.apply_env(|n| (n == "VOXCTRL_SERVER_ADMIN_BIND").then(|| "127.0.0.1:8789".to_string())).unwrap();
        assert_eq!(cfg.admin_bind, "127.0.0.1:8789");
        cfg.validate().unwrap();
        cfg.admin_bind = "nonsense".into();
        assert!(cfg.validate().is_err());
        cfg.admin_bind = format!("127.0.0.1:{}", cfg.bind.rsplit(':').next().unwrap());
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn validate_rejects_a_remote_backend_and_a_bad_bind() {
        let mut cfg = ServerConfig::default();
        assert!(cfg.validate().is_ok());
        cfg.engine.backend = BackendChoice::RemoteOpenAi;
        assert!(cfg.validate().unwrap_err().to_string().contains("remote-openai"));
        cfg.engine.backend = BackendChoice::WhisperCpp;
        cfg.bind = "not-an-address".into();
        assert!(cfg.validate().unwrap_err().to_string().contains("bind"));
    }

    #[test]
    fn capacity_comes_from_the_file_or_the_environment_and_is_checked() {
        let cfg = ServerConfig::from_toml_str("[capacity]\ntranscription_workers = 3\n").unwrap();
        assert_eq!(cfg.capacity.transcription_workers, 3);
        assert_eq!(cfg.capacity.speech_workers, 1, "an unnamed key keeps its default");
        let limits = cfg.capacity.limits(cfg.capacity.transcription_workers);
        assert_eq!((limits.workers, limits.max_waiting), (3, 24));

        let mut cfg = ServerConfig::default();
        cfg.apply_env(env(&[
            ("VOXCTRL_SERVER_TRANSCRIPTION_WORKERS", "4"),
            ("VOXCTRL_SERVER_SPEECH_WORKERS", "2"),
            ("VOXCTRL_SERVER_MAX_WAITING_PER_WORKER", "16"),
            ("VOXCTRL_SERVER_MAX_WAITING_PER_KEY", "2"),
            ("VOXCTRL_SERVER_MAX_WAIT_SECS", "10"),
            ("VOXCTRL_SERVER_LEND_IDLE_CORES", "false"),
            ("VOXCTRL_SERVER_LIVE_TAIL_SECS", "0"),
        ]))
        .unwrap();
        assert_eq!(
            cfg.capacity,
            CapacityConfig {
                transcription_workers: 4,
                speech_workers: 2,
                max_waiting_per_worker: 16,
                max_waiting_per_key: 2,
                max_wait_secs: 10,
                lend_idle_cores: false,
                live_tail_secs: 0,
            }
        );
        assert!(cfg.validate().is_ok());
        let mut bad = ServerConfig::default();
        bad.capacity.live_tail_secs = 2;
        assert!(bad.validate().unwrap_err().to_string().contains("live_tail_secs"));

        let mut bad = ServerConfig::default();
        bad.capacity.transcription_workers = 0;
        assert!(bad.validate().unwrap_err().to_string().contains("transcription_workers"));
        let err = ServerConfig::default().apply_env(env(&[("VOXCTRL_SERVER_SPEECH_WORKERS", "lots")])).unwrap_err();
        assert!(format!("{err:#}").contains("VOXCTRL_SERVER_SPEECH_WORKERS"));

        // Untouched, the section is not written back.
        assert!(!toml::to_string_pretty(&ServerConfig::default()).unwrap().contains("[capacity]"));
    }

    #[test]
    fn generated_keys_are_long_and_differ() {
        let a = generate_api_key().unwrap();
        let b = generate_api_key().unwrap();
        assert!(a.starts_with("vx_"));
        assert_eq!(a.len(), 3 + 64);
        assert_ne!(a, b);
    }

    #[test]
    fn app_config_carries_the_engine_section() {
        let mut cfg = ServerConfig::default();
        cfg.engine.backend = BackendChoice::Moonshine;
        cfg.engine.moonshine.model_size = "tiny".into();
        let app = cfg.to_app_config();
        assert_eq!(app.engine.backend, BackendChoice::Moonshine);
        assert_eq!(app.engine.moonshine.model_size, "tiny");
    }

    #[test]
    fn the_admin_api_is_off_until_given_a_long_enough_token() {
        let cfg = ServerConfig::from_toml_str("").unwrap();
        assert!(cfg.admin_token.is_empty() && cfg.public_url.is_empty());
        assert!(!toml::to_string_pretty(&cfg).unwrap().contains("admin_token"));

        let mut cfg = ServerConfig { api_key: "vx_k".into(), ..Default::default() };
        cfg.apply_env(env(&[
            ("VOXCTRL_SERVER_ADMIN_TOKEN", "short"),
            ("VOXCTRL_SERVER_PUBLIC_URL", "https://vox.example.ts.net"),
        ]))
        .unwrap();
        assert_eq!(cfg.public_url, "https://vox.example.ts.net");
        assert!(cfg.validate().unwrap_err().to_string().contains("at least 24"));
        cfg.admin_token = "a".repeat(32);
        cfg.validate().unwrap();
        cfg.api_key = cfg.admin_token.clone();
        assert!(cfg.validate().unwrap_err().to_string().contains("differ"));
        cfg.api_key = "vx_k".into();
        cfg.require_api_key = false;
        assert!(cfg.validate().unwrap_err().to_string().contains("require_api_key"));
        cfg.require_api_key = true;
        cfg.public_url = "vox.example.ts.net".into();
        assert!(cfg.validate().unwrap_err().to_string().contains("https://"));
    }
}
