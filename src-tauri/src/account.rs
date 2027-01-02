//! Signing in to a VoxCtrl account (Settings → Account) and hosted mode.
//! See docs/account.md; the server side is the account service's
//! `/account/v1/*` API, documented in docs/clients.md.
//!
//! - The password is sent once, over HTTPS, and never stored. The account
//!   answers with a session token, kept in `account/session.json` in
//!   VoxCtrl's data folder, readable only by the user. Signing out deletes it
//!   and ends the session on the server.
//! - A subscriber's account also hands out the hosted agent's address and a
//!   short-lived token, and the VoxCtrl speech server's address and key.
//!   Hosted mode writes them into the settings it replaces, after keeping a
//!   copy of those settings in the same file so turning hosted mode off (or
//!   signing out) puts them back.
//! - The agent token is renewed in the background every few hours.
//! - Replies are spoken on this computer (Phonon), hosted mode included, so no
//!   reply audio crosses the network. Hosted mode downloads the model (65 MB)
//!   and the account's reply voice; a voice of the user's own is made by the
//!   account service from a recording (`/account/v1/me/voices`) and comes
//!   back as a small voice file kept beside the model.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};
use voxctrl_config::{origin, AppConfig, HostedAgent, HostedBackup, HostedCredentials, HostedSpeech};

use crate::state::AppState;

/// How old the account's credentials may get before they are renewed. Agent tokens last a
/// day, so this leaves room for a server that is briefly unreachable.
const RENEW_EVERY: Duration = Duration::from_secs(6 * 3600);
const FIRST_RENEW_AFTER: Duration = Duration::from_secs(20);
/// How often the renewal loop looks at the clock. It goes by the wall clock, so a laptop
/// that slept past [`RENEW_EVERY`] renews within this long of waking.
const RENEW_CHECK: Duration = Duration::from_secs(10 * 60);

/// One renewal at a time (the loop, a refused token and Settings can all ask).
static RENEWING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The account as the service describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountInfo {
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub plan: String,
    /// `active` or `paused`.
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub subscriber: bool,
    #[serde(default)]
    pub agent_name: String,
    /// The voice replies are spoken in (see [`HostedCredentials::reply_voice`]).
    #[serde(default)]
    pub reply_voice: String,
    /// The account can make a voice from a recording.
    #[serde(default)]
    pub voice_cloning: bool,
}

/// What `/account/v1/login` and `/account/v1/me` answer.
#[derive(Debug, Clone, Default, Deserialize)]
struct MeReply {
    #[serde(default)]
    session_token: Option<String>,
    account: AccountInfo,
    #[serde(default)]
    hosted: Option<HostedReply>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct HostedReply {
    #[serde(default)]
    agent: Option<HostedAgent>,
    #[serde(default)]
    speech: Option<HostedSpeech>,
    #[serde(default)]
    speech_error: Option<String>,
}

/// Kept on disk, readable only by the user.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Session {
    server: String,
    token: String,
    #[serde(default)]
    account: AccountInfo,
    /// The user's own settings, while hosted mode has replaced them.
    #[serde(default)]
    backup: Option<HostedBackup>,
    /// When the credentials were last renewed (Unix seconds; 0 = not yet).
    #[serde(default)]
    renewed_at: u64,
}

/// What Settings → Account shows.
#[derive(Debug, Clone, Default, Serialize)]
pub struct AccountStatus {
    /// The account server that will be used (may be derived from the agent).
    pub server: String,
    pub signed_in: bool,
    pub account: Option<AccountInfo>,
    pub hosted_mode: bool,
    pub offline_fallback: bool,
    /// The last problem talking to the account, if the last attempt failed.
    pub problem: Option<String>,
    /// Speech isn't available from the account right now.
    pub speech_problem: Option<String>,
}

fn session_path() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("voxctrl").join("account").join("session.json")
}

fn load_session() -> Option<Session> {
    let text = std::fs::read_to_string(session_path()).ok()?;
    serde_json::from_str(&text).ok()
}

