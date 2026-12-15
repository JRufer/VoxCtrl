//! Voice conversations with an AI agent ("Hey Vox, send this to Hermes"):
//! deciding which dictations are meant for the agent, running the turn,
//! showing it on the overlay, speaking the reply and holding the reply window
//! open afterwards. See docs/agents.md.
//!
//! The turn itself runs either on the VoxCtrl server (which holds the agent's
//! address and key, and the conversation your other devices share) or, with
//! "Use the VoxCtrl server" off, straight on the agent from this app.
//!
//! Nothing said to the agent or by it is logged: lengths and outcomes only.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::Emitter;
use voxctrl_agent::{
    Agent, AgentLink, Deliver, FieldAccess, FieldContext, LocalTarget, Marked, MarkerState, RemoteAgent,
    SentenceBuffer, TurnEvent,
};
use voxctrl_inject::FocusedField;
use voxctrl_routing::{
    parse_agent_command, parse_field_command, parse_field_command_after_wake_word, parse_yes_no, AgentCommand,
    FieldCommand, OutputTarget, WakeWords,
};

use crate::state::AppState;

/// How long an approval waits for a spoken yes or no once it has been read
/// out. Silence is a no.
const APPROVAL_WAIT: Duration = Duration::from_secs(20);
/// What is said after a rewrite has been read out, and again when the answer
/// was neither yes nor no. The same words as VoxCtrl Keys.
const SAY_YES_TO_USE_IT: &str = "Say yes to put it in your text, or no to keep yours.";
/// How long an error stays on the overlay.
const ERROR_SHOWN: Duration = Duration::from_secs(8);
/// The overlay card keeps at most this much of a reply; the rest is spoken.
const CARD_CHARS: usize = 600;

/// What the overlay shows for the agent, sent as the `agent-card` event
/// (`null` takes the card away).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AgentCard {
    /// `sent`, `working`, `replying`, `approval`, `reply` (the reply window
    /// is open), `done` (a pinned reply), `typing` (text for the cursor is
    /// arriving), `typed` (it was typed) or `error`.
    pub phase: &'static str,
    /// The agent's name.
    pub agent: String,
    /// The reply so far, the command awaiting approval, or the error.
    pub text: String,
    /// The tool in use while `working`.
    pub detail: String,
    /// Seconds the reply window stays open, while `reply`.
    pub reply_window_secs: u32,
}

/// What a dictation turned out to mean for the agent.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Send {
        text: String,
        new_conversation: bool,
    },
    /// "Type that": type the agent's last reply at the cursor as it is.
    TypeLast,
    /// "Type a shorter version": ask the agent for text and type it at the cursor.
    Type {
        request: String,
        new_conversation: bool,
    },
    /// "Make it more formal": send the focused field's text (or only what
    /// the agent typed last, unless `whole`) to be rewritten.
    Rewrite {
        request: String,
        whole: bool,
    },
    Approve(bool),
    /// Something other than yes or no was said while an approval waits.
    ApprovalUnclear,
    /// Yes or no to a rewrite waiting to go into the field.
    AnswerRewrite(bool),
    /// Something other than yes or no was said while a rewrite waits.
    RewriteUnclear,
    Stop,
    End,
}

struct PendingApproval {
    run_id: String,
    request_id: Option<String>,
    generation: Option<i64>,
}

/// A hosted agent's request to send text to one of this computer's targets.
/// It runs only once its approval is answered yes.
#[derive(Debug, Clone, PartialEq)]
struct PendingLocalAction {
    run_id: String,
    request_id: String,
    target: String,
    text: String,
}

/// A rewrite read out and waiting for a yes before it goes into the field.
struct PendingRewrite {
    field: FocusedField,
    /// What it replaces; the whole field when `None`.
    target: Option<String>,
    text: String,
}

/// The field a rewrite turn is for, and what in it the rewrite replaces.
struct Rewriting {
    field: FocusedField,
    target: Option<String>,
}

/// A rewrite the agent asked for (`[[rewrite]]`), with the field as it was then.
struct AskedRewrite {
    request: String,
    whole: bool,
    field: Option<FocusedField>,
}

#[derive(Default)]
struct Inner {
    /// The connection in use and the settings it was built from.
    link: Option<(String, AgentLink)>,
    /// The agent's name once a server has told us; the configured one until then.
    name: Option<String>,
    /// Goes up with every turn, so a finished turn's timers know to stand down.
    turn: u64,
    run_id: Option<String>,
    approval: Option<PendingApproval>,
    local_action: Option<PendingLocalAction>,
    reply_open: bool,
    /// The agent's last reply (or the last text typed for it), for "type that".
    last_reply: Option<String>,
    /// What the agent last put into a field: "make it shorter" means this.
    last_typed: Option<String>,
    pending_rewrite: Option<PendingRewrite>,
    /// The agent answered `[[rewrite]]`: the rewrite turn to send next.
    asked_rewrite: Option<AskedRewrite>,
    card: Option<AgentCard>,
    stops: u8,
}

#[derive(Default)]
pub struct AgentService {
    inner: std::sync::Mutex<Inner>,
}

impl AgentService {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether the overlay has an agent card to show.
    pub fn card_active(&self) -> bool {
        self.lock().card.is_some()
    }

    /// The card now on screen, for an overlay window that has just appeared.
    pub fn card(&self) -> Option<AgentCard> {
        self.lock().card.clone()
    }

    fn turn(&self) -> u64 {
        self.lock().turn
    }

    fn set_card(&self, card: Option<AgentCard>) {
        self.lock().card = card.clone();
        if let Some(app) = crate::window::get_app_handle() {
            let _ = app.emit("agent-card", card);
        }
    }

    /// Take a pinned reply off the overlay: an ordinary dictation has begun.
    pub fn dismiss_pinned(&self) {
        let pinned = self.lock().card.as_ref().is_some_and(|c| c.phase == "done");
        if pinned {
            self.set_card(None);
        }
    }

    /// The wake phrases for these settings: "Hey" and the agent's name (the
    /// name its server gave it, else the one set, else "Vox"), and "Vox
    /// Control". With the agent off, "Hey Vox" and "Vox Control".
    pub fn wake_words(&self, cfg: &voxctrl_config::AgentConfig) -> WakeWords {
        if !cfg.enabled {
            return WakeWords::default();
        }
        // Through a server, the server's name for its agent once it has been
        // asked; otherwise the setting, which takes effect as soon as it is saved.
        let from_server = if cfg.on_server { self.lock().name.clone() } else { None };
        let name = from_server.unwrap_or_else(|| cfg.name.clone());
        WakeWords::new(&name, &cfg.also_heard_as)
    }

