//! The Remote Speech Engine's realtime protocol: one WebSocket per dictation
//! to an OpenAI Realtime-style `/v1/realtime` endpoint (llama.cpp's
//! `llama-server`), streaming the microphone and reading the transcript back
//! while the user is still talking. Design: docs/realtime-engine.md.
//!
//! [`RealtimeSession`] has the shape of [`RemoteStreamingSession`]
//! (`start`, `send_chunk`, `finish`), so the audio coordinator can use either.
//! Everything that does not need a socket (URLs, events, the transcript) is a
//! plain function or type below, tested on its own.
//!
//! [`RemoteStreamingSession`]: crate::RemoteStreamingSession

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, warn};
use voxctrl_config::RemoteOpenAiConfig;

use crate::backend::TranscriptionResult;
use crate::remote_openai::{http_client, samples_to_pcm16, transcribe_upload, NO_ANSWER_IN_TIME};

/// How long opening the WebSocket may take, as for an HTTP connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);

/// The error code a server sends for a commit with no audio after it.
const COMMIT_EMPTY: &str = "input_audio_buffer_commit_empty";

/// Part of `llama-server`'s message for a model without a streaming audio
/// encoder. Such a model can still transcribe over HTTP.
const NOT_REALTIME: &str = "does not support realtime";

/// Starts every message about a failed connection, so the offline indicator
/// can say "Could not connect" (see [`crate::remote_openai::failure_reason`]).
pub(crate) const COULD_NOT_CONNECT: &str = "Could not connect to the realtime speech server";

/// Model names that only mean "whatever the server runs": not worth sending
/// as `?model=` to a server that may route on it.
fn is_placeholder_model(model: &str) -> bool {
    let m = model.trim();
    m.is_empty() || m == "whisper-1" || m == "default"
}

/// The `ws://`/`wss://` URL of `/v1/realtime` for `endpoint`, with
/// `intent=transcription` and, for a real model name, `model=`.
///
/// `endpoint` is what the HTTP mode takes: a base URL, a `/v1` URL or the full
/// `/v1/audio/transcriptions` path.
pub fn realtime_url(endpoint: &str, model: &str) -> Result<String> {
    let trimmed = endpoint.trim().trim_end_matches('/');
    let (scheme, rest) = trimmed.split_once("://").context("The server address must start with http:// or https://")?;
    let ws_scheme = match scheme.to_ascii_lowercase().as_str() {
        "http" | "ws" => "ws",
        "https" | "wss" => "wss",
        other => bail!("The server address must start with http:// or https://, not {other}://"),
    };
    let base = rest
        .strip_suffix("/v1/realtime")
        .or_else(|| rest.strip_suffix("/v1/audio/transcriptions"))
        .or_else(|| rest.strip_suffix("/audio/transcriptions"))
        .or_else(|| rest.strip_suffix("/v1"))
        .unwrap_or(rest);
    let mut url = format!("{ws_scheme}://{base}/v1/realtime?intent=transcription");
    if !is_placeholder_model(model) {
        url.push_str("&model=");
        url.push_str(&percent_encode(model.trim()));
    }
    Ok(url)
}

/// Percent-encode a query value (model names carry `/` and `:`).
fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The `session.update` sent first: a transcription session, 16 kHz input
/// (the server resamples), and the language and prompt when there are any.
pub fn session_update(language: &str, prompt: Option<&str>) -> Value {
    let mut transcription = serde_json::Map::new();
    let language = language.trim();
    if !language.is_empty() && language != "auto" {
        transcription.insert("language".into(), json!(language));
    }
    if let Some(p) = prompt.map(str::trim).filter(|p| !p.is_empty()) {
        transcription.insert("prompt".into(), json!(p));
    }
    let mut input = json!({ "format": { "type": "audio/pcm", "rate": 16_000 } });
    if !transcription.is_empty() {
        input["transcription"] = Value::Object(transcription);
    }
    json!({ "type": "session.update", "session": { "type": "transcription", "audio": { "input": input } } })
}

/// An `input_audio_buffer.append` carrying `samples` (16 kHz mono) as base64 PCM16.
pub fn append_event(samples: &[f32]) -> Value {
    json!({
        "type": "input_audio_buffer.append",
        "audio": base64::engine::general_purpose::STANDARD.encode(samples_to_pcm16(samples)),
    })
}

/// The commit that ends the input.
pub fn final_commit_event() -> Value {
    json!({ "type": "input_audio_buffer.commit", "final": true })
}