fn save_session(s: &Session) -> Result<(), String> {
    let path = session_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let text = serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut f, &text).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// The account server and this computer's session token, while signed in
/// (for remote agent commands).
pub(crate) fn session_credentials() -> Option<(String, String)> {
    load_session().map(|s| (s.server, s.token))
}

fn delete_session() {
    let _ = std::fs::remove_file(session_path());
    PAID.store(false, std::sync::atomic::Ordering::SeqCst);
}

/// Signed in to a VoxCtrl account that is a subscriber (paid plan, not
/// paused), with the VoxCtrl service (hosted mode) switched on: Vox AI, the
/// account's hosted agent, may be used. See [`vox_ai_unlocked`].
static PAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the agent set up under Settings → Vox AI Agent may be used. Your
/// own agent (a Hermes you run, your own VoxCtrl server's agent, an agent at
/// an address you entered) needs no account. Only Vox AI does: in hosted
/// mode the agent is the account's, so it needs a signed-in subscriber
/// (docs/agents.md, "Who can use the agent").
static AGENT_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether the agent may be used: always outside hosted mode (your own
/// agent), and in hosted mode (Vox AI) only while signed in as a subscriber.
pub fn agent_unlocked() -> bool {
    AGENT_OK.load(std::sync::atomic::Ordering::SeqCst)
}

/// Whether Vox AI itself may be used: signed in as a subscriber with the
/// VoxCtrl service on. Things only Vox AI does (a "Chat with LLM" target set
/// to Vox AI, commands from the account's phone) check this.
pub fn vox_ai_unlocked() -> bool {
    PAID.load(std::sync::atomic::Ordering::SeqCst)
}

/// Signed in to a VoxCtrl account that is a subscriber, whether or not hosted
/// mode is on (commands from the account's phone need only this).
pub fn signed_in_subscriber() -> bool {
    load_session().is_some_and(|s| s.account.subscriber)
}

/// Whether the agent is unlocked, given hosted mode and whether this computer
/// is signed in as a subscriber with hosted mode on.
fn agent_ok(hosted_mode: bool, paid: bool) -> bool {
    !hosted_mode || paid
}

/// Read the saved session once at start, before the first dictation, and
/// again whenever the session or hosted mode changes. `hosted_mode` is the
/// setting (`cfg.account.hosted_mode`).
pub fn load_access(hosted_mode: bool) {
    let paid = hosted_mode && load_session().is_some_and(|s| s.account.subscriber);
    PAID.store(paid, std::sync::atomic::Ordering::SeqCst);
    AGENT_OK.store(agent_ok(hosted_mode, paid), std::sync::atomic::Ordering::SeqCst);
}

/// After the session changed: remember whether the agent is unlocked, and
/// put this computer's wake phrases in line ("Hey Carl" only while unlocked).
async fn access_changed(app: &tauri::AppHandle) {
    let cfg = current_config(app).await;
    load_access(cfg.account.hosted_mode);
    app.state::<Arc<AppState>>().agent.refresh_wake_words(&cfg.agent);
    let _ = app.emit("account-changed", ());
}

/// Last problem and speech problem, for the status card. In memory only.
static PROBLEM: std::sync::Mutex<(Option<String>, Option<String>)> = std::sync::Mutex::new((None, None));

fn set_problem(p: Option<String>, speech: Option<String>) {
    *PROBLEM.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = (p, speech);
}

/// A password only crosses the network encrypted: `https://`, or plain
/// `http://` to this computer for development.
fn check_server(server: &str) -> Result<String, String> {
    let o = origin(server);
    if o.is_empty() {
        return Err("Enter the account server's address, like https://vox.example.com.".into());
    }
    let local = o.starts_with("http://127.0.0.1") || o.starts_with("http://localhost") || o.starts_with("http://[::1]");
    if !o.starts_with("https://") && !local {
        return Err("The account server's address must start with https://.".into());
    }
    Ok(o)
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("VoxCtrl/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())
}

#[derive(Debug)]
enum CallError {
    /// 401: the session is gone (signed out elsewhere, password changed).
    SignedOut(String),
    Other(String),
}

impl CallError {
    fn message(self) -> String {
        match self {
            Self::SignedOut(m) | Self::Other(m) => m,
        }
    }
}

/// Send a request to the account server and turn a refusal into the server's
/// own message. `authed`: a 401 means the session is gone.
async fn send(rb: reqwest::RequestBuilder, authed: bool) -> Result<reqwest::Response, CallError> {
    let resp = rb.send().await.map_err(|e| {
        CallError::Other(if e.is_timeout() {
            "The account server didn't answer in time.".into()
        } else if e.is_connect() {
            "Couldn't reach the account server. Check the address and your connection.".into()
        } else {
            format!("Couldn't reach the account server: {e}")
        })
    })?;
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let v: serde_json::Value = resp.json().await.unwrap_or(serde_json::Value::Null);
    let msg = v.pointer("/error/message").and_then(|m| m.as_str()).map(str::to_owned).unwrap_or_else(|| {
        match status.as_u16() {
            404 => "This server doesn't offer VoxCtrl accounts. Check the address.".into(),
            _ => format!("The account server answered HTTP {}.", status.as_u16()),
        }
    });
    if status == reqwest::StatusCode::UNAUTHORIZED && authed {
        Err(CallError::SignedOut(msg))
    } else {
        Err(CallError::Other(msg))
    }
}

async fn call(
    method: reqwest::Method,
    server: &str,
    path: &str,
    token: Option<&str>,
    body: Option<serde_json::Value>,
) -> Result<serde_json::Value, CallError> {
    let mut rb = client().map_err(CallError::Other)?.request(method, format!("{server}/account{path}"));
    if let Some(t) = token {
        rb = rb.bearer_auth(t);
    }
    if let Some(b) = body {
        rb = rb.json(&b);
    }
    let resp = send(rb, token.is_some()).await?;
    Ok(resp.json().await.unwrap_or(serde_json::Value::Null))
}

fn credentials(reply: &MeReply) -> Option<HostedCredentials> {
    let h = reply.hosted.as_ref()?;
    if !reply.account.subscriber || (h.agent.is_none() && h.speech.is_none()) {
        return None;
    }
    Some(HostedCredentials {
        agent: h.agent.clone(),
        speech: h.speech.clone(),
        agent_name: reply.account.agent_name.clone(),
        reply_voice: reply.account.reply_voice.clone(),
    })
}

fn differs(a: &AppConfig, b: &AppConfig) -> bool {
    serde_json::to_value(a).ok() != serde_json::to_value(b).ok()
}

async fn current_config(app: &tauri::AppHandle) -> AppConfig {
    let state = app.state::<Arc<AppState>>();
    let guard = state.config.lock().await;
    guard.data.clone()
}

/// Save settings the same way Settings does, so everything that watches them
/// (engine, TTS, agent, other windows) picks the change up.
async fn save(app: &tauri::AppHandle, cfg: AppConfig) -> Result<(), String> {
    crate::commands::save_config(app.state::<Arc<AppState>>(), app.clone(), cfg).await
}

/// Bring the settings in line with the account: apply fresh credentials in
/// hosted mode, or leave hosted mode when the account no longer allows it.
async fn reconcile(app: &tauri::AppHandle, session: &mut Session, reply: &MeReply) -> Result<(), String> {
    session.account = reply.account.clone();
    session.renewed_at = unix_now();
    let mut cfg = current_config(app).await;
    let before = cfg.clone();
    cfg.account.username = reply.account.username.clone().unwrap_or_default();
    if cfg.account.hosted_mode {
        match credentials(reply) {
            Some(creds) => {
                let own = HostedBackup::of(&cfg);
                voxctrl_config::sync_speech(&mut cfg, session.backup.get_or_insert(own), &creds);
                let offline = cfg.account.offline_fallback;
                voxctrl_config::apply_hosted(&mut cfg, &creds, offline);
            }
            None => {
                // No longer a subscriber: give the user their own settings back.
                if let Some(b) = session.backup.take() {
                    b.restore(&mut cfg);
                }
                cfg.account.hosted_mode = false;
                let _ = app.emit("account-hosted-ended", reply.account.status.clone());
            }
        }
    }
    save_session(session)?;
    let hosted = cfg.account.hosted_mode;
    if differs(&cfg, &before) {
        save(app, cfg).await?;
    }
    access_changed(app).await;
    if hosted {
        spawn_prepare_voice(app.clone());
    }
    Ok(())
}

/// Set while the model or a voice file is downloading, so renewals don't start a second.
static PREPARING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// In the background: download the Phonon model if it is missing, and the
/// reply voice (a catalog voice, or the user's own from the account). Until
/// the model is here the service's server speaks.
fn spawn_prepare_voice(app: tauri::AppHandle) {
    use std::sync::atomic::Ordering;
    if PREPARING.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        if let Err(e) = prepare_voice(&app).await {
            tracing::warn!("Account: on-device voice not ready: {e}");
        }
        PREPARING.store(false, Ordering::SeqCst);
    });
}

