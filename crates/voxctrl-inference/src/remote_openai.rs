use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use bytes::Bytes;
use reqwest::header::CONTENT_TYPE;
use tracing::{debug, warn};
use voxctrl_config::RemoteOpenAiConfig;

use crate::backend::{TranscribeRequest, TranscriptionBackend, TranscriptionResult};

/// How long an idle connection is kept for reuse: under a VoxCtrl server's
/// 30-second keep-alive limit, so the app never sends a request down a
/// connection the server is just closing (which fails as "connection closed
/// before message completed").
const POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(20);

/// Header naming what a transcription request is for. `live` marks a
/// live-text pass, which a VoxCtrl server answers only when it is idle
/// (503 otherwise) so that it never delays a dictation. Absent means a
/// dictation. Not a form field: other OpenAI-compatible servers may refuse
/// unknown fields, and every one of them ignores an unknown header.
pub const PURPOSE_HEADER: &str = "x-voxctrl-purpose";
pub const PURPOSE_LIVE: &str = "live";

/// How long to wait for the server to accept a connection, separately from
/// how long a transcription may take. A server that is switched off or on
/// another network does not refuse the connection, it just never answers, and
/// without this the whole request timeout (30 s by default) passes before a
/// dictation can be handed to the fallback engine or reported as failed.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);

/// Normalizes an endpoint into the full `/v1/audio/transcriptions` URL.
pub fn normalize_transcription_url(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if trimmed.ends_with("/audio/transcriptions") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/audio/transcriptions")
    } else {
        format!("{trimmed}/v1/audio/transcriptions")
    }
}

/// Normalizes an endpoint into the `/v1/models` URL for probing available models.
pub fn normalize_models_url(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    if let Some(base) = trimmed.strip_suffix("/audio/transcriptions") {
        format!("{base}/models")
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/models")
    } else {
        format!("{trimmed}/v1/models")
    }
}

/// Normalizes an endpoint into the server's `/health` URL, which sits beside
/// `/v1` rather than under it.
pub fn normalize_health_url(endpoint: &str) -> String {
    let trimmed = endpoint.trim().trim_end_matches('/');
    let base = trimmed.strip_suffix("/audio/transcriptions").unwrap_or(trimmed);
    let base = base.strip_suffix("/v1").unwrap_or(base);
    format!("{base}/health")
}

