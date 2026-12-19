//! JSON-RPC 2.0 MCP server over a Unix domain socket (Linux) or a named pipe (Windows).
//!
//! Exposed tools:
//!   - transcribe_voice(timeout_seconds) → {text}
//!   - speak_text(text) → {}
//!   - get_status() → {recording, speaking}
//!   - set_target(target_id?) → label, or the list of targets
//!   - get_recent_transcripts(limit?, query?) → [{at, target, text}], listed
//!     only when the user allowed MCP access to history
//!   - wait_for_speech(after?, timeout_seconds?) → {events, next, missed},
//!     listed only when the user turned on the speech feed
//!
//! On Linux a second, observe-only socket offers just `get_status` and
//! `wait_for_speech`, for clients that only need to watch (see [`ToolSet`]).

pub mod speech_feed;
pub use speech_feed::{SpeechBatch, SpeechEvent, SpeechFeed, SpeechKind};

#[cfg(not(target_os = "windows"))]
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
#[cfg(not(target_os = "windows"))]
use tracing::warn;
use tracing::{debug, info};

/// Where the MCP server listens, in the form clients need.
///
/// The server has always bound the right thing per platform — a Unix socket on
/// Linux, a named pipe on Windows — but this constant said `/tmp` regardless,
/// and it is what the app, the README and `docs/architecture.md` quote to the
/// user when telling an MCP client where to connect. On Windows that address
/// does not exist.
#[cfg(target_os = "windows")]
pub const SOCKET_PATH: &str = r"\\.\pipe\voxctrl-mcp";
/// The address VoxCtrl has always advertised on Linux. It is now a link to
/// [`socket_path`], kept so existing MCP client configs keep working.
#[cfg(not(target_os = "windows"))]
pub const SOCKET_PATH: &str = LEGACY_SOCKET_PATH;

/// The pre-0.8.5 socket location, in the shared `/tmp`.
pub const LEGACY_SOCKET_PATH: &str = "/tmp/voxctrl-mcp.sock";

/// Where the Linux server's socket actually lives: the user's private
/// runtime folder (`$XDG_RUNTIME_DIR`, normally `/run/user/<uid>`, which only
/// that user can enter), falling back to `/tmp` without one.
///
/// In the shared `/tmp`, another account on the machine could create
/// `voxctrl-mcp.sock` first, while VoxCtrl isn't running, and pose as the
/// server: an MCP client would then hand it whatever it asked VoxCtrl to
/// speak, and take back whatever "transcript" it chose to return. A name
/// inside the runtime folder can't be taken by anyone else.
#[cfg(not(target_os = "windows"))]
pub fn socket_path() -> PathBuf {
    runtime_socket_path(std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from))
}

#[cfg(not(target_os = "windows"))]
fn runtime_socket_path(runtime_dir: Option<PathBuf>) -> PathBuf {
    private_runtime_dir(runtime_dir)
        .map_or_else(|| PathBuf::from(LEGACY_SOCKET_PATH), |dir| dir.join("voxctrl-mcp.sock"))
}

#[cfg(not(target_os = "windows"))]
fn private_runtime_dir(runtime_dir: Option<PathBuf>) -> Option<PathBuf> {
    runtime_dir.filter(|dir| dir.is_absolute() && dir.is_dir())
}

/// Where the observe-only socket lives (Linux): `voxctrl-mcp-observe.sock` in
/// the private runtime folder. `None` without one: unlike the main socket it
/// has no `/tmp` fallback, since it is new and nothing depends on finding it
/// there, and a name in the shared `/tmp` could be taken by another account.
#[cfg(not(target_os = "windows"))]
pub fn observe_socket_path() -> Option<PathBuf> {
    observe_socket_path_in(std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from))
}

#[cfg(not(target_os = "windows"))]
fn observe_socket_path_in(runtime_dir: Option<PathBuf>) -> Option<PathBuf> {
    private_runtime_dir(runtime_dir).map(|dir| dir.join("voxctrl-mcp-observe.sock"))
}

/// Which tools a connection may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolSet {
    /// Everything: the main socket.
    Full,
    /// Only tools that watch and change nothing (`get_status`,
    /// `wait_for_speech`): the observe-only socket. A client there can't
    /// turn on the microphone, speak, or pick where dictation goes.
    Observe,
}

impl ToolSet {
    fn allows(self, tool: &str) -> bool {
        match self {
            ToolSet::Full => true,
            ToolSet::Observe => matches!(tool, "get_status" | "wait_for_speech"),
        }
    }
}

// ── JSON-RPC types ────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    id: Option<Value>,
    method: String,
    params: Option<Value>,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i32,
    message: String,
}

impl JsonRpcResponse {
    fn ok(id: Option<Value>, result: Value) -> Self {
        Self { jsonrpc: "2.0", id, result: Some(result), error: None }
    }

    fn err(id: Option<Value>, code: i32, message: impl Into<String>) -> Self {
        Self { jsonrpc: "2.0", id, result: None, error: Some(JsonRpcError { code, message: message.into() }) }
    }
}

// ── App callbacks ─────────────────────────────────────────────────────────────

/// One dictation from the history, as `get_recent_transcripts` returns it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Transcript {
    /// When it was dictated, RFC 3339.
    pub at: String,
    /// Where it was delivered.
    pub target: String,
    pub text: String,
}