async fn prepare_voice(app: &tauri::AppHandle) -> Result<(), String> {
    let cfg = current_config(app).await;
    // Another engine picked under Text-to-Speech speaks: no Phonon download.
    if !cfg.account.hosted_mode || cfg.tts.engine != voxctrl_config::TtsEngine::Phonon {
        return Ok(());
    }
    let model_dir = cfg.tts.phonon.model_dir.clone();
    let voice = cfg.tts.phonon.voice.clone();
    let fresh = !voxctrl_tts::is_phonon_ready(&model_dir);
    if fresh {
        tracing::info!("Account: downloading the on-device voice model");
    }
    voxctrl_tts::download_phonon_assets(&model_dir, &voice).await.map_err(|e| format!("{e:#}"))?;
    if let Some(id) = voxctrl_tts::phonon_custom_id(&voice) {
        let session = load_session().ok_or("Signed out.")?;
        fetch_own_voice(&session, &model_dir, id).await?;
    }
    if fresh {
        let _ = app.emit("account-changed", ());
    }
    Ok(())
}

/// Download the voice file of the user's own voice `id`, unless it is here.
async fn fetch_own_voice(session: &Session, model_dir: &str, id: &str) -> Result<(), String> {
    let path = voxctrl_tts::phonon_custom_voice_path(model_dir, id);
    if path.exists() {
        return Ok(());
    }
    let resp = send(
        client()
            .map_err(|e| e.to_string())?
            .get(format!("{}/account/v1/me/voices/{id}/file", session.server))
            .bearer_auth(&session.token),
        true,
    )
    .await
    .map_err(CallError::message)?;
    let want = resp.headers().get("x-voice-sha256").and_then(|v| v.to_str().ok()).map(str::to_owned);
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    let got = sha256_hex(&bytes);
    if want.as_deref().is_some_and(|w| w != got) {
        return Err("Your voice didn't download whole. It will be tried again.".into());
    }
    let dir = path.parent().ok_or("bad voice path")?;
    tokio::fs::create_dir_all(dir).await.map_err(|e| e.to_string())?;
    let tmp = path.with_extension("part");
    tokio::fs::write(&tmp, &bytes).await.map_err(|e| e.to_string())?;
    tokio::fs::rename(&tmp, &path).await.map_err(|e| e.to_string())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

async fn status(app: &tauri::AppHandle) -> AccountStatus {
    let cfg = current_config(app).await;
    let session = load_session();
    let (problem, speech_problem) = PROBLEM.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    AccountStatus {
        server: session.as_ref().map(|s| s.server.clone()).unwrap_or_else(|| cfg.account.effective_server(&cfg.agent)),
        signed_in: session.is_some(),
        account: session.map(|s| s.account),
        hosted_mode: cfg.account.hosted_mode,
        offline_fallback: cfg.account.offline_fallback,
        problem,
        speech_problem,
    }
}

/// Whether a renewal is due by the wall clock: [`RENEW_EVERY`] since the last one.
fn renewal_due(session: &Session) -> bool {
    unix_now().saturating_sub(session.renewed_at) >= RENEW_EVERY.as_secs()
}

/// Renew now if it is due, before the agent is used: after a laptop sleeps for a day the
/// old token has run out, and this gets a fresh one before the first turn needs it.
pub async fn renew_if_due(app: &tauri::AppHandle) {
    // One is already running: it will bring the fresh token.
    if RENEWING.try_lock().is_err() {
        return;
    }
    if load_session().is_some_and(|s| renewal_due(&s)) {
        if let Err(e) = renew(app).await {
            tracing::warn!("Account: could not renew: {e}");
        }
    }
}

/// The hosted agent refused its token: renew at once (a fresh token, or a clear sign-out
/// when the session itself has ended).
pub async fn token_refused(app: &tauri::AppHandle) {
    if load_session().is_none() {
        return;
    }
    if let Err(e) = renew(app).await {
        tracing::warn!("Account: could not renew after a refused token: {e}");
    }
}

/// Ask the account for fresh details and credentials, and apply them.
async fn renew(app: &tauri::AppHandle) -> Result<(), String> {
    let _one = RENEWING.lock().await;
    let Some(mut session) = load_session() else {
        return Ok(());
    };
    match call(reqwest::Method::GET, &session.server, "/v1/me", Some(&session.token), None).await {
        Ok(v) => {
            let reply: MeReply = serde_json::from_value(v).map_err(|e| format!("Unexpected answer: {e}"))?;
            set_problem(None, reply.hosted.as_ref().and_then(|h| h.speech_error.clone()));
            reconcile(app, &mut session, &reply).await?;
            let _ = app.emit("account-changed", ());
            Ok(())
        }
        Err(CallError::SignedOut(m)) => {
            // Signed out on the server (new password, removed account). Hosted
            // mode can't continue without credentials: give the settings back.
            end_session(app, false).await?;
            set_problem(Some(format!("You were signed out: {m}")), None);
            let _ = app.emit("account-changed", ());
            Err(m)
        }
        Err(CallError::Other(m)) => {
            set_problem(Some(m.clone()), None);
            Err(m)
        }
    }
}

/// Forget the session here (and on the server when `tell_server`), putting
/// back the settings hosted mode replaced.
async fn end_session(app: &tauri::AppHandle, tell_server: bool) -> Result<(), String> {
    let session = load_session();
    let mut cfg = current_config(app).await;
    let before = cfg.clone();
    if let Some(b) = session.as_ref().and_then(|s| s.backup.clone()) {
        b.restore(&mut cfg);
    }
    cfg.account.hosted_mode = false;
    cfg.account.username = String::new();
    // The next account's words are not mixed with this one's unasked.
    cfg.features.sync_vocabulary = false;
    if let Some(s) = &session {
        // Keep the address for next time.
        cfg.account.server = s.server.clone();
        if tell_server {
            let _ = call(reqwest::Method::POST, &s.server, "/v1/logout", Some(&s.token), None).await;
        }
    }
    delete_session();
    if differs(&cfg, &before) {
        save(app, cfg).await?;
    }
    access_changed(app).await;
    Ok(())
}

/// Renew the agent token at start and every few hours (by the wall clock) while signed in.
pub fn spawn_renewal(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_RENEW_AFTER).await;
        if load_session().is_some() {
            if let Err(e) = renew(&app).await {
                tracing::warn!("Account: could not renew: {e}");
            }
        }
        loop {
            tokio::time::sleep(RENEW_CHECK).await;
            renew_if_due(&app).await;
        }
    });
}