/// What the client needs from one server event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerEvent {
    Delta {
        item_id: String,
        delta: String,
    },
    Completed {
        item_id: String,
        transcript: String,
    },
    Committed {
        item_id: String,
    },
    Error {
        code: String,
        message: String,
    },
    /// Anything else (`session.created`, `session.updated`, …).
    Other,
}

pub fn parse_event(text: &str) -> ServerEvent {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return ServerEvent::Other;
    };
    let s = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    match v.get("type").and_then(Value::as_str).unwrap_or_default() {
        "conversation.item.input_audio_transcription.delta" => {
            ServerEvent::Delta { item_id: s(&v, "item_id"), delta: s(&v, "delta") }
        }
        "conversation.item.input_audio_transcription.completed" => {
            ServerEvent::Completed { item_id: s(&v, "item_id"), transcript: s(&v, "transcript") }
        }
        "input_audio_buffer.committed" => ServerEvent::Committed { item_id: s(&v, "item_id") },
        "error" => {
            let err = v.get("error").cloned().unwrap_or(Value::Null);
            let message = match s(&err, "message") {
                m if m.is_empty() => "The server reported an error".to_string(),
                m => m,
            };
            // `code` is where OpenAI puts it; llama-server puts it in `type`.
            let code = match s(&err, "code") {
                c if c.is_empty() => s(&err, "type"),
                c => c,
            };
            ServerEvent::Error { code, message }
        }
        _ => ServerEvent::Other,
    }
}

/// The transcript as the events build it: one item per committed buffer (or
/// per stretch of a live model's stream), in the order the server opened them.
#[derive(Debug, Default, Clone)]
pub struct Transcript {
    items: Vec<Item>,
}

#[derive(Debug, Clone)]
struct Item {
    id: String,
    text: String,
    done: bool,
}

/// The live text for the overlay: words that will not change, and the open
/// item's words so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveText {
    pub committed: String,
    pub tentative: String,
}

impl Transcript {
    fn item(&mut self, id: &str) -> &mut Item {
        if let Some(i) = self.items.iter().position(|it| it.id == id) {
            return &mut self.items[i];
        }
        self.items.push(Item { id: id.to_string(), text: String::new(), done: false });
        self.items.last_mut().expect("just pushed")
    }

    pub fn delta(&mut self, item_id: &str, delta: &str) {
        let item = self.item(item_id);
        if !item.done {
            item.text.push_str(delta);
        }
    }

    pub fn completed(&mut self, item_id: &str, transcript: &str) {
        let item = self.item(item_id);
        item.text = transcript.to_string();
        item.done = true;
    }

    /// Whether any text has arrived yet.
    pub fn is_empty(&self) -> bool {
        self.items.iter().all(|it| it.text.trim().is_empty())
    }

    fn joined<'a>(items: impl Iterator<Item = &'a Item>) -> String {
        items.map(|it| it.text.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ")
    }

    /// Everything said so far, finished items and open ones alike.
    pub fn text(&self) -> String {
        Self::joined(self.items.iter())
    }

    pub fn live(&self) -> LiveText {
        LiveText {
            committed: Self::joined(self.items.iter().filter(|it| it.done)),
            tentative: Self::joined(self.items.iter().filter(|it| !it.done)),
        }
    }
}

/// Called with the live text after every event that changes it.
pub type LiveCallback = Arc<dyn Fn(LiveText) + Send + Sync>;

/// How a session ended, before it becomes the dictation's result.
enum Ending {
    Done,
    /// The model cannot stream: upload the recording over HTTP instead.
    NotRealtime(String),
    Failed(anyhow::Error),
}

/// One dictation streamed to `/v1/realtime`.
pub struct RealtimeSession {
    chunk_tx: Option<tokio::sync::mpsc::UnboundedSender<Vec<f32>>>,
    result_rx: tokio::sync::oneshot::Receiver<Result<TranscriptionResult>>,
    buffered_samples: Arc<Mutex<Vec<f32>>>,
    recording_done_tx: tokio::sync::watch::Sender<bool>,
}

