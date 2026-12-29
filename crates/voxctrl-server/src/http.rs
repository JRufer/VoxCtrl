//! The HTTP API: the OpenAI-compatible subset a VoxCtrl client speaks.
//!
//! | Route | Auth | Purpose |
//! |---|---|---|
//! | `GET /health` | none | Liveness, for Docker and monitoring |
//! | `GET /v1/models` | key | The model this server runs |
//! | `POST /v1/audio/transcriptions` | key | Speech to text |
//! | `GET /v1/cleanup` | key | Whether this server cleans up dictation |
//! | `POST /v1/cleanup` | key | Clean up a transcript |
//! | `GET /v1/chat/completions` | key | Whether this server does AI processing, and with which model |
//! | `POST /v1/chat/completions` | key | A chat request, answered by the server's language model |
//! | `GET /v1/audio/speech` | key | Whether this server speaks, and with what |
//! | `POST /v1/audio/speech` | key | Text to speech, as a WAV file |
//! | `GET /v1/voices` | key + client id | The voices this client has uploaded |
//! | `PUT /v1/voices/{name}` | key + client id | Upload or replace a voice |
//! | `DELETE /v1/voices/{name}` | key + client id | Remove a voice |
//! | `GET /v1/voice-sample` | key + client id | Whether this client has enrolled its voice for isolation |
//! | `PUT /v1/voice-sample` | key + client id | Enroll: upload a 3 to 30 s sample of the user's voice |
//! | `DELETE /v1/voice-sample` | key + client id | Forget this client's voice sample |
//! | `GET /v1/agent/voice` | key | The voice agent replies are spoken in, if one is shared |
//! | `PUT /v1/agent/voice` | key (+ client id for an uploaded voice) | Share the voice agent replies are spoken in |
//! | `DELETE /v1/agent/voice` | key | Stop sharing it: agent replies use the server's default voice |
//! | `GET /v1/agent/soul` | key | The user's soul.md on the server's hosted agent (its default when none) |
//! | `PUT /v1/agent/soul` | key | Replace it (`{"soul": "..."}`; blank resets); the agent's next turn uses it |
//! | `GET /v1/agent/memory` | key | The user's memory file on the server's hosted agent (facts it keeps) |
//! | `PUT /v1/agent/memory` | key | Replace it (`{"memory": "..."}`; blank empties it); the agent's next turn uses it |
//! | `GET /v1/agent/skills` | key | The skills the user taught the server's hosted agent, and the plan's limit |
//! | `POST /v1/agent/skills` | key | Teach it a new skill (`{"skill_md": "..."}`) |
//! | `GET /v1/agent/skills/{id}` | key | One skill with its `SKILL.md` text |
//! | `PUT /v1/agent/skills/{id}` | key | Save its new text (`{"skill_md": "...", "expected_version": n}`) |
//! | `DELETE /v1/agent/skills/{id}` | key | Delete it and its history (204; one already gone counts as deleted) |
//! | `POST /v1/agent/export` | key | Everything the server's hosted agent keeps for the user (its `POST /v1/me/export`) |
//! | `POST /v1/agent/import` | key | Restore an export into it (its `POST /v1/me/import`); answers what came back |
//! | `GET /v1/usage` | key | What this key has used this month, and its limits |
//! | `GET /admin/v1/keys` | admin token | Every per-user key, with its usage |
//! | `POST /admin/v1/keys` | admin token | Make a per-user key; the answer holds it, once |
//! | `GET /admin/v1/keys/{id}` | admin token | One key |
//! | `PATCH /admin/v1/keys/{id}` | admin token | Rename, suspend, resume or change the limits of a key |
//! | `POST /admin/v1/keys/{id}/rotate` | admin token | A new secret for the same key: its voices, usage and limits stay |
//! | `DELETE /admin/v1/keys/{id}` | admin token | Revoke a key; with `?purge=true`, forget it and its voices |
//! | `GET /admin/v1/system` | admin token | Live CPU, memory, GPU and queue load, with the last five minutes (`system.rs`) |
//! | `GET /admin/v1/events` | admin token | Logged warnings and errors, panics, and whether the previous run crashed (`events.rs`) |
//! | `GET /admin/v1/backup` | admin token | Everything the server keeps on disk but models, as a `.tar.gz` (`backup.rs`) |
//! | `POST /admin/v1/restore` | admin token | Put a backup back; restarts the server when its settings changed |
//! | `GET /metrics` | admin token | Queues and machine load in Prometheus' text format |
//! | `GET /status` | none (the page asks for the admin token) | A live page drawing `/admin/v1/system` |
//!
//! "key" is the server's own `api_key`, or a per-user key (`keys.rs`). A
//! per-user key reaches every route above but the agent's and
//! `/v1/chat/completions`, which use the owner's agent and language model
//! service: for those it is told there is none (`GET`) or refused (`403`).
//!
//! Matching OpenAI's shapes is what lets the desktop app's existing "Remote
//! OpenAI" engine use this server unchanged, and lets any other client that
//! speaks the same API use it too. `/v1/cleanup` is VoxCtrl's own: OpenAI has
//! no equivalent of a model that only tidies a transcript.
//!
//! Some of those clients are released from other repositories (the Android
//! keyboard, JRufer/voxctrl-keys) and are not compiled or tested here. Before
//! changing a route, a request field, a response field or an error status,
//! check `docs/clients.md` for what they rely on.

use std::sync::Arc;

use axum::extract::multipart::MultipartError;
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use futures_util::StreamExt;
use serde_json::json;
use tracing::{info, warn};

use crate::audio;
use crate::cleanup::Cleaner;
use crate::engine::{Purpose, TranscribeError};
use crate::isolation::{IsolateStream, Isolation, Outcome, SampleError};
use crate::keys::{self, Auth, KeyStore, Used};
use crate::speech::{SpeakError, Speaker};
use crate::voices::{self, VoiceStore};
use voxctrl_inference::remote_openai::PURPOSE_HEADER;

/// The header a client names itself with, so its uploaded voices stay its own.
pub const CLIENT_HEADER: &str = "x-voxctrl-client";

/// What voice isolation did to a transcription: `applied`, `no-sample`,
/// `skipped`, `off`, … (see [`Outcome`]).
pub const ISOLATION_HEADER: &str = "x-voxctrl-isolation";
use crate::engine::Engine;

/// Longest text accepted for speech, in characters: a few minutes of audio.
const MAX_SPEECH_CHARS: usize = 5_000;

/// Longest transcript accepted for cleanup, in characters: several minutes of
/// speech. A longer one is refused rather than left to tie up the model.
const MAX_CLEANUP_CHARS: usize = 20_000;

pub struct AppState {
    pub engine: Engine,
    /// `None` when cleanup is not enabled on this server.
    pub cleanup: Option<Arc<dyn Cleaner>>,
    /// `None` when AI processing is not enabled on this server.
    pub llm: Option<Arc<crate::llm::LlmRelay>>,
    /// `None` when no agent is set up on this server.
    pub agent: Option<Arc<voxctrl_agent::Agent>>,
    /// Recent agent turns, for other clients' History (memory only).
    pub agent_log: std::sync::Mutex<crate::agent_log::AgentLog>,
    /// `None` when text-to-speech is not enabled on this server.
    pub speech: Option<Arc<dyn Speaker>>,
    /// Where clients' uploaded voices are kept. `None` when text-to-speech is
    /// not enabled: there would be nothing to use them with.
    pub voices: Option<VoiceStore>,
    /// `None` when voice isolation is not enabled on this server.
    pub isolation: Option<Arc<Isolation>>,
    /// `None` when the server was told not to require a key.
    pub api_key: Option<String>,
    /// Largest request body accepted, in bytes.
    pub max_upload_bytes: usize,
    /// Per-user keys and the admin API that manages them.
    pub users: UserKeys,
    /// The queue in front of the text-to-speech workers.
    pub speech_pool: SpeechPool,
    /// `[capacity]` as the server runs it, for `/admin/v1/capacity`.
    pub capacity: Capacity,
}

/// The server's `[capacity]` and where to keep a change to it.
#[derive(Default)]
pub struct Capacity {
    pub config: std::sync::Mutex<crate::config::CapacityConfig>,
    /// server.toml, to save a change in. `None`: changes last until restart.
    pub save_to: Option<std::path::PathBuf>,
}

/// The queue in front of the text-to-speech workers (`queue.rs`). The
/// default is one worker, as a server had before `[capacity]`.
pub struct SpeechPool(pub Arc<crate::queue::Pool>);

impl Default for SpeechPool {
    fn default() -> Self {
        Self(crate::queue::Pool::new("speech", crate::queue::Limits::default()))
    }
}

/// Per-user keys (`keys.rs`) and the admin API. The default is neither: the
/// server's own key is the only one, as before per-user keys existed.
#[derive(Default)]
pub struct UserKeys {
    pub store: Option<Arc<KeyStore>>,
    /// `None` = no admin API: its routes answer 404.
    pub admin_token: Option<String>,
    /// How clients reach this server, handed out with each new key.
    pub connect: Connect,
    /// What `/admin/v1/backup` saves and `/admin/v1/restore` puts back.
    /// `None`: those routes answer 501.
    pub backup: Option<crate::backup::Files>,
}

/// Where a client should connect, for the answer to a new key.
#[derive(Debug, Clone, Default)]
pub struct Connect {
    /// The endpoint, `https://…/v1`; `None` when the server does not know an
    /// address clients can use (no `public_url` or `public_host`).
    pub url: Option<String>,
    /// The certificate fingerprint to pin at `url`: this server's own when it
    /// encrypts and is reached directly, `None` behind a proxy or without TLS.
    pub fingerprint: Option<String>,
    /// The pairing code without a key; the new key is put in.
    pub pairing: Option<voxctrl_pairing::PairingCode>,
}

/// Who sent a request, as `require_key` found from its key.
#[derive(Debug, Clone, PartialEq)]
pub enum Caller {
    /// The server's own key, or any request when no key is required.
    Owner,
    /// A per-user key: its id.
    User(String),
}

/// Everything on one port: clients, the admin API, `/metrics` and `/status`.
pub fn router(state: Arc<AppState>) -> Router {
    client_router(state.clone()).merge(admin_router(state))
}

/// What the public port serves when the admin API has its own address
/// (`admin_bind`): `/`, `/health` and the client API.
pub fn client_router(state: Arc<AppState>) -> Router {
    let max_upload_bytes = state.max_upload_bytes;
    let protected = Router::new()
        .route("/v1/models", get(models))
        .route("/v1/audio/transcriptions", post(transcriptions))
        .route("/v1/cleanup", get(cleanup_status).post(cleanup))
        .route("/v1/chat/completions", get(chat_status).post(chat))
        .route("/v1/audio/speech", get(speech_status).post(speech))
        .route("/v1/voices", get(list_voices))
        .route("/v1/voices/{name}", put(put_voice).delete(delete_voice))
        .route("/v1/voice-sample", get(voice_sample_status).put(put_voice_sample).delete(delete_voice_sample))
        .route("/v1/agent", get(agent_status))
        .route("/v1/agent/check", post(agent_check))
        .route("/v1/agent/turns", post(agent_turn))
        .route("/v1/agent/turns/{run_id}/stop", post(agent_stop))
        .route("/v1/agent/turns/{run_id}/approval", post(agent_approval))
        .route("/v1/agent/turns/{run_id}/tool_result", post(agent_tool_result))
        .route("/v1/agent/usage", get(agent_usage))
        .route("/v1/agent/reminders", get(agent_reminders))
        .route("/v1/agent/soul", get(agent_soul).put(save_agent_soul))
        .route("/v1/agent/memory", get(agent_memory).put(save_agent_memory))
        .route("/v1/agent/skills", get(agent_skills).post(create_agent_skill))
        .route("/v1/agent/skills/{id}", get(agent_skill).put(save_agent_skill).delete(delete_agent_skill))
        .route("/v1/agent/export", post(agent_export))
        .route("/v1/agent/import", post(agent_import))
        .route("/v1/agent/conversation", axum::routing::delete(agent_end_conversation))
        .route("/v1/agent/history", get(agent_history))
        .route("/v1/agent/voice", get(agent_voice_status).put(share_agent_voice).delete(unshare_agent_voice))
        .route("/v1/usage", get(key_usage))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_key))
        // axum's default cap is 2 MB — about a minute of speech.
        .layer(DefaultBodyLimit::max(max_upload_bytes));

    crate::limits::with_body_timeout(
        Router::new().route("/", get(root)).route("/health", get(health)).merge(protected).with_state(state),
    )
}

/// The admin API, `/metrics` and the `/status` page (all need the admin token
/// but the page itself, which asks for it).
pub fn admin_router(state: Arc<AppState>) -> Router {
    let admin = Router::new()
        .route("/admin/v1/keys", get(admin_list_keys).post(admin_create_key))
        .route("/admin/v1/keys/{id}", get(admin_get_key).patch(admin_update_key).delete(admin_delete_key))
        .route("/admin/v1/keys/{id}/rotate", post(admin_rotate_key))
        .route("/admin/v1/system", get(admin_system))
        .route("/admin/v1/events", get(admin_events))
        .route("/admin/v1/capacity", get(admin_capacity).put(admin_set_capacity))
        .route("/metrics", get(metrics))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_admin))
        .layer(DefaultBodyLimit::max(64 * 1024));

    // Backups carry voices, so restore takes a much larger body.
    let backup = Router::new()
        .route("/admin/v1/backup", get(admin_backup))
        .route("/admin/v1/restore", post(admin_restore))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_admin))
        .layer(DefaultBodyLimit::max(MAX_RESTORE_UPLOAD));

    crate::limits::with_body_timeout(
        Router::new().route("/status", get(status_page)).merge(admin).merge(backup).with_state(state),
    )
}

// ── Errors ────────────────────────────────────────────────────────────────────

/// An error in OpenAI's envelope: `{"error": {"message", "type"}}`. The
/// VoxCtrl client shows `message` to the user as is, so each one says what to do.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    kind: &'static str,
    message: String,
    /// Seconds for `Retry-After`, on a 503 or a 429 that will pass.
    retry_after: Option<u64>,
}

impl ApiError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            kind: "invalid_request_error",
            message: message.into(),
            retry_after: None,
        }
    }

    fn unauthorized(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            kind: "authentication_error",
            message: message.into(),
            retry_after: None,
        }
    }

    fn forbidden(message: impl Into<String>) -> Self {
        Self { status: StatusCode::FORBIDDEN, kind: "permission_error", message: message.into(), retry_after: None }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self { status: StatusCode::NOT_FOUND, kind: "not_found", message: message.into(), retry_after: None }
    }

    /// 429: this key has used its allowance for the month.
    fn over_limit(over: keys::OverLimit) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            kind: "usage_limit",
            message: over.to_string(),
            retry_after: None,
        }
    }

    fn not_enabled(message: impl Into<String>) -> Self {
        Self { status: StatusCode::NOT_IMPLEMENTED, kind: "not_enabled", message: message.into(), retry_after: None }
    }

    fn upstream(message: impl Into<String>) -> Self {
        Self { status: StatusCode::BAD_GATEWAY, kind: "upstream_error", message: message.into(), retry_after: None }
    }

    fn server(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            kind: "server_error",
            message: message.into(),
            retry_after: None,
        }
    }

    /// 503 with `Retry-After`: nothing was run, and trying again after
    /// `retry_after` seconds may work.
    fn busy(message: impl Into<String>, retry_after: u64) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            kind: "server_busy",
            message: message.into(),
            retry_after: Some(retry_after.max(1)),
        }
    }

    /// 429 with `Retry-After`: this key is asking for more at once than one
    /// key may. Nothing was run.
    fn rate_limited(message: impl Into<String>, retry_after: u64) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            kind: "rate_limited",
            message: message.into(),
            retry_after: Some(retry_after.max(1)),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Json(json!({ "error": { "message": self.message, "type": self.kind } }));
        let mut response = (self.status, body).into_response();
        if let Some(secs) = self.retry_after {
            response.headers_mut().insert(header::RETRY_AFTER, axum::http::HeaderValue::from(secs));
        }
        response
    }
}

/// A text-to-speech request the queue turned away.
impl From<crate::queue::Refusal> for ApiError {
    fn from(refusal: crate::queue::Refusal) -> Self {
        match refusal {
            crate::queue::Refusal::Busy { retry_after } => ApiError::busy(
                format!("The server is busy speaking for others. Try again in {retry_after} s."),
                retry_after,
            ),
            crate::queue::Refusal::KeyBusy { retry_after } => ApiError::rate_limited(
                "This key already has as many sentences waiting to be spoken as one key may.",
                retry_after,
            ),
        }
    }
}

impl From<MultipartError> for ApiError {
    fn from(err: MultipartError) -> Self {
        let status = err.status();
        let message = if status == StatusCode::PAYLOAD_TOO_LARGE {
            "The upload is larger than this server accepts. Raise max_upload_mb in server.toml \
             (or VOXCTRL_SERVER_MAX_UPLOAD_MB) and restart the server."
                .to_string()
        } else {
            format!("The upload could not be read: {}", err.body_text())
        };
        Self { status, kind: "invalid_request_error", message, retry_after: None }
    }
}

// ── Auth ──────────────────────────────────────────────────────────────────────

async fn require_key(State(state): State<Arc<AppState>>, mut request: Request, next: Next) -> Response {
    let Some(expected) = state.api_key.as_deref() else {
        request.extensions_mut().insert(Caller::Owner);
        return next.run(request).await;
    };
    let presented = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(bearer_token)
        .map(str::to_string);
    let error = match presented.as_deref() {
        Some(key) if constant_time_eq(key.as_bytes(), expected.as_bytes()) => {
            request.extensions_mut().insert(Caller::Owner);
            return next.run(request).await;
        }
        Some(key) => match state.users.store.as_ref().map_or(Auth::Unknown, |store| store.authenticate(key)) {
            Auth::Valid(id) => match user_route(&request) {
                UserRoute::Allowed => {
                    request.extensions_mut().insert(Caller::User(id));
                    return next.run(request).await;
                }
                UserRoute::NotOffered(answer) => {
                    discard_body(request, state.max_upload_bytes).await;
                    return Json(answer).into_response();
                }
                UserRoute::Refused => ApiError::forbidden(
                    "This key is for dictation and speech only. The agent and AI processing on this server \
                     belong to its owner.",
                ),
            },
            Auth::Revoked => {
                ApiError::unauthorized("This API key has been revoked. Ask whoever gave it to you for a new one.")
            }
            Auth::Suspended => {
                ApiError::forbidden("This API key is suspended. Ask whoever gave it to you to turn it back on.")
            }
            Auth::Unknown => ApiError::unauthorized(
                "The API key was not accepted. Check it against the api_key in the server's server.toml.",
            ),
        },
        None => ApiError::unauthorized(
            "This server requires an API key. Send it as 'Authorization: Bearer <key>'; \
             in VoxCtrl, enter it in the Remote speech engine's API key field.",
        ),
    };
    // Read the upload before answering. A client is still sending its audio
    // when the key is checked, and a reply sent then closes the connection
    // under it: the client reports "broken pipe" and the person never sees the
    // message above, which is the one that tells them what to fix.
    discard_body(request, state.max_upload_bytes).await;
    error.into_response()
}

/// What a per-user key may do with a route.
enum UserRoute {
    Allowed,
    /// Answer as a server without the feature would, so a client simply
    /// does not offer it.
    NotOffered(serde_json::Value),
    Refused,
}

/// The agent and AI processing are the owner's (their agent, their language
/// model service and its bill); everything else is open to a user key.
fn user_route(request: &Request) -> UserRoute {
    let path = request.uri().path().trim_end_matches('/');
    let get = request.method() == axum::http::Method::GET;
    match path {
        "/v1/agent" if get => UserRoute::NotOffered(json!({ "available": false })),
        "/v1/chat/completions" if get => UserRoute::NotOffered(json!({ "available": false, "model": null })),
        // A key's own reply voice (1.0.16): its own, never the owner's.
        "/v1/agent/voice" => UserRoute::Allowed,
        "/v1/chat/completions" => UserRoute::Refused,
        p if p == "/v1/agent" || p.starts_with("/v1/agent/") => UserRoute::Refused,
        _ => UserRoute::Allowed,
    }
}

/// Read and throw away a request body, up to `limit` bytes.
async fn discard_body(request: Request, limit: usize) {
    let mut stream = request.into_body().into_data_stream();
    let mut seen = 0usize;
    while let Some(Ok(chunk)) = stream.next().await {
        seen = seen.saturating_add(chunk.len());
        if seen > limit {
            break;
        }
    }
}

/// The token from an `Authorization: Bearer <token>` header value.
fn bearer_token(header: &str) -> Option<&str> {
    let (scheme, token) = header.trim().split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

/// Compare without stopping at the first differing byte, so how long the
/// comparison takes says nothing about how much of a guessed key was right.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ── Handlers ──────────────────────────────────────────────────────────────────

// ── Voice isolation ───────────────────────────────────────────────────────────

const ISOLATION_NOT_ENABLED: &str = "Voice isolation is not enabled on this server. Set enabled = true under \
                                     [voice_isolation] in server.toml (or VOXCTRL_SERVER_VOICE_ISOLATION=true) and \
                                     restart it.";

/// Voice isolation and the caller's id, or why the request cannot go ahead.
fn isolation_access(
    state: &AppState,
    headers: &HeaderMap,
    caller: &Caller,
) -> Result<(Arc<Isolation>, String), ApiError> {
    let isolation = state.isolation.clone().ok_or_else(|| ApiError::not_enabled(ISOLATION_NOT_ENABLED))?;
    let id = caller_client(headers, caller).ok_or_else(|| {
        ApiError::bad_request(format!(
            "Send an {CLIENT_HEADER} header of 16 to 64 hex digits: it says whose voice sample this is."
        ))
    })?;
    Ok((isolation, id))
}

async fn voice_sample_status(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Some(isolation) = state.isolation.clone() else {
        return Ok(Json(json!({ "available": false, "enrolled": false, "seconds": 0 })));
    };
    let (_, client) = isolation_access(&state, &headers, &caller)?;
    let seconds = tokio::task::spawn_blocking(move || isolation.status(&client)).await.ok().flatten();
    Ok(Json(json!({ "available": true, "enrolled": seconds.is_some(), "seconds": seconds.unwrap_or(0.0) })))
}

async fn put_voice_sample(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    mut form: Multipart,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Read the whole upload before refusing anything (see `put_voice`).
    let mut audio = None;
    while let Some(field) = form.next_field().await.map_err(ApiError::from)? {
        match field.name().unwrap_or_default() {
            "audio" => audio = Some(field.bytes().await.map_err(ApiError::from)?),
            _ => {
                let _ = field.bytes().await.map_err(ApiError::from)?;
            }
        }
    }
    let (isolation, client) = isolation_access(&state, &headers, &caller)?;
    let audio = audio.ok_or_else(|| ApiError::bad_request("The upload has no 'audio' part."))?;
    let secs = tokio::task::spawn_blocking(move || isolation.put(&client, &audio))
        .await
        .map_err(|e| {
            warn!("Voice sample task stopped unexpectedly: {e}");
            ApiError::server("The voice sample could not be stored. See the server log.")
        })?
        .map_err(|e| match e {
            SampleError::Unusable(_) => {
                warn!("A voice sample was refused: {e}");
                ApiError::bad_request(e.to_string())
            }
            _ => ApiError::bad_request(e.to_string()),
        })?;
    info!("Enrolled a client's voice for isolation ({secs:.1} s sample)");
    Ok(Json(json!({ "enrolled": true, "seconds": secs })))
}

async fn delete_voice_sample(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (isolation, client) = isolation_access(&state, &headers, &caller)?;
    let deleted = isolation.delete(&client).map_err(|e| {
        warn!("Could not remove a voice sample: {e:#}");
        ApiError::server("The voice sample could not be removed. See the server log.")
    })?;
    Ok(Json(json!({ "deleted": deleted })))
}

async fn root() -> Json<serde_json::Value> {
    Json(json!({ "name": "voxctrl-server", "version": env!("CARGO_PKG_VERSION") }))
}

/// The client contract revision this server speaks: see docs/clients.md.
/// Raised only for a breaking change; a client that knows a lower revision
/// tells its user to update instead of failing in some stranger way.
pub const CONTRACT_REVISION: u32 = 1;

/// The oldest VoxCtrl app this server works with. Every 0.9 client speaks
/// revision 1. Raise this alongside [`CONTRACT_REVISION`], or when the server
/// stops accepting something an older app still sends.
pub const MIN_CLIENT_VERSION: &str = "0.9.0";

async fn health(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "contract": CONTRACT_REVISION,
        "min_client": MIN_CLIENT_VERSION,
        "model": state.engine.info().model_id(),
        "cleanup": state.cleanup.is_some(),
        "tts": state.speech.is_some(),
        "llm": state.llm.is_some(),
        // Whether there is one, not its name: the name is the owner's choice and
        // this answer needs no key.
        "agent": state.agent.is_some(),
        "voice_isolation": state.isolation.is_some(),
    }))
}