// --- commands --------------------------------------------------------------------------------

#[tauri::command]
pub async fn account_status(app: tauri::AppHandle, refresh: Option<bool>) -> Result<AccountStatus, String> {
    if refresh.unwrap_or(false) {
        let _ = renew(&app).await;
    }
    Ok(status(&app).await)
}

#[tauri::command]
pub async fn account_sign_in(
    app: tauri::AppHandle,
    server: String,
    username: String,
    password: String,
) -> Result<AccountStatus, String> {
    let server = check_server(&server)?;
    if username.trim().is_empty() || password.is_empty() {
        return Err("Enter your username and password.".into());
    }
    let device = format!(
        "VoxCtrl on {}",
        std::env::var("HOSTNAME").ok().filter(|h| !h.is_empty()).unwrap_or_else(|| std::env::consts::OS.to_string())
    );
    let v = call(
        reqwest::Method::POST,
        &server,
        "/v1/login",
        None,
        Some(serde_json::json!({"username": username.trim(), "password": password, "device": device})),
    )
    .await
    .map_err(CallError::message)?;
    let reply: MeReply = serde_json::from_value(v).map_err(|e| format!("Unexpected answer: {e}"))?;
    let token = reply.session_token.clone().ok_or("The account server sent no session.")?;
    // A different account than before: start clean.
    if load_session().is_some() {
        end_session(&app, true).await?;
    }
    let mut session =
        Session { server: server.clone(), token, account: reply.account.clone(), backup: None, renewed_at: 0 };
    let mut cfg = current_config(&app).await;
    cfg.account.server = server;
    save(&app, cfg).await?;
    set_problem(None, reply.hosted.as_ref().and_then(|h| h.speech_error.clone()));
    reconcile(&app, &mut session, &reply).await?;
    tracing::info!("Account: signed in");
    Ok(status(&app).await)
}

