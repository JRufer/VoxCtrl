//! Voice conversations with an AI agent: someone says "Hey Vox, send this to
//! Hermes", and the turn runs on the agent with its reply streamed back
//! (docs/agents.md). [`Agent`] talks to the agent itself; the VoxCtrl server
//! uses it, and so does the app when it is not using a server. [`RemoteAgent`]
//! is the app's side of the server's `/v1/agent` API.
//!
//! The agent runs elsewhere — its own container, this machine, or another one
//! on the tailnet — and is reached through its HTTP API. Whoever holds the
//! [`Agent`] holds the one conversation: on a VoxCtrl server that is the
//! conversation the desktop app and the phone share, and the agent's key never
//! leaves the server.
//!
//! Hermes is the only kind supported so far. Its Runs API is used rather than
//! Chat Completions because it is the one Hermes API with everything a spoken
//! conversation needs: server-side history per session, a live event stream,
//! a stop control and approval prompts.
//!
//! Privacy: nothing said to the agent or by it is logged here, only lengths,
//! timings and outcomes. The conversation id lives in memory and is forgotten
//! on restart; the agent keeps its own transcript, as it does for any chat.

mod clock;
mod daily;
pub mod hosted;
mod notes;
pub mod reminders;
pub mod schedule;
#[cfg(feature = "sealed")]
mod sealed;
#[cfg(feature = "sealed")]
pub use sealed::DeviceKeys;
pub mod speech;
mod words;
pub use clock::Clock;
pub use daily::{PastConversation, PastMessage, PastMessages, Retention, Todo, TodoDraft};
pub use hosted::{
    GallerySkill, ImportReport, LocalTarget, MemoryFile, SkillInfo, SkillList, SkillText, Soul, Usage, UsageCounter,
    MAX_TOOL_OUTPUT_BYTES,
};
pub use notes::Offers;
pub use reminders::{Alarm, Reminder};
pub use speech::{speakable, SentenceBuffer};
pub use words::{SyncedWords, WordBase};

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tracing::{info, warn};

/// What the agent connection needs. The server fills it from `server.toml`,
/// the app from its own settings.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentConfig {
    /// Which agent's API: `hermes`, or `voxagent` for the hosted VoxCtrl
    /// agent (the same Runs API, plus local actions and a usage meter).
    pub kind: String,
    /// The name people say and see: "send this to Hermes".
    pub name: String,
    /// The agent's API address, without `/v1`.
    pub url: String,
    /// The agent's own key (Hermes's `API_SERVER_KEY`).
    pub api_key: String,
    /// Added to the agent's own prompt on every turn; empty = [`DEFAULT_INSTRUCTIONS`].
    pub instructions: String,
    /// Longest one turn may run, in seconds.
    pub timeout_secs: u64,
    /// Minutes without a turn after which the next starts a new conversation.
    pub idle_minutes: u64,
    /// Accept a hosted agent's development test attestation, which proves
    /// nothing about what the service runs. For development servers only.
    pub allow_test_attestation: bool,
    /// Where this device keeps its key for a hosted agent's sealed sessions.
    pub key_dir: Option<std::path::PathBuf>,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            kind: "hermes".into(),
            name: String::new(),
            url: "http://127.0.0.1:8642".into(),
            api_key: String::new(),
            instructions: String::new(),
            timeout_secs: 300,
            idle_minutes: 30,
            allow_test_attestation: false,
            key_dir: None,
        }
    }
}

/// The agent kinds [`Agent::prepare`] accepts.
pub const KINDS: [&str; 2] = ["hermes", hosted::KIND];

/// Sent with every turn unless `agent.instructions` replaces it. The agent adds
/// it on top of its own system prompt, so it keeps its tools and memory.
pub const DEFAULT_INSTRUCTIONS: &str = "Your reply will be spoken aloud by VoxCtrl, on the device the \
user spoke into, in the voice they chose. Answer in one to three short sentences of plain speech. No \
lists, tables, code or markdown unless asked. If you ran something, say what happened, not how. Never \
use a text-to-speech tool or play audio yourself: to say something, put it in your reply.";

/// The instructions sent with a turn: who the agent is ([`voxctrl_commands::identity_instructions`],
/// so it answers to its name and not to "Vox" or its own), then `instructions`
/// (the setting, or [`DEFAULT_INSTRUCTIONS`]), then what this turn adds.
/// VoxCtrl Keys composes a hosted agent's turns the same way.
pub fn turn_instructions(name: &str, instructions: &str, extra: Option<&str>) -> String {
    let identity = voxctrl_commands::identity_instructions(&voxctrl_commands::WakeWords::named(name));
    match extra {
        Some(extra) => format!("{identity}\n\n{instructions}\n\n{extra}"),
        None => format!("{identity}\n\n{instructions}"),
    }
}

/// Added to the instructions of a turn whose reply is typed, not spoken.
pub const TYPE_INSTRUCTIONS: &str = "This reply will not be spoken. VoxCtrl types it into the text field the \
user is writing in, at the cursor, exactly as you write it. Reply with only the text to type: no greeting, no \
explanation, no quotation marks around it, and no markdown unless asked. When the request refers to an earlier \
answer, base the text on that answer. When the field's text is shown, write only what goes at the cursor so it \
reads on naturally, without repeating what is there.";

/// Added to the instructions of a turn that rewrites text in the person's field.
pub const REWRITE_INSTRUCTIONS: &str = "Your reply will be read aloud for the user to approve, then VoxCtrl \
puts it into their text field in place of the text marked TEXT TO CHANGE. Reply with only the new text that \
replaces it: no greeting, no explanation, no quotation marks around it, and no markdown unless the text \
already used it. Keep everything the request does not ask you to change.";

/// What the device a turn comes from can do with the text field the user is
/// writing in. When it can do something, the agent is told so on that turn and
/// answers a request for it with a marker ([`marked`]) the client acts on, so
/// the agent, not a phrase list, decides what was asked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FieldAccess {
    /// Can type text at the cursor (VoxCtrl Keys, this app).
    pub type_text: bool,
    /// Can read the field and replace text in it after a yes (VoxCtrl Keys).
    pub rewrite: bool,
    /// Can put text on the device's clipboard for the user to paste (this app).
    pub copy: bool,
    /// Cannot read the field, but can copy the text the user has selected and
    /// replace it (this app).
    pub selection: bool,
}

/// Starts a reply that is text for the user's field, not speech.
pub const TYPE_MARKER: &str = "[[type]]";
/// A whole reply asking for the field's text so everything in it can be rewritten.
pub const REWRITE_MARKER: &str = "[[rewrite]]";
/// As [`REWRITE_MARKER`], for only the text the agent last put in the field.
pub const REWRITE_LAST_MARKER: &str = "[[rewrite last]]";
/// Starts a reply that is text for the clipboard, not speech and not typed.
pub const COPY_MARKER: &str = "[[copy]]";

impl FieldAccess {
    /// From the `field_access` names a client sends: `type`, `rewrite`, `copy`,
    /// `selection`.
    pub fn from_names<S: AsRef<str>>(names: &[S]) -> Self {
        let has = |n: &str| names.iter().any(|x| x.as_ref().trim().eq_ignore_ascii_case(n));
        Self { type_text: has("type"), rewrite: has("rewrite"), copy: has("copy"), selection: has("selection") }
    }

    /// The names to send for this access.
    pub fn names(&self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if self.type_text {
            names.push("type");
        }
        if self.rewrite {
            names.push("rewrite");
        }
        if self.copy {
            names.push("copy");
        }
        if self.selection {
            names.push("selection");
        }
        names
    }

    /// What the agent is told about the field on an ordinary (spoken) turn.
    pub fn instructions(&self) -> Option<String> {
        if !self.type_text && !self.copy {
            return None;
        }
        let mut text = String::new();
        if self.type_text {
            text.push_str(&format!(
                "VoxCtrl can also put text into the text field the user is writing in on this device (a message, \
                 note, email or document, or wherever their cursor is). When they ask you to write, draft, type, \
                 paste, enter, compose or put something there, or to write it out, never say you cannot: start \
                 your reply with {TYPE_MARKER} and follow it with only the text to put in, with no greeting, \
                 explanation or quotation marks; VoxCtrl types or pastes it for them at the cursor and does not \
                 speak it. When the field's text is shown below the request and they ask you to finish, continue \
                 or add to it, write only what goes at the cursor so it reads on naturally. Use {TYPE_MARKER} \
                 only when they want text in their field; otherwise answer as usual."
            ));
        }
        if self.copy {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&format!(
                "VoxCtrl can also put text on this device's clipboard. When they ask you to copy something, or to \
                 put it on their clipboard so they can paste it themselves, never say you cannot: start your reply \
                 with {COPY_MARKER} and follow it with only the text to copy, with no greeting, explanation or \
                 quotation marks; VoxCtrl puts it on the clipboard and does not speak or type it. \"copy that\" \
                 means your last answer. Use {COPY_MARKER} only when they want text on the clipboard."
            ));
        }
        if self.rewrite && self.type_text {
            text.push_str(&format!(
                " When they ask you to change, rewrite, shorten, fix or reword text that is already in their \
                 field, you have not been given it yet: reply with exactly {REWRITE_MARKER} to work on everything \
                 in the field, or {REWRITE_LAST_MARKER} for only the text you put there last, and nothing else. \
                 VoxCtrl then sends you that text with the same request."
            ));
        } else if self.selection && self.type_text {
            text.push_str(&format!(
                " When they ask you to change, rewrite, shorten, translate, fix or reword text they have selected \
                 or are pointing at on their screen, you have not been given it yet: reply with exactly \
                 {REWRITE_MARKER} and nothing else. VoxCtrl then sends you the selected text with the same request."
            ));
        }
        Some(text)
    }
}

/// The text already in the user's field, sent with a turn so the agent can
/// write something that fits it ("finish this for me"). `cursor` counts
/// characters from the start; past the end means the end.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FieldContext {
    pub text: String,
    pub cursor: usize,
    /// The part of the text the user has selected, when they have.
    pub selection: Option<String>,
}

impl FieldContext {
    /// How the field is shown to the agent, below the request.
    fn describe(&self) -> Option<String> {
        let parts: Vec<String> = [self.describe_text(), self.describe_selection()].into_iter().flatten().collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    fn describe_selection(&self) -> Option<String> {
        let selected = self.selection.as_deref().filter(|s| !s.trim().is_empty())?;
        Some(format!(
            "TEXT THE USER HAS SELECTED (\"this\" in the request usually means it; to change it, reply with exactly \
             {REWRITE_MARKER}, which here means only this text):\n<<<\n{selected}\n>>>"
        ))
    }

    fn describe_text(&self) -> Option<String> {
        if self.text.trim().is_empty() {
            return None;
        }
        let count = self.text.chars().count();
        let shown = if self.cursor >= count {
            format!("{}[CURSOR]", self.text)
        } else {
            let at = self.text.char_indices().nth(self.cursor).map(|(i, _)| i).unwrap_or(self.text.len());
            format!("{}[CURSOR]{}", &self.text[..at], &self.text[at..])
        };
        Some(format!(
            "TEXT ALREADY IN THE FIELD, for context ([CURSOR] is where new text goes; use it only when the \
             request is about this text, and never repeat it):\n<<<\n{shown}\n>>>"
        ))
    }
}

/// What an agent's reply asks of the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Marked {
    /// An ordinary reply, to speak.
    Plain,
    /// Text to type at the cursor: the reply after [`TYPE_MARKER`].
    Type(String),
    /// Text to put on the clipboard: the reply after [`COPY_MARKER`].
    Copy(String),
    /// Send the field's text and ask again; `last` is only what the agent typed last.
    Rewrite { last: bool },
}

/// Whether a reply that has begun with `prefix` carries a marker, as far as can be told yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerState {
    /// Too little has arrived to tell: hold the speech back.
    Undecided,
    Plain,
    Marked,
}

const MARKERS: [&str; 4] = [TYPE_MARKER, COPY_MARKER, REWRITE_LAST_MARKER, REWRITE_MARKER];

/// See [`MarkerState`]. A marker counts only at the very start of the reply.
pub fn marker_state(prefix: &str) -> MarkerState {
    let start = prefix.trim_start().to_ascii_lowercase();
    if start.is_empty() {
        return MarkerState::Undecided;
    }
    if MARKERS.iter().any(|m| start.starts_with(m)) {
        return MarkerState::Marked;
    }
    if MARKERS.iter().any(|m| m.starts_with(start.as_str())) {
        return MarkerState::Undecided;
    }
    MarkerState::Plain
}

/// What a whole reply asks of the field.
pub fn marked(reply: &str) -> Marked {
    let start = reply.trim_start();
    let lower = start.to_ascii_lowercase();
    if lower.starts_with(TYPE_MARKER) {
        return Marked::Type(start[TYPE_MARKER.len()..].trim().to_string());
    }
    if lower.starts_with(COPY_MARKER) {
        return Marked::Copy(start[COPY_MARKER.len()..].trim().to_string());
    }
    if lower.starts_with(REWRITE_LAST_MARKER) {
        return Marked::Rewrite { last: true };
    }
    if lower.starts_with(REWRITE_MARKER) {
        return Marked::Rewrite { last: false };
    }
    Marked::Plain
}

/// What a turn's reply is for. Every turn is spoken unless the client asks
/// for text to put into the field the person is writing in.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Deliver {
    #[default]
    Speak,
    /// Text to type at the cursor: "type a shorter version".
    Type,
    /// A replacement for `target`, which sits in `field` (everything in the
    /// field, which may be the same text): "make it more formal".
    Rewrite { target: String, field: String },
}

impl Deliver {
    /// The `deliver` value clients send.
    pub fn wire_name(&self) -> &'static str {
        match self {
            Deliver::Speak => "speak",
            Deliver::Type => "type",
            Deliver::Rewrite { .. } => "rewrite",
        }
    }

    /// What the agent is sent for `request`, and what is added to its
    /// instructions for this turn.
    pub fn compose(&self, request: &str) -> (String, Option<&'static str>) {
        match self {
            Deliver::Speak => (request.to_string(), None),
            Deliver::Type => (request.to_string(), Some(TYPE_INSTRUCTIONS)),
            Deliver::Rewrite { target, field } => {
                let mut input = format!("{request}\n\nTEXT TO CHANGE:\n<<<\n{target}\n>>>");
                if field.trim() != target.trim() && !field.trim().is_empty() {
                    input.push_str(&format!(
                        "\n\nIt is part of everything in the text field, shown here for context only:\n<<<\n{field}\n>>>"
                    ));
                }
                (input, Some(REWRITE_INSTRUCTIONS))
            }
        }
    }

    /// [`Deliver::compose`], with the text already in the field shown to the
    /// agent on a spoken or type turn (a rewrite carries its own).
    pub fn compose_with(&self, request: &str, context: Option<&FieldContext>) -> (String, Option<&'static str>) {
        let (mut input, extra) = self.compose(request);
        if !matches!(self, Deliver::Rewrite { .. }) {
            if let Some(shown) = context.and_then(FieldContext::describe) {
                input.push_str("\n\n");
                input.push_str(&shown);
            }
        }
        (input, extra)
    }

    /// The characters of the person's text this turn carries.
    pub fn field_chars(&self) -> usize {
        match self {
            Deliver::Rewrite { target, field } => target.chars().count().max(field.chars().count()),
            _ => 0,
        }
    }
}

/// How long the agent gets to accept a connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// How long an agent's word on how many targets it takes is good for.
const TARGET_LIMIT_FRESH: Duration = Duration::from_secs(60 * 60);
/// How long the quick calls (start a run, stop, approve, check) may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(15);
/// Longest input passed on, in characters: a few minutes of speech.
pub const MAX_INPUT_CHARS: usize = 20_000;
/// A tool's argument preview is cut to this for the overlay.
const PREVIEW_CHARS: usize = 160;

/// One step of a turn, as clients receive it (`event: <type>`, JSON data).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TurnEvent {
    /// The agent accepted the turn.
    Started { run_id: String, new_conversation: bool },
    /// The agent started using a tool.
    Tool { tool: String, preview: String },
    /// More of the reply.
    Delta { text: String },
    /// The agent wants a yes or no before it goes on. `request_id` and
    /// `generation` go back unchanged with the answer.
    Approval { request_id: Option<String>, generation: Option<i64>, command: String, description: String },
    /// The agent asks this device to send `text` to its target `target`
    /// (a hosted agent's local action). It comes with an [`TurnEvent::Approval`]
    /// carrying the same `request_id`: the target runs only after a yes, and
    /// its outcome goes back with `send_tool_result`.
    LocalAction { request_id: String, target: String, text: String },
    /// What is left of the plan's allowance (a hosted agent), as
    /// `{"turns": n, "searches": n, "fetches": n}`.
    Usage { remaining: Value },
    /// The turn is over. `status` is `completed`, `failed`, `cancelled` or
    /// `timeout`; `text` is the whole reply, or as much as arrived.
    Done {
        status: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

impl TurnEvent {
    pub fn name(&self) -> &'static str {
        match self {
            TurnEvent::Started { .. } => "started",
            TurnEvent::Tool { .. } => "tool",
            TurnEvent::Delta { .. } => "delta",
            TurnEvent::Approval { .. } => "approval",
            TurnEvent::LocalAction { .. } => "local_action",
            TurnEvent::Usage { .. } => "usage",
            TurnEvent::Done { .. } => "done",
        }
    }

    fn done(status: &str, text: impl Into<String>, error: Option<String>) -> Self {
        TurnEvent::Done { status: status.into(), text: text.into(), error }
    }
}

/// What a connection check found, part by part, so the person is told which
/// part to fix.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Check {
    pub reachable: bool,
    /// `None` when the agent could not be reached to ask.
    pub key_accepted: Option<bool>,
    pub runs: bool,
    pub stop: bool,
    pub approvals: bool,
    /// The first problem, in words; `None` when everything needed is there.
    pub problem: Option<String>,
    /// Set when the address sends the key and your words unencrypted outside
    /// this machine, a Docker network or a tailnet.
    pub warning: Option<String>,
    /// What the agent says it is (`voxagent`, `hermes`), when it says.
    pub platform: Option<String>,
    /// The agent can ask this device to use its targets (local actions).
    pub local_actions: bool,
    /// Requests travel end-to-end encrypted in a sealed session.
    pub sealed: bool,
}

/// Why a stop or an approval could not be passed on.
#[derive(Debug)]
pub enum ControlError {
    Invalid(String),
    Upstream(String),
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ControlError::Invalid(m) | ControlError::Upstream(m) => f.write_str(m),
        }
    }
}

struct Conversation {
    session_id: String,
    last_used: Instant,
}

/// The agent behind this server, and the conversation clients share with it.
pub struct Agent {
    http: reqwest::Client,
    base: String,
    api_key: String,
    name: String,
    kind: String,
    instructions: String,
    timeout: Duration,
    idle: Duration,
    conversation: Mutex<Option<Conversation>>,
    allow_test_attestation: bool,
    key_dir: Option<std::path::PathBuf>,
    /// How requests reach the agent, decided on first use.
    transport: tokio::sync::Mutex<Option<Transport>>,
    /// How many targets a hosted agent takes on a turn, and when it said so.
    target_limit: Mutex<Option<(usize, Instant)>>,
}

/// How an [`Agent`]'s requests travel.
#[derive(Clone)]
enum Transport {
    /// Plain HTTPS (or HTTP) to the Runs API: Hermes, or a hosted agent in
    /// developer mode that offers no sealed sessions.
    Plain,
    /// End-to-end encrypted inside a hosted agent's sealed session.
    #[cfg(feature = "sealed")]
    Sealed(Arc<sealed::SealedLink>),
}

/// A JSON answer: status and body (`Null` when there is none).
type Answer = (u16, Value);