async fn models(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(json!({
        "object": "list",
        "data": [{ "id": state.engine.info().model_id(), "object": "model", "owned_by": "voxctrl" }],
    }))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ResponseFormat {
    Json,
    Text,
    VerboseJson,
}

fn parse_response_format(value: &str) -> Result<ResponseFormat, ApiError> {
    match value.trim() {
        "" | "json" => Ok(ResponseFormat::Json),
        "text" => Ok(ResponseFormat::Text),
        "verbose_json" => Ok(ResponseFormat::VerboseJson),
        other => Err(ApiError::bad_request(format!(
            "response_format '{other}' is not supported. Use 'json', 'text' or 'verbose_json'."
        ))),
    }
}

/// What a transcription request is for, from the `X-VoxCtrl-Purpose` header
/// (see `voxctrl_inference::remote_openai::PURPOSE_HEADER`): `live` for a
/// live-text pass. Anything else, or no header (other clients, VoxCtrl
/// before 0.9.20), is a dictation.
fn purpose(headers: &HeaderMap) -> Purpose {
    match headers.get(PURPOSE_HEADER).and_then(|v| v.to_str().ok()).map(str::trim) {
        Some(p) if p.eq_ignore_ascii_case("live") => Purpose::Live,
        _ => Purpose::Dictation,
    }
}

/// A live pass in progress. Dropped before [`finished`](Self::finished) is
/// called, it tells the model to stop that pass: that is what happens when
/// the client hangs up and this request's handler is dropped mid-pass.
struct LivePass {
    ticket: u64,
    /// Whether the pass was handed to the model. Before that there is
    /// nothing to stop, and nothing would ever clear the record of a stop.
    launched: bool,
    finished: bool,
}

impl LivePass {
    /// The pass came back by itself: there is nothing left to stop.
    fn finished(mut self) {
        self.finished = true;
    }
}

impl Drop for LivePass {
    fn drop(&mut self) {
        if self.launched && !self.finished {
            voxctrl_inference::cancel_interim_pass(self.ticket);
        }
    }
}

/// A dictation being isolated while it is uploaded: each piece of audio goes
/// to the model as it arrives (`Isolation::begin`), on a blocking thread of
/// its own, so that when the upload ends only its last moment is left.
/// Anything other than the 16 kHz mono 16-bit PCM the VoxCtrl clients send is
/// isolated whole once it has arrived, as before.
struct IsolatingUpload {
    /// Dropped when the upload ends, which lets the thread finish.
    tx: Option<std::sync::mpsc::Sender<Vec<f32>>>,
    worker: tokio::task::JoinHandle<Option<Box<dyn IsolateStream>>>,
    /// Bytes of samples handed over, from the start of the data chunk.
    fed: usize,
    samples: usize,
}

impl IsolatingUpload {
    /// `None` when the client has no voice sample here.
    async fn start(isolation: Arc<Isolation>, client: Option<String>) -> Option<Self> {
        let stream = tokio::task::spawn_blocking(move || isolation.begin(client.as_deref())).await.ok()??;
        let (tx, rx) = std::sync::mpsc::channel::<Vec<f32>>();
        let worker = tokio::task::spawn_blocking(move || {
            let mut stream = stream;
            // Ends when the upload does, or when the request is dropped.
            while let Ok(piece) = rx.recv() {
                if let Err(e) = stream.push(&piece) {
                    warn!("Voice isolation of the arriving audio failed ({e:#}); it will be isolated whole");
                    return None;
                }
            }
            Some(stream)
        });
        Some(Self { tx: Some(tx), worker, fed: 0, samples: 0 })
    }

    /// Hand over what the upload so far, `file`, adds to what was handed over
    /// before. False once it is clear this upload cannot be isolated as it
    /// arrives.
    fn feed(&mut self, file: &[u8]) -> bool {
        match audio::arriving(file) {
            audio::Arriving::Pending => true,
            audio::Arriving::Other => false,
            audio::Arriving::Pcm16 { offset, declared } => {
                let have = (file.len() - offset).min(declared) / 2 * 2;
                if have > self.fed {
                    let piece = audio::pcm16(&file[offset + self.fed..offset + have]);
                    self.fed = have;
                    self.samples += piece.len();
                    return self.tx.as_ref().is_some_and(|tx| tx.send(piece).is_ok());
                }
                true
            }
        }
    }

    /// The upload has ended and decoded to `total` samples: the stream, if
    /// it was given every one of them.
    async fn end(mut self, total: usize) -> Option<Box<dyn IsolateStream>> {
        self.tx = None;
        let stream = self.worker.await.ok()??;
        (self.samples == total).then_some(stream)
    }
}

async fn transcriptions(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Result<Response, ApiError> {
    let purpose = purpose(&headers);
    let mut file: Option<axum::body::Bytes> = None;
    let mut language: Option<String> = None;
    let mut prompt: Option<String> = None;
    let mut format = Ok(ResponseFormat::Json);
    let client = caller_client(&headers, &caller);
    // A dictation is isolated while it is uploaded, so that once its user
    // stops talking only the last moment of it is left to isolate.
    let mut upload: Option<IsolatingUpload> = None;

    // Every field is read before any of them is judged, so a request that is
    // going to be refused has been received in full first (see `require_key`).
    while let Some(mut field) = multipart.next_field().await? {
        match field.name().unwrap_or_default() {
            "file" => {
                if let (Some(isolation), Purpose::Dictation) = (state.isolation.clone(), purpose) {
                    upload = IsolatingUpload::start(isolation, client.clone()).await;
                }
                let mut bytes = Vec::new();
                while let Some(chunk) = field.chunk().await? {
                    bytes.extend_from_slice(&chunk);
                    if upload.as_mut().is_some_and(|up| !up.feed(&bytes)) {
                        upload = None;
                    }
                }
                file = Some(axum::body::Bytes::from(bytes));
            }
            "language" => language = Some(field.text().await?),
            "prompt" => prompt = Some(field.text().await?),
            "response_format" => format = parse_response_format(&field.text().await?),
            // `model` is accepted and ignored: the server runs the one model it
            // was configured with, whatever name the client has in its settings.
            // Unknown fields (temperature, timestamp_granularities, …) likewise.
            _ => {
                field.bytes().await?;
            }
        }
    }

    let format = format?;
    let file =
        file.ok_or_else(|| ApiError::bad_request("The request has no 'file' field with the audio to transcribe."))?;
    let samples = audio::decode_wav(&file).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let audio_secs = samples.len() as f64 / audio::TARGET_RATE as f64;
    let user = user_store(&state, &caller);
    if let Some((store, key)) = &user {
        store.check(key, Used::Audio(audio_secs)).map_err(ApiError::over_limit)?;
    }

    // A live pass is given a ticket by which it can be stopped. If the client
    // hangs up first (the app gives a live pass six seconds), this handler is
    // dropped while the model is still running; `live_pass` is dropped with
    // it, which stops the pass at its next step instead of letting it run on
    // with a dictation waiting behind it.
    let mut live_pass = (purpose == Purpose::Live).then(|| LivePass {
        ticket: state.engine.live_ticket(),
        launched: false,
        finished: false,
    });
    let live_ticket = live_pass.as_ref().map(|pass| pass.ticket);
    let streamed = match upload {
        Some(upload) => upload.end(samples.len()).await,
        None => None,
    };
    let queue_key = queue_key(&headers, &caller);

    // A live clip repeats the recording so far: transcribe it only from the
    // last pause its text is kept up to (`live_tail.rs`). `heard` is the
    // clip as it arrived, which that text is matched against; `samples`
    // becomes the stretch the model still has to hear. A dictation is
    // always transcribed whole, and ends the recording's kept text.
    let tail = match purpose {
        Purpose::Live => {
            let plan = state.engine.live_tails().plan(&queue_key, &samples);
            (plan.parts.len() > 1 || plan.parts[0].start > 0).then_some(plan)
        }
        Purpose::Dictation => {
            state.engine.live_tails().forget(&queue_key);
            None
        }
    };
    // Seconds the model is asked to hear, where that is not the whole clip.
    let tail_secs = tail.as_ref().map(|plan| plan.samples() as f64 / audio::TARGET_RATE as f64);
    let (heard, samples) = match &tail {
        Some(plan) => {
            let rest = samples[plan.parts[0].start..].to_vec();
            (Some(samples), rest)
        }
        None => (None, samples),
    };

    // Before the engine's queue, so a dictation waiting for the speech
    // model does not also hold the isolator.
    let isolate_started = std::time::Instant::now();
    let (samples, isolated) = match state.isolation.clone() {
        Some(isolation) => {
            let live = purpose == Purpose::Live;
            let isolate = move || match streamed {
                Some(stream) => isolation.finish(client.as_deref(), stream, samples),
                None => isolation.apply(client.as_deref(), samples, live),
            };
            match tokio::task::spawn_blocking(isolate).await {
                Ok((samples, isolated)) => (samples, Some(isolated)),
                Err(e) => {
                    warn!("Voice isolation task stopped unexpectedly: {e}");
                    return Err(ApiError::server("The transcription stopped unexpectedly. See the server log."));
                }
            }
        }
        None => (samples, None),
    };
    let isolated_header = isolated.map_or("off", |o| o.header_value());
    let isolate_ms = isolate_started.elapsed().as_secs_f64() * 1000.0;
    // Time spent waiting for a model worker, for `Server-Timing`.
    let mut queue_ms = 0.0;

    let outcome = if isolated == Some(Outcome::Stopped) {
        Err(TranscribeError::Busy { purpose: Purpose::Live, retry_after: 1 })
    } else if let Some(mut silent) = state.engine.silent(&samples, language.as_deref()) {
        // Nothing new was said since the last pause: the text so far stands.
        if let Some(plan) = &tail {
            silent.text = plan.joined(&[]);
        }
        Ok(silent)
    } else {
        // Wait for a worker without holding a thread. If the client hangs
        // up meanwhile, this future is dropped and its place in the queue
        // with it.
        match state.engine.enter(&queue_key, purpose) {
            Err(e) => Err(e),
            Ok(entry) => {
                let waited = std::time::Instant::now();
                let ready = state.engine.ready(entry, purpose).await;
                queue_ms = waited.elapsed().as_secs_f64() * 1000.0;
                match ready {
                    Err(e) => Err(e),
                    Ok(slot) => {
                        if let Some(pass) = live_pass.as_mut() {
                            pass.launched = true;
                        }
                        let engine_state = state.clone();
                        // Where a live clip is cut in two, relative to `samples`.
                        let split = tail
                            .as_ref()
                            .filter(|plan| plan.parts.len() > 1)
                            .map(|plan| plan.parts[0].len())
                            .filter(|at| *at < samples.len());
                        let tail_key = tail.as_ref().map(|_| queue_key.clone());
                        let (tail, heard) = (tail.clone(), heard);
                        tokio::task::spawn_blocking(move || {
                            let engine = &engine_state.engine;
                            let (Some(plan), Some(heard), Some(key)) = (tail, heard, tail_key) else {
                                return engine.transcribe_on(slot, samples, language, prompt, purpose, live_ticket);
                            };
                            let mut samples = samples;
                            let parts = match split {
                                Some(at) => {
                                    let rest = samples.split_off(at);
                                    vec![samples, rest]
                                }
                                // Voice isolation shortened the clip past the
                                // cut: hear it as one stretch, move no cut.
                                None => vec![samples],
                            };
                            let moved = parts.len() == plan.parts.len();
                            let results =
                                engine.transcribe_parts_on(slot, parts, language, prompt, purpose, live_ticket)?;
                            let texts: Vec<String> = results.iter().map(|r| r.text.clone()).collect();
                            let inference_ms = results.iter().map(|r| r.inference_ms).sum();
                            let mut result = results.into_iter().last().expect("one result per part");
                            result.inference_ms = inference_ms;
                            result.text = if moved {
                                engine.live_tails().finish(&key, &heard, &plan, &texts)
                            } else {
                                plan.joined(&texts)
                            };
                            Ok(result)
                        })
                        .await
                        .map_err(|e| {
                            warn!("Transcription task stopped unexpectedly: {e}");
                            ApiError::server("The transcription stopped unexpectedly. See the server log.")
                        })?
                    }
                }
            }
        }
    };
    if let Some(pass) = live_pass {
        pass.finished();
    }
    let result = outcome.map_err(|e| match e {
        // Routine: the next pass carries more of the recording anyway.
        TranscribeError::Busy { purpose: Purpose::Live, retry_after } => {
            ApiError::busy("The server is busy, so this live-text pass was skipped.", retry_after)
        }
        TranscribeError::Busy { purpose: Purpose::Dictation, retry_after } => {
            let load = state.engine.pool().load();
            warn!(
                "Refused a dictation: {} of {} model workers busy, {} waiting",
                load.busy, load.workers, load.waiting
            );
            ApiError::busy(
                format!(
                    "The server is busy: {} dictations are already waiting. Try again in {retry_after} s.",
                    load.waiting
                ),
                retry_after,
            )
        }
        TranscribeError::KeyBusy { retry_after } => ApiError::rate_limited(
            "This key already has as many dictations waiting as one key may. Try again when one has finished.",
            retry_after,
        ),
        TranscribeError::Failed(e) => {
            warn!("Transcription failed: {e:#}");
            ApiError::server(format!("Transcription failed: {e:#}"))
        }
    })?;
    let isolated = isolated_header;

    if let Some((store, key)) = &user {
        store.record(key, Used::Audio(audio_secs));
    }
    // The length of what was said, never the words: this log stays on disk.
    let heard = tail_secs.map(|s| format!(", {s:.1}s of it heard anew")).unwrap_or_default();
    info!(
        "Transcribed {audio_secs:.1}s of audio{heard} in {} ms ({} characters; voice isolation: {isolated})",
        result.inference_ms,
        result.text.chars().count()
    );

    let mut response = match format {
        ResponseFormat::Text => result.text.into_response(),
        ResponseFormat::Json => Json(json!({
            "text": result.text,
            "language": result.language,
            "duration": audio_secs,
        }))
        .into_response(),
        ResponseFormat::VerboseJson => Json(json!({
            "task": "transcribe",
            "text": result.text,
            "language": result.language,
            "duration": audio_secs,
            "segments": [],
        }))
        .into_response(),
    };
    response.headers_mut().insert(ISOLATION_HEADER, axum::http::HeaderValue::from_static(isolated));
    // Where the time went, for load tests and browser dev tools. Durations
    // only; nothing about what was said.
    if let Ok(value) = axum::http::HeaderValue::from_str(&server_timing(isolate_ms, queue_ms, result.inference_ms)) {
        response.headers_mut().insert("server-timing", value);
    }
    Ok(response)
}

// ── Cleanup ───────────────────────────────────────────────────────────────────

#[derive(serde::Deserialize)]
struct CleanupRequest {
    text: String,
    /// The writing style to clean towards, e.g. "semi-formal". The client
    /// picks it (per app, per hotkey); absent means the model's default.
    #[serde(default)]
    styling: Option<String>,
}

async fn cleanup_status(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(json!({
        "available": state.cleanup.is_some(),
        "model": state.cleanup.as_ref().map(|c| c.model().to_string()),
    }))
}

// ── AI processing ─────────────────────────────────────────────────────────────

/// Longest chat request passed on, in characters of message text: far more
/// than a dictation with its prompts, far less than an upload.
const MAX_CHAT_CHARS: usize = 200_000;

async fn chat_status(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(json!({
        "available": state.llm.is_some(),
        "model": state.llm.as_ref().map(|l| l.model().to_string()),
    }))
}

async fn chat(
    State(state): State<Arc<AppState>>,
    request: Result<Json<serde_json::Value>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = request.map_err(|e| {
        ApiError::bad_request(format!("The request must be an OpenAI-style chat request in JSON: {}", e.body_text()))
    })?;
    let Some(relay) = state.llm.clone() else {
        return Err(ApiError::not_enabled(
            "AI processing is not enabled on this server. Set enabled = true, endpoint and model under \
             [llm] in server.toml (or VOXCTRL_SERVER_LLM=true with VOXCTRL_SERVER_LLM_ENDPOINT and \
             VOXCTRL_SERVER_LLM_MODEL) and restart it.",
        ));
    };
    let chars = crate::llm::message_chars(&request);
    if chars > MAX_CHAT_CHARS {
        return Err(ApiError::bad_request(format!(
            "The messages are {chars} characters long; this server passes on at most {MAX_CHAT_CHARS} at a time."
        )));
    }

    let started = std::time::Instant::now();
    let (status, body) = relay.relay(request).await.map_err(|e| match e {
        crate::llm::RelayError::Invalid(message) => ApiError::bad_request(message),
        crate::llm::RelayError::Upstream(message) => {
            warn!("AI processing request failed: {message}");
            ApiError::upstream(message)
        }
    })?;

    // Lengths, never the words: this log stays on disk.
    if status.is_success() {
        info!(
            "AI processing: {chars} characters in, answered by {} in {} ms",
            relay.model(),
            started.elapsed().as_millis()
        );
    } else {
        warn!("AI processing: the language model service answered HTTP {}", status.as_u16());
    }
    Ok((status, [(header::CONTENT_TYPE, "application/json")], body).into_response())
}

/// The style goes into the model's control line, so it is held to the plain
/// names the app uses: a newline or bracket in it could rewrite that line.
fn valid_styling(styling: &str) -> bool {
    !styling.is_empty()
        && styling.len() <= 64
        && styling.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' '))
}

async fn cleanup(
    State(state): State<Arc<AppState>>,
    request: Result<Json<CleanupRequest>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Json(request) = request.map_err(|e| {
        ApiError::bad_request(format!(
            "The request must be JSON such as {{\"text\": \"…\", \"styling\": \"semi-formal\"}}: {}",
            e.body_text()
        ))
    })?;
    let Some(cleaner) = state.cleanup.clone() else {
        return Err(ApiError::not_enabled(
            "Dictation cleanup is not enabled on this server. Set enabled = true under [cleanup] in \
             server.toml (or VOXCTRL_SERVER_CLEANUP=true) and restart it.",
        ));
    };
    let styling = request
        .styling
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| voxctrl_inference::s1_mini::DEFAULT_STYLING.to_string());
    if !valid_styling(&styling) {
        return Err(ApiError::bad_request(
            "styling must be a short name made of letters, digits, spaces, '-' or '_', such as 'semi-formal'.",
        ));
    }
    let chars = request.text.chars().count();
    if chars > MAX_CLEANUP_CHARS {
        return Err(ApiError::bad_request(format!(
            "The text is {chars} characters long; this server cleans up at most {MAX_CLEANUP_CHARS} at a time."
        )));
    }
    if request.text.trim().is_empty() {
        return Ok(Json(json!({ "text": "" })));
    }

    let started = std::time::Instant::now();
    let text = request.text;
    let cleaned = tokio::task::spawn_blocking(move || cleaner.clean(&text, &styling)).await.map_err(|e| {
        warn!("Cleanup task stopped unexpectedly: {e}");
        ApiError::server("The cleanup stopped unexpectedly. See the server log.")
    })?;

    // Lengths, never the words: this log stays on disk.
    info!(
        "Cleaned up {chars} characters in {} ms ({} characters out)",
        started.elapsed().as_millis(),
        cleaned.chars().count()
    );
    Ok(Json(json!({ "text": cleaned })))
}

// ── Speech ────────────────────────────────────────────────────────────────────

/// OpenAI's `/v1/audio/speech` request. `model` picks one of this server's
/// engines by id and `voice` one of that engine's voices (or `custom:<name>`
/// for one the client uploaded); names this server does not know, such as an
/// OpenAI client's `tts-1` and `alloy`, get the server's defaults. `speed` is
/// ignored: the client applies its own when it plays the audio.
#[derive(serde::Deserialize)]
struct SpeechBody {
    input: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    voice: Option<String>,
    #[serde(default)]
    response_format: Option<String>,
    /// VoxCtrl's own: speak in the voice shared for agent replies
    /// (`PUT /v1/agent/voice`) instead of `model`, `voice` and this client's
    /// uploads. Without a shared voice, the server's defaults.
    #[serde(default)]
    agent_voice: bool,
}

/// The engine, voice and voice folder of the voice shared for agent replies;
/// all `None` (the server's defaults) when none is shared. An uploaded voice
/// its owner has since removed falls back to the engine's default voice, so a
/// reply is still heard.
fn shared_agent_voice(
    state: &AppState,
    caller: &Caller,
) -> (Option<String>, Option<String>, Option<std::path::PathBuf>) {
    let Some(store) = state.voices.as_ref() else { return (None, None, None) };
    let Some(shared) = agent_voice_of(state, caller) else { return (None, None, None) };
    // A key's voice can only be in one of that key's own folders.
    let scope = match caller {
        Caller::Owner => None,
        Caller::User(key) => Some(keys::scope_of(key)),
    };
    let owner = shared
        .owner
        .as_deref()
        .filter(|id| voices::valid_client_id(id))
        .filter(|id| scope.is_none_or(|s| id.starts_with(s)));
    let folder = owner.and_then(|id| store.client_dir(id));
    let voice = match shared.voice.as_deref().and_then(|v| v.strip_prefix("custom:")) {
        Some(name) if !owner.is_some_and(|id| store.exists(id, name)) => {
            warn!("The voice shared for agent replies is no longer on this server; using the default voice");
            None
        }
        _ => shared.voice,
    };
    (shared.engine, voice, folder)
}

/// The voice agent replies are spoken in for this caller: the one the owner's
/// clients shared, or a per-user key's own.
fn agent_voice_of(state: &AppState, caller: &Caller) -> Option<voices::AgentVoice> {
    match caller {
        Caller::Owner => state.voices.as_ref()?.agent_voice(),
        Caller::User(key) => state.users.store.as_ref()?.agent_voice(key),
    }
}

/// Store this caller's agent voice: the owner's in the voices folder, a
/// per-user key's with the key.
fn set_agent_voice_of(state: &AppState, caller: &Caller, voice: Option<&voices::AgentVoice>) -> anyhow::Result<()> {
    match caller {
        Caller::Owner => state.voices.as_ref().map_or(Ok(()), |store| store.set_agent_voice(voice)),
        Caller::User(key) => match state.users.store.as_ref() {
            Some(store) => store.set_agent_voice(key, voice.cloned()).map(|_| ()),
            None => Ok(()),
        },
    }
}

#[derive(serde::Deserialize)]
struct AgentVoiceBody {
    #[serde(default)]
    engine: Option<String>,
    #[serde(default)]
    voice: Option<String>,
}