#[tauri::command]
pub async fn account_sign_out(app: tauri::AppHandle) -> Result<AccountStatus, String> {
    end_session(&app, true).await?;
    set_problem(None, None);
    tracing::info!("Account: signed out");
    Ok(status(&app).await)
}

/// Turn hosted mode on (fetching fresh credentials) or off (restoring).
/// `agent_commands`: also switch Agent commands on, for "Turn on Vox AI" under
/// Settings → Vox AI Agent. Turning hosted mode off puts that back too.
#[tauri::command]
pub async fn account_set_hosted(
    app: tauri::AppHandle,
    on: bool,
    agent_commands: Option<bool>,
) -> Result<AccountStatus, String> {
    let mut session = load_session().ok_or("Sign in first.")?;
    if on {
        let v = call(reqwest::Method::GET, &session.server, "/v1/me", Some(&session.token), None)
            .await
            .map_err(CallError::message)?;
        let reply: MeReply = serde_json::from_value(v).map_err(|e| format!("Unexpected answer: {e}"))?;
        if credentials(&reply).is_none() {
            return Err(if reply.account.subscriber {
                "The service isn't offering hosted settings right now. Try again later.".into()
            } else {
                "Hosted mode is for subscribers.".into()
            });
        }
        let mut cfg = current_config(&app).await;
        if !cfg.account.hosted_mode {
            session.backup = Some(HostedBackup::of(&cfg));
            save_session(&session)?;
            cfg.account.hosted_mode = true;
            cfg.agent.enabled |= agent_commands.unwrap_or(false);
            save(&app, cfg).await?;
        }
        set_problem(None, reply.hosted.as_ref().and_then(|h| h.speech_error.clone()));
        reconcile(&app, &mut session, &reply).await?;
    } else {
        let mut cfg = current_config(&app).await;
        if let Some(b) = session.backup.take() {
            b.restore(&mut cfg);
        }
        cfg.account.hosted_mode = false;
        save_session(&session)?;
        save(&app, cfg).await?;
        // The agent is for the service: switching it off locks the agent.
        access_changed(&app).await;
    }
    Ok(status(&app).await)
}

