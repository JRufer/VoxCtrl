pub mod answers;
mod exec_line;
pub mod loader;
pub mod models;
pub mod router;
pub mod system_control;
pub mod targets;
pub mod timestamp;

// What a dictation asks for: one set of rules, shared with VoxCtrl Keys.
pub use loader::{config_dir, load_bindings, load_targets, save_bindings, save_targets};
pub use models::{
    targets_display_label, DeliveryResult, DeliveryType, GestureType, HotkeyBinding, OutputTarget, RoutineStep,
    SpokenWords, TargetProcessingConfig, TestResult, DEFAULT_TARGET_LABEL, NOTES_BINDING_ID, TTS_STOP_BINDING_ID,
};
pub use router::OutputTargetRouter;
pub use targets::{
    build_target, chat_history, parse_voice_command, reset_chat_history, set_wake_words, target_names, wake_words,
    ChatMessage, CommandTarget, DeliveryTarget, VoiceCommandParseResult,
};
pub use timestamp::{
    default_file_timestamp_format, render_timestamp, validate_timestamp_format, DEFAULT_TIMESTAMP_FORMAT,
};
pub use voxctrl_commands::{
    after_wake_word, identity_instructions, is_selection_edit, match_target_exactly, parse_agent_command,
    parse_conversation_turn, parse_field_command, parse_field_command_after_wake_word, parse_plain_target_command,
    parse_yes_no, recognition_opening, AgentCommand, FieldCommand, WakeWords,
};

#[cfg(test)]
mod library_check;
#[cfg(test)]
mod tests;