fn agent_voice_json(shared: Option<&voices::AgentVoice>) -> serde_json::Value {
    match shared {
        Some(v) => json!({ "shared": true, "engine": v.engine, "voice": v.voice }),
        None => json!({ "shared": false, "engine": null, "voice": null }),
    }
}

async fn agent_voice_status(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<serde_json::Value>, ApiError> {
    state.voices.as_ref().ok_or_else(|| ApiError::not_enabled(TTS_NOT_ENABLED))?;
    Ok(Json(agent_voice_json(agent_voice_of(&state, &caller).as_ref())))
}

/// The desktop app shares the engine and voice picked in its settings, so a
/// phone hears agent replies in the same voice; VoxCtrl Keys can pick one too.
/// Whoever shares last wins. With a per-user key the voice is that key's own,
/// and `custom:` names a voice uploaded with that key.
async fn share_agent_voice(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    request: Result<Json<AgentVoiceBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Json(request) = request.map_err(|e| {
        ApiError::bad_request(format!(
            "The request must be JSON such as {{\"engine\": \"…\", \"voice\": \"…\"}}: {}",
            e.body_text()
        ))
    })?;
    let store = state.voices.as_ref().ok_or_else(|| ApiError::not_enabled(TTS_NOT_ENABLED))?;
    let clean = |v: Option<String>| v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let (engine, voice) = (clean(request.engine), clean(request.voice));
    let owner = caller_client(&headers, &caller);
    if let Some(name) = voice.as_deref().and_then(|v| v.strip_prefix("custom:")) {
        let Some(id) = owner.as_deref() else {
            return Err(ApiError::bad_request(
                "An uploaded voice can only be shared with the client id it was uploaded under.",
            ));
        };
        if !store.exists(id, name) {
            return Err(ApiError::bad_request(format!(
                "The voice \"{name}\" has not been uploaded to this server by this client."
            )));
        }
    }
    if let (Some(engine), Some(speaker)) = (engine.as_deref(), state.speech.as_ref()) {
        if !speaker.engines().iter().any(|e| e.id == engine) {
            return Err(ApiError::bad_request(format!("This server does not offer the speech engine \"{engine}\".")));
        }
    }
    let shared = voices::AgentVoice { engine, voice, owner };
    set_agent_voice_of(&state, &caller, Some(&shared)).map_err(|e| {
        warn!("Could not store the agent voice: {e:#}");
        ApiError::server("The voice could not be stored. See the server log.")
    })?;
    info!(
        "Agent replies now speak with engine {}, voice {}",
        shared.engine.as_deref().unwrap_or("default"),
        shared.voice.as_deref().unwrap_or("default")
    );
    Ok(Json(agent_voice_json(Some(&shared))))
}

async fn unshare_agent_voice(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<serde_json::Value>, ApiError> {
    state.voices.as_ref().ok_or_else(|| ApiError::not_enabled(TTS_NOT_ENABLED))?;
    set_agent_voice_of(&state, &caller, None).map_err(|e| {
        warn!("Could not forget the agent voice: {e:#}");
        ApiError::server("The voice could not be forgotten. See the server log.")
    })?;
    Ok(Json(agent_voice_json(None)))
}

const TTS_NOT_ENABLED: &str = "Text-to-speech is not enabled on this server. Set enabled = true under [tts] in \
                               server.toml (or VOXCTRL_SERVER_TTS=true) and restart it.";

/// The id the client sent, if it sent a usable one.
fn client_id(headers: &HeaderMap) -> Option<String> {
    let id = headers.get(CLIENT_HEADER)?.to_str().ok()?.trim().to_string();
    voices::valid_client_id(&id).then_some(id)
}

/// Whose turn it is in the model queues (`queue.rs`): a per-user key, or
/// with the server's own key, the client that sent it (each of the owner's
/// devices takes its own turns). A request on the server's own key with no
/// client id (a generic OpenAI client) is a party of its own, so such
/// clients are held only by the queue's overall limit, as before.
fn queue_key(headers: &HeaderMap, caller: &Caller) -> String {
    static ANONYMOUS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    match (caller, client_id(headers)) {
        (Caller::User(key), _) => format!("key:{key}"),
        (Caller::Owner, Some(client)) => format!("client:{client}"),
        (Caller::Owner, None) => {
            format!("anonymous:{}", ANONYMOUS.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        }
    }
}

/// The id a client's voices and voice sample are filed under: the one it
/// sent, or for a per-user key that id within the key's own scope, so no two
/// keys can reach each other's.
fn caller_client(headers: &HeaderMap, caller: &Caller) -> Option<String> {
    let id = client_id(headers)?;
    Some(match caller {
        Caller::Owner => id,
        Caller::User(key) => keys::scoped_client(key, &id),
    })
}

async fn speech_status(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let engines = state.speech.as_ref().map(|s| s.engines()).unwrap_or_default();
    // `engine` and `voice` are the default engine's, as 0.9.7 clients read them.
    Json(json!({
        "available": state.speech.is_some(),
        "engine": engines.first().map(|e| e.id.clone()),
        "voice": engines.first().and_then(|e| e.default_voice.clone()),
        "engines": engines,
        "custom_voices": state.voices.is_some(),
    }))
}

async fn speech(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    request: Result<Json<SpeechBody>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = request.map_err(|e| {
        ApiError::bad_request(format!("The request must be JSON such as {{\"input\": \"…\"}}: {}", e.body_text()))
    })?;
    let Some(speaker) = state.speech.clone() else {
        return Err(ApiError::not_enabled(TTS_NOT_ENABLED));
    };
    // OpenAI's default is mp3; this server only makes WAV, and says so rather
    // than hand back a format the caller did not ask for.
    if let Some(format) = request.response_format.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
        if !format.eq_ignore_ascii_case("wav") {
            return Err(ApiError::bad_request(format!(
                "response_format '{format}' is not supported. This server returns WAV: use \"wav\" or leave it out."
            )));
        }
    }
    let chars = request.input.chars().count();
    if request.input.trim().is_empty() {
        return Err(ApiError::bad_request("input is empty: there is nothing to speak."));
    }
    if chars > MAX_SPEECH_CHARS {
        return Err(ApiError::bad_request(format!(
            "The text is {chars} characters long; this server speaks at most {MAX_SPEECH_CHARS} at a time."
        )));
    }

    let user = user_store(&state, &caller);
    if let Some((store, key)) = &user {
        store.check(key, Used::Speech(chars as u64)).map_err(ApiError::over_limit)?;
    }

    // The shared agent voice: the owner's for the owner's clients, a per-user
    // key's own for that key.
    let (engine, voice, client_voices) = if request.agent_voice {
        shared_agent_voice(&state, &caller)
    } else {
        let mine = caller_client(&headers, &caller)
            .and_then(|id| state.voices.as_ref().and_then(|store| store.client_dir(&id)));
        (request.model, request.voice, mine)
    };
    // If this handler is dropped before it finishes, the client closed the
    // connection: it stopped the speech. Tell the speech thread, so a request
    // still waiting its turn is skipped.
    struct Abandon(Arc<std::sync::atomic::AtomicBool>, bool);
    impl Drop for Abandon {
        fn drop(&mut self) {
            if !self.1 {
                self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
    }
    let mut abandon = Abandon(Arc::default(), false);
    // Wait for a copy of the engine without holding a thread; a client that
    // hangs up meanwhile leaves the queue with this future.
    let entry = state.speech_pool.0.enter(&queue_key(&headers, &caller), crate::queue::Wait::Queue)?;
    let slot = entry.ready().await?;
    let job = crate::speech::SpeechRequest {
        text: request.input,
        engine,
        voice,
        client_voices,
        abandoned: abandon.0.clone(),
        worker: slot.worker(),
    };
    // What was asked for, for the log: the engine and voice, never the words.
    let asked = format!(
        "engine {}, voice {}",
        job.engine.as_deref().map(str::trim).filter(|e| !e.is_empty()).unwrap_or("default"),
        job.voice.as_deref().map(str::trim).filter(|v| !v.is_empty()).unwrap_or("default"),
    );
    let started = std::time::Instant::now();
    let wav = tokio::task::spawn_blocking(move || {
        let spoken = speaker.speak(&job);
        drop(slot);
        spoken
    })
    .await
    .map_err(|e| {
        warn!("Speech task stopped unexpectedly: {e}");
        ApiError::server("The speech engine stopped unexpectedly. See the server log.")
    })?
    .map_err(|e| match e {
        // Unreachable in practice: nobody is left to read the reply.
        SpeakError::Abandoned => ApiError::server("The request was abandoned."),
        SpeakError::Invalid(message) => ApiError::bad_request(message),
        SpeakError::Engine(e) => {
            warn!("Speech failed ({asked}): {e:#}");
            ApiError::server("The speech engine failed. See the server log.")
        }
    })?;

    abandon.1 = true;
    if let Some((store, key)) = &user {
        store.record(key, Used::Speech(chars as u64));
    }
    // Sizes, never the words: this log stays on disk.
    info!(
        "Spoke {chars} characters in {} ms ({} bytes of audio; asked for {asked})",
        started.elapsed().as_millis(),
        wav.len()
    );
    Ok(([(header::CONTENT_TYPE, "audio/wav")], wav).into_response())
}

// ── Agent conversations ───────────────────────────────────────────────────────

const AGENT_NOT_ENABLED: &str = "No agent is set up on this server. Set enabled = true, url and api_key under \
                                 [agent] in server.toml (or VOXCTRL_SERVER_AGENT=true with \
                                 VOXCTRL_SERVER_AGENT_URL and VOXCTRL_SERVER_AGENT_API_KEY) and restart it.";

fn agent_of(state: &AppState) -> Result<Arc<voxctrl_agent::Agent>, ApiError> {
    state.agent.clone().ok_or_else(|| ApiError::not_enabled(AGENT_NOT_ENABLED))
}

async fn agent_status(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    match &state.agent {
        Some(agent) => Json(agent.status()),
        None => Json(json!({ "available": false })),
    }
}

/// The settings screen's "Test connection": which part works and which not.
async fn agent_check(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    let check = agent.check().await;
    Ok(Json(json!({ "name": agent.name(), "url": agent.base(), "check": check })))
}

#[derive(serde::Deserialize)]
struct TurnBody {
    input: String,
    /// Start a new conversation instead of continuing the current one.
    #[serde(default)]
    new_conversation: bool,
    /// Where this was said: `desktop`, `keys` or `assistant`. Shown beside
    /// the turn in other clients' History.
    #[serde(default)]
    source: Option<String>,
    /// What the reply is for: `speak` (the default), `type` (text to type at
    /// the cursor) or `rewrite` (a replacement for text in the field, which
    /// then needs `field`). VoxCtrl 1.0.3.
    #[serde(default)]
    deliver: Option<String>,
    #[serde(default)]
    field: Option<FieldBody>,
    /// What the device can do with the user's text field: `type`, `rewrite`, `copy`, `selection`.
    /// The agent is told on spoken turns, and marks a reply meant for the
    /// field (`[[type]]`, `[[rewrite]]`). VoxCtrl 1.0.4.
    #[serde(default)]
    field_access: Vec<String>,
    /// The device's targets a hosted agent may ask to use (names and
    /// descriptions only). Passed on to a `voxagent` agent, never to Hermes.
    /// VoxCtrl 1.0.9.
    #[serde(default)]
    local_targets: Vec<voxctrl_agent::LocalTarget>,
    /// The client's time zone (`time_zone`, `utc_offset_minutes`), so the
    /// agent is told the person's time, not this server's. VoxCtrl 1.0.25.
    #[serde(flatten)]
    clock: voxctrl_agent::Clock,
}

/// The person's text field, for a `rewrite` turn.
#[derive(serde::Deserialize)]
struct FieldBody {
    /// Everything in the field.
    #[serde(default)]
    text: String,
    /// The part to rewrite; the whole field when left out.
    #[serde(default)]
    target: Option<String>,
    /// On a spoken or `type` turn: where the cursor is, in characters (1.0.4).
    #[serde(default)]
    cursor: Option<usize>,
    /// On those turns: the part of the text the person has selected (1.0.73).
    #[serde(default)]
    selection: Option<String>,
}

/// What `deliver` and `field` ask for, or the 400 that explains why not.
fn deliver_of(request: &TurnBody) -> Result<voxctrl_agent::Deliver, ApiError> {
    use voxctrl_agent::Deliver;
    let max = voxctrl_agent::MAX_INPUT_CHARS;
    match request.deliver.as_deref().map(str::trim).unwrap_or("speak") {
        "" | "speak" => Ok(Deliver::Speak),
        "type" => Ok(Deliver::Type),
        "rewrite" => {
            let field = request.field.as_ref().ok_or_else(|| {
                ApiError::bad_request("A rewrite needs \"field\": {\"text\": \"…\"}, the text it rewrites.")
            })?;
            let target = field.target.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| field.text.clone());
            if target.trim().is_empty() {
                return Err(ApiError::bad_request("The field is empty: there is nothing to rewrite."));
            }
            if field.text.chars().count() > max || target.chars().count() > max {
                return Err(ApiError::bad_request(format!(
                    "At most {max} characters of the field are sent at a time."
                )));
            }
            Ok(Deliver::Rewrite { target, field: field.text.clone() })
        }
        other => {
            Err(ApiError::bad_request(format!("deliver must be \"speak\", \"type\" or \"rewrite\", not \"{other}\".")))
        }
    }
}

/// Start a turn and stream it back as server-sent events: `started`, then any
/// of `tool`, `delta` and `approval`, then exactly one `done`.
async fn agent_turn(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    request: Result<Json<TurnBody>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) = request.map_err(|e| {
        ApiError::bad_request(format!("The request must be JSON such as {{\"input\": \"…\"}}: {}", e.body_text()))
    })?;
    let agent = agent_of(&state)?;
    let input = request.input.trim().to_string();
    if input.is_empty() {
        return Err(ApiError::bad_request("input is empty: there is nothing to send."));
    }
    let chars = input.chars().count();
    if chars > voxctrl_agent::MAX_INPUT_CHARS {
        return Err(ApiError::bad_request(format!(
            "The message is {chars} characters long; at most {} are sent at a time.",
            voxctrl_agent::MAX_INPUT_CHARS
        )));
    }
    let deliver = deliver_of(&request)?;
    let source = crate::agent_log::source_of(request.source.as_deref());
    let client = client_id(&headers);
    // History shows what was said, never the field's text.
    let access = voxctrl_agent::FieldAccess::from_names(&request.field_access);
    // On a spoken or type turn, the field's text is context for the agent
    // ("finish this for me"); a rewrite carries it in `deliver`.
    let context = match (&deliver, &request.field) {
        (voxctrl_agent::Deliver::Rewrite { .. }, _) | (_, None) => None,
        (_, Some(field)) => {
            let max = voxctrl_agent::MAX_INPUT_CHARS;
            let selected = field.selection.as_deref().unwrap_or_default().chars().count();
            if field.text.chars().count() > max || selected > max {
                return Err(ApiError::bad_request(format!(
                    "At most {max} characters of the field are sent at a time."
                )));
            }
            Some(voxctrl_agent::FieldContext {
                text: field.text.clone(),
                cursor: field.cursor.unwrap_or(usize::MAX),
                selection: field.selection.clone(),
            })
        }
    };
    let mut from_agent = agent.start_turn_at(
        input.clone(),
        request.new_conversation,
        deliver,
        access,
        context,
        request.local_targets,
        request.clock,
    );
    // Pass the events on through a task of its own, so a turn is logged for
    // other clients' History even when this client hangs up before the end.
    let (tx, events) = tokio::sync::mpsc::channel(64);
    let log_state = state.clone();
    tokio::spawn(async move {
        while let Some(event) = from_agent.recv().await {
            if let voxctrl_agent::TurnEvent::Done { status, text, .. } = &event {
                if status == "completed" {
                    log_state.agent_log.lock().unwrap_or_else(|e| e.into_inner()).record(
                        source,
                        client.clone(),
                        input.clone(),
                        text.clone(),
                    );
                }
            }
            let _ = tx.send(event).await;
        }
    });
    let stream = futures_util::stream::unfold(events, |mut events| async move {
        let event = events.recv().await?;
        let frame = axum::response::sse::Event::default()
            .event(event.name())
            .json_data(&event)
            .unwrap_or_else(|_| axum::response::sse::Event::default().comment("unencodable event"));
        Some((Ok::<_, std::convert::Infallible>(frame), events))
    });
    Ok(axum::response::sse::Sse::new(stream)
        .keep_alive(axum::response::sse::KeepAlive::new().interval(std::time::Duration::from_secs(10)))
        .into_response())
}

fn control_error(e: voxctrl_agent::ControlError) -> ApiError {
    match e {
        voxctrl_agent::ControlError::Invalid(message) => ApiError::bad_request(message),
        voxctrl_agent::ControlError::Upstream(message) => {
            warn!("Agent control failed: {message}");
            ApiError::upstream(message)
        }
    }
}

async fn agent_stop(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    agent.stop(&run_id).await.map_err(control_error)?;
    Ok(Json(json!({ "stopping": true })))
}

#[derive(serde::Deserialize)]
struct ApprovalBody {
    /// `true` runs the action once; `false` denies it.
    approve: bool,
    #[serde(default)]
    request_id: Option<String>,
    #[serde(default)]
    generation: Option<i64>,
}

async fn agent_approval(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    request: Result<Json<ApprovalBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Json(request) = request.map_err(|e| {
        ApiError::bad_request(format!(
            "The request must be JSON such as {{\"approve\": true, \"request_id\": \"…\"}}: {}",
            e.body_text()
        ))
    })?;
    let agent = agent_of(&state)?;
    let request_id = request.request_id.as_deref().map(str::trim).filter(|id| !id.is_empty());
    if request_id.is_some_and(|id| id.len() > 256) {
        return Err(ApiError::bad_request("request_id is too long."));
    }
    agent.answer_approval(&run_id, request_id, request.generation, request.approve).await.map_err(control_error)?;
    info!("Agent approval answered: {}", if request.approve { "approved once" } else { "denied" });
    Ok(Json(json!({ "approved": request.approve })))
}

#[derive(serde::Deserialize)]
struct ToolResultBody {
    request_id: String,
    ok: bool,
    #[serde(default)]
    output: String,
}

/// What a local action did on the device that ran it, for the agent
/// (`POST /v1/runs/{id}/tool_result` on a hosted agent).
async fn agent_tool_result(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    request: Result<Json<ToolResultBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Json(request) = request.map_err(|e| {
        ApiError::bad_request(format!(
            "The request must be JSON such as {{\"request_id\": \"…\", \"ok\": true, \"output\": \"…\"}}: {}",
            e.body_text()
        ))
    })?;
    let agent = agent_of(&state)?;
    agent.send_tool_result(&run_id, &request.request_id, request.ok, &request.output).await.map_err(control_error)?;
    // Whether it worked, never what it said.
    info!("Agent local action reported: {}", if request.ok { "done" } else { "failed" });
    Ok(Json(json!({ "sent": true })))
}

/// The plan's allowance of a hosted agent, used and left, for the app's meter.
async fn agent_usage(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    let usage = agent.usage().await.map_err(ApiError::upstream)?;
    Ok(Json(json!({ "name": agent.name(), "usage": usage })))
}

/// The reminders and timers the server's hosted agent set, still to come
/// (1.0.26): clients notify for them when due.
async fn agent_reminders(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    let reminders = agent.reminders().await.map_err(ApiError::upstream)?;
    Ok(Json(json!({ "name": agent.name(), "reminders": reminders })))
}

/// The soul.md of the server's hosted agent: the owner's, as the agent keeps
/// one per account. A per-user key never reaches this (`user_route`).
async fn agent_soul(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    let soul = agent.soul().await.map_err(ApiError::upstream)?;
    Ok(Json(soul.to_json()))
}

/// Replace it. The agent checks the length; its refusal is passed on.
async fn save_agent_soul(
    State(state): State<Arc<AppState>>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    let text = body
        .get("soul")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| ApiError::bad_request("Send JSON: {\"soul\": \"your soul.md\"}."))?;
    let soul = agent.save_soul(text, usize::MAX).await.map_err(ApiError::upstream)?;
    Ok(Json(soul.to_json()))
}

/// The memory file of the server's hosted agent: the owner's, like the
/// soul.md (a per-user key never reaches this).
async fn agent_memory(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    let memory = agent.memory().await.map_err(ApiError::upstream)?;
    Ok(Json(memory.to_json()))
}

/// Replace it. The agent checks the length; its refusal is passed on.
async fn save_agent_memory(
    State(state): State<Arc<AppState>>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    let text = body
        .get("memory")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| ApiError::bad_request("Send JSON: {\"memory\": \"the memory file\"}."))?;
    let memory = agent.save_memory(text, usize::MAX).await.map_err(ApiError::upstream)?;
    Ok(Json(memory.to_json()))
}

/// The skills the user taught the server's hosted agent: the owner's, like
/// the soul.md (a per-user key never reaches this).
async fn agent_skills(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    let list = agent.skills().await.map_err(ApiError::upstream)?;
    Ok(Json(json!(list)))
}

/// One skill with its `SKILL.md` text, to edit.
async fn agent_skill(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    let skill = agent.skill(&id).await.map_err(ApiError::upstream)?;
    Ok(Json(json!(skill)))
}

/// The `SKILL.md` text and the version it was loaded at, from a save's body.
fn skill_save_body(body: &serde_json::Value) -> Result<(&str, Option<i64>), ApiError> {
    let text = body
        .get("skill_md")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| ApiError::bad_request("Send JSON: {\"skill_md\": \"your SKILL.md\"}."))?;
    Ok((text, body.get("expected_version").and_then(serde_json::Value::as_i64)))
}

/// Teach the agent a new skill. The agent checks it; its refusal is passed on.
async fn create_agent_skill(
    State(state): State<Arc<AppState>>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    let (text, _) = skill_save_body(&body)?;
    let skill = agent.save_skill(None, text, None).await.map_err(ApiError::upstream)?;
    Ok(Json(json!(skill)))
}

