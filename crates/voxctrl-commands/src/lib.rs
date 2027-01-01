//! What a dictation asks for: the wake phrase ("Hey Carl", "Vox Control"),
//! commands for the AI agent ("Hey Carl, new conversation …", "Hey Vox, tell
//! Hermes …"), requests for the text field ("type that"), output-target
//! commands ("Hey Carl, notes, buy milk") and a yes or no to an approval.
//!
//! This is the one copy of these rules. The desktop app uses it through
//! `voxctrl-routing`; VoxCtrl Keys builds it for Android behind a small JNI
//! wrapper (`native/voxcommands` in the voxctrl-keys repository, pinned to a
//! commit of this repository). A change here reaches the phone when Keys moves
//! its pin, so a phrase that works on one works on the other. See
//! docs/voice-commands.md.
//!
//! Pure functions over text, with no dependencies, so the crate builds for
//! any target.

mod agent;
mod field;
mod prompt;
mod scratch;
mod segment_end;
mod target;
mod text;
mod wake;

pub use agent::{parse_agent_command, parse_conversation_turn, parse_plain_target_command, parse_yes_no, AgentCommand};
pub use field::{is_selection_edit, parse_field_command, parse_field_command_after_wake_word, FieldCommand};
pub use prompt::{identity_instructions, recognition_opening};
pub use scratch::is_scratch_that;
pub use segment_end::{end_part, finished_before_end, join_parts, EndPhrases, PartEnd, DEFAULT_END_PHRASE};
pub use target::{
    closest_target, match_target, match_target_exactly, parse_target_command, TargetCommand, TargetName, TargetWords,
};
pub use text::{fold_case, levenshtein_distance};
pub use wake::{after_any_name, after_wake_word, WakeWords, Woken, DEFAULT_NAME, LEGACY_DEFAULT_NAME};