/// An output target, as `set_target` lists them.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TargetInfo {
    pub id: String,
    pub label: String,
}

/// Callbacks that the MCP server uses to interact with the app coordinator.
pub trait McpCallbacks: Send + Sync + 'static {
    /// Start recording and return the transcribed text (blocks until done or timeout).
    fn transcribe_voice(&self, timeout_secs: f64) -> impl std::future::Future<Output = Result<String>> + Send;

    /// Queue text for TTS playback.
    fn speak_text(&self, text: String) -> impl std::future::Future<Output = Result<()>> + Send;

    /// Get current status flags.
    fn get_status(&self) -> impl std::future::Future<Output = (bool, bool)> + Send;

    /// The user's recent dictations, newest first, at most `limit`, those
    /// containing `query` when it isn't empty. `None` when the user hasn't
    /// allowed MCP clients to read history (History window → Privacy settings), which is
    /// the default; the tool is then not even listed.
    fn recent_transcripts(
        &self,
        limit: usize,
        query: String,
    ) -> impl std::future::Future<Output = Option<Vec<Transcript>>> + Send;

    /// The output targets a dictation can be sent to.
    fn list_targets(&self) -> impl std::future::Future<Output = Vec<TargetInfo>> + Send;

    /// Send the next dictations to `target_id` (until a hotkey picks another
    /// target). Returns the target's label; errors for an unknown id.
    fn set_target(&self, target_id: String) -> impl std::future::Future<Output = Result<String>> + Send;

    /// The user's configured recording timeout (Settings → General → Record
    /// timeout), in seconds. Used for `transcribe_voice` whenever the caller
    /// does not pass an explicit `timeout_seconds`, and advertised as the
    /// default in the tool schema. Read per call so a change in Settings
    /// applies without restarting the server.
    fn default_record_timeout(&self) -> impl std::future::Future<Output = f64> + Send;

    /// What VoxCtrl speaks after event `after` (or from now on when `None`),
    /// waiting up to `timeout` for something to happen. `None` when the user
    /// hasn't turned the speech feed on (Settings → General → MCP), which is
    /// the default; the tool is then not even listed.
    fn wait_for_speech(
        &self,
        after: Option<u64>,
        timeout: std::time::Duration,
    ) -> impl std::future::Future<Output = Option<SpeechBatch>> + Send;

    /// Whether the speech feed is on, so `tools/list` can leave
    /// `wait_for_speech` out when it isn't.
    fn speech_feed_enabled(&self) -> impl std::future::Future<Output = bool> + Send;

    /// Whether the user still has the MCP server switched on (Settings →
    /// General → MCP). The sockets stay bound once opened, so turning the
    /// switch off closes every connection at its next request instead, and
    /// turns new ones away. On unless an implementation says otherwise.
    fn server_enabled(&self) -> impl std::future::Future<Output = bool> + Send {
        async { true }
    }
}

// ── Server ────────────────────────────────────────────────────────────────────

pub async fn run_server<C: McpCallbacks>(callbacks: Arc<C>) -> Result<()> {
    #[cfg(target_os = "linux")]
    run_unix_server(callbacks).await?;

    #[cfg(target_os = "windows")]
    run_named_pipe_server(callbacks).await?;

    Ok(())
}

// ── Unix socket server (Linux) ────────────────────────────────────────────────

/// Point the old `/tmp` address at the real socket, so MCP clients set up
/// before the move keep connecting. Only an entry this user owns is ever
/// replaced; one belonging to someone else is left alone (and reported), so
/// a squatter can't be "fixed" into a hijack. The socket itself stays 0600,
/// so the link grants nothing the socket doesn't.
#[cfg(target_os = "linux")]
fn link_legacy_path(real: &std::path::Path, legacy: &std::path::Path) {
    use std::os::unix::fs::MetadataExt;
    if real == legacy {
        return;
    }
    if let Ok(meta) = std::fs::symlink_metadata(legacy) {
        // SAFETY: getuid has no preconditions and cannot fail.
        let me = unsafe { libc::getuid() };
        if meta.uid() != me {
            warn!("{} belongs to another user; MCP clients must use {}", legacy.display(), real.display());
            return;
        }
        let _ = std::fs::remove_file(legacy);
    }
    if let Err(e) = std::os::unix::fs::symlink(real, legacy) {
        debug!("Could not link {} to the MCP socket: {e}", legacy.display());
    }
}

#[cfg(target_os = "linux")]
async fn run_unix_server<C: McpCallbacks>(callbacks: Arc<C>) -> Result<()> {
    let main = bind_private_socket(&socket_path())?;
    link_legacy_path(&socket_path(), std::path::Path::new(LEGACY_SOCKET_PATH));

    match observe_socket_path() {
        Some(path) => match bind_private_socket(&path) {
            Ok(listener) => {
                let cb = callbacks.clone();
                tokio::spawn(accept_loop(listener, cb, ToolSet::Observe));
            }
            Err(e) => warn!("Could not open the observe-only MCP socket {}: {e}", path.display()),
        },
        None => warn!("No private runtime folder ($XDG_RUNTIME_DIR); the observe-only MCP socket is off"),
    }

    accept_loop(main, callbacks, ToolSet::Full).await;
    Ok(())
}