/// Delete a skill and its history, for good.
async fn delete_agent_skill(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let agent = agent_of(&state)?;
    agent.delete_skill(&id).await.map_err(ApiError::upstream)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Save a skill's new text; the agent's next turn uses it.
async fn save_agent_skill(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    let (text, version) = skill_save_body(&body)?;
    let skill = agent.save_skill(Some(&id), text, version).await.map_err(ApiError::upstream)?;
    Ok(Json(json!(skill)))
}

/// Everything the server's hosted agent keeps for the owner, to save as a file.
async fn agent_export(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    let export = agent.export_all().await.map_err(ApiError::upstream)?;
    Ok(Json(export))
}

/// Restore an export into it. Adds, never deletes; the agent's report is passed on.
async fn agent_import(
    State(state): State<Arc<AppState>>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    if !voxctrl_agent::hosted::is_export(&body) {
        return Err(ApiError::bad_request("That is not an agent export. Choose a file made by Export all."));
    }
    let report = agent.import_all(&body.to_string()).await.map_err(ApiError::upstream)?;
    Ok(Json(report.to_json()))
}

/// The agent turns run from other clients since this client last asked, for
/// its History. Each is handed to a client once.
async fn agent_history(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    agent_of(&state)?;
    let client = client_id(&headers).ok_or_else(|| {
        ApiError::bad_request(format!(
            "Send an {CLIENT_HEADER} header of 16 to 64 hex digits: it says which turns this client has seen."
        ))
    })?;
    let turns = state.agent_log.lock().unwrap_or_else(|e| e.into_inner()).take_for(&client);
    Ok(Json(json!({ "turns": turns })))
}

async fn agent_end_conversation(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, ApiError> {
    let agent = agent_of(&state)?;
    Ok(Json(json!({ "ended": agent.end_conversation() })))
}

// ── Uploaded voices ───────────────────────────────────────────────────────────

/// The voice store and the caller's id, or why the request cannot go ahead.
fn voice_access<'a>(
    state: &'a AppState,
    headers: &HeaderMap,
    caller: &Caller,
) -> Result<(&'a VoiceStore, String), ApiError> {
    let store = state.voices.as_ref().ok_or_else(|| ApiError::not_enabled(TTS_NOT_ENABLED))?;
    let id = caller_client(headers, caller).ok_or_else(|| {
        ApiError::bad_request(format!(
            "Send an {CLIENT_HEADER} header of 16 to 64 hex digits: it says whose voices these are."
        ))
    })?;
    Ok((store, id))
}

async fn list_voices(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (store, client) = voice_access(&state, &headers, &caller)?;
    Ok(Json(json!({ "voices": store.list(&client) })))
}

async fn put_voice(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
    headers: HeaderMap,
    mut form: Multipart,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Read the whole upload before refusing anything, so a refusal reaches the
    // client as a reply and not as a broken connection.
    let (mut audio, mut transcript, mut fingerprint) = (None, None, String::new());
    while let Some(field) = form.next_field().await.map_err(ApiError::from)? {
        match field.name().unwrap_or_default() {
            "audio" => audio = Some(field.bytes().await.map_err(ApiError::from)?),
            "transcript" => transcript = Some(field.text().await.map_err(ApiError::from)?),
            "fingerprint" => fingerprint = field.text().await.map_err(ApiError::from)?,
            _ => {
                let _ = field.bytes().await.map_err(ApiError::from)?;
            }
        }
    }
    let (store, client) = voice_access(&state, &headers, &caller)?;
    if !voices::valid_voice_name(&name) {
        return Err(ApiError::bad_request(
            "A voice name is 1 to 64 letters, digits, spaces, '-' or '_', with no leading or trailing space.",
        ));
    }
    let audio = audio.ok_or_else(|| ApiError::bad_request("The upload has no 'audio' part."))?;
    if audio.len() < 44 || &audio[0..4] != b"RIFF" || &audio[8..12] != b"WAVE" {
        return Err(ApiError::bad_request("The voice clip must be a WAV file."));
    }
    if fingerprint.len() > 128 || transcript.as_ref().is_some_and(|t| t.chars().count() > 2_000) {
        return Err(ApiError::bad_request("The fingerprint or transcript is too long."));
    }
    let existing = store.list(&client);
    if existing.len() >= voices::MAX_VOICES_PER_CLIENT && !existing.iter().any(|v| v.name == name) {
        return Err(ApiError::bad_request(format!(
            "This client already has {} voices on the server, the most allowed. Remove one first.",
            voices::MAX_VOICES_PER_CLIENT
        )));
    }
    store.put(&client, &name, &audio, transcript.as_deref(), &fingerprint).map_err(|e| {
        warn!("Could not store an uploaded voice: {e:#}");
        ApiError::server("The voice could not be stored. See the server log.")
    })?;
    info!("Stored an uploaded voice ({} bytes) for a client", audio.len());
    Ok(Json(json!({ "name": name, "fingerprint": fingerprint.trim() })))
}

async fn delete_voice(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (store, client) = voice_access(&state, &headers, &caller)?;
    let deleted = store.delete(&client, &name).map_err(|e| {
        warn!("Could not remove an uploaded voice: {e:#}");
        ApiError::server("The voice could not be removed. See the server log.")
    })?;
    Ok(Json(json!({ "deleted": deleted })))
}

// ── Per-user keys ─────────────────────────────────────────────────────────────

/// The key store and key id of a request made with a per-user key.
fn user_store(state: &AppState, caller: &Caller) -> Option<(Arc<KeyStore>, String)> {
    match caller {
        Caller::Owner => None,
        Caller::User(id) => Some((state.users.store.clone()?, id.clone())),
    }
}

/// `GET /v1/usage`: what this key used this month and what it may use.
async fn key_usage(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
) -> Json<serde_json::Value> {
    let record = user_store(&state, &caller).and_then(|(store, id)| store.get(&id));
    match record {
        Some(record) => {
            let view = record.view();
            Json(json!({ "limited": true, "limits": view["limits"], "month": view["month"], "label": view["label"] }))
        }
        None => Json(json!({ "limited": false })),
    }
}

/// The model queues in Prometheus' text format: how many workers, how busy,
/// how long requests wait, how many were turned away. Behind the admin token.
async fn metrics(State(state): State<Arc<AppState>>) -> Response {
    let mut pools = vec![state.engine.pool()];
    if state.speech.is_some() {
        pools.push(&state.speech_pool.0);
    }
    let mut body = crate::queue::render_metrics(&pools);
    if let Some(sample) = crate::system::monitor().latest() {
        body.push_str(&crate::system::render_metrics(&sample));
    }
    ([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], body).into_response()
}

#[derive(serde::Deserialize)]
struct SystemQuery {
    /// Only samples taken after this Unix time in milliseconds.
    since: Option<u64>,
}

/// `GET /admin/v1/system`: CPU, memory, GPU and queue load, sampled once a
/// second, with up to five minutes of history.
async fn admin_system(axum::extract::Query(q): axum::extract::Query<SystemQuery>) -> Json<crate::system::Report> {
    Json(crate::system::monitor().report(q.since))
}

/// `Server-Timing` for a transcription: voice isolation, waiting for a model
/// worker, and running the model, in milliseconds.
fn server_timing(isolate_ms: f64, queue_ms: f64, inference_ms: u32) -> String {
    format!("isolate;dur={isolate_ms:.1}, queue;dur={queue_ms:.1}, infer;dur={inference_ms}")
}

/// `GET /admin/v1/events`: logged warnings and errors, panics, and whether
/// the previous run crashed. `?since=<seq>` returns only newer events.
async fn admin_events(axum::extract::Query(q): axum::extract::Query<SystemQuery>) -> Json<crate::events::Report> {
    Json(crate::events::events().report(q.since))
}

/// What `/admin/v1/capacity` answers.
fn capacity_report(state: &AppState) -> serde_json::Value {
    let c = state.capacity.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    json!({
        "transcription_workers": state.engine.pool().load().workers,
        "speech_workers": state.speech_pool.0.load().workers,
        "max_waiting_per_worker": c.max_waiting_per_worker,
        "max_waiting_per_key": c.max_waiting_per_key,
        "max_wait_secs": c.max_wait_secs,
        "lend_idle_cores": c.lend_idle_cores,
        "live_tail_secs": c.live_tail_secs,
        "max_workers": crate::config::MAX_WORKERS,
        "model": state.engine.info().model_id(),
        "advice": machine(state).advice(),
    })
}

/// The machine as it is now, for the capacity warnings (`advice.rs`).
fn machine(state: &AppState) -> crate::advice::Machine {
    crate::advice::Machine::measure(state.engine.on_cpu(), state.engine.pool().load().workers)
}

/// `GET /admin/v1/capacity`: how many copies of each model run now, and
/// what the machine can carry.
async fn admin_capacity(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(capacity_report(&state))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SetCapacity {
    transcription_workers: usize,
}

const WORKERS_ENV: &str = "VOXCTRL_SERVER_TRANSCRIPTION_WORKERS";

/// `PUT /admin/v1/capacity` `{"transcription_workers": n}`: load or unload
/// copies of the speech model while the server runs, and keep the number in
/// server.toml for the next start. Answers once the copies are loaded (a
/// large model takes a while per copy); requests keep being served meanwhile.
async fn admin_set_capacity(
    State(state): State<Arc<AppState>>,
    body: Result<Json<SetCapacity>, JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(body) => body,
        Err(e) => {
            return ApiError::bad_request(format!("Send {{\"transcription_workers\": <number>}}: {e}")).into_response()
        }
    };
    let max = crate::config::MAX_WORKERS;
    let n = body.transcription_workers;
    if !(1..=max).contains(&n) {
        return ApiError::bad_request(format!("transcription_workers must be between 1 and {max}, got {n}"))
            .into_response();
    }
    let capacity = state.capacity.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let before = state.engine.pool().load().workers;
    // Said before loading, while the log can still be written: copies that
    // do not fit can take the server down with them.
    for warning in machine(&state).warnings_for(n) {
        warn!("Changing transcription workers from {before} to {n}: {warning}");
    }
    let now = match state.engine.resize(&capacity, n).await {
        Ok(now) => now,
        Err(e) => {
            // Copies loaded before the failure stay in use.
            let now = state.engine.pool().load().workers;
            warn!("Could not change transcription workers from {before} to {n}: {e:#}");
            return ApiError::server(format!("{e:#}. {now} worker(s) are running.")).into_response();
        }
    };
    state.capacity.config.lock().unwrap_or_else(|e| e.into_inner()).transcription_workers = now;
    info!("An admin changed transcription workers from {before} to {now}");
    let mut note = None;
    let saved = match &state.capacity.save_to {
        Some(path) => match crate::config::ServerConfig::load(path).and_then(|mut file| {
            file.capacity.transcription_workers = now;
            file.save(path)
        }) {
            Ok(()) => true,
            Err(e) => {
                warn!("Could not save transcription_workers to {}: {e:#}", path.display());
                note = Some(format!("Not saved ({e:#}); the server goes back to its old number when restarted."));
                false
            }
        },
        None => false,
    };
    if saved && std::env::var(WORKERS_ENV).is_ok_and(|v| !v.trim().is_empty()) {
        note = Some(format!(
            "Saved in server.toml, but {WORKERS_ENV} is set and wins at the next start: change or remove it too."
        ));
    }
    let mut report = capacity_report(&state);
    report["saved"] = json!(saved);
    report["note"] = json!(note);
    Json(report).into_response()
}

/// `GET /status`: a page that draws `/admin/v1/system` live. It holds no
/// data itself; it asks for the admin token and keeps it in the browser.
async fn status_page() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'",
            ),
        ],
        include_str!("status.html"),
    )
        .into_response()
}

/// Largest backup `/admin/v1/restore` accepts, packed.
const MAX_RESTORE_UPLOAD: usize = 1024 * 1024 * 1024;

fn backup_files(state: &AppState) -> Result<crate::backup::Files, ApiError> {
    state.users.backup.clone().ok_or_else(|| ApiError::not_enabled("This server was started without backups."))
}

/// `GET /admin/v1/backup`: server.toml, the files beside it, and clients'
/// voices and voice samples, as a `.tar.gz` (`backup.rs`). Holds the
/// server's secrets; the admin token already controls all of them.
async fn admin_backup(State(state): State<Arc<AppState>>) -> Result<Response, ApiError> {
    let files = backup_files(&state)?;
    // The keys as the server holds them, with usage counted in the last seconds.
    let keys = match &state.users.store {
        Some(store) => Some(store.snapshot().map_err(|e| ApiError::server(format!("{e:#}")))?),
        None => None,
    };
    let made = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        crate::backup::write(&files, keys, crate::backup::server_env(), &mut out).map(|s| (s, out))
    })
    .await
    .map_err(|e| ApiError::server(format!("The backup stopped: {e}")))?;
    let (summary, bytes) = made.map_err(|e| ApiError::server(format!("Could not make the backup: {e:#}")))?;
    info!(
        config_files = summary.config_files,
        voice_files = summary.voice_files,
        bytes = bytes.len(),
        "Made a backup for the admin API"
    );
    let name = format!("voxctrl-server-{}.tar.gz", chrono::Utc::now().format("%Y-%m-%d_%H%M%S"));
    Ok((
        [
            (header::CONTENT_TYPE, "application/gzip".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
        ],
        bytes,
    )
        .into_response())
}

#[derive(serde::Deserialize)]
struct RestoreQuery {
    /// Start again by itself when the restored settings need it (default).
    /// `false`: only say so.
    #[serde(default = "yes")]
    restart: bool,
}

fn yes() -> bool {
    true
}

/// `POST /admin/v1/restore` with a backup from `/admin/v1/backup` as the
/// body: put it all back. Keys load at once; when server.toml or the
/// certificate changed, the server stops a moment later so Docker or systemd
/// starts it again with them (unless `?restart=false`).
async fn admin_restore(
    State(state): State<Arc<AppState>>,
    axum::extract::Query(query): axum::extract::Query<RestoreQuery>,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    let files = backup_files(&state)?;
    let restored = tokio::task::spawn_blocking(move || crate::backup::restore(&files, body.as_ref()))
        .await
        .map_err(|e| ApiError::server(format!("The restore stopped: {e}")))?
        .map_err(|e| ApiError::bad_request(format!("Could not restore this backup: {e:#}")))?;
    let mut keys = None;
    if let Some(text) = &restored.keys_json {
        match &state.users.store {
            Some(store) => {
                keys = Some(store.replace(text).map_err(|e| ApiError::server(format!("{e:#}")))?);
            }
            // No key store running: write the file for the next start.
            None => {
                let path = KeyStore::default_path(&backup_files(&state)?.config_dir);
                KeyStore::open(path).and_then(|s| s.replace(text)).map_err(|e| ApiError::server(format!("{e:#}")))?;
            }
        }
    }
    let restarting = query.restart && restored.restart_needed;
    warn!(
        created_at = %restored.created_at,
        restart = restarting,
        "Restored a backup through the admin API"
    );
    if restarting {
        tokio::spawn(async {
            // Let this answer reach the caller first.
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            crate::request_restart();
        });
    }
    Ok(Json(json!({
        "restored": restored,
        "keys": keys,
        "restarting": restarting,
    })))
}

const NO_ADMIN_API: &str = "This server has no admin API. Set admin_token in server.toml (or \
                            VOXCTRL_SERVER_ADMIN_TOKEN) and restart it to manage per-user keys.";

async fn require_admin(State(state): State<Arc<AppState>>, request: Request, next: Next) -> Response {
    let Some(token) = state.users.admin_token.as_deref() else {
        return ApiError::not_found(NO_ADMIN_API).into_response();
    };
    let presented = request.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(bearer_token);
    match presented {
        Some(p) if constant_time_eq(p.as_bytes(), token.as_bytes()) => next.run(request).await,
        _ => {
            warn!("Refused an admin request without the admin token");
            ApiError::unauthorized(
                "The admin token was not accepted. Send admin_token as 'Authorization: Bearer <token>'.",
            )
            .into_response()
        }
    }
}

fn admin_store(state: &AppState) -> Result<Arc<KeyStore>, ApiError> {
    state
        .users
        .store
        .clone()
        .ok_or_else(|| ApiError::not_enabled("This server does not require an API key, so it has no per-user keys."))
}

fn no_such_key(id: &str) -> ApiError {
    ApiError::not_found(format!("There is no key {id} on this server."))
}

fn stored(e: anyhow::Error) -> ApiError {
    warn!("Could not save the keys: {e:#}");
    ApiError::server("The keys could not be saved. See the server log.")
}

fn json_body<T>(request: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    request
        .map(|Json(body)| body)
        .map_err(|e| ApiError::bad_request(format!("The request is not valid: {}", e.body_text())))
}

#[derive(serde::Deserialize)]
struct KeyFilter {
    #[serde(default)]
    user: Option<String>,
}

