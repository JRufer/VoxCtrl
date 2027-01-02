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
    Agent, AgentLink, Deliver, FieldAccess, LocalTarget, Marked, MarkerState, RemoteAgent, SentenceBuffer, TurnEvent,
};
use voxctrl_routing::{
    is_selection_edit, match_target_exactly, parse_agent_command, parse_conversation_turn, parse_field_command,
    parse_field_command_after_wake_word, parse_plain_target_command, parse_yes_no, AgentCommand, FieldCommand,
    OutputTarget, WakeWords,
};

use voxctrl_inject::Selected;

use crate::state::AppState;

/// How long an approval waits for a spoken yes or no once it has been read
/// out. Silence is a no.
const APPROVAL_WAIT: Duration = Duration::from_secs(20);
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
    /// arriving), `typed` (it was typed), `copied`, `remote` (the phone ran
    /// one of this computer's targets), `answer` (an output command's own
    /// answer) or `error`.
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
    /// "Make this shorter": have the agent rewrite the selected text and put
    /// the result in its place. With nothing selected, an ordinary message.
    Edit {
        request: String,
        new_conversation: bool,
    },
    /// "Write …": type `text` at the cursor as a dictation, exactly as said.
    /// Nothing is sent to the agent. The pipeline delivers it (`pipeline.rs`).
    Write {
        text: String,
    },
    /// One of the user's output commands, said without a wake phrase where
    /// plain speech would have gone to the agent. The pipeline runs it.
    Command {
        target_id: String,
        payload: String,
    },
    Approve(bool),
    /// Something other than yes or no was said while an approval waits.
    ApprovalUnclear,
    Stop,
    End,
    /// "Take notes": record this meeting (`crate::notes`).
    TakeNotes,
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
    card: Option<AgentCard>,
    stops: u8,
    /// How many `answer` commands have been shown, to tell their cards apart.
    answers: u64,
    /// The turn whose reply the person talked over: nothing more of it is
    /// spoken (`interrupt`).
    silenced_turn: Option<u64>,
}

#[derive(Default)]
pub struct AgentService {
    inner: std::sync::Mutex<Inner>,
    /// The agent writes notes on recordings, so "take notes" starts one.
    takes_notes: std::sync::atomic::AtomicBool,
}

impl AgentService {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether a reply is still on its way and has not been silenced: more of
    /// it may yet be spoken, even in a gap where nothing is playing.
    pub fn reply_pending(&self) -> bool {
        let inner = self.lock();
        inner.run_id.is_some() && inner.silenced_turn != Some(inner.turn)
    }