impl RealtimeSession {
    /// Open the socket and start streaming. Returns at once; a connection that
    /// fails is reported by [`finish`](Self::finish), and the audio keeps
    /// being kept meanwhile so the fallback engine can have it.
    pub fn start(
        config: RemoteOpenAiConfig,
        initial_prompt: Option<String>,
        on_live: Option<LiveCallback>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let (chunk_tx, chunk_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<f32>>();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let (recording_done_tx, recording_done_rx) = tokio::sync::watch::channel(false);
        let buffered_samples = Arc::new(Mutex::new(Vec::<f32>::new()));
        let buffered = buffered_samples.clone();

        handle.spawn(async move {
            let started = Instant::now();
            let mut transcript = Transcript::default();
            let ending =
                run(&config, initial_prompt.as_deref(), chunk_rx, recording_done_rx.clone(), &mut transcript, on_live)
                    .await;
            let samples = || buffered.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let result = match ending {
                Ending::Done => {
                    let duration_ms = (samples().len() as f32 / 16.0) as u32;
                    Ok(TranscriptionResult {
                        text: transcript.text(),
                        language: match config.language.trim() {
                            "" | "auto" => "en".into(),
                            l => l.to_string(),
                        },
                        language_probability: 1.0,
                        duration_ms,
                        inference_ms: started.elapsed().as_millis() as u32,
                        word_timestamps: None,
                    })
                }
                Ending::NotRealtime(why) => {
                    warn!("{why}. Sending the recording over HTTP instead; set the protocol to Upload (HTTP) to skip this");
                    let mut done = recording_done_rx;
                    if done.wait_for(|d| *d).await.is_err() {
                        return; // dropped unfinished: nobody wants a transcript
                    }
                    let audio = samples();
                    if audio.is_empty() {
                        Err(anyhow!("No audio was captured"))
                    } else {
                        match http_client(
                            &config.endpoint,
                            config.tls_fingerprint.as_deref(),
                            Duration::from_secs(config.timeout_secs),
                        ) {
                            Ok(client) => {
                                transcribe_upload(&client, &config, initial_prompt.as_deref(), &audio, Instant::now())
                                    .await
                            }
                            Err(e) => Err(e),
                        }
                    }
                }
                Ending::Failed(e) => Err(e),
            };
            let _ = result_tx.send(result);
        });

        Self { chunk_tx: Some(chunk_tx), result_rx, buffered_samples, recording_done_tx }
    }

    /// Feed a newly recorded chunk (16 kHz mono).
    pub fn send_chunk(&self, chunk: Vec<f32>) {
        self.buffered_samples.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&chunk);
        if let Some(ref tx) = self.chunk_tx {
            let _ = tx.send(chunk);
        }
    }

    /// End the input and wait for the transcript.
    pub async fn finish(mut self) -> Result<TranscriptionResult> {
        drop(self.chunk_tx.take());
        self.recording_done_tx.send_replace(true);
        self.result_rx.await.map_err(|_| anyhow!("Realtime transcription task cancelled"))?
    }

    pub fn buffered_samples(&self) -> Vec<f32> {
        self.buffered_samples.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Open the socket: the upgrade request carries the API key, and a paired
/// server's certificate is pinned as it is for HTTP.
async fn connect(config: &RemoteOpenAiConfig, url: &str) -> Result<Socket> {
    let mut request = url.into_client_request().context("Not a valid server address")?;
    if let Some(key) = config.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        request.headers_mut().insert(
            "Authorization",
            HeaderValue::from_str(&format!("Bearer {key}"))
                .context("The API key has characters a header can't carry")?,
        );
    }
    let client_id = crate::remote_openai::client_id();
    if let Some(id) = client_id.as_deref() {
        if let Ok(v) = HeaderValue::from_str(id) {
            request.headers_mut().insert(crate::remote_openai::CLIENT_HEADER, v);
        }
    }
    let connector = match config.tls_fingerprint.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
        Some(fingerprint) => {
            if !url.starts_with("wss://") {
                bail!(
                    "This server was paired with encryption on, so its address must start with https://. \
                     Paste the pairing code again, or remove the pairing to connect without encryption."
                );
            }
            Some(tokio_tungstenite::Connector::Rustls(Arc::new(voxctrl_pairing::client_tls(fingerprint)?)))
        }
        None => None,
    };
    let connecting = tokio_tungstenite::connect_async_tls_with_config(request, None, false, connector);
    let (socket, _response) = tokio::time::timeout(CONNECT_TIMEOUT, connecting)
        .await
        .map_err(|_| anyhow!("{COULD_NOT_CONNECT} at {url}: no answer within {}s", CONNECT_TIMEOUT.as_secs()))?
        .map_err(|e| handshake_error(e, url))?;
    Ok(socket)
}