#[tauri::command]
pub async fn account_set_offline_fallback(app: tauri::AppHandle, on: bool) -> Result<AccountStatus, String> {
    let mut cfg = current_config(&app).await;
    cfg.account.offline_fallback = on;
    // Only the service's dictation: the user's own engine keeps its own fallback.
    if cfg.account.hosted_mode && !cfg.account.own_speech_engine && !cfg.account.speech_not_offered {
        cfg.engine.remote_openai.fallback =
            if on { voxctrl_config::FallbackChoice::Parakeet } else { voxctrl_config::FallbackChoice::None };
    }
    save(&app, cfg).await?;
    Ok(status(&app).await)
}

/// Rename the agent on the account (shared with the user's other apps) and here.
#[tauri::command]
pub async fn account_set_agent_name(app: tauri::AppHandle, name: String) -> Result<AccountStatus, String> {
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("The agent's name must be 1-40 characters.".into());
    }
    let mut session = load_session().ok_or("Sign in first.")?;
    call(
        reqwest::Method::PUT,
        &session.server,
        "/v1/me/agent-name",
        Some(&session.token),
        Some(serde_json::json!({ "name": name })),
    )
    .await
    .map_err(CallError::message)?;
    session.account.agent_name = name.clone();
    save_session(&session)?;
    let mut cfg = current_config(&app).await;
    cfg.agent.name = name;
    save(&app, cfg).await?;
    Ok(status(&app).await)
}