/// Convert 16 kHz mono f32 samples to 16-bit PCM little-endian bytes.
pub fn samples_to_pcm16(samples: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for &sample in samples {
        let clamped = sample.clamp(-1.0, 1.0);
        let s = (clamped * 32767.0) as i16;
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    bytes
}

/// Create a 44-byte WAV header for streaming (unknown/infinite data size).
pub fn create_streaming_wav_header() -> [u8; 44] {
    let mut header = [0u8; 44];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    header[8..12].copy_from_slice(b"WAVE");
    header[12..16].copy_from_slice(b"fmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    header[22..24].copy_from_slice(&1u16.to_le_bytes()); // Mono
    header[24..28].copy_from_slice(&16000u32.to_le_bytes()); // 16 kHz
    header[28..32].copy_from_slice(&(16000u32 * 2).to_le_bytes()); // Byte rate
    header[32..34].copy_from_slice(&2u16.to_le_bytes()); // Block align
    header[34..36].copy_from_slice(&16u16.to_le_bytes()); // 16 bits
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    header
}

/// Create a standard 44-byte WAV header for known PCM byte length.
pub fn create_wav_header(pcm_byte_len: u32) -> [u8; 44] {
    let mut header = [0u8; 44];
    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&(pcm_byte_len + 36).to_le_bytes());
    header[8..12].copy_from_slice(b"WAVE");
    header[12..16].copy_from_slice(b"fmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    header[22..24].copy_from_slice(&1u16.to_le_bytes()); // Mono
    header[24..28].copy_from_slice(&16000u32.to_le_bytes()); // 16 kHz
    header[28..32].copy_from_slice(&(16000u32 * 2).to_le_bytes());
    header[32..34].copy_from_slice(&2u16.to_le_bytes());
    header[34..36].copy_from_slice(&16u16.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&pcm_byte_len.to_le_bytes());
    header
}

/// Encode f32 samples at 16 kHz mono into a complete WAV file.
pub fn encode_wav(samples: &[f32]) -> Vec<u8> {
    let pcm = samples_to_pcm16(samples);
    let header = create_wav_header(pcm.len() as u32);
    let mut out = Vec::with_capacity(header.len() + pcm.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&pcm);
    out
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RemoteSttTestResult {
    pub success: bool,
    pub message: String,
    pub models: Vec<String>,
}

/// Parse OpenAI `/v1/audio/transcriptions` response body.
pub fn parse_transcription_response(bytes: &[u8], duration_ms: u32, inference_ms: u32) -> Result<TranscriptionResult> {
    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(bytes) {
        if let Some(err_obj) = val.get("error") {
            let msg = err_obj.get("message").and_then(|m| m.as_str()).unwrap_or("Unknown remote error");
            return Err(anyhow!("Remote speech engine error: {msg}"));
        }

        if let Some(text) = val.get("text").and_then(|t| t.as_str()) {
            let language = val.get("language").and_then(|l| l.as_str()).unwrap_or("en").to_string();
            return Ok(TranscriptionResult {
                text: text.to_string(),
                language,
                language_probability: 1.0,
                duration_ms,
                inference_ms,
                word_timestamps: None,
            });
        }
    }

    // Some servers return plain text
    let text = String::from_utf8_lossy(bytes).trim().to_string();
    if !text.is_empty() {
        return Ok(TranscriptionResult {
            text,
            language: "en".into(),
            language_probability: 1.0,
            duration_ms,
            inference_ms,
            word_timestamps: None,
        });
    }

    Err(anyhow!("Unexpected response format from remote speech engine: {}", String::from_utf8_lossy(bytes)))
}

/// The header a VoxCtrl server knows this client by (see [`set_client_id`]).
pub const CLIENT_HEADER: &str = "x-voxctrl-client";

static CLIENT_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Name this client on every transcription request, by the same id its
/// uploaded voices and voice sample are kept under on a VoxCtrl server, so
/// the server can isolate the voice this client enrolled. Set once at
/// startup; other servers ignore the header.
pub fn set_client_id(id: String) {
    let _ = CLIENT_ID.set(id);
}

/// The id set by [`set_client_id`], if any.
pub(crate) fn client_id() -> Option<String> {
    CLIENT_ID.get().map(|id| id.trim().to_string()).filter(|id| !id.is_empty())
}

fn attach_auth(req: reqwest::RequestBuilder, api_key: Option<&str>) -> reqwest::RequestBuilder {
    let req = match CLIENT_ID.get().map(|id| id.trim()).filter(|id| !id.is_empty()) {
        Some(id) => req.header(CLIENT_HEADER, id),
        None => req,
    };
    attach_key(req, api_key)
}

fn attach_key(req: reqwest::RequestBuilder, api_key: Option<&str>) -> reqwest::RequestBuilder {
    match api_key {
        Some(k) if !k.trim().is_empty() => req.bearer_auth(k.trim()),
        _ => req,
    }
}

// ── Streaming Session ─────────────────────────────────────────────────────────

/// An active streaming transcription session.
/// Uploads audio chunks to the remote OpenAI STT endpoint over HTTP chunked streaming
/// while recording is active, minimizing end-of-speech turnaround time.
pub struct RemoteStreamingSession {
    chunk_tx: Option<tokio::sync::mpsc::UnboundedSender<Vec<f32>>>,
    result_rx: tokio::sync::oneshot::Receiver<Result<TranscriptionResult>>,
    /// Everything recorded so far, kept by [`send_chunk`](Self::send_chunk)
    /// itself: the second upload after a failed stream is made from this, so
    /// it must not depend on how much the stream got round to sending.
    buffered_samples: Arc<Mutex<Vec<f32>>>,
    /// Set once the recording is over. The server's answer is timed from
    /// then, and a second upload waits for it.
    recording_done_tx: tokio::sync::watch::Sender<bool>,
}

impl RemoteStreamingSession {
    /// Start a new streaming session. Connects to the remote endpoint and starts streaming
    /// multipart body immediately.
    pub fn start(config: RemoteOpenAiConfig, initial_prompt: Option<String>, handle: &tokio::runtime::Handle) -> Self {
        let (chunk_tx, mut chunk_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<f32>>();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let (recording_done_tx, mut recording_done_rx) = tokio::sync::watch::channel(false);

        let buffered_samples = Arc::new(Mutex::new(Vec::<f32>::new()));
        let buffered_for_fallback = buffered_samples.clone();

        let cfg_clone = config.clone();
        let prompt_clone = initial_prompt.clone();

        handle.spawn(async move {
            let start_inst = Instant::now();
            let boundary = format!("----VoxCtrlBoundary{:016x}", rand_u64());

            // 1. Build multipart preamble
            let mut preamble = Vec::new();

            // model field
            preamble.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            preamble.extend_from_slice(b"Content-Disposition: form-data; name=\"model\"\r\n\r\n");
            preamble.extend_from_slice(cfg_clone.model.as_bytes());
            preamble.extend_from_slice(b"\r\n");

            // response_format field
            preamble.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            preamble.extend_from_slice(b"Content-Disposition: form-data; name=\"response_format\"\r\n\r\njson\r\n");

            // language field (if set)
            if !cfg_clone.language.trim().is_empty() && cfg_clone.language.trim() != "auto" {
                preamble.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
                preamble.extend_from_slice(b"Content-Disposition: form-data; name=\"language\"\r\n\r\n");
                preamble.extend_from_slice(cfg_clone.language.trim().as_bytes());
                preamble.extend_from_slice(b"\r\n");
            }

            // prompt field (if provided)
            if let Some(ref p) = prompt_clone {
                if !p.trim().is_empty() {
                    preamble.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
                    preamble.extend_from_slice(b"Content-Disposition: form-data; name=\"prompt\"\r\n\r\n");
                    preamble.extend_from_slice(p.trim().as_bytes());
                    preamble.extend_from_slice(b"\r\n");
                }
            }

            // file header
            preamble.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            preamble.extend_from_slice(b"Content-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n");
            preamble.extend_from_slice(b"Content-Type: audio/wav\r\n\r\n");

            // 44-byte streaming WAV header
            let wav_header = create_streaming_wav_header();
            preamble.extend_from_slice(&wav_header);

            let trailing_boundary = format!("\r\n--{boundary}--\r\n");

            // Stream construction
            let trailing_bytes = Some(Bytes::from(trailing_boundary));

            enum StreamState {
                Preamble(Bytes),
                Streaming,
                Trailing(Bytes),
                Done,
            }

            let mut state = StreamState::Preamble(Bytes::from(preamble));

            let body_stream = futures_util::stream::poll_fn(move |_cx| {
                match &mut state {
                    StreamState::Preamble(bytes) => {
                        let b = std::mem::take(bytes);
                        state = StreamState::Streaming;
                        std::task::Poll::Ready(Some(Ok::<Bytes, std::io::Error>(b)))
                    }
                    StreamState::Streaming => {
                        match chunk_rx.poll_recv(_cx) {
                            std::task::Poll::Ready(Some(chunk)) => {
                                let pcm = samples_to_pcm16(&chunk);
                                std::task::Poll::Ready(Some(Ok(Bytes::from(pcm))))
                            }
                            std::task::Poll::Ready(None) => {
                                // Channel closed -> emit trailing boundary
                                if let Some(trailing) = trailing_bytes.clone() {
                                    state = StreamState::Trailing(trailing);
                                    if let StreamState::Trailing(b) = &mut state {
                                        let taken = std::mem::take(b);
                                        state = StreamState::Done;
                                        std::task::Poll::Ready(Some(Ok(taken)))
                                    } else {
                                        std::task::Poll::Ready(None)
                                    }
                                } else {
                                    state = StreamState::Done;
                                    std::task::Poll::Ready(None)
                                }
                            }
                            std::task::Poll::Pending => std::task::Poll::Pending,
                        }
                    }
                    StreamState::Trailing(bytes) => {
                        let b = std::mem::take(bytes);
                        state = StreamState::Done;
                        std::task::Poll::Ready(Some(Ok(b)))
                    }
                    StreamState::Done => std::task::Poll::Ready(None),
                }
            });

            // No timeout on the request itself: it is open for as long as
            // the user talks. `timeout_secs` is how long the server gets to
            // answer once they have stopped.
            let client = match streaming_http_client(&cfg_clone.endpoint, cfg_clone.tls_fingerprint.as_deref()) {
                Ok(c) => c,
                Err(e) => {
                    let _ = result_tx.send(Err(e));
                    return;
                }
            };
            let answer_timeout = Duration::from_secs(cfg_clone.timeout_secs);

            let url = normalize_transcription_url(&cfg_clone.endpoint);
            let mut req = client
                .post(&url)
                .header(CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
                .body(reqwest::Body::wrap_stream(body_stream));

            req = attach_auth(req, cfg_clone.api_key.as_deref());

            debug!("Starting streaming upload to {url}");
            // The answer is due `timeout_secs` after the recording ends,
            // however long the recording was. Timing the whole request, as
            // this did before, failed every dictation longer than the timeout
            // (30 s by default) while it was still being spoken. A session
            // dropped unfinished counts as ended, so this never waits for ever.
            let mut ended = recording_done_rx.clone();
            let overdue = async move {
                let _ = ended.wait_for(|done| *done).await;
                tokio::time::sleep(answer_timeout).await;
            };
            let res = tokio::select! {
                res = req.send() => res,
                _ = overdue => {
                    let _ = result_tx.send(Err(anyhow!("The speech server at {url} {NO_ANSWER_IN_TIME}")));
                    return;
                }
            };

            match res {
                Ok(resp) if resp.status().is_success() => {
                    let inference_ms = start_inst.elapsed().as_millis() as u32;
                    let body_bytes = resp.bytes().await.unwrap_or_default();
                    let total_samples = buffered_for_fallback.lock().unwrap_or_else(|e| e.into_inner()).len();
                    let duration_ms = (total_samples as f32 / 16.0) as u32;
                    let result = parse_transcription_response(&body_bytes, duration_ms, inference_ms);
                    let _ = result_tx.send(result);
                }
                // The server read the request and refused it for a reason a
                // second, buffered upload would not change: a wrong key, a
                // full queue, a failed transcription, an encrypted server
                // asked over plain HTTP. Sending the whole recording again
                // would only double the wait and the server's work.
                Ok(resp) if !streaming_rejected(resp.status().as_u16()) => {
                    let status = resp.status();
                    let body_bytes = resp.bytes().await.unwrap_or_default();
                    let _ = result_tx.send(Err(error_from_response(status, &body_bytes)));
                }
                // Not reached at all, or reached and silent until the timeout:
                // a second attempt would wait out the same thing again.
                Err(e) if e.is_connect() || e.is_timeout() => {
                    let context = if e.is_connect() {
                        format!("Could not connect to the speech server at {url}")
                    } else {
                        format!("The speech server at {url} did not answer in time")
                    };
                    let _ = result_tx.send(Err(anyhow::Error::new(e).context(context)));
                }
                err => {
                    // The server would not take a streamed upload (HTTP 411
                    // Length Required and the like, from an OpenAI-compatible
                    // server that is not VoxCtrl's), or the stream broke part
                    // way: send the recording again as an ordinary upload.
                    warn!(
                        "Streaming upload failed or rejected ({:?}), retrying with standard multipart",
                        err.as_ref().map(|r| r.status())
                    );

                    // A stream can break while the user is still talking. The
                    // second upload has to be the whole recording, so it waits
                    // for the recording to end: sent now, it would carry only
                    // the opening words, and their transcript would be
                    // delivered as if it were the whole dictation.
                    if recording_done_rx.wait_for(|done| *done).await.is_err() {
                        // The session was dropped without being finished:
                        // nobody is waiting for a transcript.
                        return;
                    }

                    let samples = buffered_for_fallback.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    if samples.is_empty() {
                        let _ = result_tx.send(Err(anyhow!("No audio was captured")));
                        return;
                    }

                    // An ordinary upload, so an ordinary client: one whose
                    // timeout covers the whole request.
                    let client =
                        match http_client(&cfg_clone.endpoint, cfg_clone.tls_fingerprint.as_deref(), answer_timeout) {
                            Ok(c) => c,
                            Err(e) => {
                                let _ = result_tx.send(Err(e));
                                return;
                            }
                        };
                    let fallback_res = execute_multipart_transcribe(
                        &client,
                        &cfg_clone,
                        prompt_clone.as_deref(),
                        &samples,
                        Instant::now(),
                        Upload::Dictation,
                    )
                    .await;
                    let _ = result_tx.send(fallback_res);
                }
            }
        });

        Self { chunk_tx: Some(chunk_tx), result_rx, buffered_samples, recording_done_tx }
    }

    /// Feed a newly recorded audio chunk to the live stream.
    pub fn send_chunk(&self, chunk: Vec<f32>) {
        // Kept here rather than as the stream sends it: once a stream has
        // failed nothing reads the channel, and the chunks recorded after
        // that are exactly the ones a second upload must not lose.
        self.buffered_samples.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&chunk);
        if let Some(ref tx) = self.chunk_tx {
            let _ = tx.send(chunk);
        }
    }

    /// Complete recording, signal EOF on the upload stream, and await the transcription response.
    pub async fn finish(mut self) -> Result<TranscriptionResult> {
        // Drop the channel sender to signal end of stream
        drop(self.chunk_tx.take());
        // The recording is complete: the server's answer is now on the
        // clock, and a second upload, if one is needed, may go.
        self.recording_done_tx.send_replace(true);

        self.result_rx.await.map_err(|_| anyhow!("Streaming transcription task cancelled"))?
    }

    /// Blocking finish for synchronous execution in coordinator threads.
    pub fn finish_sync(self, handle: &tokio::runtime::Handle) -> Result<TranscriptionResult> {
        handle.block_on(self.finish())
    }

    /// Access the accumulated samples for noise-gate / RMS checks.
    pub fn buffered_samples(&self) -> Vec<f32> {
        self.buffered_samples.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// Whether a server that answered a streamed upload with `status` might take
/// the same audio as an ordinary upload with a `Content-Length`.
///
/// VoxCtrl's server takes streamed uploads; this is for other
/// OpenAI-compatible servers, which may refuse a chunked body as a bad or
/// unsupported request. Every other refusal (a wrong key, too large, too many
/// requests, an encrypted server spoken to over plain HTTP, an error on the
/// server's side) would be given again, so it is reported instead.
fn streaming_rejected(status: u16) -> bool {
    matches!(status, 400 | 411 | 415 | 501 | 505)
}

/// The error for a refused transcription request: the status, and the
/// server's own message when it sent one in the usual `{"error": {"message"}}`
/// envelope (written to be shown to a person), else the body as it came.
/// "HTTP <code>" stays in the text: [`failure_reason`] looks for it.
fn error_from_response(status: reqwest::StatusCode, body: &[u8]) -> anyhow::Error {
    let text = String::from_utf8_lossy(body);
    let detail = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error")?.get("message")?.as_str().map(str::to_string))
        .unwrap_or_else(|| text.trim().to_string());
    anyhow!("Remote speech engine returned HTTP {status}: {detail}")
}

/// Fallback / Standard multipart POST to `/v1/audio/transcriptions`.
/// One ordinary upload of a whole recording, for a dictation (not a live pass).
pub(crate) async fn transcribe_upload(
    client: &reqwest::Client,
    cfg: &RemoteOpenAiConfig,
    prompt: Option<&str>,
    audio: &[f32],
    start_inst: Instant,
) -> Result<TranscriptionResult> {
    execute_multipart_transcribe(client, cfg, prompt, audio, start_inst, Upload::Dictation).await
}

/// What an upload to the server is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Upload {
    Dictation,
    /// A live-text pass (see [`PURPOSE_HEADER`]).
    Live,
    /// Part of a recording of everybody in the room (docs/recording-notes.md).
    /// It names no client, or the server would leave out all voices but the
    /// one this client enrolled.
    Room,
}

async fn execute_multipart_transcribe(
    client: &reqwest::Client,
    cfg: &RemoteOpenAiConfig,
    prompt: Option<&str>,
    audio: &[f32],
    start_inst: Instant,
    upload: Upload,
) -> Result<TranscriptionResult> {
    let url = normalize_transcription_url(&cfg.endpoint);
    let wav_bytes = encode_wav(audio);
    let duration_ms = (audio.len() as f32 / 16.0) as u32;

    let mut form = reqwest::multipart::Form::new()
        .text("model", cfg.model.clone())
        .text("response_format", "json")
        .part("file", reqwest::multipart::Part::bytes(wav_bytes).file_name("audio.wav").mime_str("audio/wav")?);

    if !cfg.language.trim().is_empty() && cfg.language.trim() != "auto" {
        form = form.text("language", cfg.language.trim().to_string());
    }

    if let Some(p) = prompt {
        if !p.trim().is_empty() {
            form = form.text("prompt", p.trim().to_string());
        }
    }

    let mut req = client.post(&url).multipart(form);
    if upload == Upload::Live {
        // A VoxCtrl server skips a live pass rather than queue it behind a
        // dictation; any other server ignores the header.
        req = req.header(PURPOSE_HEADER, PURPOSE_LIVE);
    }
    req = match upload {
        Upload::Room => attach_key(req, cfg.api_key.as_deref()),
        _ => attach_auth(req, cfg.api_key.as_deref()),
    };

    let resp = req.send().await.with_context(|| format!("Failed to send transcription request to {url}"))?;

    let inference_ms = start_inst.elapsed().as_millis() as u32;
    let status = resp.status();
    let body_bytes = resp.bytes().await.unwrap_or_default();

    if !status.is_success() {
        return Err(error_from_response(status, &body_bytes));
    }

    parse_transcription_response(&body_bytes, duration_ms, inference_ms)
}

// ── Backend Implementation ───────────────────────────────────────────────────

/// TranscriptionBackend implementation for remote OpenAI-compatible STT.
pub struct RemoteOpenAiBackend {
    config: RemoteOpenAiConfig,
    /// `Err` holds why no connection can be made with these settings (a
    /// paired server given an unencrypted address, say), reported when a
    /// dictation is attempted.
    client: std::result::Result<reqwest::Client, String>,
    /// The runtime requests run on when the caller has none (the inference
    /// worker's threads). Kept for the backend's life: a connection belongs
    /// to the runtime that opened it, so a runtime made per request threw
    /// the connection away with it, and every live pass paid for a new TCP
    /// and TLS handshake before the server heard a byte.
    runtime: std::sync::OnceLock<std::result::Result<tokio::runtime::Runtime, String>>,
    /// Everybody in the room is wanted, not only this client's enrolled voice.
    room: bool,
}

impl RemoteOpenAiBackend {
    pub fn new(config: RemoteOpenAiConfig) -> Self {
        let client =
            http_client(&config.endpoint, config.tls_fingerprint.as_deref(), Duration::from_secs(config.timeout_secs))
                .map_err(|e| format!("{e:#}"));
        Self { config, client, runtime: std::sync::OnceLock::new(), room: false }
    }

    /// The same server for a recording of everybody in the room: it is not
    /// asked to isolate this client's voice.
    pub fn for_room(config: RemoteOpenAiConfig) -> Self {
        let mut backend = Self::new(config);
        backend.room = true;
        backend
    }

    fn runtime(&self) -> Result<&tokio::runtime::Runtime> {
        self.runtime
            .get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .thread_name("voxctrl-remote")
                    .enable_all()
                    .build()
                    .map_err(|e| format!("{e:#}"))
            })
            .as_ref()
            .map_err(|e| anyhow!("Could not start the network runtime: {e}"))
    }
}

impl Drop for RemoteOpenAiBackend {
    // A runtime dropped the ordinary way panics when that happens on an
    // async thread; this one has nothing left that anyone is waiting for.
    fn drop(&mut self) {
        if let Some(Ok(runtime)) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// The HTTP client for a server: encrypted to its paired certificate when a
/// fingerprint is saved, and never falling back to an unpinned connection.
pub(crate) fn http_client(endpoint: &str, tls_fingerprint: Option<&str>, timeout: Duration) -> Result<reqwest::Client> {
    build_http_client(endpoint, tls_fingerprint, Some(timeout))
}

/// [`http_client`] for the upload that streams while the user is talking.
///
/// reqwest's timeout covers a request from its first byte to the last byte of
/// the answer, and this request stays open for as long as the user speaks. So
/// it has none: [`RemoteStreamingSession`] times the server's answer itself,
/// from the moment the recording ends. Connecting is still limited.
fn streaming_http_client(endpoint: &str, tls_fingerprint: Option<&str>) -> Result<reqwest::Client> {
    build_http_client(endpoint, tls_fingerprint, None)
}

fn build_http_client(
    endpoint: &str,
    tls_fingerprint: Option<&str>,
    timeout: Option<Duration>,
) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder().connect_timeout(CONNECT_TIMEOUT).pool_idle_timeout(POOL_IDLE_TIMEOUT);
    if let Some(timeout) = timeout {
        builder = builder.timeout(timeout);
    }
    voxctrl_pairing::pin(builder, endpoint, tls_fingerprint)?.build().context("Could not set up the connection")
}

impl TranscriptionBackend for RemoteOpenAiBackend {
    fn name(&self) -> &str {
        "remote-openai"
    }

    fn load(&mut self) -> Result<()> {
        Ok(())
    }

    fn transcribe(&self, req: &TranscribeRequest) -> Result<TranscriptionResult> {
        let start = Instant::now();
        let client = self.client.clone().map_err(|reason| anyhow!(reason))?;
        let cfg = self.config.clone();
        let prompt = req.initial_prompt.clone();
        let audio = req.audio.clone();
        // An interim pass is live text; the dictation itself is streamed by
        // `RemoteStreamingSession`, or arrives here without a session.
        let upload = match (self.room, req.interim_session.is_some()) {
            (true, _) => Upload::Room,
            (false, true) => Upload::Live,
            (false, false) => Upload::Dictation,
        };

        match tokio::runtime::Handle::try_current() {
            Ok(handle) => std::thread::spawn(move || {
                handle.block_on(async move {
                    execute_multipart_transcribe(&client, &cfg, prompt.as_deref(), &audio, start, upload).await
                })
            })
            .join()
            .unwrap_or_else(|_| Err(anyhow!("Transcription thread panicked"))),
            // Several threads may send at once (a live pass beside a fallback
            // dictation), so each blocks on its own request, not the runtime.
            Err(_) => self.runtime()?.block_on(async move {
                execute_multipart_transcribe(&client, &cfg, prompt.as_deref(), &audio, start, upload).await
            }),
        }
    }

    fn unload(&mut self) {}

    fn is_loaded(&self) -> bool {
        true
    }
}

// ── Connection Testing ────────────────────────────────────────────────────────

/// The model ids the server lists at `/v1/models`, or none if it lists none.
pub(crate) async fn discover_models(client: &reqwest::Client, endpoint: &str, api_key: Option<&str>) -> Vec<String> {
    let models_req = attach_auth(client.get(normalize_models_url(endpoint)), api_key);
    let mut discovered_models = Vec::new();
    if let Ok(models_resp) = models_req.send().await {
        if models_resp.status().is_success() {
            if let Ok(json) = models_resp.json::<serde_json::Value>().await {
                if let Some(data) = json.get("data").and_then(|d| d.as_array()) {
                    for item in data {
                        if let Some(id) = item.get("id").and_then(|i| i.as_str()) {
                            discovered_models.push(id.to_string());
                        }
                    }
                }
            }
        }
    }
    discovered_models
}

/// Probes a remote speech engine by sending a minimal test audio chunk to `/v1/audio/transcriptions`
/// and querying `/v1/models` for available models.
pub async fn test_remote_speech_engine(
    endpoint: &str,
    api_key: Option<&str>,
    model: &str,
    timeout_secs: u64,
    tls_fingerprint: Option<&str>,
) -> Result<RemoteSttTestResult> {
    let client = match http_client(endpoint, tls_fingerprint, Duration::from_secs(timeout_secs)) {
        Ok(client) => client,
        Err(e) => return Ok(RemoteSttTestResult { success: false, message: format!("{e:#}"), models: Vec::new() }),
    };

    let trans_url = normalize_transcription_url(endpoint);

    // 1. Probe `/v1/audio/transcriptions` with a tiny 0.2s silence WAV (3200 samples)
    let silence = vec![0.0f32; 3200];
    let wav_bytes = encode_wav(&silence);

    let form = reqwest::multipart::Form::new()
        .text("model", model.to_string())
        .text("response_format", "json")
        .part("file", reqwest::multipart::Part::bytes(wav_bytes).file_name("test_audio.wav").mime_str("audio/wav")?);

    let mut trans_req = client.post(&trans_url).multipart(form);
    trans_req = attach_auth(trans_req, api_key);

    let trans_res = trans_req.send().await;

    // 2. Concurrently or additionally probe `/v1/models` to discover model choices
    let discovered_models = discover_models(&client, endpoint, api_key).await;

    match trans_res {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                Ok(RemoteSttTestResult {
                    success: true,
                    message: "Successfully connected to remote speech engine!".to_string(),
                    models: discovered_models,
                })
            } else {
                let err_body = resp.text().await.unwrap_or_default();
                let detail = if let Ok(val) = serde_json::from_str::<serde_json::Value>(&err_body) {
                    val.get("error")
                        .and_then(|e| e.get("message"))
                        .and_then(|m| m.as_str())
                        .map(str::to_string)
                        .unwrap_or(err_body)
                } else {
                    err_body
                };
                Ok(RemoteSttTestResult {
                    success: false,
                    message: format!("Server returned HTTP {status}: {detail}"),
                    models: discovered_models,
                })
            }
        }
        Err(e) => Ok(RemoteSttTestResult {
            success: false,
            message: format!("Connection failed: {e}"),
            models: discovered_models,
        }),
    }
}

// ── Compatibility ─────────────────────────────────────────────────────────────

/// The client contract revision this app speaks (docs/clients.md). A VoxCtrl
/// server that reports a higher one has changed something this app relies on.
pub const CLIENT_CONTRACT: u64 = 1;

/// The oldest VoxCtrl server that has everything this app uses: speech,
/// cleanup (0.9.4), text-to-speech and uploaded voices (0.9.11), encryption
/// and pairing (0.9.15), AI processing (0.9.16). An older one still
/// transcribes; the user is told what is missing.
pub const MIN_SERVER_VERSION: &str = "0.9.16";

/// This app's version, compared against the server's `min_client`.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// What a server's `/health` answer says about working with this app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Compatibility {
    /// Compatible, or not a VoxCtrl server (no `version`): nothing to say.
    Compatible,
    /// Works, but is older than [`MIN_SERVER_VERSION`]. A notice for the user.
    ServerOutdated(String),
    /// This app cannot work with it until the app is updated. A reason for
    /// the user, and the server counts as offline.
    AppOutdated(String),
}

/// Judge a server by its `/health` answer, for an app at `app_version`.
///
/// A server from before 0.9.19 sends no `contract` and no `min_client`: it
/// speaks revision 1 and takes any 0.9 app, so their absence means exactly
/// that. Versions that cannot be read are not judged.
pub fn compatibility(health: &serde_json::Value, app_version: &str) -> Compatibility {
    let Some(version) = health.get("version").and_then(|v| v.as_str()) else {
        return Compatibility::Compatible;
    };
    let contract = health.get("contract").and_then(|c| c.as_u64()).unwrap_or(1);
    if contract > CLIENT_CONTRACT {
        return Compatibility::AppOutdated(format!(
            "The server runs VoxCtrl {version}, which talks to apps in a newer way than this one \
             (VoxCtrl {app_version}) understands. Update VoxCtrl on this machine."
        ));
    }
    if let Some(min_client) = health.get("min_client").and_then(|m| m.as_str()) {
        if voxctrl_update::version::is_newer(min_client, app_version) {
            return Compatibility::AppOutdated(format!(
                "The server runs VoxCtrl {version} and needs VoxCtrl {min_client} or newer on this \
                 machine (this is {app_version}). Update VoxCtrl here."
            ));
        }
    }
    if voxctrl_update::version::is_newer(MIN_SERVER_VERSION, version) {
        return Compatibility::ServerOutdated(format!(
            "The server runs VoxCtrl {version}. Speech recognition works; for everything this app \
             can use the server for, update the server to {MIN_SERVER_VERSION} or newer."
        ));
    }
    Compatibility::Compatible
}

/// The server's `/health` answer, or `None` when it has none (not a VoxCtrl
/// server) or it could not be read. Needs no key.
async fn read_health(client: &reqwest::Client, endpoint: &str) -> Option<serde_json::Value> {
    let response = client.get(normalize_health_url(endpoint)).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json().await.ok()
}

/// Ask the server whether it is there, without sending any audio.
///
/// A `GET` of `/v1/models` with the configured key: cheap enough to repeat
/// every few seconds, and it exercises the same address and key a dictation
/// would. Then, for a VoxCtrl server, its `/health`, to compare versions (see
/// [`compatibility`]).
///
/// `Ok` carries a notice for the user, if there is one; `Err` the reason the
/// server cannot be used, worded for the user.
///
/// A server that answers but has no such route (404, 405) counts as reachable:
/// not every OpenAI-compatible server lists its models, and what this is for
/// is noticing a server that has gone away.
pub async fn probe_remote_speech_engine(
    endpoint: &str,
    api_key: Option<&str>,
    tls_fingerprint: Option<&str>,
) -> std::result::Result<Option<String>, ProbeFailure> {
    let client = http_client(endpoint, tls_fingerprint, Duration::from_secs(6))
        .map_err(|e| ProbeFailure::Unreachable(format!("{e:#}")))?;
    let request = attach_auth(client.get(normalize_models_url(endpoint)), api_key);
    match request.send().await {
        Ok(response) => {
            if let Some(reason) = probe_status_reason(response.status().as_u16()) {
                return Err(ProbeFailure::Unreachable(reason));
            }
        }
        Err(e) => return Err(ProbeFailure::Unreachable(request_failure_reason(&e))),
    }
    match read_health(&client, endpoint).await.map(|h| compatibility(&h, APP_VERSION)) {
        None | Some(Compatibility::Compatible) => Ok(None),
        Some(Compatibility::ServerOutdated(notice)) => Ok(Some(notice)),
        Some(Compatibility::AppOutdated(reason)) => Err(ProbeFailure::Incompatible(reason)),
    }
}

/// Why a probed server cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeFailure {
    /// It could not be reached, refused the key, or reported an error.
    Unreachable(String),
    /// It answers, but needs a newer version of this app.
    Incompatible(String),
}