/// Bind a socket that only this user can connect to.
#[cfg(target_os = "linux")]
fn bind_private_socket(path: &std::path::Path) -> Result<tokio::net::UnixListener> {
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    let listener = tokio::net::UnixListener::bind(path)?;
    // Restrict to the owning user only so other local users cannot
    // activate the microphone or issue TTS via the MCP socket.
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    info!("MCP server listening on {}", path.display());
    Ok(listener)
}

#[cfg(target_os = "linux")]
async fn accept_loop<C: McpCallbacks>(listener: tokio::net::UnixListener, callbacks: Arc<C>, tools: ToolSet) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let cb = callbacks.clone();
                tokio::spawn(async move {
                    if let Err(e) = handle_connection(stream, cb, tools).await {
                        debug!("MCP connection error: {e}");
                    }
                });
            }
            Err(e) => warn!("MCP accept error: {e}"),
        }
    }
}

async fn handle_connection<S, C>(stream: S, callbacks: Arc<C>, tools: ToolSet) -> Result<()>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    C: McpCallbacks,
{
    let (reader, mut writer) = tokio::io::split(stream);
    let mut lines = BufReader::new(reader).lines();

    if !callbacks.server_enabled().await {
        debug!("MCP server is switched off; closing a new connection");
        return Ok(());
    }
    while let Ok(Some(line)) = lines.next_line().await {
        let line = line.trim().to_string();
        if line.is_empty() {
            continue;
        }
        if !callbacks.server_enabled().await {
            debug!("MCP server was switched off; closing the connection");
            break;
        }
        debug!("MCP ← {line}");
        if let Some(response) = dispatch_on(&line, &callbacks, tools).await {
            let out = serde_json::to_string(&response)? + "\n";
            // What VoxCtrl said aloud, or the user's dictations, stay out of the log.
            if is_private_answer(&line) {
                debug!("MCP → ({} bytes)", out.len());
            } else {
                debug!("MCP → {out}");
            }
            writer.write_all(out.as_bytes()).await?;
        }
    }
    Ok(())
}

/// Whether the answer to this request carries speech or dictation text.
fn is_private_answer(request: &str) -> bool {
    let Ok(req) = serde_json::from_str::<JsonRpcRequest>(request) else {
        return false;
    };
    let tool = req.params.as_ref().and_then(|p| p.get("name")).and_then(|n| n.as_str());
    req.method == "tools/call" && matches!(tool, Some("wait_for_speech" | "get_recent_transcripts"))
}

// ── Windows named pipe server ─────────────────────────────────────────────────

#[cfg(target_os = "windows")]
async fn run_named_pipe_server<C: McpCallbacks>(callbacks: Arc<C>) -> Result<()> {
    // Windows named pipes use the \\.\pipe\ namespace
    // tokio supports this via tokio::net::windows::named_pipe
    use tokio::net::windows::named_pipe::{PipeMode, ServerOptions};

    let pipe_name = SOCKET_PATH;
    info!("MCP server listening on {pipe_name}");

    loop {
        let server = ServerOptions::new().pipe_mode(PipeMode::Byte).create(pipe_name)?;

        server.connect().await?;

        let cb = callbacks.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_connection(server, cb, ToolSet::Full).await {
                debug!("MCP connection error: {e}");
            }
        });
    }
}

// ── Dispatcher ────────────────────────────────────────────────────────────────

#[cfg(test)]
async fn dispatch<C: McpCallbacks>(raw: &str, cb: &Arc<C>) -> Option<JsonRpcResponse> {
    dispatch_on(raw, cb, ToolSet::Full).await
}

async fn dispatch_on<C: McpCallbacks>(raw: &str, cb: &Arc<C>, tools: ToolSet) -> Option<JsonRpcResponse> {
    let req: JsonRpcRequest = match serde_json::from_str(raw) {
        Ok(r) => r,
        Err(e) => return Some(JsonRpcResponse::err(None, -32700, format!("Parse error: {e}"))),
    };

    let id = req.id.clone();

    // If it's a notification (no id) and NOT initialize, do not return a response
    if id.is_none() && req.method != "initialize" {
        return None;
    }

    let response = match req.method.as_str() {
        "initialize" => JsonRpcResponse::ok(
            id,
            json!({
                "protocolVersion": "2024-11-05",
                "serverInfo": {
                    "name": "voxctrl",
                    "version": "1.0.0"
                },
                "capabilities": {
                    "tools": {}
                }
            }),
        ),
        "notifications/initialized" => JsonRpcResponse::ok(id, json!({})),
        "tools/list" => {
            let history = cb.recent_transcripts(0, String::new()).await.is_some();
            let speech = cb.speech_feed_enabled().await;
            let mut list = get_tool_list(cb.default_record_timeout().await, history, speech);
            if let Some(all) = list["tools"].as_array_mut() {
                all.retain(|t| t["name"].as_str().is_some_and(|n| tools.allows(n)));
            }
            JsonRpcResponse::ok(id, list)
        }
        "tools/call" => {
            let name = req.params.as_ref().and_then(|p| p.get("name")).and_then(|n| n.as_str()).unwrap_or("");
            let args = req.params.as_ref().and_then(|p| p.get("arguments"));

            if !tools.allows(name) {
                return Some(JsonRpcResponse::err(
                    id,
                    -32601,
                    format!("{name} is not available on the observe-only socket"),
                ));
            }
            match call_tool(name, args, cb).await {
                Ok(res) => JsonRpcResponse::ok(id, res),
                Err(e) => JsonRpcResponse::err(id, -32603, e.to_string()),
            }
        }
        other => JsonRpcResponse::err(id, -32601, format!("Method not found: {other}")),
    };

    Some(response)
}

