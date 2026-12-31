//! Text post-processing features.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeaturesConfig {
    pub remove_fillers: bool,
    pub custom_vocabulary: Vec<String>,
    /// Keep `custom_vocabulary` the same on the user's devices, through their
    /// account (docs/synced-words.md).
    #[serde(default)]
    pub sync_vocabulary: bool,
    pub spoken_punctuation: bool,
    pub auto_format_lists: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_notification: Option<bool>,
    /// Map of trigger → expansion, e.g. {"addr" → "123 Main St"}
    pub snippets: std::collections::HashMap<String, String>,
    /// Snippets also expand when their trigger is said without "insert"
    /// before it, as all of them did before 1.0.72. Not set in a config from
    /// then: on for someone who had snippets, off for everyone else
    /// (`migrate_snippets_without_insert`).
    #[serde(default)]
    pub snippets_without_insert: Option<bool>,
    /// Transcribe the opening seconds of a recording while it is still going,
    /// so a spoken voice command shows its overlay and starts loading the TTS
    /// model before the user releases the hotkey. Costs some extra
    /// transcription work at the start of each recording.
    #[serde(default = "default_early_command_detection")]
    pub early_command_detection: bool,
    /// Deliver dictated text to the focused app as a single paste (Ctrl+V)
    /// rather than typing it key by key. The previous clipboard contents are
    /// put back afterwards. Falls back to typing if a paste cannot be sent.
    #[serde(default = "default_paste_instead_of_typing")]
    pub paste_instead_of_typing: bool,
    /// The paste shortcut: `"auto"` (Ctrl+V, or what the focused window needs:
    /// Ctrl+Shift+V in terminals, Shift+Insert in Windows consoles),
    /// `"ctrl+v"`, `"ctrl+shift+v"` or `"shift+insert"`. Forcing one is for
    /// windows auto-detection cannot see into, such as a native Wayland
    /// terminal on GNOME.
    #[serde(default = "default_paste_shortcut")]
    pub paste_shortcut: String,
    /// Hands-free mode (Settings → Text Delivery, "Keep listening after \"send\""):
    /// during a toggle or double-tap recording, saying "send" on its own
    /// after a finished thought delivers what was said so far and keeps
    /// listening. Hold gestures are never hands-free. See
    /// docs/voice-commands.md "Hands-free mode".
    #[serde(default)]
    pub hands_free: bool,
    /// The words that end a hands-free part. Each is one or two words that
    /// pass `voxctrl_commands::EndPhrases::check`; invalid ones are ignored.
    #[serde(default = "default_hands_free_phrases")]
    pub hands_free_phrases: Vec<String>,
    /// A hands-free recording stops after this many seconds without speech.
    #[serde(default = "default_hands_free_idle_secs")]
    pub hands_free_idle_secs: u32,
    /// In a hands-free conversation with the agent, a pause of
    /// `hands_free_pause_ms` ends the turn as "send" would. Off: only "send"
    /// does. See docs/voice-commands.md "Talking with the agent hands-free".
    #[serde(default)]
    pub hands_free_pause_end: bool,
    /// The pause that ends a turn, in milliseconds (500 to 5000).
    #[serde(default = "default_hands_free_pause_ms")]
    pub hands_free_pause_ms: u32,
    /// In a hands-free conversation with the agent, take the agent's voice out
    /// of the microphone with PipeWire's echo canceller, so the person can
    /// talk over a reply to stop it. Without it (off, or PipeWire can't), the
    /// microphone is muted while the reply plays.
    #[serde(default = "default_hands_free_echo_cancel")]
    pub hands_free_echo_cancel: bool,
}

fn default_hands_free_pause_ms() -> u32 {
    1_500
}

fn default_hands_free_echo_cancel() -> bool {
    true
}

fn default_hands_free_phrases() -> Vec<String> {
    vec!["send".into()]
}

fn default_hands_free_idle_secs() -> u32 {
    180
}

fn default_paste_shortcut() -> String {
    "auto".into()
}

fn default_paste_instead_of_typing() -> bool {
    true
}

fn default_early_command_detection() -> bool {
    true
}

impl Default for FeaturesConfig {
    fn default() -> Self {
        Self {
            remove_fillers: true,
            custom_vocabulary: vec!["VoxCtrl".into(), "Hey Vox".into()],
            sync_vocabulary: false,
            spoken_punctuation: true,
            auto_format_lists: true,
            show_notification: None,
            snippets: std::collections::HashMap::new(),
            snippets_without_insert: Some(false),
            early_command_detection: true,
            paste_instead_of_typing: true,
            paste_shortcut: "auto".into(),
            hands_free: false,
            hands_free_phrases: default_hands_free_phrases(),
            hands_free_idle_secs: default_hands_free_idle_secs(),
            hands_free_pause_end: false,
            hands_free_pause_ms: default_hands_free_pause_ms(),
            hands_free_echo_cancel: default_hands_free_echo_cancel(),
        }
    }
}

impl FeaturesConfig {
    /// The pause that ends a hands-free conversation turn, in milliseconds,
    /// kept to 0.5 to 5 s; 0 when only "send" ends one.
    pub fn hands_free_pause(&self) -> u32 {
        if self.hands_free_pause_end {
            self.hands_free_pause_ms.clamp(500, 5_000)
        } else {
            0
        }
    }
}