impl Agent {
    /// Set up the connection and check it once, so a wrong address or key shows
    /// in the log at startup. Neither is fatal: the agent may start later.
    pub async fn prepare(config: &AgentConfig) -> Result<Self> {
        let kind = config.kind.trim().to_ascii_lowercase();
        if !KINDS.contains(&kind.as_str()) {
            bail!("The agent kind '{}' is not supported. Use \"hermes\" or \"voxagent\".", config.kind);
        }
        let url = config.url.trim().trim_end_matches('/');
        if url.is_empty() {
            bail!(
                "The agent is on but its address is empty. Set it to the agent's API address, such as \
                 http://hermes:8642 for a Hermes container on the same Docker network."
            );
        }
        let parsed = reqwest::Url::parse(url)
            .with_context(|| format!("The agent address '{url}' is not an address such as http://hermes:8642"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            bail!("The agent address must start with http:// or https://, got '{url}'");
        }
        if config.api_key.trim().is_empty() {
            if kind == hosted::KIND {
                bail!("The agent is on but its key is empty. Copy your hosted agent key into the agent key setting.");
            }
            bail!(
                "The agent is on but its key is empty. Hermes needs its API_SERVER_KEY on every \
                 request: copy it into the agent key setting."
            );
        }
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .context("Could not set up the connection to the agent")?;
        let agent = Self {
            http,
            base: url.trim_end_matches("/v1").to_string(),
            api_key: config.api_key.trim().to_string(),
            name: voxctrl_commands::WakeWords::named(&config.name).name().to_string(),
            instructions: Some(config.instructions.trim())
                .filter(|i| !i.is_empty())
                .unwrap_or(DEFAULT_INSTRUCTIONS)
                .to_string(),
            timeout: Duration::from_secs(config.timeout_secs.max(10)),
            idle: Duration::from_secs(config.idle_minutes.max(1) * 60),
            kind,
            conversation: Mutex::new(None),
            allow_test_attestation: config.allow_test_attestation,
            key_dir: config.key_dir.clone(),
            transport: tokio::sync::Mutex::new(None),
            target_limit: Mutex::new(None),
        };
        if let Some(warning) = plain_http_warning(&agent.base) {
            warn!("{warning}");
        }
        let check = agent.check().await;
        match &check.problem {
            // Name and address as fields: only the message reaches the log a
            // bug report quotes.
            None => info!(agent = %agent.name, url = %agent.base, "The agent is reachable"),
            Some(problem) => warn!("{problem}"),
        }
        Ok(agent)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// How requests reach the agent. A hosted agent that answers the plain
    /// API without offering sealed sessions (developer mode) is used plainly;
    /// one that offers them, or keeps its API inside them (production), only
    /// through a sealed session. The error is in words for the person.
    async fn transport(&self) -> std::result::Result<Transport, String> {
        if self.kind != hosted::KIND {
            return Ok(Transport::Plain);
        }
        let mut chosen = self.transport.lock().await;
        if let Some(transport) = chosen.as_ref() {
            return Ok(transport.clone());
        }
        let probe = self
            .http
            .get(format!("{}/v1/capabilities", self.base))
            .bearer_auth(&self.api_key)
            .timeout(CALL_TIMEOUT)
            .send()
            .await;
        let sealed_only = match probe {
            Ok(r) if r.status().is_success() => {
                let body = r.json::<Value>().await.unwrap_or(Value::Null);
                body.pointer("/features/sealed_transport").and_then(Value::as_bool) == Some(true)
            }
            // Production keeps every /v1 route inside sealed sessions.
            Ok(r) if r.status() == reqwest::StatusCode::NOT_FOUND => true,
            // Unreachable, or a refused key: the plain calls say which.
            _ => return Ok(Transport::Plain),
        };
        if !sealed_only {
            *chosen = Some(Transport::Plain);
            return Ok(Transport::Plain);
        }
        #[cfg(feature = "sealed")]
        {
            let link = sealed::SealedLink::open(
                &self.base,
                &self.api_key,
                self.key_dir.as_deref(),
                self.allow_test_attestation,
                &self.name,
            )
            .await?;
            info!("{}: end-to-end encrypted session open", self.name);
            let transport = Transport::Sealed(Arc::new(link));
            *chosen = Some(transport.clone());
            Ok(transport)
        }
        #[cfg(not(feature = "sealed"))]
        {
            let _ = (&self.key_dir, self.allow_test_attestation);
            Err(format!("{} needs end-to-end encrypted sessions, and this build of VoxCtrl has none.", self.name))
        }
    }

    /// The sealed session, opening it if needed; `Err` when this agent is used
    /// plainly (Hermes, or a hosted agent in developer mode).
    #[cfg(feature = "sealed")]
    async fn sealed_link(&self) -> std::result::Result<Arc<sealed::SealedLink>, String> {
        match self.transport().await? {
            Transport::Sealed(link) => Ok(link),
            Transport::Plain => Err(format!(
                "{} keeps no encrypted data key here: this server does not use end-to-end encryption.",
                self.name
            )),
        }
    }

    /// Settings → Account → Devices: the account's encrypted data keys as this
    /// computer sees them.
    #[cfg(feature = "sealed")]
    pub async fn device_keys(&self) -> std::result::Result<DeviceKeys, String> {
        self.sealed_link().await?.device_keys().await
    }

    /// The code this computer shows so another device can approve it.
    #[cfg(feature = "sealed")]
    pub fn this_device_code(&self) -> std::result::Result<String, String> {
        sealed::this_device_code(self.key_dir.as_deref(), &self.name)
    }

    /// Make a new recovery code (replacing any earlier one). Shown once.
    #[cfg(feature = "sealed")]
    pub async fn new_recovery_code(&self) -> std::result::Result<String, String> {
        self.sealed_link().await?.new_recovery_code().await
    }

    /// Approve the new device that shows `code`.
    #[cfg(feature = "sealed")]
    pub async fn approve_device(&self, code: &str) -> std::result::Result<(), String> {
        self.sealed_link().await?.approve_device(code).await
    }

    /// Give this computer the data key with the recovery code; the next
    /// request opens a session that holds it.
    #[cfg(feature = "sealed")]
    pub async fn use_recovery_code(&self, code: &str) -> std::result::Result<(), String> {
        sealed::use_recovery_code(
            &self.base,
            &self.api_key,
            self.key_dir.as_deref(),
            self.allow_test_attestation,
            &self.name,
            code,
        )
        .await?;
        *self.transport.lock().await = None;
        self.transport().await.map(|_| ())
    }

    /// Whether requests go through a sealed session.
    async fn is_sealed(&self) -> bool {
        #[cfg(feature = "sealed")]
        if let Some(Transport::Sealed(_)) = self.transport.lock().await.as_ref() {
            return true;
        }
        false
    }

    /// One JSON request to the agent's `/v1` API, plain or sealed. `Err` when
    /// it could not be sent or answered, in words for the person.
    async fn api(
        &self,
        method: reqwest::Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&Value>,
    ) -> std::result::Result<Answer, String> {
        self.api_within(CALL_TIMEOUT, method, path, headers, body).await
    }

    /// [`api`](Self::api) for a call that takes the agent longer than most.
    async fn api_within(
        &self,
        timeout: Duration,
        method: reqwest::Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&Value>,
    ) -> std::result::Result<Answer, String> {
        match self.transport().await? {
            Transport::Plain => {
                let mut request = self
                    .http
                    .request(method, format!("{}{path}", self.base))
                    .bearer_auth(&self.api_key)
                    .timeout(timeout);
                for (name, value) in headers {
                    request = request.header(*name, *value);
                }
                if let Some(body) = body {
                    request = request.json(body);
                }
                let response = request
                    .send()
                    .await
                    .map_err(|e| format!("{} could not be reached ({}).", self.name, describe(&e)))?;
                let status = response.status().as_u16();
                Ok((status, response.json::<Value>().await.unwrap_or(Value::Null)))
            }
            #[cfg(feature = "sealed")]
            Transport::Sealed(link) => link
                .request(method.as_str(), path, headers, body, timeout)
                .await
                .map_err(|e| format!("{} could not be reached ({e}).", self.name)),
        }
    }

    /// A run's event stream, each item the JSON of one event. `None` when it
    /// could not be opened.
    async fn event_stream(&self, run_id: &str) -> Option<futures_util::stream::BoxStream<'static, Value>> {
        match self.transport().await.ok()? {
            Transport::Plain => {
                let response = self
                    .http
                    .get(format!("{}/v1/runs/{run_id}/events", self.base))
                    .bearer_auth(&self.api_key)
                    .header(reqwest::header::ACCEPT, "text/event-stream")
                    .send()
                    .await
                    .ok()
                    .filter(|r| r.status().is_success())?;
                let mut parser = SseParser::default();
                let events = response.bytes_stream().take_while(|chunk| std::future::ready(chunk.is_ok())).flat_map(
                    move |chunk| {
                        let frames = chunk.map(|c| parser.feed(&c)).unwrap_or_default();
                        futures_util::stream::iter(
                            frames.into_iter().filter_map(|data| serde_json::from_str::<Value>(&data).ok()),
                        )
                    },
                );
                Some(events.boxed())
            }
            #[cfg(feature = "sealed")]
            Transport::Sealed(link) => link.events(run_id).await.ok(),
        }
    }

    /// For `GET /v1/agent`.
    pub fn status(&self) -> Value {
        let conversation = self.conversation.lock().unwrap();
        let active = conversation.as_ref().filter(|c| c.last_used.elapsed() < self.idle);
        json!({
            "available": true,
            "kind": self.kind,
            "name": self.name,
            // Turns may ask for a reply to type or a rewrite (VoxCtrl 1.0.3).
            "deliver": ["speak", "type", "rewrite"],
            // Turns may say what the device can do with the text field (1.0.4).
            // `copy` from 1.0.32.
            "field_access": ["type", "rewrite", "copy", "selection"],
            // Turns may carry local actions and the usage meter (1.0.9).
            "local_actions": self.kind == hosted::KIND,
            "usage": self.kind == hosted::KIND,
            "conversation": {
                "active": active.is_some(),
                "idle_seconds": active.map(|c| c.last_used.elapsed().as_secs()),
                "ends_after_idle_seconds": self.idle.as_secs(),
            },
        })
    }

    /// Ask the agent whether it is there, takes the key, and offers what a
    /// voice conversation needs.
    pub async fn check(&self) -> Check {
        let mut check = Check { warning: plain_http_warning(&self.base), ..Check::default() };
        let health = self.http.get(format!("{}/health", self.base)).timeout(CALL_TIMEOUT).send().await;
        match health {
            Ok(r) if r.status().is_success() => check.reachable = true,
            Ok(r) => {
                check.problem = Some(format!(
                    "{} at {} answered HTTP {} to a health check. Is that the agent's API address \
                     (Hermes's API server listens on port 8642)?",
                    self.name,
                    self.base,
                    r.status().as_u16()
                ));
                return check;
            }
            Err(e) => {
                check.problem = Some(format!(
                    "{} is not reachable at {} ({}). Check the agent address, that {}'s API server is on \
                     (API_SERVER_ENABLED=true) and that it listens where it can be reached from here.",
                    self.name,
                    self.base,
                    describe(&e),
                    self.name
                ));
                return check;
            }
        }
        let capabilities = match self.transport().await {
            Ok(_) => self.api(reqwest::Method::GET, "/v1/capabilities", &[], None).await,
            Err(problem) => {
                check.key_accepted = None;
                check.problem = Some(problem);
                return check;
            }
        };
        let body = match capabilities {
            Ok((401 | 403, _)) => {
                check.key_accepted = Some(false);
                check.problem = Some(if self.kind == hosted::KIND {
                    format!("{} did not accept the key. Check the hosted agent key.", self.name)
                } else {
                    format!("{} did not accept the key. The agent key must be its API_SERVER_KEY.", self.name)
                });
                return check;
            }
            Ok((status, body)) if (200..300).contains(&status) => {
                check.key_accepted = Some(true);
                body
            }
            Ok((status, _)) => {
                check.problem = Some(format!(
                    "{} answered HTTP {status} when asked what it supports; it may be too old for voice \
                     conversations. Update it.",
                    self.name
                ));
                return check;
            }
            Err(problem) => {
                check.problem = Some(problem.replace("could not be reached", "stopped answering"));
                return check;
            }
        };
        let feature = |name: &str| body.pointer(&format!("/features/{name}")).and_then(Value::as_bool) == Some(true);
        check.runs = feature("run_submission") && feature("run_events_sse");
        check.stop = feature("run_stop");
        // Older builds answer approvals without advertising them.
        check.approvals = feature("run_approval") || check.runs;
        if !check.runs {
            check.problem = Some(format!(
                "This version of {} does not offer the Runs API that voice conversations use. Update it.",
                self.name
            ));
        } else if !check.stop {
            check.problem = Some(format!("This version of {} cannot stop a run on request. Update it.", self.name));
        }
        hosted::read_capabilities(&body, &self.name, self.is_sealed().await, &mut check);
        check
    }

    /// The conversation a new turn belongs to, and whether it was just started.
    fn conversation_for_turn(&self, start_new: bool) -> (String, bool) {
        let mut conversation = self.conversation.lock().unwrap();
        if !start_new {
            if let Some(c) = conversation.as_mut().filter(|c| c.last_used.elapsed() < self.idle) {
                c.last_used = Instant::now();
                return (c.session_id.clone(), false);
            }
        }
        let session_id = Self::new_session();
        *conversation = Some(Conversation { session_id: session_id.clone(), last_used: Instant::now() });
        (session_id, true)
    }

    fn new_session() -> String {
        format!("voxctrl-{}", random_hex(12))
    }

    fn touch(&self, session_id: &str) {
        if let Some(c) = self.conversation.lock().unwrap().as_mut().filter(|c| c.session_id == session_id) {
            c.last_used = Instant::now();
        }
    }

    /// End the shared conversation. The agent keeps its own copy of it.
    pub fn end_conversation(&self) -> bool {
        self.conversation.lock().unwrap().take().is_some()
    }

    /// Start a turn; its events arrive on the returned channel, ending with
    /// exactly one `Done`. The turn keeps running if the receiver is dropped:
    /// the person may answer from another device.
    pub fn start_turn(self: &Arc<Self>, input: String, start_new: bool) -> mpsc::Receiver<TurnEvent> {
        self.start_turn_for(input, start_new, Deliver::Speak)
    }

    /// [`Agent::start_turn`], with the reply meant for `deliver`.
    pub fn start_turn_for(
        self: &Arc<Self>,
        input: String,
        start_new: bool,
        deliver: Deliver,
    ) -> mpsc::Receiver<TurnEvent> {
        self.start_turn_with(input, start_new, deliver, FieldAccess::default(), None)
    }

    /// [`Agent::start_turn_for`], from a device that can do `access` with the
    /// user's field, showing the agent `context`, the text already in it.
    pub fn start_turn_with(
        self: &Arc<Self>,
        input: String,
        start_new: bool,
        deliver: Deliver,
        access: FieldAccess,
        context: Option<FieldContext>,
    ) -> mpsc::Receiver<TurnEvent> {
        self.start_turn_offering(input, start_new, deliver, access, context, Vec::new())
    }

    /// [`Agent::start_turn_with`], offering a hosted agent the device's
    /// `targets` for local actions. Other agents are never told of them.
    /// The person is taken to be in this machine's time zone.
    pub fn start_turn_offering(
        self: &Arc<Self>,
        input: String,
        start_new: bool,
        deliver: Deliver,
        access: FieldAccess,
        context: Option<FieldContext>,
        targets: Vec<LocalTarget>,
    ) -> mpsc::Receiver<TurnEvent> {
        self.start_turn_at(input, start_new, deliver, access, context, targets, Clock::local())
    }

    /// [`Agent::start_turn_offering`] for a person whose device is on `clock`
    /// (a server passes on its client's; an unknown clock tells the agent nothing).
    // One turn's every part, as the start_turn_* calls take them.
    #[allow(clippy::too_many_arguments)]
    pub fn start_turn_at(
        self: &Arc<Self>,
        input: String,
        start_new: bool,
        deliver: Deliver,
        access: FieldAccess,
        context: Option<FieldContext>,
        targets: Vec<LocalTarget>,
        clock: Clock,
    ) -> mpsc::Receiver<TurnEvent> {
        let clock = clock.clean();
        let (tx, rx) = mpsc::channel(64);
        let agent = self.clone();
        let targets = if agent.kind == hosted::KIND { hosted::clean_targets(&targets) } else { Vec::new() };
        tokio::spawn(async move {
            let started = Instant::now();
            let chars = input.chars().count() + deliver.field_chars();
            let outcome = agent.run_turn(input, start_new, deliver, access, context, &targets, &clock, &tx).await;
            // Lengths and outcomes, never the words: this log stays on disk.
            if let TurnEvent::Done { status, text, .. } = &outcome {
                info!(
                    "Agent turn: {chars} characters to {}, {status} in {} ms, {} characters back",
                    agent.name,
                    started.elapsed().as_millis(),
                    text.chars().count()
                );
            }
            let _ = tx.send(outcome).await;
        });
        rx
    }

    /// Everything but the final `Done`, which is returned.
    // One turn's every part, passed straight on from the public start_turn_* calls.
    #[allow(clippy::too_many_arguments)]
    async fn run_turn(
        &self,
        input: String,
        start_new: bool,
        deliver: Deliver,
        access: FieldAccess,
        context: Option<FieldContext>,
        targets: &[LocalTarget],
        clock: &Clock,
        tx: &mpsc::Sender<TurnEvent>,
    ) -> TurnEvent {
        let (session_id, fresh) = self.conversation_for_turn(start_new);
        let (input, extra) = deliver.compose_with(&input, context.as_ref());
        // A spoken turn from a device that can type is told so, so the agent
        // can answer "write Sam a reply" with text for the field.
        let extra = match (extra, deliver == Deliver::Speak) {
            (Some(extra), _) => Some(extra.to_string()),
            (None, true) => access.instructions(),
            (None, false) => None,
        };
        self.run_in(&session_id, fresh, &input, extra.as_deref(), targets, clock, tx).await
    }

    /// Run one turn in the conversation `session_id`, `fresh` when it has just begun.
    #[allow(clippy::too_many_arguments)]
    async fn run_in(
        &self,
        session_id: &str,
        fresh: bool,
        input: &str,
        extra: Option<&str>,
        targets: &[LocalTarget],
        clock: &Clock,
        tx: &mpsc::Sender<TurnEvent>,
    ) -> TurnEvent {
        let run_id = match self.submit(input, session_id, extra, targets, clock).await {
            Ok(run_id) => run_id,
            Err(message) => {
                warn!("Agent turn not started: {message}");
                return TurnEvent::done("failed", "", Some(message));
            }
        };
        let _ = tx.send(TurnEvent::Started { run_id: run_id.clone(), new_conversation: fresh }).await;

        let mut text = String::new();
        let streamed = tokio::time::timeout(self.timeout, self.follow(&run_id, &mut text, tx)).await;
        self.touch(session_id);
        match streamed {
            Ok(Some(done)) => done,
            Ok(None) => self.settle(&run_id, text).await,
            Err(_) => {
                let _ = self.stop(&run_id).await;
                TurnEvent::done(
                    "timeout",
                    text,
                    Some(format!(
                        "{} took longer than {} seconds, so the turn was stopped. A longer agent timeout \
                         gives it more time.",
                        self.name,
                        self.timeout.as_secs()
                    )),
                )
            }
        }
    }

    /// The `targets` to send: all of them only to an agent that says it takes
    /// so many, since one that takes fewer refuses the turn.
    async fn targets_for_turn<'a>(&self, targets: &'a [LocalTarget]) -> &'a [LocalTarget] {
        if targets.len() <= hosted::OLD_MAX_TARGETS {
            return targets;
        }
        let known = *self.target_limit.lock().unwrap();
        let limit = match known {
            Some((limit, asked)) if asked.elapsed() < TARGET_LIMIT_FRESH => limit,
            _ => match self.api(reqwest::Method::GET, "/v1/capabilities", &[], None).await {
                Ok((status, body)) if (200..300).contains(&status) => {
                    let limit = hosted::target_limit(&body);
                    *self.target_limit.lock().unwrap() = Some((limit, Instant::now()));
                    limit
                }
                // The turn itself says what is wrong.
                _ => hosted::OLD_MAX_TARGETS,
            },
        };
        &targets[..targets.len().min(limit)]
    }

    /// `POST /v1/runs`; the run's id.
    async fn submit(
        &self,
        input: &str,
        session_id: &str,
        extra: Option<&str>,
        targets: &[LocalTarget],
        clock: &Clock,
    ) -> std::result::Result<String, String> {
        // A hosted agent puts the time where it keeps its prompt cacheable;
        // Hermes is told in the instructions.
        let hosted = self.kind == hosted::KIND;
        let now = if hosted { None } else { clock.sentence(chrono::Utc::now()) };
        let extra = match (extra, now) {
            (Some(extra), Some(now)) => Some(format!("{extra}\n\n{now}")),
            (extra, now) => extra.map(str::to_string).or(now),
        };
        let instructions = turn_instructions(&self.name, &self.instructions, extra.as_deref());
        let mut body = json!({ "input": input, "session_id": session_id, "instructions": instructions });
        let mut targets = self.targets_for_turn(targets).await;
        // Names and descriptions only: what a target runs never leaves this device.
        if !targets.is_empty() {
            body["local_targets"] = json!(targets);
        }
        if hosted {
            if let (Value::Object(body), Value::Object(fields)) = (&mut body, json!(clock)) {
                body.extend(fields);
            }
        }
        // A retry after a dropped connection must never run a command twice.
        let (status, answer) = loop {
            let idempotency = format!("voxctrl-{}", random_hex(16));
            let (status, answer) =
                self.api(reqwest::Method::POST, "/v1/runs", &[("Idempotency-Key", &idempotency)], Some(&body)).await?;
            if !hosted::may_be_too_many(status, targets.len()) {
                break (status, answer);
            }
            // It takes fewer than it said (it went back to an older version).
            // Nothing was started, so ask again with what every version takes.
            *self.target_limit.lock().unwrap() = Some((hosted::OLD_MAX_TARGETS, Instant::now()));
            targets = &targets[..hosted::OLD_MAX_TARGETS];
            body["local_targets"] = json!(targets);
        };
        let status = reqwest::StatusCode::from_u16(status).unwrap_or(reqwest::StatusCode::BAD_GATEWAY);
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(format!("{} did not accept the agent key.", self.name));
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status == reqwest::StatusCode::SERVICE_UNAVAILABLE {
            // A hosted agent says why: the plan's allowance is used up, or it is busy.
            return Err(stated_error(&answer)
                .unwrap_or_else(|| format!("{} is busy with other runs. Try again in a moment.", self.name)));
        }
        if !status.is_success() {
            return Err(format!("{} refused the turn: {}", self.name, error_message(&answer, status.as_u16())));
        }
        answer
            .get("run_id")
            .and_then(Value::as_str)
            .filter(|id| valid_run_id(id))
            .map(str::to_string)
            .ok_or_else(|| format!("{} accepted the turn but gave no run id.", self.name))
    }

    /// Follow the run's event stream. `Some(Done)` when it ended; `None` when
    /// the stream closed first.
    async fn follow(&self, run_id: &str, text: &mut String, tx: &mpsc::Sender<TurnEvent>) -> Option<TurnEvent> {
        let mut events = self.event_stream(run_id).await?;
        while let Some(event) = events.next().await {
            match translate(&event, text) {
                Some(done @ TurnEvent::Done { .. }) => return Some(done),
                Some(step) => {
                    // A client that hung up stops getting steps; the turn goes on.
                    let _ = tx.send(step).await;
                }
                None => {}
            }
        }
        None
    }

    /// The stream closed before the run said it was over: ask the run itself.
    async fn settle(&self, run_id: &str, text: String) -> TurnEvent {
        let run = match self.api(reqwest::Method::GET, &format!("/v1/runs/{run_id}"), &[], None).await {
            Ok((status, run)) if (200..300).contains(&status) => run,
            _ => Value::Null,
        };
        let status = run.get("status").and_then(Value::as_str).unwrap_or("");
        let output = run.get("output").and_then(Value::as_str).map(str::to_string);
        match status {
            "completed" => TurnEvent::done("completed", output.unwrap_or(text), None),
            "cancelled" | "interrupted" => TurnEvent::done("cancelled", text, None),
            "failed" => TurnEvent::done("failed", text, Some(error_text(&run, &self.name))),
            _ => TurnEvent::done(
                "failed",
                text,
                Some(format!("The connection to {} dropped before the reply finished.", self.name)),
            ),
        }
    }

    /// Ask the agent to stop a run.
    pub async fn stop(&self, run_id: &str) -> std::result::Result<(), ControlError> {
        if !valid_run_id(run_id) {
            return Err(ControlError::Invalid("That is not a run id.".into()));
        }
        self.control(&format!("/v1/runs/{run_id}/stop"), json!({})).await
    }

    /// Answer an approval prompt: `approve` runs the action once, otherwise it
    /// is denied. Never anything wider than once.
    pub async fn answer_approval(
        &self,
        run_id: &str,
        request_id: Option<&str>,
        generation: Option<i64>,
        approve: bool,
    ) -> std::result::Result<(), ControlError> {
        if !valid_run_id(run_id) {
            return Err(ControlError::Invalid("That is not a run id.".into()));
        }
        let choice = if approve { "once" } else { "deny" };
        // Hermes's session authority wants exactly these three fields; its
        // older approval path takes the choice and, optionally, the request.
        let body = match (request_id, generation) {
            (Some(id), Some(generation)) => {
                json!({ "request_id": id, "execution_generation": generation, "choice": choice })
            }
            (Some(id), None) => json!({ "request_id": id, "choice": choice }),
            _ => json!({ "choice": choice }),
        };
        self.control(&format!("/v1/runs/{run_id}/approval"), body).await
    }

    /// Report what a local action did (`POST /v1/runs/{id}/tool_result`).
    /// `output` is cut to [`MAX_TOOL_OUTPUT_BYTES`].
    pub async fn send_tool_result(
        &self,
        run_id: &str,
        request_id: &str,
        ok: bool,
        output: &str,
    ) -> std::result::Result<(), ControlError> {
        if !valid_run_id(run_id) {
            return Err(ControlError::Invalid("That is not a run id.".into()));
        }
        let body = hosted::tool_result_body(request_id, ok, output).map_err(ControlError::Invalid)?;
        self.control(&format!("/v1/runs/{run_id}/tool_result"), body).await
    }

    /// The plan's allowance, used and left (`GET /v1/me/usage`). Only a
    /// hosted agent has one.
    pub async fn usage(&self) -> std::result::Result<Usage, String> {
        if self.kind != hosted::KIND {
            return Err(format!("{} has no usage meter.", self.name));
        }
        let (status, body) = self.api(reqwest::Method::GET, "/v1/me/usage", &[], None).await?;
        if !(200..300).contains(&status) {
            return Err(format!("{}: {}", self.name, error_message(&body, status)));
        }
        Ok(Usage::from_json(&body))
    }

    /// The reminders and timers still to come (`GET /v1/tasks`: open tasks
    /// with a due time). Only a hosted agent sets them.
    pub async fn reminders(&self) -> std::result::Result<Vec<Reminder>, String> {
        if self.kind != hosted::KIND {
            return Err(format!("{} sets no reminders here: only the hosted VoxCtrl agent does.", self.name));
        }
        let (status, body) = self.api(reqwest::Method::GET, "/v1/tasks?status=open", &[], None).await?;
        if !(200..300).contains(&status) {
            return Err(format!("{}: {}", self.name, error_message(&body, status)));
        }
        Ok(reminders::from_tasks(&body, chrono::Utc::now()))
    }

    /// The user's soul.md (`GET /v1/me/soul`). Only a hosted agent keeps one.
    pub async fn soul(&self) -> std::result::Result<Soul, String> {
        self.soul_call(reqwest::Method::GET, None).await
    }

    /// Replace the user's soul.md (`PUT /v1/me/soul`); blank text goes back to
    /// the agent's default. The agent's next turn uses it.
    pub async fn save_soul(&self, text: &str, max_chars: usize) -> std::result::Result<Soul, String> {
        let body = hosted::soul_body(text, max_chars)?;
        self.soul_call(reqwest::Method::PUT, Some(&body)).await
    }

    async fn soul_call(&self, method: reqwest::Method, body: Option<&Value>) -> std::result::Result<Soul, String> {
        if self.kind != hosted::KIND {
            return Err(format!("{} keeps no soul.md here: only the hosted VoxCtrl agent does.", self.name));
        }
        let (status, answer) = self.api(method, "/v1/me/soul", &[], body).await?;
        if status == 404 || status == 405 {
            return Err(format!("{} is too old to keep a soul.md.", self.name));
        }
        if !(200..300).contains(&status) {
            return Err(format!("{}: {}", self.name, error_message(&answer, status)));
        }
        Soul::from_json(&answer).ok_or_else(|| format!("{} gave an answer without a soul.md.", self.name))
    }

    /// The user's memory file (`GET /v1/me/memory`). Only a hosted agent keeps one.
    pub async fn memory(&self) -> std::result::Result<MemoryFile, String> {
        self.memory_call(reqwest::Method::GET, None).await
    }

    /// Replace the user's memory file (`PUT /v1/me/memory`); blank text empties
    /// it. The agent's next turn uses it.
    pub async fn save_memory(&self, text: &str, max_chars: usize) -> std::result::Result<MemoryFile, String> {
        let body = hosted::memory_body(text, max_chars)?;
        self.memory_call(reqwest::Method::PUT, Some(&body)).await
    }

    async fn memory_call(
        &self,
        method: reqwest::Method,
        body: Option<&Value>,
    ) -> std::result::Result<MemoryFile, String> {
        if self.kind != hosted::KIND {
            return Err(format!("{} keeps no memory file here: only the hosted VoxCtrl agent does.", self.name));
        }
        let (status, answer) = self.api(method, "/v1/me/memory", &[], body).await?;
        if status == 404 || status == 405 {
            return Err(format!("{} is too old to keep a memory file.", self.name));
        }
        if !(200..300).contains(&status) {
            return Err(format!("{}: {}", self.name, error_message(&answer, status)));
        }
        MemoryFile::from_json(&answer).ok_or_else(|| format!("{} gave an answer without a memory file.", self.name))
    }

    /// The skills the user taught the agent (`GET /v1/skills`). Only a hosted
    /// agent keeps them.
    pub async fn skills(&self) -> std::result::Result<SkillList, String> {
        let answer = self.skill_call(reqwest::Method::GET, "/v1/skills", None).await?;
        SkillList::from_json(&answer).ok_or_else(|| format!("{} gave an answer without a skill list.", self.name))
    }

    /// One skill with its `SKILL.md` text (`GET /v1/skills/{id}`).
    pub async fn skill(&self, id: &str) -> std::result::Result<SkillText, String> {
        if !hosted::valid_skill_id(id) {
            return Err("That is not a skill id.".into());
        }
        let answer = self.skill_call(reqwest::Method::GET, &format!("/v1/skills/{id}"), None).await?;
        serde_json::from_value(answer).map_err(|_| format!("{} gave an answer without the skill's text.", self.name))
    }

    /// Save a skill: a new one (`POST /v1/skills`) when `id` is `None`,
    /// otherwise its new text (`PUT /v1/skills/{id}`), refused by the agent
    /// when it changed since `expected_version`. The agent's next turn uses it.
    pub async fn save_skill(
        &self,
        id: Option<&str>,
        skill_md: &str,
        expected_version: Option<i64>,
    ) -> std::result::Result<SkillInfo, String> {
        let body = hosted::skill_body(skill_md, expected_version)?;
        let answer = match id {
            None => self.skill_call(reqwest::Method::POST, "/v1/skills", Some(&body)).await?,
            Some(id) if hosted::valid_skill_id(id) => {
                self.skill_call(reqwest::Method::PUT, &format!("/v1/skills/{id}"), Some(&body)).await?
            }
            Some(_) => return Err("That is not a skill id.".into()),
        };
        serde_json::from_value(answer).map_err(|_| format!("{} gave an answer without the saved skill.", self.name))
    }

    /// Set when a skill runs by itself (a five-field cron line), or `None` to
    /// have it wait to be asked. The rest of its text stays as it is.
    pub async fn schedule_skill(&self, id: &str, schedule: Option<&str>) -> std::result::Result<SkillInfo, String> {
        let text = self.skill(id).await?;
        let skill_md = schedule::with_schedule(&text.skill_md, schedule)?;
        self.save_skill(Some(id), &skill_md, Some(text.skill.version)).await
    }

    /// Delete a skill and its history (`DELETE /v1/skills/{id}`). One
    /// already deleted elsewhere (404) is what was wanted.
    pub async fn delete_skill(&self, id: &str) -> std::result::Result<(), String> {
        if !hosted::valid_skill_id(id) {
            return Err("That is not a skill id.".into());
        }
        if self.kind != hosted::KIND {
            return Err(format!("{} keeps no skills here: only the hosted VoxCtrl agent does.", self.name));
        }
        let (status, answer) = self.api(reqwest::Method::DELETE, &format!("/v1/skills/{id}"), &[], None).await?;
        match status {
            200..=299 | 404 => Ok(()),
            405 => Err(format!("{} is too old to delete skills.", self.name)),
            _ => Err(format!("{}: {}", self.name, error_message(&answer, status))),
        }
    }

    /// The ready-made skills the user can add (`GET /v1/gallery`). A hosted
    /// agent without a gallery has none to offer, which is not an error.
    pub async fn gallery(&self) -> std::result::Result<Vec<GallerySkill>, String> {
        if self.kind != hosted::KIND {
            return Ok(Vec::new());
        }
        let (status, answer) = self.api(reqwest::Method::GET, "/v1/gallery", &[], None).await?;
        match status {
            200..=299 => Ok(GallerySkill::list(&answer)),
            404 | 405 => Ok(Vec::new()),
            _ => Err(format!("{}: {}", self.name, error_message(&answer, status))),
        }
    }

    /// Add a ready-made skill to the user's own (`POST /v1/gallery/{slug}/copy`).
    pub async fn add_gallery_skill(&self, slug: &str) -> std::result::Result<SkillInfo, String> {
        if !hosted::valid_slug(slug) {
            return Err("That is not a gallery skill.".into());
        }
        let answer = self.skill_call(reqwest::Method::POST, &format!("/v1/gallery/{slug}/copy"), None).await?;
        serde_json::from_value(answer).map_err(|_| format!("{} gave an answer without the added skill.", self.name))
    }

    /// Everything the hosted agent keeps for the user (`POST /v1/me/export`):
    /// soul.md, memories, to-dos, skills, settings and conversations, as the
    /// JSON to save in a file.
    pub async fn export_all(&self) -> std::result::Result<Value, String> {
        if self.kind != hosted::KIND {
            return Err(format!("{} has nothing to export here: only the hosted VoxCtrl agent keeps it.", self.name));
        }
        let (status, answer) = self.api(reqwest::Method::POST, "/v1/me/export", &[], None).await?;
        if status == 404 || status == 405 {
            return Err(format!("{} is too old to export.", self.name));
        }
        if !(200..300).contains(&status) {
            return Err(format!("{}: {}", self.name, error_message(&answer, status)));
        }
        if !hosted::is_export(&answer) {
            return Err(format!("{} gave an answer that is not an export.", self.name));
        }
        Ok(answer)
    }

    /// Restore an export file's text into the user's hosted agent (`POST
    /// /v1/me/import`). It adds and never deletes; the report says what came
    /// back and what was left out.
    pub async fn import_all(&self, file_text: &str) -> std::result::Result<ImportReport, String> {
        if self.kind != hosted::KIND {
            return Err(format!("{} can't import here: only the hosted VoxCtrl agent can.", self.name));
        }
        let body = hosted::import_body(file_text)?;
        let (status, answer) = self.api(reqwest::Method::POST, "/v1/me/import", &[], Some(&body)).await?;
        if status == 404 || status == 405 {
            return Err(format!("{} is too old to import. Update it first.", self.name));
        }
        if !(200..300).contains(&status) {
            return Err(format!("{}: {}", self.name, error_message(&answer, status)));
        }
        ImportReport::from_json(&answer)
            .ok_or_else(|| format!("{} gave an answer without an import report.", self.name))
    }

    async fn skill_call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&Value>,
    ) -> std::result::Result<Value, String> {
        if self.kind != hosted::KIND {
            return Err(format!("{} keeps no skills here: only the hosted VoxCtrl agent does.", self.name));
        }
        let (status, answer) = self.api(method, path, &[], body).await?;
        if path == "/v1/skills" && (status == 404 || status == 405) {
            return Err(format!("{} is too old to list your skills.", self.name));
        }
        if status == 404 {
            return Err("That skill is gone: it may have been deleted on another device. Fetch the list again.".into());
        }
        if !(200..300).contains(&status) {
            return Err(format!("{}: {}", self.name, error_message(&answer, status)));
        }
        Ok(answer)
    }

    async fn control(&self, path: &str, body: Value) -> std::result::Result<(), ControlError> {
        let (status, answer) =
            self.api(reqwest::Method::POST, path, &[], Some(&body)).await.map_err(ControlError::Upstream)?;
        if (200..300).contains(&status) {
            return Ok(());
        }
        let message = error_message(&answer, status);
        if (400..500).contains(&status) {
            Err(ControlError::Invalid(format!("{}: {message}", self.name)))
        } else {
            Err(ControlError::Upstream(format!("{}: {message}", self.name)))
        }
    }
}