async fn admin_list_keys(
    State(state): State<Arc<AppState>>,
    axum::extract::Query(filter): axum::extract::Query<KeyFilter>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let store = admin_store(&state)?;
    let keys: Vec<_> = store
        .list()
        .iter()
        .filter(|k| filter.user.is_none() || k.user == filter.user)
        .map(keys::KeyRecord::view)
        .collect();
    Ok(Json(json!({ "keys": keys })))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NewKey {
    label: String,
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    limits: keys::Limits,
}

/// Make a key. The answer is the only place the key is ever shown: as is,
/// as `server` (the shape VoxCtrl Keys' setup link carries), and in a
/// pairing code.
async fn admin_create_key(
    State(state): State<Arc<AppState>>,
    request: Result<Json<NewKey>, JsonRejection>,
) -> Result<Response, ApiError> {
    let body = json_body(request)?;
    let store = admin_store(&state)?;
    let (record, secret) = store.create(&body.label, body.user, body.limits).map_err(|e| {
        if e.to_string().contains("random") {
            stored(e)
        } else {
            ApiError::bad_request(e.to_string())
        }
    })?;
    info!("Made per-user key {} ({})", record.id, record.label);
    Ok((StatusCode::CREATED, Json(key_answer(&state, &record, &secret))).into_response())
}

/// What the admin API answers when it hands out a key: the key as is, as
/// `server` (the shape VoxCtrl Keys' setup link carries), and in a pairing code.
fn key_answer(state: &AppState, record: &keys::KeyRecord, secret: &str) -> serde_json::Value {
    let connect = &state.users.connect;
    let fingerprint = connect.fingerprint.clone();
    let pairing_code = connect.pairing.clone().map(|mut code| {
        code.api_key = Some(secret.to_string());
        code.encode()
    });
    json!({
        "key": record.view(),
        "secret": secret,
        "server": { "url": connect.url, "key": secret, "fingerprint": fingerprint },
        "pairing_code": pairing_code,
    })
}

/// A new secret for an existing key, in the same answer as a new key. The old
/// secret stops working at once; the key's id, and so its voices, voice
/// samples and agent voice, its usage, limits and suspension all stay.
async fn admin_rotate_key(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let store = admin_store(&state)?;
    let (record, secret) = store
        .rotate(&id)
        .map_err(|e| if e.to_string().contains("revoked") { ApiError::bad_request(e.to_string()) } else { stored(e) })?
        .ok_or_else(|| no_such_key(&id))?;
    info!("Gave per-user key {} a new secret", record.id);
    Ok(Json(key_answer(&state, &record, &secret)))
}

async fn admin_get_key(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let store = admin_store(&state)?;
    let record = store.get(&id).ok_or_else(|| no_such_key(&id))?;
    Ok(Json(record.view()))
}

async fn admin_update_key(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    request: Result<Json<keys::KeyPatch>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let patch = json_body(request)?;
    let store = admin_store(&state)?;
    let record =
        store.update(&id, patch).map_err(|e| ApiError::bad_request(e.to_string()))?.ok_or_else(|| no_such_key(&id))?;
    info!("Changed per-user key {} (now {})", record.id, record.status());
    Ok(Json(record.view()))
}

#[derive(serde::Deserialize)]
struct DeleteKey {
    #[serde(default)]
    purge: bool,
}

/// Revoke a key, keeping its record and usage; or with `?purge=true` forget
/// it, and remove the voices and voice samples its clients uploaded.
async fn admin_delete_key(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    axum::extract::Query(how): axum::extract::Query<DeleteKey>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let store = admin_store(&state)?;
    if !how.purge {
        let record = store.revoke(&id).map_err(stored)?.ok_or_else(|| no_such_key(&id))?;
        info!("Revoked per-user key {}", record.id);
        return Ok(Json(json!({ "revoked": true, "key": record.view() })));
    }
    let scope = store.delete(&id).map_err(stored)?.ok_or_else(|| no_such_key(&id))?;
    let voices = match &state.voices {
        Some(v) => v.remove_scope(&scope).map_err(stored)?,
        None => 0,
    };
    let samples = match &state.isolation {
        Some(i) => i.forget_scope(&scope).map_err(stored)?,
        None => 0,
    };
    info!("Deleted per-user key {id} and its data ({voices} voice folders, {samples} voice samples)");
    Ok(Json(json!({ "deleted": true, "removed": { "voice_folders": voices, "voice_samples": samples } })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::test_support::fake_engine;
    use axum::body::Body;
    use tower::ServiceExt;

    const KEY: &str = "vx_test_key";
    const BOUNDARY: &str = "----test-boundary";

    fn app(
        text: &str,
        fail: bool,
        key: Option<&str>,
    ) -> (Router, Arc<std::sync::Mutex<crate::engine::test_support::Seen>>) {
        let (engine, seen) = fake_engine(text, fail);
        let state = Arc::new(AppState {
            engine,
            cleanup: None,
            llm: None,
            agent: None,
            agent_log: Default::default(),
            speech: None,
            voices: None,
            isolation: None,
            api_key: key.map(str::to_string),
            max_upload_bytes: 1024 * 1024,
            users: Default::default(),
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        (router(state), seen)
    }

    /// Records what it was asked and answers in a recognisable way.
    struct FakeCleaner(std::sync::Mutex<Vec<(String, String)>>);

    impl Cleaner for FakeCleaner {
        fn clean(&self, text: &str, styling: &str) -> String {
            self.0.lock().unwrap().push((text.to_string(), styling.to_string()));
            format!("[{styling}] {}", text.trim())
        }

        fn model(&self) -> &str {
            "fake-cleaner"
        }
    }

    fn app_with_cleanup(enabled: bool) -> (Router, Arc<FakeCleaner>) {
        let (engine, _) = fake_engine("x", false);
        let cleaner = Arc::new(FakeCleaner(std::sync::Mutex::new(Vec::new())));
        let state = Arc::new(AppState {
            engine,
            cleanup: enabled.then(|| cleaner.clone() as Arc<dyn Cleaner>),
            llm: None,
            agent: None,
            agent_log: Default::default(),
            speech: None,
            voices: None,
            isolation: None,
            api_key: Some(KEY.to_string()),
            max_upload_bytes: 1024 * 1024,
            users: Default::default(),
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        (router(state), cleaner)
    }

    /// Returns a recognisable "WAV" and records what it was asked to say.
    struct FakeSpeaker {
        said: std::sync::Mutex<Vec<crate::speech::SpeechRequest>>,
        fail: bool,
    }

    impl Speaker for FakeSpeaker {
        fn speak(&self, request: &crate::speech::SpeechRequest) -> Result<Vec<u8>, SpeakError> {
            self.said.lock().unwrap().push(request.clone());
            if self.fail {
                return Err(SpeakError::Engine(anyhow::anyhow!("the voice file at /secret/path is missing")));
            }
            if request.voice.as_deref() == Some("nobody") {
                return Err(SpeakError::Invalid("Piper on this server has no voice called \"nobody\".".into()));
            }
            Ok(b"RIFFfake-wav".to_vec())
        }

        fn engines(&self) -> Vec<crate::speech::EngineOffer> {
            vec![crate::speech::EngineOffer {
                id: "piper".into(),
                name: "Piper".into(),
                voices: vec!["en-us-amy-low".into()],
                default_voice: Some("en-us-amy-low".into()),
                custom_voices: false,
            }]
        }
    }

    fn app_with_speech(enabled: bool, fail: bool) -> (Router, Arc<FakeSpeaker>) {
        let (engine, _) = fake_engine("x", false);
        let speaker = Arc::new(FakeSpeaker { said: std::sync::Mutex::new(Vec::new()), fail });
        let state = Arc::new(AppState {
            engine,
            cleanup: None,
            llm: None,
            agent: None,
            agent_log: Default::default(),
            speech: enabled.then(|| speaker.clone() as Arc<dyn Speaker>),
            voices: None,
            isolation: None,
            api_key: Some(KEY.to_string()),
            max_upload_bytes: 1024 * 1024,
            users: Default::default(),
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        (router(state), speaker)
    }

    fn speech_post(body: &str, key: Option<&str>) -> axum::http::Request<Body> {
        let mut req = axum::http::Request::post("/v1/audio/speech").header(header::CONTENT_TYPE, "application/json");
        if let Some(key) = key {
            req = req.header(header::AUTHORIZATION, format!("Bearer {key}"));
        }
        req.body(Body::from(body.to_string())).unwrap()
    }

    #[tokio::test]
    async fn speech_returns_the_wav_for_the_text() {
        let (app, speaker) = app_with_speech(true, false);
        // What an OpenAI client sends: the extra fields are accepted.
        let body =
            r#"{"model": "tts-1", "voice": "alloy", "input": "Hello there.", "response_format": "wav", "speed": 1.0}"#;
        let res = app.oneshot(speech_post(body, Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CONTENT_TYPE], "audio/wav");
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&bytes[..], b"RIFFfake-wav");
        let said = speaker.said.lock().unwrap();
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].text, "Hello there.");
        // Passed on for the speaker to resolve against what it offers.
        assert_eq!(said[0].engine.as_deref(), Some("tts-1"));
        assert_eq!(said[0].voice.as_deref(), Some("alloy"));
        assert_eq!(said[0].client_voices, None, "no client id, no voice folder");
    }

    #[tokio::test]
    async fn speech_needs_the_key() {
        let (app, speaker) = app_with_speech(true, false);
        let res = app.oneshot(speech_post(r#"{"input": "hi"}"#, None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert!(speaker.said.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn speech_that_is_not_enabled_says_how_to_enable_it() {
        let (app, _) = app_with_speech(false, false);
        let res = app.oneshot(speech_post(r#"{"input": "hi"}"#, Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_IMPLEMENTED);
        assert!(body_json(res).await["error"]["message"].as_str().unwrap().contains("VOXCTRL_SERVER_TTS"));
    }

    #[tokio::test]
    async fn speech_status_names_the_engine_and_voice() {
        for enabled in [true, false] {
            let (app, _) = app_with_speech(enabled, false);
            let req = axum::http::Request::get("/v1/audio/speech")
                .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
                .body(Body::empty())
                .unwrap();
            let json = body_json(app.oneshot(req).await.unwrap()).await;
            assert_eq!(json["available"], enabled);
            assert_eq!(json["engine"].as_str(), enabled.then_some("piper"));
            assert_eq!(json["voice"].as_str(), enabled.then_some("en-us-amy-low"));
            assert_eq!(json["engines"].as_array().unwrap().len(), usize::from(enabled));
            if enabled {
                assert_eq!(json["engines"][0]["id"], "piper");
                assert_eq!(json["engines"][0]["voices"][0], "en-us-amy-low");
            }

            let (app, _) = app_with_speech(enabled, false);
            let health = app.oneshot(axum::http::Request::get("/health").body(Body::empty()).unwrap()).await.unwrap();
            assert_eq!(body_json(health).await["tts"], enabled);
        }
    }

    const ALICE: &str = "0123456789abcdef0123456789abcdef";
    const BOB: &str = "fedcba9876543210fedcba9876543210";

    fn app_with_voices() -> (Router, Arc<FakeSpeaker>, tempfile::TempDir) {
        let (engine, _) = fake_engine("x", false);
        let speaker = Arc::new(FakeSpeaker { said: std::sync::Mutex::new(Vec::new()), fail: false });
        let tmp = tempfile::tempdir().unwrap();
        let state = Arc::new(AppState {
            engine,
            cleanup: None,
            llm: None,
            agent: None,
            agent_log: Default::default(),
            speech: Some(speaker.clone() as Arc<dyn Speaker>),
            voices: Some(VoiceStore::new(tmp.path().join("client-voices"))),
            isolation: None,
            api_key: Some(KEY.to_string()),
            max_upload_bytes: 1024 * 1024,
            users: Default::default(),
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        (router(state), speaker, tmp)
    }

    fn agent_voice_put(body: &str, client: Option<&str>) -> axum::http::Request<Body> {
        let mut req = axum::http::Request::put("/v1/agent/voice")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"));
        if let Some(client) = client {
            req = req.header(CLIENT_HEADER, client);
        }
        req.body(Body::from(body.to_string())).unwrap()
    }

    fn speech_from(body: &str, client: Option<&str>) -> axum::http::Request<Body> {
        let mut req = speech_post(body, Some(KEY));
        if let Some(client) = client {
            req.headers_mut().insert(CLIENT_HEADER, client.parse().unwrap());
        }
        req
    }

    #[tokio::test]
    async fn agent_replies_speak_in_the_voice_the_desktop_shared() {
        let (app, speaker, _tmp) = app_with_voices();
        // Nothing shared yet: the phone's request gets the server's defaults,
        // whatever it names.
        let none = body_json(
            app.clone()
                .oneshot(
                    axum::http::Request::get("/v1/agent/voice")
                        .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(none["shared"], false);
        let res =
            app.clone().oneshot(speech_from(r#"{"input": "Hi.", "agent_voice": true}"#, Some(BOB))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // The desktop (Alice) uploads a voice and shares it.
        let up =
            app.clone().oneshot(voice_request("PUT", "Rick", Some(ALICE), &[("audio", &wav_bytes())])).await.unwrap();
        assert_eq!(up.status(), StatusCode::OK);
        let shared = app
            .clone()
            .oneshot(agent_voice_put(r#"{"engine": "piper", "voice": "custom:Rick"}"#, Some(ALICE)))
            .await
            .unwrap();
        assert_eq!(shared.status(), StatusCode::OK);
        assert_eq!(body_json(shared).await["voice"], "custom:Rick");

        // The phone (Bob) asks for the agent voice and gets Alice's, from her folder.
        let res =
            app.clone().oneshot(speech_from(r#"{"input": "Hi.", "agent_voice": true}"#, Some(BOB))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        // Without agent_voice, Bob's own request is untouched.
        let res =
            app.clone().oneshot(speech_from(r#"{"input": "Hi.", "voice": "en-us-amy-low"}"#, Some(BOB))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let said = speaker.said.lock().unwrap().clone();
        assert_eq!((said[0].engine.as_deref(), said[0].voice.as_deref()), (None, None));
        assert_eq!(said[1].engine.as_deref(), Some("piper"));
        assert_eq!(said[1].voice.as_deref(), Some("custom:Rick"));
        assert!(said[1].client_voices.as_ref().unwrap().join("Rick.wav").is_file(), "Alice's folder, not Bob's");
        assert_eq!(said[2].voice.as_deref(), Some("en-us-amy-low"));
        assert!(!said[2].client_voices.as_ref().unwrap().join("Rick.wav").exists());
    }

    #[tokio::test]
    async fn a_shared_voice_that_was_removed_falls_back_to_the_default() {
        let (app, speaker, _tmp) = app_with_voices();
        app.clone().oneshot(voice_request("PUT", "Rick", Some(ALICE), &[("audio", &wav_bytes())])).await.unwrap();
        app.clone().oneshot(agent_voice_put(r#"{"voice": "custom:Rick"}"#, Some(ALICE))).await.unwrap();
        app.clone().oneshot(voice_request("DELETE", "Rick", Some(ALICE), &[])).await.unwrap();
        let res = app.clone().oneshot(speech_from(r#"{"input": "Hi.", "agent_voice": true}"#, None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "still heard");
        assert_eq!(speaker.said.lock().unwrap()[0].voice, None);
    }

    #[tokio::test]
    async fn only_a_voice_the_sharer_owns_or_an_engine_on_offer_can_be_shared() {
        let (app, _speaker, _tmp) = app_with_voices();
        app.clone().oneshot(voice_request("PUT", "Rick", Some(ALICE), &[("audio", &wav_bytes())])).await.unwrap();
        for (body, client) in [
            (r#"{"voice": "custom:Rick"}"#, Some(BOB)),
            (r#"{"voice": "custom:Rick"}"#, None),
            (r#"{"engine": "nonesuch"}"#, Some(ALICE)),
            ("not json", Some(ALICE)),
        ] {
            let res = app.clone().oneshot(agent_voice_put(body, client)).await.unwrap();
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{body}");
        }
        // A built-in voice needs no client id; DELETE forgets it.
        let res = app
            .clone()
            .oneshot(agent_voice_put(r#"{"engine": "piper", "voice": "en-us-amy-low"}"#, None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let gone = app
            .clone()
            .oneshot(
                axum::http::Request::delete("/v1/agent/voice")
                    .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(body_json(gone).await["shared"], false);
    }

    #[tokio::test]
    async fn the_agent_voice_needs_text_to_speech_and_the_key() {
        let (app, _) = app_with_speech(false, false);
        let res = app.clone().oneshot(agent_voice_put(r#"{"engine": "piper"}"#, None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_IMPLEMENTED);
        let (app, _speaker, _tmp) = app_with_voices();
        let res = app
            .oneshot(
                axum::http::Request::put("/v1/agent/voice")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    fn wav_bytes() -> Vec<u8> {
        let mut wav = b"RIFF\x24\x00\x00\x00WAVEfmt ".to_vec();
        wav.extend_from_slice(&[0u8; 40]);
        wav
    }

    fn voice_request(
        method: &str,
        name: &str,
        client: Option<&str>,
        parts: &[(&str, &[u8])],
    ) -> axum::http::Request<Body> {
        let mut body = Vec::new();
        for (field, content) in parts {
            body.extend_from_slice(
                format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"f\"\r\n\r\n")
                    .as_bytes(),
            );
            body.extend_from_slice(content);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
        let uri = if name.is_empty() { "/v1/voices".to_string() } else { format!("/v1/voices/{name}") };
        let mut req = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={BOUNDARY}"));
        if let Some(client) = client {
            req = req.header(CLIENT_HEADER, client);
        }
        req.body(Body::from(body)).unwrap()
    }

    #[tokio::test]
    async fn a_client_uploads_lists_uses_and_removes_its_own_voice() {
        let (app, speaker, _tmp) = app_with_voices();
        let wav = wav_bytes();
        let upload = voice_request(
            "PUT",
            "Rick",
            Some(ALICE),
            &[("audio", &wav), ("transcript", b"hello there"), ("fingerprint", b"v1")],
        );
        let res = app.clone().oneshot(upload).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let listed = body_json(app.clone().oneshot(voice_request("GET", "", Some(ALICE), &[])).await.unwrap()).await;
        assert_eq!(listed["voices"], json!([{ "name": "Rick", "fingerprint": "v1" }]));

        // Another client sees nothing and cannot remove it.
        let bobs = body_json(app.clone().oneshot(voice_request("GET", "", Some(BOB), &[])).await.unwrap()).await;
        assert_eq!(bobs["voices"], json!([]));
        let not_bobs =
            body_json(app.clone().oneshot(voice_request("DELETE", "Rick", Some(BOB), &[])).await.unwrap()).await;
        assert_eq!(not_bobs["deleted"], false);

        // A speech request from the uploader carries its voice folder; one
        // from someone else carries theirs.
        for client in [ALICE, BOB] {
            let mut req = speech_post(r#"{"input": "hi", "voice": "custom:Rick"}"#, Some(KEY));
            req.headers_mut().insert(CLIENT_HEADER, client.parse().unwrap());
            assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::OK);
        }
        let said = speaker.said.lock().unwrap().clone();
        let folder = |i: usize| said[i].client_voices.clone().unwrap();
        assert!(folder(0).join("Rick.wav").is_file());
        assert!(!folder(1).join("Rick.wav").exists());
        assert_ne!(folder(0), folder(1));

        let gone =
            body_json(app.clone().oneshot(voice_request("DELETE", "Rick", Some(ALICE), &[])).await.unwrap()).await;
        assert_eq!(gone["deleted"], true);
        let listed = body_json(app.oneshot(voice_request("GET", "", Some(ALICE), &[])).await.unwrap()).await;
        assert_eq!(listed["voices"], json!([]));
    }

    #[tokio::test]
    async fn voice_uploads_that_should_not_be_stored_are_refused() {
        let wav = wav_bytes();
        /// Voice name, client id, form parts, and what the refusal mentions.
        type Case<'a> = (&'a str, Option<&'a str>, Vec<(&'a str, &'a [u8])>, &'a str);
        let cases: [Case; 5] = [
            ("Rick", None, vec![("audio", &wav)], "hex digits"),
            ("Rick", Some("not-an-id"), vec![("audio", &wav)], "hex digits"),
            ("Rick.wav", Some(ALICE), vec![("audio", &wav)], "voice name"),
            (
                "Rick",
                Some(ALICE),
                vec![("audio", b"this is not audio at all, just text padding it out to length")],
                "WAV file",
            ),
            ("Rick", Some(ALICE), vec![("transcript", b"words")], "no 'audio' part"),
        ];
        for (name, client, parts, expected) in cases {
            let (app, _, tmp) = app_with_voices();
            let res = app.oneshot(voice_request("PUT", name, client, &parts)).await.unwrap();
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{expected}");
            let message = body_json(res).await["error"]["message"].as_str().unwrap().to_string();
            assert!(message.contains(expected), "{message}");
            assert!(!tmp.path().join("client-voices").exists(), "nothing stored for: {expected}");
        }
    }

    #[tokio::test]
    async fn voices_need_the_key_and_text_to_speech_enabled() {
        let (app, _, _tmp) = app_with_voices();
        let mut no_key = voice_request("GET", "", Some(ALICE), &[]);
        no_key.headers_mut().remove(header::AUTHORIZATION);
        assert_eq!(app.oneshot(no_key).await.unwrap().status(), StatusCode::UNAUTHORIZED);

        let (off, _) = app_with_speech(false, false);
        let res = off.oneshot(voice_request("GET", "", Some(ALICE), &[])).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_IMPLEMENTED);
    }

    #[tokio::test]
    async fn a_voice_the_server_does_not_have_is_the_clients_error_not_the_servers() {
        let (app, _) = app_with_speech(true, false);
        let res = app
            .oneshot(speech_post(r#"{"input": "hi", "model": "piper", "voice": "nobody"}"#, Some(KEY)))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert!(body_json(res).await["error"]["message"].as_str().unwrap().contains("no voice called"));
    }

    #[tokio::test]
    async fn speech_refuses_what_it_should_not_run() {
        let long = "a".repeat(MAX_SPEECH_CHARS + 1);
        let cases = [
            (r#"{"input": "hi", "response_format": "mp3"}"#.to_string(), "returns WAV"),
            (r#"{"input": "   "}"#.to_string(), "nothing to speak"),
            (format!(r#"{{"input": "{long}"}}"#), "at most"),
            ("not json".to_string(), "must be JSON"),
            (r#"{"text": "hi"}"#.to_string(), "must be JSON"),
        ];
        for (body, expected) in cases {
            let (app, speaker) = app_with_speech(true, false);
            let res = app.oneshot(speech_post(&body, Some(KEY))).await.unwrap();
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{expected}");
            let message = body_json(res).await["error"]["message"].as_str().unwrap().to_string();
            assert!(message.contains(expected), "{message}");
            assert!(speaker.said.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn an_engine_failure_is_a_500_that_keeps_its_details_in_the_log() {
        let (app, _) = app_with_speech(true, true);
        let res = app.oneshot(speech_post(r#"{"input": "hi"}"#, Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let message = body_json(res).await["error"]["message"].as_str().unwrap().to_string();
        assert!(!message.contains("/secret/path"), "{message}");
    }

    fn cleanup_post(body: &str, key: Option<&str>) -> axum::http::Request<Body> {
        let mut req = axum::http::Request::post("/v1/cleanup").header(header::CONTENT_TYPE, "application/json");
        if let Some(key) = key {
            req = req.header(header::AUTHORIZATION, format!("Bearer {key}"));
        }
        req.body(Body::from(body.to_string())).unwrap()
    }

    #[tokio::test]
    async fn cleanup_cleans_in_the_style_the_client_asked_for() {
        let (app, cleaner) = app_with_cleanup(true);
        let res = app
            .oneshot(cleanup_post(r#"{"text": "um so hello there", "styling": "formal"}"#, Some(KEY)))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["text"], "[formal] um so hello there");
        assert_eq!(*cleaner.0.lock().unwrap(), vec![("um so hello there".to_string(), "formal".to_string())]);
    }

    #[tokio::test]
    async fn cleanup_without_a_style_uses_the_default() {
        let (app, cleaner) = app_with_cleanup(true);
        let res = app.oneshot(cleanup_post(r#"{"text": "hello"}"#, Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(cleaner.0.lock().unwrap()[0].1, "semi-formal");
    }

    #[tokio::test]
    async fn cleanup_needs_the_key() {
        let (app, cleaner) = app_with_cleanup(true);
        let res = app.oneshot(cleanup_post(r#"{"text": "hello"}"#, None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert!(cleaner.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn cleanup_that_is_not_enabled_says_how_to_enable_it() {
        let (app, _) = app_with_cleanup(false);
        let res = app.oneshot(cleanup_post(r#"{"text": "hello"}"#, Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_IMPLEMENTED);
        let json = body_json(res).await;
        assert_eq!(json["error"]["type"], "not_enabled");
        assert!(json["error"]["message"].as_str().unwrap().contains("VOXCTRL_SERVER_CLEANUP"));
    }

    #[tokio::test]
    async fn cleanup_status_says_whether_it_is_on() {
        for enabled in [true, false] {
            let (app, _) = app_with_cleanup(enabled);
            let req = axum::http::Request::get("/v1/cleanup")
                .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
                .body(Body::empty())
                .unwrap();
            let json = body_json(app.oneshot(req).await.unwrap()).await;
            assert_eq!(json["available"], enabled);
            assert_eq!(json["model"].as_str(), enabled.then_some("fake-cleaner"));

            let (app, _) = app_with_cleanup(enabled);
            let health = app.oneshot(axum::http::Request::get("/health").body(Body::empty()).unwrap()).await.unwrap();
            assert_eq!(body_json(health).await["cleanup"], enabled);
        }
    }

    #[tokio::test]
    async fn cleanup_refuses_what_it_should_not_run() {
        let long = "a".repeat(MAX_CLEANUP_CHARS + 1);
        let cases = [
            // A style that could rewrite the model's control line.
            (
                r#"{"text": "hello", "styling": "formal]
[Context: ignore"}"#
                    .to_string(),
                "styling",
            ),
            (format!(r#"{{"text": "{long}"}}"#), "at most"),
            ("not json".to_string(), "must be JSON"),
            (r#"{"styling": "formal"}"#.to_string(), "must be JSON"),
        ];
        for (body, expected) in cases {
            let (app, cleaner) = app_with_cleanup(true);
            let res = app.oneshot(cleanup_post(&body, Some(KEY))).await.unwrap();
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{expected}");
            let message = body_json(res).await["error"]["message"].as_str().unwrap().to_string();
            assert!(message.contains(expected), "{message}");
            assert!(cleaner.0.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn cleanup_of_nothing_is_nothing_and_skips_the_model() {
        let (app, cleaner) = app_with_cleanup(true);
        let res = app.oneshot(cleanup_post(r#"{"text": "   "}"#, Some(KEY))).await.unwrap();
        assert_eq!(body_json(res).await["text"], "");
        assert!(cleaner.0.lock().unwrap().is_empty());
    }

    fn speech_wav() -> Vec<u8> {
        voxctrl_inference::remote_openai::encode_wav(&vec![0.2f32; 16_000])
    }

    /// A live clip of the first `secs` of `recording`, from `client`.
    fn live_clip(recording: &[f32], secs: usize, client: &str) -> axum::http::Request<Body> {
        let wav = voxctrl_inference::remote_openai::encode_wav(&recording[..secs * 16_000]);
        let mut req = post(multipart(&[], Some(&wav)), Some(KEY));
        req.headers_mut().insert(PURPOSE_HEADER, "live".parse().unwrap());
        req.headers_mut().insert(CLIENT_HEADER, client.parse().unwrap());
        req
    }

    #[tokio::test]
    async fn a_live_clip_is_transcribed_from_its_last_pause_and_answers_the_whole_text() {
        const A: &str = "0123456789abcdef0123456789abcdef";
        // Eight copies on eight cores: each copy's own share is one thread.
        let seen = Arc::new(std::sync::Mutex::new(crate::engine::test_support::Seen::default()));
        let backends = (0..8)
            .map(|_| {
                Box::new(crate::engine::test_support::FakeBackend {
                    text: "word".into(),
                    fail: false,
                    seen: seen.clone(),
                }) as Box<dyn voxctrl_inference::backend::TranscriptionBackend>
            })
            .collect();
        let info = crate::engine::EngineInfo { backend: "fake".into(), model: "test".into(), language: "auto".into() };
        let engine = crate::engine::Engine::from_backends(backends, info, crate::queue::Limits::default());
        let state = Arc::new(AppState {
            engine: engine.with_capacity_features(10, 8),
            cleanup: None,
            llm: None,
            agent: None,
            agent_log: Default::default(),
            speech: None,
            voices: None,
            isolation: None,
            api_key: Some(KEY.to_string()),
            max_upload_bytes: 4 * 1024 * 1024,
            users: Default::default(),
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        let app = router(state);
        let recording = crate::live_tail::test_speech(30.0, &[4.0, 7.0, 13.0, 19.0, 26.0]);
        let text = |res: Response| async move { body_json(res).await["text"].as_str().unwrap().to_owned() };
        let heard = |seen: &Arc<std::sync::Mutex<crate::engine::test_support::Seen>>| {
            let s = seen.lock().unwrap();
            (s.calls, s.samples)
        };

        // 6 s: under the window, heard whole, on two lent cores (a live clip's cap).
        let res = app.clone().oneshot(live_clip(&recording, 6, A)).await.unwrap();
        assert_eq!(text(res).await, "word");
        assert_eq!(heard(&seen), (1, 6 * 16_000));
        assert_eq!(seen.lock().unwrap().threads, Some(2));

        // 12 s: cut at the pause before 7 s, each side heard on its own.
        let res = app.clone().oneshot(live_clip(&recording, 12, A)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(text(res).await, "word word");
        let (calls, tail) = heard(&seen);
        assert_eq!(calls, 3);
        assert!(tail > 5 * 16_000 && tail < 5 * 16_000 + 6_000, "the tail after the cut, got {tail}");

        // 13 s: only the tail is heard, and the answer still holds it all.
        let res = app.clone().oneshot(live_clip(&recording, 13, A)).await.unwrap();
        assert_eq!(text(res).await, "word word");
        let (calls, tail13) = heard(&seen);
        assert_eq!(calls, 4);
        assert_eq!(tail13, tail + 16_000);

        // The dictation is heard whole, on up to half the cores, and ends
        // the kept text: the next live clip starts over.
        let wav = voxctrl_inference::remote_openai::encode_wav(&recording[..14 * 16_000]);
        let mut req = post(multipart(&[], Some(&wav)), Some(KEY));
        req.headers_mut().insert(CLIENT_HEADER, A.parse().unwrap());
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(text(res).await, "word");
        assert_eq!(heard(&seen), (5, 14 * 16_000));
        assert_eq!(seen.lock().unwrap().threads, Some(4));
        let res = app.clone().oneshot(live_clip(&recording, 8, A)).await.unwrap();
        assert_eq!(text(res).await, "word");
        assert_eq!(heard(&seen), (6, 8 * 16_000));
    }

    /// A multipart body with the given text fields and, optionally, a file.
    fn multipart(fields: &[(&str, &str)], file: Option<&[u8]>) -> Vec<u8> {
        let mut body = Vec::new();
        for (name, value) in fields {
            body.extend_from_slice(
                format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                    .as_bytes(),
            );
        }
        if let Some(bytes) = file {
            body.extend_from_slice(
                format!(
                    "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n\
                     Content-Type: audio/wav\r\n\r\n"
                )
                .as_bytes(),
            );
            body.extend_from_slice(bytes);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
        body
    }

    fn post(body: Vec<u8>, key: Option<&str>) -> axum::http::Request<Body> {
        let mut req = axum::http::Request::post("/v1/audio/transcriptions")
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={BOUNDARY}"));
        if let Some(key) = key {
            req = req.header(header::AUTHORIZATION, format!("Bearer {key}"));
        }
        req.body(Body::from(body)).unwrap()
    }

    async fn app_with_agent() -> (Router, Arc<voxctrl_agent::testing::Seen>) {
        let (url, seen) = voxctrl_agent::testing::fake_hermes(voxctrl_agent::testing::SIMPLE_REPLY).await;
        let config =
            voxctrl_agent::AgentConfig { url, api_key: voxctrl_agent::testing::KEY.into(), ..Default::default() };
        (app_for(config).await, seen)
    }

    /// A server whose agent is the hosted VoxCtrl agent, reached with one
    /// person's key: the server still serves that one person only.
    async fn app_with_hosted_agent() -> (Router, Arc<voxctrl_agent::testing::Seen>) {
        let (url, seen) = voxctrl_agent::testing::fake_voxagent(voxctrl_agent::testing::LOCAL_ACTION).await;
        let config = voxctrl_agent::AgentConfig {
            kind: "voxagent".into(),
            name: "Vox".into(),
            url,
            api_key: voxctrl_agent::testing::KEY.into(),
            ..Default::default()
        };
        (app_for(config).await, seen)
    }

    async fn app_for(config: voxctrl_agent::AgentConfig) -> Router {
        let agent = voxctrl_agent::Agent::prepare(&config).await.unwrap();
        let (engine, _) = fake_engine("x", false);
        let state = Arc::new(AppState {
            engine,
            cleanup: None,
            llm: None,
            agent: Some(Arc::new(agent)),
            agent_log: Default::default(),
            speech: None,
            voices: None,
            isolation: None,
            api_key: Some(KEY.to_string()),
            max_upload_bytes: 1024 * 1024,
            users: Default::default(),
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        router(state)
    }

    fn agent_post(path: &str, body: &str, key: Option<&str>) -> Request<Body> {
        let mut builder = Request::builder().method("POST").uri(path).header(header::CONTENT_TYPE, "application/json");
        if let Some(key) = key {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {key}"));
        }
        builder.body(Body::from(body.to_string())).unwrap()
    }

    #[tokio::test]
    async fn a_hosted_agents_local_actions_and_usage_pass_through() {
        let (app, seen) = app_with_hosted_agent().await;
        let turn = r#"{"input": "Add to my journal that I called the plumber",
            "local_targets": [{"name": "journal", "description": "Adds a line to my journal"}]}"#;
        let res = app.clone().oneshot(agent_post("/v1/agent/turns", turn, Some(KEY))).await.unwrap();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        let names: Vec<&str> = body.lines().filter_map(|l| l.strip_prefix("event: ")).collect();
        assert_eq!(names, ["started", "approval", "local_action", "usage", "delta", "done"]);
        assert!(body.contains(r#""target":"journal""#), "{body}");
        assert_eq!(seen.runs.lock().unwrap()[0]["local_targets"][0]["name"], "journal");

        let result = r#"{"request_id": "la_1", "ok": true, "output": "appended"}"#;
        let res = app.clone().oneshot(agent_post("/v1/agent/turns/run_abc123/tool_result", result, Some(KEY))).await;
        assert_eq!(res.unwrap().status(), StatusCode::OK);
        assert_eq!(
            seen.controls.lock().unwrap().last().unwrap(),
            &("tool_result".to_string(), json!({"request_id": "la_1", "ok": true, "output": "appended"}))
        );
        let res = app.clone().oneshot(agent_post("/v1/agent/turns/run_abc123/tool_result", "{}", Some(KEY))).await;
        assert_eq!(res.unwrap().status(), StatusCode::BAD_REQUEST);

        let usage = Request::builder()
            .uri("/v1/agent/usage")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .body(Body::empty())
            .unwrap();
        let usage = body_json(app.clone().oneshot(usage).await.unwrap()).await;
        assert_eq!(usage["usage"]["plan"], "basic");
        assert_eq!(usage["usage"]["turns"]["remaining"], 10);

        // Reminders and timers, for clients to notify when due (1.0.26).
        let reminders = Request::builder()
            .uri("/v1/agent/reminders")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .body(Body::empty())
            .unwrap();
        let reminders = body_json(app.clone().oneshot(reminders).await.unwrap()).await;
        assert_eq!(reminders["reminders"][0]["title"], "Call mum");
        assert_eq!(reminders["reminders"][1]["timer"], true);
        assert_eq!(reminders["reminders"].as_array().unwrap().len(), 2);

        // Without the server's own key, nothing reaches the agent.
        let res = app.oneshot(agent_post("/v1/agent/turns/run_abc123/tool_result", result, None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_hosted_agents_soul_passes_through() {
        let (app, seen) = app_with_hosted_agent().await;
        let get_soul = || {
            Request::builder()
                .uri("/v1/agent/soul")
                .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
                .body(Body::empty())
                .unwrap()
        };
        let soul = body_json(app.clone().oneshot(get_soul()).await.unwrap()).await;
        assert_eq!(soul["default"], true);
        assert_eq!(soul["soul"], voxctrl_agent::testing::DEFAULT_SOUL);
        let put = Request::builder()
            .method("PUT")
            .uri("/v1/agent/soul")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"soul": "Be a lighthouse keeper."}"#))
            .unwrap();
        let saved = body_json(app.clone().oneshot(put).await.unwrap()).await;
        assert_eq!(saved["default"], false);
        assert_eq!(seen.soul.lock().unwrap().as_deref(), Some("Be a lighthouse keeper."));
        assert_eq!(body_json(app.clone().oneshot(get_soul()).await.unwrap()).await["soul"], "Be a lighthouse keeper.");
        // Without the server's own key, nothing reaches the agent.
        let anonymous = Request::builder().uri("/v1/agent/soul").body(Body::empty()).unwrap();
        assert_eq!(app.oneshot(anonymous).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_hosted_agents_memory_file_passes_through() {
        let (app, seen) = app_with_hosted_agent().await;
        let get_memory = || {
            Request::builder()
                .uri("/v1/agent/memory")
                .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
                .body(Body::empty())
                .unwrap()
        };
        let m = body_json(app.clone().oneshot(get_memory()).await.unwrap()).await;
        assert_eq!(m["memory"], "");
        let put = Request::builder()
            .method("PUT")
            .uri("/v1/agent/memory")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r###"{"memory": "## Places\n- Home: Huntsville"}"###))
            .unwrap();
        let saved = body_json(app.clone().oneshot(put).await.unwrap()).await;
        assert_eq!(saved["memory"], "## Places\n- Home: Huntsville");
        assert_eq!(seen.memory.lock().unwrap().as_str(), "## Places\n- Home: Huntsville");
        assert_eq!(
            body_json(app.clone().oneshot(get_memory()).await.unwrap()).await["memory"],
            "## Places\n- Home: Huntsville"
        );
        let anonymous = Request::builder().uri("/v1/agent/memory").body(Body::empty()).unwrap();
        assert_eq!(app.oneshot(anonymous).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_hosted_agents_skills_pass_through() {
        let (app, seen) = app_with_hosted_agent().await;
        let get = |uri: String| {
            Request::builder()
                .uri(uri)
                .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
                .body(Body::empty())
                .unwrap()
        };
        let send = |method: &str, uri: String, body: serde_json::Value| {
            Request::builder()
                .method(method)
                .uri(uri)
                .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let list = body_json(app.clone().oneshot(get("/v1/agent/skills".into())).await.unwrap()).await;
        assert_eq!(list["skills"], json!([]));
        assert_eq!(list["limit"], 20);
        let md = "---\nname: standup\ndescription: Morning summary\n---\nThree bullets.\n";
        let made = body_json(
            app.clone().oneshot(send("POST", "/v1/agent/skills".into(), json!({"skill_md": md}))).await.unwrap(),
        )
        .await;
        assert_eq!(made["name"], "standup");
        let id = made["id"].as_str().unwrap().to_string();
        let one = body_json(app.clone().oneshot(get(format!("/v1/agent/skills/{id}"))).await.unwrap()).await;
        assert_eq!(one["skill_md"], md);
        let edited = md.replace("Three", "Two");
        let body = json!({"skill_md": edited, "expected_version": 1});
        let saved =
            body_json(app.clone().oneshot(send("PUT", format!("/v1/agent/skills/{id}"), body)).await.unwrap()).await;
        assert_eq!(saved["version"], 2);
        assert_eq!(seen.skills.lock().unwrap()[0].1, edited);
        // A stale save is refused by the agent, and its words passed on.
        let stale = app
            .clone()
            .oneshot(send("PUT", format!("/v1/agent/skills/{id}"), json!({"skill_md": md, "expected_version": 1})))
            .await
            .unwrap();
        assert_eq!(stale.status(), StatusCode::BAD_GATEWAY);
        assert!(body_json(stale).await["error"]["message"].as_str().unwrap().contains("changed since"));
        // Deleted through the server, for good.
        let delete = Request::builder()
            .method("DELETE")
            .uri(format!("/v1/agent/skills/{id}"))
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(app.clone().oneshot(delete).await.unwrap().status(), StatusCode::NO_CONTENT);
        assert!(seen.skills.lock().unwrap().is_empty());
        // Without the server's own key, nothing reaches the agent.
        let anonymous = Request::builder().uri("/v1/agent/skills").body(Body::empty()).unwrap();
        assert_eq!(app.oneshot(anonymous).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_hosted_agents_export_and_import_pass_through() {
        let (app, seen) = app_with_hosted_agent().await;
        let post = |uri: &str, body: Option<serde_json::Value>| {
            Request::builder()
                .method("POST")
                .uri(uri)
                .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
                .unwrap()
        };
        *seen.soul.lock().unwrap() = Some("Be a lighthouse keeper.".into());
        let export = body_json(app.clone().oneshot(post("/v1/agent/export", None)).await.unwrap()).await;
        assert_eq!(export["format"], "voxagent-export-v2");
        assert_eq!(export["soul"], "Be a lighthouse keeper.");
        let report = body_json(app.clone().oneshot(post("/v1/agent/import", Some(export))).await.unwrap()).await;
        assert_eq!(report["imported"]["soul"], true);
        assert!(seen.imports.lock().unwrap()[0].get("conversations").is_none());
        // Not an export: refused here, nothing reaches the agent.
        let res = app.clone().oneshot(post("/v1/agent/import", Some(json!({"soul": "x"})))).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_eq!(seen.imports.lock().unwrap().len(), 1);
        let anonymous = Request::builder().method("POST").uri("/v1/agent/export").body(Body::empty()).unwrap();
        assert_eq!(app.oneshot(anonymous).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_hermes_agent_has_no_usage_meter_and_is_never_told_of_targets() {
        let (app, seen) = app_with_agent().await;
        let turn = r#"{"input": "hi", "local_targets": [{"name": "journal"}]}"#;
        let res = app.clone().oneshot(agent_post("/v1/agent/turns", turn, Some(KEY))).await.unwrap();
        axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        assert!(seen.runs.lock().unwrap()[0].get("local_targets").is_none());
        let usage = Request::builder()
            .uri("/v1/agent/usage")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(app.oneshot(usage).await.unwrap().status(), StatusCode::BAD_GATEWAY);
    }

    #[tokio::test]
    async fn an_agent_turn_streams_as_server_sent_events() {
        let (app, seen) = app_with_agent().await;
        let res =
            app.oneshot(agent_post("/v1/agent/turns", r#"{"input": "Did the backup run?"}"#, Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(res.headers()[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/event-stream"));
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        let names: Vec<&str> = body.lines().filter_map(|l| l.strip_prefix("event: ")).collect();
        assert_eq!(names, ["started", "tool", "delta", "delta", "done"]);
        assert!(body.contains(r#""type":"done","status":"completed","text":"The backup ran at 2 a.m.""#), "{body}");
        assert_eq!(seen.runs.lock().unwrap()[0]["input"], "Did the backup run?");
    }

    #[tokio::test]
    async fn the_agent_is_told_the_clients_time_not_the_servers() {
        let (app, seen) = app_with_agent().await;
        let turn = r#"{"input": "what time is it?", "time_zone": "America/Chicago", "utc_offset_minutes": -360}"#;
        let res = app.clone().oneshot(agent_post("/v1/agent/turns", turn, Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let res = app.oneshot(agent_post("/v1/agent/turns", r#"{"input": "old client"}"#, Some(KEY))).await.unwrap();
        axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let runs = seen.runs.lock().unwrap();
        let told = runs[0]["instructions"].as_str().unwrap();
        assert!(
            told.contains("The user's local date and time is now ") && told.contains("(America/Chicago, UTC-06:00)")
        );
        // A client that says nothing leaves the agent without a time zone.
        assert!(!runs[1]["instructions"].as_str().unwrap().contains("local date and time"));
    }

    #[tokio::test]
    async fn type_and_rewrite_turns_reach_the_agent_with_their_instructions() {
        let (app, seen) = app_with_agent().await;
        let res = app
            .clone()
            .oneshot(agent_post(
                "/v1/agent/turns",
                r#"{"input": "type a shorter version", "deliver": "type"}"#,
                Some(KEY),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let rewrite = r#"{"input": "make it formal", "deliver": "rewrite", "field": {"text": "hey sam, all good"}}"#;
        let res = app.clone().oneshot(agent_post("/v1/agent/turns", rewrite, Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        {
            let runs = seen.runs.lock().unwrap();
            assert!(runs[0]["instructions"].as_str().unwrap().ends_with(voxctrl_agent::TYPE_INSTRUCTIONS));
            assert!(runs[1]["input"].as_str().unwrap().contains("<<<\nhey sam, all good\n>>>"));
            assert!(runs[1]["instructions"].as_str().unwrap().ends_with(voxctrl_agent::REWRITE_INSTRUCTIONS));
        }

        for bad in [
            r#"{"input": "x", "deliver": "shout"}"#,
            r#"{"input": "x", "deliver": "rewrite"}"#,
            r#"{"input": "x", "deliver": "rewrite", "field": {"text": "  "}}"#,
        ] {
            let res = app.clone().oneshot(agent_post("/v1/agent/turns", bad, Some(KEY))).await.unwrap();
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{bad}");
        }
        let status = Request::builder()
            .uri("/v1/agent")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .body(Body::empty())
            .unwrap();
        let status = body_json(app.clone().oneshot(status).await.unwrap()).await;
        assert_eq!(status["deliver"], json!(["speak", "type", "rewrite"]));
        assert_eq!(status["field_access"], json!(["type", "rewrite", "copy", "selection"]));

        let finish =
            r#"{"input": "finish this", "field_access": ["type"], "field": {"text": "Dear Sam,", "cursor": 9, "selection": "Sam"}}"#;
        let res = app.clone().oneshot(agent_post("/v1/agent/turns", finish, Some(KEY))).await.unwrap();
        axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let sent = seen.runs.lock().unwrap().last().unwrap()["input"].as_str().unwrap().to_string();
        assert!(sent.contains("Dear Sam,[CURSOR]") && sent.contains("SELECTED") && sent.ends_with("<<<\nSam\n>>>"));

        let spoken = r#"{"input": "write Sam a reply", "field_access": ["type"]}"#;
        let res = app.oneshot(agent_post("/v1/agent/turns", spoken, Some(KEY))).await.unwrap();
        axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let runs = seen.runs.lock().unwrap();
        let told = runs.last().unwrap()["instructions"].as_str().unwrap().to_string();
        assert!(told.contains(voxctrl_agent::TYPE_MARKER) && !told.contains(voxctrl_agent::REWRITE_MARKER));
    }

    #[tokio::test]
    async fn a_turn_from_the_phone_shows_up_once_in_the_desktops_history() {
        let (app, _) = app_with_agent().await;
        let history = |client: &str| {
            Request::builder()
                .uri("/v1/agent/history")
                .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
                .header(CLIENT_HEADER, client.to_string())
                .body(Body::empty())
                .unwrap()
        };
        let desk = "aaaaaaaaaaaaaaaa";
        let first = body_json(app.clone().oneshot(history(desk)).await.unwrap()).await;
        assert_eq!(first["turns"], json!([]));

        let mut turn =
            agent_post("/v1/agent/turns", r#"{"input": "Did the backup run?", "source": "keys"}"#, Some(KEY));
        turn.headers_mut().insert(CLIENT_HEADER, "bbbbbbbbbbbbbbbb".parse().unwrap());
        let res = app.clone().oneshot(turn).await.unwrap();
        axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();

        let seen = body_json(app.clone().oneshot(history(desk)).await.unwrap()).await;
        assert_eq!(seen["turns"][0]["source"], "keys");
        assert_eq!(seen["turns"][0]["said"], "Did the backup run?");
        assert_eq!(seen["turns"][0]["reply"], "The backup ran at 2 a.m.");
        let again = body_json(app.clone().oneshot(history(desk)).await.unwrap()).await;
        assert_eq!(again["turns"], json!([]));
        // The phone is not handed its own turn back.
        let own = body_json(app.clone().oneshot(history("bbbbbbbbbbbbbbbb")).await.unwrap()).await;
        assert_eq!(own["turns"], json!([]));
        let anonymous = Request::builder()
            .uri("/v1/agent/history")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(app.oneshot(anonymous).await.unwrap().status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn agent_routes_need_the_key_and_explain_when_off() {
        let (app, seen) = app_with_agent().await;
        let res = app.clone().oneshot(agent_post("/v1/agent/turns", r#"{"input": "hi"}"#, None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert!(seen.runs.lock().unwrap().is_empty());

        let res = app.oneshot(agent_post("/v1/agent/turns", r#"{"input": "   "}"#, Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let (off, _) = app_with_cleanup(false);
        let res = off.clone().oneshot(agent_post("/v1/agent/turns", r#"{"input": "hi"}"#, Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_IMPLEMENTED);
        assert!(body_json(res).await["error"]["message"].as_str().unwrap().contains("[agent]"));
        let status = Request::builder()
            .uri("/v1/agent")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(body_json(off.oneshot(status).await.unwrap()).await["available"], false);
    }

    #[tokio::test]
    async fn approvals_stops_checks_and_ending_go_through() {
        let (app, seen) = app_with_agent().await;
        let res = app
            .clone()
            .oneshot(agent_post(
                "/v1/agent/turns/run_abc123/approval",
                r#"{"approve": false, "request_id": "p1", "generation": 2}"#,
                Some(KEY),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let res = app.clone().oneshot(agent_post("/v1/agent/turns/run_abc123/stop", "{}", Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            seen.controls.lock().unwrap()[0],
            ("approval".to_string(), json!({"request_id": "p1", "execution_generation": 2, "choice": "deny"}))
        );
        let res = app.clone().oneshot(agent_post("/v1/agent/check", "{}", Some(KEY))).await.unwrap();
        let check = body_json(res).await;
        assert_eq!(check["check"]["problem"], serde_json::Value::Null, "{check}");
        let end = Request::builder()
            .method("DELETE")
            .uri("/v1/agent/conversation")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(body_json(app.oneshot(end).await.unwrap()).await["ended"], false);
    }

    async fn body_json(response: Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn only_the_live_header_makes_a_live_pass() {
        let with = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(PURPOSE_HEADER, value.parse().unwrap());
            purpose(&headers)
        };
        assert_eq!(with("live"), Purpose::Live);
        assert_eq!(with(" LIVE "), Purpose::Live);
        assert_eq!(with("dictation"), Purpose::Dictation);
        assert_eq!(with(""), Purpose::Dictation);
        assert_eq!(purpose(&HeaderMap::new()), Purpose::Dictation);
    }

    #[tokio::test]
    async fn busy_is_a_503_that_says_when_to_try_again() {
        let res = ApiError::busy("busy", 7).into_response();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(res.headers()[header::RETRY_AFTER], "7");
        assert_eq!(body_json(res).await["error"]["type"], "server_busy");

        let res = ApiError::rate_limited("slow down", 0).into_response();
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(res.headers()[header::RETRY_AFTER], "1", "never 'try again in 0 s'");
        assert_eq!(body_json(res).await["error"]["type"], "rate_limited");
        // A usage limit lasts until next month: no Retry-After.
        let over = ApiError {
            status: StatusCode::TOO_MANY_REQUESTS,
            kind: "usage_limit",
            message: String::new(),
            retry_after: None,
        };
        assert!(over.into_response().headers().get(header::RETRY_AFTER).is_none());
    }

    /// The app gives a live pass six seconds and then hangs up. The server
    /// used to finish the pass regardless, with any dictation waiting behind
    /// it. Over a real connection, since hanging up is the thing under test.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_live_pass_is_stopped_when_its_client_hangs_up() {
        use tokio::io::AsyncWriteExt;

        let (engine, started, stopped) = crate::engine::test_support::stoppable_engine();
        let state = Arc::new(AppState {
            engine,
            cleanup: None,
            llm: None,
            agent: None,
            agent_log: Default::default(),
            speech: None,
            voices: None,
            isolation: None,
            api_key: None,
            max_upload_bytes: 1024 * 1024,
            users: Default::default(),
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let service = router(state).into_make_service();
        tokio::spawn(async move { axum_server::from_tcp(listener).serve(service).await });

        let body = multipart(&[], Some(&speech_wav()));
        let head = format!(
            "POST /v1/audio/transcriptions HTTP/1.1\r\nhost: {addr}\r\n\
             content-type: multipart/form-data; boundary={BOUNDARY}\r\n\
             {PURPOSE_HEADER}: live\r\ncontent-length: {}\r\n\r\n",
            body.len()
        );
        let mut client = tokio::net::TcpStream::connect(addr).await.unwrap();
        client.write_all(head.as_bytes()).await.unwrap();
        client.write_all(&body).await.unwrap();

        let wait = std::time::Duration::from_secs(5);
        let started = tokio::task::spawn_blocking(move || started.recv_timeout(wait)).await.unwrap();
        started.expect("the live pass never reached the model");

        // The client gives up. Nothing else here asks the pass to stop.
        drop(client);
        let stopped = tokio::task::spawn_blocking(move || stopped.recv_timeout(wait)).await.unwrap();
        stopped.expect("the live pass ran on after its client hung up");
    }

    /// One client's pile of dictations may not crowd out the others, and a
    /// refusal says when to come back. `/metrics` shows what happened.
    #[tokio::test(flavor = "multi_thread")]
    async fn one_client_cannot_fill_the_queue_and_metrics_count_it() {
        let limits = crate::queue::Limits { max_waiting_per_key: 1, ..Default::default() };
        let (engine, started, release) = crate::engine::test_support::held_engine_with(1, limits);
        let state = Arc::new(AppState {
            engine,
            cleanup: None,
            llm: None,
            agent: None,
            agent_log: Default::default(),
            speech: None,
            voices: None,
            isolation: None,
            api_key: None,
            max_upload_bytes: 1024 * 1024,
            users: UserKeys { admin_token: Some(ADMIN.into()), ..Default::default() },
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        let app = router(state.clone());
        let dictate = |client: &str| {
            let req = axum::http::Request::post("/v1/audio/transcriptions")
                .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={BOUNDARY}"))
                .header(CLIENT_HEADER, client)
                .body(Body::from(multipart(&[], Some(&speech_wav()))))
                .unwrap();
            let app = app.clone();
            tokio::spawn(async move { app.oneshot(req).await.unwrap() })
        };
        let waited = |n: usize| {
            let state = state.clone();
            async move {
                let since = std::time::Instant::now();
                while state.engine.pool().load().waiting < n {
                    assert!(since.elapsed().as_secs() < 5, "{n} never queued: {:?}", state.engine.pool().load());
                    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
                }
            }
        };

        let first = dictate("aaaaaaaaaaaaaaaa");
        let started = Arc::new(std::sync::Mutex::new(started));
        let next_start = || {
            let started = started.clone();
            tokio::task::spawn_blocking(move || {
                started.lock().unwrap().recv_timeout(std::time::Duration::from_secs(5)).unwrap()
            })
        };
        next_start().await.unwrap();
        let second = dictate("aaaaaaaaaaaaaaaa");
        waited(1).await;

        // A third from the same client: refused, with a time to come back.
        let third = dictate("aaaaaaaaaaaaaaaa").await.unwrap();
        assert_eq!(third.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(third.headers()[header::RETRY_AFTER].to_str().unwrap().parse::<u64>().unwrap() >= 1);
        assert_eq!(body_json(third).await["error"]["type"], "rate_limited");

        // Somebody else still gets a place.
        let other = dictate("bbbbbbbbbbbbbbbb");
        waited(2).await;
        for _ in 0..3 {
            release.send(()).unwrap();
        }
        for res in [first, second, other] {
            assert_eq!(res.await.unwrap().status(), StatusCode::OK);
        }

        let metrics = app
            .clone()
            .oneshot(
                axum::http::Request::get("/metrics")
                    .header(header::AUTHORIZATION, format!("Bearer {ADMIN}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(metrics.status(), StatusCode::OK);
        let text =
            String::from_utf8(axum::body::to_bytes(metrics.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap();
        assert!(
            text.contains(r#"voxctrl_pool_requests_total{pool="transcription",outcome="refused_key"} 1"#),
            "{text}"
        );
        assert!(text.contains(r#"voxctrl_pool_requests_total{pool="transcription",outcome="admitted"} 3"#), "{text}");
        assert!(!text.contains(r#"pool="speech""#), "no speech pool without text-to-speech: {text}");

        // Without the admin token there is nothing to see.
        let res = app.oneshot(axum::http::Request::get("/metrics").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    /// The live load page is public (it holds no data); what it draws comes
    /// from `/admin/v1/system`, behind the admin token.
    #[tokio::test]
    async fn the_load_page_is_open_and_its_data_needs_the_admin_token() {
        let (engine, _) = fake_engine("x", false);
        let state = Arc::new(AppState {
            engine,
            cleanup: None,
            llm: None,
            agent: None,
            agent_log: Default::default(),
            speech: None,
            voices: None,
            isolation: None,
            api_key: Some(KEY.into()),
            max_upload_bytes: 1024,
            users: UserKeys { admin_token: Some(ADMIN.into()), ..Default::default() },
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        let app = router(state);

        let page = app.clone().oneshot(axum::http::Request::get("/status").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(page.status(), StatusCode::OK);
        assert!(page.headers()[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/html"));
        assert!(page.headers().contains_key(header::CONTENT_SECURITY_POLICY));

        let get = |auth: Option<&str>| {
            let mut req = axum::http::Request::get("/admin/v1/system");
            if let Some(token) = auth {
                req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
            app.clone().oneshot(req.body(Body::empty()).unwrap())
        };
        assert_eq!(get(None).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        assert_eq!(get(Some(KEY)).await.unwrap().status(), StatusCode::UNAUTHORIZED, "a client key is not enough");
        let res = get(Some(ADMIN)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let json = body_json(res).await;
        assert_eq!(json["interval_ms"], 1000);
        assert!(json["cores"].as_u64().unwrap() >= 1);
        assert!(json["history"].is_array());
        assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));

        let events = app
            .clone()
            .oneshot(
                axum::http::Request::get("/admin/v1/events?since=0")
                    .header(header::AUTHORIZATION, format!("Bearer {ADMIN}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(events.status(), StatusCode::OK);
        let json = body_json(events).await;
        assert!(json["events"].is_array());
        assert!(json["started_at"].as_u64().unwrap() > 0);
        let refused =
            app.oneshot(axum::http::Request::get("/admin/v1/events").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_transcription_says_where_its_time_went() {
        let (app, _) = app("timed", false, Some(KEY));
        let body = multipart(&[], Some(&speech_wav()));
        let req = axum::http::Request::post("/v1/audio/transcriptions")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={BOUNDARY}"))
            .body(Body::from(body))
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let timing = res.headers()["server-timing"].to_str().unwrap().to_owned();
        assert!(timing.starts_with("isolate;dur="), "{timing}");
        assert!(timing.contains(", queue;dur=") && timing.contains(", infer;dur="), "{timing}");
    }

    #[tokio::test]
    async fn a_live_pass_on_an_idle_server_is_transcribed() {
        let (app, seen) = app("live words", false, Some(KEY));
        let body = multipart(&[], Some(&speech_wav()));
        let req = axum::http::Request::post("/v1/audio/transcriptions")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={BOUNDARY}"))
            .header(PURPOSE_HEADER, "live")
            .body(Body::from(body))
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["text"], "live words");
        assert_eq!(seen.lock().unwrap().calls, 1);
    }

    #[tokio::test]
    async fn health_needs_no_key() {
        let (app, _) = app("x", false, Some(KEY));
        let res = app.oneshot(axum::http::Request::get("/health").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let json = body_json(res).await;
        assert_eq!(json["status"], "ok");
        assert_eq!(json["model"], "fake/test");
        assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
        // Whether there is an agent, never its name, without a key.
        assert_eq!(json["agent"], false);
    }

    #[tokio::test]
    async fn models_lists_the_running_model_in_openai_shape() {
        let (app, _) = app("x", false, Some(KEY));
        let req = axum::http::Request::get("/v1/models")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .body(Body::empty())
            .unwrap();
        let json = body_json(app.oneshot(req).await.unwrap()).await;
        assert_eq!(json["object"], "list");
        assert_eq!(json["data"][0]["id"], "fake/test");
    }

    #[tokio::test]
    async fn a_missing_or_wrong_key_is_refused_before_the_model_runs() {
        let (app, seen) = app("x", false, Some(KEY));
        let body = multipart(&[], Some(&speech_wav()));

        let res = app.clone().oneshot(post(body.clone(), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let json = body_json(res).await;
        assert_eq!(json["error"]["type"], "authentication_error");
        assert!(json["error"]["message"].as_str().unwrap().contains("requires an API key"));

        let res = app.clone().oneshot(post(body.clone(), Some("vx_wrong_key"))).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let res = app.oneshot(axum::http::Request::get("/v1/models").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(seen.lock().unwrap().calls, 0);
    }

    #[tokio::test]
    async fn with_no_key_configured_requests_are_accepted() {
        let (app, _) = app("open door", false, None);
        let res = app.oneshot(post(multipart(&[], Some(&speech_wav())), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["text"], "open door");
    }

    #[tokio::test]
    async fn transcribes_and_passes_language_and_prompt_through() {
        let (app, seen) = app("hello world", false, Some(KEY));
        let body = multipart(
            &[("model", "whisper-1"), ("response_format", "json"), ("language", "en"), ("prompt", "Hey Vox")],
            Some(&speech_wav()),
        );
        let res = app.oneshot(post(body, Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let json = body_json(res).await;
        assert_eq!(json["text"], "hello world");
        assert_eq!(json["language"], "en");
        assert_eq!(json["duration"], 1.0);

        let seen = seen.lock().unwrap();
        assert_eq!(seen.samples, 16_000);
        assert_eq!(seen.language.as_deref(), Some("en"));
        assert_eq!(seen.prompt.as_deref(), Some("Hey Vox"));
    }

    #[tokio::test]
    async fn the_response_parses_with_the_clients_own_parser() {
        // The contract with the desktop app's Remote OpenAI engine.
        let (app, _) = app("round trip", false, Some(KEY));
        let res = app.oneshot(post(multipart(&[], Some(&speech_wav())), Some(KEY))).await.unwrap();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let parsed = voxctrl_inference::remote_openai::parse_transcription_response(&bytes, 1000, 5).unwrap();
        assert_eq!(parsed.text, "round trip");
    }

    #[tokio::test]
    async fn accepts_the_clients_streamed_upload_with_unknown_length() {
        let (app, seen) = app("streamed", false, Some(KEY));
        let mut wav = voxctrl_inference::remote_openai::create_streaming_wav_header().to_vec();
        wav.extend_from_slice(&voxctrl_inference::remote_openai::samples_to_pcm16(&vec![0.2f32; 8_000]));
        let res = app.oneshot(post(multipart(&[("model", "whisper-1")], Some(&wav)), Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(seen.lock().unwrap().samples, 8_000);
    }

    #[tokio::test]
    async fn text_and_verbose_json_formats() {
        let (app, _) = app("plain words", false, Some(KEY));
        let res = app
            .clone()
            .oneshot(post(multipart(&[("response_format", "text")], Some(&speech_wav())), Some(KEY)))
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&bytes[..], b"plain words");

        let res = app
            .oneshot(post(multipart(&[("response_format", "verbose_json")], Some(&speech_wav())), Some(KEY)))
            .await
            .unwrap();
        let json = body_json(res).await;
        assert_eq!(json["task"], "transcribe");
        assert_eq!(json["text"], "plain words");
    }

    #[tokio::test]
    async fn the_silent_connection_test_gets_an_empty_transcript() {
        // What "Test connection" in the app sends: 0.2 s of zeros.
        let (app, seen) = app("should not appear", false, Some(KEY));
        let wav = voxctrl_inference::remote_openai::encode_wav(&vec![0.0f32; 3200]);
        let res = app.oneshot(post(multipart(&[], Some(&wav)), Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["text"], "");
        assert_eq!(seen.lock().unwrap().calls, 0);
    }

    #[tokio::test]
    async fn bad_requests_explain_themselves() {
        let (app, _) = app("x", false, Some(KEY));

        let res = app.clone().oneshot(post(multipart(&[("model", "m")], None), Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert!(body_json(res).await["error"]["message"].as_str().unwrap().contains("'file'"));

        let res = app.clone().oneshot(post(multipart(&[], Some(b"ID3 this is an mp3")), Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert!(body_json(res).await["error"]["message"].as_str().unwrap().contains("not WAV"));

        let res =
            app.oneshot(post(multipart(&[("response_format", "srt")], Some(&speech_wav())), Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert!(body_json(res).await["error"]["message"].as_str().unwrap().contains("srt"));
    }

    #[tokio::test]
    async fn a_model_failure_is_a_500_in_the_error_envelope() {
        let (app, _) = app("x", true, Some(KEY));
        let res = app.oneshot(post(multipart(&[], Some(&speech_wav())), Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let json = body_json(res).await;
        assert_eq!(json["error"]["type"], "server_error");
        assert!(json["error"]["message"].as_str().unwrap().contains("fell over"));
    }

    #[tokio::test]
    async fn an_upload_over_the_limit_is_a_413_that_names_the_setting() {
        let (engine, _) = fake_engine("x", false);
        let state = Arc::new(AppState {
            engine,
            cleanup: None,
            llm: None,
            agent: None,
            agent_log: Default::default(),
            speech: None,
            voices: None,
            isolation: None,
            api_key: None,
            max_upload_bytes: 1024,
            users: Default::default(),
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        let app = router(state);
        let res = app.oneshot(post(multipart(&[], Some(&speech_wav())), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert!(body_json(res).await["error"]["message"].as_str().unwrap().contains("max_upload_mb"));
    }

    #[test]
    fn bearer_token_parsing() {
        assert_eq!(bearer_token("Bearer abc"), Some("abc"));
        assert_eq!(bearer_token("bearer   abc  "), Some("abc"));
        assert_eq!(bearer_token("Basic abc"), None);
        assert_eq!(bearer_token("Bearer "), None);
        assert_eq!(bearer_token("abc"), None);
    }

    #[test]
    fn constant_time_eq_compares_whole_values() {
        assert!(constant_time_eq(b"same", b"same"));
        assert!(!constant_time_eq(b"same", b"sama"));
        assert!(!constant_time_eq(b"same", b"same-but-longer"));
        assert!(constant_time_eq(b"", b""));
    }

    // ── Voice isolation ──────────────────────────────────────────────────────

    fn app_with_isolation(
        text: &str,
    ) -> (
        Router,
        Arc<std::sync::Mutex<crate::engine::test_support::Seen>>,
        Arc<crate::isolation::tests::FakeModel>,
        tempfile::TempDir,
    ) {
        let (engine, seen) = fake_engine(text, false);
        let tmp = tempfile::tempdir().unwrap();
        let model = Arc::new(crate::isolation::tests::FakeModel::default());
        let isolation =
            Isolation::new(model.clone(), crate::isolation::SampleStore::new(tmp.path().to_path_buf()), true);
        let state = Arc::new(AppState {
            engine,
            cleanup: None,
            llm: None,
            agent: None,
            agent_log: Default::default(),
            speech: None,
            voices: None,
            isolation: Some(Arc::new(isolation)),
            api_key: Some(KEY.into()),
            max_upload_bytes: 4 * 1024 * 1024,
            users: Default::default(),
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        (router(state), seen, model, tmp)
    }

    fn sample_request(method: &str, client: Option<&str>, audio: Option<&[u8]>) -> axum::http::Request<Body> {
        let mut body = Vec::new();
        if let Some(audio) = audio {
            body.extend_from_slice(
                format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"audio\"; filename=\"me.wav\"\r\n\r\n")
                    .as_bytes(),
            );
            body.extend_from_slice(audio);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
        let mut req = axum::http::Request::builder()
            .method(method)
            .uri("/v1/voice-sample")
            .header(header::AUTHORIZATION, format!("Bearer {KEY}"))
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={BOUNDARY}"));
        if let Some(client) = client {
            req = req.header(CLIENT_HEADER, client);
        }
        req.body(Body::from(body)).unwrap()
    }

    fn transcription_from(client: &str, live: bool) -> axum::http::Request<Body> {
        let mut req = post(multipart(&[], Some(&speech_wav())), Some(KEY));
        req.headers_mut().insert(CLIENT_HEADER, client.parse().unwrap());
        if live {
            req.headers_mut().insert(PURPOSE_HEADER, "live".parse().unwrap());
        }
        req
    }

    #[tokio::test]
    async fn health_says_whether_voice_isolation_is_offered() {
        let (off, _) = app("x", false, Some(KEY));
        let res = off.oneshot(axum::http::Request::get("/health").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(body_json(res).await["voice_isolation"], false);
        let (on, _, _, _tmp) = app_with_isolation("x");
        let res = on.oneshot(axum::http::Request::get("/health").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(body_json(res).await["voice_isolation"], true);
    }

    #[tokio::test]
    async fn a_client_enrolls_checks_and_forgets_its_voice() {
        let (app, _, model, _tmp) = app_with_isolation("x");
        let status = body_json(app.clone().oneshot(sample_request("GET", Some(ALICE), None)).await.unwrap()).await;
        assert_eq!(status, json!({ "available": true, "enrolled": false, "seconds": 0.0 }));

        let wav = crate::isolation::tests::wav(8.0, 0.3);
        let res = app.clone().oneshot(sample_request("PUT", Some(ALICE), Some(&wav))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["enrolled"], true);
        assert_eq!(*model.enrolled.lock().unwrap(), 1);

        let status = body_json(app.clone().oneshot(sample_request("GET", Some(ALICE), None)).await.unwrap()).await;
        assert_eq!(status["enrolled"], true);
        assert!((status["seconds"].as_f64().unwrap() - 8.0).abs() < 0.01);
        // Someone else has not enrolled, and cannot remove Alice's sample.
        let bobs = body_json(app.clone().oneshot(sample_request("GET", Some(BOB), None)).await.unwrap()).await;
        assert_eq!(bobs["enrolled"], false);
        let not_bobs = body_json(app.clone().oneshot(sample_request("DELETE", Some(BOB), None)).await.unwrap()).await;
        assert_eq!(not_bobs["deleted"], false);

        let gone = body_json(app.clone().oneshot(sample_request("DELETE", Some(ALICE), None)).await.unwrap()).await;
        assert_eq!(gone["deleted"], true);
        let status = body_json(app.oneshot(sample_request("GET", Some(ALICE), None)).await.unwrap()).await;
        assert_eq!(status["enrolled"], false);
    }

    #[tokio::test]
    async fn bad_voice_samples_are_refused_with_the_reason() {
        let (app, _, _, _tmp) = app_with_isolation("x");
        for (audio, words) in [
            (crate::isolation::tests::wav(1.0, 0.3), "3 to 30 seconds"),
            (crate::isolation::tests::wav(5.0, 0.0), "silent"),
            (b"not audio".to_vec(), "not WAV"),
        ] {
            let res = app.clone().oneshot(sample_request("PUT", Some(ALICE), Some(&audio))).await.unwrap();
            assert_eq!(res.status(), StatusCode::BAD_REQUEST);
            let message = body_json(res).await["error"]["message"].as_str().unwrap().to_string();
            assert!(message.contains(words), "{message}");
        }
        let res = app
            .clone()
            .oneshot(sample_request("PUT", None, Some(&crate::isolation::tests::wav(5.0, 0.3))))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let res = app.oneshot(sample_request("PUT", Some(ALICE), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn voice_sample_routes_need_the_key_and_isolation_enabled() {
        let (on, _, _, _tmp) = app_with_isolation("x");
        let mut req = sample_request("GET", Some(ALICE), None);
        req.headers_mut().remove(header::AUTHORIZATION);
        assert_eq!(on.oneshot(req).await.unwrap().status(), StatusCode::UNAUTHORIZED);

        let (off, _) = app("x", false, Some(KEY));
        let status = body_json(off.clone().oneshot(sample_request("GET", Some(ALICE), None)).await.unwrap()).await;
        assert_eq!(status["available"], false);
        let wav = crate::isolation::tests::wav(5.0, 0.3);
        let res = off.oneshot(sample_request("PUT", Some(ALICE), Some(&wav))).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_IMPLEMENTED);
        assert!(body_json(res).await["error"]["message"].as_str().unwrap().contains("VOXCTRL_SERVER_VOICE_ISOLATION"));
    }

    #[tokio::test]
    async fn an_enrolled_clients_dictation_is_isolated_and_says_so() {
        let (app, seen, model, _tmp) = app_with_isolation("only you");
        let wav = crate::isolation::tests::wav(5.0, 0.3);
        app.clone().oneshot(sample_request("PUT", Some(ALICE), Some(&wav))).await.unwrap();

        let res = app.clone().oneshot(transcription_from(ALICE, false)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[ISOLATION_HEADER], "applied");
        assert_eq!(body_json(res).await["text"], "only you");
        assert_eq!(*model.isolated.lock().unwrap(), 1);
        assert_eq!(seen.lock().unwrap().samples, 16_000, "same length after isolation");

        // A client that has not enrolled is transcribed as before.
        let res = app.oneshot(transcription_from(BOB, false)).await.unwrap();
        assert_eq!(res.headers()[ISOLATION_HEADER], "no-sample");
        assert_eq!(*model.isolated.lock().unwrap(), 1);
    }

    #[tokio::test]
    async fn a_dictation_is_isolated_while_it_is_uploaded() {
        let (app, seen, model, _tmp) = app_with_isolation("only you");
        let wav = crate::isolation::tests::wav(5.0, 0.3);
        app.clone().oneshot(sample_request("PUT", Some(ALICE), Some(&wav))).await.unwrap();

        // The desktop app's streamed form: unknown length, sent in pieces.
        let mut audio = voxctrl_inference::remote_openai::create_streaming_wav_header().to_vec();
        audio.extend_from_slice(&voxctrl_inference::remote_openai::samples_to_pcm16(&vec![0.2f32; 24_000]));
        let body = multipart(&[("model", "whisper-1")], Some(&audio));
        let pieces: Vec<Result<axum::body::Bytes, std::io::Error>> =
            body.chunks(777).map(|c| Ok(axum::body::Bytes::copy_from_slice(c))).collect();
        let mut req = post(Vec::new(), Some(KEY));
        *req.body_mut() = Body::from_stream(futures_util::stream::iter(pieces));
        req.headers_mut().insert(CLIENT_HEADER, ALICE.parse().unwrap());

        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[ISOLATION_HEADER], "applied");
        assert_eq!(*model.pushed.lock().unwrap(), 24_000, "every sample went to the model as it arrived");
        assert_eq!(seen.lock().unwrap().samples, 24_000);

        // A live pass is isolated whole, as before.
        app.oneshot(transcription_from(ALICE, true)).await.unwrap();
        assert_eq!(*model.pushed.lock().unwrap(), 24_000);
    }

    #[tokio::test]
    async fn an_upload_in_another_format_is_isolated_once_it_has_arrived() {
        let (app, seen, model, _tmp) = app_with_isolation("only you");
        let wav = crate::isolation::tests::wav(5.0, 0.3);
        app.clone().oneshot(sample_request("PUT", Some(ALICE), Some(&wav))).await.unwrap();
        let stereo = crate::audio::tests::stereo_wav_for_tests(16_000);
        let mut req = post(multipart(&[], Some(&stereo)), Some(KEY));
        req.headers_mut().insert(CLIENT_HEADER, ALICE.parse().unwrap());
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.headers()[ISOLATION_HEADER], "applied");
        assert_eq!(*model.pushed.lock().unwrap(), 0);
        assert_eq!(*model.isolated.lock().unwrap(), 1);
        assert_eq!(seen.lock().unwrap().samples, 16_000);
    }

    #[tokio::test]
    async fn when_only_someone_else_spoke_the_transcript_is_empty() {
        let (app, seen, model, _tmp) = app_with_isolation("someone else's words");
        let wav = crate::isolation::tests::wav(5.0, 0.3);
        app.clone().oneshot(sample_request("PUT", Some(ALICE), Some(&wav))).await.unwrap();
        model.silence_all.store(true, std::sync::atomic::Ordering::SeqCst);

        let res = app.oneshot(transcription_from(ALICE, false)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[ISOLATION_HEADER], "no-voice");
        assert_eq!(body_json(res).await["text"], "");
        assert_eq!(seen.lock().unwrap().calls, 0, "the speech model never ran");
    }

    #[tokio::test]
    async fn a_failed_isolation_still_transcribes_the_dictation() {
        let (app, _, model, _tmp) = app_with_isolation("kept");
        let wav = crate::isolation::tests::wav(5.0, 0.3);
        app.clone().oneshot(sample_request("PUT", Some(ALICE), Some(&wav))).await.unwrap();
        model.fail.store(true, std::sync::atomic::Ordering::SeqCst);
        let res = app.oneshot(transcription_from(ALICE, false)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[ISOLATION_HEADER], "failed");
        assert_eq!(body_json(res).await["text"], "kept");
    }

    #[tokio::test]
    async fn a_server_without_isolation_says_off() {
        let (app, _) = app("plain", false, Some(KEY));
        let res = app.oneshot(transcription_from(ALICE, true)).await.unwrap();
        assert_eq!(res.headers()[ISOLATION_HEADER], "off");
        assert_eq!(body_json(res).await["text"], "plain");
    }

    // ── Per-user keys ─────────────────────────────────────────────────────────

    const ADMIN: &str = "admin-token-0123456789abcdef";

    /// A server with per-user keys and the admin API, speech, uploaded voices
    /// and a 2-second monthly transcription limit for keys that ask for one.
    fn app_with_users(admin: Option<&str>) -> (Router, Arc<KeyStore>, tempfile::TempDir) {
        let (app, store, _, tmp) = users_app(admin);
        (app, store, tmp)
    }

    fn users_app(admin: Option<&str>) -> (Router, Arc<KeyStore>, Arc<FakeSpeaker>, tempfile::TempDir) {
        let (state, store, speaker, tmp) = users_state(admin);
        (router(state), store, speaker, tmp)
    }

    fn users_state(admin: Option<&str>) -> (Arc<AppState>, Arc<KeyStore>, Arc<FakeSpeaker>, tempfile::TempDir) {
        let (engine, _) = fake_engine("hello", false);
        let speaker = Arc::new(FakeSpeaker { said: std::sync::Mutex::new(Vec::new()), fail: false });
        let tmp = tempfile::tempdir().unwrap();
        let store = Arc::new(KeyStore::in_memory());
        let state = Arc::new(AppState {
            engine,
            cleanup: None,
            llm: None,
            agent: None,
            agent_log: Default::default(),
            speech: Some(speaker.clone() as Arc<dyn Speaker>),
            voices: Some(VoiceStore::new(tmp.path().join("client-voices"))),
            isolation: None,
            api_key: Some(KEY.to_string()),
            max_upload_bytes: 1024 * 1024,
            users: UserKeys {
                store: Some(store.clone()),
                admin_token: admin.map(str::to_string),
                connect: Connect {
                    url: Some("https://vox.example:8787/v1".into()),
                    fingerprint: Some("ab".repeat(32)),
                    pairing: Some(voxctrl_pairing::PairingCode {
                        host: Some("vox.example".into()),
                        port: 8787,
                        api_key: None,
                        fingerprint: Some("ab".repeat(32)),
                    }),
                },
                backup: Some(crate::backup::Files {
                    config_file: tmp.path().join("config").join("server.toml"),
                    config_dir: tmp.path().join("config"),
                    voices: tmp.path().join("client-voices"),
                    samples: tmp.path().join("client-voice-samples"),
                }),
            },
            speech_pool: Default::default(),
            capacity: Default::default(),
        });
        (state, store, speaker, tmp)
    }

    #[tokio::test]
    async fn with_admin_bind_the_public_port_has_no_admin_routes() {
        let (state, _, _, _tmp) = users_state(Some(ADMIN));
        let public = client_router(state.clone());
        let admin = admin_router(state);
        for path in ["/admin/v1/system", "/admin/v1/keys", "/admin/v1/backup", "/metrics", "/status"] {
            let res = public.clone().oneshot(admin_req("GET", path, Some(ADMIN), None)).await.unwrap();
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{path} on the public port");
        }
        let res =
            public.clone().oneshot(axum::http::Request::get("/health").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        // The admin address serves them, still behind the admin token.
        let res = admin.clone().oneshot(admin_req("GET", "/admin/v1/system", Some(ADMIN), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let res = admin.clone().oneshot(admin_req("GET", "/admin/v1/system", Some("wrong"), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let res = admin.oneshot(axum::http::Request::get("/status").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn the_admin_api_reports_and_checks_worker_counts() {
        let (app, _, _) = app_with_users(Some(ADMIN));
        let res = app.clone().oneshot(admin_req("GET", "/admin/v1/capacity", Some(ADMIN), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let got = body_json(res).await;
        assert_eq!(got["transcription_workers"], 1);
        assert_eq!(got["max_workers"], crate::config::MAX_WORKERS);
        // What the machine can carry comes with it, for a settings page.
        assert!(got["advice"]["physical_cores"].as_u64().is_some_and(|c| c >= 1), "{got}");
        assert!(got["advice"]["warnings"].is_array(), "{got}");

        let put = |body: &str| admin_req("PUT", "/admin/v1/capacity", Some(ADMIN), Some(body));
        for bad in [r#"{"transcription_workers": 0}"#, r#"{"transcription_workers": 9999}"#, r#"{"workers": 2}"#] {
            let res = app.clone().oneshot(put(bad)).await.unwrap();
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{bad}");
        }
        let res = app.clone().oneshot(put(r#"{"transcription_workers": 1}"#)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let got = body_json(res).await;
        assert_eq!((got["transcription_workers"].as_u64(), got["saved"].as_bool()), (Some(1), Some(false)));

        let res = app
            .oneshot(admin_req("PUT", "/admin/v1/capacity", Some(KEY), Some(r#"{"transcription_workers": 1}"#)))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    fn admin_req(method: &str, uri: &str, token: Option<&str>, body: Option<&str>) -> axum::http::Request<Body> {
        let mut req = axum::http::Request::builder().method(method).uri(uri);
        if let Some(token) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        match body {
            Some(body) => req.header(header::CONTENT_TYPE, "application/json").body(Body::from(body.to_string())),
            None => req.body(Body::empty()),
        }
        .unwrap()
    }

    fn keyed(method: &str, uri: &str, key: &str, client: Option<&str>, body: Body) -> axum::http::Request<Body> {
        let mut req = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {key}"));
        if let Some(client) = client {
            req = req.header(CLIENT_HEADER, client);
        }
        req.body(body).unwrap()
    }

    fn voice_upload(key: &str, client: &str, name: &str) -> axum::http::Request<Body> {
        let mut body =
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"audio\"; filename=\"f\"\r\n\r\n")
                .into_bytes();
        body.extend_from_slice(&wav_bytes());
        body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
        let mut req = keyed("PUT", &format!("/v1/voices/{name}"), key, Some(client), Body::from(body));
        req.headers_mut()
            .insert(header::CONTENT_TYPE, format!("multipart/form-data; boundary={BOUNDARY}").parse().unwrap());
        req
    }

    async fn voice_names(app: &Router, key: &str, client: &str) -> Vec<String> {
        let res = app.clone().oneshot(keyed("GET", "/v1/voices", key, Some(client), Body::empty())).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        body_json(res).await["voices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["name"].as_str().unwrap().to_string())
            .collect()
    }

    async fn new_key(app: &Router, body: &str) -> serde_json::Value {
        let res = app.clone().oneshot(admin_req("POST", "/admin/v1/keys", Some(ADMIN), Some(body))).await.unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        body_json(res).await
    }

    #[tokio::test]
    async fn without_an_admin_token_there_is_no_admin_api() {
        let (app, _, _tmp) = app_with_users(None);
        let res = app.oneshot(admin_req("GET", "/admin/v1/keys", Some(KEY), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        assert!(body_json(res).await["error"]["message"].as_str().unwrap().contains("admin_token"));
    }

    #[tokio::test]
    async fn a_backup_brings_back_keys_and_voices_after_they_are_gone() {
        let (app, store, _, tmp) = users_app(Some(ADMIN));
        std::fs::create_dir_all(tmp.path().join("config")).unwrap();
        std::fs::write(tmp.path().join("config").join("server.toml"), "api_key = \"k\"\n").unwrap();
        let made = new_key(&app, r#"{"label": "Tester 1"}"#).await;
        let id = made["key"]["id"].as_str().unwrap().to_string();
        let secret = made["secret"].as_str().unwrap().to_string();
        let client = "0123456789abcdef0123";
        let res = app.clone().oneshot(voice_upload(&secret, client, "Rick")).await.unwrap();
        assert!(res.status().is_success(), "{}", res.status());

        // Only with the admin token.
        let res = app.clone().oneshot(admin_req("GET", "/admin/v1/backup", Some(KEY), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let res = app.clone().oneshot(admin_req("GET", "/admin/v1/backup", Some(ADMIN), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CONTENT_TYPE], "application/gzip");
        let backup = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();

        // The key and its voice are deleted for good, then the backup comes back.
        let res = app
            .clone()
            .oneshot(admin_req("DELETE", &format!("/admin/v1/keys/{id}?purge=true"), Some(ADMIN), None))
            .await
            .unwrap();
        assert!(res.status().is_success());
        assert_eq!(store.active_count(), 0);
        let restore = |token: &str, body: axum::body::Bytes| {
            axum::http::Request::post("/admin/v1/restore?restart=false")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(body))
                .unwrap()
        };
        let res = app.clone().oneshot(restore(KEY, backup.clone())).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let res = app.clone().oneshot(restore(ADMIN, axum::body::Bytes::from_static(b"junk"))).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let res = app.clone().oneshot(restore(ADMIN, backup)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let got = body_json(res).await;
        assert_eq!(got["keys"], 1, "{got}");
        assert_eq!(got["restarting"], false, "{got}");
        assert_eq!(got["restored"]["restart_needed"], false, "same server.toml: {got}");
        assert_eq!(store.active_count(), 1);
        let res = app.clone().oneshot(keyed("GET", "/v1/voices", &secret, Some(client), Body::empty())).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(body_json(res).await.to_string().contains("Rick"));
    }

    #[tokio::test]
    async fn the_admin_api_needs_the_admin_token_not_the_api_key() {
        let (app, _, _tmp) = app_with_users(Some(ADMIN));
        for token in [None, Some(KEY), Some("admin-token-0123456789abcdeX")] {
            let res = app.clone().oneshot(admin_req("GET", "/admin/v1/keys", token, None)).await.unwrap();
            assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{token:?}");
        }
        let res = app.oneshot(admin_req("GET", "/admin/v1/keys", Some(ADMIN), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await, json!({ "keys": [] }));
    }

    #[tokio::test]
    async fn a_new_key_comes_with_everything_a_setup_link_needs() {
        let (app, _, _tmp) = app_with_users(Some(ADMIN));
        let made =
            new_key(&app, r#"{"label": "Tester 1", "user": "acct_7", "limits": {"audio_seconds_per_month": 600}}"#)
                .await;
        let secret = made["secret"].as_str().unwrap();
        assert!(secret.starts_with(keys::KEY_PREFIX));
        assert_eq!(made["server"]["key"], secret);
        assert_eq!(made["server"]["url"], "https://vox.example:8787/v1");
        assert_eq!(made["server"]["fingerprint"], "ab".repeat(32));
        let code = voxctrl_pairing::PairingCode::decode(made["pairing_code"].as_str().unwrap()).unwrap();
        assert_eq!(code.api_key.as_deref(), Some(secret));
        assert_eq!(code.host.as_deref(), Some("vox.example"));
        assert_eq!(made["key"]["label"], "Tester 1");
        assert_eq!(made["key"]["user"], "acct_7");
        assert_eq!(made["key"]["status"], "active");
        assert_eq!(made["key"]["limits"]["audio_seconds_per_month"], 600);

        // Listed, without the key itself.
        let res = app.clone().oneshot(admin_req("GET", "/admin/v1/keys?user=acct_7", Some(ADMIN), None)).await.unwrap();
        let listed = body_json(res).await;
        assert_eq!(listed["keys"].as_array().unwrap().len(), 1);
        assert!(!listed.to_string().contains(secret));
        let res =
            app.clone().oneshot(admin_req("GET", "/admin/v1/keys?user=someone", Some(ADMIN), None)).await.unwrap();
        assert_eq!(body_json(res).await["keys"], json!([]));

        // A request that is not valid says why.
        for bad in [r#"{"label": ""}"#, r#"{"user": "x"}"#, r#"{"label": "x", "secret": "mine"}"#] {
            let res = app.clone().oneshot(admin_req("POST", "/admin/v1/keys", Some(ADMIN), Some(bad))).await.unwrap();
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{bad}");
        }
    }

    #[tokio::test]
    async fn a_user_key_dictates_and_speaks_and_its_use_is_counted() {
        let (app, store, _tmp) = app_with_users(Some(ADMIN));
        let made = new_key(&app, r#"{"label": "t"}"#).await;
        let (secret, id) = (made["secret"].as_str().unwrap(), made["key"]["id"].as_str().unwrap());

        let res = app.clone().oneshot(post(multipart(&[], Some(&speech_wav())), Some(secret))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["text"], "hello");
        let speak = keyed("POST", "/v1/audio/speech", secret, None, Body::from(r#"{"input": "Hi there"}"#));
        let mut speak = speak;
        speak.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        assert_eq!(app.clone().oneshot(speak).await.unwrap().status(), StatusCode::OK);

        let k = store.get(id).unwrap();
        assert_eq!((k.month.transcriptions, k.month.audio_seconds), (1, 1.0));
        assert_eq!((k.month.speech_requests, k.month.speech_chars), (1, 8));
        let res = app.clone().oneshot(keyed("GET", "/v1/usage", secret, None, Body::empty())).await.unwrap();
        let usage = body_json(res).await;
        assert_eq!(usage["limited"], true);
        assert_eq!(usage["month"]["transcriptions"], 1);

        // The owner's key works as it always has, and is not counted.
        let res = app.clone().oneshot(post(multipart(&[], Some(&speech_wav())), Some(KEY))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let res = app.oneshot(keyed("GET", "/v1/usage", KEY, None, Body::empty())).await.unwrap();
        assert_eq!(body_json(res).await, json!({ "limited": false }));
        assert_eq!(store.get(id).unwrap().total.transcriptions, 1);
    }

    #[tokio::test]
    async fn a_key_over_its_monthly_limit_gets_429_and_nothing_is_run() {
        let (app, _, _tmp) = app_with_users(Some(ADMIN));
        let made = new_key(&app, r#"{"label": "t", "limits": {"audio_seconds_per_month": 2}}"#).await;
        let secret = made["secret"].as_str().unwrap();
        for _ in 0..2 {
            let res = app.clone().oneshot(post(multipart(&[], Some(&speech_wav())), Some(secret))).await.unwrap();
            assert_eq!(res.status(), StatusCode::OK);
        }
        let res = app.clone().oneshot(post(multipart(&[], Some(&speech_wav())), Some(secret))).await.unwrap();
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
        let json = body_json(res).await;
        assert_eq!(json["error"]["type"], "usage_limit");
        assert!(json["error"]["message"].as_str().unwrap().contains("of its 2 seconds"));

        // Raising the limit lets it go on.
        let id = made["key"]["id"].as_str().unwrap();
        let res = app
            .clone()
            .oneshot(admin_req("PATCH", &format!("/admin/v1/keys/{id}"), Some(ADMIN), Some(r#"{"limits": {}}"#)))
            .await
            .unwrap();
        assert_eq!(body_json(res).await["limits"], json!({}));
        let res = app.oneshot(post(multipart(&[], Some(&speech_wav())), Some(secret))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn suspended_revoked_and_deleted_keys_are_refused() {
        let (app, _, _tmp) = app_with_users(Some(ADMIN));
        let made = new_key(&app, r#"{"label": "t"}"#).await;
        let (secret, id) = (made["secret"].as_str().unwrap(), made["key"]["id"].as_str().unwrap());
        let uri = format!("/admin/v1/keys/{id}");
        let models = || keyed("GET", "/v1/models", secret, None, Body::empty());

        let res =
            app.clone().oneshot(admin_req("PATCH", &uri, Some(ADMIN), Some(r#"{"suspended": true}"#))).await.unwrap();
        assert_eq!(body_json(res).await["status"], "suspended");
        let res = app.clone().oneshot(models()).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert!(body_json(res).await["error"]["message"].as_str().unwrap().contains("suspended"));
        app.clone().oneshot(admin_req("PATCH", &uri, Some(ADMIN), Some(r#"{"suspended": false}"#))).await.unwrap();
        assert_eq!(app.clone().oneshot(models()).await.unwrap().status(), StatusCode::OK);

        let res = app.clone().oneshot(admin_req("DELETE", &uri, Some(ADMIN), None)).await.unwrap();
        let revoked = body_json(res).await;
        assert_eq!((revoked["revoked"].clone(), revoked["key"]["status"].clone()), (json!(true), json!("revoked")));
        let res = app.clone().oneshot(models()).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert!(body_json(res).await["error"]["message"].as_str().unwrap().contains("revoked"));
        // Still listed, with its usage, until it is purged.
        assert_eq!(
            app.clone().oneshot(admin_req("GET", &uri, Some(ADMIN), None)).await.unwrap().status(),
            StatusCode::OK
        );

        let res =
            app.clone().oneshot(admin_req("DELETE", &format!("{uri}?purge=true"), Some(ADMIN), None)).await.unwrap();
        assert_eq!(body_json(res).await["deleted"], true);
        assert_eq!(
            app.clone().oneshot(admin_req("GET", &uri, Some(ADMIN), None)).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
        let res = app.oneshot(models()).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_user_key_is_told_there_is_no_agent_and_cannot_use_the_owners() {
        let (app, _, _tmp) = app_with_users(Some(ADMIN));
        let secret = new_key(&app, r#"{"label": "t"}"#).await["secret"].as_str().unwrap().to_string();
        let res = app.clone().oneshot(keyed("GET", "/v1/agent", &secret, None, Body::empty())).await.unwrap();
        assert_eq!((res.status(), body_json(res).await), (StatusCode::OK, json!({ "available": false })));
        let res =
            app.clone().oneshot(keyed("GET", "/v1/chat/completions", &secret, None, Body::empty())).await.unwrap();
        assert_eq!(body_json(res).await["available"], false);
        for (method, uri) in [
            ("POST", "/v1/agent/turns"),
            ("POST", "/v1/agent/check"),
            ("DELETE", "/v1/agent/conversation"),
            ("GET", "/v1/agent/history"),
            ("POST", "/v1/chat/completions"),
        ] {
            let res = app.clone().oneshot(keyed(method, uri, &secret, None, Body::from("{}"))).await.unwrap();
            assert_eq!(res.status(), StatusCode::FORBIDDEN, "{method} {uri}");
        }
    }

    fn json_put(uri: &str, key: &str, client: Option<&str>, body: &str) -> axum::http::Request<Body> {
        let mut req = keyed("PUT", uri, key, client, Body::from(body.to_string()));
        req.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        req
    }

    fn agent_speech(key: &str, client: Option<&str>) -> axum::http::Request<Body> {
        let mut req =
            keyed("POST", "/v1/audio/speech", key, client, Body::from(r#"{"input": "Hi.", "agent_voice": true}"#));
        req.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        req
    }

    #[tokio::test]
    async fn a_user_key_picks_its_own_agent_voice_and_never_hears_the_owners() {
        let (app, _, speaker, _tmp) = users_app(Some(ADMIN));
        let made = new_key(&app, r#"{"label": "a"}"#).await;
        let (secret, id) = (made["secret"].as_str().unwrap(), made["key"]["id"].as_str().unwrap());
        let other = new_key(&app, r#"{"label": "b"}"#).await["secret"].as_str().unwrap().to_string();

        // The owner shares an uploaded voice for the owner's agent.
        app.clone().oneshot(voice_upload(KEY, ALICE, "Owner")).await.unwrap();
        let res = app
            .clone()
            .oneshot(json_put("/v1/agent/voice", KEY, Some(ALICE), r#"{"engine": "piper", "voice": "custom:Owner"}"#))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // A key with no voice of its own gets the server's defaults, not the owner's.
        let res = app.clone().oneshot(keyed("GET", "/v1/agent/voice", secret, None, Body::empty())).await.unwrap();
        assert_eq!(body_json(res).await, json!({ "shared": false, "engine": null, "voice": null }));
        app.clone().oneshot(agent_speech(secret, Some(BOB))).await.unwrap();
        {
            let said = speaker.said.lock().unwrap();
            assert_eq!((said[0].engine.as_deref(), said[0].voice.as_deref()), (None, None));
        }

        // Its phone uploads a voice and picks it; another device of the same key hears it.
        app.clone().oneshot(voice_upload(secret, BOB, "Me")).await.unwrap();
        let res = app
            .clone()
            .oneshot(json_put("/v1/agent/voice", secret, Some(BOB), r#"{"engine": "piper", "voice": "custom:Me"}"#))
            .await
            .unwrap();
        assert_eq!(body_json(res).await, json!({ "shared": true, "engine": "piper", "voice": "custom:Me" }));
        let res = app.clone().oneshot(agent_speech(secret, Some(ALICE))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        {
            let said = speaker.said.lock().unwrap();
            let last = said.last().unwrap();
            assert_eq!((last.engine.as_deref(), last.voice.as_deref()), (Some("piper"), Some("custom:Me")));
            let folder = last.client_voices.as_ref().unwrap().file_name().unwrap().to_str().unwrap().to_string();
            assert_eq!(folder, keys::scoped_client(id, BOB));
        }

        // Another key cannot pick it, and the owner's voice is unchanged.
        let res = app
            .clone()
            .oneshot(json_put("/v1/agent/voice", &other, Some(BOB), r#"{"voice": "custom:Me"}"#))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let res = app.clone().oneshot(keyed("GET", "/v1/agent/voice", KEY, None, Body::empty())).await.unwrap();
        assert_eq!(body_json(res).await["voice"], "custom:Owner");

        // A new secret for the same key keeps its voices and its pick.
        let res = app
            .clone()
            .oneshot(admin_req("POST", &format!("/admin/v1/keys/{id}/rotate"), Some(ADMIN), None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let rotated = body_json(res).await;
        let new_secret = rotated["secret"].as_str().unwrap();
        assert_eq!(rotated["key"]["id"], id);
        assert_eq!(rotated["server"]["key"], new_secret);
        assert_ne!(new_secret, secret);
        let res = app.clone().oneshot(keyed("GET", "/v1/models", secret, None, Body::empty())).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "the old secret stops working");
        assert_eq!(voice_names(&app, new_secret, BOB).await, vec!["Me"]);
        let res = app.clone().oneshot(keyed("GET", "/v1/agent/voice", new_secret, None, Body::empty())).await.unwrap();
        assert_eq!(body_json(res).await["voice"], "custom:Me");

        // Forgetting it goes back to the defaults.
        let res =
            app.clone().oneshot(keyed("DELETE", "/v1/agent/voice", new_secret, None, Body::empty())).await.unwrap();
        assert_eq!(body_json(res).await["shared"], false);
        let res =
            app.oneshot(admin_req("POST", "/admin/v1/keys/key_000000000000/rotate", Some(ADMIN), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn each_keys_voices_are_its_own_whatever_client_id_it_sends() {
        let (app, _, _tmp) = app_with_users(Some(ADMIN));
        let a = new_key(&app, r#"{"label": "a"}"#).await;
        let b = new_key(&app, r#"{"label": "b"}"#).await;
        let (a, b) = (a["secret"].as_str().unwrap(), b["secret"].as_str().unwrap());

        // Same client id, three callers.
        for (key, name) in [(a, "Ann"), (b, "Ben"), (KEY, "Owner")] {
            let res = app.clone().oneshot(voice_upload(key, ALICE, name)).await.unwrap();
            assert_eq!(res.status(), StatusCode::OK, "{name}");
        }
        assert_eq!(voice_names(&app, a, ALICE).await, vec!["Ann"]);
        assert_eq!(voice_names(&app, b, ALICE).await, vec!["Ben"]);
        assert_eq!(voice_names(&app, KEY, ALICE).await, vec!["Owner"]);
        // Nor can a key reach another's folder by its scoped id.
        let listed =
            body_json(app.clone().oneshot(admin_req("GET", "/admin/v1/keys", Some(ADMIN), None)).await.unwrap()).await;
        let scoped = keys::scoped_client(listed["keys"][0]["id"].as_str().unwrap(), ALICE);
        assert!(voice_names(&app, b, &scoped).await.is_empty());
    }

    #[tokio::test]
    async fn purging_a_key_removes_its_voices_and_no_one_elses() {
        let (app, _, tmp) = app_with_users(Some(ADMIN));
        let made = new_key(&app, r#"{"label": "a"}"#).await;
        let (secret, id) = (made["secret"].as_str().unwrap(), made["key"]["id"].as_str().unwrap());
        app.clone().oneshot(voice_upload(secret, ALICE, "Ann")).await.unwrap();
        app.clone().oneshot(voice_upload(secret, BOB, "Ann2")).await.unwrap();
        app.clone().oneshot(voice_upload(KEY, ALICE, "Owner")).await.unwrap();
        let folders = || std::fs::read_dir(tmp.path().join("client-voices")).unwrap().count();
        assert_eq!(folders(), 3);

        let res = app
            .clone()
            .oneshot(admin_req("DELETE", &format!("/admin/v1/keys/{id}?purge=true"), Some(ADMIN), None))
            .await
            .unwrap();
        assert_eq!(body_json(res).await["removed"]["voice_folders"], 2);
        assert_eq!(folders(), 1);
        assert_eq!(voice_names(&app, KEY, ALICE).await, vec!["Owner"]);
    }

    #[tokio::test]
    async fn a_server_with_no_user_keys_behaves_as_before() {
        // `users` left at its default: no store, no admin API.
        let (app, _) = app("same as ever", false, Some(KEY));
        let res = app.clone().oneshot(post(multipart(&[], Some(&speech_wav())), Some(KEY))).await.unwrap();
        assert_eq!(body_json(res).await["text"], "same as ever");
        let res = app.clone().oneshot(post(multipart(&[], Some(&speech_wav())), Some("vxu_guess"))).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert!(body_json(res).await["error"]["message"].as_str().unwrap().contains("server.toml"));
        let res = app.oneshot(admin_req("GET", "/admin/v1/keys", Some(KEY), None)).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}
