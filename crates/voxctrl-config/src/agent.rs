//! Voice conversations with an AI agent ("Hey Vox, send this to Hermes").
//! See docs/agents.md.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    /// Off by default: nothing is sent to an agent until this is turned on.
    pub enabled: bool,
    /// Run turns through the VoxCtrl server set under `engine.remote_openai`,
    /// which holds the agent's address and key and shares one conversation
    /// with your other devices. Off = this app talks to the agent itself,
    /// using `url` and `api_key` below.
    pub on_server: bool,
    /// Which agent's API (direct connection only): `hermes`, or `voxagent`
    /// for the hosted VoxCtrl agent. With `on_server` the server's setting
    /// decides.
    pub kind: String,
    /// The name you say and see. With `on_server` the server's own name for
    /// its agent replaces it once the server has been asked.
    pub name: String,
    /// The agent's API address, without `/v1` (direct connection only).
    pub url: String,
    /// The agent's key — Hermes's `API_SERVER_KEY` (direct connection only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Added to the agent's own prompt on every turn (direct connection
    /// only). Empty = ask for short, plain, speakable answers.
    pub instructions: String,
    /// Longest one turn may run, in seconds (direct connection only).
    pub timeout_secs: u64,
    /// Minutes without a turn after which the next one starts a new
    /// conversation (direct connection only; a server has its own setting).
    pub idle_minutes: u64,
    /// Seconds after a reply during which your next dictation goes back to
    /// the agent without a trigger phrase. 0 turns the reply window off.
    pub reply_window_secs: u32,
    /// Read replies aloud with the text-to-speech engine.
    pub speak_replies: bool,
    /// Keep the reply on the overlay until the next dictation instead of
    /// fading it when the reply window closes.
    pub keep_card_pinned: bool,
    /// Ids of this computer's output targets a hosted agent may ask to send
    /// text to (local actions), each only after you say yes. The agent is
    /// told their ids and labels, never what they run. Empty = none.
    pub local_targets: Vec<String>,
    /// Accept a hosted agent's development test attestation, which proves
    /// nothing about what the service runs (direct connection only). Off, a
    /// hosted agent that needs sealed sessions is refused until VoxCtrl can
    /// check real attestation. For development servers only.
    pub allow_test_attestation: bool,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            on_server: true,
            kind: "hermes".into(),
            name: "Hermes".into(),
            url: "http://127.0.0.1:8642".into(),
            api_key: None,
            instructions: String::new(),
            timeout_secs: 300,
            idle_minutes: 30,
            reply_window_secs: 15,
            speak_replies: true,
            keep_card_pinned: false,
            local_targets: Vec::new(),
            allow_test_attestation: false,
        }
    }
}
