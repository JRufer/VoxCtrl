//! Remote agent commands (Settings → Vox AI Agent → Connection): while signed in
//! to a VoxCtrl account with the switch on, this computer takes commands from
//! the account's phone. See docs/agents.md, "Remote agent commands".
//!
//! It tells the account server which targets the agent may use here (the ones
//! ticked under "Targets … may use on this computer", by id and label, never
//! what they run), then keeps one request open asking for work. The agent on
//! the phone can offer those targets; once the user says yes on the phone, the
//! command arrives here, runs as a local action would, and the outcome goes
//! back to the phone.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use voxctrl_agent::{hosted, LocalTarget};

use crate::state::AppState;

/// How long one request for work stays open on the server.
const WAIT_SECS: u64 = 25;
/// How often the switch and the sign-in are looked at while off.
const IDLE: Duration = Duration::from_secs(5);
/// First wait after a failure; doubles up to [`MAX_BACKOFF`].
const BACKOFF: Duration = Duration::from_secs(5);
const MAX_BACKOFF: Duration = Duration::from_secs(60);

/// What Settings shows under the switch.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct RemoteStatus {
    /// `off`, `connected` or `problem`.
    pub state: &'static str,
    /// Targets offered to the phone, while connected.
    pub targets: usize,
    /// What went wrong, for `problem`.
    pub message: Option<String>,
}

static STATUS: std::sync::Mutex<Option<RemoteStatus>> = std::sync::Mutex::new(None);

fn set_status(state: &'static str, targets: usize, message: Option<String>) {
    let s = RemoteStatus { state, targets, message };
    let mut g = STATUS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if g.as_ref() != Some(&s) {
        *g = Some(s);
        if let Some(app) = crate::window::get_app_handle() {
            let _ = tauri::Emitter::emit(&app, "remote-commands-changed", ());
        }
    }
}

#[tauri::command]
pub fn remote_commands_status() -> RemoteStatus {
    STATUS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().unwrap_or(RemoteStatus {
        state: "off",
        targets: 0,
        message: None,
    })
}

#[derive(Debug, Deserialize)]
struct Command {
    id: String,
    target: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    from: String,
}

#[derive(Debug, Deserialize)]
struct Commands {
    #[serde(default)]
    commands: Vec<Command>,
}

enum Failure {
    /// 409 on a poll: the server doesn't know this computer takes commands
    /// (it restarted): send the targets again.
    NotAnnounced,
    /// 401: the session is gone; the account's own renewal signs out.
    SignedOut,
    /// 400 or 413: refused for what was sent, such as too many targets.
    Refused(u16, String),
    Other(String),
}

fn client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(WAIT_SECS + 20))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("VoxCtrl/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()
}