/// The app's side of a VoxCtrl server's `/v1/agent` API: the same turns, run
/// by the server, which holds the agent's address and key.
pub struct RemoteAgent {
    http: reqwest::Client,
    /// The server's API base, ending in `/v1`.
    base: String,
    key: Option<String>,
    name: String,
    /// This client's id on the server (`X-VoxCtrl-Client`), so the server
    /// knows which turns are its own.
    client_id: Option<String>,
    /// Where turns sent from here are said to come from: `desktop`.
    source: &'static str,
}

/// A turn run from another client, for this one's History.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct OtherTurn {
    /// `keys`, `assistant`, `desktop` or `unknown`.
    pub source: String,
    pub said: String,
    pub reply: String,
}

/// The header that says which client a request is from.
const CLIENT_HEADER: &str = "x-voxctrl-client";

impl RemoteAgent {
    /// `http` is the client the app already uses for this server (with its
    /// pinned certificate, if paired with encryption on); `base` its `/v1`
    /// address. `name` is the agent's name as the server reported it.
    pub fn new(http: reqwest::Client, base: &str, key: Option<String>, name: impl Into<String>) -> Self {
        let base = base.trim().trim_end_matches('/');
        let base = if base.ends_with("/v1") { base.to_string() } else { format!("{base}/v1") };
        Self {
            http,
            base,
            key: key.filter(|k| !k.trim().is_empty()),
            name: name.into(),
            client_id: None,
            source: "desktop",
        }
    }

    /// Name this client to the server, so its own turns are not handed back
    /// to it as someone else's.
    pub fn with_client_id(mut self, client_id: &str) -> Self {
        self.client_id = Some(client_id.trim().to_string()).filter(|id| !id.is_empty());
        self
    }

