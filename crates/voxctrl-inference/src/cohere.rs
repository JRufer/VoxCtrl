//! Cohere Transcribe speech-to-text backend.
//!
//! Cohere Transcribe 2 (<https://huggingface.co/CohereLabs/cohere-transcribe-2.0>)
//! and its 450M-parameter sibling Nano are FastConformer encoder–decoder ASR
//! models for 14 languages, released under Apache 2.0. They have a "clean"
//! transcript mode that drops fillers and repeated words, which suits
//! dictation, and they rarely output anything for non-speech audio.
//!
//! The models run as GGUF files through transcribe.cpp, in the
//! `voxctrl-cohere-sidecar` process: transcribe.cpp and whisper.cpp each vendor
//! their own (different) ggml, which cannot share one binary. This module
//! downloads the model, starts the sidecar, and talks to it over
//! newline-delimited JSON-RPC on its stdin/stdout (see the sidecar's
//! `main.rs` for the protocol).
//!
//! GGUF conversions: `handy-computer/cohere-transcribe-2.0-nano-gguf` and
//! `handy-computer/cohere-transcribe-2.0-gguf`, validated against the
//! Transformers reference by their publisher.

use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use serde::Deserialize;
use tracing::info;
use voxctrl_config::CohereConfig;

use crate::backend::{TranscribeRequest, TranscriptionBackend, TranscriptionResult, WordTimestamp};

pub const SIDECAR_NAME: &str = "voxctrl-cohere-sidecar";

/// Every model is saved under this name in `<model_dir>/<size>/`.
pub const MODEL_FILE: &str = "model.gguf";

/// Model size ids, in the order the UI lists them.
pub const NANO: &str = "nano";
pub const NANO_Q8: &str = "nano-q8";
pub const FULL: &str = "2b";
pub const FULL_Q8: &str = "2b-q8";

pub const MODEL_SIZES: [&str; 4] = [NANO, NANO_Q8, FULL, FULL_Q8];

const NANO_REPO: &str = "https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/main";
const FULL_REPO: &str = "https://huggingface.co/handy-computer/cohere-transcribe-2.0-gguf/resolve/main";

/// The languages the models were trained on.
pub const LANGUAGES: [&str; 14] = ["ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh"];

/// Where to fetch a model size from. Q5_K_M is the default for both models:
/// the publisher measured every quantisation within 0.03 points of BF16 on
/// LibriSpeech, and Q5_K_M is the smallest of the K-quants it validated.
fn download_url(size: &str) -> Option<String> {
    let (repo, file) = match size {
        NANO => (NANO_REPO, "cohere-transcribe-2.0-nano-Q5_K_M.gguf"),
        NANO_Q8 => (NANO_REPO, "cohere-transcribe-2.0-nano-Q8_0.gguf"),
        FULL => (FULL_REPO, "cohere-transcribe-2.0-Q5_K_M.gguf"),
        FULL_Q8 => (FULL_REPO, "cohere-transcribe-2.0-Q8_0.gguf"),
        _ => return None,
    };
    Some(format!("{repo}/{file}"))
}

pub fn valid_model_size(size: &str) -> bool {
    MODEL_SIZES.contains(&size)
}

// ── Filesystem layout ─────────────────────────────────────────────────────────

/// Default parent directory for Cohere models: `<models_base_dir>/cohere/`.
pub fn default_model_dir() -> PathBuf {
    crate::util::models_base_dir().join("cohere")
}

/// The model file for one size: `<model_dir>/<size>/model.gguf`.
pub fn model_path(size: &str, model_dir: &str) -> PathBuf {
    let base = if model_dir.is_empty() { default_model_dir() } else { crate::util::expand_tilde(model_dir) };
    base.join(size).join(MODEL_FILE)
}

pub fn is_model_downloaded(size: &str, model_dir: &str) -> bool {
    valid_model_size(size) && model_path(size, model_dir).exists()
}

static DOWNLOAD_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Fetch the GGUF file for `size` into `<model_dir>/<size>/model.gguf`.
pub async fn download_model(size: &str, model_dir: &str) -> Result<()> {
    let Some(url) = download_url(size) else {
        bail!("Unknown Cohere Transcribe model '{size}' (expected one of {})", MODEL_SIZES.join(", "));
    };
    let path = model_path(size, model_dir);
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let _guard = DOWNLOAD_LOCK.lock().await;
    if path.exists() {
        return Ok(());
    }
    info!("Downloading Cohere Transcribe model: {url}");
    crate::util::download_file(&url, &path).await?;
    info!("Cohere Transcribe '{size}' model ready at {}", path.display());
    Ok(())
}

// ── Sidecar ───────────────────────────────────────────────────────────────────

pub fn find_sidecar_binary() -> Option<PathBuf> {
    voxctrl_config::find_helper_binary(SIDECAR_NAME)
}

/// Whether this install can run Cohere Transcribe at all: the sidecar ships
/// beside the app. When it is missing, selecting the engine falls back to
/// whisper.cpp, as a Parakeet selection does in a build without Parakeet.
pub fn available() -> bool {
    find_sidecar_binary().is_some()
}

