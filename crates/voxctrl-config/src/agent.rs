//! Voice conversations with an AI agent ("Hey Carl, …", or "Hey Vox, …" when
//! it has no name).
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
    /// The agent's name: what you say to wake it ("Hey Carl") and what it is
    /// told it is called. Empty = no name, so "Vox" ("Hey Vox"). With
    /// `on_server` the server's own name for its agent replaces it once the
    /// server has been asked; in hosted mode it is the account's.
    pub name: String,
    /// Other ways the speech engine writes the name ("Karl" for Carl), each
    /// recognised as the name in "Hey Carl".
    pub also_heard_as: Vec<String>,
    /// Set once a saved name has been checked for the old default "Hermes",
    /// which is cleared (so the name falls back to "Vox"). Not a setting.
    pub legacy_name_checked: bool,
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
    /// Talk straight to the agent: every dictation goes to it without "Hey
    /// Carl", as if the reply window never closed. "Write …" still types the
    /// rest at the cursor, and "Hey Carl, notes, …" still reaches a target.
    pub direct: bool,
    /// Read replies aloud with the text-to-speech engine.
    pub speak_replies: bool,
    /// Keep the reply on the overlay until the next dictation instead of
    /// fading it when the reply window closes.
    pub keep_card_pinned: bool,
    /// Ids of this computer's output targets a hosted agent may ask to send
    /// text to (local actions), each only after you say yes. The agent is
    /// told their ids and labels, never what they run. Empty = none.
    pub local_targets: Vec<String>,
    /// Remote agent commands: while signed in to a VoxCtrl account, let the
    /// account's phone (VoxCtrl Keys) have its agent use `local_targets` on
    /// this computer, as if asked here. Off by default.
    pub remote_commands: bool,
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
            name: String::new(),
            also_heard_as: Vec::new(),
            legacy_name_checked: false,
            url: "http://127.0.0.1:8642".into(),
            api_key: None,
            instructions: String::new(),
            timeout_secs: 300,
            idle_minutes: 30,
            reply_window_secs: 15,
            direct: false,
            speak_replies: true,
            keep_card_pinned: false,
            local_targets: Vec::new(),
            remote_commands: false,
            allow_test_attestation: false,
        }
    }
}