    /// The turns other clients ran since this one last asked. Each is handed
    /// over once.
    pub async fn other_turns(&self) -> std::result::Result<Vec<OtherTurn>, String> {
        let response = self
            .with_key(self.http.get(format!("{}/agent/history", self.base)))
            .timeout(CALL_TIMEOUT)
            .send()
            .await
            .map_err(|e| format!("The VoxCtrl server could not be reached ({}).", describe(&e)))?;
        let status = response.status();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(error_message(&body, status.as_u16()));
        }
        Ok(serde_json::from_value(body.get("turns").cloned().unwrap_or(Value::Null)).unwrap_or_default())
    }

    /// Connect to the VoxCtrl server at `endpoint` (its `/v1` address, or the
    /// transcription URL the app stores), trusting only its paired
    /// certificate when `fingerprint` is set, and ask it which agent it has.
    /// The error is in words for the person.
    pub async fn connect(
        endpoint: &str,
        key: Option<&str>,
        fingerprint: Option<&str>,
    ) -> std::result::Result<Self, String> {
        let trimmed = endpoint.trim().trim_end_matches('/');
        let base = trimmed.strip_suffix("/audio/transcriptions").unwrap_or(trimmed);
        if base.is_empty() {
            return Err("No VoxCtrl server is set up under Settings → Engine.".into());
        }
        let builder = reqwest::Client::builder().connect_timeout(CONNECT_TIMEOUT * 2);
        let http = voxctrl_pairing::pin(builder, endpoint, fingerprint)
            .and_then(|b| b.build().map_err(Into::into))
            .map_err(|e| format!("{e:#}"))?;
        let status = Self::status(&http, base, key).await?;
        if status.get("available").and_then(Value::as_bool) != Some(true) {
            return Err("No agent is set up on your VoxCtrl server. Turn it on there (see docs/agents.md).".into());
        }
        // A server without a name for its agent: "Vox".
        let name = status.get("name").and_then(Value::as_str).unwrap_or_default();
        let name = voxctrl_commands::WakeWords::named(name).name().to_string();
        Ok(Self::new(http, base, key.map(str::to_string), name))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn with_key(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let request = match &self.client_id {
            Some(id) => request.header(CLIENT_HEADER, id),
            None => request,
        };
        match &self.key {
            Some(key) => request.bearer_auth(key),
            None => request,
        }
    }

    /// `GET /v1/agent`: whether the server offers an agent, and its name.
    pub async fn status(http: &reqwest::Client, base: &str, key: Option<&str>) -> std::result::Result<Value, String> {
        let probe = Self::new(http.clone(), base, key.map(str::to_string), "");
        let response = probe
            .with_key(probe.http.get(format!("{}/agent", probe.base)))
            .timeout(CALL_TIMEOUT)
            .send()
            .await
            .map_err(|e| format!("The VoxCtrl server could not be reached ({}).", describe(&e)))?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err("This VoxCtrl server is too old for agent conversations. Update it.".into());
        }
        let status = response.status();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(error_message(&body, status.as_u16()));
        }
        Ok(body)
    }

    /// `PUT /v1/agent/voice`: share the engine and voice picked in this app's
    /// settings, so agent replies on every device speak with them. Both
    /// `None` stops sharing (`DELETE`): replies use the server's default.
    pub async fn share_voice(&self, engine: Option<&str>, voice: Option<&str>) -> std::result::Result<(), String> {
        let url = format!("{}/agent/voice", self.base);
        let request = if engine.is_none() && voice.is_none() {
            self.http.delete(url)
        } else {
            self.http.put(url).json(&json!({ "engine": engine, "voice": voice }))
        };
        let response = self
            .with_key(request)
            .timeout(CALL_TIMEOUT)
            .send()
            .await
            .map_err(|e| format!("The VoxCtrl server could not be reached ({}).", describe(&e)))?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        Err(error_message(&body, status.as_u16()))
    }

    /// `POST /v1/agent/check`.
    pub async fn check(&self) -> std::result::Result<Check, String> {
        let response = self
            .with_key(self.http.post(format!("{}/agent/check", self.base)))
            .timeout(CALL_TIMEOUT * 3)
            .send()
            .await
            .map_err(|e| format!("The VoxCtrl server could not be reached ({}).", describe(&e)))?;
        let status = response.status();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(error_message(&body, status.as_u16()));
        }
        serde_json::from_value(body.get("check").cloned().unwrap_or(Value::Null))
            .map_err(|_| "The VoxCtrl server's answer could not be read.".to_string())
    }

    /// Start a turn on the server; events as from [`Agent::start_turn`],
    /// ending with exactly one `Done`.
    pub fn start_turn(self: &Arc<Self>, input: String, start_new: bool) -> mpsc::Receiver<TurnEvent> {
        self.start_turn_for(input, start_new, Deliver::Speak)
    }

    /// [`RemoteAgent::start_turn`], with the reply meant for `deliver`. The
    /// server composes the agent's input and instructions.
    pub fn start_turn_for(
        self: &Arc<Self>,
        input: String,
        start_new: bool,
        deliver: Deliver,
    ) -> mpsc::Receiver<TurnEvent> {
        self.start_turn_with(input, start_new, deliver, FieldAccess::default(), None)
    }

    /// [`RemoteAgent::start_turn_for`], saying what this device can do with
    /// the field and, as `context`, what is already in it.
    pub fn start_turn_with(
        self: &Arc<Self>,
        input: String,
        start_new: bool,
        deliver: Deliver,
        access: FieldAccess,
        context: Option<FieldContext>,
    ) -> mpsc::Receiver<TurnEvent> {
        self.start_turn_offering(input, start_new, deliver, access, context, Vec::new())
    }

    /// [`RemoteAgent::start_turn_with`], offering the server's agent this
    /// device's `targets` for local actions (a hosted agent only).
    pub fn start_turn_offering(
        self: &Arc<Self>,
        input: String,
        start_new: bool,
        deliver: Deliver,
        access: FieldAccess,
        context: Option<FieldContext>,
        targets: Vec<LocalTarget>,
    ) -> mpsc::Receiver<TurnEvent> {
        let (tx, rx) = mpsc::channel(64);
        let this = self.clone();
        let targets = hosted::clean_targets(&targets);
        tokio::spawn(async move {
            let done = this.run_turn(input, start_new, deliver, access, context, &targets, &tx).await;
            let _ = tx.send(done).await;
        });
        rx
    }

    // One turn's every part, passed straight on from the public start_turn_* calls.
    #[allow(clippy::too_many_arguments)]
    async fn run_turn(
        &self,
        input: String,
        start_new: bool,
        deliver: Deliver,
        access: FieldAccess,
        context: Option<FieldContext>,
        targets: &[LocalTarget],
        tx: &mpsc::Sender<TurnEvent>,
    ) -> TurnEvent {
        let mut body = json!({ "input": input, "new_conversation": start_new, "source": self.source });
        if !targets.is_empty() {
            body["local_targets"] = json!(targets);
        }
        // The server may be in another time zone (a container is often on UTC):
        // the agent is told this device's.
        if let Value::Object(fields) = json!(Clock::local()) {
            if let Value::Object(body) = &mut body {
                body.extend(fields);
            }
        }
        if let (Some(context), false) = (&context, matches!(deliver, Deliver::Rewrite { .. })) {
            body["field"] = json!({ "text": context.text, "cursor": context.cursor });
            if let Some(selection) = &context.selection {
                body["field"]["selection"] = json!(selection);
            }
        }
        if access != FieldAccess::default() {
            body["field_access"] = json!(access.names());
        }
        if deliver != Deliver::Speak {
            body["deliver"] = json!(deliver.wire_name());
        }
        if let Deliver::Rewrite { target, field } = &deliver {
            body["field"] = json!({ "target": target, "text": field });
        }
        let response = self
            .with_key(self.http.post(format!("{}/agent/turns", self.base)))
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .json(&body)
            .send()
            .await;
        let response = match response {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                let status = r.status().as_u16();
                let body = r.json::<Value>().await.unwrap_or(Value::Null);
                return TurnEvent::done("failed", "", Some(error_message(&body, status)));
            }
            Err(e) => {
                return TurnEvent::done(
                    "failed",
                    "",
                    Some(format!("The VoxCtrl server could not be reached ({}).", describe(&e))),
                )
            }
        };
        let mut parser = SseParser::default();
        let mut text = String::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let Ok(chunk) = chunk else { break };
            for data in parser.feed(&chunk) {
                let Ok(event) = serde_json::from_str::<TurnEvent>(&data) else { continue };
                match event {
                    done @ TurnEvent::Done { .. } => return done,
                    TurnEvent::Delta { text: piece } => {
                        text.push_str(&piece);
                        let _ = tx.send(TurnEvent::Delta { text: piece }).await;
                    }
                    step => {
                        let _ = tx.send(step).await;
                    }
                }
            }
        }
        TurnEvent::done(
            "failed",
            text,
            Some("The connection to the VoxCtrl server dropped before the reply finished.".into()),
        )
    }

    pub async fn stop(&self, run_id: &str) -> std::result::Result<(), ControlError> {
        if !valid_run_id(run_id) {
            return Err(ControlError::Invalid("That is not a run id.".into()));
        }
        self.control(&format!("/agent/turns/{run_id}/stop"), json!({})).await
    }

    pub async fn answer_approval(
        &self,
        run_id: &str,
        request_id: Option<&str>,
        generation: Option<i64>,
        approve: bool,
    ) -> std::result::Result<(), ControlError> {
        if !valid_run_id(run_id) {
            return Err(ControlError::Invalid("That is not a run id.".into()));
        }
        let body = json!({ "approve": approve, "request_id": request_id, "generation": generation });
        self.control(&format!("/agent/turns/{run_id}/approval"), body).await
    }

    /// `POST /v1/agent/turns/{id}/tool_result`: what a local action did.
    pub async fn send_tool_result(
        &self,
        run_id: &str,
        request_id: &str,
        ok: bool,
        output: &str,
    ) -> std::result::Result<(), ControlError> {
        if !valid_run_id(run_id) {
            return Err(ControlError::Invalid("That is not a run id.".into()));
        }
        let body = hosted::tool_result_body(request_id, ok, output).map_err(ControlError::Invalid)?;
        self.control(&format!("/agent/turns/{run_id}/tool_result"), body).await
    }

    /// `GET /v1/agent/usage`: the plan's allowance of the server's hosted agent.
    pub async fn usage(&self) -> std::result::Result<Usage, String> {
        let response = self
            .with_key(self.http.get(format!("{}/agent/usage", self.base)))
            .timeout(CALL_TIMEOUT * 2)
            .send()
            .await
            .map_err(|e| format!("The VoxCtrl server could not be reached ({}).", describe(&e)))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err("This VoxCtrl server is too old to show the agent's usage. Update it.".into());
        }
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(error_message(&body, status.as_u16()));
        }
        Ok(Usage::from_json(body.get("usage").unwrap_or(&Value::Null)))
    }

    /// `GET /v1/agent/reminders`: the reminders and timers the server's hosted
    /// agent set (1.0.26).
    pub async fn reminders(&self) -> std::result::Result<Vec<Reminder>, String> {
        let response = self
            .with_key(self.http.get(format!("{}/agent/reminders", self.base)))
            .timeout(CALL_TIMEOUT * 2)
            .send()
            .await
            .map_err(|e| format!("The VoxCtrl server could not be reached ({}).", describe(&e)))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err("This VoxCtrl server is too old to pass on the agent's reminders. Update it.".into());
        }
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(error_message(&body, status.as_u16()));
        }
        Ok(serde_json::from_value(body.get("reminders").cloned().unwrap_or(Value::Null)).unwrap_or_default())
    }

    /// `GET /v1/agent/soul`: the soul.md of the server's hosted agent.
    pub async fn soul(&self) -> std::result::Result<Soul, String> {
        self.soul_call(self.http.get(format!("{}/agent/soul", self.base))).await
    }

    /// `PUT /v1/agent/soul`: replace it; the agent's next turn uses it.
    pub async fn save_soul(&self, text: &str, max_chars: usize) -> std::result::Result<Soul, String> {
        let body = hosted::soul_body(text, max_chars)?;
        self.soul_call(self.http.put(format!("{}/agent/soul", self.base)).json(&body)).await
    }

    async fn soul_call(&self, request: reqwest::RequestBuilder) -> std::result::Result<Soul, String> {
        let response = self
            .with_key(request)
            .timeout(CALL_TIMEOUT * 2)
            .send()
            .await
            .map_err(|e| format!("The VoxCtrl server could not be reached ({}).", describe(&e)))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::METHOD_NOT_ALLOWED {
            return Err("This VoxCtrl server is too old to pass on a soul.md. Update it.".into());
        }
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(error_message(&body, status.as_u16()));
        }
        Soul::from_json(&body).ok_or_else(|| "The VoxCtrl server gave an answer without a soul.md.".into())
    }

    /// `GET /v1/agent/memory`: the memory file of the server's hosted agent.
    pub async fn memory(&self) -> std::result::Result<MemoryFile, String> {
        self.memory_call(self.http.get(format!("{}/agent/memory", self.base))).await
    }

    /// `PUT /v1/agent/memory`: replace it; the agent's next turn uses it.
    pub async fn save_memory(&self, text: &str, max_chars: usize) -> std::result::Result<MemoryFile, String> {
        let body = hosted::memory_body(text, max_chars)?;
        self.memory_call(self.http.put(format!("{}/agent/memory", self.base)).json(&body)).await
    }

    async fn memory_call(&self, request: reqwest::RequestBuilder) -> std::result::Result<MemoryFile, String> {
        let response = self
            .with_key(request)
            .timeout(CALL_TIMEOUT * 2)
            .send()
            .await
            .map_err(|e| format!("The VoxCtrl server could not be reached ({}).", describe(&e)))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::METHOD_NOT_ALLOWED {
            return Err("This VoxCtrl server is too old to pass on the agent's memory file. Update it.".into());
        }
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(error_message(&body, status.as_u16()));
        }
        MemoryFile::from_json(&body).ok_or_else(|| "The VoxCtrl server gave an answer without a memory file.".into())
    }

    /// `GET /v1/agent/skills`: the skills the user taught the server's hosted agent.
    pub async fn skills(&self) -> std::result::Result<SkillList, String> {
        let body = self.skill_call(self.http.get(format!("{}/agent/skills", self.base))).await?;
        SkillList::from_json(&body).ok_or_else(|| "The VoxCtrl server gave an answer without a skill list.".into())
    }

    /// `GET /v1/agent/skills/{id}`: one skill with its `SKILL.md` text.
    pub async fn skill(&self, id: &str) -> std::result::Result<SkillText, String> {
        if !hosted::valid_skill_id(id) {
            return Err("That is not a skill id.".into());
        }
        let body = self.skill_call(self.http.get(format!("{}/agent/skills/{id}", self.base))).await?;
        serde_json::from_value(body).map_err(|_| "The VoxCtrl server gave an answer without the skill's text.".into())
    }

    /// `POST /v1/agent/skills` (new) or `PUT /v1/agent/skills/{id}`: save it.
    pub async fn save_skill(
        &self,
        id: Option<&str>,
        skill_md: &str,
        expected_version: Option<i64>,
    ) -> std::result::Result<SkillInfo, String> {
        let body = hosted::skill_body(skill_md, expected_version)?;
        let request = match id {
            None => self.http.post(format!("{}/agent/skills", self.base)),
            Some(id) if hosted::valid_skill_id(id) => self.http.put(format!("{}/agent/skills/{id}", self.base)),
            Some(_) => return Err("That is not a skill id.".into()),
        };
        let answer = self.skill_call(request.json(&body)).await?;
        serde_json::from_value(answer).map_err(|_| "The VoxCtrl server gave an answer without the saved skill.".into())
    }

    /// `DELETE /v1/agent/skills/{id}` (1.0.30): delete it for good.
    pub async fn delete_skill(&self, id: &str) -> std::result::Result<(), String> {
        if !hosted::valid_skill_id(id) {
            return Err("That is not a skill id.".into());
        }
        let response = self
            .with_key(self.http.delete(format!("{}/agent/skills/{id}", self.base)))
            .timeout(CALL_TIMEOUT * 2)
            .send()
            .await
            .map_err(|e| format!("The VoxCtrl server could not be reached ({}).", describe(&e)))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::METHOD_NOT_ALLOWED {
            return Err("This VoxCtrl server can't delete skills yet. Update it.".into());
        }
        if !status.is_success() {
            let body = response.json::<Value>().await.unwrap_or(Value::Null);
            return Err(error_message(&body, status.as_u16()));
        }
        Ok(())
    }

    /// `POST /v1/agent/export`: everything the server's hosted agent keeps for the user.
    pub async fn export_all(&self) -> std::result::Result<Value, String> {
        let body = self.backup_call(self.http.post(format!("{}/agent/export", self.base))).await?;
        if !hosted::is_export(&body) {
            return Err("The VoxCtrl server gave an answer that is not an export.".into());
        }
        Ok(body)
    }

    /// `POST /v1/agent/import`: restore an export file into the server's hosted agent.
    pub async fn import_all(&self, file_text: &str) -> std::result::Result<ImportReport, String> {
        let body = hosted::import_body(file_text)?;
        let answer = self.backup_call(self.http.post(format!("{}/agent/import", self.base)).json(&body)).await?;
        ImportReport::from_json(&answer)
            .ok_or_else(|| "The VoxCtrl server gave an answer without an import report.".into())
    }

    async fn backup_call(&self, request: reqwest::RequestBuilder) -> std::result::Result<Value, String> {
        let response = self
            .with_key(request)
            .timeout(CALL_TIMEOUT * 4)
            .send()
            .await
            .map_err(|e| format!("The VoxCtrl server could not be reached ({}).", describe(&e)))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::METHOD_NOT_ALLOWED {
            return Err("This VoxCtrl server is too old to export or import the agent. Update it.".into());
        }
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(error_message(&body, status.as_u16()));
        }
        Ok(body)
    }

    async fn skill_call(&self, request: reqwest::RequestBuilder) -> std::result::Result<Value, String> {
        let response = self
            .with_key(request)
            .timeout(CALL_TIMEOUT * 2)
            .send()
            .await
            .map_err(|e| format!("The VoxCtrl server could not be reached ({}).", describe(&e)))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::METHOD_NOT_ALLOWED {
            return Err("This VoxCtrl server is too old to pass on your skills. Update it.".into());
        }
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(error_message(&body, status.as_u16()));
        }
        Ok(body)
    }

    pub async fn end_conversation(&self) -> std::result::Result<(), ControlError> {
        let response = self
            .with_key(self.http.delete(format!("{}/agent/conversation", self.base)))
            .timeout(CALL_TIMEOUT)
            .send()
            .await
            .map_err(|e| {
                ControlError::Upstream(format!("The VoxCtrl server could not be reached ({}).", describe(&e)))
            })?;
        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status().as_u16();
            Err(ControlError::Upstream(error_message(&response.json::<Value>().await.unwrap_or(Value::Null), status)))
        }
    }

    async fn control(&self, path: &str, body: Value) -> std::result::Result<(), ControlError> {
        let response = self
            .with_key(self.http.post(format!("{}{path}", self.base)))
            .timeout(CALL_TIMEOUT * 2)
            .json(&body)
            .send()
            .await
            .map_err(|e| {
                ControlError::Upstream(format!("The VoxCtrl server could not be reached ({}).", describe(&e)))
            })?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let message = error_message(&response.json::<Value>().await.unwrap_or(Value::Null), status.as_u16());
        if status.is_client_error() {
            Err(ControlError::Invalid(message))
        } else {
            Err(ControlError::Upstream(message))
        }
    }
}

/// Where the app's turns run: on the agent directly, or through its VoxCtrl
/// server. Either way the same steps come back.
#[derive(Clone)]
pub enum AgentLink {
    Direct(Arc<Agent>),
    Server(Arc<RemoteAgent>),
}

impl AgentLink {
    pub fn name(&self) -> &str {
        match self {
            AgentLink::Direct(a) => a.name(),
            AgentLink::Server(a) => a.name(),
        }
    }

    pub fn start_turn(&self, input: String, start_new: bool) -> mpsc::Receiver<TurnEvent> {
        self.start_turn_for(input, start_new, Deliver::Speak)
    }

    pub fn start_turn_for(&self, input: String, start_new: bool, deliver: Deliver) -> mpsc::Receiver<TurnEvent> {
        self.start_turn_with(input, start_new, deliver, FieldAccess::default(), None)
    }

    pub fn start_turn_with(
        &self,
        input: String,
        start_new: bool,
        deliver: Deliver,
        access: FieldAccess,
        context: Option<FieldContext>,
    ) -> mpsc::Receiver<TurnEvent> {
        self.start_turn_offering(input, start_new, deliver, access, context, Vec::new())
    }

    pub fn start_turn_offering(
        &self,
        input: String,
        start_new: bool,
        deliver: Deliver,
        access: FieldAccess,
        context: Option<FieldContext>,
        targets: Vec<LocalTarget>,
    ) -> mpsc::Receiver<TurnEvent> {
        match self {
            AgentLink::Direct(a) => a.start_turn_offering(input, start_new, deliver, access, context, targets),
            AgentLink::Server(a) => a.start_turn_offering(input, start_new, deliver, access, context, targets),
        }
    }

    pub async fn send_tool_result(
        &self,
        run_id: &str,
        request_id: &str,
        ok: bool,
        output: &str,
    ) -> std::result::Result<(), ControlError> {
        match self {
            AgentLink::Direct(a) => a.send_tool_result(run_id, request_id, ok, output).await,
            AgentLink::Server(a) => a.send_tool_result(run_id, request_id, ok, output).await,
        }
    }

    pub async fn usage(&self) -> std::result::Result<Usage, String> {
        match self {
            AgentLink::Direct(a) => a.usage().await,
            AgentLink::Server(a) => a.usage().await,
        }
    }

    pub async fn reminders(&self) -> std::result::Result<Vec<Reminder>, String> {
        match self {
            AgentLink::Direct(a) => a.reminders().await,
            AgentLink::Server(a) => a.reminders().await,
        }
    }

    pub async fn soul(&self) -> std::result::Result<Soul, String> {
        match self {
            AgentLink::Direct(a) => a.soul().await,
            AgentLink::Server(a) => a.soul().await,
        }
    }