impl ProbeFailure {
    /// The reason, worded for the user.
    pub fn reason(&self) -> &str {
        match self {
            Self::Unreachable(reason) | Self::Incompatible(reason) => reason,
        }
    }
}

impl std::fmt::Display for ProbeFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason())
    }
}

/// How the error for a streamed upload the server never answered ends; what
/// [`failure_reason`] recognises it by.
pub(crate) const NO_ANSWER_IN_TIME: &str = "did not answer in time";

/// What an encrypted VoxCtrl server answers plain HTTP with (426 Upgrade
/// Required), as the offline reason.
const ENCRYPTION_REQUIRED: &str =
    "The server only accepts encrypted connections: paste its pairing code instead of its address";

/// Why a server that answered a probe with `status` is not usable, or `None`
/// if it is.
fn probe_status_reason(status: u16) -> Option<String> {
    match status {
        401 | 403 => Some(format!("The server rejected the API key (HTTP {status})")),
        426 => Some(ENCRYPTION_REQUIRED.into()),
        500..=599 => Some(format!("The server reported an error (HTTP {status})")),
        _ => None,
    }
}

fn request_failure_reason(e: &reqwest::Error) -> String {
    if voxctrl_pairing::is_certificate_mismatch(e) {
        voxctrl_pairing::CERTIFICATE_MISMATCH_HELP.into()
    } else if e.is_connect() {
        "Could not connect to the server".into()
    } else if e.is_timeout() {
        "The server did not answer in time".into()
    } else {
        "The request to the server failed".into()
    }
}