/// Change the account's password. Other apps signed in to it are signed out.
#[tauri::command]
pub async fn account_change_password(current: String, new: String) -> Result<(), String> {
    let session = load_session().ok_or("Sign in first.")?;
    call(
        reqwest::Method::POST,
        &session.server,
        "/v1/me/password",
        Some(&session.token),
        Some(serde_json::json!({ "current": current, "new": new })),
    )
    .await
    .map(|_| ())
    .map_err(CallError::message)
}

// --- reply voices ------------------------------------------------------------------------------

/// The account's own voices and reply voice: `{reply_voice, cloning, max, voices: [...]}`.
#[tauri::command]
pub async fn account_voices() -> Result<serde_json::Value, String> {
    let session = load_session().ok_or("Sign in first.")?;
    call(reqwest::Method::GET, &session.server, "/v1/me/voices", Some(&session.token), None)
        .await
        .map_err(CallError::message)
}

/// Largest recording sent to make a voice (the account takes up to 8 MB).
const MAX_RECORDING_BYTES: u64 = 8 * 1024 * 1024;

/// Make a voice of the user's own from a recording, through the account
/// service, and make it the reply voice. `consent`: the user confirmed it is
/// their voice or the speaker agreed. The recording goes to the account
/// service (which has Gradium make the voice) and is not kept.
#[tauri::command]
pub async fn account_make_voice(
    app: tauri::AppHandle,
    path: String,
    name: String,
    consent: bool,
) -> Result<serde_json::Value, String> {
    if !consent {
        return Err("Confirm that this is your voice, or that the speaker agreed to it being copied.".into());
    }
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("Give the voice a name of 1 to 40 characters.".into());
    }
    let meta = tokio::fs::metadata(&path).await.map_err(|e| format!("Can't read the recording: {e}"))?;
    if meta.len() > MAX_RECORDING_BYTES {
        return Err("The recording is too large. Use a clip under 8 MB (20 seconds is plenty).".into());
    }
    let audio = tokio::fs::read(&path).await.map_err(|e| format!("Can't read the recording: {e}"))?;
    let session = load_session().ok_or("Sign in first.")?;
    let resp = send(
        reqwest::Client::builder()
            // Gradium takes a while to make the voice.
            .timeout(Duration::from_secs(180))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("VoxCtrl/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| e.to_string())?
            .post(format!("{}/account/v1/me/voices", session.server))
            .query(&[("name", name.as_str()), ("consent", "true")])
            .bearer_auth(&session.token)
            .header(reqwest::header::CONTENT_TYPE, "audio/wav")
            .body(audio),
        true,
    )
    .await
    .map_err(CallError::message)?;
    let made: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let setting = made["setting"].as_str().unwrap_or_default().to_string();
    if !setting.is_empty() {
        account_set_reply_voice(app, setting).await?;
    }
    account_voices().await
}