    /// The hosted agent this link reaches directly, for its encrypted-data
    /// device settings; a VoxCtrl server's agent keeps no data key here.
    #[cfg(feature = "sealed")]
    fn sealed_agent(&self) -> std::result::Result<&Agent, String> {
        match self {
            AgentLink::Direct(a) => Ok(a),
            AgentLink::Server(a) => Err(format!(
                "{} runs through your VoxCtrl server, so this computer keeps no data key for it.",
                a.name()
            )),
        }
    }

    #[cfg(feature = "sealed")]
    pub async fn device_keys(&self) -> std::result::Result<DeviceKeys, String> {
        self.sealed_agent()?.device_keys().await
    }

    #[cfg(feature = "sealed")]
    pub fn this_device_code(&self) -> std::result::Result<String, String> {
        self.sealed_agent()?.this_device_code()
    }

    #[cfg(feature = "sealed")]
    pub async fn new_recovery_code(&self) -> std::result::Result<String, String> {
        self.sealed_agent()?.new_recovery_code().await
    }

    #[cfg(feature = "sealed")]
    pub async fn approve_device(&self, code: &str) -> std::result::Result<(), String> {
        self.sealed_agent()?.approve_device(code).await
    }

    #[cfg(feature = "sealed")]
    pub async fn use_recovery_code(&self, code: &str) -> std::result::Result<(), String> {
        self.sealed_agent()?.use_recovery_code(code).await
    }

    pub async fn save_soul(&self, text: &str, max_chars: usize) -> std::result::Result<Soul, String> {
        match self {
            AgentLink::Direct(a) => a.save_soul(text, max_chars).await,
            AgentLink::Server(a) => a.save_soul(text, max_chars).await,
        }
    }

    pub async fn memory(&self) -> std::result::Result<MemoryFile, String> {
        match self {
            AgentLink::Direct(a) => a.memory().await,
            AgentLink::Server(a) => a.memory().await,
        }
    }

    pub async fn save_memory(&self, text: &str, max_chars: usize) -> std::result::Result<MemoryFile, String> {
        match self {
            AgentLink::Direct(a) => a.save_memory(text, max_chars).await,
            AgentLink::Server(a) => a.save_memory(text, max_chars).await,
        }
    }

    pub async fn skills(&self) -> std::result::Result<SkillList, String> {
        match self {
            AgentLink::Direct(a) => a.skills().await,
            AgentLink::Server(a) => a.skills().await,
        }
    }

    pub async fn skill(&self, id: &str) -> std::result::Result<SkillText, String> {
        match self {
            AgentLink::Direct(a) => a.skill(id).await,
            AgentLink::Server(a) => a.skill(id).await,
        }
    }

    pub async fn save_skill(
        &self,
        id: Option<&str>,
        skill_md: &str,
        expected_version: Option<i64>,
    ) -> std::result::Result<SkillInfo, String> {
        match self {
            AgentLink::Direct(a) => a.save_skill(id, skill_md, expected_version).await,
            AgentLink::Server(a) => a.save_skill(id, skill_md, expected_version).await,
        }
    }

    /// Set when a skill runs by itself, or `None` to have it wait to be asked.
    pub async fn schedule_skill(&self, id: &str, schedule: Option<&str>) -> std::result::Result<SkillInfo, String> {
        self.direct()?.schedule_skill(id, schedule).await
    }

    pub async fn delete_skill(&self, id: &str) -> std::result::Result<(), String> {
        match self {
            AgentLink::Direct(a) => a.delete_skill(id).await,
            AgentLink::Server(a) => a.delete_skill(id).await,
        }
    }

    /// The ready-made skills to add. A VoxCtrl server does not pass them on,
    /// so through one there are none.
    pub async fn gallery(&self) -> std::result::Result<Vec<GallerySkill>, String> {
        match self {
            AgentLink::Direct(a) => a.gallery().await,
            AgentLink::Server(_) => Ok(Vec::new()),
        }
    }

    pub async fn add_gallery_skill(&self, slug: &str) -> std::result::Result<SkillInfo, String> {
        self.direct()?.add_gallery_skill(slug).await
    }

    /// What this agent offers beyond conversation ([`Offers`]).
    pub async fn offers(&self) -> std::result::Result<Offers, String> {
        match self {
            AgentLink::Direct(a) => a.offers().await,
            AgentLink::Server(_) => Ok(Offers::default()),
        }
    }

    /// The agent this app reaches itself, for what a VoxCtrl server does not
    /// pass on.
    pub fn direct(&self) -> std::result::Result<&Agent, String> {
        match self {
            AgentLink::Direct(a) => Ok(a),
            AgentLink::Server(a) => {
                Err(format!("{} runs through your VoxCtrl server, which does not offer this.", a.name()))
            }
        }
    }

    pub async fn export_all(&self) -> std::result::Result<Value, String> {
        match self {
            AgentLink::Direct(a) => a.export_all().await,
            AgentLink::Server(a) => a.export_all().await,
        }
    }

    pub async fn import_all(&self, file_text: &str) -> std::result::Result<ImportReport, String> {
        match self {
            AgentLink::Direct(a) => a.import_all(file_text).await,
            AgentLink::Server(a) => a.import_all(file_text).await,
        }
    }

    pub async fn stop(&self, run_id: &str) -> std::result::Result<(), ControlError> {
        match self {
            AgentLink::Direct(a) => a.stop(run_id).await,
            AgentLink::Server(a) => a.stop(run_id).await,
        }
    }

    pub async fn answer_approval(
        &self,
        run_id: &str,
        request_id: Option<&str>,
        generation: Option<i64>,
        approve: bool,
    ) -> std::result::Result<(), ControlError> {
        match self {
            AgentLink::Direct(a) => a.answer_approval(run_id, request_id, generation, approve).await,
            AgentLink::Server(a) => a.answer_approval(run_id, request_id, generation, approve).await,
        }
    }

    pub async fn end_conversation(&self) -> std::result::Result<(), ControlError> {
        match self {
            AgentLink::Direct(a) => {
                a.end_conversation();
                Ok(())
            }
            AgentLink::Server(a) => a.end_conversation().await,
        }
    }

    pub async fn check(&self) -> std::result::Result<Check, String> {
        match self {
            AgentLink::Direct(a) => Ok(a.check().await),
            AgentLink::Server(a) => a.check().await,
        }
    }
}

/// One Hermes run event as a step clients understand; `None` for the ones they
/// have no use for. Reply text is collected into `text` as it arrives.
pub fn translate(event: &Value, text: &mut String) -> Option<TurnEvent> {
    let name = event.get("event").and_then(Value::as_str)?;
    let field = |key: &str| event.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    match name {
        "message.delta" => {
            let delta = field("delta");
            if delta.is_empty() {
                return None;
            }
            text.push_str(&delta);
            Some(TurnEvent::Delta { text: delta })
        }
        "tool.started" => Some(TurnEvent::Tool { tool: field("tool"), preview: cut(&field("preview"), PREVIEW_CHARS) }),
        "approval.request" => {
            let request_id = ["prompt_id", "request_id", "id"]
                .iter()
                .find_map(|k| event.get(*k).and_then(Value::as_str))
                .filter(|id| !id.is_empty())
                .map(str::to_string);
            let generation = ["execution_generation", "generation"].iter().find_map(|k| event.get(*k)?.as_i64());
            Some(TurnEvent::Approval {
                request_id,
                generation,
                command: field("command"),
                description: field("description"),
            })
        }
        "local_action.request" => {
            let request_id = field("request_id");
            let target = field("target");
            if request_id.is_empty() || target.is_empty() {
                return None;
            }
            Some(TurnEvent::LocalAction { request_id, target, text: field("text") })
        }
        "usage.updated" => {
            let remaining = event.get("remaining").filter(|r| r.is_object())?;
            Some(TurnEvent::Usage { remaining: remaining.clone() })
        }
        "run.completed" => {
            let output = event.get("output").and_then(Value::as_str).filter(|o| !o.is_empty());
            Some(TurnEvent::done("completed", output.map(str::to_string).unwrap_or_else(|| text.clone()), None))
        }
        "run.failed" => Some(TurnEvent::done("failed", text.clone(), Some(error_text(event, "The agent")))),
        "run.cancelled" | "run.interrupted" => Some(TurnEvent::done("cancelled", text.clone(), None)),
        _ => None,
    }
}

fn error_text(value: &Value, name: &str) -> String {
    match value.get("error") {
        Some(Value::String(e)) if !e.is_empty() => e.clone(),
        Some(e) if e.get("message").is_some() => e["message"].as_str().unwrap_or("").to_string(),
        _ => format!("{name} could not finish the turn."),
    }
}

/// The reason an agent gave with a refusal, when it gave one.
fn stated_error(answer: &Value) -> Option<String> {
    answer
        .pointer("/error/message")
        .or_else(|| answer.get("error"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
}

fn error_message(answer: &Value, status: u16) -> String {
    answer
        .pointer("/error/message")
        .or_else(|| answer.get("error"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("HTTP {status}"))
}

fn describe(e: &reqwest::Error) -> &'static str {
    if e.is_connect() {
        "connection refused or no route"
    } else if e.is_timeout() {
        "no answer in time"
    } else {
        "request failed"
    }
}

fn cut(text: &str, max: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        format!("{}…", flat.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}

/// Whether a turn failed because the agent refused its key or token (HTTP 401 or 403), in
/// the words this crate puts it. A hosted account renews its token and tries once more.
pub fn key_refused(message: &str) -> bool {
    message.contains(" did not accept the key") || message.contains(" did not accept the agent key")
}

/// Run ids go into URL paths, so only plain ones are passed on.
pub fn valid_run_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    if getrandom::fill(&mut buf).is_err() {
        // Ids, not secrets: the time is unique enough.
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        return format!("{nanos:x}");
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// A warning when `url` would carry the agent's key and the person's words
/// unencrypted beyond this machine, a Docker network or a tailnet (where
/// WireGuard already encrypts them). `None` when it would not.
pub fn plain_http_warning(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    if parsed.scheme() != "http" {
        return None;
    }
    let host = parsed.host_str()?.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    let safe = match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            let [a, b, ..] = ip.octets();
            ip.is_loopback()
                // Docker's default bridge and user networks.
                || (a == 172 && (16..=31).contains(&b))
                // Tailscale's addresses (100.64.0.0/10).
                || (a == 100 && (64..=127).contains(&b))
        }
        // Loopback, or Tailscale's IPv6 range (fd7a:115c:a1e0::/48).
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || (ip.segments()[0] == 0xfd7a && ip.segments()[1] == 0x115c),
        // One-word names are containers on a Docker network or this machine.
        Err(_) => {
            !host.contains('.')
                || host == "localhost"
                || host.ends_with(".localhost")
                || host.ends_with(".ts.net")
                || host == "host.docker.internal"
        }
    };
    (!safe).then(|| {
        format!(
            "The agent address {url} uses plain http to an address outside this machine, a Docker network and \
             Tailscale: the agent's key and everything said to it travel unencrypted. Use https, or reach \
             it over Tailscale."
        )
    })
}

/// Splits a server-sent event stream into the `data` of each event. Bytes may
/// arrive cut anywhere, even inside a character.
#[derive(Default)]
pub struct SseParser {
    pending: Vec<u8>,
    data: Vec<String>,
}

impl SseParser {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(end) = self.pending.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\n', '\r']);
            if line.is_empty() {
                if !self.data.is_empty() {
                    events.push(self.data.join("\n"));
                    self.data.clear();
                }
            } else if let Some(value) = line.strip_prefix("data:") {
                self.data.push(value.strip_prefix(' ').unwrap_or(value).to_string());
            }
            // `id:`, `event:`, `retry:` and `:` comments (keep-alives) are not needed.
        }
        events
    }
}

#[cfg(any(test, feature = "testing"))]
pub mod testing {
    //! A stand-in Hermes for tests: accepts runs, streams a scripted reply, and
    //! records what it was sent.

    use std::sync::{Arc, Mutex};