    pub fn set_takes_notes(&self, v: bool) {
        self.takes_notes.store(v, std::sync::atomic::Ordering::SeqCst);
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
        if !in_use(cfg) {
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
    /// ("Hey Carl, notes, buy milk"). `conversing`: it is a turn of a
    /// hands-free conversation with the agent, so without a wake phrase it is
    /// a reply even when the reply window is closed.
    pub fn intercept(
        &self,
        cfg: &voxctrl_config::AgentConfig,
        speaking: bool,
        transcript: &str,
        targets: &[OutputTarget],
        conversing: bool,
    ) -> Option<Action> {
        let wake = self.refresh_wake_words(cfg);
        if !in_use(cfg) || transcript.trim().is_empty() {
            return None;
        }
        let inner = self.lock();
        let name = wake.name().to_string();
        if inner.approval.is_some() {
            if let Some(yes) = parse_yes_no(transcript) {
                return Some(Action::Approve(yes));
            }
        }
        // The user's own commands come first: before the built-in requests, and
        // before anything the agent could make of the words.
        let names = voxctrl_routing::target_names(targets);
        let after = voxctrl_routing::after_wake_word(transcript, &wake).map(|w| w.rest);
        match after {
            Some(rest) if match_target_exactly(rest, &names).is_some() => return None,
            None if inner.approval.is_some() || inner.reply_open || conversing => {
                if let Some(c) = parse_plain_target_command(transcript, &names) {
                    return Some(Action::Command { target_id: c.target_id, payload: c.payload });
                }
            }
            _ => {}
        }
        if self.takes_notes.load(std::sync::atomic::Ordering::SeqCst) && after.is_some_and(asks_for_notes) {
            return Some(Action::TakeNotes);
        }
        // "Hey Carl, type that": the last reply, at the cursor. "Hey Carl,
        // write …": the rest, as dictation.
        match parse_field_command_after_wake_word(transcript, &wake) {
            Some(FieldCommand::Write { text }) => return Some(Action::Write { text }),
            Some(_) => return Some(Action::TypeLast),
            None => {}
        }
        match parse_agent_command(transcript, &wake, &names) {
            // "Hey Carl, stop" belongs to the agent only while it has the floor.
            Some(AgentCommand::Stop) => (inner.card.is_some() || speaking).then_some(Action::Stop),
            Some(AgentCommand::End) => Some(Action::End),
            Some(AgentCommand::Send { text, new_conversation }) => Some(for_agent(text, new_conversation, &name)),
            Some(AgentCommand::Reply { text }) => Some(for_agent(text, false, &name)),
            None => {
                // No wake phrase at all: inside the reply window, that is for
                // the agent.
                if after.is_some() {
                    None
                } else if inner.approval.is_some() {
                    Some(Action::ApprovalUnclear)
                } else if inner.reply_open || conversing {
                    Some(for_agent(transcript.trim().to_string(), false, &name))
                } else {
                    None
                }
            }
        }
    }

    /// What a turn of a hands-free conversation with the agent means
    /// (`crate::hands_free`): anything not said to something else by a wake
    /// phrase is for the agent, "we're done" or "goodbye" ends the
    /// conversation, and "stop" stops the reply. A yes or no still answers a
    /// waiting approval first.
    pub fn conversation_turn(
        &self,
        cfg: &voxctrl_config::AgentConfig,
        speaking: bool,
        transcript: &str,
        targets: &[OutputTarget],
    ) -> Option<Action> {
        let wake = self.refresh_wake_words(cfg);
        if !in_use(cfg) || transcript.trim().is_empty() {
            return None;
        }
        let plain = voxctrl_routing::after_wake_word(transcript, &wake).is_none();
        let names = voxctrl_routing::target_names(targets);
        let command = plain && parse_plain_target_command(transcript, &names).is_some();
        if plain && !command && self.lock().approval.is_none() {
            match parse_conversation_turn(transcript) {
                Some(AgentCommand::End) => return Some(Action::End),
                Some(AgentCommand::Stop) => return Some(Action::Stop),
                _ => {}
            }
        }
        self.intercept(cfg, speaking, transcript, targets, true)
    }

    /// The connection for these settings, built on first use and again when
    /// the settings change. The error is in words for the person.
    pub(crate) async fn link(&self, cfg: &voxctrl_config::AppConfig) -> Result<AgentLink, String> {
        if !unlocked() {
            return Err(LOCKED.to_string());
        }
        if cfg.agent.on_server && cfg.engine.server_unset() {
            return Err(NOT_SET_UP.to_string());
        }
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

/// What the agent says, and Settings shows, while Vox AI is locked.
pub const LOCKED: &str =
    "Vox AI is part of Vox Services. Sign in under Settings → Account and switch on Use the VoxCtrl service to use it.";

/// What the agent says while there is none to talk to: Vox AI is off, and no
/// server or agent of the person's own is set up (a new install, signed out).
pub const NOT_SET_UP: &str =
    "Vox AI isn't on yet. Sign in under Settings → Account and switch on Use the VoxCtrl service. To use your own \
     agent instead, set it up under Settings → Vox AI Agent.";

/// Whether the agent may be used. Your own agent (Hermes, your own VoxCtrl
/// server's, any address you entered) always may; Vox AI, the agent hosted
/// mode sets up, only for a signed-in subscriber. While locked nothing
/// reaches the agent and its wake phrase is not listened for. See
/// docs/agents.md, "Who can use the agent".
fn unlocked() -> bool {
    // Unit tests here sign in to nothing: they test the agent itself.
    cfg!(test) || crate::account::agent_unlocked()
}

/// Whether Vox AI itself may be used (signed-in subscriber, hosted mode on):
/// for a "Chat with LLM" target set to Vox AI.
fn vox_ai_unlocked() -> bool {
    cfg!(test) || crate::account::vox_ai_unlocked()
}

/// The agent is switched on and may be used.
fn in_use(cfg: &voxctrl_config::AgentConfig) -> bool {
    cfg.enabled && unlocked()
}

/// Where this computer keeps its device key for a hosted agent's sealed
/// sessions (never the account's data key, which is only ever in memory).
fn agent_key_dir() -> std::path::PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| std::path::PathBuf::from(".")).join("voxctrl").join("agent")
}

/// A message for the agent, unless it asks for text at the cursor ("type
/// that", "type a shorter version", "write …") or an edit of the selected text
/// ("make this shorter"). This app cannot read the focused field, so rewrites
/// of all of it are not recognised here: VoxCtrl Keys has them.
fn for_agent(text: String, new_conversation: bool, name: &str) -> Action {
    match parse_field_command(&text, name, false, false) {
        Some(FieldCommand::TypeLast) => Action::TypeLast,
        Some(FieldCommand::Type { request }) => Action::Type { request, new_conversation },
        Some(FieldCommand::Write { text }) => Action::Write { text },
        _ if is_selection_edit(&text, name) => Action::Edit { request: text, new_conversation },
        _ => Action::Send { text, new_conversation },
    }
}

/// `edited`, with the spaces and line ends `original` had around it: they were
/// selected too, and an agent leaves them off.
fn in_place_of(original: &str, edited: &str) -> String {
    let body = original.trim();
    let start = original.len() - original.trim_start().len();
    format!("{}{}{}", &original[..start], typeable(edited), &original[start + body.len()..])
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
    {
        let inner = state.agent.lock();
        if inner.silenced_turn == Some(inner.turn) {
            return;
        }
    }
    say(state, agent, text).await;
}

/// Say `text` as `agent`, whatever became of the turn under way.
pub(crate) async fn say(state: &AppState, agent: &str, text: &str) {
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
    rt.spawn(perform(state, action));
}

/// A dictation sent to a `chat` target whose provider is Vox AI ("Chat with
/// LLM"): a message for the agent, as if said after "Hey Carl" ("write …"
/// and "type that" included). `Err` when Vox AI is locked or the agent is
/// turned off. Vox AI is the account's agent, so this needs Vox Services even
/// though your own agent does not ("Hermes or another OpenAI-compatible
/// server" is the target for that).
pub fn send_from_target(state: Arc<AppState>, text: &str) -> Result<(), String> {
    if !vox_ai_unlocked() {
        return Err(LOCKED.to_string());
    }
    let text = text.trim();
    if text.is_empty() {
        return Ok(());
    }
    let name = state.agent.lock().name.clone().unwrap_or_default();
    let action = for_agent(text.to_string(), false, WakeWords::named(&name).name());
    tauri::async_runtime::spawn(async move {
        if !state.config.lock().await.data.agent.enabled {
            tracing::warn!("Chat target: Vox AI was asked but Agent commands are off");
            voxctrl_inject::show_notification(
                "VoxCtrl",
                "Turn on Agent commands under Settings → Vox AI Agent to chat with Vox AI.",
            );
            return;
        }
        perform(state, action).await;
    });
    Ok(())
}

async fn perform(state: Arc<AppState>, action: Action) {
    match action {
        Action::Send { text, new_conversation } => run_turn(state, text, new_conversation, Deliver::Speak).await,
        Action::Type { request, new_conversation } => run_turn(state, request, new_conversation, Deliver::Type).await,
        Action::Edit { request, new_conversation } => {
            let deliver = match voxctrl_inject::selected_text().await {
                Ok(Selected::Text(text)) => Deliver::Rewrite { target: text.clone(), field: text },
                Ok(_) => Deliver::Speak,
                Err(e) => {
                    tracing::warn!("Agent: the selected text could not be read: {e:#}");
                    Deliver::Speak
                }
            };
            run_turn(state, request, new_conversation, deliver).await
        }
        Action::TypeLast => type_last(&state).await,
        // A dictation's "write …" is typed by the pipeline and never comes
        // here; one sent to a Vox AI chat target does.
        Action::Write { text } => {
            if let Err(e) = voxctrl_inject::inject_text(&text).await {
                tracing::warn!("Agent: the text to write could not be typed: {e:#}");
            }
        }
        // The pipeline runs the user's own commands.
        Action::Command { .. } => {}
        Action::Approve(yes) => answer_approval(&state, yes, "").await,
        Action::ApprovalUnclear => {
            let cfg = state.config.lock().await.data.agent.clone();
            let name = state.agent.lock().name.clone().unwrap_or(cfg.name);
            speak(&state, cfg.speak_replies, &name, "Say yes to approve, or no to deny.").await;
        }
        Action::Stop => stop(&state).await,
        Action::End => end(&state).await,
        Action::TakeNotes => {
            // A hands-free recording is still running; notes need the microphone.
            state.set_recording(false);
            tokio::time::sleep(Duration::from_millis(200)).await;
            if let Err(problem) = crate::notes::start(&state).await {
                voxctrl_inject::show_notification("VoxCtrl notes", &problem);
            }
        }
    }
}

/// Whether what follows the wake phrase asks to record notes, and nothing
/// else: "take notes that the door is green" is for the agent.
fn asks_for_notes(rest: &str) -> bool {
    let words: Vec<String> = rest
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .filter(|w| w != "please")
        .collect();
    matches!(
        words.join(" ").as_str(),
        "take notes"
            | "take meeting notes"
            | "start taking notes"
            | "record notes"
            | "start recording notes"
            | "record this meeting"
            | "record the meeting"
    )
}

/// Stop what VoxCtrl is saying and say none of the rest of the agent's reply.
///
/// The person talked over the reply in a hands-free conversation
/// (`crate::echo_cancel`), or pressed the TTS stop key. The run goes on, so
/// the reply is still on the overlay; only its voice stops. Stopping playback
/// alone is not enough for an agent reply: it arrives a sentence at a time, and
/// the next sentence would start speaking straight away.
pub async fn interrupt(state: &AppState) {
    {
        let mut inner = state.agent.lock();
        inner.silenced_turn = Some(inner.turn);
    }
    stop_speech(state).await;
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
pub(crate) async fn offered_targets(state: &AppState, cfg: &voxctrl_config::AgentConfig) -> Vec<LocalTarget> {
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

/// Remote agent commands: the agent on the account's phone asked, and the user
/// said yes there, to send `text` to `target` here. Runs it exactly as a local
/// action would (only a target the agent may use on this computer), shows a
/// "From your phone" card unless the overlay is busy with this computer's own
/// agent, and returns whether it worked and what to tell the phone.
pub async fn run_for_phone(state: &Arc<AppState>, target: &str, text: &str, from: &str) -> (bool, String) {
    let cfg = state.config.lock().await.data.agent.clone();
    // The phone's Vox AI asks through the account, so this computer must be
    // signed in to it as a subscriber; its own agent settings don't matter.
    let (ok, output) = if !cfg!(test) && !crate::account::signed_in_subscriber() {
        (false, LOCKED.to_string())
    } else if !cfg.remote_commands {
        (false, "Remote agent commands are turned off on the PC.".to_string())
    } else if !cfg.local_targets.iter().any(|t| t == target) {
        (false, format!("The target '{target}' is not one the agent may use on the PC."))
    } else {
        let result = state.router.deliver_direct(target, text).await;
        match (result.success, result.error) {
            (true, _) => (true, format!("Sent to {target} on the PC.")),
            (false, error) => (false, error.unwrap_or_else(|| format!("{target} did not take the text."))),
        }
    };
    // Whether it worked and where, never the words.
    tracing::info!("Agent: command from the phone on '{target}' {}", if ok { "done" } else { "failed" });
    if ok {
        let label = if from.trim().is_empty() { "your phone".to_string() } else { from.trim().to_string() };
        record(state, &format!("{target} · from {label}"), text);
    }
    if !state.agent.card_active() {
        let name =
            WakeWords::named(&state.agent.lock().name.clone().unwrap_or_else(|| cfg.name.clone())).name().to_string();
        let mut shown = card("remote", &name, text);
        shown.detail = if ok { format!("Sent to {target}") } else { output.clone() };
        let shown_for = Duration::from_secs(u64::from(cfg.reply_window_secs.clamp(5, 15)));
        let state = state.clone();
        // The phone is waiting for the outcome: the card times out on its own.
        tauri::async_runtime::spawn(async move {
            let turn = state.agent.turn();
            state.agent.set_card(Some(shown.clone()));
            tokio::time::sleep(shown_for).await;
            let still = state.agent.lock().card.as_ref().is_some_and(|c| c.phase == "remote" && c.text == shown.text);
            if still && state.agent.turn() == turn {
                state.agent.set_card(None);
            }
        });
    }
    (ok, output)
}

/// Give the answer to an `answer` command: say it, show it on the card, or
/// both. It is shown whenever it can't be said, and while the agent has the
/// card it goes in a notification instead.
pub(crate) async fn answer(state: Arc<AppState>, label: String, text: String, speak: bool, show: bool) {
    let speak = speak && state.tts_handle.lock().await.is_some();
    if speak {
        say(&state, &label, &text).await;
        if !show {
            return;
        }
    }
    let ours = |c: &AgentCard| c.phase == "answer";
    if state.agent.lock().card.as_ref().is_some_and(|c| !ours(c)) {
        return voxctrl_inject::show_notification(&label, &text);
    }
    let mut shown = card("answer", &label, &text);
    // A later answer to the same question has its own time on screen.
    shown.detail = state.agent.lock().answers.wrapping_add(1).to_string();
    state.agent.lock().answers += 1;
    state.agent.set_card(Some(shown.clone()));
    // Long enough to read, and at least as long as it is being read out.
    tokio::time::sleep(Duration::from_millis((text.chars().count() as u64 * 60).clamp(5_000, 20_000))).await;
    while speak && state.is_speaking() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    if state.agent.card().as_ref() == Some(&shown) {
        state.agent.set_card(None);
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
    state.agent.lock().last_reply = Some(text.clone());
    show_typed(state, cfg, card("typed", name, &text), turn).await;
}

/// Put `text` in place of `selected`, if that is still selected, and show it
/// as [`type_for_agent`] does.
async fn replace_for_agent(
    state: &AppState,
    cfg: &voxctrl_config::AgentConfig,
    name: &str,
    selected: &str,
    text: &str,
    turn: u64,
) {
    let edited = typeable(text);
    if edited.is_empty() {
        return fail(state, cfg.speak_replies, name, &format!("{name} sent nothing to type."), turn).await;
    }
    state.agent.lock().last_reply = Some(edited.clone());
    match voxctrl_inject::replace_selection(selected, &in_place_of(selected, text)).await {
        Ok(true) => {}
        Ok(false) => {
            let message = "The selection changed, so your text was left as it was. Say \"type that\" to the agent to \
                           put the new version at the cursor.";
            return fail(state, cfg.speak_replies, name, message, turn).await;
        }
        Err(e) => {
            let message = format!("The selected text could not be replaced: {e:#}");
            return fail(state, cfg.speak_replies, name, &message, turn).await;
        }
    }
    record(state, &format!("{name} · edited"), &edited);
    let mut typed = card("typed", name, &edited);
    typed.detail = "In place of what you selected. Say \"scratch that\" to put it back.".into();
    show_typed(state, cfg, typed, turn).await;
}

/// Show what went into the window for the reply-window time.
async fn show_typed(state: &AppState, cfg: &voxctrl_config::AgentConfig, mut typed: AgentCard, turn: u64) {
    typed.reply_window_secs = cfg.reply_window_secs.max(3);
    state.agent.set_card(Some(typed));
    tokio::time::sleep(Duration::from_secs(u64::from(cfg.reply_window_secs.max(3)))).await;
    if state.agent.turn() == turn {
        state.agent.set_card(None);
    }
}

/// Put `text` on the clipboard for the user to paste, and show it on the card
/// for the reply-window time, as [`type_for_agent`] does for typed text.
async fn copy_for_agent(state: &AppState, cfg: &voxctrl_config::AgentConfig, name: &str, text: &str, turn: u64) {
    let text = typeable(text);
    if text.is_empty() {
        return fail(state, cfg.speak_replies, name, &format!("{name} sent nothing to copy."), turn).await;
    }
    if let Err(e) = voxctrl_inject::copy_text(&text).await {
        let message = format!("The text could not be put on the clipboard: {e:#}");
        return fail(state, cfg.speak_replies, name, &message, turn).await;
    }
    record(state, &format!("{name} · copied"), &text);
    state.agent.lock().last_reply = Some(text.clone());
    show_typed(state, cfg, card("copied", name, &text), turn).await;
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

async fn run_turn(state: Arc<AppState>, text: String, new_conversation: bool, deliver: Deliver) {
    let hosted = state.config.lock().await.data.account.hosted_mode;
    let app = crate::window::get_app_handle();
    if let (true, Some(app)) = (hosted, &app) {
        // After a long sleep the account's token may have run out: renew it first.
        crate::account::renew_if_due(app).await;
    }
    let mut next = Next::Nothing;
    run_turn_once(
        state.clone(),
        text.clone(),
        new_conversation,
        deliver.clone(),
        if hosted { Try::First } else { Try::Last },
        &mut next,
    )
    .await;
    if let (Next::Renew, Some(app)) = (&next, &app) {
        // The service refused the token (expired, or cut off): renew, then try once more.
        // A session that has ended signs out with its own message instead.
        crate::account::token_refused(app).await;
        next = Next::Nothing;
        run_turn_once(state.clone(), text.clone(), new_conversation, deliver, Try::Renewed, &mut next).await;
    }
    if let Next::Edit { name, turn } = next {
        let problem = match voxctrl_inject::selected_text().await {
            // A newer turn, or "done with Hermes", came first.
            _ if state.agent.turn() != turn => return,
            Ok(Selected::Text(selected)) => {
                let deliver = Deliver::Rewrite { target: selected.clone(), field: selected };
                return run_turn_once(state, text, false, deliver, Try::FollowUp, &mut Next::Nothing).await;
            }
            Ok(Selected::Nothing) => "Select the text you want changed first, then ask again.".to_string(),
            Ok(Selected::Unavailable(reason)) => reason.to_string(),
            Err(e) => format!("The selected text could not be read: {e:#}"),
        };
        let speak_replies = state.config.lock().await.data.agent.speak_replies;
        fail(&state, speak_replies, &name, &problem, turn).await;
    }
}

/// What is left to do after one try at a turn.
enum Next {
    Nothing,
    /// The agent refused its key before the turn began; the person has not been told.
    Renew,
    /// The agent asked for the selected text, to change it (`[[rewrite]]`).
    Edit {
        name: String,
        turn: u64,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Try {
    /// A refused key is left for the caller to renew ([`Next::Renew`]).
    First,
    /// The first and only try.
    Last,
    /// The same request again with a renewed key: already in History.
    Renewed,
    /// The same request again, now with the selected text: already in History.
    FollowUp,
}

impl Try {
    /// Not a request that an earlier try has put in History.
    fn is_a_new_request(self) -> bool {
        matches!(self, Self::First | Self::Last)
    }
}

/// One try at a turn.
async fn run_turn_once(
    state: Arc<AppState>,
    text: String,
    new_conversation: bool,
    deliver: Deliver,
    attempt: Try,
    next: &mut Next,
) {
    let selected = match &deliver {
        Deliver::Rewrite { target, .. } => Some(target.clone()),
        _ => None,
    };
    let typing = deliver != Deliver::Speak;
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
    if attempt.is_a_new_request() {
        record(&state, &format!("You → {name}"), &text);
    }

    // This app can type at the cursor and put text on the clipboard, but
    // cannot read another app's field, so the agent may answer "write Sam a
    // reply" with text to type or "copy that" with text to copy, and ask only
    // for what is selected to change it.
    let access = FieldAccess { type_text: true, rewrite: false, copy: true, selection: true };
    let targets = offered_targets(&state, &agent_cfg).await;
    let mut events = link.start_turn_offering(text, new_conversation, deliver, access, None, targets);
    // A spoken turn's reply may turn out to be text for the cursor: nothing is
    // spoken until its first characters say which.
    let mut decided = typing;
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
                        Marked::Type(rest) | Marked::Copy(rest) => rest,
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
                // Or taught the agent a skill with a schedule.
                crate::schedules::refresh();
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
                    if attempt == Try::First && !streamed && voxctrl_agent::key_refused(&message) {
                        *next = Next::Renew;
                        return;
                    }
                    return fail(&state, agent_cfg.speak_replies, &name, &message, turn).await;
                }
                if let Some(selected) = selected {
                    return replace_for_agent(&state, &agent_cfg, &name, &selected, &text, turn).await;
                }
                if typing {
                    return type_for_agent(&state, &agent_cfg, &name, &text, turn).await;
                }
                match voxctrl_agent::marked(&text) {
                    Marked::Type(body) => return type_for_agent(&state, &agent_cfg, &name, &body, turn).await,
                    Marked::Copy(body) => return copy_for_agent(&state, &agent_cfg, &name, &body, turn).await,
                    Marked::Rewrite { .. } => {
                        *next = Next::Edit { name, turn };
                        return;
                    }
                    Marked::Plain => {}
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
            if !in_use(&cfg.agent) || !cfg.agent.on_server || cfg.engine.remote_openai.endpoint.trim().is_empty() {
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

/// Settings → Vox AI Agent → Usage: the hosted agent's plan, used and left.
pub async fn usage(cfg: &voxctrl_config::AppConfig) -> Result<voxctrl_agent::Usage, String> {
    let service = AgentService::default();
    service.link(cfg).await?.usage().await
}

/// Settings → Account → Devices: the account's encrypted data keys as this
/// computer sees them, or why they can't be read (such as this computer
/// waiting to be approved), and the code this computer shows to be approved.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AgentDevices {
    pub keys: Option<voxctrl_agent::DeviceKeys>,
    pub problem: Option<String>,
    pub this_code: Option<String>,
}

pub async fn devices(cfg: &voxctrl_config::AppConfig) -> Result<AgentDevices, String> {
    let link = AgentService::default().link(cfg).await?;
    let this_code = link.this_device_code().ok();
    Ok(match link.device_keys().await {
        Ok(keys) => AgentDevices { keys: Some(keys), problem: None, this_code },
        Err(problem) => AgentDevices { keys: None, problem: Some(problem), this_code },
    })
}

/// Make a new recovery code (replacing any earlier one), to show once.
pub async fn new_recovery_code(cfg: &voxctrl_config::AppConfig) -> Result<String, String> {
    AgentService::default().link(cfg).await?.new_recovery_code().await
}

/// Approve the new device that shows `code`.
pub async fn approve_device(cfg: &voxctrl_config::AppConfig, code: &str) -> Result<(), String> {
    AgentService::default().link(cfg).await?.approve_device(code).await
}

/// Give this computer the data key with the recovery code.
pub async fn use_recovery_code(cfg: &voxctrl_config::AppConfig, code: &str) -> Result<(), String> {
    AgentService::default().link(cfg).await?.use_recovery_code(code).await
}

/// Settings → Vox AI Agent → soul.md: the one the hosted agent uses now.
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

/// Settings → Vox AI Agent → Memory: the memory file the hosted agent keeps.
pub async fn memory(cfg: &voxctrl_config::AppConfig) -> Result<voxctrl_agent::MemoryFile, String> {
    let service = AgentService::default();
    service.link(cfg).await?.memory().await
}

/// Save the edited memory file. The agent reads all of it on every turn, so
/// the next question uses it.
pub async fn save_memory(
    cfg: &voxctrl_config::AppConfig,
    text: &str,
    max_chars: usize,
) -> Result<voxctrl_agent::MemoryFile, String> {
    let service = AgentService::default();
    service.link(cfg).await?.save_memory(text, max_chars).await
}

/// Settings → Vox AI Agent → Skills: the skills the user taught the hosted agent.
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

/// Set when a skill runs by itself, or `None` to have it wait to be asked.
pub async fn schedule_skill(
    cfg: &voxctrl_config::AppConfig,
    id: &str,
    schedule: Option<&str>,
) -> Result<voxctrl_agent::SkillInfo, String> {
    let service = AgentService::default();
    service.link(cfg).await?.schedule_skill(id, schedule).await
}

/// Delete a skill for good (Settings → Vox AI Agent → Skills → Delete skill).
pub async fn delete_skill(cfg: &voxctrl_config::AppConfig, id: &str) -> Result<(), String> {
    let service = AgentService::default();
    service.link(cfg).await?.delete_skill(id).await
}

/// The ready-made skills the agent offers (Settings → Vox AI Agent → Browse skills).
pub async fn gallery(cfg: &voxctrl_config::AppConfig) -> Result<Vec<voxctrl_agent::GallerySkill>, String> {
    let service = AgentService::default();
    service.link(cfg).await?.gallery().await
}

/// Copy a ready-made skill into the user's own.
pub async fn add_gallery_skill(
    cfg: &voxctrl_config::AppConfig,
    slug: &str,
) -> Result<voxctrl_agent::SkillInfo, String> {
    let service = AgentService::default();
    service.link(cfg).await?.add_gallery_skill(slug).await
}

/// Settings → AI Agent → Export all: everything the hosted agent keeps for
/// the user, written as pretty JSON to `path`. Answers the path written.
pub async fn export_all(cfg: &voxctrl_config::AppConfig, path: &std::path::Path) -> Result<String, String> {
    let service = AgentService::default();
    let export = service.link(cfg).await?.export_all().await?;
    let text = serde_json::to_string_pretty(&export).map_err(|e| format!("Could not write the export ({e})."))?;
    std::fs::write(path, text).map_err(|e| format!("Could not save {} ({e}).", path.display()))?;
    Ok(path.display().to_string())
}

/// Settings → AI Agent → Import: restore an export file into the hosted
/// agent. It adds and never deletes.
pub async fn import_all(
    cfg: &voxctrl_config::AppConfig,
    path: &std::path::Path,
) -> Result<voxctrl_agent::ImportReport, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Could not read {} ({e}).", path.display()))?;
    let service = AgentService::default();
    service.link(cfg).await?.import_all(&text).await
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

    #[tokio::test]
    async fn a_new_install_is_told_to_sign_in_not_that_a_server_is_unreachable() {
        let mut cfg = voxctrl_config::AppConfig { agent: on(), ..Default::default() };
        let error = AgentService::default().link(&cfg).await.err();
        assert_eq!(error.as_deref(), Some(NOT_SET_UP));
        // A server of your own is still asked.
        cfg.engine.remote_openai.endpoint = "http://127.0.0.1:9/v1".into();
        let error = AgentService::default().link(&cfg).await.err();
        assert_ne!(error.as_deref(), Some(NOT_SET_UP));
    }

    #[test]
    fn write_types_exactly_after_the_name_and_in_the_reply_window() {
        let service = AgentService::default();
        let t = notes();
        let carl = named("Carl");
        let write = |text: &str| Some(Action::Write { text: text.into() });
        assert_eq!(
            service.intercept(&carl, false, "Hey Carl, write lunch is at noon.", &t, false),
            write("Lunch is at noon.")
        );
        // Without a wake phrase or the reply window it is ordinary dictation.
        assert_eq!(service.intercept(&carl, false, "Write lunch is at noon.", &t, false), None);
        service.lock().reply_open = true;
        assert_eq!(service.intercept(&carl, false, "Write lunch is at noon.", &t, false), write("Lunch is at noon."));
        assert_eq!(service.intercept(&carl, false, "Write that down.", &t, false), Some(Action::TypeLast));
    }

    #[test]
    fn nothing_goes_to_the_agent_while_it_is_off_or_without_the_wake_word() {
        let service = AgentService::default();
        let off = voxctrl_config::AgentConfig::default();
        let t = notes();
        assert_eq!(service.intercept(&off, false, "Hey Vox, what time is it?", &t, false), None);
        assert_eq!(service.intercept(&on(), false, "tell Hermes hello", &t, false), None);
        assert_eq!(service.intercept(&on(), false, "an ordinary sentence", &t, false), None);
        assert_eq!(service.intercept(&on(), false, "Hey Vox, notes buy milk", &t, false), None);
    }

    #[test]
    fn hey_and_the_agents_name_wakes_it() {
        let service = AgentService::default();
        let t = notes();
        // No name: "Hey Vox".
        assert_eq!(service.intercept(&on(), false, "Hey Vox, what time is it?", &t, false), send("what time is it?"));
        // A name replaces "Hey Vox"; "Vox Control" still works.
        let carl = named("Carl");
        assert_eq!(service.intercept(&carl, false, "Hey Carl, what time is it?", &t, false), send("what time is it?"));
        assert_eq!(service.intercept(&carl, false, "Hey Vox, what time is it?", &t, false), None);
        assert_eq!(service.intercept(&carl, false, "Vox Control, tell Carl hello", &t, false), send("hello"));
        assert_eq!(service.intercept(&carl, false, "Hey Carl, notes buy milk", &t, false), None);
        assert_eq!(service.intercept(&carl, false, "Carl, what time is it?", &t, false), None);
        // Other spellings the user added.
        let karl = voxctrl_config::AgentConfig { also_heard_as: vec!["Karl".into()], ..named("Carl") };
        assert_eq!(service.intercept(&karl, false, "Hey Karl, what time is it?", &t, false), send("what time is it?"));
        assert_eq!(service.wake_words(&karl).name(), "Carl");
        assert_eq!(service.wake_words(&voxctrl_config::AgentConfig { enabled: false, ..karl }).name(), "Vox");
    }

    #[test]
    fn commands_and_replies_are_recognised() {
        let service = AgentService::default();
        let (hermes, t) = (named("Hermes"), notes());
        assert_eq!(
            service.intercept(&hermes, false, "Vox Control, send this to Hermes: did the backup run?", &t, false),
            send("did the backup run?")
        );
        assert_eq!(
            service.intercept(&hermes, false, "Hey Hermes, new conversation, hello", &t, false),
            Some(Action::Send { text: "hello".into(), new_conversation: true })
        );
        assert_eq!(service.intercept(&hermes, false, "Vox Control, done with Hermes", &t, false), Some(Action::End));
        assert_eq!(service.intercept(&hermes, false, "Hey Hermes, we're done", &t, false), Some(Action::End));
        // Stop is the agent's only while it is on screen or speaking.
        assert_eq!(service.intercept(&hermes, false, "Hey Hermes, stop", &t, false), None);
        assert_eq!(service.intercept(&hermes, true, "Hey Hermes, stop", &t, false), Some(Action::Stop));

        // Inside the reply window, plain speech is a reply; a command for
        // something else still goes where it was meant to.
        service.lock().reply_open = true;
        assert_eq!(
            service.intercept(&hermes, false, "Great, how big was it?", &t, false),
            send("Great, how big was it?")
        );
        assert_eq!(service.intercept(&hermes, false, "Hey Hermes, notes buy milk", &t, false), None);
    }

    #[test]
    fn the_users_own_commands_come_before_the_agent() {
        let service = AgentService::default();
        let carl = named("Carl");
        let mut t = notes();
        for (id, label, words) in [
            ("lock", "Lock my screen", "none"),
            ("yt", "search YouTube for", "required"),
            ("write", "Write up", "required"),
            ("claude", "ask Claude", "required"),
        ] {
            t.push(
                serde_json::from_value(
                    serde_json::json!({"id": id, "label": label, "words": words, "delivery": "open"}),
                )
                .unwrap(),
            );
        }
        let run = |id: &str, payload: &str| Some(Action::Command { target_id: id.into(), payload: payload.into() });
        // With the wake phrase the pipeline matches them; the agent stays out.
        for said in [
            "Hey Carl, lock my screen.",
            "Hey Carl, go ahead and lock my screen, please.",
            "Hey Carl, search you tube for lo-fi beats",
            "Vox Control, search YouTube for Carl Sagan",
            "Hey Carl, write up the budget meeting",
            "Hey Carl, ask cloud what time it is",
        ] {
            assert_eq!(service.intercept(&carl, true, said, &t, false), None, "{said}");
            assert_eq!(service.conversation_turn(&carl, true, said, &t), None, "{said}");
        }
        // Without it, plain speech is only a command where the agent listens.
        assert_eq!(service.intercept(&carl, false, "Lock my screen.", &t, false), None);
        assert_eq!(service.conversation_turn(&carl, false, "Lock my screen.", &t), run("lock", ""));
        service.lock().reply_open = true;
        assert_eq!(service.intercept(&carl, false, "Lock my screen.", &t, false), run("lock", ""));
        assert_eq!(service.intercept(&carl, false, "Hey Vox, can you lock my screen?", &t, false), run("lock", ""));
        assert_eq!(
            service.intercept(&carl, false, "Search YouTube for lo-fi beats", &t, false),
            run("yt", "lo-fi beats")
        );
        // What isn't one is still a reply.
        let reply = "Why did you lock my screen?";
        assert_eq!(service.intercept(&carl, false, reply, &t, false), send(reply));
        // A yes or no answers a waiting approval, and a command still runs.
        service.lock().approval = Some(PendingApproval { run_id: "r".into(), request_id: None, generation: None });
        assert_eq!(service.intercept(&carl, false, "Yes.", &t, false), Some(Action::Approve(true)));
        assert_eq!(service.intercept(&carl, false, "Lock my screen.", &t, false), run("lock", ""));
    }

    #[test]
    fn a_hands_free_conversation_needs_no_name() {
        let service = AgentService::default();
        let (carl, t) = (named("Carl"), notes());
        // Plain speech is for the agent although no reply window is open.
        assert_eq!(service.conversation_turn(&carl, false, "Move it to Friday.", &t), send("Move it to Friday."));
        assert_eq!(service.intercept(&carl, false, "Move it to Friday.", &t, false), None);
        // A command for something else still goes there.
        assert_eq!(service.conversation_turn(&carl, false, "Hey Carl, notes buy milk", &t), None);
        // Endings and stops need no name.
        assert_eq!(service.conversation_turn(&carl, false, "Thanks, that's all.", &t), Some(Action::End));
        assert_eq!(service.conversation_turn(&carl, true, "Stop.", &t), Some(Action::Stop));
        assert_eq!(service.conversation_turn(&carl, false, "", &t), None);
        // A waiting approval hears its yes or no first.
        service.lock().approval = Some(PendingApproval { run_id: "r".into(), request_id: None, generation: None });
        assert_eq!(service.conversation_turn(&carl, false, "Cancel", &t), Some(Action::Approve(false)));
    }

    #[test]
    fn type_that_and_type_requests_are_recognised() {
        let service = AgentService::default();
        let (hermes, t) = (named("Hermes"), notes());
        assert_eq!(service.intercept(&hermes, false, "Hey Hermes, type that.", &t, false), Some(Action::TypeLast));
        assert_eq!(
            service.intercept(&hermes, false, "Vox Control, tell Hermes to type that", &t, false),
            Some(Action::TypeLast)
        );
        assert_eq!(
            service.intercept(&hermes, false, "Vox Control, ask Hermes to type a shorter version", &t, false),
            Some(Action::Type { request: "to type a shorter version".into(), new_conversation: false })
        );
        assert_eq!(
            service.intercept(&hermes, false, "Hey Hermes, type a shorter version", &t, false),
            Some(Action::Type { request: "type a shorter version".into(), new_conversation: false })
        );
        // Without the wake phrase or the reply window, "type that" is dictation.
        assert_eq!(service.intercept(&hermes, false, "type that", &t, false), None);
        service.lock().reply_open = true;
        assert_eq!(service.intercept(&hermes, false, "Type that out.", &t, false), Some(Action::TypeLast));
        assert_eq!(
            service.intercept(&hermes, false, "type just the engine names", &t, false),
            Some(Action::Type { request: "type just the engine names".into(), new_conversation: false })
        );
        // An edit is for the selected text.
        assert_eq!(
            service.intercept(&hermes, false, "Rewrite my text to sound formal", &t, false),
            Some(Action::Edit { request: "Rewrite my text to sound formal".into(), new_conversation: false })
        );
        service.lock().reply_open = false;
        assert_eq!(
            service.intercept(&hermes, false, "Hey Hermes, make this shorter.", &t, false),
            Some(Action::Edit { request: "make this shorter.".into(), new_conversation: false })
        );
        assert_eq!(service.intercept(&hermes, false, "Make this shorter.", &t, false), None);
    }

    #[test]
    fn a_request_that_is_tried_again_is_in_history_once() {
        assert!(Try::First.is_a_new_request() && Try::Last.is_a_new_request());
        assert!(!Try::Renewed.is_a_new_request() && !Try::FollowUp.is_a_new_request());
    }

    #[test]
    fn an_edit_keeps_the_space_that_was_selected_around_the_text() {
        assert_eq!(in_place_of(" a long sentence. ", "\"Short.\"\n"), " Short. ");
        assert_eq!(in_place_of("one\ntwo\n", "1\n2"), "1\n2\n");
        assert_eq!(in_place_of("word", "other"), "other");
    }

    #[test]
    fn typed_text_loses_wrapping_quotes_only() {
        assert_eq!(typeable("  \"Short version.\"\n"), "Short version.");
        assert_eq!(typeable("“Hi”"), "Hi");
        assert_eq!(typeable("He said \"hi\" twice"), "He said \"hi\" twice");
        assert_eq!(typeable("\"a\" and \"b\""), "\"a\" and \"b\"");
    }

    #[test]
    fn take_notes_starts_a_recording_only_when_the_agent_writes_notes() {
        let service = AgentService::default();
        let say = |text: &str| service.intercept(&named("Vox"), false, text, &notes(), false);
        assert!(!matches!(say("Hey Vox, take notes."), Some(Action::TakeNotes)));
        service.set_takes_notes(true);
        assert_eq!(say("Hey Vox, take notes."), Some(Action::TakeNotes));
        assert_eq!(say("Hey Vox, please start recording notes"), Some(Action::TakeNotes));
        assert!(!matches!(say("Hey Vox, take notes that the door is green"), Some(Action::TakeNotes)));
        assert_eq!(say("I like to take notes."), None);
    }

    #[test]
    fn an_approval_takes_yes_or_no_and_nothing_else() {
        let service = AgentService::default();
        service.lock().approval = Some(PendingApproval { run_id: "run_1".into(), request_id: None, generation: None });
        assert_eq!(service.intercept(&on(), false, "Yes.", &[], false), Some(Action::Approve(true)));
        assert_eq!(service.intercept(&on(), false, "no, don't", &[], false), Some(Action::Approve(false)));
        assert_eq!(
            service.intercept(&on(), false, "what would that delete?", &[], false),
            Some(Action::ApprovalUnclear)
        );
    }

    #[test]
    fn a_long_reply_keeps_its_end_on_the_card() {
        let long = "word ".repeat(400);
        let shown = tail(&long, CARD_CHARS);
        assert!(shown.chars().count() <= CARD_CHARS + 1 && shown.starts_with('…'));
        assert_eq!(tail("short", CARD_CHARS), "short");
    }
}
