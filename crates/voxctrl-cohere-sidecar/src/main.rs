//! VoxCtrl's Cohere Transcribe sidecar.
//!
//! Runs Cohere Transcribe 2 (2B) and Cohere Transcribe 2 Nano (450M) GGUF
//! models through transcribe.cpp (<https://github.com/handy-computer/transcribe.cpp>),
//! in a process of its own. `voxctrl_inference::cohere` starts it and keeps it
//! alive while the engine is loaded.
//!
//! Why a separate process: transcribe.cpp vendors ggml 1.x and whisper-rs
//! vendors ggml 0.9. Linked into one binary they leave one copy of each
//! `ggml_*` symbol, so one of the two engines would run against the other's
//! ggml. `voxctrl-llm-sidecar` exists for the same reason (llama.cpp).
//!
//! Protocol: newline-delimited JSON-RPC 2.0 on stdin/stdout, one request at a
//! time. Logs go to stderr.
//!
//! - `ping` → `{ status, backend, version, model_loaded }`; `backend` is the
//!   GPU backend this binary was compiled with (`"vulkan"`, `"cuda"`,
//!   `"metal"`) or `"cpu"`.
//! - `load { model_path, gpu, threads }` → `{ arch, device }`. Loading the
//!   model already loaded with the same settings is a no-op, and a different
//!   `threads` alone keeps the model and only reopens its session, so a
//!   caller may ask for a different number with every `transcribe`.
//! - `transcribe { model_path, gpu, threads, audio_b64, language, style,
//!   word_timestamps }` → `{ text, language, words, encode_ms, decode_ms }`.
//!   `audio_b64` is 16 kHz mono `f32` little-endian samples, base64-encoded.
//!   Loads the model first if needed, so a restarted sidecar recovers on its
//!   own.
//! - `unload` → `{}`.

use std::io::{self, BufRead, Write};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use transcribe_cpp::{
    Backend, Model, ModelOptions, RunOptions, Session, SessionOptions, TimestampKind, TranscriptStyle,
};

/// The languages Cohere Transcribe 2 was trained on. Anything else is sent
/// as "detect the language" rather than failing the dictation.
const LANGUAGES: [&str; 14] = ["ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh"];

#[derive(Debug, Deserialize)]
struct Request {
    id: Option<serde_json::Value>,
    method: String,
    #[serde(default)]
    params: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct LoadParams {
    model_path: String,
    /// Run on the GPU when this build has one. Absent = yes.
    #[serde(default)]
    gpu: Option<bool>,
    /// CPU threads; 0 or absent = transcribe.cpp's default.
    #[serde(default)]
    threads: Option<i32>,
}

#[derive(Debug, Deserialize)]
struct TranscribeParams {
    #[serde(flatten)]
    load: LoadParams,
    audio_b64: String,
    /// ISO 639-1 code, or absent/"auto" to detect it.
    #[serde(default)]
    language: Option<String>,
    /// "clean" (no fillers or repeats) or "verbatim".
    #[serde(default)]
    style: Option<String>,
    #[serde(default)]
    word_timestamps: bool,
}

#[derive(Serialize)]
struct PingResult {
    status: &'static str,
    backend: &'static str,
    version: String,
    model_loaded: bool,
}

#[derive(Serialize)]
struct LoadResult {
    arch: String,
    device: String,
}

#[derive(Serialize)]
struct WordOut {
    word: String,
    start_ms: i64,
    end_ms: i64,
}

#[derive(Serialize)]
struct TranscribeResult {
    text: String,
    language: Option<String>,
    words: Vec<WordOut>,
    encode_ms: f32,
    decode_ms: f32,
}

struct Loaded {
    /// The model file and whether it was asked onto the GPU.
    key: (String, bool),
    /// CPU threads `session` was opened with.
    threads: i32,
    // Declared before `model` so it is dropped first.
    session: Session,
    model: Model,
}

fn compiled_backend() -> &'static str {
    if cfg!(feature = "cuda") {
        "cuda"
    } else if cfg!(feature = "vulkan") {
        "vulkan"
    } else if cfg!(feature = "metal") {
        "metal"
    } else {
        "cpu"
    }
}

fn load(state: &mut Option<Loaded>, p: &LoadParams) -> Result<LoadResult, String> {
    let gpu = p.gpu.unwrap_or(true);
    let threads = p.threads.unwrap_or(0).max(0);
    let key = (p.model_path.clone(), gpu);
    if let Some(l) = state.as_mut().filter(|l| l.key == key) {
        if l.threads != threads {
            // The thread count belongs to the session, not the model: open a
            // new one on the model already in memory. The old session is
            // dropped by the assignment, after the new one exists.
            let options = SessionOptions { n_threads: threads, ..Default::default() };
            l.session = l.model.session_with(&options).map_err(|e| format!("open session: {e}"))?;
            l.threads = threads;
        }
        return Ok(LoadResult { arch: l.model.arch(), device: l.model.backend() });
    }
    // Free the old model before reading the new one, so a switch between the
    // 2B model and Nano never holds both in memory.
    *state = None;

    let options = ModelOptions { backend: if gpu { Backend::Auto } else { Backend::Cpu }, ..Default::default() };
    let model = Model::load_with(&p.model_path, &options).map_err(|e| format!("load {}: {e}", p.model_path))?;
    let session_options = SessionOptions { n_threads: threads, ..Default::default() };
    let session = model.session_with(&session_options).map_err(|e| format!("open session: {e}"))?;
    let result = LoadResult { arch: model.arch(), device: model.backend() };
    tracing::info!("Loaded {} ({}) on {}", p.model_path, result.arch, result.device);
    *state = Some(Loaded { key, threads, session, model });
    Ok(result)
}