    use axum::extract::{Path, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::{delete, get, patch, post};
    use axum::{Json, Router};
    use serde_json::{json, Value};

    #[derive(Default)]
    pub struct Seen {
        pub runs: Mutex<Vec<Value>>,
        /// Refuse a run with more local targets than this.
        pub max_targets: Mutex<Option<usize>>,
        pub controls: Mutex<Vec<(String, Value)>>,
        pub idempotency_keys: Mutex<Vec<String>>,
        /// Wrapped data keys stored through `/v1/keys`: holder, version, value.
        pub wrapped_keys: Mutex<Vec<(String, u64, String)>>,
        /// New devices waiting for approval (`/v1/devices/pending`): holder, public key.
        pub pending_devices: Mutex<Vec<(String, String)>>,
        /// Sealed sessions opened: how many data keys each released.
        pub sessions: Mutex<Vec<usize>>,
        /// The soul.md saved through `PUT /v1/me/soul`; none is the default.
        pub soul: Mutex<Option<String>>,
        /// The memory file saved through `PUT /v1/me/memory`.
        pub memory: Mutex<String>,
        /// The skills kept through `/v1/skills`: each one's info and `SKILL.md`.
        pub skills: Mutex<Vec<(Value, String)>>,
        /// Bodies sent to `POST /v1/notes`.
        pub notes: Mutex<Vec<Value>>,
        /// To-dos added through `POST /v1/tasks`.
        pub tasks: Mutex<Vec<Value>>,
        /// Changes to a to-do, a conversation or the settings: method and path, body.
        pub changed: Mutex<Vec<(String, Value)>>,
        /// The word list and its version (`/v1/me/words`).
        pub words: Mutex<(Vec<String>, i64)>,
        /// What another device saves just before the next `PUT /v1/me/words`.
        pub words_race: Mutex<Option<Vec<String>>>,
        /// Bodies sent to `POST /v1/me/import`.
        pub imports: Mutex<Vec<Value>>,
    }

    /// The stand-in hosted agent's default soul.md.
    pub const DEFAULT_SOUL: &str = "# Soul\n\n- Be brief.";

    pub const KEY: &str = "hermes-test-key";

    fn authorized(headers: &HeaderMap) -> bool {
        headers.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {KEY}"))
    }

    /// Start the stand-in; `script` is the run's event stream body.
    pub async fn fake_hermes(script: &'static str) -> (String, Arc<Seen>) {
        fake(
            script,
            json!({"features": {"run_submission": true, "run_events_sse": true,
            "run_stop": true, "run_approval": true}}),
        )
        .await
    }

    /// A stand-in hosted VoxCtrl agent (dev mode, local actions on): the same
    /// Runs API, a usage meter, and a plan-limit refusal for the input
    /// [`OVER_LIMIT`].
    pub async fn fake_voxagent(script: &'static str) -> (String, Arc<Seen>) {
        fake(
            script,
            json!({"object": "voxctrl.agent.capabilities", "platform": "voxagent", "privacy_mode": "dev",
                "features": {"run_submission": true, "run_events_sse": true, "run_status": true,
                "run_stop": true, "run_approval": true, "local_actions": true, "sealed_transport": false,
                "recording_notes": true, "task_create": true, "task_repeat": true,
                "conversation_messages": true, "skill_schedules": true,
                "words_api": true}}),
        )
        .await
    }

    /// [`fake_voxagent`] that says it takes `says` targets on a turn, and
    /// refuses a turn with more than `takes`.
    pub async fn fake_voxagent_taking(says: Option<usize>, takes: usize) -> (String, Arc<Seen>) {
        let mut capabilities = json!({"platform": "voxagent", "privacy_mode": "dev",
            "features": {"run_submission": true, "run_events_sse": true, "run_stop": true,
            "run_approval": true, "local_actions": true}});
        if let Some(says) = says {
            capabilities["features"]["local_targets_max"] = json!(says);
        }
        let (url, seen) = fake(SIMPLE_REPLY, capabilities).await;
        *seen.max_targets.lock().unwrap() = Some(takes);
        (url, seen)
    }

    /// A stand-in production hosted agent: its `/v1` API only inside sealed
    /// sessions with a development test quote, in front of [`fake_voxagent`].
    #[cfg(feature = "sealed")]
    pub async fn fake_sealed_voxagent(script: &'static str) -> (String, Arc<Seen>) {
        let (inner, seen) = fake(
            script,
            json!({"object": "voxctrl.agent.capabilities", "platform": "voxagent", "privacy_mode": "prod",
                "features": {"run_submission": true, "run_events_sse": true, "run_status": true,
                "run_stop": true, "run_approval": true, "local_actions": true, "sealed_transport": true}}),
        )
        .await;
        (sealed_front::start(inner, seen.clone()).await, seen)
    }

    /// Input the stand-ins refuse as over the plan's allowance.
    pub const OVER_LIMIT: &str = "one more please";
    /// The words of that refusal.
    pub const OVER_LIMIT_MESSAGE: &str = "You've used this month's 2,000 turns. Upgrade to Plus for more.";

    async fn fake(script: &'static str, capabilities: Value) -> (String, Arc<Seen>) {
        let seen = Arc::new(Seen::default());
        let app = Router::new()
            .route("/health", get(|| async { Json(json!({"status": "ok"})) }))
            .route(
                "/v1/capabilities",
                get(|headers: HeaderMap| async move {
                    if !authorized(&headers) {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    Json(capabilities).into_response()
                }),
            )
            .route(
                "/v1/keys",
                get(|State(seen): State<Arc<Seen>>| async move {
                    let keys = seen.wrapped_keys.lock().unwrap().clone();
                    let data: Vec<Value> = keys
                        .iter()
                        .map(|(holder, version, wrapped)| {
                            json!({"holder": holder, "key_version": version, "alg": "x", "wrapped": wrapped})
                        })
                        .collect();
                    let current = keys.iter().map(|k| k.1).max();
                    Json(json!({"object": "list", "current_key_version": current, "data": data}))
                }),
            )
            .route(
                "/v1/keys/{holder}/{version}",
                axum::routing::put(
                    |State(seen): State<Arc<Seen>>,
                     Path((holder, version)): Path<(String, u64)>,
                     Json(body): Json<Value>| async move {
                        let wrapped = body["wrapped"].as_str().unwrap_or("").to_string();
                        seen.pending_devices.lock().unwrap().retain(|(h, _)| *h != holder);
                        let mut keys = seen.wrapped_keys.lock().unwrap();
                        keys.retain(|(h, v, _)| !(*h == holder && *v == version));
                        keys.push((holder, version, wrapped));
                        StatusCode::NO_CONTENT
                    },
                ),
            )
            .route(
                "/v1/devices/pending",
                get(|State(seen): State<Arc<Seen>>| async move {
                    let data: Vec<Value> = seen
                        .pending_devices
                        .lock()
                        .unwrap()
                        .iter()
                        .map(|(holder, pk)| json!({"holder": holder, "public_key": pk}))
                        .collect();
                    Json(json!({"object": "list", "data": data}))
                }),
            )
            .route(
                "/v1/devices/pending/{holder}",
                axum::routing::put(
                    |State(seen): State<Arc<Seen>>, Path(holder): Path<String>, Json(body): Json<Value>| async move {
                        let pk = body["public_key"].as_str().unwrap_or("").to_string();
                        let mut pending = seen.pending_devices.lock().unwrap();
                        pending.retain(|(h, _)| *h != holder);
                        pending.push((holder, pk));
                        StatusCode::NO_CONTENT
                    },
                ),
            )
            .route(
                "/v1/me/usage",
                get(|headers: HeaderMap| async move {
                    if !authorized(&headers) {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    Json(json!({"plan": "basic", "period_start": "2026-12-01", "period_end": "2027-01-01",
                        "turns": {"used": 1990, "limit": 2000, "remaining": 10},
                        "searches": {"used": 3, "limit": 300, "remaining": 297},
                        "fetches": {"used": 0, "limit": 0, "remaining": 0}, "skills_max": 20}))
                    .into_response()
                }),
            )
            .route(
                "/v1/tasks",
                get(|headers: HeaderMap, uri: axum::http::Uri| async move {
                    if !authorized(&headers) || uri.query() != Some("status=open") {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    // One reminder and one timer, both ten minutes from now, and a to-do.
                    let soon = (chrono::Utc::now() + chrono::Duration::minutes(10)).to_rfc3339();
                    Json(json!({"tasks": [
                        {"id": "t1", "title": "Call mum", "status": "open", "due_at": soon, "created_from": "chat"},
                        {"id": "t2", "title": "Timer: pasta (10 minutes)", "status": "open", "due_at": soon,
                         "created_from": "timer"},
                        {"id": "t3", "title": "Buy milk", "status": "open", "created_from": "chat"}]}))
                    .into_response()
                })
                .post(|State(seen): State<Arc<Seen>>, Json(body): Json<Value>| async move {
                    seen.tasks.lock().unwrap().push(body.clone());
                    (StatusCode::CREATED, Json(json!({"id": "t9", "title": body["title"], "status": "open"})))
                }),
            )
            .route(
                "/v1/tasks/{id}",
                patch(|State(seen): State<Arc<Seen>>, Path(id): Path<String>, Json(body): Json<Value>| async move {
                    seen.changed.lock().unwrap().push((format!("PATCH /v1/tasks/{id}"), body));
                    Json(json!({"id": id}))
                })
                .delete(|State(seen): State<Arc<Seen>>, Path(id): Path<String>| async move {
                    seen.changed.lock().unwrap().push((format!("DELETE /v1/tasks/{id}"), Value::Null));
                    StatusCode::NO_CONTENT
                }),
            )
            .route(
                "/v1/conversations",
                get(|| async {
                    Json(json!({"conversations": [{"session_id": "s1", "messages": 4, "preview": "What is a haiku?",
                        "created_at": "2026-12-20T10:00:00Z", "last_used_at": "2026-12-20T10:05:00Z"}]}))
                }),
            )
            .route(
                "/v1/conversations/{id}",
                delete(|State(seen): State<Arc<Seen>>, Path(id): Path<String>| async move {
                    seen.changed.lock().unwrap().push((format!("DELETE /v1/conversations/{id}"), Value::Null));
                    StatusCode::NO_CONTENT
                }),
            )
            .route(
                "/v1/conversations/{id}/messages",
                get(|uri: axum::http::Uri| async move {
                    let older = uri.query() == Some("before=3");
                    let (seq, before) = if older { (1, None) } else { (3, Some(3)) };
                    let at = "2026-12-20T10:00:00Z";
                    Json(json!({"before": before, "messages": [
                        {"seq": seq, "role": "user", "content": "What is a haiku?", "created_at": at},
                        {"seq": seq + 1, "role": "assistant", "content": "A short poem.", "created_at": at}]}))
                }),
            )
            .route(
                "/v1/me/settings",
                get(|| async { Json(json!({"message_retention_days": 90, "max_message_retention_days": 90})) }).put(
                    |Json(body): Json<Value>| async move {
                        Json(json!({"message_retention_days": body["message_retention_days"],
                            "max_message_retention_days": 90}))
                    },
                ),
            )
            .route(
                "/v1/me/words",
                get(|State(seen): State<Arc<Seen>>| async move {
                    let (words, version) = seen.words.lock().unwrap().clone();
                    Json(json!({"words": words, "version": version, "max_words": 500, "max_word_chars": 60}))
                })
                .put(|State(seen): State<Arc<Seen>>, Json(body): Json<Value>| async move {
                    let mut kept = seen.words.lock().unwrap();
                    if let Some(first) = seen.words_race.lock().unwrap().take() {
                        *kept = (first, kept.1 + 1);
                    }
                    if body["expected_version"] != kept.1 {
                        let error = json!({"error": {"message": "The word list changed on another device."}});
                        return (StatusCode::CONFLICT, Json(error)).into_response();
                    }
                    *kept = (serde_json::from_value(body["words"].clone()).unwrap(), kept.1 + 1);
                    Json(json!({"words": kept.0, "version": kept.1})).into_response()
                }),
            )
            .route(
                "/v1/me/export",
                post(|State(seen): State<Arc<Seen>>| async move {
                    let soul = seen.soul.lock().unwrap().clone();
                    let skills: Vec<Value> = seen
                        .skills
                        .lock()
                        .unwrap()
                        .iter()
                        .map(|(info, md)| json!({"name": info["name"], "enabled": info["enabled"], "skill_md": md}))
                        .collect();
                    Json(json!({"format": "voxagent-export-v2", "soul": soul, "memories": [], "tasks": [],
                                "skills": skills, "conversations": [{"session_id": "s1", "messages": []}]}))
                }),
            )
            .route(
                "/v1/me/import",
                post(|State(seen): State<Arc<Seen>>, Json(body): Json<Value>| async move {
                    seen.imports.lock().unwrap().push(body.clone());
                    if let Some(s) = body["soul"].as_str() {
                        *seen.soul.lock().unwrap() = Some(s.to_string());
                    }
                    let n = body["skills"].as_array().map_or(0, Vec::len);
                    Json(json!({"imported": {"soul": body["soul"].is_string(), "settings": false,
                                             "memories": 0, "tasks": 0, "skills_added": n, "skills_updated": 0},
                                "skipped": ["Skill broken: the skill has no instructions after the frontmatter."]}))
                }),
            )
            .route(
                "/v1/me/soul",
                get(|State(seen): State<Arc<Seen>>| async move {
                    let soul = seen.soul.lock().unwrap().clone();
                    Json(soul_answer(soul.as_deref()))
                })
                .put(|State(seen): State<Arc<Seen>>, Json(body): Json<Value>| async move {
                    let text = body["soul"].as_str().unwrap_or("").trim().to_string();
                    let soul = (!text.is_empty()).then_some(text);
                    *seen.soul.lock().unwrap() = soul.clone();
                    Json(soul_answer(soul.as_deref()))
                }),
            )
            .route(
                "/v1/me/memory",
                get(|State(seen): State<Arc<Seen>>| async move {
                    let text = seen.memory.lock().unwrap().clone();
                    Json(json!({"memory": text, "updated_at": null, "max_chars": 6000}))
                })
                .put(|State(seen): State<Arc<Seen>>, Json(body): Json<Value>| async move {
                    let text = body["memory"].as_str().unwrap_or("").trim().to_string();
                    *seen.memory.lock().unwrap() = text.clone();
                    Json(json!({"memory": text, "updated_at": "2026-12-17T10:00:00Z", "max_chars": 6000}))
                }),
            )
            .route(
                "/v1/skills",
                get(|State(seen): State<Arc<Seen>>| async move {
                    let skills: Vec<Value> = seen.skills.lock().unwrap().iter().map(|(s, _)| s.clone()).collect();
                    Json(json!({"skills": skills, "limit": 20}))
                })
                .post(|State(seen): State<Arc<Seen>>, Json(body): Json<Value>| async move {
                    let md = body["skill_md"].as_str().unwrap_or("").to_string();
                    let Some(name) = skill_field(&md, "name") else {
                        let refusal = json!({"error": {"message": "Invalid skill: no name.", "type": "bad_request"}});
                        return (StatusCode::BAD_REQUEST, Json(refusal)).into_response();
                    };
                    let mut skills = seen.skills.lock().unwrap();
                    let id = format!("00000000-0000-4000-8000-{:012}", skills.len() + 1);
                    let info = json!({"id": id, "name": name, "description": skill_field(&md, "description"),
                        "schedule": skill_field(&md, "schedule"), "enabled": true, "version": 1, "updated_at": "2026-12-14T10:00:00Z"});
                    skills.push((info.clone(), md));
                    (StatusCode::CREATED, Json(info)).into_response()
                }),
            )
            .route(
                "/v1/gallery",
                get(|| async {
                    Json(json!({"skills": [{"slug": "trip-packer", "version": 1, "name": "trip-packer",
                        "description": "Packs for the weather.", "schedule": null, "skill_md": "x"},
                        {"slug": "../me", "version": 1, "name": "bad"}]}))
                }),
            )
            .route(
                "/v1/gallery/{slug}/copy",
                post(|State(seen): State<Arc<Seen>>, Path(slug): Path<String>| async move {
                    let mut skills = seen.skills.lock().unwrap();
                    if skills.iter().any(|(s, _)| s["name"] == slug.as_str()) {
                        let refusal = json!({"error": {"message": "You already have a skill with that name.",
                            "type": "conflict"}});
                        return (StatusCode::CONFLICT, Json(refusal)).into_response();
                    }
                    let id = format!("00000000-0000-4000-8000-{:012}", skills.len() + 1);
                    let info = json!({"id": id, "name": slug, "description": "Packs for the weather.",
                        "enabled": true, "version": 1, "gallery_slug": slug});
                    skills.push((info.clone(), "x".into()));
                    (StatusCode::CREATED, Json(info)).into_response()
                }),
            )
            .route(
                "/v1/notes",
                post(|State(seen): State<Arc<Seen>>, Json(body): Json<Value>| async move {
                    if body["transcript"] == OVER_LIMIT {
                        let refusal = json!({"error": {"message": OVER_LIMIT_MESSAGE, "type": "plan_limit"}});
                        return (StatusCode::TOO_MANY_REQUESTS, Json(refusal)).into_response();
                    }
                    seen.notes.lock().unwrap().push(body);
                    Json(json!({"title": "Release", "summary": "The release is on Friday.",
                        "decisions": ["Ship on Friday"], "todos": ["Write the notes"]}))
                    .into_response()
                }),
            )
            .route(
                "/v1/skills/{id}",
                get(|State(seen): State<Arc<Seen>>, Path(id): Path<String>| async move {
                    let skills = seen.skills.lock().unwrap();
                    match skills.iter().find(|(s, _)| s["id"] == id.as_str()) {
                        Some((info, md)) => Json(json!({"skill": info, "skill_md": md})).into_response(),
                        None => StatusCode::NOT_FOUND.into_response(),
                    }
                })
                .put(|State(seen): State<Arc<Seen>>, Path(id): Path<String>, Json(body): Json<Value>| async move {
                    let mut skills = seen.skills.lock().unwrap();
                    let Some((info, md)) = skills.iter_mut().find(|(s, _)| s["id"] == id.as_str()) else {
                        return StatusCode::NOT_FOUND.into_response();
                    };
                    if body.get("expected_version").is_some_and(|v| *v != info["version"]) {
                        let refusal = json!({"error": {"message": "The skill changed since you loaded it. Reload and try again.",
                            "type": "conflict"}});
                        return (StatusCode::CONFLICT, Json(refusal)).into_response();
                    }
                    *md = body["skill_md"].as_str().unwrap_or("").to_string();
                    info["name"] = json!(skill_field(md, "name"));
                    info["description"] = json!(skill_field(md, "description"));
                    info["schedule"] = json!(skill_field(md, "schedule"));
                    info["version"] = json!(info["version"].as_i64().unwrap_or(1) + 1);
                    Json(info.clone()).into_response()
                })
                .delete(|State(seen): State<Arc<Seen>>, Path(id): Path<String>| async move {
                    let mut skills = seen.skills.lock().unwrap();
                    let before = skills.len();
                    skills.retain(|(s, _)| s["id"] != id.as_str());
                    if skills.len() == before { StatusCode::NOT_FOUND } else { StatusCode::NO_CONTENT }
                }),
            )
            .route(
                "/v1/runs",
                post(|State(seen): State<Arc<Seen>>, headers: HeaderMap, Json(body): Json<Value>| async move {
                    if !authorized(&headers) {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    if let Some(key) = headers.get("idempotency-key").and_then(|v| v.to_str().ok()) {
                        seen.idempotency_keys.lock().unwrap().push(key.to_string());
                    }
                    // Behind a sealed session, a run needs the account's data key.
                    if headers.get("x-test-keys").and_then(|v| v.to_str().ok()) == Some("0") {
                        let refusal = json!({"error": {"message": "Unlock your data first.", "type": "key_required"}});
                        return (StatusCode::FORBIDDEN, Json(refusal)).into_response();
                    }
                    if body["input"] == OVER_LIMIT {
                        let refusal = json!({"error": {"message": OVER_LIMIT_MESSAGE, "type": "plan_limit"}});
                        return (StatusCode::TOO_MANY_REQUESTS, Json(refusal)).into_response();
                    }
                    let sent = body["local_targets"].as_array().map_or(0, Vec::len);
                    seen.runs.lock().unwrap().push(body);
                    if let Some(max) = seen.max_targets.lock().unwrap().filter(|max| sent > *max) {
                        let message = format!("At most {max} `local_targets` per run.");
                        let refusal = json!({"error": {"message": message, "type": "invalid_request"}});
                        return (StatusCode::BAD_REQUEST, Json(refusal)).into_response();
                    }
                    (StatusCode::ACCEPTED, Json(json!({"run_id": "run_abc123", "status": "started"}))).into_response()
                }),
            )
            .route(
                "/v1/runs/{id}/events",
                get(move |Path(_id): Path<String>| async move {
                    ([("content-type", "text/event-stream")], format!(": open\n\n{script}")).into_response()
                }),
            )
            .route(
                "/v1/runs/{id}/{action}",
                post(
                    |State(seen): State<Arc<Seen>>,
                     Path((_id, action)): Path<(String, String)>,
                     Json(body): Json<Value>| async move {
                        seen.controls.lock().unwrap().push((action, body));
                        Json(json!({"status": "ok"}))
                    },
                ),
            )
            .with_state(seen.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{addr}"), seen)
    }

    /// A frontmatter field of a `SKILL.md`, read the simple way.
    fn skill_field(md: &str, key: &str) -> Option<String> {
        md.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(':').map(|v| v.trim().trim_matches('"').to_string()))
            .filter(|v| !v.is_empty())
    }

    fn soul_answer(soul: Option<&str>) -> Value {
        match soul {
            Some(text) => {
                json!({"soul": text, "default": false, "updated_at": "2026-12-11T10:00:00Z", "max_chars": 4000})
            }
            None => json!({"soul": DEFAULT_SOUL, "default": true, "updated_at": null, "max_chars": 4000}),
        }
    }

    /// A run that uses one tool and answers in two pieces.
    pub const SIMPLE_REPLY: &str = "id: 0\ndata: {\"event\": \"tool.started\", \"run_id\": \"run_abc123\", \"tool\": \"terminal\", \"preview\": \"ls  /backups\"}\n\n\
: keepalive\n\n\
id: 1\ndata: {\"event\": \"message.delta\", \"run_id\": \"run_abc123\", \"delta\": \"The backup \"}\n\n\
id: 2\ndata: {\"event\": \"message.delta\", \"run_id\": \"run_abc123\", \"delta\": \"ran at 2 a.m.\"}\n\n\
id: 3\ndata: {\"event\": \"run.completed\", \"run_id\": \"run_abc123\", \"output\": \"The backup ran at 2 a.m.\"}\n\n\
: stream closed\n\n";

    /// A hosted agent's run that asks to add a line to the journal on this
    /// device, then answers.
    pub const LOCAL_ACTION: &str = "id: 1\ndata: {\"event\": \"approval.request\", \"seq\": 1, \"request_id\": \"la_1\", \"execution_generation\": 1, \"command\": \"journal: Called the plumber\", \"description\": \"Add this to your journal on your computer?\"}\n\n\
id: 2\ndata: {\"event\": \"local_action.request\", \"seq\": 2, \"request_id\": \"la_1\", \"target\": \"journal\", \"text\": \"Called the plumber\"}\n\n\
id: 3\ndata: {\"event\": \"usage.updated\", \"seq\": 3, \"turns_used\": 1991, \"turns_limit\": 2000, \"remaining\": {\"turns\": 9, \"searches\": 297, \"fetches\": 0}}\n\n\
id: 4\ndata: {\"event\": \"message.delta\", \"seq\": 4, \"delta\": \"Added.\"}\n\n\
id: 5\ndata: {\"event\": \"run.completed\", \"seq\": 5, \"output\": \"Added.\"}\n\n";

    /// The sealed front of [`fake_sealed_voxagent`]: the handshake with a test
    /// quote, then each `/v2/sealed` request opened, passed to the plain
    /// stand-in, and its answer (or event stream) sealed back.
    #[cfg(feature = "sealed")]
    mod sealed_front {
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};

        use axum::extract::{Path, State};
        use axum::http::StatusCode;
        use axum::response::sse::{Event, Sse};
        use axum::response::IntoResponse;
        use axum::routing::{get, post};
        use axum::{Json, Router};
        use base64::engine::general_purpose::STANDARD as B64;
        use base64::Engine;
        use futures_util::StreamExt;
        use serde_json::{json, Value};
        use voxagent_client::voxagent_crypto::sealed::{
            Direction, InnerRequest, InnerResponse, Opened, Opener, PlainEvent, SealedEvent, SealedFrame, Sealer,
        };
        use voxagent_client::voxagent_crypto::{session, wrap};

        use super::{Seen, KEY};

        /// The account every test key belongs to.
        pub const USER_ID: &str = "0a0b0c0d-0000-4000-8000-000000000001";

        struct Live {
            opener: Opener,
            sealer: Arc<Sealer>,
            has_keys: bool,
        }

        struct Front {
            sk: wrap::PrivateKey,
            pk: Vec<u8>,
            inner: String,
            http: reqwest::Client,
            seen: Arc<Seen>,
            pending: Mutex<HashMap<String, Vec<u8>>>,
            live: Mutex<HashMap<String, Arc<Live>>>,
        }

        fn refuse(status: StatusCode, kind: &str, message: &str) -> axum::response::Response {
            (status, Json(json!({"error": {"type": kind, "message": message}}))).into_response()
        }

        pub async fn start(inner: String, seen: Arc<Seen>) -> String {
            let (sk, pk) = wrap::derive_keypair(&[7; 32]);
            let front = Arc::new(Front {
                sk,
                pk: wrap::public_key_bytes(&pk),
                inner,
                http: reqwest::Client::new(),
                seen,
                pending: Mutex::new(HashMap::new()),
                live: Mutex::new(HashMap::new()),
            });
            let app = Router::new()
                .route("/health", get(|| async { Json(json!({"status": "ok"})) }))
                .route("/v2/session", post(start_session))
                .route("/v2/session/{sid}/open", post(open_session))
                .route("/v2/sealed", post(sealed))
                .with_state(front);
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            format!("http://{addr}")
        }

        async fn start_session(State(f): State<Arc<Front>>, Json(body): Json<Value>) -> axum::response::Response {
            let nonce: [u8; 32] =
                match B64.decode(body["nonce"].as_str().unwrap_or("")).ok().and_then(|n| n.try_into().ok()) {
                    Some(n) => n,
                    None => return refuse(StatusCode::BAD_REQUEST, "invalid_request", "bad nonce"),
                };
            let sid = format!("s{}", super::super::random_hex(8));
            let rd = session::report_data(&nonce, &f.pk, "test-build");
            let mut quote = b"VOXAGENT-TEST-QUOTE-V1".to_vec();
            quote.extend_from_slice(&rd);
            quote.extend_from_slice(&[0; 32]);
            f.pending.lock().unwrap().insert(sid.clone(), session::session_info(&sid, &nonce, &rd));
            Json(json!({"sid": sid, "enclave_public_key": B64.encode(&f.pk), "build_id": "test-build",
                "measurement": "test", "quote": {"type": "test", "quote": B64.encode(quote)}}))
            .into_response()
        }

        async fn open_session(
            State(f): State<Arc<Front>>,
            Path(sid): Path<String>,
            Json(body): Json<Value>,
        ) -> axum::response::Response {
            let Some(info) = f.pending.lock().unwrap().remove(&sid) else {
                return refuse(StatusCode::UNAUTHORIZED, "session_unknown", "unknown session");
            };
            let msg = B64.decode(body["msg"].as_str().unwrap_or("")).unwrap_or_default();
            let Ok((open, keys)) = session::enclave_accept(&f.sk, &info, &msg) else {
                return refuse(StatusCode::BAD_REQUEST, "invalid_request", "bad handshake");
            };
            if open.access_token != KEY {
                return refuse(StatusCode::UNAUTHORIZED, "invalid_token", "That key is not valid.");
            }
            f.seen.sessions.lock().unwrap().push(open.keys.len());
            let sealer = Arc::new(Sealer::new(keys.s2c, Direction::ServerToClient, sid.clone()));
            let opened =
                Opened { status: "open".into(), user_id: USER_ID.into(), idle_timeout_s: 1800, max_age_s: 43200 };
            let frame = sealer.frame(&serde_json::to_vec(&opened).unwrap()).unwrap();
            let live = Live {
                opener: Opener::new(keys.c2s, Direction::ClientToServer, sid.clone()),
                sealer,
                has_keys: !open.keys.is_empty(),
            };
            f.live.lock().unwrap().insert(sid, Arc::new(live));
            Json(frame).into_response()
        }

        async fn sealed(State(f): State<Arc<Front>>, Json(frame): Json<SealedFrame>) -> axum::response::Response {
            let Some(live) = f.live.lock().unwrap().get(&frame.sid).cloned() else {
                return refuse(StatusCode::UNAUTHORIZED, "session_unknown", "unknown session");
            };
            let Ok(plain) = live.opener.open(frame.n, &frame.ct) else {
                return refuse(StatusCode::BAD_REQUEST, "invalid_request", "replayed or damaged frame");
            };
            let request: InnerRequest = serde_json::from_slice(&plain).unwrap();
            let method = reqwest::Method::from_bytes(request.method.as_bytes()).unwrap();
            let mut outgoing = f
                .http
                .request(method, format!("{}{}", f.inner, request.path))
                .bearer_auth(KEY)
                .header("x-test-keys", if live.has_keys { "1" } else { "0" })
                .body(request.body.clone());
            for (name, value) in &request.headers {
                outgoing = outgoing.header(name.as_str(), value.as_str());
            }
            let answer = outgoing.send().await.unwrap();
            let is_stream = answer
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with("text/event-stream"));
            if is_stream && answer.status().is_success() {
                let sealer = live.sealer.clone();
                let mut parser = super::super::SseParser::default();
                let events = answer.bytes_stream().flat_map(move |chunk| {
                    let frames = chunk.map(|c| parser.feed(&c)).unwrap_or_default();
                    let sealer = sealer.clone();
                    futures_util::stream::iter(frames.into_iter().map(move |data| {
                        let plain = PlainEvent { id: None, event: None, data };
                        let (n, ct) = sealer.seal(&serde_json::to_vec(&plain).unwrap()).unwrap();
                        let event = SealedEvent { n, ct };
                        Ok::<_, std::convert::Infallible>(Event::default().data(serde_json::to_string(&event).unwrap()))
                    }))
                });
                return Sse::new(events).into_response();
            }
            let status = answer.status().as_u16();
            let body = answer.text().await.unwrap_or_default();
            let inner = InnerResponse { status, headers: Vec::new(), body };
            Json(live.sealer.frame(&serde_json::to_vec(&inner).unwrap()).unwrap()).into_response()
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_refused_key_is_recognised_in_both_wordings() {
        assert!(key_refused("Vox did not accept the agent key."));
        assert!(key_refused("Vox did not accept the key: token expired"));
        assert!(!key_refused("Vox is busy with other runs. Try again in a moment."));
    }

    use super::*;

    /// A Hermes turn's instructions without the local time at their end.
    fn sans_clock(instructions: &Value) -> String {
        let text = instructions.as_str().unwrap();
        text.split("\n\nThe user's local date and time is now ").next().unwrap().to_string()
    }

    fn config(url: &str) -> AgentConfig {
        AgentConfig { url: url.into(), api_key: testing::KEY.into(), ..AgentConfig::default() }
    }

    async fn collect(mut rx: mpsc::Receiver<TurnEvent>) -> Vec<TurnEvent> {
        let mut events = Vec::new();
        while let Some(event) = rx.recv().await {
            events.push(event);
        }
        events
    }

    #[test]
    fn sse_frames_split_anywhere_still_parse() {
        let stream = "id: 1\r\ndata: {\"a\": \"caf\u{e9}\"}\r\n\r\n: keepalive\n\ndata: one\ndata: two\n\n";
        let bytes = stream.as_bytes();
        for cut in 0..bytes.len() {
            let mut parser = SseParser::default();
            let mut events = parser.feed(&bytes[..cut]);
            events.extend(parser.feed(&bytes[cut..]));
            assert_eq!(events, vec!["{\"a\": \"caf\u{e9}\"}".to_string(), "one\ntwo".to_string()], "cut at {cut}");
        }
    }

    #[test]
    fn hermes_events_become_turn_steps() {
        let mut text = String::new();
        let delta = json!({"event": "message.delta", "delta": "Hello "});
        assert_eq!(translate(&delta, &mut text), Some(TurnEvent::Delta { text: "Hello ".into() }));
        assert_eq!(text, "Hello ");
        let tool = json!({"event": "tool.started", "tool": "terminal", "preview": "rm   -rf\n/tmp/x"});
        assert_eq!(
            translate(&tool, &mut text),
            Some(TurnEvent::Tool { tool: "terminal".into(), preview: "rm -rf /tmp/x".into() })
        );
        assert_eq!(translate(&json!({"event": "reasoning.available", "text": "hm"}), &mut text), None);
        assert_eq!(translate(&json!({"event": "message.interim", "text": "hm"}), &mut text), None);
        assert_eq!(
            translate(&json!({"event": "run.failed", "error": "provider down"}), &mut text),
            Some(TurnEvent::done("failed", "Hello ", Some("provider down".into())))
        );
        assert_eq!(
            translate(&json!({"event": "run.cancelled"}), &mut text),
            Some(TurnEvent::done("cancelled", "Hello ", None))
        );
        // The final output wins over the pieces when the agent sends it.
        assert_eq!(
            translate(&json!({"event": "run.completed", "output": "Hello there."}), &mut text),
            Some(TurnEvent::done("completed", "Hello there.", None))
        );
    }

    #[test]
    fn approval_prompts_keep_the_ids_needed_to_answer_them() {
        let mut text = String::new();
        let authority = json!({"event": "approval.request", "prompt_id": "p1", "execution_generation": 3,
            "command": "rm -rf /backups/old", "description": "Delete old backups"});
        assert_eq!(
            translate(&authority, &mut text),
            Some(TurnEvent::Approval {
                request_id: Some("p1".into()),
                generation: Some(3),
                command: "rm -rf /backups/old".into(),
                description: "Delete old backups".into(),
            })
        );
        let legacy = json!({"event": "approval.request", "command": "shutdown now"});
        let Some(TurnEvent::Approval { request_id, generation, .. }) = translate(&legacy, &mut text) else {
            panic!("approval expected")
        };
        assert_eq!((request_id, generation), (None, None));
    }

    #[test]
    fn plain_http_is_fine_only_where_it_stays_private() {
        for quiet in [
            "http://hermes:8642",
            "http://127.0.0.1:8642",
            "http://localhost:8642",
            "http://host.docker.internal:8642",
            "http://172.17.0.1:8642",
            "http://100.101.102.103:8642",
            "http://gpu-box.tail1234.ts.net:8642",
            "https://hermes.example.com",
        ] {
            assert_eq!(plain_http_warning(quiet), None, "{quiet}");
        }
        for loud in ["http://192.168.1.20:8642", "http://hermes.example.com:8642", "http://8.8.8.8"] {
            assert!(plain_http_warning(loud).is_some(), "{loud}");
        }
    }

    #[test]
    fn only_plain_run_ids_go_into_paths() {
        assert!(valid_run_id("run_abc-123"));
        for bad in ["", "../health", "run/1", "run?x=1", &"a".repeat(129)] {
            assert!(!valid_run_id(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn settings_that_cannot_work_are_refused_at_startup() {
        let no_key = AgentConfig { api_key: String::new(), ..config("http://hermes:8642") };
        assert!(Agent::prepare(&no_key).await.err().unwrap().to_string().contains("API_SERVER_KEY"));
        let other = AgentConfig { kind: "openclaw".into(), ..config("http://hermes:8642") };
        assert!(Agent::prepare(&other).await.err().unwrap().to_string().contains("not supported"));
        let no_url = config("  ");
        assert!(Agent::prepare(&no_url).await.err().unwrap().to_string().contains("address is empty"));
    }

    #[tokio::test]
    async fn the_check_names_the_part_that_is_wrong() {
        let (url, _) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let agent = Agent::prepare(&config(&url)).await.unwrap();
        let check = agent.check().await;
        assert!(check.reachable && check.runs && check.stop && check.approvals, "{check:?}");
        assert_eq!(check.problem, None);

        let wrong_key = Agent::prepare(&AgentConfig { api_key: "nope".into(), ..config(&url) }).await.unwrap();
        let check = wrong_key.check().await;
        assert_eq!(check.key_accepted, Some(false));
        assert!(check.problem.unwrap().contains("API_SERVER_KEY"));

        let nobody = Agent::prepare(&config("http://127.0.0.1:9")).await.unwrap();
        let check = nobody.check().await;
        assert!(!check.reachable);
        assert!(check.problem.unwrap().contains("not reachable"));
    }

    #[tokio::test]
    async fn a_turn_streams_the_reply_and_ends_with_the_whole_text() {
        let (url, seen) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let agent = Arc::new(Agent::prepare(&config(&url)).await.unwrap());
        let events = collect(agent.start_turn("Did the backup run?".into(), false)).await;
        assert_eq!(
            events,
            vec![
                TurnEvent::Started { run_id: "run_abc123".into(), new_conversation: true },
                TurnEvent::Tool { tool: "terminal".into(), preview: "ls /backups".into() },
                TurnEvent::Delta { text: "The backup ".into() },
                TurnEvent::Delta { text: "ran at 2 a.m.".into() },
                TurnEvent::done("completed", "The backup ran at 2 a.m.", None),
            ]
        );
        let runs = seen.runs.lock().unwrap();
        assert_eq!(runs[0]["input"], "Did the backup run?");
        // Told its name first: none is set, so "Vox".
        assert_eq!(sans_clock(&runs[0]["instructions"]), turn_instructions("Vox", DEFAULT_INSTRUCTIONS, None));
        assert!(runs[0]["instructions"].as_str().unwrap().starts_with("Your name is Vox."));
        // Hermes is told the local time at the end of its instructions, and
        // gets no fields it does not know.
        assert!(runs[0]["instructions"].as_str().unwrap().contains("\n\nThe user's local date and time is now "));
        assert!(runs[0].get("utc_offset_minutes").is_none());
        assert!(runs[0]["session_id"].as_str().unwrap().starts_with("voxctrl-"));
        assert_eq!(seen.idempotency_keys.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn the_agent_is_told_the_name_it_was_given() {
        let (url, seen) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let named = AgentConfig { name: " Carl ".into(), ..config(&url) };
        let agent = Arc::new(Agent::prepare(&named).await.unwrap());
        assert_eq!(agent.name(), "Carl");
        collect(agent.start_turn("What's your name?".into(), false)).await;
        let runs = seen.runs.lock().unwrap();
        assert!(runs[0]["instructions"].as_str().unwrap().starts_with("Your name is Carl."));
    }

    #[tokio::test]
    async fn a_type_turn_asks_for_text_to_type_and_a_rewrite_carries_the_field() {
        let (url, seen) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let agent = Arc::new(Agent::prepare(&config(&url)).await.unwrap());
        collect(agent.start_turn_for("type a shorter version".into(), false, Deliver::Type)).await;
        let rewrite = Deliver::Rewrite {
            target: "The backup ran at 2 a.m.".into(),
            field: "Status: The backup ran at 2 a.m.".into(),
        };
        collect(agent.start_turn_for("make it more formal".into(), false, rewrite)).await;

        let runs = seen.runs.lock().unwrap();
        assert_eq!(runs[0]["input"], "type a shorter version");
        assert_eq!(
            sans_clock(&runs[0]["instructions"]),
            turn_instructions("Vox", DEFAULT_INSTRUCTIONS, Some(TYPE_INSTRUCTIONS))
        );
        let input = runs[1]["input"].as_str().unwrap();
        assert!(input.starts_with("make it more formal\n\nTEXT TO CHANGE:\n<<<\nThe backup ran at 2 a.m.\n>>>"));
        assert!(input.contains("Status: The backup ran at 2 a.m."));
        assert_eq!(
            sans_clock(&runs[1]["instructions"]),
            turn_instructions("Vox", DEFAULT_INSTRUCTIONS, Some(REWRITE_INSTRUCTIONS))
        );
        // Both stay in the one conversation, so "that" still means the last answer.
        assert_eq!(runs[0]["session_id"], runs[1]["session_id"]);
    }

    #[tokio::test]
    async fn a_device_that_can_type_tells_the_agent_on_spoken_turns_only() {
        let (url, seen) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let agent = Arc::new(Agent::prepare(&config(&url)).await.unwrap());
        let both = FieldAccess { type_text: true, rewrite: true, copy: false, selection: false };
        collect(agent.start_turn_with("write Sam a reply".into(), false, Deliver::Speak, both, None)).await;
        collect(agent.start_turn_with("type it".into(), false, Deliver::Type, both, None)).await;
        collect(agent.start_turn("plain".into(), false)).await;
        let runs = seen.runs.lock().unwrap();
        let first = runs[0]["instructions"].as_str().unwrap();
        assert!(first.contains(DEFAULT_INSTRUCTIONS) && first.contains(TYPE_MARKER) && first.contains(REWRITE_MARKER));
        assert_eq!(
            sans_clock(&runs[1]["instructions"]),
            turn_instructions("Vox", DEFAULT_INSTRUCTIONS, Some(TYPE_INSTRUCTIONS))
        );
        assert_eq!(sans_clock(&runs[2]["instructions"]), turn_instructions("Vox", DEFAULT_INSTRUCTIONS, None));
        let typing_only =
            FieldAccess { type_text: true, rewrite: false, copy: false, selection: false }.instructions().unwrap();
        assert!(typing_only.contains(TYPE_MARKER) && !typing_only.contains(REWRITE_MARKER));
        assert!(typing_only.contains("paste") && !typing_only.contains(COPY_MARKER));
        let desktop = FieldAccess { type_text: true, rewrite: false, copy: true, selection: false };
        let told = desktop.instructions().unwrap();
        assert!(told.contains(TYPE_MARKER) && told.contains(COPY_MARKER) && !told.contains(REWRITE_MARKER));
        let copy_only = FieldAccess { copy: true, ..FieldAccess::default() }.instructions().unwrap();
        assert!(copy_only.contains(COPY_MARKER) && !copy_only.contains(TYPE_MARKER));
        assert_eq!(FieldAccess::default().instructions(), None);
        assert_eq!(FieldAccess::from_names(&["type", "REWRITE", "x"]), both);
        assert_eq!(FieldAccess::from_names(&["type", " Copy"]), desktop);
        assert_eq!(desktop.names(), vec!["type", "copy"]);
        let selecting = FieldAccess { selection: true, ..desktop };
        assert_eq!(FieldAccess::from_names(&selecting.names()), selecting);
        let told = selecting.instructions().unwrap();
        assert!(told.contains(REWRITE_MARKER) && !told.contains(REWRITE_LAST_MARKER));
    }

    #[tokio::test]
    async fn the_fields_text_goes_with_a_request_so_the_agent_can_finish_it() {
        let (url, seen) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let agent = Arc::new(Agent::prepare(&config(&url)).await.unwrap());
        let access = FieldAccess { type_text: true, rewrite: true, copy: false, selection: false };
        let at_end = FieldContext { text: "Dear Sam, the server is".into(), cursor: 99, selection: None };
        collect(agent.start_turn_with("finish this for me".into(), false, Deliver::Speak, access, Some(at_end))).await;
        let middle = FieldContext { text: "Hi café friends".into(), cursor: 7, selection: Some("café".into()) };
        collect(agent.start_turn_with("add a word".into(), false, Deliver::Type, access, Some(middle))).await;
        let empty = FieldContext { text: "  ".into(), cursor: 0, selection: None };
        collect(agent.start_turn_with("write a haiku".into(), false, Deliver::Speak, access, Some(empty))).await;

        let runs = seen.runs.lock().unwrap();
        let first = runs[0]["input"].as_str().unwrap();
        assert!(first.starts_with("finish this for me\n\nTEXT ALREADY IN THE FIELD"), "{first}");
        assert!(first.ends_with("<<<\nDear Sam, the server is[CURSOR]\n>>>"), "{first}");
        let second = runs[1]["input"].as_str().unwrap();
        assert!(second.contains("<<<\nHi café[CURSOR] friends\n>>>\n\nTEXT THE USER HAS SELECTED"), "{second}");
        assert!(second.ends_with("<<<\ncafé\n>>>") && !first.contains("SELECTED"), "{second}");
        // Nothing in the field: the request alone.
        assert_eq!(runs[2]["input"], "write a haiku");
    }

    #[test]
    fn markers_are_read_only_at_the_start_of_a_reply() {
        assert_eq!(
            marked("[[type]] Running ten minutes late, sorry!"),
            Marked::Type("Running ten minutes late, sorry!".into())
        );
        assert_eq!(marked("  [[TYPE]]\nHi Sam"), Marked::Type("Hi Sam".into()));
        assert_eq!(marked("[[rewrite]]"), Marked::Rewrite { last: false });
        assert_eq!(marked("[[rewrite last]]"), Marked::Rewrite { last: true });
        assert_eq!(marked("[[copy]] ssh josh@build-box"), Marked::Copy("ssh josh@build-box".into()));
        assert_eq!(marked("Sure, I wrote [[type]] below"), Marked::Plain);
        assert_eq!(marked("It is 8 p.m."), Marked::Plain);

        assert_eq!(marker_state(""), MarkerState::Undecided);
        assert_eq!(marker_state(" ["), MarkerState::Undecided);
        assert_eq!(marker_state("[[ty"), MarkerState::Undecided);
        assert_eq!(marker_state("[[rewrite"), MarkerState::Undecided);
        assert_eq!(marker_state("[[type]] Hi"), MarkerState::Marked);
        assert_eq!(marker_state("[[rewrite]]"), MarkerState::Marked);
        assert_eq!(marker_state("[[co"), MarkerState::Undecided);
        assert_eq!(marker_state("[[copy]] hi"), MarkerState::Marked);
        assert_eq!(marker_state("It"), MarkerState::Plain);
        assert_eq!(marker_state("[note]"), MarkerState::Plain);
    }

    #[test]
    fn a_rewrite_of_the_whole_field_shows_it_once() {
        let whole = Deliver::Rewrite { target: "Hi Sam".into(), field: "Hi Sam".into() };
        let (input, extra) = whole.compose("make it warmer");
        assert_eq!(input, "make it warmer\n\nTEXT TO CHANGE:\n<<<\nHi Sam\n>>>");
        assert_eq!(extra, Some(REWRITE_INSTRUCTIONS));
        assert_eq!(Deliver::Speak.compose("hi"), ("hi".to_string(), None));
        assert_eq!(Deliver::Type.wire_name(), "type");
    }

    #[tokio::test]
    async fn replies_continue_the_conversation_until_it_is_ended() {
        let (url, seen) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let agent = Arc::new(Agent::prepare(&config(&url)).await.unwrap());
        collect(agent.start_turn("first".into(), false)).await;
        let second = collect(agent.start_turn("a reply".into(), false)).await;
        assert_eq!(second[0], TurnEvent::Started { run_id: "run_abc123".into(), new_conversation: false });
        assert!(agent.status()["conversation"]["active"].as_bool().unwrap());

        assert!(agent.end_conversation());
        collect(agent.start_turn("fresh".into(), false)).await;
        collect(agent.start_turn("forced fresh".into(), true)).await;

        let runs = seen.runs.lock().unwrap();
        let ids: Vec<&str> = runs.iter().map(|r| r["session_id"].as_str().unwrap()).collect();
        assert_eq!(ids[0], ids[1], "a reply stays in the conversation");
        assert_ne!(ids[1], ids[2], "ending it starts a new one");
        assert_ne!(ids[2], ids[3], "asking for a new one starts a new one");
        // Every turn gets its own key, so retries are safe and turns never collide.
        let keys = seen.idempotency_keys.lock().unwrap();
        assert_eq!(keys.len(), 4);
        assert!(keys.iter().all(|k| keys.iter().filter(|o| *o == k).count() == 1));
    }

    #[tokio::test]
    async fn approvals_and_stops_reach_the_agent_and_never_widen() {
        let (url, seen) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let agent = Agent::prepare(&config(&url)).await.unwrap();
        agent.answer_approval("run_abc123", Some("p1"), Some(3), true).await.unwrap();
        agent.answer_approval("run_abc123", Some("p2"), None, false).await.unwrap();
        agent.stop("run_abc123").await.unwrap();
        assert!(matches!(agent.stop("../x").await, Err(ControlError::Invalid(_))));
        let controls = seen.controls.lock().unwrap();
        assert_eq!(
            *controls,
            vec![
                ("approval".to_string(), json!({"request_id": "p1", "execution_generation": 3, "choice": "once"})),
                ("approval".to_string(), json!({"request_id": "p2", "choice": "deny"})),
                ("stop".to_string(), json!({})),
            ]
        );
    }

    #[tokio::test]
    async fn an_unreachable_agent_ends_the_turn_with_a_reason() {
        let agent = Arc::new(Agent::prepare(&config("http://127.0.0.1:9")).await.unwrap());
        let events = collect(agent.start_turn("hello".into(), false)).await;
        let [TurnEvent::Done { status, error: Some(error), .. }] = events.as_slice() else {
            panic!("one Done expected, got {events:?}")
        };
        assert_eq!(status, "failed");
        assert!(error.contains("could not be reached"), "{error}");
    }
    fn hosted(url: &str) -> AgentConfig {
        AgentConfig { kind: "voxagent".into(), name: "Vox".into(), ..config(url) }
    }

    fn journal() -> Vec<LocalTarget> {
        vec![LocalTarget { name: "journal".into(), description: "Adds a line to my journal".into() }]
    }

    #[tokio::test]
    async fn a_hosted_agent_is_offered_the_devices_targets_and_asks_to_use_one() {
        let (url, seen) = testing::fake_voxagent(testing::LOCAL_ACTION).await;
        let agent = Arc::new(Agent::prepare(&hosted(&url)).await.unwrap());
        let check = agent.check().await;
        assert!(check.problem.is_none() && check.local_actions, "{check:?}");
        assert_eq!(check.platform.as_deref(), Some("voxagent"));
        assert!(check.warning.unwrap().contains("developer mode"));

        let rx = agent.start_turn_offering(
            "Add to my journal that I called the plumber".into(),
            false,
            Deliver::Speak,
            FieldAccess::default(),
            None,
            journal(),
        );
        let events = collect(rx).await;
        assert!(events.contains(&TurnEvent::LocalAction {
            request_id: "la_1".into(),
            target: "journal".into(),
            text: "Called the plumber".into()
        }));
        assert!(events.contains(&TurnEvent::Usage { remaining: json!({"turns": 9, "searches": 297, "fetches": 0}) }));
        assert_eq!(events.last(), Some(&TurnEvent::done("completed", "Added.", None)));
        assert_eq!(
            seen.runs.lock().unwrap()[0]["local_targets"],
            json!([{"name": "journal", "description": "Adds a line to my journal"}])
        );

        agent.send_tool_result("run_abc123", "la_1", true, "appended").await.unwrap();
        assert_eq!(
            seen.controls.lock().unwrap().last().unwrap(),
            &("tool_result".to_string(), json!({"request_id": "la_1", "ok": true, "output": "appended"}))
        );
    }

    fn many_targets(n: usize) -> Vec<LocalTarget> {
        (0..n).map(|i| LocalTarget { name: format!("t{i}"), description: String::new() }).collect()
    }

    /// How many targets each run was sent with, over two turns with `n`.
    async fn targets_sent(says: Option<usize>, takes: usize, n: usize) -> Vec<usize> {
        let (url, seen) = testing::fake_voxagent_taking(says, takes).await;
        let agent = Arc::new(Agent::prepare(&hosted(&url)).await.unwrap());
        for _ in 0..2 {
            let access = FieldAccess::default();
            let rx = agent.start_turn_offering("hi".into(), false, Deliver::Speak, access, None, many_targets(n));
            let events = collect(rx).await;
            assert!(
                matches!(events.last(), Some(TurnEvent::Done { status, .. }) if status == "completed"),
                "{events:?}"
            );
        }
        let runs = seen.runs.lock().unwrap();
        runs.iter().map(|r| r["local_targets"].as_array().unwrap().len()).collect()
    }

    #[tokio::test]
    async fn a_long_list_goes_whole_only_to_an_agent_that_takes_it() {
        assert_eq!(targets_sent(Some(512), 512, 300).await, [300, 300]);
        assert_eq!(targets_sent(Some(512), 512, 600).await, [512, 512]);
        // An agent from before `local_targets_max` refuses more than 32.
        assert_eq!(targets_sent(None, 32, 300).await, [32, 32]);
        // Went back to an older version since it said so: asked again, once.
        assert_eq!(targets_sent(Some(512), 32, 300).await, [300, 32, 32]);
    }

    #[tokio::test]
    async fn a_hosted_agent_gets_the_clock_as_fields_and_a_server_passes_its_clients_on() {
        let (url, seen) = testing::fake_voxagent(testing::SIMPLE_REPLY).await;
        let agent = Arc::new(Agent::prepare(&hosted(&url)).await.unwrap());
        collect(agent.start_turn("what time is it?".into(), false)).await;
        let chicago = Clock { time_zone: Some("America/Chicago".into()), utc_offset_minutes: Some(-360) };
        let rx = agent.start_turn_at(
            "and now?".into(),
            false,
            Deliver::Speak,
            FieldAccess::default(),
            None,
            Vec::new(),
            chicago,
        );
        collect(rx).await;
        collect(agent.start_turn_at(
            "old client".into(),
            false,
            Deliver::Speak,
            FieldAccess::default(),
            None,
            Vec::new(),
            Clock::default(),
        ))
        .await;
        let runs = seen.runs.lock().unwrap();
        // This machine's zone by default; the instructions stay the same every turn.
        assert_eq!(runs[0]["utc_offset_minutes"], json!(Clock::local().utc_offset_minutes));
        assert!(!runs[0]["instructions"].as_str().unwrap().contains("local date and time"));
        assert_eq!(runs[1]["time_zone"], "America/Chicago");
        assert_eq!(runs[1]["utc_offset_minutes"], -360);
        assert!(runs[2].get("utc_offset_minutes").is_none() && runs[2].get("time_zone").is_none());
    }

    #[tokio::test]
    async fn a_hosted_agents_reminders_and_timers_are_fetched() {
        let (url, _) = testing::fake_voxagent(testing::SIMPLE_REPLY).await;
        let agent = Arc::new(Agent::prepare(&hosted(&url)).await.unwrap());
        let reminders = agent.reminders().await.unwrap();
        assert_eq!(
            reminders.iter().map(|r| (r.id.as_str(), r.timer)).collect::<Vec<_>>(),
            [("t1", false), ("t2", true)]
        );
        // Hermes sets none.
        let (url, _) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let hermes = Arc::new(Agent::prepare(&config(&url)).await.unwrap());
        assert!(hermes.reminders().await.unwrap_err().contains("only the hosted VoxCtrl agent"));
    }

    #[tokio::test]
    async fn hermes_is_never_told_of_the_devices_targets() {
        let (url, seen) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let agent = Arc::new(Agent::prepare(&config(&url)).await.unwrap());
        let rx = agent.start_turn_offering("hi".into(), false, Deliver::Speak, FieldAccess::default(), None, journal());
        collect(rx).await;
        assert!(seen.runs.lock().unwrap()[0].get("local_targets").is_none());
        assert!(agent.usage().await.is_err());
    }

    #[tokio::test]
    async fn a_hosted_agent_shows_its_usage_and_says_why_it_refuses_a_turn() {
        let (url, _) = testing::fake_voxagent(testing::SIMPLE_REPLY).await;
        let agent = Arc::new(Agent::prepare(&hosted(&url)).await.unwrap());
        let usage = agent.usage().await.unwrap();
        assert_eq!(usage.plan.as_deref(), Some("basic"));
        assert_eq!(usage.turns.unwrap().remaining, Some(10));

        let events = collect(agent.start_turn(testing::OVER_LIMIT.into(), false)).await;
        let [TurnEvent::Done { status, error: Some(error), .. }] = events.as_slice() else {
            panic!("one Done expected, got {events:?}")
        };
        assert_eq!(status, "failed");
        assert_eq!(error, testing::OVER_LIMIT_MESSAGE);
    }
    #[tokio::test]
    async fn a_hosted_agent_keeps_the_users_soul_and_hermes_has_none_here() {
        let (url, seen) = testing::fake_voxagent(testing::SIMPLE_REPLY).await;
        let agent = Agent::prepare(&hosted(&url)).await.unwrap();
        let soul = agent.soul().await.unwrap();
        assert!(soul.is_default);
        assert_eq!(soul.text, testing::DEFAULT_SOUL);
        let saved = agent.save_soul("Talk like a ship's captain.", soul.max_chars).await.unwrap();
        assert!(!saved.is_default);
        assert_eq!(seen.soul.lock().unwrap().as_deref(), Some("Talk like a ship's captain."));
        assert_eq!(agent.soul().await.unwrap().text, "Talk like a ship's captain.");
        // Too long never leaves the computer.
        assert!(agent.save_soul(&"x".repeat(41), 40).await.unwrap_err().contains("41 characters"));
        assert_eq!(seen.soul.lock().unwrap().as_deref(), Some("Talk like a ship's captain."));
        // Blank goes back to the default.
        assert!(agent.save_soul("  ", 4000).await.unwrap().is_default);

        let (url, _) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let hermes = Agent::prepare(&config(&url)).await.unwrap();
        assert!(hermes.soul().await.unwrap_err().contains("only the hosted VoxCtrl agent"));
    }

    #[tokio::test]
    async fn a_hosted_agent_keeps_the_users_memory_file_and_hermes_has_none_here() {
        let (url, seen) = testing::fake_voxagent(testing::SIMPLE_REPLY).await;
        let agent = Agent::prepare(&hosted(&url)).await.unwrap();
        let m = agent.memory().await.unwrap();
        assert_eq!((m.text.as_str(), m.max_chars), ("", 6000));
        let text = "# Memory\n\n## Places\n- Home: Huntsville, Alabama";
        let saved = agent.save_memory(text, m.max_chars).await.unwrap();
        assert_eq!(saved.text, text);
        assert!(saved.updated_at.is_some());
        assert_eq!(seen.memory.lock().unwrap().as_str(), text);
        // Too long never leaves the computer.
        assert!(agent.save_memory(&"x".repeat(41), 40).await.unwrap_err().contains("41 characters"));
        assert_eq!(seen.memory.lock().unwrap().as_str(), text);

        let (url, _) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let hermes = Agent::prepare(&config(&url)).await.unwrap();
        assert!(hermes.memory().await.unwrap_err().contains("only the hosted VoxCtrl agent"));
    }

    #[tokio::test]
    async fn a_hosted_agent_exports_everything_and_imports_it_back() {
        let (url, seen) = testing::fake_voxagent(testing::SIMPLE_REPLY).await;
        let agent = Agent::prepare(&hosted(&url)).await.unwrap();
        agent.save_soul("Talk like a ship's captain.", 4000).await.unwrap();
        let md = "---\nname: standup\ndescription: Morning summary\n---\nSay my open tasks.\n";
        agent.save_skill(None, md, None).await.unwrap();

        let export = agent.export_all().await.unwrap();
        assert_eq!(export["format"], "voxagent-export-v2");
        assert_eq!(export["soul"], "Talk like a ship's captain.");
        assert_eq!(export["skills"][0]["skill_md"], md);
        assert_eq!(export["conversations"].as_array().unwrap().len(), 1);

        // The file goes back without its conversations; the report is read.
        let report = agent.import_all(&serde_json::to_string_pretty(&export).unwrap()).await.unwrap();
        assert!(report.soul);
        assert_eq!(report.skills_added, 1);
        assert_eq!(report.skipped.len(), 1);
        let sent = seen.imports.lock().unwrap()[0].clone();
        assert!(sent.get("conversations").is_none());
        assert_eq!(sent["skills"][0]["skill_md"], md);
        // Something that is not an export never leaves the computer.
        assert!(agent.import_all("{\"hello\": 1}").await.unwrap_err().contains("not an agent export"));
        assert_eq!(seen.imports.lock().unwrap().len(), 1);

        let (url, _) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let hermes = Agent::prepare(&config(&url)).await.unwrap();
        assert!(hermes.export_all().await.unwrap_err().contains("only the hosted VoxCtrl agent"));
        assert!(hermes.import_all("{}").await.unwrap_err().contains("only the hosted VoxCtrl agent"));
    }

    #[tokio::test]
    async fn a_ready_made_skill_is_added_once() {
        let (url, _) = testing::fake_voxagent(testing::SIMPLE_REPLY).await;
        let agent = Agent::prepare(&hosted(&url)).await.unwrap();
        // The one with a slug that is not one is left out.
        let gallery = agent.gallery().await.unwrap();
        assert_eq!(gallery.iter().map(|g| g.slug.as_str()).collect::<Vec<_>>(), ["trip-packer"]);
        let added = agent.add_gallery_skill("trip-packer").await.unwrap();
        assert_eq!(added.gallery_slug.as_deref(), Some("trip-packer"));
        assert_eq!(agent.skills().await.unwrap().skills, vec![added]);
        assert!(agent.add_gallery_skill("trip-packer").await.unwrap_err().contains("already have"));
        assert!(agent.add_gallery_skill("../me").await.is_err());
        let (url, _) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        assert!(Agent::prepare(&config(&url)).await.unwrap().gallery().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_hosted_agent_lists_and_saves_the_users_skills() {
        let (url, seen) = testing::fake_voxagent(testing::SIMPLE_REPLY).await;
        let agent = Agent::prepare(&hosted(&url)).await.unwrap();
        let list = agent.skills().await.unwrap();
        assert!(list.skills.is_empty());
        assert_eq!(list.limit, Some(20));

        let md = "---\nname: standup\ndescription: Morning summary\n---\nSay my open tasks as three bullets.\n";
        let made = agent.save_skill(None, md, None).await.unwrap();
        assert_eq!(made.name, "standup");
        assert_eq!(made.version, 1);
        let list = agent.skills().await.unwrap();
        assert_eq!(list.skills, vec![made.clone()]);

        let text = agent.skill(&made.id).await.unwrap();
        assert_eq!(text.skill_md, md);
        let edited = md.replace("three bullets", "two bullets");
        let saved = agent.save_skill(Some(&made.id), &edited, Some(text.skill.version)).await.unwrap();
        assert_eq!(saved.version, 2);
        assert_eq!(seen.skills.lock().unwrap()[0].1, edited);
        // Saving over a version changed elsewhere is refused, with the agent's words.
        let stale = agent.save_skill(Some(&made.id), md, Some(1)).await.unwrap_err();
        assert!(stale.contains("changed since you loaded it"), "{stale}");
        // An empty skill or a made-up id never leaves the computer.
        assert!(agent.save_skill(None, " ", None).await.unwrap_err().contains("empty"));
        assert!(agent.skill("../me/soul").await.unwrap_err().contains("not a skill id"));
        let gone = agent.skill("00000000-0000-4000-8000-000000000099").await.unwrap_err();
        assert!(gone.contains("gone"), "{gone}");

        // Deleted for good; deleting one already gone is fine; a made-up id never leaves.
        agent.delete_skill(&made.id).await.unwrap();
        assert!(seen.skills.lock().unwrap().is_empty());
        agent.delete_skill(&made.id).await.unwrap();
        assert!(agent.delete_skill("../me/soul").await.unwrap_err().contains("not a skill id"));

        let (url, _) = testing::fake_hermes(testing::SIMPLE_REPLY).await;
        let hermes = Agent::prepare(&config(&url)).await.unwrap();
        assert!(hermes.skills().await.unwrap_err().contains("only the hosted VoxCtrl agent"));
    }

    #[cfg(feature = "sealed")]
    fn sealed(url: &str, keys: &std::path::Path) -> AgentConfig {
        AgentConfig { allow_test_attestation: true, key_dir: Some(keys.to_path_buf()), ..hosted(url) }
    }

    #[cfg(feature = "sealed")]
    #[tokio::test]
    async fn a_production_hosted_agent_is_used_only_through_a_sealed_session() {
        let (url, seen) = testing::fake_sealed_voxagent(testing::LOCAL_ACTION).await;
        let keys = tempfile::tempdir().unwrap();
        let agent = Arc::new(Agent::prepare(&sealed(&url, keys.path())).await.unwrap());
        let check = agent.check().await;
        assert!(check.problem.is_none() && check.sealed && check.local_actions, "{check:?}");
        assert!(check.warning.unwrap().contains("test quote"));
        // The account's first device made the data key and keeps it wrapped to itself.
        {
            let stored = seen.wrapped_keys.lock().unwrap();
            assert_eq!(stored.len(), 1);
            assert!(stored[0].0.starts_with("device:") && stored[0].1 == 1);
        }
        assert_eq!(*seen.sessions.lock().unwrap(), vec![0, 1], "a probe without the key, then one with it");

        let rx = agent.start_turn_offering(
            "Add to my journal that I called the plumber".into(),
            false,
            Deliver::Speak,
            FieldAccess::default(),
            None,
            journal(),
        );
        let events = collect(rx).await;
        assert!(events.iter().any(|e| matches!(e, TurnEvent::LocalAction { target, .. } if target == "journal")));
        assert_eq!(events.last(), Some(&TurnEvent::done("completed", "Added.", None)));
        assert_eq!(seen.runs.lock().unwrap()[0]["local_targets"][0]["name"], "journal");
        agent.send_tool_result("run_abc123", "la_1", true, "appended").await.unwrap();
        assert_eq!(seen.controls.lock().unwrap().last().unwrap().0, "tool_result");
        assert_eq!(agent.usage().await.unwrap().plan.as_deref(), Some("basic"));

        // The same computer later unwraps the same key; nothing new is stored.
        let again = Agent::prepare(&sealed(&url, keys.path())).await.unwrap();
        assert!(again.check().await.problem.is_none());
        assert_eq!(seen.wrapped_keys.lock().unwrap().len(), 1);

        // Another computer has no copy of the key: it asks to be approved and shows its code.
        let elsewhere = tempfile::tempdir().unwrap();
        let other = Agent::prepare(&sealed(&url, elsewhere.path())).await.unwrap();
        let problem = other.check().await.problem.unwrap();
        let code = other.this_device_code().unwrap();
        assert!(problem.contains("approval") && problem.contains(&code), "{problem}");
        assert_eq!(seen.pending_devices.lock().unwrap().len(), 1, "only its public key was posted");
        assert_eq!(agent.device_keys().await.unwrap(), DeviceKeys { has_recovery: false, devices: 1, waiting: 1 });
        // A wrong code approves nothing; the right one (typed loosely) does.
        let wrong = if code.starts_with('0') { "1111-1111-1111" } else { "0000-0000-0000" };
        assert!(agent.approve_device(wrong).await.unwrap_err().contains("No device"));
        agent.approve_device(&code.to_lowercase().replace('-', " ")).await.unwrap();
        assert!(seen.pending_devices.lock().unwrap().is_empty());
        let other = Agent::prepare(&sealed(&url, elsewhere.path())).await.unwrap();
        assert!(other.check().await.problem.is_none());

        // A recovery code lets a third computer in without another device.
        let recovery = agent.new_recovery_code().await.unwrap();
        assert_eq!(recovery.len(), 26 + 6);
        assert!(agent.device_keys().await.unwrap().has_recovery);
        let third_dir = tempfile::tempdir().unwrap();
        let third = Agent::prepare(&sealed(&url, third_dir.path())).await.unwrap();
        assert!(third.check().await.problem.is_some());
        let mut typo = recovery.clone();
        typo.replace_range(0..1, if typo.starts_with('Z') { "Y" } else { "Z" });
        assert!(third.use_recovery_code(&typo).await.unwrap_err().contains("does not open"));
        assert!(third.use_recovery_code("hello").await.unwrap_err().contains("not a recovery code"));
        third.use_recovery_code(&recovery).await.unwrap();
        assert!(third.check().await.problem.is_none());
        assert_eq!(agent.device_keys().await.unwrap().devices, 3);
    }

    #[cfg(feature = "sealed")]
    #[tokio::test]
    async fn nothing_is_sent_to_a_sealed_agent_whose_attestation_cannot_be_checked() {
        let (url, seen) = testing::fake_sealed_voxagent(testing::SIMPLE_REPLY).await;
        let keys = tempfile::tempdir().unwrap();
        let strict = AgentConfig { allow_test_attestation: false, ..sealed(&url, keys.path()) };
        let agent = Arc::new(Agent::prepare(&strict).await.unwrap());
        assert!(agent.check().await.problem.unwrap().contains("attestation"));
        let events = collect(agent.start_turn("hello".into(), false)).await;
        let [TurnEvent::Done { status, error: Some(error), .. }] = events.as_slice() else {
            panic!("one Done expected, got {events:?}")
        };
        assert_eq!(status, "failed");
        assert!(error.contains("attestation"), "{error}");
        assert!(seen.sessions.lock().unwrap().is_empty() && seen.runs.lock().unwrap().is_empty());

        let wrong = AgentConfig { api_key: "nope".into(), ..sealed(&url, keys.path()) };
        let agent = Agent::prepare(&wrong).await.unwrap();
        assert!(agent.check().await.problem.unwrap().contains("did not accept the key"));
    }
}