async fn call(
    http: &reqwest::Client,
    method: reqwest::Method,
    server: &str,
    token: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> Result<serde_json::Value, Failure> {
    let mut rb = http.request(method, format!("{server}/account/v1/me/remote{path}")).bearer_auth(token);
    if let Some(b) = body {
        rb = rb.json(&b);
    }
    let resp = rb.send().await.map_err(|e| {
        Failure::Other(if e.is_connect() {
            "Couldn't reach the account server.".into()
        } else {
            format!("Couldn't reach the account server: {e}")
        })
    })?;
    let status = resp.status();
    let v: serde_json::Value = resp.json().await.unwrap_or(serde_json::Value::Null);
    if status.is_success() {
        return Ok(v);
    }
    match status.as_u16() {
        401 => Err(Failure::SignedOut),
        409 => Err(Failure::NotAnnounced),
        404 => Err(Failure::Other("The account server doesn't offer remote agent commands yet.".into())),
        code => {
            let message = v
                .pointer("/error/message")
                .and_then(|m| m.as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("The account server answered HTTP {code}."));
            Err(if matches!(code, 400 | 413) { Failure::Refused(code, message) } else { Failure::Other(message) })
        }
    }
}

/// Tell the account server which targets the phone may use here. One from
/// before long lists refuses them whole, so it gets the first ones instead.
/// Returns how many it took.
async fn announce(
    http: &reqwest::Client,
    server: &str,
    token: &str,
    targets: &[LocalTarget],
) -> Result<usize, Failure> {
    let put = |some: &[LocalTarget]| {
        let body = serde_json::json!({"targets": some});
        call(http, reqwest::Method::PUT, server, token, "/pc", Some(body))
    };
    let all = hosted::clean_targets(targets);
    match put(&all).await {
        Ok(_) => Ok(all.len()),
        Err(Failure::Refused(status, _)) if hosted::may_be_too_many(status, all.len()) => {
            put(&all[..hosted::OLD_MAX_TARGETS]).await?;
            tracing::info!("Remote agent commands: the account server takes {} targets", hosted::OLD_MAX_TARGETS);
            Ok(hosted::OLD_MAX_TARGETS)
        }
        Err(f) => Err(f),
    }
}

/// Run the loop for the life of the app.
pub fn spawn(state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        let Some(http) = client() else {
            tracing::warn!("Remote agent commands: no HTTP client");
            return;
        };
        // (server, token, targets) the server was last told about.
        let mut announced: Option<(String, String, Vec<LocalTarget>)> = None;
        // How many of those it took.
        let mut taken = 0;
        let mut backoff = BACKOFF;
        loop {
            let cfg = state.config.lock().await.data.agent.clone();
            let session = crate::account::session_credentials();
            let Some((server, token)) = session.filter(|_| cfg.remote_commands) else {
                if let Some((server, token, _)) = announced.take() {
                    // Best effort: the server forgets a silent computer anyway.
                    let _ = call(&http, reqwest::Method::DELETE, &server, &token, "/pc", None).await;
                    tracing::info!("Remote agent commands: off");
                }
                set_status("off", 0, None);
                tokio::time::sleep(IDLE).await;
                continue;
            };
            let targets = crate::agent::offered_targets(&state, &cfg).await;
            let current =
                announced.as_ref().is_some_and(|(s, t, offered)| *s == server && *t == token && *offered == targets);
            if !current {
                match announce(&http, &server, &token, &targets).await {
                    Ok(n) => {
                        tracing::info!("Remote agent commands: taking commands for {n} target(s)");
                        taken = n;
                        announced = Some((server.clone(), token.clone(), targets.clone()));
                    }
                    Err(f) => {
                        fail(f, &mut announced, &mut backoff).await;
                        continue;
                    }
                }
            }
            set_status("connected", taken, None);
            match call(&http, reqwest::Method::GET, &server, &token, &format!("/pc/commands?wait={WAIT_SECS}"), None)
                .await
            {
                Ok(v) => {
                    backoff = BACKOFF;
                    let got: Commands = serde_json::from_value(v).unwrap_or(Commands { commands: Vec::new() });
                    for c in got.commands {
                        let (ok, output) = crate::agent::run_for_phone(&state, &c.target, &c.text, &c.from).await;
                        let body = serde_json::json!({"ok": ok, "output": output});
                        let path = format!("/pc/commands/{}/result", c.id);
                        if let Err(Failure::Other(m) | Failure::Refused(_, m)) =
                            call(&http, reqwest::Method::POST, &server, &token, &path, Some(body)).await
                        {
                            tracing::warn!("Remote agent commands: the outcome did not reach the phone: {m}");
                        }
                    }
                }
                Err(f) => fail(f, &mut announced, &mut backoff).await,
            }
        }
    });
}

async fn fail(f: Failure, announced: &mut Option<(String, String, Vec<LocalTarget>)>, backoff: &mut Duration) {
    match f {
        Failure::NotAnnounced => {
            *announced = None;
            return;
        }
        Failure::SignedOut => {
            *announced = None;
            set_status("problem", 0, Some("You were signed out. Sign in again under Account.".into()));
        }
        Failure::Other(m) | Failure::Refused(_, m) => {
            tracing::warn!("Remote agent commands: {m}");
            set_status("problem", 0, Some(m));
        }
    }
    tokio::time::sleep(*backoff).await;
    *backoff = (*backoff * 2).min(MAX_BACKOFF);
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::routing::put;
    use axum::{Json, Router};

    type Seen = Arc<std::sync::Mutex<Vec<usize>>>;

    /// An account server that refuses more than `max` targets, as voxops does.
    async fn account_server(max: usize) -> (String, Seen) {
        let seen = Seen::default();
        let app = Router::new()
            .route(
                "/account/v1/me/remote/pc",
                put(move |State(seen): State<Seen>, Json(body): Json<serde_json::Value>| async move {
                    let n = body["targets"].as_array().unwrap().len();
                    seen.lock().unwrap().push(n);
                    if n > max {
                        let message = format!("At most {max} targets can be offered.");
                        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error": {"message": message}})));
                    }
                    (StatusCode::OK, Json(serde_json::json!({"targets": n})))
                }),
            )
            .with_state(seen.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, seen)
    }

    fn targets(n: usize) -> Vec<LocalTarget> {
        (0..n).map(|i| LocalTarget { name: format!("t{i}"), description: String::new() }).collect()
    }

    #[tokio::test]
    async fn an_older_account_server_gets_the_first_targets_instead_of_none() {
        let http = client().unwrap();
        for (max, ticked, sent, taken) in
            [(512, 300, vec![300], 300), (32, 300, vec![300, 32], 32), (32, 5, vec![5], 5)]
        {
            let (url, seen) = account_server(max).await;
            assert_eq!(announce(&http, &url, "token", &targets(ticked)).await.ok(), Some(taken));
            assert_eq!(*seen.lock().unwrap(), sent);
        }
    }

    #[tokio::test]
    async fn another_refusal_is_not_asked_again() {
        let (url, seen) = account_server(3).await;
        let refused = announce(&client().unwrap(), &url, "token", &targets(5)).await;
        assert!(matches!(refused, Err(Failure::Refused(400, _))));
        assert_eq!(*seen.lock().unwrap(), [5]);
    }
}