/// Whether a request failed because the server could not be connected to at
/// all, as opposed to answering late or with an error.
pub fn is_connect_failure(err: &anyhow::Error) -> bool {
    err.chain().filter_map(|cause| cause.downcast_ref::<reqwest::Error>()).any(reqwest::Error::is_connect)
        || err.chain().any(|cause| cause.to_string().starts_with(crate::remote_realtime::COULD_NOT_CONNECT))
}

/// A short, user-facing reason for a failed transcription request, for the
/// offline indicator. The full error still goes to the log and, when there is
/// no fallback engine, to the failure notification.
pub fn failure_reason(err: &anyhow::Error) -> String {
    if let Some(e) = err.chain().find_map(|cause| cause.downcast_ref::<reqwest::Error>()) {
        return request_failure_reason(e);
    }
    if is_connect_failure(err) {
        return "Could not connect to the server".into();
    }
    let message = err.to_string();
    for status in [401u16, 403] {
        if message.contains(&format!("HTTP {status}")) {
            return format!("The server rejected the API key (HTTP {status})");
        }
    }
    if message.contains("HTTP 426") {
        return ENCRYPTION_REQUIRED.into();
    }
    if message.contains(NO_ANSWER_IN_TIME) {
        return "The server did not answer in time".into();
    }
    if message.contains("HTTP 503") {
        return "The server is busy".into();
    }
    if message.contains("HTTP 5") {
        return "The server reported an error".into();
    }
    "The server did not return a transcript".into()
}