// ── Tool List Definition ──────────────────────────────────────────────────────

fn get_tool_list(default_record_timeout: f64, history_access: bool, speech_feed: bool) -> Value {
    let mut list = json!({
        "tools": [
            {
                "name": "transcribe_voice",
                "description": "Records the user's voice through their microphone and returns the transcribed text.\n\nHOW IT WORKS:\n  Calling this tool immediately activates the user's microphone. The user speaks, and when they stop (or the timeout is reached) the audio is transcribed locally using Whisper and the text is returned. The microphone indicator in the app's system tray will show a recording state while this tool is active.\n\nWHEN TO USE:\n  - Whenever you need a spoken response or clarification from the user.\n  - To conduct a voice-driven conversation: speak a question with speak_text, then call transcribe_voice to capture the answer.\n  - When the user has indicated they prefer to respond by voice rather than typing.\n  - To capture dictated content such as notes, messages, or commands.\n\nWHEN NOT TO USE:\n  - Do not call while get_status shows recording=true (a recording is already in progress). Check status first if unsure.\n  - Do not call while get_status shows speaking=true; wait for TTS to finish so the microphone does not pick up the synthesised voice.\n  - Do not loop rapidly on empty results; if '(no speech detected)' is returned twice in a row, inform the user and wait for a typed prompt instead.\n\nPARAMETERS:\n  timeout_seconds (number, optional): Maximum wall-clock seconds to wait for the user to finish speaking. Use a shorter value (5–8 s) for quick yes/no questions. Use a longer value (30–60 s) when asking the user to dictate a paragraph or give detailed instructions.\n\nRETURN VALUE:\n  A plain-text string containing the transcribed speech. If no speech was detected within the timeout the string will be '(no speech detected)'. The transcript may contain minor errors from the speech model; treat it as lightly noisy text and correct obvious errors from context before acting on it.\n\nEXAMPLE FLOW — voice Q&A:\n  1. speak_text(\"What city are you in?\")\n  2. transcribe_voice(timeout_seconds=10)  → \"I'm in Seattle\"\n  3. Use 'Seattle' in subsequent tool calls or responses.\n\nEXAMPLE FLOW — voice dictation:\n  1. speak_text(\"Please dictate your message now.\")\n  2. transcribe_voice(timeout_seconds=45)  → full dictated message\n  3. Present the transcript back to the user for confirmation before sending.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "timeout_seconds": {
                            "type": "number",
                            "description": format!("Maximum seconds to wait for the user to finish speaking. Defaults to {default_record_timeout} (the Record timeout set in VoxCtrl Settings). Use 5–8 for short answers, 30–60 for dictation.")
                        }
                    }
                }
            },
            {
                "name": "speak_text",
                "description": "Converts text to speech and plays it aloud through the user's speakers.\n\nHOW IT WORKS:\n  The text is queued for playback using the locally configured TTS engine (piper neural TTS by default, espeak-ng as fallback). Playback happens asynchronously — this tool returns immediately while audio plays in the background. The app's system tray will show a speaking indicator. Only one utterance plays at a time; additional calls are queued and played in order.\n\nWHEN TO USE:\n  - To read your response aloud so the user does not have to look at the screen.\n  - To prompt the user before calling transcribe_voice (speak the question, then listen).\n  - To confirm actions: \"Done — I've sent your message.\"\n  - For accessibility: whenever the user has indicated they prefer audio output.\n  - To narrate step-by-step instructions the user can follow hands-free.\n\nWHEN NOT TO USE:\n  - Do not pass extremely long text (>500 words) in a single call; break long content into logical paragraphs and call speak_text once per paragraph so the user can interrupt between them.\n  - Do not include markdown syntax (**, ##, -, etc.) — it will be read aloud literally. Strip formatting before speaking.\n  - Do not include URLs, file paths, or code snippets; summarise them in plain prose instead.\n  - If get_status shows speaking=true and you need to ask a follow-up question, queue the next speak_text call; do not call transcribe_voice until speaking=false.\n\nPARAMETERS:\n  text (string, required): The plain-text content to speak. Should be natural prose — complete sentences, no markdown, no raw symbols. Punctuation is used by the TTS engine for pacing; commas and periods produce natural pauses.\n\nRETURN VALUE:\n  Returns the string 'spoken' when the text has been successfully queued for playback. This does NOT mean playback is complete — use get_status to check speaking=false if you need to wait before recording.\n\nEXAMPLE — confirm then record:\n  1. speak_text(\"I'll listen for your answer. Go ahead.\")\n  2. # Poll until speaking=false before recording\n  3. transcribe_voice(timeout_seconds=15)\n\nEXAMPLE — multi-part narration:\n  1. speak_text(\"Here are your three reminders for today.\")\n  2. speak_text(\"First: team standup at 9 AM.\")\n  3. speak_text(\"Second: review the pull request from Jordan.\")\n  4. speak_text(\"Third: submit your expense report by 5 PM.\")",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "text": {
                            "type": "string",
                            "description": "Plain-text content to speak aloud. Use natural prose with punctuation for pacing. No markdown, no code, no URLs."
                        }
                    },
                    "required": ["text"]
                }
            },
            {
                "name": "get_status",
                "description": "Returns the current state of the voice interface as a JSON object.\n\nHOW IT WORKS:\n  Queries the running VoxCtrl app for its live recording and TTS state. This is a lightweight, non-blocking call that returns immediately.\n\nWHEN TO USE:\n  - Before calling transcribe_voice: confirm recording=false so you do not start a second recording session while one is already active.\n  - Before calling transcribe_voice after speak_text: confirm speaking=false so the microphone does not capture TTS audio.\n  - To implement a wait loop: poll get_status every 1–2 seconds until speaking=false before proceeding to record.\n  - To diagnose unexpected behaviour: if transcribe_voice returns no speech, check whether the app is still in a speaking state.\n\nRETURN VALUE:\n  A JSON object with the following fields:\n    recording (boolean): true while the microphone is actively capturing audio for transcription. Only one recording session can run at a time.\n    speaking (boolean): true while TTS audio is currently playing through the speakers. The queue may contain additional utterances that will play after the current one finishes.\n\nEXAMPLE RESPONSE:\n  {\"recording\": false, \"speaking\": false}  — idle, safe to record or speak\n  {\"recording\": true,  \"speaking\": false}  — recording in progress\n  {\"recording\": false, \"speaking\": true}   — TTS playing, wait before recording\n\nRECOMMENDED PATTERN — speak then record safely:\n  1. speak_text(\"Your question here.\")\n  2. Loop: get_status → if speaking=true, wait 1 s and repeat\n  3. transcribe_voice(timeout_seconds=15)\n\nNOTE: Both fields can briefly be false between a speak_text call returning and the audio actually starting. If precise synchronisation matters, add a short delay (0.5 s) after speak_text before beginning to poll.",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            },
            {
                "name": "set_target",
                "description": "Chooses where the user's next dictations are delivered: typed into the focused window, appended to a file, sent to a webhook, and so on, as set up in VoxCtrl's Output Commands. Applies to transcribe_voice results and to the user's own dictation until they press a hotkey bound to another target.\n\nPARAMETERS:\n  target_id (string, optional): The id of the target. Omit it to list the available targets without changing anything.\n\nRETURN VALUE:\n  The label of the selected target, or a JSON list of {id, label} when target_id is omitted. An unknown id is an error that lists the valid ones.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "target_id": {
                            "type": "string",
                            "description": "Output target id. Omit to list targets."
                        }
                    }
                }
            }
        ]
    });
    if history_access {
        list["tools"].as_array_mut().expect("tools is an array").push(json!({
            "name": "get_recent_transcripts",
            "description": "Returns the user's recent dictations from VoxCtrl's history, newest first, as a JSON list of {at, target, text}. Only available because the user allowed it in VoxCtrl's History window. Dictations can be private: use them only for what the user asked you to do.\n\nPARAMETERS:\n  limit (number, optional): How many to return, 1–50. Default 10.\n  query (string, optional): Only dictations containing every word of this, in any order (case-insensitive); put a phrase in double quotes to match it as written.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": { "type": "number", "description": "How many to return, 1–50. Default 10." },
                    "query": { "type": "string", "description": "Only dictations containing every word of this, in any order. Quote a phrase to match it as written." }
                }
            }
        }));
    }
    if speech_feed {
        list["tools"].as_array_mut().expect("tools is an array").push(json!({
            "name": "wait_for_speech",
            "description": "Waits for VoxCtrl to start or finish saying something aloud, and returns what it is saying. Read-only: it changes nothing. Only available because the user turned on the speech feed in VoxCtrl's settings; it covers what the user's AI agent says. Meant for displays that show or animate the spoken text.\n\nHOW IT WORKS:\n  Returns at once with any events after `after`; otherwise waits up to timeout_seconds for one and returns an empty list if none came. Call it again with `after` set to the returned `next` to keep following along.\n\nPARAMETERS:\n  after (number, optional): The `next` value from the previous call. Omit it on the first call to get only what is said from now on.\n  timeout_seconds (number, optional): How long to wait for something to happen, 1–60. Default 25.\n\nRETURN VALUE:\n  JSON {events, next, missed}. Each event is {seq, kind, text, source, duration_seconds?}: kind \"start\" when an utterance starts playing (text is what is being said, source the agent's name, duration_seconds how long it will play for when the engine knows), \"end\" when it finishes or is stopped. Ignore fields you don't recognise. `missed` is true when events were dropped because you fell behind.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "after": { "type": "number", "description": "The `next` value from the previous call. Omit to start from now." },
                    "timeout_seconds": { "type": "number", "description": "How long to wait for an event, 1–60. Default 25." }
                }
            }
        }));
    }
    list
}