/// A refused upgrade says why in its status: a wrong key, or a server with no
/// such endpoint (then HTTP may still work).
fn handshake_error(e: tokio_tungstenite::tungstenite::Error, url: &str) -> anyhow::Error {
    use tokio_tungstenite::tungstenite::Error as WsError;
    match e {
        WsError::Http(resp) => {
            let status = resp.status().as_u16();
            let body = resp.body().as_deref().map(String::from_utf8_lossy).unwrap_or_default().trim().to_string();
            let detail = if body.is_empty() {
                String::new()
            } else {
                format!(": {}", body.chars().take(300).collect::<String>())
            };
            anyhow!("The realtime speech server at {url} answered HTTP {status}{detail}")
        }
        other => anyhow::Error::new(other).context(format!("{COULD_NOT_CONNECT} at {url}")),
    }
}

/// What a server's `error` event means for the dictation.
fn server_error(url: &str, message: &str) -> Ending {
    if message.contains(NOT_REALTIME) {
        Ending::NotRealtime(format!("The realtime speech server at {url}: {message}"))
    } else {
        Ending::Failed(anyhow!("Remote speech engine error: {message}"))
    }
}

/// A send failed: the server has usually closed the socket right after an
/// `error` event saying why (a model that can't stream, say). Read what is
/// left, briefly, so that reason wins over the bare broken connection.
async fn why_it_ended(
    stream: &mut futures_util::stream::SplitStream<Socket>,
    url: &str,
    broken: anyhow::Error,
) -> Ending {
    let drain = async {
        while let Some(Ok(message)) = stream.next().await {
            if let Message::Text(text) = message {
                if let ServerEvent::Error { message, .. } = parse_event(text.as_str()) {
                    return Some(server_error(url, &message));
                }
            }
        }
        None
    };
    match tokio::time::timeout(Duration::from_secs(1), drain).await {
        Ok(Some(ending)) => ending,
        _ => Ending::Failed(broken),
    }
}

/// Stream the recording and read the transcript until the session is over.
async fn run(
    config: &RemoteOpenAiConfig,
    prompt: Option<&str>,
    mut chunk_rx: tokio::sync::mpsc::UnboundedReceiver<Vec<f32>>,
    mut recording_done: tokio::sync::watch::Receiver<bool>,
    transcript: &mut Transcript,
    on_live: Option<LiveCallback>,
) -> Ending {
    let url = match realtime_url(&config.endpoint, &config.model) {
        Ok(u) => u,
        Err(e) => return Ending::Failed(e),
    };
    debug!("Opening realtime session at {url}");
    let socket = match connect(config, &url).await {
        Ok(s) => s,
        // No such endpoint on this server: an older llama-server, or another
        // OpenAI-compatible server. The same server may well transcribe over HTTP.
        Err(e) if e.to_string().contains("HTTP 404") => return Ending::NotRealtime(format!("{e:#}")),
        Err(e) => return Ending::Failed(e),
    };
    let (mut sink, mut stream) = socket.split();

    let send = |v: Value| Message::text(v.to_string());
    if let Err(e) = sink.send(send(session_update(&config.language, prompt))).await {
        return Ending::Failed(anyhow::Error::new(e).context(format!("{COULD_NOT_CONNECT} at {url}")));
    }

    let answer_timeout = Duration::from_secs(config.timeout_secs.max(1));
    let mut input_open = true;
    // After the final commit, the item whose completion ends the session
    // (conversation handler). The live handler closes the socket instead.
    let mut final_commit_sent = false;
    let mut awaited_item: Option<String> = None;
    let deadline = tokio::time::sleep(Duration::MAX / 4);
    tokio::pin!(deadline);

    let ending = loop {
        tokio::select! {
            chunk = chunk_rx.recv(), if input_open => match chunk {
                Some(chunk) => {
                    if chunk.is_empty() { continue; }
                    if let Err(e) = sink.send(send(append_event(&chunk))).await {
                        break why_it_ended(&mut stream, &url, anyhow::Error::new(e).context("The realtime connection broke while sending audio")).await;
                    }
                }
                None => {
                    input_open = false;
                    // The answer is due `timeout_secs` after the recording ends.
                    deadline.as_mut().reset(tokio::time::Instant::now() + answer_timeout);
                    if let Err(e) = sink.send(send(final_commit_event())).await {
                        break why_it_ended(&mut stream, &url, anyhow::Error::new(e).context("The realtime connection broke while ending the recording")).await;
                    }
                    final_commit_sent = true;
                }
            },
            message = stream.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    match parse_event(text.as_str()) {
                        ServerEvent::Delta { item_id, delta } => {
                            transcript.delta(&item_id, &delta);
                            if let Some(cb) = &on_live { cb(transcript.live()); }
                        }
                        ServerEvent::Completed { item_id, transcript: text } => {
                            transcript.completed(&item_id, &text);
                            if let Some(cb) = &on_live { cb(transcript.live()); }
                            if awaited_item.as_deref() == Some(item_id.as_str()) {
                                break Ending::Done;
                            }
                        }
                        ServerEvent::Committed { item_id } => {
                            if final_commit_sent && awaited_item.is_none() {
                                awaited_item = Some(item_id);
                            }
                        }
                        ServerEvent::Error { code, message } => {
                            if final_commit_sent && code == COMMIT_EMPTY {
                                break Ending::Done;
                            }
                            break server_error(&url, &message);
                        }
                        ServerEvent::Other => {}
                    }
                }
                Some(Ok(Message::Close(_))) | None => {
                    if final_commit_sent {
                        break Ending::Done;
                    }
                    break Ending::Failed(anyhow!("The realtime speech server at {url} closed the connection before the recording ended"));
                }
                Some(Ok(_)) => {} // ping, pong, binary: nothing to do
                Some(Err(e)) => {
                    if final_commit_sent && !transcript.is_empty() {
                        // The transcript is in; a socket torn down instead of
                        // closed cleanly loses nothing.
                        break Ending::Done;
                    }
                    break Ending::Failed(anyhow::Error::new(e).context(format!("The realtime connection to {url} broke")));
                }
            },
            _ = &mut deadline, if final_commit_sent => {
                break Ending::Failed(anyhow!("The speech server at {url} {NO_ANSWER_IN_TIME}"));
            }
            // Dropped without `finish`: stop.
            changed = recording_done.changed(), if input_open => {
                if changed.is_err() { break Ending::Failed(anyhow!("Realtime session dropped")); }
            }
        }
    };
    let _ = sink.send(Message::Close(None)).await;
    ending
}