fn rand_u64() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    now.as_nanos() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An address nothing is listening on: bind a port, note it, release it.
    fn closed_endpoint() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        format!("http://{addr}/v1")
    }

    #[test]
    fn probe_status_reasons() {
        assert_eq!(probe_status_reason(200), None);
        // No models route, but something answered: the server is there.
        assert_eq!(probe_status_reason(404), None);
        assert_eq!(probe_status_reason(405), None);
        assert!(probe_status_reason(401).unwrap().contains("API key"));
        assert!(probe_status_reason(403).unwrap().contains("API key"));
        assert!(probe_status_reason(503).unwrap().contains("HTTP 503"));
        assert!(probe_status_reason(426).unwrap().contains("pairing code"));
    }

    #[tokio::test]
    async fn probing_a_server_that_is_not_there_says_so() {
        let reason = probe_remote_speech_engine(&closed_endpoint(), None, None).await.unwrap_err().to_string();
        assert_eq!(reason, "Could not connect to the server");
    }

    #[test]
    fn failure_reasons_are_short_and_name_the_cause() {
        let rejected = anyhow!("Remote speech engine returned HTTP 401 Unauthorized: {{\"error\":…}}");
        assert_eq!(failure_reason(&rejected), "The server rejected the API key (HTTP 401)");
        let broken = anyhow!("Remote speech engine returned HTTP 500 Internal Server Error: boom");
        assert_eq!(failure_reason(&broken), "The server reported an error");
        let odd = anyhow!("Unexpected response format from remote speech engine: <html>");
        assert_eq!(failure_reason(&odd), "The server did not return a transcript");
    }

    /// The path a dictation takes when the server has gone away: the streamed
    /// upload fails to connect, and that is reported at once — as a connection
    /// failure the caller can recognize — instead of being retried.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_streamed_upload_to_a_server_that_is_not_there_fails_fast() {
        let cfg = RemoteOpenAiConfig { endpoint: closed_endpoint(), ..Default::default() };
        let started = Instant::now();
        let session = RemoteStreamingSession::start(cfg, None, &tokio::runtime::Handle::current());
        session.send_chunk(vec![0.2; 1600]);
        let err = session.finish().await.unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(3), "took {:?}", started.elapsed());
        assert!(format!("{err:#}").contains("Could not connect to the speech server"), "{err:#}");
        assert!(is_connect_failure(&err));
        assert!(!is_connect_failure(&anyhow!("Remote speech engine returned HTTP 500: boom")));
        assert_eq!(failure_reason(&err), "Could not connect to the server");
    }

    /// A server whose first connection is cut part-way through the upload and
    /// whose second takes a whole request. Returns its endpoint, a signal for
    /// the cut, and the number of PCM bytes the second upload carried.
    async fn server_that_drops_the_first_upload(
    ) -> (String, tokio::sync::oneshot::Receiver<()>, tokio::sync::oneshot::Receiver<usize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        let (cut_tx, cut_rx) = tokio::sync::oneshot::channel();
        let (pcm_tx, pcm_rx) = tokio::sync::oneshot::channel();

        tokio::spawn(async move {
            // First connection: take the start of the streamed upload, then hang up.
            let (mut first, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let _ = first.read(&mut buf).await;
            drop(first);
            let _ = cut_tx.send(());

            // Second connection: an ordinary upload with a Content-Length.
            let (mut second, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let body_start = loop {
                let n = second.read(&mut buf).await.unwrap();
                assert!(n > 0, "the second upload ended before its headers");
                request.extend_from_slice(&buf[..n]);
                if let Some(at) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    break at + 4;
                }
            };
            let headers = String::from_utf8_lossy(&request[..body_start]).to_lowercase();
            let length: usize = headers
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .expect("the second upload must declare its length")
                .trim()
                .parse()
                .unwrap();
            while request.len() < body_start + length {
                let n = second.read(&mut buf).await.unwrap();
                assert!(n > 0, "the second upload ended early");
                request.extend_from_slice(&buf[..n]);
            }
            // The WAV header states how many bytes of audio follow it.
            let body = &request[body_start..];
            let riff = body.windows(4).position(|w| w == b"RIFF").expect("no WAV in the upload");
            let pcm_bytes = u32::from_le_bytes(body[riff + 40..riff + 44].try_into().unwrap()) as usize;

            let reply = r#"{"text":"the whole dictation"}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
            second.write_all(response.as_bytes()).await.unwrap();
            let _ = second.shutdown().await;
            let _ = pcm_tx.send(pcm_bytes);
        });

        (endpoint, cut_rx, pcm_rx)
    }

    /// A server that takes the upload and never answers. The dictation must
    /// fail `timeout_secs` after the recording ends: not sooner, however long
    /// the recording was, and not never.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_servers_answer_is_timed_from_the_end_of_the_recording() {
        use tokio::io::AsyncReadExt;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            // Read for as long as the client sends, and say nothing.
            while matches!(socket.read(&mut buf).await, Ok(n) if n > 0) {}
        });

        let cfg = RemoteOpenAiConfig { endpoint, timeout_secs: 1, ..Default::default() };
        let session = RemoteStreamingSession::start(cfg, None, &tokio::runtime::Handle::current());
        // Talk for well over the timeout. This alone used to fail the upload.
        for _ in 0..25 {
            session.send_chunk(vec![0.2; 1600]);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let released = Instant::now();
        let err = session.finish().await.expect_err("a server that never answers is a failure");
        let waited = released.elapsed();
        assert!(waited >= Duration::from_millis(900), "gave up {waited:?} after release, before the timeout");
        assert!(waited < Duration::from_secs(4), "took {waited:?} to give up");
        assert_eq!(failure_reason(&err), "The server did not answer in time");
    }

    /// A stream that breaks while the user is still talking must not end the
    /// dictation there. The second upload used to go out at once with only
    /// what had been streamed so far, and that fragment's transcript was
    /// delivered as the whole dictation.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stream_cut_mid_recording_is_followed_by_the_whole_recording() {
        let (endpoint, cut, pcm_bytes) = server_that_drops_the_first_upload().await;
        let cfg = RemoteOpenAiConfig { endpoint, ..Default::default() };
        let session = RemoteStreamingSession::start(cfg, None, &tokio::runtime::Handle::current());

        session.send_chunk(vec![0.2; 1600]);
        cut.await.unwrap();
        // Long enough for the client to notice the cut and reach its retry.
        tokio::time::sleep(Duration::from_millis(300)).await;
        // Still talking.
        session.send_chunk(vec![0.2; 1600]);
        session.send_chunk(vec![0.2; 1600]);
        assert_eq!(session.buffered_samples().len(), 4800);

        let result = session.finish().await.unwrap();
        assert_eq!(result.text, "the whole dictation");
        assert_eq!(result.duration_ms, 300);
        assert_eq!(pcm_bytes.await.unwrap(), 4800 * 2, "the second upload did not carry the whole recording");
    }

    #[test]
    fn test_normalize_transcription_url() {
        assert_eq!(
            normalize_transcription_url("http://localhost:8000"),
            "http://localhost:8000/v1/audio/transcriptions"
        );
        assert_eq!(
            normalize_transcription_url("http://localhost:8000/"),
            "http://localhost:8000/v1/audio/transcriptions"
        );
        assert_eq!(
            normalize_transcription_url("http://localhost:8000/v1"),
            "http://localhost:8000/v1/audio/transcriptions"
        );
        assert_eq!(
            normalize_transcription_url("http://localhost:8000/v1/audio/transcriptions"),
            "http://localhost:8000/v1/audio/transcriptions"
        );
        assert_eq!(
            normalize_transcription_url("http://localhost:8000/v1/audio/transcriptions/"),
            "http://localhost:8000/v1/audio/transcriptions"
        );
    }

    #[test]
    fn the_health_url_sits_beside_v1() {
        assert_eq!(normalize_health_url("http://box:8787/v1"), "http://box:8787/health");
        assert_eq!(normalize_health_url("http://box:8787/v1/"), "http://box:8787/health");
        assert_eq!(normalize_health_url("https://box:8787/v1/audio/transcriptions"), "https://box:8787/health");
        assert_eq!(normalize_health_url("http://box:8787"), "http://box:8787/health");
    }

    #[test]
    fn compatibility_follows_the_servers_health_answer() {
        use serde_json::json;
        // Not a VoxCtrl server: nothing to judge.
        assert_eq!(compatibility(&json!({}), "0.9.19"), Compatibility::Compatible);
        assert_eq!(compatibility(&json!({ "status": "ok" }), "0.9.19"), Compatibility::Compatible);

        // A current server.
        let current = json!({ "version": "0.9.19", "contract": 1, "min_client": "0.9.0" });
        assert_eq!(compatibility(&current, "0.9.19"), Compatibility::Compatible);

        // A server from before 0.9.19 sends neither field, and is revision 1.
        assert_eq!(compatibility(&json!({ "version": "0.9.18" }), "0.9.19"), Compatibility::Compatible);

        // Older than what this app uses: works, with a notice.
        let Compatibility::ServerOutdated(notice) = compatibility(&json!({ "version": "0.9.10" }), "0.9.19") else {
            panic!("expected a notice");
        };
        assert!(notice.contains("0.9.10") && notice.contains(MIN_SERVER_VERSION), "{notice}");

        // A newer contract, or a newer minimum app: update this app.
        let newer = json!({ "version": "2.0.0", "contract": 2 });
        assert!(
            matches!(compatibility(&newer, "0.9.19"), Compatibility::AppOutdated(r) if r.contains("Update VoxCtrl"))
        );
        let picky = json!({ "version": "1.2.0", "contract": 1, "min_client": "1.1.0" });
        assert!(matches!(compatibility(&picky, "1.0.0"), Compatibility::AppOutdated(r) if r.contains("1.1.0")));
        assert_eq!(compatibility(&picky, "1.1.0"), Compatibility::Compatible);

        // A release candidate sorts below its release, as the updater has it.
        let rc = json!({ "version": "1.0.0", "contract": 1, "min_client": "1.0.0" });
        assert!(matches!(compatibility(&rc, "1.0.0-rc1"), Compatibility::AppOutdated(_)));

        // A version that cannot be read is not held against anyone.
        assert_eq!(compatibility(&json!({ "version": "dev" }), "0.9.19"), Compatibility::Compatible);
    }

    #[test]
    fn only_a_refusal_of_the_streamed_form_is_worth_a_second_upload() {
        for status in [400, 411, 415, 501, 505] {
            assert!(streaming_rejected(status), "{status}");
        }
        for status in [401, 403, 404, 413, 426, 429, 500, 502, 503] {
            assert!(!streaming_rejected(status), "{status}");
        }
    }

    #[test]
    fn a_refusal_carries_the_servers_own_message() {
        let body = br#"{"error":{"message":"The API key was not accepted.","type":"authentication_error"}}"#;
        let err = error_from_response(reqwest::StatusCode::UNAUTHORIZED, body).to_string();
        assert_eq!(err, "Remote speech engine returned HTTP 401 Unauthorized: The API key was not accepted.");
        assert_eq!(failure_reason(&anyhow!(err)), "The server rejected the API key (HTTP 401)");

        let plain = error_from_response(reqwest::StatusCode::BAD_GATEWAY, b" upstream down \n").to_string();
        assert!(plain.ends_with("HTTP 502 Bad Gateway: upstream down"), "{plain}");

        let encrypted = anyhow!("Remote speech engine returned HTTP 426 Upgrade Required: pair it");
        assert!(failure_reason(&encrypted).contains("pairing code"));
    }

    #[test]
    fn test_normalize_models_url() {
        assert_eq!(normalize_models_url("http://localhost:8000"), "http://localhost:8000/v1/models");
        assert_eq!(normalize_models_url("http://localhost:8000/v1"), "http://localhost:8000/v1/models");
        assert_eq!(
            normalize_models_url("http://localhost:8000/v1/audio/transcriptions"),
            "http://localhost:8000/v1/models"
        );
    }

    #[test]
    fn test_wav_encoding() {
        let samples = vec![0.0f32; 1600]; // 100ms of silence
        let wav = encode_wav(&samples);
        assert_eq!(wav.len(), 44 + 3200);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
    }

    #[test]
    fn test_parse_transcription_response() {
        let json_resp = br#"{"text": "Hello world", "language": "en"}"#;
        let res = parse_transcription_response(json_resp, 1000, 200).unwrap();
        assert_eq!(res.text, "Hello world");
        assert_eq!(res.language, "en");

        let err_resp = br#"{"error": {"message": "Invalid model"}}"#;
        assert!(parse_transcription_response(err_resp, 1000, 200).is_err());
    }
}