// ── Tool Call Execution ───────────────────────────────────────────────────────

async fn call_tool<C: McpCallbacks>(name: &str, args: Option<&Value>, cb: &Arc<C>) -> Result<Value> {
    match name {
        "transcribe_voice" => {
            let timeout = match args.and_then(|a| a.get("timeout_seconds")).and_then(|t| t.as_f64()) {
                Some(t) => t,
                None => cb.default_record_timeout().await,
            };

            let text = cb.transcribe_voice(timeout).await?;
            Ok(json!({
                "content": [
                    {
                        "type": "text",
                        "text": if text.is_empty() { "(no speech detected)".to_string() } else { text }
                    }
                ]
            }))
        }
        "speak_text" => {
            let text = args
                .and_then(|a| a.get("text"))
                .and_then(|t| t.as_str())
                .ok_or_else(|| anyhow::anyhow!("speak_text requires 'text' argument"))?
                .to_string();

            cb.speak_text(text).await?;
            Ok(json!({
                "content": [
                    {
                        "type": "text",
                        "text": "spoken"
                    }
                ]
            }))
        }
        "get_status" => {
            let (recording, speaking) = cb.get_status().await;
            let status = json!({
                "recording": recording,
                "speaking": speaking
            });
            let status_str = serde_json::to_string(&status)?;
            Ok(json!({
                "content": [
                    {
                        "type": "text",
                        "text": status_str
                    }
                ]
            }))
        }
        "set_target" => {
            let wanted = args.and_then(|a| a.get("target_id")).and_then(|t| t.as_str());
            let text = match wanted {
                None => serde_json::to_string(&cb.list_targets().await)?,
                Some(id) => cb.set_target(id.to_string()).await?,
            };
            Ok(json!({ "content": [ { "type": "text", "text": text } ] }))
        }
        "get_recent_transcripts" => {
            let limit =
                args.and_then(|a| a.get("limit")).and_then(|l| l.as_f64()).map_or(10, |l| l.clamp(1.0, 50.0) as usize);
            let query = args.and_then(|a| a.get("query")).and_then(|q| q.as_str()).unwrap_or("").to_string();
            let transcripts = cb.recent_transcripts(limit, query).await.ok_or_else(|| {
                anyhow::anyhow!(
                    "Reading dictation history is turned off. The user can allow it in VoxCtrl's History window (tray menu → History → Privacy settings)."
                )
            })?;
            Ok(json!({ "content": [ { "type": "text", "text": serde_json::to_string(&transcripts)? } ] }))
        }
        "wait_for_speech" => {
            let after =
                args.and_then(|a| a.get("after")).and_then(|v| v.as_f64()).filter(|v| *v >= 0.0).map(|v| v as u64);
            let timeout = args
                .and_then(|a| a.get("timeout_seconds"))
                .and_then(|t| t.as_f64())
                .filter(|t| t.is_finite())
                .map_or(25.0, |t| t.clamp(1.0, speech_feed::MAX_WAIT.as_secs_f64()));
            let batch =
                cb.wait_for_speech(after, std::time::Duration::from_secs_f64(timeout)).await.ok_or_else(|| {
                    anyhow::anyhow!(
                        "The speech feed is turned off. The user can turn it on in VoxCtrl's Settings → General → MCP."
                    )
                })?;
            Ok(json!({ "content": [ { "type": "text", "text": serde_json::to_string(&batch)? } ] }))
        }
        other => Err(anyhow::anyhow!("Unknown tool: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Records the timeout `transcribe_voice` was actually called with, and
    /// reports a configured default distinguishable from the old hard-coded
    /// 15.0 so a regression cannot pass by coincidence.
    struct FakeApp {
        configured_timeout: f64,
        /// Last timeout seen by `transcribe_voice`, as f64 bits.
        seen: AtomicU64,
        /// `None`: history access off, as by default.
        history: Option<Vec<Transcript>>,
        target: std::sync::Mutex<String>,
        /// `None`: speech feed off, as by default.
        speech: Option<SpeechFeed>,
        /// The Settings switch for the whole server.
        enabled: std::sync::atomic::AtomicBool,
    }

    impl FakeApp {
        fn new(configured_timeout: f64) -> Arc<Self> {
            Arc::new(Self {
                configured_timeout,
                seen: AtomicU64::new(f64::NAN.to_bits()),
                history: None,
                target: std::sync::Mutex::new("default".into()),
                speech: None,
                enabled: std::sync::atomic::AtomicBool::new(true),
            })
        }

        fn with_history(history: Vec<Transcript>) -> Arc<Self> {
            let mut app = Arc::try_unwrap(Self::new(15.0)).ok().unwrap();
            app.history = Some(history);
            Arc::new(app)
        }

        fn with_speech() -> Arc<Self> {
            let mut app = Arc::try_unwrap(Self::new(15.0)).ok().unwrap();
            app.speech = Some(SpeechFeed::new());
            Arc::new(app)
        }

        fn seen_timeout(&self) -> f64 {
            f64::from_bits(self.seen.load(Ordering::SeqCst))
        }
    }

    impl McpCallbacks for FakeApp {
        async fn transcribe_voice(&self, timeout_secs: f64) -> Result<String> {
            self.seen.store(timeout_secs.to_bits(), Ordering::SeqCst);
            Ok("hello".to_string())
        }

        async fn speak_text(&self, _text: String) -> Result<()> {
            Ok(())
        }

        async fn get_status(&self) -> (bool, bool) {
            (false, false)
        }

        async fn default_record_timeout(&self) -> f64 {
            self.configured_timeout
        }

        async fn recent_transcripts(&self, limit: usize, query: String) -> Option<Vec<Transcript>> {
            let all = self.history.clone()?;
            Some(all.into_iter().filter(|t| t.text.contains(&query)).take(limit).collect())
        }

        async fn list_targets(&self) -> Vec<TargetInfo> {
            vec![
                TargetInfo { id: "default".into(), label: "Focused Window".into() },
                TargetInfo { id: "notes".into(), label: "Notes".into() },
            ]
        }

        async fn set_target(&self, target_id: String) -> Result<String> {
            let label = self
                .list_targets()
                .await
                .into_iter()
                .find(|t| t.id == target_id)
                .map(|t| t.label)
                .ok_or_else(|| anyhow::anyhow!("no target {target_id}"))?;
            *self.target.lock().unwrap() = target_id;
            Ok(label)
        }

        async fn wait_for_speech(&self, after: Option<u64>, timeout: std::time::Duration) -> Option<SpeechBatch> {
            Some(self.speech.as_ref()?.wait(after, timeout).await)
        }

        async fn speech_feed_enabled(&self) -> bool {
            self.speech.is_some()
        }

        async fn server_enabled(&self) -> bool {
            self.enabled.load(Ordering::SeqCst)
        }
    }

    /// Send `requests` (one per line) over a fresh connection and return
    /// everything the server wrote back.
    async fn converse(app: Arc<FakeApp>, requests: &[String]) -> String {
        use tokio::io::AsyncReadExt;
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let task = tokio::spawn(handle_connection(server, app, ToolSet::Full));
        for r in requests {
            client.write_all(format!("{r}\n").as_bytes()).await.unwrap();
        }
        client.shutdown().await.unwrap();
        let mut out = String::new();
        client.read_to_string(&mut out).await.unwrap();
        task.await.unwrap().unwrap();
        out
    }

    fn list_request() -> String {
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string()
    }

    #[tokio::test]
    async fn a_switched_on_server_answers() {
        let out = converse(FakeApp::new(15.0), &[list_request()]).await;
        assert!(out.contains("transcribe_voice"), "{out}");
    }

    #[tokio::test]
    async fn switching_the_server_off_takes_effect_without_a_restart() {
        // Settings → General → MCP can be turned off while VoxCtrl runs: the
        // socket is still bound, but nothing is answered any more.
        let app = FakeApp::new(15.0);
        app.enabled.store(false, Ordering::SeqCst);
        let out = converse(app, &[list_request()]).await;
        assert!(out.is_empty(), "a switched-off server answered: {out}");
    }

    fn call(name: &str, arguments: Value) -> String {
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        })
        .to_string()
    }

    fn tool_names(app: &Arc<FakeApp>) -> Vec<String> {
        tool_names_on(app, ToolSet::Full)
    }

    fn tool_names_on(app: &Arc<FakeApp>, tools: ToolSet) -> Vec<String> {
        let raw = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}).to_string();
        let res = block_on(dispatch_on(&raw, app, tools)).expect("no response");
        res.result.unwrap()["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    }

    fn text_of(res: JsonRpcResponse) -> String {
        res.result.expect("an error, not a result")["content"][0]["text"].as_str().unwrap().to_string()
    }

    fn transcripts() -> Vec<Transcript> {
        vec![
            Transcript { at: "2026-10-27T10:00:00Z".into(), target: "Notes".into(), text: "buy milk".into() },
            Transcript {
                at: "2026-10-27T09:00:00Z".into(),
                target: "Focused Window".into(),
                text: "hello there".into(),
            },
        ]
    }

    /// History is private unless the user says otherwise: by default the
    /// tool isn't even offered, and calling it anyway is refused.
    #[test]
    fn history_is_closed_to_mcp_by_default() {
        let app = FakeApp::new(15.0);
        assert!(!tool_names(&app).contains(&"get_recent_transcripts".to_string()));
        let res = block_on(dispatch(&call("get_recent_transcripts", json!({})), &app)).unwrap();
        let err = res.error.expect("must be refused");
        assert!(err.message.contains("turned off"), "{}", err.message);
        assert!(res.result.is_none());
    }

    #[test]
    fn history_is_readable_once_allowed() {
        let app = FakeApp::with_history(transcripts());
        assert!(tool_names(&app).contains(&"get_recent_transcripts".to_string()));
        let text =
            text_of(block_on(dispatch(&call("get_recent_transcripts", json!({"query": "milk"})), &app)).unwrap());
        let got: Vec<Value> = serde_json::from_str(&text).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["text"], "buy milk");
        assert_eq!(got[0]["target"], "Notes");
    }

    #[test]
    fn set_target_lists_selects_and_rejects() {
        let app = FakeApp::new(15.0);
        assert!(tool_names(&app).contains(&"set_target".to_string()));
        let listed = text_of(block_on(dispatch(&call("set_target", json!({})), &app)).unwrap());
        assert!(listed.contains("\"notes\""), "{listed}");
        assert_eq!(*app.target.lock().unwrap(), "default", "listing changes nothing");

        let picked = text_of(block_on(dispatch(&call("set_target", json!({"target_id": "notes"})), &app)).unwrap());
        assert_eq!(picked, "Notes");
        assert_eq!(*app.target.lock().unwrap(), "notes");

        let res = block_on(dispatch(&call("set_target", json!({"target_id": "nope"})), &app)).unwrap();
        assert!(res.error.is_some());
        assert_eq!(*app.target.lock().unwrap(), "notes");
    }

    /// What VoxCtrl says is private too: off unless the user turns it on.
    #[test]
    fn the_speech_feed_is_off_by_default() {
        let app = FakeApp::new(15.0);
        assert!(!tool_names(&app).contains(&"wait_for_speech".to_string()));
        assert!(!tool_names_on(&app, ToolSet::Observe).contains(&"wait_for_speech".to_string()));
        let res = block_on(dispatch(&call("wait_for_speech", json!({"timeout_seconds": 1})), &app)).unwrap();
        let err = res.error.expect("must be refused");
        assert!(err.message.contains("turned off"), "{}", err.message);
    }

    #[test]
    fn the_speech_feed_returns_what_was_said() {
        let app = FakeApp::with_speech();
        assert!(tool_names(&app).contains(&"wait_for_speech".to_string()));
        app.speech.as_ref().unwrap().started("It is sunny.", "Vox", None);
        let text = text_of(
            block_on(dispatch_on(&call("wait_for_speech", json!({"after": 0})), &app, ToolSet::Observe)).unwrap(),
        );
        let got: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(got["events"][0]["kind"], "start");
        assert_eq!(got["events"][0]["text"], "It is sunny.");
        assert_eq!(got["events"][0]["source"], "Vox");
        assert_eq!(got["next"], 1);
        assert_eq!(got["missed"], false);
    }

    /// The observe-only socket can watch but not act: no microphone, no
    /// speaking, no choosing where dictation goes, no history.
    #[test]
    fn the_observe_socket_only_watches() {
        let app = FakeApp::with_speech();
        let mut listed = tool_names_on(&app, ToolSet::Observe);
        listed.sort();
        assert_eq!(listed, vec!["get_status", "wait_for_speech"]);

        for (tool, args) in [
            ("transcribe_voice", json!({"timeout_seconds": 1})),
            ("speak_text", json!({"text": "hi"})),
            ("set_target", json!({"target_id": "notes"})),
            ("get_recent_transcripts", json!({})),
        ] {
            let res = block_on(dispatch_on(&call(tool, args), &app, ToolSet::Observe)).unwrap();
            let err = res.error.unwrap_or_else(|| panic!("{tool} must be refused"));
            assert!(err.message.contains("observe-only"), "{}", err.message);
        }
        assert!(app.seen_timeout().is_nan(), "the microphone was never asked for");
        assert_eq!(*app.target.lock().unwrap(), "default");

        let status = block_on(dispatch_on(&call("get_status", json!({})), &app, ToolSet::Observe)).unwrap();
        assert!(status.error.is_none());
    }

    #[test]
    fn speech_and_history_answers_stay_out_of_the_log() {
        assert!(is_private_answer(&call("wait_for_speech", json!({}))));
        assert!(is_private_answer(&call("get_recent_transcripts", json!({}))));
        assert!(!is_private_answer(&call("get_status", json!({}))));
        assert!(!is_private_answer("not json"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_observe_socket_needs_the_private_runtime_folder() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(observe_socket_path_in(Some(dir.path().into())), Some(dir.path().join("voxctrl-mcp-observe.sock")));
        assert_eq!(observe_socket_path_in(None), None);
        assert_eq!(observe_socket_path_in(Some("relative".into())), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_socket_lives_in_the_private_runtime_folder() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(runtime_socket_path(Some(dir.path().into())), dir.path().join("voxctrl-mcp.sock"));
        assert_eq!(runtime_socket_path(None), PathBuf::from(LEGACY_SOCKET_PATH));
        assert_eq!(runtime_socket_path(Some("relative".into())), PathBuf::from(LEGACY_SOCKET_PATH));
        assert_eq!(runtime_socket_path(Some(dir.path().join("missing"))), PathBuf::from(LEGACY_SOCKET_PATH));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_old_address_links_to_the_new_socket() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("voxctrl-mcp.sock");
        std::fs::write(&real, b"").unwrap();
        let legacy = dir.path().join("legacy.sock");
        // A stale entry of our own is replaced.
        std::fs::write(&legacy, b"stale").unwrap();
        link_legacy_path(&real, &legacy);
        assert_eq!(std::fs::read_link(&legacy).unwrap(), real);
        // And again, over the link left last time.
        link_legacy_path(&real, &legacy);
        assert_eq!(std::fs::read_link(&legacy).unwrap(), real);
    }

    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(f)
    }

    fn transcribe_request(arguments: Value) -> String {
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": "transcribe_voice", "arguments": arguments},
        })
        .to_string()
    }

    #[test]
    fn omitted_timeout_uses_the_configured_record_timeout() {
        let app = FakeApp::new(42.0);
        let res = block_on(dispatch(&transcribe_request(json!({})), &app));

        assert!(res.is_some(), "request produced no response");
        assert_eq!(app.seen_timeout(), 42.0);
    }

    #[test]
    fn missing_arguments_object_still_uses_the_configured_timeout() {
        let app = FakeApp::new(7.5);
        let raw = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": "transcribe_voice"},
        })
        .to_string();

        block_on(dispatch(&raw, &app));
        assert_eq!(app.seen_timeout(), 7.5);
    }

    #[test]
    fn explicit_timeout_wins_over_the_configured_one() {
        let app = FakeApp::new(42.0);
        block_on(dispatch(&transcribe_request(json!({"timeout_seconds": 3.0})), &app));
        assert_eq!(app.seen_timeout(), 3.0);
    }

    #[test]
    fn tool_schema_advertises_the_configured_timeout() {
        let app = FakeApp::new(42.0);
        let raw = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}).to_string();
        let res = block_on(dispatch(&raw, &app)).expect("no response");

        let described = serde_json::to_string(&res.result.unwrap()).unwrap();
        assert!(
            described.contains("Defaults to 42"),
            "tools/list did not advertise the configured default: {described}"
        );
    }
}