/// **Test Connection** for the realtime protocol: open a session, stream a
/// second of quiet audio, end it, and check the server finished the session
/// without an error. Also lists the server's models, as the HTTP test does.
pub async fn test_realtime_speech_engine(
    endpoint: &str,
    api_key: Option<&str>,
    model: &str,
    timeout_secs: u64,
    tls_fingerprint: Option<&str>,
) -> Result<crate::RemoteSttTestResult> {
    let config = RemoteOpenAiConfig {
        endpoint: endpoint.to_string(),
        api_key: api_key.map(str::to_string),
        model: model.to_string(),
        timeout_secs,
        tls_fingerprint: tls_fingerprint.map(str::to_string),
        protocol: voxctrl_config::RemoteProtocol::Realtime,
        ..Default::default()
    };
    let models = match http_client(endpoint, tls_fingerprint, Duration::from_secs(timeout_secs)) {
        Ok(client) => crate::remote_openai::discover_models(&client, endpoint, api_key).await,
        Err(_) => Vec::new(),
    };

    let (chunk_tx, chunk_rx) = tokio::sync::mpsc::unbounded_channel();
    let (_done_tx, done_rx) = tokio::sync::watch::channel(true);
    let _ = chunk_tx.send(vec![0.0f32; 16_000]);
    drop(chunk_tx);
    let started = Instant::now();
    let mut transcript = Transcript::default();
    let (success, message) = match run(&config, None, chunk_rx, done_rx, &mut transcript, None).await {
        Ending::Done => (true, format!("Connected to the realtime endpoint ({} ms).", started.elapsed().as_millis())),
        Ending::NotRealtime(why) => (
            false,
            format!(
                "{why}. This server or model can't stream: choose Upload (HTTP) as the protocol, \
                 or load a streaming speech model such as Voxtral Realtime."
            ),
        ),
        Ending::Failed(e) => (false, format!("{e:#}")),
    };
    Ok(crate::RemoteSttTestResult { success, message, models })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_url_follows_the_endpoint() {
        for (endpoint, want) in [
            ("http://box:8080", "ws://box:8080/v1/realtime?intent=transcription"),
            ("http://box:8080/", "ws://box:8080/v1/realtime?intent=transcription"),
            ("http://box:8080/v1", "ws://box:8080/v1/realtime?intent=transcription"),
            ("http://box:8080/v1/audio/transcriptions", "ws://box:8080/v1/realtime?intent=transcription"),
            ("https://box/v1/", "wss://box/v1/realtime?intent=transcription"),
            ("ws://box:8080/v1/realtime", "ws://box:8080/v1/realtime?intent=transcription"),
            ("  HTTPS://box:8443/v1  ", "wss://box:8443/v1/realtime?intent=transcription"),
        ] {
            assert_eq!(realtime_url(endpoint, "whisper-1").unwrap(), want, "{endpoint}");
        }
        assert!(realtime_url("box:8080", "x").is_err());
        assert!(realtime_url("ftp://box", "x").is_err());
    }

    #[test]
    fn a_real_model_name_goes_in_the_url() {
        assert_eq!(
            realtime_url("http://box:8080/v1", "mistralai/Voxtral-Mini-4B-Realtime:Q8_0").unwrap(),
            "ws://box:8080/v1/realtime?intent=transcription&model=mistralai%2FVoxtral-Mini-4B-Realtime%3AQ8_0"
        );
        for placeholder in ["", "  ", "whisper-1", "default"] {
            assert!(!realtime_url("http://box", placeholder).unwrap().contains("model="));
        }
    }

    #[test]
    fn the_session_asks_for_transcription_at_16_khz() {
        let v = session_update("", None);
        assert_eq!(v["type"], "session.update");
        assert_eq!(v["session"]["type"], "transcription");
        assert_eq!(v["session"]["audio"]["input"]["format"]["rate"], 16_000);
        assert!(v["session"]["audio"]["input"].get("transcription").is_none());

        let v = session_update(" de ", Some(" Kubernetes, VoxCtrl "));
        assert_eq!(v["session"]["audio"]["input"]["transcription"]["language"], "de");
        assert_eq!(v["session"]["audio"]["input"]["transcription"]["prompt"], "Kubernetes, VoxCtrl");
        assert!(session_update("auto", Some("  ")).pointer("/session/audio/input/transcription").is_none());
    }

    #[test]
    fn audio_goes_as_base64_pcm16() {
        let v = append_event(&[0.0, 0.5, -1.0]);
        assert_eq!(v["type"], "input_audio_buffer.append");
        let bytes = base64::engine::general_purpose::STANDARD.decode(v["audio"].as_str().unwrap()).unwrap();
        assert_eq!(bytes, samples_to_pcm16(&[0.0, 0.5, -1.0]));
        assert_eq!(final_commit_event(), json!({"type": "input_audio_buffer.commit", "final": true}));
    }

    #[test]
    fn server_events_are_read() {
        assert_eq!(
            parse_event(r#"{"type":"conversation.item.input_audio_transcription.delta","item_id":"i1","delta":" hi"}"#),
            ServerEvent::Delta { item_id: "i1".into(), delta: " hi".into() }
        );
        assert_eq!(
            parse_event(
                r#"{"type":"conversation.item.input_audio_transcription.completed","item_id":"i1","transcript":"hi there"}"#
            ),
            ServerEvent::Completed { item_id: "i1".into(), transcript: "hi there".into() }
        );
        assert_eq!(
            parse_event(r#"{"type":"input_audio_buffer.committed","item_id":"i2","previous_item_id":null}"#),
            ServerEvent::Committed { item_id: "i2".into() }
        );
        // llama-server's shape: the code is in `type`, `code` is null.
        assert_eq!(
            parse_event(
                r#"{"type":"error","error":{"type":"input_audio_buffer_commit_empty","code":null,"message":"empty"}}"#
            ),
            ServerEvent::Error { code: COMMIT_EMPTY.into(), message: "empty".into() }
        );
        assert_eq!(parse_event(r#"{"type":"session.created","session":{}}"#), ServerEvent::Other);
        assert_eq!(parse_event("not json"), ServerEvent::Other);
    }

    #[test]
    fn the_transcript_joins_items_in_order() {
        let mut t = Transcript::default();
        t.delta("a", "Hello");
        t.delta("a", " there,");
        assert_eq!(t.live(), LiveText { committed: String::new(), tentative: "Hello there,".into() });
        t.completed("a", " Hello there, ");
        // Words held back at a commit arrive in the next item.
        t.delta("b", " general");
        assert_eq!(t.live(), LiveText { committed: "Hello there,".into(), tentative: "general".into() });
        t.completed("b", "general Kenobi.");
        assert_eq!(t.text(), "Hello there, general Kenobi.");
        assert_eq!(t.live().tentative, "");
        // A delta after its item completed changes nothing.
        t.delta("b", " extra");
        assert_eq!(t.text(), "Hello there, general Kenobi.");
    }

    #[test]
    fn an_empty_transcript_is_empty() {
        let mut t = Transcript::default();
        assert!(t.is_empty());
        t.completed("a", "  ");
        assert!(t.is_empty());
        assert_eq!(t.text(), "");
    }

    // ── Against a fake server ────────────────────────────────────────────────

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

    /// How the fake server behaves, after llama-server's two handlers.
    #[derive(Clone, Copy)]
    enum Fake {
        /// Live handler: a delta per append, the last item completed on the
        /// final commit, then the socket closed.
        Live,
        /// Conversation handler in a transcription session: nothing until a
        /// commit, then committed + completed; the socket stays open.
        Conversation,
        /// A model with no streaming encoder: one error, then closed. HTTP
        /// uploads to the same address get a transcript.
        NotRealtime,
        /// Refuses the upgrade with 401.
        WrongKey,
        /// Closes the socket after the first append.
        Drops,
    }

    struct Seen {
        authorization: Option<String>,
        uri: String,
        first_event: Option<Value>,
        appended_bytes: usize,
    }

    async fn fake_server(mode: Fake) -> (String, Arc<Mutex<Seen>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Seen {
            authorization: None,
            uri: String::new(),
            first_event: None,
            appended_bytes: 0,
        }));
        let seen_c = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut tcp, _)) = listener.accept().await else { return };
                let seen = seen_c.clone();
                tokio::spawn(async move {
                    let mut head = [0u8; 4];
                    if tcp.peek(&mut head).await.is_err() {
                        return;
                    }
                    if &head == b"POST" {
                        // The HTTP fallback: read the request, answer a transcript.
                        let mut buf = vec![0u8; 1 << 20];
                        let _ = tokio::time::timeout(Duration::from_millis(300), tcp.read(&mut buf)).await;
                        let body = r#"{"text":"from the upload"}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = tcp.write_all(resp.as_bytes()).await;
                        return;
                    }
                    let seen_h = seen.clone();
                    // The handshake callback's signature is tungstenite's.
                    #[allow(clippy::result_large_err)]
                    let callback =
                        move |req: &Request, resp: Response| -> std::result::Result<Response, ErrorResponse> {
                            let mut s = seen_h.lock().unwrap();
                            s.uri = req.uri().to_string();
                            s.authorization =
                                req.headers().get("authorization").and_then(|v| v.to_str().ok()).map(str::to_string);
                            if matches!(mode, Fake::WrongKey) {
                                let mut err = ErrorResponse::new(Some("invalid api key".into()));
                                *err.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::UNAUTHORIZED;
                                return Err(err);
                            }
                            Ok(resp)
                        };
                    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, callback).await else { return };
                    let ev = |v: Value| Message::text(v.to_string());
                    if matches!(mode, Fake::NotRealtime) {
                        let _ = ws
                            .send(ev(json!({"type": "error", "error": {"type": "invalid_request_error", "code": null,
                                "message": "The current model does not support realtime transcription."}})))
                            .await;
                        let _ = ws.close(None).await;
                        return;
                    }
                    let _ = ws.send(ev(json!({"type": "session.created", "session": {}}))).await;
                    let mut n = 0;
                    while let Some(Ok(msg)) = ws.next().await {
                        let Message::Text(text) = msg else { continue };
                        let v: Value = serde_json::from_str(text.as_str()).unwrap();
                        {
                            let mut s = seen.lock().unwrap();
                            if s.first_event.is_none() {
                                s.first_event = Some(v.clone());
                            }
                        }
                        match v["type"].as_str().unwrap() {
                            "input_audio_buffer.append" => {
                                let bytes = base64::engine::general_purpose::STANDARD
                                    .decode(v["audio"].as_str().unwrap())
                                    .unwrap();
                                seen.lock().unwrap().appended_bytes += bytes.len();
                                n += 1;
                                match mode {
                                    Fake::Live => {
                                        let _ = ws
                                            .send(ev(
                                                json!({"type": "conversation.item.input_audio_transcription.delta",
                                                "item_id": "item_a", "delta": format!(" word{n}")}),
                                            ))
                                            .await;
                                    }
                                    Fake::Drops => {
                                        let _ = ws.close(None).await;
                                        return;
                                    }
                                    _ => {}
                                }
                            }
                            "input_audio_buffer.commit" => {
                                match mode {
                                    Fake::Live => {
                                        let _ = ws
                                            .send(ev(
                                                json!({"type": "conversation.item.input_audio_transcription.completed",
                                                "item_id": "item_a", "transcript": "word1 word2 word3"}),
                                            ))
                                            .await;
                                        let _ = ws.close(None).await;
                                        return;
                                    }
                                    Fake::Conversation => {
                                        let _ = ws
                                            .send(ev(json!({"type": "input_audio_buffer.committed",
                                                "item_id": "item_c", "previous_item_id": null})))
                                            .await;
                                        let _ = ws
                                            .send(ev(
                                                json!({"type": "conversation.item.input_audio_transcription.completed",
                                                "item_id": "item_c", "transcript": "Turn based transcript."}),
                                            ))
                                            .await;
                                        // Stays open: the client must end the session itself.
                                    }
                                    _ => {}
                                }
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
        (endpoint, seen)
    }

    fn config(endpoint: &str) -> RemoteOpenAiConfig {
        RemoteOpenAiConfig {
            endpoint: endpoint.to_string(),
            api_key: Some("sk-test".into()),
            model: "voxtral-realtime".into(),
            language: "en".into(),
            timeout_secs: 5,
            protocol: voxctrl_config::RemoteProtocol::Realtime,
            ..Default::default()
        }
    }

    async fn dictate(cfg: RemoteOpenAiConfig, on_live: Option<LiveCallback>) -> Result<TranscriptionResult> {
        let session = RealtimeSession::start(cfg, Some("VoxCtrl".into()), on_live, &tokio::runtime::Handle::current());
        for _ in 0..3 {
            session.send_chunk(vec![0.1; 1_600]);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(session.buffered_samples().len(), 4_800);
        tokio::time::timeout(Duration::from_secs(10), session.finish()).await.expect("the session never ended")
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_live_model_streams_text_and_ends_when_the_server_closes() {
        let (endpoint, seen) = fake_server(Fake::Live).await;
        let updates = Arc::new(Mutex::new(Vec::<LiveText>::new()));
        let u = updates.clone();
        let cb: LiveCallback = Arc::new(move |live| u.lock().unwrap().push(live));

        let result = dictate(config(&endpoint), Some(cb)).await.unwrap();
        assert_eq!(result.text, "word1 word2 word3");
        assert_eq!(result.duration_ms, 300);

        let updates = updates.lock().unwrap();
        assert_eq!(updates.first().unwrap().tentative, "word1");
        assert_eq!(
            updates.last().unwrap(),
            &LiveText { committed: "word1 word2 word3".into(), tentative: String::new() }
        );

        let seen = seen.lock().unwrap();
        assert_eq!(seen.authorization.as_deref(), Some("Bearer sk-test"));
        assert_eq!(seen.uri, "/v1/realtime?intent=transcription&model=voxtral-realtime");
        // The session is set up before any audio, and every sample arrives.
        let first = seen.first_event.as_ref().unwrap();
        assert_eq!(first["type"], "session.update");
        assert_eq!(first["session"]["audio"]["input"]["transcription"]["prompt"], "VoxCtrl");
        assert_eq!(seen.appended_bytes, 4_800 * 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_turn_based_model_ends_on_the_committed_items_transcript() {
        let (endpoint, _) = fake_server(Fake::Conversation).await;
        let result = dictate(config(&endpoint), None).await.unwrap();
        assert_eq!(result.text, "Turn based transcript.");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_model_that_cannot_stream_is_sent_the_recording_over_http() {
        let (endpoint, _) = fake_server(Fake::NotRealtime).await;
        let result = dictate(config(&endpoint), None).await.unwrap();
        assert_eq!(result.text, "from the upload");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_wrong_key_fails_the_dictation_and_says_so() {
        let (endpoint, _) = fake_server(Fake::WrongKey).await;
        let err = dictate(config(&endpoint), None).await.unwrap_err();
        assert!(err.to_string().contains("HTTP 401"), "{err:#}");
        assert_eq!(crate::remote_openai::failure_reason(&err), "The server rejected the API key (HTTP 401)");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_connection_fails_the_dictation() {
        let (endpoint, _) = fake_server(Fake::Drops).await;
        let err = dictate(config(&endpoint), None).await.unwrap_err();
        assert!(
            format!("{err:#}").contains("closed the connection") || format!("{err:#}").contains("broke"),
            "{err:#}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_server_is_a_connect_failure() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        drop(listener);
        let err = dictate(config(&endpoint), None).await.unwrap_err();
        assert!(crate::remote_openai::is_connect_failure(&err), "{err:#}");
        assert_eq!(crate::remote_openai::failure_reason(&err), "Could not connect to the server");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_connection_reports_both_outcomes() {
        let (endpoint, _) = fake_server(Fake::Conversation).await;
        let ok = test_realtime_speech_engine(&endpoint, None, "m", 5, None).await.unwrap();
        assert!(ok.success, "{}", ok.message);

        let (endpoint, _) = fake_server(Fake::NotRealtime).await;
        let no = test_realtime_speech_engine(&endpoint, None, "m", 5, None).await.unwrap();
        assert!(!no.success);
        assert!(no.message.contains("Upload (HTTP)"), "{}", no.message);
    }
}