fn decode_audio(b64: &str) -> Result<Vec<f32>, String> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| format!("audio_b64: {e}"))?;
    if bytes.len() % 4 != 0 {
        return Err("audio_b64 is not a whole number of f32 samples".into());
    }
    Ok(bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
}

/// The language to pass to the model: a supported code as given, otherwise
/// `None` (detect it).
fn language_option(language: Option<&str>) -> Option<String> {
    let code = language?.trim().to_ascii_lowercase();
    let code = code.split(['-', '_']).next().unwrap_or("");
    LANGUAGES.contains(&code).then(|| code.to_string())
}

fn transcribe(state: &mut Option<Loaded>, p: TranscribeParams) -> Result<TranscribeResult, String> {
    load(state, &p.load)?;
    let pcm = decode_audio(&p.audio_b64)?;
    let loaded = state.as_mut().expect("loaded above");

    let language = language_option(p.language.as_deref());
    let options = RunOptions {
        language: language.clone(),
        transcript_style: match p.style.as_deref() {
            Some("verbatim") => TranscriptStyle::Verbatim,
            _ => TranscriptStyle::Clean,
        },
        timestamps: if p.word_timestamps { TimestampKind::Word } else { TimestampKind::None },
        ..Default::default()
    };
    let t = loaded.session.run(&pcm, &options).map_err(|e| format!("transcribe: {e}"))?;
    Ok(TranscribeResult {
        text: t.text.trim().to_string(),
        // Cohere does not report the language it detected; echo the one asked for.
        language: t.language.or(language),
        words: t
            .words
            .into_iter()
            .map(|w| WordOut { word: w.text.trim().to_string(), start_ms: w.t0_ms, end_ms: w.t1_ms })
            .collect(),
        encode_ms: t.timings.encode_ms,
        decode_ms: t.timings.decode_ms,
    })
}

fn params<T: for<'de> Deserialize<'de>>(p: Option<serde_json::Value>) -> Result<T, String> {
    serde_json::from_value(p.unwrap_or(serde_json::Value::Null)).map_err(|e| format!("invalid params: {e}"))
}

fn reply(out: &mut impl Write, id: serde_json::Value, result: Result<serde_json::Value, String>) {
    let msg = match result {
        Ok(result) => serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(message) => {
            tracing::warn!("{message}");
            serde_json::json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": message } })
        }
    };
    let _ = writeln!(out, "{msg}");
    let _ = out.flush();
}

fn to_value<T: Serialize>(r: Result<T, String>) -> Result<serde_json::Value, String> {
    r.and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()))
}

fn main() {
    tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    tracing::info!("Starting VoxCtrl Cohere Transcribe sidecar (transcribe.cpp {})", transcribe_cpp::version());

    let mut state: Option<Loaded> = None;
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let req: Request = match serde_json::from_str(line) {
            Ok(r) => r,
            Err(e) => {
                reply(&mut out, serde_json::Value::Null, Err(format!("parse error: {e}")));
                continue;
            }
        };
        let id = req.id.unwrap_or(serde_json::Value::Null);
        let result = match req.method.as_str() {
            "ping" => to_value(Ok(PingResult {
                status: "ok",
                backend: compiled_backend(),
                version: transcribe_cpp::version(),
                model_loaded: state.is_some(),
            })),
            "load" => to_value(params::<LoadParams>(req.params).and_then(|p| load(&mut state, &p))),
            "transcribe" => to_value(params::<TranscribeParams>(req.params).and_then(|p| transcribe(&mut state, p))),
            "unload" => {
                state = None;
                Ok(serde_json::json!({}))
            }
            other => Err(format!("unknown method: {other}")),
        };
        reply(&mut out, id, result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_outside_the_fourteen_are_detected() {
        assert_eq!(language_option(Some("en")), Some("en".into()));
        assert_eq!(language_option(Some("en-US")), Some("en".into()));
        assert_eq!(language_option(Some("PT_br")), Some("pt".into()));
        assert_eq!(language_option(Some("auto")), None);
        assert_eq!(language_option(Some("sv")), None);
        assert_eq!(language_option(Some("")), None);
        assert_eq!(language_option(None), None);
    }

    #[test]
    fn audio_round_trips_through_base64() {
        let samples = [0.0f32, 0.5, -1.0, 0.25];
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        assert_eq!(decode_audio(&b64).unwrap(), samples);
        assert!(decode_audio("AAA=").is_err());
    }
}