    /// Make these settings' wake phrases the ones every voice command is
    /// matched against: target commands, early command detection and the
    /// speech engine's prompt read them from `voxctrl-routing`.
    pub fn refresh_wake_words(&self, cfg: &voxctrl_config::AgentConfig) -> WakeWords {
        let wake = self.wake_words(cfg);
        voxctrl_routing::set_wake_words(wake.clone());
        wake
    }

    /// What `transcript` means for the agent, or `None` when it is ordinary
    /// dictation or a command for something else, such as one of `targets`
    /// ("Hey Carl, notes, buy milk").
    pub fn intercept(
        &self,
        cfg: &voxctrl_config::AgentConfig,
        speaking: bool,
        transcript: &str,
        targets: &[OutputTarget],
    ) -> Option<Action> {
        let wake = self.refresh_wake_words(cfg);
        if !cfg.enabled || transcript.trim().is_empty() {
            return None;
        }
        let inner = self.lock();
        let name = wake.name().to_string();
        if inner.approval.is_some() {
            if let Some(yes) = parse_yes_no(transcript) {
                return Some(Action::Approve(yes));
            }
        }
        if inner.pending_rewrite.is_some() {
            if let Some(yes) = parse_yes_no(transcript) {
                return Some(Action::AnswerRewrite(yes));
            }
        }
        let typed = inner.last_typed.is_some();
        // "Hey Carl, type that": the last reply, at the cursor.
        if parse_field_command_after_wake_word(transcript, &wake).is_some() {
            return Some(Action::TypeLast);
        }
        let names = voxctrl_routing::target_names(targets);
        match parse_agent_command(transcript, &wake, &names) {
            // "Hey Carl, stop" belongs to the agent only while it has the floor.
            Some(AgentCommand::Stop) => (inner.card.is_some() || speaking).then_some(Action::Stop),
            Some(AgentCommand::End) => Some(Action::End),
            Some(AgentCommand::Send { text, new_conversation }) => {
                Some(for_agent(text, new_conversation, &name, typed))
            }
            Some(AgentCommand::Reply { text }) => Some(for_agent(text, false, &name, typed)),
            None => {
                // No wake phrase at all: inside the reply window that is a reply.
                let plain = voxctrl_routing::after_wake_word(transcript, &wake).is_none();
                if !plain {
                    None
                } else if inner.approval.is_some() {
                    Some(Action::ApprovalUnclear)
                } else if inner.pending_rewrite.is_some() {
                    Some(Action::RewriteUnclear)
                } else if inner.reply_open {
                    Some(for_agent(transcript.trim().to_string(), false, &name, typed))
                } else {
                    None
                }
            }
        }
    }

    /// The connection for these settings, built on first use and again when
    /// the settings change. The error is in words for the person.
    pub(crate) async fn link(&self, cfg: &voxctrl_config::AppConfig) -> Result<AgentLink, String> {
        let server = &cfg.engine.remote_openai;
        let key = if cfg.agent.on_server {
            format!("server|{}|{:?}|{:?}", server.endpoint, server.api_key, server.tls_fingerprint)
        } else {
            format!(
                "direct|{}|{}|{}|{}|{:?}|{}|{}|{}",
                cfg.agent.allow_test_attestation,
                cfg.agent.name,
                cfg.agent.kind,
                cfg.agent.url,
                cfg.agent.api_key,
                cfg.agent.instructions,
                cfg.agent.timeout_secs,
                cfg.agent.idle_minutes
            )
        };
        if let Some((built_from, link)) = self.lock().link.clone() {
            if built_from == key {
                return Ok(link);
            }
        }
        let link = if cfg.agent.on_server {
            let remote =
                RemoteAgent::connect(&server.endpoint, server.api_key.as_deref(), server.tls_fingerprint.as_deref())
                    .await?
                    .with_client_id(&voxctrl_tts::remote::default_client_id());
            AgentLink::Server(Arc::new(remote))
        } else {
            let settings = voxctrl_agent::AgentConfig {
                kind: cfg.agent.kind.clone(),
                name: cfg.agent.name.clone(),
                url: cfg.agent.url.clone(),
                api_key: cfg.agent.api_key.clone().unwrap_or_default(),
                instructions: cfg.agent.instructions.clone(),
                timeout_secs: cfg.agent.timeout_secs,
                idle_minutes: cfg.agent.idle_minutes,
                allow_test_attestation: cfg.agent.allow_test_attestation,
                key_dir: Some(agent_key_dir()),
            };
            AgentLink::Direct(Arc::new(Agent::prepare(&settings).await.map_err(|e| format!("{e:#}"))?))
        };
        let mut inner = self.lock();
        inner.name = Some(link.name().to_string());
        inner.link = Some((key, link.clone()));
        Ok(link)
    }
}

/// Where this computer keeps its device key for a hosted agent's sealed
/// sessions (never the account's data key, which is only ever in memory).
fn agent_key_dir() -> std::path::PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| std::path::PathBuf::from(".")).join("voxctrl").join("agent")
}

/// A message for the agent, unless it asks for text in the field ("type
/// that", "type a shorter version", "make it more formal"). `typed`: the
/// agent has put text in a field, which "it" can mean. Rewrites need the
/// field read, which only Linux can do (docs/agents.md, "The text field").
fn for_agent(text: String, new_conversation: bool, name: &str, typed: bool) -> Action {
    match parse_field_command(&text, name, typed, CAN_READ_FIELDS) {
        Some(FieldCommand::TypeLast) => Action::TypeLast,
        Some(FieldCommand::Type { request }) => Action::Type { request, new_conversation },
        Some(FieldCommand::Rewrite { request, whole }) => Action::Rewrite { request, whole },
        None => Action::Send { text, new_conversation },
    }
}

/// Whether this platform can read the focused text field at all.
const CAN_READ_FIELDS: bool = cfg!(target_os = "linux");

/// What a turn sends of the focused field ("finish this for me" continues
/// it): nothing when it is empty.
fn field_context(field: Option<&FocusedField>) -> Option<FieldContext> {
    field.filter(|f| !f.text.trim().is_empty()).map(|f| FieldContext { text: f.text.clone(), cursor: f.cursor })
}

/// The agent's text as it goes into a field: no surrounding blank lines or
/// quotation marks it wrapped the whole thing in.
fn typeable(text: &str) -> String {
    let trimmed = text.trim();
    for (open, close) in [('"', '"'), ('“', '”'), ('\'', '\''), ('`', '`')] {
        if let Some(inner) = trimmed.strip_prefix(open).and_then(|t| t.strip_suffix(close)) {
            if !inner.contains(open) && !inner.contains(close) {
                return inner.trim().to_string();
            }
        }
    }
    trimmed.to_string()
}

