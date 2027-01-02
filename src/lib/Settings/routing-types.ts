export interface TargetProcessingConfig {
  remove_fillers?: boolean;
  spoken_punctuation?: boolean;
  auto_format_lists?: boolean;
  code_mode?: boolean;
}

export type SystemAction =
  | "mute"
  | "volume_up"
  | "volume_down"
  | "set_volume"
  | "play_pause"
  | "next_track"
  | "previous_track"
  | "lock_screen"
  | "screenshot";

export const SYSTEM_ACTIONS: { value: SystemAction; label: string }[] = [
  { value: "mute", label: "Mute or unmute the sound" },
  { value: "volume_up", label: "Volume up" },
  { value: "volume_down", label: "Volume down" },
  { value: "set_volume", label: "Set the volume (say 0 to 100)" },
  { value: "play_pause", label: "Play or pause" },
  { value: "next_track", label: "Next track" },
  { value: "previous_track", label: "Previous track" },
  { value: "lock_screen", label: "Lock the screen" },
  { value: "screenshot", label: "Take a screenshot" },
];

export type Question =
  | "time"
  | "date"
  | "week_number"
  | "battery"
  | "disk_space"
  | "memory"
  | "uptime"
  | "ip_address"
  | "selection"
  | "commands";

/** What an Answer command can be asked; `answer` completes "Says …". */
export const QUESTIONS: { value: Question; label: string; answer: string }[] = [
  { value: "time", label: "What time it is", answer: "the time" },
  { value: "date", label: "What day it is", answer: "today's date" },
  { value: "week_number", label: "The week number", answer: "the week number" },
  { value: "battery", label: "How full the battery is", answer: "how full the battery is" },
  { value: "disk_space", label: "How much disk space is left", answer: "how much disk space is left" },
  { value: "memory", label: "How much memory is in use", answer: "how much memory is in use" },
  { value: "uptime", label: "How long the computer has been on", answer: "how long the computer has been on" },
  { value: "ip_address", label: "This computer's network address", answer: "this computer's network address" },
  { value: "selection", label: "Read the selected text", answer: "the text you selected" },
  { value: "commands", label: "What can I say? (opens the list)", answer: "what you can say" },
];

/** One command a routine runs, and what to say to it. */
export interface RoutineStep {
  target: string;
  text?: string;
}

/** Whether a command can be part of a routine (crates/voxctrl-routing/src/router.rs). */
export const canBeStep = (t: OutputTarget) => t.delivery !== "routine" && t.delivery !== "command";

export interface OutputTarget {
  id: string;
  label: string;
  /** Other phrases that name this command, besides its label and id. */
  also_say?: string[];
  /** Whether words are needed after the name. Missing means "required". */
  words?: "required" | "optional" | "none";
  delivery: string;
  command?: string;
  /** A web address (may hold {text}), folder or file. */
  open?: string;
  /** Shortcuts such as "ctrl+shift+t", separated by spaces. */
  keys?: string;
  system_action?: SystemAction;
  question?: Question;
  /** "both" (say and show), "speak" or "show". */
  answer_mode?: string;
  steps?: RoutineStep[];
  pipe_path?: string;
  socket_host?: string;
  socket_port?: number;
  socket_unix?: string;
  file_path?: string;
  file_prefix: string;
  file_timestamp: boolean;
  file_timestamp_format: string;
  file_mode?: string;
  dbus_signal?: string;
  http_url?: string;
  http_method: string;
  http_headers?: Record<string, string>;
  http_json_template?: Record<string, any>;
  webhook_url?: string;
  webhook_secret?: string;
  webhook_json_template?: Record<string, any>;
  mcp_path?: string;
  mcp_tool?: string;
  mcp_args?: Record<string, any>;
  /** "openai" (Hermes or any OpenAI-compatible server) or "voxai" (the Vox AI Agent). */
  chat_provider?: string;
  chat_url?: string;
  chat_model?: string;
  chat_api_key?: string;
  chat_system_prompt?: string;
  chat_max_history: number;
  chat_timeout_secs: number;
  chat_reply_mode: string;
  chat_reset_phrase?: string;
  strip_newlines: boolean;
  skip_history: boolean;
  processing?: TargetProcessingConfig;
  response_pipe?: string;
}

export interface HotkeyBinding {
  id: string;
  keys: string[];
  gesture: string;
  target_id: string;
  target_ids?: string[];
  tap_ms: number;
  hold_threshold_ms: number;
  label: string;
  disabled: boolean;
  openai_enabled?: boolean;
  openai_model?: string;
  openai_mode?: string;
  openai_prompt?: string;
  openai_system_prompt?: string;
  s1_mini_enabled?: boolean;
}

/** A fresh Output Command with the editor's defaults, under a random id. */
export function newOutputTarget(): OutputTarget {
  return {
    id: "new_target_" + Math.random().toString(36).substring(2, 6),
    label: "New Target",
    delivery: "inject",
    file_prefix: "- ",
    file_timestamp: true,
    file_timestamp_format: "%Y-%m-%dT%H:%M:%SZ",
    file_mode: "append",
    http_method: "POST",
    http_json_template: { text: "{text}" },
    webhook_json_template: { text: "{text}" },
    mcp_tool: "speak_text",
    mcp_args: { text: "{text}" },
    chat_provider: "openai",
    chat_max_history: 20,
    chat_timeout_secs: 120,
    chat_reply_mode: "speak",
    strip_newlines: false,
    skip_history: false,
    processing: {},
  };
}