/// The GPU backend the sidecar was compiled with (`"vulkan"`, `"cuda"`,
/// `"metal"`), asked of the sidecar once and cached; `None` for a CPU build or
/// no sidecar. Asked rather than assumed, because the sidecar is built
/// separately from the app (the lesson of `s1_mini::sidecar_gpu_backend`).
pub fn gpu_backend() -> Option<&'static str> {
    static BACKEND: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
    *BACKEND.get_or_init(|| {
        let binary = find_sidecar_binary()?;
        let mut proc = Sidecar::spawn(&binary).ok()?;
        let reply = proc.call("ping", serde_json::json!({})).ok()?;
        match reply.get("backend").and_then(|b| b.as_str()) {
            Some("vulkan") => Some("vulkan"),
            Some("cuda") => Some("cuda"),
            Some("metal") => Some("metal"),
            _ => None,
        }
    })
}

struct Sidecar {
    child: Child,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl Sidecar {
    fn spawn(binary: &std::path::Path) -> Result<Self> {
        let mut cmd = Command::new(binary);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().with_context(|| format!("start {}", binary.display()))?;
        let stdin = BufWriter::new(child.stdin.take().context("sidecar stdin missing")?);
        let stdout = BufReader::new(child.stdout.take().context("sidecar stdout missing")?);
        Ok(Self { child, stdin, stdout, next_id: 1 })
    }

    fn call(&mut self, method: &str, params: serde_json::Value) -> Result<serde_json::Value> {
        let id = self.next_id;
        self.next_id += 1;
        let req = serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let mut line = serde_json::to_string(&req)?;
        line.push('\n');
        self.stdin.write_all(line.as_bytes())?;
        self.stdin.flush()?;

        let mut resp = String::new();
        self.stdout.read_line(&mut resp)?;
        if resp.is_empty() {
            bail!("the Cohere Transcribe sidecar exited unexpectedly");
        }
        let resp: serde_json::Value = serde_json::from_str(&resp)?;
        if let Some(err) = resp.get("error") {
            let msg = err.get("message").and_then(|m| m.as_str()).unwrap_or("unknown error");
            bail!("Cohere Transcribe: {msg}");
        }
        resp.get("result").cloned().context("Cohere Transcribe sidecar sent no result")
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        // Closing stdin ends the sidecar's loop once it finishes the request
        // in hand; kill it too so unloading gives the memory back at once.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Deserialize)]
struct WordOut {
    word: String,
    start_ms: i64,
    end_ms: i64,
}

#[derive(Deserialize)]
struct TranscribeOut {
    text: String,
    language: Option<String>,
    #[serde(default)]
    words: Vec<WordOut>,
}

// ── Backend ───────────────────────────────────────────────────────────────────

pub struct CohereBackend {
    cfg: CohereConfig,
    sidecar: Mutex<Option<Sidecar>>,
    loaded: bool,
}

impl CohereBackend {
    pub fn new(cfg: CohereConfig) -> Self {
        Self { cfg, sidecar: Mutex::new(None), loaded: false }
    }

    /// `threads`: for one request; `None` is this copy's share of the cores.
    fn model_params(&self, threads: Option<usize>) -> serde_json::Value {
        serde_json::json!({
            "model_path": model_path(&self.cfg.model_size, "").to_string_lossy(),
            "gpu": self.cfg.device != "cpu",
            "threads": threads.unwrap_or_else(crate::util::inference_threads).max(1),
        })
    }

    /// The language to ask for: the configured code when the models know it,
    /// otherwise `None` (detect it).
    fn language(&self) -> Option<String> {
        let lang = self.cfg.language.trim().to_ascii_lowercase();
        LANGUAGES.contains(&lang.as_str()).then_some(lang)
    }

    /// Run `f` against the sidecar, starting it if needed. A failed call drops
    /// the process, so the next one starts a fresh sidecar (which reloads the
    /// model on its own) rather than writing to a dead pipe.
    fn with_sidecar<T>(&self, f: impl FnOnce(&mut Sidecar) -> Result<T>) -> Result<T> {
        let mut guard = self.sidecar.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            let binary = find_sidecar_binary().with_context(|| {
                format!("{SIDECAR_NAME} was not found next to VoxCtrl; this install cannot run Cohere Transcribe")
            })?;
            info!("Starting Cohere Transcribe sidecar: {}", binary.display());
            *guard = Some(Sidecar::spawn(&binary)?);
        }
        let result = f(guard.as_mut().expect("started above"));
        if result.is_err() {
            *guard = None;
        }
        result
    }
}

impl TranscriptionBackend for CohereBackend {
    fn name(&self) -> &str {
        "cohere"
    }

    fn load(&mut self) -> Result<()> {
        let size = &self.cfg.model_size;
        if !is_model_downloaded(size, "") {
            bail!(
                "Cohere Transcribe '{size}' model is not downloaded (expected {}). \
                 Open Settings → Engine and download it.",
                model_path(size, "").display()
            );
        }
        let params = self.model_params(None);
        let reply = self.with_sidecar(|s| s.call("load", params))?;
        info!(
            "Cohere Transcribe '{size}' loaded on {}",
            reply.get("device").and_then(|d| d.as_str()).unwrap_or("unknown device")
        );
        self.loaded = true;
        Ok(())
    }

    fn transcribe(&self, req: &TranscribeRequest) -> Result<TranscriptionResult> {
        if !self.loaded {
            bail!("Model not loaded");
        }
        let duration_ms = (req.audio.len() as u64 * 1000 / 16_000) as u32;
        let language = self.language();
        if req.audio.is_empty() {
            return Ok(TranscriptionResult {
                text: String::new(),
                language: language.unwrap_or_default(),
                language_probability: 1.0,
                duration_ms: 0,
                inference_ms: 0,
                word_timestamps: None,
            });
        }

        let t0 = Instant::now();
        let bytes: Vec<u8> = req.audio.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut params = self.model_params(req.threads);
        params["audio_b64"] = base64::engine::general_purpose::STANDARD.encode(bytes).into();
        params["language"] = language.clone().into();
        params["style"] = self.cfg.style.clone().into();
        params["word_timestamps"] = req.word_timestamps.into();

        let reply = self.with_sidecar(|s| s.call("transcribe", params))?;
        let out: TranscribeOut = serde_json::from_value(reply).context("read Cohere Transcribe result")?;

        let word_timestamps = (req.word_timestamps && !out.words.is_empty()).then(|| {
            out.words
                .into_iter()
                .map(|w| WordTimestamp {
                    word: w.word,
                    start_ms: w.start_ms.max(0) as u32,
                    end_ms: w.end_ms.max(0) as u32,
                    probability: 1.0,
                })
                .collect()
        });
        Ok(TranscriptionResult {
            text: out.text,
            language: out.language.or(language).unwrap_or_default(),
            language_probability: 1.0,
            duration_ms,
            inference_ms: t0.elapsed().as_millis() as u32,
            word_timestamps,
        })
    }

    fn unload(&mut self) {
        *self.sidecar.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.loaded = false;
    }

    fn is_loaded(&self) -> bool {
        self.loaded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_size_has_a_download() {
        for size in MODEL_SIZES {
            let url = download_url(size).unwrap();
            assert!(url.starts_with("https://huggingface.co/handy-computer/"), "{url}");
            assert!(url.ends_with(".gguf"), "{url}");
        }
        assert!(download_url("large-v3").is_none());
        assert!(!valid_model_size("large-v3"));
    }

    #[test]
    fn models_live_in_their_own_folder() {
        let p = model_path(NANO, "/tmp/m");
        assert_eq!(p, PathBuf::from("/tmp/m/nano/model.gguf"));
        assert!(model_path(FULL, "").ends_with("cohere/2b/model.gguf"));
        assert!(!is_model_downloaded("nope", "/tmp/m"));
    }

    /// End to end through the real sidecar: needs `voxctrl-cohere-sidecar`
    /// built (`cargo build --release -p voxctrl-cohere-sidecar`), the Nano
    /// model downloaded, and a 16 kHz mono 16-bit WAV in
    /// `VOXCTRL_COHERE_TEST_WAV`. Run with `cargo test -p voxctrl-inference
    /// cohere -- --ignored`.
    #[test]
    #[ignore]
    fn transcribes_through_the_sidecar() {
        let wav = std::env::var("VOXCTRL_COHERE_TEST_WAV").expect("set VOXCTRL_COHERE_TEST_WAV");
        let bytes = std::fs::read(wav).unwrap();
        let data = bytes.windows(4).position(|w| w == b"data").expect("no data chunk") + 8;
        let audio: Vec<f32> =
            bytes[data..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect();

        let cfg = CohereConfig { language: "en".into(), device: "cpu".into(), ..CohereConfig::default() };
        let mut backend = CohereBackend::new(cfg);
        backend.load().unwrap();
        let req = TranscribeRequest { audio, word_timestamps: true, ..Default::default() };
        let first = backend.transcribe(&req).unwrap();
        println!("{} ({} ms)", first.text, first.inference_ms);
        assert!(!first.text.is_empty());
        assert_eq!(first.language, "en");
        assert!(first.word_timestamps.as_ref().is_some_and(|w| !w.is_empty()));

        // A second pass reuses the loaded model; after unload it starts again.
        assert_eq!(backend.transcribe(&req).unwrap().text, first.text);
        backend.unload();
        backend.load().unwrap();
        assert_eq!(backend.transcribe(&req).unwrap().text, first.text);
    }

    #[test]
    fn unsupported_languages_are_detected() {
        let mut cfg = CohereConfig { language: "EN".into(), ..CohereConfig::default() };
        assert_eq!(CohereBackend::new(cfg.clone()).language(), Some("en".into()));
        cfg.language = "auto".into();
        assert_eq!(CohereBackend::new(cfg.clone()).language(), None);
        cfg.language = "sv".into();
        assert_eq!(CohereBackend::new(cfg).language(), None);
    }
}