fn card(phase: &'static str, agent: &str, text: &str) -> AgentCard {
    AgentCard {
        phase,
        agent: agent.to_string(),
        text: tail(text, CARD_CHARS),
        detail: String::new(),
        reply_window_secs: 0,
    }
}

/// The end of `text`, cut at a word, when it is longer than the card holds.
fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let cut: String = text.chars().skip(count - max).collect();
    match cut.split_once(char::is_whitespace) {
        Some((_, rest)) => format!("…{rest}"),
        None => cut,
    }
}

async fn speak(state: &AppState, speak_replies: bool, agent: &str, text: &str) {
    if !speak_replies || text.trim().is_empty() {
        return;
    }
    if let Some(tts) = state.tts_handle.lock().await.as_ref() {
        tts.speak_utterance(voxctrl_tts::Utterance {
            text: text.to_string(),
            voice: None,
            source_label: Some(agent.to_string()),
        });
    }
}

async fn stop_speech(state: &AppState) {
    if let Some(tts) = state.tts_handle.lock().await.as_ref() {
        tts.stop();
    }
}

/// Wait for the reply to finish being spoken, as long as `turn` is still the
/// current one. False when another turn took over meanwhile.
async fn speech_finished(state: &AppState, turn: u64) -> bool {
    // The speaking flag rises a moment after the text is queued.
    tokio::time::sleep(Duration::from_millis(700)).await;
    while state.is_speaking() {
        if state.agent.turn() != turn {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    state.agent.turn() == turn
}

/// Carry out what a dictation meant. Returns at once; the work runs on `rt`.
pub fn act(state: Arc<AppState>, rt: &tokio::runtime::Handle, action: Action) {
    rt.spawn(async move {
        match action {
            Action::Send { text, new_conversation } => converse(state, text, new_conversation, Deliver::Speak).await,
            Action::Type { request, new_conversation } => {
                converse(state, request, new_conversation, Deliver::Type).await
            }
            Action::Rewrite { request, whole } => {
                let field = voxctrl_inject::read_focused_field().await;
                rewrite_field(state, request, whole, field).await
            }
            Action::AnswerRewrite(yes) => answer_rewrite(&state, yes).await,
            Action::RewriteUnclear => {
                let cfg = state.config.lock().await.data.agent.clone();
                let name = state.agent.lock().name.clone().unwrap_or(cfg.name);
                speak(&state, cfg.speak_replies, &name, SAY_YES_TO_USE_IT).await;
            }
            Action::TypeLast => type_last(&state).await,
            Action::Approve(yes) => answer_approval(&state, yes, "").await,
            Action::ApprovalUnclear => {
                let cfg = state.config.lock().await.data.agent.clone();
                let name = state.agent.lock().name.clone().unwrap_or(cfg.name);
                speak(&state, cfg.speak_replies, &name, "Say yes to approve, or no to deny.").await;
            }
            Action::Stop => stop(&state).await,
            Action::End => end(&state).await,
        }
    });
}

/// Stop the reply being spoken; asked again, or with nothing being spoken,
/// stop the agent's run too.
pub async fn stop(state: &AppState) {
    let was_speaking = state.is_speaking();
    stop_speech(state).await;
    let (run, link) = {
        let mut inner = state.agent.lock();
        inner.stops = inner.stops.saturating_add(1);
        let stop_run = !was_speaking || inner.stops >= 2;
        (stop_run.then(|| inner.run_id.clone()).flatten(), inner.link.as_ref().map(|(_, l)| l.clone()))
    };
    if let (Some(run_id), Some(link)) = (run, link) {
        tracing::info!("Agent: stopping the run on request");
        if let Err(e) = link.stop(&run_id).await {
            tracing::warn!("Agent: the run could not be stopped: {e}");
        }
    }
}

/// Close the reply window and end the conversation.
pub async fn end(state: &AppState) {
    stop_speech(state).await;
    let link = {
        let mut inner = state.agent.lock();
        inner.turn += 1;
        inner.reply_open = false;
        inner.approval = None;
        inner.local_action = None;
        inner.pending_rewrite = None;
        inner.run_id = None;
        inner.link.as_ref().map(|(_, l)| l.clone())
    };
    state.agent.set_card(None);
    if let Some(link) = link {
        if let Err(e) = link.end_conversation().await {
            tracing::warn!("Agent: the conversation could not be ended: {e}");
        }
    }
}

async fn answer_approval(state: &AppState, approve: bool, why: &str) {
    let (pending, link, name, local) = {
        let mut inner = state.agent.lock();
        let pending = inner.approval.take();
        // The local action this approval is for, if any: it runs only on a yes.
        let local = match (&pending, inner.local_action.take()) {
            (Some(p), Some(a)) if p.request_id.as_deref() == Some(a.request_id.as_str()) => Some(a),
            (_, other) => {
                inner.local_action = other;
                None
            }
        };
        (pending, inner.link.as_ref().map(|(_, l)| l.clone()), inner.name.clone().unwrap_or_default(), local)
    };
    let (Some(pending), Some(link)) = (pending, link) else { return };
    tracing::info!("Agent: approval {}{why}", if approve { "given" } else { "denied" });
    let outcome =
        link.answer_approval(&pending.run_id, pending.request_id.as_deref(), pending.generation, approve).await;
    let mut working = card("working", &name, "");
    working.detail = match (&outcome, approve) {
        (Ok(()), true) => "Approved".into(),
        (Ok(()), false) => "Denied".into(),
        (Err(e), _) => format!("The answer did not reach {name}: {e}"),
    };
    if let (Ok(()), true, Some(action)) = (&outcome, approve, local) {
        working.detail = run_local_action(state, &link, &action).await;
    }
    state.agent.set_card(Some(working));
}

/// The targets on this computer a hosted agent may ask to use: the allowed
/// ones that exist, by id and label. What they run stays here.
async fn offered_targets(state: &AppState, cfg: &voxctrl_config::AgentConfig) -> Vec<LocalTarget> {
    if cfg.local_targets.is_empty() {
        return Vec::new();
    }
    state
        .router
        .target_labels()
        .await
        .into_iter()
        .filter(|(id, _)| cfg.local_targets.contains(id))
        .map(|(name, description)| LocalTarget { name, description })
        .collect()
}

/// Send the approved text to the target, then tell the agent how it went.
/// A target that is no longer allowed is refused, whatever the agent asks.
/// Returns what the card says.
async fn run_local_action(state: &AppState, link: &AgentLink, action: &PendingLocalAction) -> String {
    let allowed = state.config.lock().await.data.agent.local_targets.contains(&action.target);
    let (ok, output) = if !allowed {
        (false, format!("The target '{}' is not one the agent may use on this computer.", action.target))
    } else {
        let result = state.router.deliver_direct(&action.target, &action.text).await;
        match (result.success, result.error) {
            (true, _) => (true, format!("Sent to {}.", action.target)),
            (false, error) => (false, error.unwrap_or_else(|| format!("{} did not take the text.", action.target))),
        }
    };
    // Whether it worked and where, never the words.
    tracing::info!("Agent: local action on '{}' {}", action.target, if ok { "done" } else { "failed" });
    match link.send_tool_result(&action.run_id, &action.request_id, ok, &output).await {
        Ok(()) => output,
        Err(e) => {
            tracing::warn!("Agent: the local action's outcome did not reach the agent: {e}");
            format!("{output} The agent was not told: {e}")
        }
    }
}

async fn fail(state: &AppState, speak_replies: bool, name: &str, message: &str, turn: u64) {
    tracing::warn!("Agent turn failed: {message}");
    state.agent.set_card(Some(card("error", name, message)));
    speak(state, speak_replies, name, &voxctrl_agent::speakable(message)).await;
    tokio::time::sleep(ERROR_SHOWN).await;
    if state.agent.turn() == turn {
        state.agent.set_card(None);
    }
}

/// Type `text` at the cursor and show it on the card for the reply-window
/// time. Dictation types as usual meanwhile: the window is not opened.
async fn type_for_agent(state: &AppState, cfg: &voxctrl_config::AgentConfig, name: &str, text: &str, turn: u64) {
    let text = typeable(text);
    if text.is_empty() {
        return fail(state, cfg.speak_replies, name, &format!("{name} sent nothing to type."), turn).await;
    }
    if let Err(e) = voxctrl_inject::inject_text(&text).await {
        let message = format!("The text could not be typed: {e:#}");
        return fail(state, cfg.speak_replies, name, &message, turn).await;
    }
    record(state, &format!("{name} · typed"), &text);
    show_typed(state, cfg, name, &text, turn).await;
}

/// `text` is now in the field: keep it for "type that" and "make it
/// shorter", and show it on the card for the reply-window time.
async fn show_typed(state: &AppState, cfg: &voxctrl_config::AgentConfig, name: &str, text: &str, turn: u64) {
    {
        let mut inner = state.agent.lock();
        inner.last_reply = Some(text.to_string());
        inner.last_typed = Some(text.to_string());
    }
    let mut typed = card("typed", name, text);
    typed.reply_window_secs = cfg.reply_window_secs.max(3);
    state.agent.set_card(Some(typed));
    tokio::time::sleep(Duration::from_secs(u64::from(cfg.reply_window_secs.max(3)))).await;
    if state.agent.turn() == turn {
        state.agent.set_card(None);
    }
}

/// "Type that": the last reply, at the cursor, without asking the agent again.
async fn type_last(state: &AppState) {
    let cfg = state.config.lock().await.data.agent.clone();
    let (turn, last, name) = {
        let mut inner = state.agent.lock();
        inner.turn += 1;
        inner.reply_open = false;
        (
            inner.turn,
            inner.last_reply.clone(),
            WakeWords::named(&inner.name.clone().unwrap_or_else(|| cfg.name.clone())).name().to_string(),
        )
    };
    stop_speech(state).await;
    match last {
        Some(text) => type_for_agent(state, &cfg, &name, &text, turn).await,
        None => {
            fail(state, cfg.speak_replies, &name, &format!("There is no answer from {name} to type yet."), turn).await
        }
    }
}

/// Send `text` to the agent and follow the turn to its end, then the rewrite
/// turn the agent asked for, if it answered `[[rewrite]]`.
async fn converse(state: Arc<AppState>, text: String, new_conversation: bool, deliver: Deliver) {
    run_turn(state.clone(), text, new_conversation, deliver, None).await;
    let asked = state.agent.lock().asked_rewrite.take();
    if let Some(AskedRewrite { request, whole, field }) = asked {
        rewrite_field(state, request, whole, field).await;
    }
}

/// Send `text` to the agent and follow the turn to its end. `rewriting` is
/// the field a [`Deliver::Rewrite`] turn's answer is for.
async fn run_turn(
    state: Arc<AppState>,
    text: String,
    new_conversation: bool,
    deliver: Deliver,
    rewriting: Option<Rewriting>,
) {
    let typing = deliver == Deliver::Type;
    let spoken = deliver == Deliver::Speak;
    let cfg = state.config.lock().await.data.clone();
    let agent_cfg = cfg.agent.clone();
    // A new turn takes the floor from whatever the last one was still saying.
    stop_speech(&state).await;
    let turn = {
        let mut inner = state.agent.lock();
        inner.turn += 1;
        inner.reply_open = false;
        inner.approval = None;
        inner.local_action = None;
        inner.pending_rewrite = None;
        inner.asked_rewrite = None;
        inner.run_id = None;
        inner.stops = 0;
        inner.turn
    };
    let configured_name = state.agent.lock().name.clone().unwrap_or_else(|| agent_cfg.name.clone());
    state.agent.set_card(Some(card("sent", &configured_name, "")));

    let link = match state.agent.link(&cfg).await {
        Ok(link) => link,
        Err(message) => return fail(&state, agent_cfg.speak_replies, &configured_name, &message, turn).await,
    };
    let name = link.name().to_string();
    let started = Instant::now();
    let said_chars = text.chars().count();
    let said = text.clone();
    record(&state, &format!("You → {name}"), &text);

    // What is in the focused field goes along, so "finish this for me" or
    // "turn this into an image prompt" can work on it, and a spoken turn tells
    // the agent it may type at the cursor or ask for the field to rewrite it.
    // A rewrite turn already carries the field. Read through accessibility
    // (docs/agents.md, "The text field"); a field that cannot be read sends
    // nothing, and the agent is not offered the rewrite.
    let field = match deliver {
        Deliver::Rewrite { .. } => None,
        _ => voxctrl_inject::read_focused_field().await,
    };
    // Lengths only, never the words.
    tracing::info!(
        "Agent: focused field {}",
        field.as_ref().map_or("not readable".to_string(), |f| format!("read, {} characters", f.text.chars().count()))
    );
    let access =
        if spoken { FieldAccess { type_text: true, rewrite: field.is_some() } } else { FieldAccess::default() };
    let context = field_context(field.as_ref());
    let targets = offered_targets(&state, &agent_cfg).await;
    let mut events = link.start_turn_offering(text, new_conversation, deliver, access, context, targets);
    // A spoken turn's reply may turn out to be text for the cursor: nothing is
    // spoken until its first characters say which.
    let mut decided = !spoken;
    let mut marked_reply = false;
    let mut sentences = SentenceBuffer::default();
    let mut shown = String::new();
    let mut streamed = false;
    let mut cue_given = false;
    while let Some(event) = events.recv().await {
        if state.agent.turn() != turn {
            // "Done with Hermes", or a newer turn: this one no longer has the overlay.
            return;
        }
        match event {
            TurnEvent::Started { run_id, .. } => {
                state.agent.lock().run_id = Some(run_id);
                state.agent.set_card(Some(card("working", &name, "")));
            }
            TurnEvent::Tool { tool, preview } => {
                let mut working = card("working", &name, &shown);
                working.detail = if preview.is_empty() { tool } else { format!("{tool}: {preview}") };
                state.agent.set_card(Some(working));
                if !cue_given && !streamed && !typing {
                    cue_given = true;
                    speak(&state, agent_cfg.speak_replies, &name, "Working on it.").await;
                }
            }
            TurnEvent::Delta { text } => {
                streamed = true;
                shown.push_str(&text);
                if !decided {
                    match voxctrl_agent::marker_state(&shown) {
                        MarkerState::Undecided => continue,
                        MarkerState::Marked => {
                            decided = true;
                            marked_reply = true;
                        }
                        MarkerState::Plain => {
                            decided = true;
                            state.agent.set_card(Some(card("replying", &name, &shown)));
                            for sentence in sentences.push(&shown) {
                                speak(&state, agent_cfg.speak_replies, &name, &sentence).await;
                            }
                            continue;
                        }
                    }
                }
                if typing || marked_reply {
                    // Text for the cursor is shown as it arrives, never spoken.
                    let body = match voxctrl_agent::marked(&shown) {
                        Marked::Type(rest) => rest,
                        _ if marked_reply => String::new(),
                        _ => shown.clone(),
                    };
                    state.agent.set_card(Some(card("typing", &name, &body)));
                    continue;
                }
                state.agent.set_card(Some(card("replying", &name, &shown)));
                for sentence in sentences.push(&text) {
                    speak(&state, agent_cfg.speak_replies, &name, &sentence).await;
                }
            }
            TurnEvent::Approval { request_id, generation, command, description } => {
                let run_id = state.agent.lock().run_id.clone().unwrap_or_default();
                let asked = request_id.clone();
                state.agent.lock().approval = Some(PendingApproval { run_id, request_id, generation });
                let what = if description.trim().is_empty() { command.clone() } else { description };
                let mut approval = card("approval", &name, &command);
                approval.detail = what.clone();
                state.agent.set_card(Some(approval));
                let prompt =
                    format!("{name} wants to run: {}. Say yes to approve, or no.", voxctrl_agent::speakable(&what));
                speak(&state, agent_cfg.speak_replies, &name, &prompt).await;
                // Silence never approves anything.
                let state = state.clone();
                tokio::spawn(async move {
                    if !speech_finished(&state, turn).await {
                        return;
                    }
                    let deadline = Instant::now() + APPROVAL_WAIT;
                    while Instant::now() < deadline || state.is_recording() || state.is_processing() {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                    let still_waiting = {
                        let inner = state.agent.lock();
                        inner.turn == turn && inner.approval.as_ref().is_some_and(|p| p.request_id == asked)
                    };
                    if still_waiting {
                        answer_approval(&state, false, " (no answer)").await;
                    }
                });
            }
            TurnEvent::LocalAction { request_id, target, text } => {
                let run_id = state.agent.lock().run_id.clone().unwrap_or_default();
                let mut inner = state.agent.lock();
                inner.local_action = Some(PendingLocalAction { run_id, request_id, target, text });
            }
            TurnEvent::Usage { remaining } => {
                if let Some(turns) = remaining.get("turns").and_then(serde_json::Value::as_u64) {
                    tracing::info!("Agent: {turns} turn(s) left in this plan period");
                }
            }
            TurnEvent::Done { status, text, error } => {
                {
                    let mut inner = state.agent.lock();
                    inner.run_id = None;
                    inner.approval = None;
                    inner.local_action = None;
                }
                // The turn may have set or changed a reminder or a timer.
                crate::reminders::refresh();
                // Lengths and outcomes, never the words.
                tracing::info!(
                    "Agent turn: {said_chars} characters to {name}, {status} in {} ms, {} characters back",
                    started.elapsed().as_millis(),
                    text.chars().count()
                );
                if status == "cancelled" {
                    state.agent.set_card(None);
                    return;
                }
                if status != "completed" {
                    let message = error.unwrap_or_else(|| format!("{name} could not finish the turn."));
                    return fail(&state, agent_cfg.speak_replies, &name, &message, turn).await;
                }
                if typing {
                    return type_for_agent(&state, &agent_cfg, &name, &text, turn).await;
                }
                if let Some(rewriting) = rewriting {
                    if streamed {
                        if let Some(rest) = sentences.finish() {
                            speak(&state, agent_cfg.speak_replies, &name, &rest).await;
                        }
                    } else {
                        speak(&state, agent_cfg.speak_replies, &name, &voxctrl_agent::speakable(&text)).await;
                    }
                    return offer_rewrite(state, &agent_cfg, &name, rewriting, &text, turn).await;
                }
                match voxctrl_agent::marked(&text) {
                    Marked::Type(body) if spoken => {
                        return type_for_agent(&state, &agent_cfg, &name, &body, turn).await
                    }
                    Marked::Rewrite { last } if spoken => {
                        // The agent asked for the field: read it again, as it is now.
                        let now = voxctrl_inject::read_focused_field().await;
                        // [`converse`] sends it, once this turn has ended.
                        state.agent.lock().asked_rewrite =
                            Some(AskedRewrite { request: said, whole: !last, field: now });
                        return;
                    }
                    _ => {}
                }
                state.agent.lock().last_reply = Some(text.clone());
                if streamed && !decided {
                    // Too short to tell before it ended: it is all still to say.
                    speak(&state, agent_cfg.speak_replies, &name, &voxctrl_agent::speakable(&text)).await;
                } else if streamed {
                    if let Some(rest) = sentences.finish() {
                        speak(&state, agent_cfg.speak_replies, &name, &rest).await;
                    }
                } else {
                    speak(&state, agent_cfg.speak_replies, &name, &voxctrl_agent::speakable(&text)).await;
                }
                record(&state, &name, &text);
                state.agent.set_card(Some(card("replying", &name, &text)));
                reply_window(&state, &agent_cfg, &name, &text, turn).await;
                return;
            }
        }
    }
}

/// Ask the agent to rewrite the focused `field` (or only what it typed there
/// last, unless `whole`) as `request` says. The answer is read out and goes
/// in only after a yes.
async fn rewrite_field(state: Arc<AppState>, request: String, whole: bool, field: Option<FocusedField>) {
    let cfg = state.config.lock().await.data.agent.clone();
    let (turn, name, last_typed) = {
        let inner = state.agent.lock();
        (inner.turn, inner.name.clone().unwrap_or_else(|| cfg.name.clone()), inner.last_typed.clone())
    };
    let Some(field) = field else {
        let message = if CAN_READ_FIELDS {
            "VoxCtrl could not read the text field you are in. Click into it and ask again; if it still \
             cannot, that app does not share its text with accessibility tools (see the agent help)."
        } else {
            "This computer cannot read the text field you are in, so the agent cannot rewrite it."
        };
        return fail(&state, cfg.speak_replies, &name, message, turn).await;
    };
    if field.text.trim().is_empty() {
        let message = "The text field is empty: there is nothing to rewrite.";
        return fail(&state, cfg.speak_replies, &name, message, turn).await;
    }
    let target = voxctrl_inject::rewrite_target(&field.text, last_typed.as_deref(), whole);
    let deliver =
        Deliver::Rewrite { target: target.clone().unwrap_or_else(|| field.text.clone()), field: field.text.clone() };
    run_turn(state, request, false, deliver, Some(Rewriting { field, target })).await;
}

/// The agent's rewrite has been read out: show it and wait for a yes before
/// it replaces the text. Silence keeps the text as it was.
async fn offer_rewrite(
    state: Arc<AppState>,
    cfg: &voxctrl_config::AgentConfig,
    name: &str,
    rewriting: Rewriting,
    reply: &str,
    turn: u64,
) {
    let text = typeable(reply);
    if text.is_empty() {
        return fail(&state, cfg.speak_replies, name, &format!("{name} sent nothing to type."), turn).await;
    }
    state.agent.lock().pending_rewrite =
        Some(PendingRewrite { field: rewriting.field, target: rewriting.target, text: text.clone() });
    state.agent.set_card(Some(card("rewrite", name, &text)));
    speak(&state, cfg.speak_replies, name, SAY_YES_TO_USE_IT).await;
    if !speech_finished(&state, turn).await {
        return;
    }
    let deadline = Instant::now() + APPROVAL_WAIT;
    while Instant::now() < deadline || state.is_recording() || state.is_processing() {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if state.agent.turn() != turn || state.agent.lock().pending_rewrite.is_none() {
            return;
        }
    }
    let dropped = state.agent.lock().pending_rewrite.take().is_some();
    if dropped && state.agent.turn() == turn {
        state.agent.set_card(None);
    }
}

/// Yes puts the waiting rewrite into the field; no keeps the field as it was
/// and opens the reply window to ask for something else.
async fn answer_rewrite(state: &AppState, yes: bool) {
    let cfg = state.config.lock().await.data.agent.clone();
    let (pending, turn, name) = {
        let mut inner = state.agent.lock();
        (inner.pending_rewrite.take(), inner.turn, inner.name.clone().unwrap_or_else(|| cfg.name.clone()))
    };
    let Some(pending) = pending else { return };
    stop_speech(state).await;
    if !yes {
        speak(state, cfg.speak_replies, &name, "Kept your text.").await;
        state.agent.set_card(Some(card("replying", &name, &pending.text)));
        return reply_window(state, &cfg, &name, &pending.text, turn).await;
    }
    match voxctrl_inject::replace_in_field(&pending.field, pending.target.as_deref(), &pending.text).await {
        Ok(()) => {
            tracing::info!("Agent: rewrite put in the field ({} characters)", pending.text.chars().count());
            record(state, &format!("{name} · rewrote"), &pending.text);
            show_typed(state, &cfg, &name, &pending.text, turn).await;
        }
        Err(e) => {
            let message = format!("The rewrite was not put in: {e:#}.");
            fail(state, cfg.speak_replies, &name, &message, turn).await;
        }
    }
}

/// After the reply has been spoken, keep the reply window open for the
/// configured time, then take the card away (or leave it pinned).
async fn reply_window(state: &AppState, cfg: &voxctrl_config::AgentConfig, name: &str, reply: &str, turn: u64) {
    if !speech_finished(state, turn).await {
        return;
    }
    if cfg.reply_window_secs > 0 {
        state.agent.lock().reply_open = true;
        let mut open = card("reply", name, reply);
        open.reply_window_secs = cfg.reply_window_secs;
        state.agent.set_card(Some(open));
        let deadline = Instant::now() + Duration::from_secs(u64::from(cfg.reply_window_secs));
        // Someone who started speaking inside the window gets to finish.
        while Instant::now() < deadline || state.is_recording() || state.is_processing() {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if state.agent.turn() != turn {
                return;
            }
        }
        // The transcript of a reply begun at the last moment may still be on
        // its way through the pipeline.
        tokio::time::sleep(Duration::from_millis(400)).await;
        if state.agent.turn() != turn {
            return;
        }
        state.agent.lock().reply_open = false;
    }
    state.agent.set_card(cfg.keep_card_pinned.then(|| card("done", name, reply)));
}

/// Keep a line of the conversation in the dictation history, when history is on.
fn record(state: &AppState, label: &str, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    if state.history.record("agent", label, text).is_some() {
        if let Some(app) = crate::window::get_app_handle() {
            let _ = app.emit("history-changed", ());
        }
    }
}

/// How often the server is asked what other devices said to the agent.
const OTHER_TURNS_EVERY: Duration = Duration::from_secs(20);

/// What History calls the device a turn was said on.
fn source_label(source: &str) -> &'static str {
    match source {
        "keys" => "VoxCtrl Keys",
        "assistant" => "Phone assistant",
        "desktop" => "another computer",
        _ => "another device",
    }
}

/// While the agent runs through a VoxCtrl server, bring what was said to it
/// from other devices (the phone keyboard, the phone's assistant button) into
/// this computer's History, marked with where it was said. The server hands
/// each turn over once and keeps them in memory only.
pub fn spawn_other_turns_sync(state: Arc<AppState>) {
    tokio::spawn(async move {
        // Ask once straight away: a client the server has not met is only
        // given turns from its first request on.
        let mut wait = Duration::from_secs(3);
        // The engine and voice last shared with the server for agent replies.
        let mut shared: Option<(Option<String>, Option<String>)> = None;
        // The last one that could not be shared, so its warning is logged once.
        let mut refused: Option<(Option<String>, Option<String>)> = None;
        loop {
            tokio::time::sleep(wait).await;
            wait = OTHER_TURNS_EVERY;
            let cfg = state.config.lock().await.data.clone();
            if !cfg.agent.enabled || !cfg.agent.on_server || cfg.engine.remote_openai.endpoint.trim().is_empty() {
                continue;
            }
            // A server that is down or has no agent is the Settings page's to
            // report, not something to log every twenty seconds.
            let Ok(AgentLink::Server(remote)) = state.agent.link(&cfg).await else { continue };
            // Agent replies on the phone speak in the voice picked here.
            let chosen = |value: &str| Some(value.trim().to_string()).filter(|v| !v.is_empty());
            let voice = (chosen(&cfg.tts.server_engine), chosen(&cfg.tts.server_voice));
            if shared.as_ref() != Some(&voice) {
                match remote.share_voice(voice.0.as_deref(), voice.1.as_deref()).await {
                    Ok(()) => {
                        tracing::info!("Agent: shared this computer's speech voice for agent replies");
                        shared = Some(voice);
                    }
                    // Tried again next round; an uploaded voice may not be on
                    // the server yet.
                    Err(e) => {
                        if refused.as_ref() != Some(&voice) {
                            tracing::warn!("Agent: could not share the speech voice: {e}");
                        }
                        refused = Some(voice);
                    }
                }
            }
            let Ok(turns) = remote.other_turns().await else { continue };
            if turns.is_empty() {
                continue;
            }
            tracing::info!("Agent: {} turn(s) from other devices added to History", turns.len());
            let name = remote.name().to_string();
            for turn in turns {
                let from = source_label(&turn.source);
                record(&state, &format!("You → {name} · {from}"), &turn.said);
                record(&state, &format!("{name} · {from}"), &turn.reply);
            }
        }
    });
}

/// What "Test connection" in Settings reports.
#[derive(Debug, Clone, Serialize)]
pub struct AgentCheck {
    pub ok: bool,
    pub name: String,
    /// What to tell the person: that it works, or what to fix.
    pub message: String,
    /// Set when the agent's address sends the key unencrypted beyond a private network.
    pub warning: Option<String>,
    /// The agent can ask to use this computer's targets (a hosted agent).
    pub local_actions: bool,
    /// Requests travel end-to-end encrypted in a sealed session.
    pub sealed: bool,
}

/// Check the connection described by `cfg` without keeping it.
pub async fn check(cfg: &voxctrl_config::AppConfig) -> AgentCheck {
    let service = AgentService::default();
    let link = match service.link(cfg).await {
        Ok(link) => link,
        Err(message) => {
            return AgentCheck {
                ok: false,
                name: cfg.agent.name.clone(),
                message,
                warning: None,
                local_actions: false,
                sealed: false,
            };
        }
    };
    let name = link.name().to_string();
    match link.check().await {
        Ok(check) => match check.problem {
            None => {
                let via = if cfg.agent.on_server { " through your VoxCtrl server" } else { "" };
                AgentCheck {
                    ok: true,
                    message: format!("{name} is reachable{via} and ready."),
                    name,
                    warning: check.warning,
                    local_actions: check.local_actions,
                    sealed: check.sealed,
                }
            }
            Some(problem) => AgentCheck {
                ok: false,
                name,
                message: problem,
                warning: check.warning,
                local_actions: false,
                sealed: false,
            },
        },
        Err(message) => AgentCheck { ok: false, name, message, warning: None, local_actions: false, sealed: false },
    }
}

/// Settings → AI Agent → Usage: the hosted agent's plan, used and left.
pub async fn usage(cfg: &voxctrl_config::AppConfig) -> Result<voxctrl_agent::Usage, String> {
    let service = AgentService::default();
    service.link(cfg).await?.usage().await
}

/// Settings → AI Agent → soul.md: the one the hosted agent uses now.
pub async fn soul(cfg: &voxctrl_config::AppConfig) -> Result<voxctrl_agent::Soul, String> {
    let service = AgentService::default();
    service.link(cfg).await?.soul().await
}

/// Save the edited soul.md. The agent reads it on every turn, so the next
/// question uses it; nothing here needs restarting.
pub async fn save_soul(
    cfg: &voxctrl_config::AppConfig,
    text: &str,
    max_chars: usize,
) -> Result<voxctrl_agent::Soul, String> {
    let service = AgentService::default();
    service.link(cfg).await?.save_soul(text, max_chars).await
}

/// Settings → AI Agent → Skills: the skills the user taught the hosted agent.
pub async fn skills(cfg: &voxctrl_config::AppConfig) -> Result<voxctrl_agent::SkillList, String> {
    let service = AgentService::default();
    service.link(cfg).await?.skills().await
}

/// One skill with its `SKILL.md` text, for the editor.
pub async fn skill(cfg: &voxctrl_config::AppConfig, id: &str) -> Result<voxctrl_agent::SkillText, String> {
    let service = AgentService::default();
    service.link(cfg).await?.skill(id).await
}

/// Save a new skill (no `id`) or an edited one. The agent picks its skills
/// on every turn, so the next question can use it.
pub async fn save_skill(
    cfg: &voxctrl_config::AppConfig,
    id: Option<&str>,
    skill_md: &str,
    expected_version: Option<i64>,
) -> Result<voxctrl_agent::SkillInfo, String> {
    let service = AgentService::default();
    service.link(cfg).await?.save_skill(id, skill_md, expected_version).await
}

/// Delete a skill for good (Settings → AI Agent → Skills → Delete skill).
pub async fn delete_skill(cfg: &voxctrl_config::AppConfig, id: &str) -> Result<(), String> {
    let service = AgentService::default();
    service.link(cfg).await?.delete_skill(id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> voxctrl_config::AgentConfig {
        voxctrl_config::AgentConfig { enabled: true, ..Default::default() }
    }
    fn named(name: &str) -> voxctrl_config::AgentConfig {
        voxctrl_config::AgentConfig { name: name.into(), ..on() }
    }
    fn notes() -> Vec<OutputTarget> {
        vec![serde_json::from_value(serde_json::json!({"id": "notes", "label": "Notes", "delivery": "file"})).unwrap()]
    }
    fn send(text: &str) -> Option<Action> {
        Some(Action::Send { text: text.into(), new_conversation: false })
    }

    #[test]
    fn nothing_goes_to_the_agent_while_it_is_off_or_without_the_wake_word() {
        let service = AgentService::default();
        let off = voxctrl_config::AgentConfig::default();
        let t = notes();
        assert_eq!(service.intercept(&off, false, "Hey Vox, what time is it?", &t), None);
        assert_eq!(service.intercept(&on(), false, "tell Hermes hello", &t), None);
        assert_eq!(service.intercept(&on(), false, "an ordinary sentence", &t), None);
        assert_eq!(service.intercept(&on(), false, "Hey Vox, notes buy milk", &t), None);
    }

    #[test]
    fn hey_and_the_agents_name_wakes_it() {
        let service = AgentService::default();
        let t = notes();
        // No name: "Hey Vox".
        assert_eq!(service.intercept(&on(), false, "Hey Vox, what time is it?", &t), send("what time is it?"));
        // A name replaces "Hey Vox"; "Vox Control" still works.
        let carl = named("Carl");
        assert_eq!(service.intercept(&carl, false, "Hey Carl, what time is it?", &t), send("what time is it?"));
        assert_eq!(service.intercept(&carl, false, "Hey Vox, what time is it?", &t), None);
        assert_eq!(service.intercept(&carl, false, "Vox Control, tell Carl hello", &t), send("hello"));
        assert_eq!(service.intercept(&carl, false, "Hey Carl, notes buy milk", &t), None);
        assert_eq!(service.intercept(&carl, false, "Carl, what time is it?", &t), None);
        // Other spellings the user added.
        let karl = voxctrl_config::AgentConfig { also_heard_as: vec!["Karl".into()], ..named("Carl") };
        assert_eq!(service.intercept(&karl, false, "Hey Karl, what time is it?", &t), send("what time is it?"));
        assert_eq!(service.wake_words(&karl).name(), "Carl");
        assert_eq!(service.wake_words(&voxctrl_config::AgentConfig { enabled: false, ..karl }).name(), "Vox");
    }

    #[test]
    fn commands_and_replies_are_recognised() {
        let service = AgentService::default();
        let (hermes, t) = (named("Hermes"), notes());
        assert_eq!(
            service.intercept(&hermes, false, "Vox Control, send this to Hermes: did the backup run?", &t),
            send("did the backup run?")
        );
        assert_eq!(
            service.intercept(&hermes, false, "Hey Hermes, new conversation, hello", &t),
            Some(Action::Send { text: "hello".into(), new_conversation: true })
        );
        assert_eq!(service.intercept(&hermes, false, "Vox Control, done with Hermes", &t), Some(Action::End));
        assert_eq!(service.intercept(&hermes, false, "Hey Hermes, we're done", &t), Some(Action::End));
        // Stop is the agent's only while it is on screen or speaking.
        assert_eq!(service.intercept(&hermes, false, "Hey Hermes, stop", &t), None);
        assert_eq!(service.intercept(&hermes, true, "Hey Hermes, stop", &t), Some(Action::Stop));

        // Inside the reply window, plain speech is a reply; a command for
        // something else still goes where it was meant to.
        service.lock().reply_open = true;
        assert_eq!(service.intercept(&hermes, false, "Great, how big was it?", &t), send("Great, how big was it?"));
        assert_eq!(service.intercept(&hermes, false, "Hey Hermes, notes buy milk", &t), None);
    }

    #[test]
    fn type_that_and_type_requests_are_recognised() {
        let service = AgentService::default();
        let (hermes, t) = (named("Hermes"), notes());
        assert_eq!(service.intercept(&hermes, false, "Hey Hermes, type that.", &t), Some(Action::TypeLast));
        assert_eq!(
            service.intercept(&hermes, false, "Vox Control, tell Hermes to type that", &t),
            Some(Action::TypeLast)
        );
        assert_eq!(
            service.intercept(&hermes, false, "Vox Control, ask Hermes to type a shorter version", &t),
            Some(Action::Type { request: "to type a shorter version".into(), new_conversation: false })
        );
        assert_eq!(
            service.intercept(&hermes, false, "Hey Hermes, type a shorter version", &t),
            Some(Action::Type { request: "type a shorter version".into(), new_conversation: false })
        );
        // Without the wake phrase or the reply window, "type that" is dictation.
        assert_eq!(service.intercept(&hermes, false, "type that", &t), None);
        service.lock().reply_open = true;
        assert_eq!(service.intercept(&hermes, false, "Type that out.", &t), Some(Action::TypeLast));
        assert_eq!(
            service.intercept(&hermes, false, "type just the engine names", &t),
            Some(Action::Type { request: "type just the engine names".into(), new_conversation: false })
        );
        // Where the field can be read, a rewrite asks for it; elsewhere it is
        // an ordinary message.
        let rewrite = service.intercept(&hermes, false, "Rewrite my text to sound formal", &t);
        if CAN_READ_FIELDS {
            assert!(matches!(rewrite, Some(Action::Rewrite { whole: true, .. })), "{rewrite:?}");
        } else {
            assert_eq!(rewrite, send("Rewrite my text to sound formal"));
        }
    }

    #[test]
    fn a_waiting_rewrite_takes_yes_or_no_and_nothing_else() {
        let service = AgentService::default();
        let (hermes, t) = (named("Hermes"), notes());
        service.lock().pending_rewrite = Some(PendingRewrite {
            field: FocusedField::detached("A cat on a mat.", 15),
            target: None,
            text: "A painting of a cat on a mat.".into(),
        });
        assert_eq!(service.intercept(&hermes, false, "Yes.", &t), Some(Action::AnswerRewrite(true)));
        assert_eq!(service.intercept(&hermes, false, "No.", &t), Some(Action::AnswerRewrite(false)));
        assert_eq!(service.intercept(&hermes, false, "the weather is nice", &t), Some(Action::RewriteUnclear));
    }

    #[test]
    fn a_turn_sends_the_field_only_when_it_has_text() {
        assert_eq!(field_context(None), None);
        assert_eq!(field_context(Some(&FocusedField::detached("  ", 0))), None);
        assert_eq!(
            field_context(Some(&FocusedField::detached("Dear Sam,", 9))),
            Some(FieldContext { text: "Dear Sam,".into(), cursor: 9 })
        );
    }

    #[test]
    fn typed_text_loses_wrapping_quotes_only() {
        assert_eq!(typeable("  \"Short version.\"\n"), "Short version.");
        assert_eq!(typeable("“Hi”"), "Hi");
        assert_eq!(typeable("He said \"hi\" twice"), "He said \"hi\" twice");
        assert_eq!(typeable("\"a\" and \"b\""), "\"a\" and \"b\"");
    }

    #[test]
    fn an_approval_takes_yes_or_no_and_nothing_else() {
        let service = AgentService::default();
        service.lock().approval = Some(PendingApproval { run_id: "run_1".into(), request_id: None, generation: None });
        assert_eq!(service.intercept(&on(), false, "Yes.", &[]), Some(Action::Approve(true)));
        assert_eq!(service.intercept(&on(), false, "no, don't", &[]), Some(Action::Approve(false)));
        assert_eq!(service.intercept(&on(), false, "what would that delete?", &[]), Some(Action::ApprovalUnclear));
    }

    #[test]
    fn a_long_reply_keeps_its_end_on_the_card() {
        let long = "word ".repeat(400);
        let shown = tail(&long, CARD_CHARS);
        assert!(shown.chars().count() <= CARD_CHARS + 1 && shown.starts_with('…'));
        assert_eq!(tail("short", CARD_CHARS), "short");
    }
}