/// Remove one of the user's own voices from the account (and this computer).
#[tauri::command]
pub async fn account_delete_voice(app: tauri::AppHandle, id: String) -> Result<serde_json::Value, String> {
    if voxctrl_tts::phonon_custom_id(&format!("{}{id}", voxctrl_tts::PHONON_CUSTOM_PREFIX)).is_none() {
        return Err("No such voice.".into());
    }
    let session = load_session().ok_or("Sign in first.")?;
    let v = call(reqwest::Method::DELETE, &session.server, &format!("/v1/me/voices/{id}"), Some(&session.token), None)
        .await
        .map_err(CallError::message)?;
    let mut cfg = current_config(&app).await;
    let _ = std::fs::remove_file(voxctrl_tts::phonon_custom_voice_path(&cfg.tts.phonon.model_dir, &id));
    if cfg.tts.phonon.voice == format!("{}{id}", voxctrl_tts::PHONON_CUSTOM_PREFIX) {
        cfg.tts.phonon.voice = "default".into();
        save(&app, cfg).await?;
    }
    Ok(v)
}

/// Set the reply voice on the account (it follows the user to their other
/// apps) and here, and fetch it for this computer.
#[tauri::command]
pub async fn account_set_reply_voice(app: tauri::AppHandle, voice: String) -> Result<AccountStatus, String> {
    let voice = voice.trim().to_string();
    let mut session = load_session().ok_or("Sign in first.")?;
    let v = call(
        reqwest::Method::PUT,
        &session.server,
        "/v1/me/reply-voice",
        Some(&session.token),
        Some(serde_json::json!({ "voice": voice })),
    )
    .await
    .map_err(CallError::message)?;
    let saved = v["reply_voice"].as_str().unwrap_or_default().to_string();
    session.account.reply_voice = saved.clone();
    save_session(&session)?;
    let mut cfg = current_config(&app).await;
    if cfg.account.hosted_mode {
        cfg.tts.phonon.voice = if saved.is_empty() { "default".into() } else { saved };
        save(&app, cfg).await?;
        spawn_prepare_voice(app.clone());
    }
    Ok(status(&app).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_agent_needs_no_account_vox_ai_does() {
        // Hosted mode off: your own Hermes, VoxCtrl server or agent address,
        // signed in or not.
        assert!(agent_ok(false, false));
        // Hosted mode on: the agent is Vox AI, for a signed-in subscriber.
        assert!(agent_ok(true, true));
        assert!(!agent_ok(true, false));
    }

    #[test]
    fn only_encrypted_servers_take_a_password() {
        assert_eq!(check_server("https://vox.example.com/v1").as_deref(), Ok("https://vox.example.com"));
        assert!(check_server("http://vox.example.com").is_err());
        assert!(check_server("http://127.0.0.1:8091").is_ok());
        assert!(check_server("").is_err());
    }

    #[test]
    fn credentials_only_for_subscribers() {
        let mut r: MeReply = serde_json::from_value(serde_json::json!({
            "account": {"username": "ada", "subscriber": true, "agent_name": "Jarvis", "status": "active"},
            "hosted": {"agent": {"url": "https://a", "token": "t", "expires_at": "x", "trust_test_attestation": true},
                       "speech": {"url": "https://s/v1", "key": "vxu_1", "fingerprint": null}}
        }))
        .unwrap();
        let c = credentials(&r).unwrap();
        assert_eq!(c.agent_name, "Jarvis");
        assert_eq!(c.reply_voice, "", "no reply voice: the model's own");
        assert_eq!(c.speech.unwrap().key.as_deref(), Some("vxu_1"));
        r.account.subscriber = false;
        assert!(credentials(&r).is_none());
        let paused: MeReply =
            serde_json::from_value(serde_json::json!({"account": {"subscriber": false}, "hosted": null})).unwrap();
        assert!(credentials(&paused).is_none());
    }
}
