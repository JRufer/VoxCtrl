import { get, writable } from "svelte/store";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface AppConfig {
  engine: EngineConfig;
  audio: AudioConfig;
  ui: UiConfig;
  features: FeaturesConfig;
  openai: OpenAiConfig;
  tts: TtsConfig;
  mcp: McpConfig;
  history: HistoryConfig;
  updates: UpdateConfig;
  agent: AgentConfig;
  /** Absent in configs written before 1.0.15; the backend fills in defaults. */
  account?: AccountConfig;
  /** Absent in configs written before 1.0.63. */
  notes?: NotesConfig;
}

/** Recording notes (tray → Notes). */
export interface NotesConfig {
  /** Starts and stops recording; empty for no shortcut. */
  shortcut: string[];
}

/** Signing in to a VoxCtrl account, and hosted mode (Settings → Account). */
export interface AccountConfig {
  /** The account server's address; empty = the hosted agent's address. */
  server: string;
  /** Who is signed in; empty when signed out. */
  username: string;
  /** Dictation, speech and the agent run on the VoxCtrl service. */
  hosted_mode: boolean;
  /** In hosted mode, transcribe on this computer while the service is unreachable. */
  offline_fallback: boolean;
  /** In hosted mode, speak with the engine picked under Text-to-Speech instead of the account's Phonon voice. */
  own_tts_engine: boolean;
  /** In hosted mode, dictate with the engine picked under Engine (e.g. your own VoxCtrl server) instead of the service. */
  own_speech_engine?: boolean;
  /** In hosted mode, the account hands out no speech server: dictation uses the engine under Engine. Set by the app. */
  speech_not_offered?: boolean;
}

/** Voice conversations with an AI agent ("Hey Carl, …"; "Hey Vox, …" with no name). */
export interface AgentConfig {
  enabled: boolean;
  /** Run turns through the VoxCtrl server set under Engine. */
  on_server: boolean;
  /** "hermes", or "voxagent" for the hosted VoxCtrl agent (direct connection only). */
  kind: string;
  /** The agent's name: "Hey <name>" wakes it, and it is told it is called that. Empty = "Vox". */
  name: string;
  /** Other ways the speech engine writes the name, each recognised as the name. */
  also_heard_as: string[];
  /** Internal: the old default name "Hermes" has been cleared. */
  legacy_name_checked: boolean;
  /** The agent's API address (direct connection only). */
  url: string;
  api_key?: string | null;
  instructions: string;
  timeout_secs: number;
  idle_minutes: number;
  /** Seconds after a reply in which the next dictation goes back to the agent. */
  reply_window_secs: number;
  speak_replies: boolean;
  keep_card_pinned: boolean;
  /** Output target ids a hosted agent may ask to use, each after a yes. */
  local_targets: string[];
  /** Signed in: the account's phone may use local_targets on this computer. */
  remote_commands: boolean;
  /** Run skills that have a schedule from this computer, at their times. */
  run_schedules: boolean;
  /** Accept a hosted agent's development test attestation (development servers only). */
  allow_test_attestation: boolean;
}

export interface S1MiniConfig {
  enabled: boolean;
  styling: string;
  /** Offload cleanup to the GPU when this build can; false forces the CPU. */
  gpu: boolean;
  /** Styling per app; the first rule matching the focused app wins. */
  app_styles: AppStyleRule[];
}

/** "Use this cleanup styling when dictating into this app." */
export interface AppStyleRule {
  /** Matched case-insensitively anywhere in the focused app's name. */
  app: string;
  styling: string;
}

export interface EngineConfig {
  backend: "whisper-cpp" | "moonshine" | "parakeet" | "cohere" | "remote-openai";
  whisper_cpp: WhisperCppConfig;
  moonshine: MoonshineConfig;
  parakeet: ParakeetConfig;
  /** Absent in configs written before 1.0.7; the backend fills in defaults. */
  cohere?: CohereConfig;
  remote_openai: RemoteOpenAiConfig;
  s1_mini: S1MiniConfig;
}

export interface RemoteOpenAiConfig {
  endpoint: string;
  api_key: string | null;
  model: string;
  language: string;
  timeout_secs: number;
  /**
   * The on-device engine that transcribes while the server is unreachable.
   * Absent in configs written before 0.9.0, which means "none".
   */
  fallback?: "none" | "whisper-cpp" | "moonshine" | "parakeet" | "cohere";
  /**
   * Send dictation cleanup to this server instead of running S1-mini here.
   * Absent in configs written before 0.9.5, which means off.
   */
  cleanup_on_server?: boolean;
  /**
   * SHA-256 fingerprint of the server's certificate, from its pairing code.
   * When set the connection is encrypted and accepts that certificate only.
   */
  tls_fingerprint?: string | null;
  /**
   * How dictations reach the server: "http" uploads to /v1/audio/transcriptions,
   * "realtime" streams to /v1/realtime over a WebSocket (llama.cpp's llama-server).
   * Absent in older configs, which means "http".
   */
  protocol?: "http" | "realtime";
}

export interface WhisperCppConfig {
  model_dir: string;
  model_size: string;
  device: string;
  threads: number;
  language: string;
}

export interface MoonshineConfig {
  model_size: string;
  language: string;
  /** "auto" = GPU when this build has one, "cpu" = never use the GPU. */
  device: string;
}

export interface ParakeetConfig {
  model_size: string;
  language: string;
  /** "auto" = GPU when this build has one, "cpu" = never use the GPU. */
  device: string;
}

/** Cohere Transcribe 2 / Nano, run by voxctrl-cohere-sidecar. */
export interface CohereConfig {
  /** "nano" | "nano-q8" | "2b" | "2b-q8" */
  model_size: string;
  /** One of the 14 supported languages, or "auto". */
  language: string;
  /** "auto" = GPU when the sidecar has one, "cpu" = never use the GPU. */
  device: string;
  /** "clean" drops fillers and repeats; "verbatim" keeps them. */
  style: string;
}

export interface AudioConfig {
  vad_threshold: number;
  input_device_index: number | null;
  evdev_device: string | null;
  noise_suppression: boolean;
  gain: number;
  dynamic_stream: boolean;
  /** The longest one recording may run, in seconds; 0 for no limit. */
  max_recording_secs: number;
  /** Keep only the user's own voice (needs a recorded voice sample). */
  voice_isolation: boolean;
  /** Run voice isolation on the GPU when this build has one. */
  voice_isolation_gpu: boolean;
}

export interface UiConfig {
  show_overlay: boolean;
  overlay_style: string;
  overlay_position: string;
  overlay_monitor: string;
  auto_show_settings: boolean;
  show_notification: boolean;
  show_command_overlay: boolean;
  command_overlay_duration_secs: number;
  /** Show the words being transcribed, live, in the overlay. */
  show_live_text: boolean;
}

export interface FeaturesConfig {
  remove_fillers: boolean;
  custom_vocabulary: string[];
  sync_vocabulary?: boolean;
  spoken_punctuation: boolean;
  auto_format_lists: boolean;
  snippets: Record<string, string>;
  /** Snippets also expand without "insert" said before them, as they did before 1.0.72. */
  snippets_without_insert?: boolean | null;
  early_command_detection: boolean;
  paste_instead_of_typing: boolean;
  paste_shortcut: string;
  /** Hands-free mode: a lone "send" mid-recording delivers what was said so far. */
  hands_free: boolean;
  /** The end phrases (only "send" is offered for now). */
  hands_free_phrases: string[];
  /** A hands-free recording stops after this many seconds without speech. */
  hands_free_idle_secs: number;
  /** In a hands-free conversation with the agent, a pause ends the turn too. */
  hands_free_pause_end: boolean;
  /** That pause, in milliseconds (500 to 5000). */
  hands_free_pause_ms: number;
  /** In a hands-free conversation, PipeWire echo cancellation, so talking over a reply stops it. */
  hands_free_echo_cancel: boolean;
}

export interface OpenAiConfig {
  enabled: boolean;
  model: string;
  mode: "clean" | "formal" | "casual" | "bullet" | "concise" | "custom";
  custom_prompt: string | null;
  system_prompt: string;
  user_prompt: string;
  endpoint: string;
  api_key: string | null;
  timeout_secs: number;
  /**
   * Send AI processing through the VoxCtrl server set under Engine, which
   * answers with its own language model. `endpoint`, `api_key` and `model`
   * are not used while this is on. Absent in configs written before 0.9.16.
   */
  on_server?: boolean;
}

export interface PocketTtsConfig {
  voice: string;
  prewarm: boolean;
  voice_dir: string;
  gpu: boolean;
}

export type TtsMemoryMode = "always_loaded" | "on_demand";

export interface InflectMicroConfig {
  model_dir: string;
  seed: number;
  noise_scale: number;
  prewarm: boolean;
}

export interface BreezeTts2Config {
  voice_mode?: string;
  cloned_voice?: string;
  voice_dir?: string;
  speaker_prompt: string;
  model_dir: string;
  prewarm: boolean;
  gpu: boolean;
}

export interface VoxCpm2Config {
  voice_mode: string;
  cloned_voice: string;
  voice_dir: string;
  speaker_prompt: string;
  ultimate_cloning: boolean;
  model_dir: string;
  prewarm: boolean;
  gpu: boolean;
}

export interface PhononConfig {
  voice: string;
  model_dir: string;
  threads: number;
  prewarm: boolean;
}

export interface KittenTts2Config {
  /** "preset" (a voice built into the model) or "clone" (a voice-folder clip). */
  voice_mode: "preset" | "clone";
  /** Built-in voice name, case-sensitive, e.g. "Bruno" or "German". */
  voice: string;
  cloned_voice: string;
  voice_dir: string;
  /** audio.cpp sampling preset. */
  preset: "stable" | "expressive";
  model_dir: string;
  prewarm: boolean;
  gpu: boolean;
}

export interface ReverbConfig {
  /** "preset" (a voice built into the model) or "clone" (a voice-folder clip). */
  voice_mode: "preset" | "clone";
  /** Built-in voice id, e.g. "en_female_narrator". */
  voice: string;
  cloned_voice: string;
  voice_dir: string;
  /** "en", "de", "fr", "es", "it", "pl" or "pt"; "" = the preset's own language. */
  language: string;
  model_dir: string;
  prewarm: boolean;
  gpu: boolean;
}

export interface Qwen3TtsConfig {
  /** A voice from the shared picker: a built-in clip ("alba", ...) or a voice-folder clip id. */
  voice: string;
  voice_dir: string;
  /** "zh", "en", "ja", "ko", "de", "fr", "ru", "pt", "es" or "it"; "" = from the text. */
  language: string;
  model_dir: string;
  prewarm: boolean;
  gpu: boolean;
}

export interface NeuTtsConfig {
  /** "preset" (a built-in voice) or "clone" (one of the user's own clips). */
  voice_mode: string;
  voice: string;
  cloned_voice: string;
  voice_dir: string;
  /** "en", "fr", "de", "es", "it", "pt" or "ko"; "" = the built-in voice's own, or English for a clip. */
  language: string;
  model_dir: string;
  /** Processor threads; 0 = automatic. */
  threads: number;
  prewarm: boolean;
}

export interface TtsConfig {
  enabled: boolean;
  /** "server" speaks on the VoxCtrl server set as the Remote Speech Engine. */
  engine:
    | "piper"
    | "espeak"
    | "pocket_tts"
    | "inflect_micro"
    | "breeze_tts_2"
    | "vox_cpm_2"
    | "kitten_tts_2"
    | "reverb"
    | "qwen3_tts"
    | "phonon"
    | "neutts"
    | "server";
  /** With the "server" engine: which of the server's engines. "" = its default. */
  server_engine?: string;
  /**
   * With the "server" engine: a voice of that engine, or "custom:<name>" for
   * one of this computer's own clips. "" = the engine's default on the server.
   */
  server_voice?: string;
  voice: string;
  voice_dir: string;
  stop_key: string[];
  response_overlay: boolean;
  speed: number;
  /** Playback volume for spoken output: 0 silent, 1 normal, up to 1.5. */
  volume: number;
  gpu: boolean;
  /** One HuggingFace token for every gated model the app downloads. */
  hf_token: string | null;
  pocket_tts: PocketTtsConfig;
  inflect_micro: InflectMicroConfig;
  breeze_tts_2: BreezeTts2Config;
  vox_cpm_2: VoxCpm2Config;
  kitten_tts_2: KittenTts2Config;
  reverb: ReverbConfig;
  qwen3_tts: Qwen3TtsConfig;
  phonon: PhononConfig;
  neutts: NeuTtsConfig;
  /**
   * An audiocpp_server binary to use instead of the one VoxCtrl manages.
   * Reverb-TTS needs one built with the `reverb` family. "" = managed.
   */
  audiocpp_server: string;
  memory_mode: TtsMemoryMode;
  idle_unload_secs: number;
  snippets: Record<string, string>;
}

export interface McpConfig {
  server_enabled: boolean;
  record_timeout: number;
  visual_feedback: boolean;
  /** Let MCP clients follow what the agent says aloud (`wait_for_speech`). Off by default. */
  speech_feed: boolean;
}

/** Dictation history. Private by default: in memory only, closed to MCP. */
export interface HistoryConfig {
  enabled: boolean;
  /** Keep between restarts, encrypted with a key in the system keyring. */
  persist: boolean;
  max_entries: number;
  /** 0 = until max_entries pushes them out. */
  max_age_hours: number;
  /** Let MCP clients read recent dictations. */
  mcp_access: boolean;
}

/** Automatic update checks. Off unless the user turns them on. */
export interface UpdateConfig {
  /** Ask GitHub about a minute after launch, then once a day. */
  check_automatically: boolean;
  /** A version the user chose not to be told about again. */
  skipped_version: string | null;
}

const defaultConfig: AppConfig = {
  engine: {
    backend: "whisper-cpp",
    whisper_cpp: {
      model_dir: "",
      model_size: "tiny",
      device: "auto",
      threads: 0,
      language: "auto",
    },
    moonshine: { model_size: "base", language: "en", device: "cpu" },
    parakeet: { model_size: "tdt-0.6b-v3", language: "auto", device: "cpu" },
    cohere: { model_size: "nano", language: "auto", device: "auto", style: "clean" },
    remote_openai: {
      endpoint: "http://localhost:8000/v1",
      api_key: null,
      model: "whisper-1",
      language: "",
      timeout_secs: 30,
      fallback: "none",
    },
    s1_mini: {
      enabled: false,
      styling: "semi-formal",
      gpu: true,
      app_styles: [],
    },
  },
  audio: {
    vad_threshold: 0.5,
    input_device_index: null,
    evdev_device: null,
    noise_suppression: false,
    gain: 1.0,
    dynamic_stream: true,
    max_recording_secs: 600,
    voice_isolation: false,
    voice_isolation_gpu: true,
  },
  ui: {
    show_overlay: true,
    overlay_style: "mono_bars",
    overlay_position: "center",
    overlay_monitor: "primary",
    auto_show_settings: false,
    show_notification: false,
    show_command_overlay: true,
    command_overlay_duration_secs: 3,
    show_live_text: true,
  },
  features: {
    remove_fillers: true,
    custom_vocabulary: ["VoxCtrl", "Hey Vox"],
    sync_vocabulary: false,
    spoken_punctuation: true,
    auto_format_lists: true,
    snippets: {},
    snippets_without_insert: false,
    early_command_detection: true,
    paste_instead_of_typing: true,
    paste_shortcut: "auto",
    hands_free: false,
    hands_free_phrases: ["send"],
    hands_free_idle_secs: 180,
    hands_free_pause_end: false,
    hands_free_pause_ms: 1500,
    hands_free_echo_cancel: true,
  },
  openai: {
    enabled: false,
    model: "llama3.2:1b",
    mode: "clean",
    custom_prompt: null,
    system_prompt: "Fix grammar and punctuation only. Return only the corrected text, no commentary.",
    user_prompt: "{text}",
    endpoint: "http://localhost:11434",
    api_key: null,
    timeout_secs: 8,
  },
  tts: {
    enabled: false,
    engine: "espeak",
    voice: "en-us-lessac-medium",
    voice_dir: "",
    stop_key: ["KEY_ESCAPE"],
    response_overlay: true,
    speed: 1.0,
    volume: 1.0,
    gpu: false,
    hf_token: null,
    pocket_tts: {
      voice: "alba",
      prewarm: false,
      voice_dir: "",
      gpu: false,
    },
    inflect_micro: {
      model_dir: "",
      seed: 0,
      noise_scale: 0.667,
      prewarm: false,
    },
    breeze_tts_2: {
      voice_mode: "prompt",
      cloned_voice: "alba",
      speaker_prompt: "A calm and clear female voice speaking at a natural pace",
      model_dir: "",
      prewarm: false,
      gpu: false,
    },
    vox_cpm_2: {
      voice_mode: "prompt",
      cloned_voice: "alba",
      voice_dir: "",
      speaker_prompt: "A calm young female voice speaking clearly with a gentle tone.",
      ultimate_cloning: false,
      model_dir: "",
      prewarm: false,
      gpu: false,
    },
    kitten_tts_2: {
      voice_mode: "preset",
      voice: "Bruno",
      cloned_voice: "",
      voice_dir: "",
      preset: "stable",
      model_dir: "",
      prewarm: false,
      gpu: false,
    },
    phonon: {
      voice: "default",
      model_dir: "",
      threads: 0,
      prewarm: false,
    },
    reverb: {
      voice_mode: "preset",
      voice: "en_female_narrator",
      cloned_voice: "",
      voice_dir: "",
      language: "",
      model_dir: "",
      prewarm: false,
      gpu: false,
    },
    qwen3_tts: {
      voice: "alba",
      voice_dir: "",
      language: "",
      model_dir: "",
      prewarm: false,
      gpu: false,
    },
    neutts: {
      voice_mode: "preset",
      voice: "Amelia",
      cloned_voice: "",
      voice_dir: "",
      language: "",
      model_dir: "",
      threads: 0,
      prewarm: false,
    },
    audiocpp_server: "",
    memory_mode: "always_loaded",
    idle_unload_secs: 900,
    snippets: {
      "VoxCtrl": "Vox Control"
    },
  },
  mcp: { server_enabled: false, record_timeout: 15.0, visual_feedback: true, speech_feed: false },
  history: { enabled: true, persist: false, max_entries: 50, max_age_hours: 24, mcp_access: false },
  notes: { shortcut: [] },
  updates: { check_automatically: false, skipped_version: null },
  agent: {
    enabled: false,
    on_server: true,
    kind: "hermes",
    name: "",
    also_heard_as: [],
    legacy_name_checked: true,
    url: "http://127.0.0.1:8642",
    api_key: null,
    instructions: "",
    timeout_secs: 300,
    idle_minutes: 30,
    reply_window_secs: 15,
    speak_replies: true,
    keep_card_pinned: false,
    local_targets: [],
    remote_commands: false,
    run_schedules: false,
    allow_test_attestation: false,
  },
  account: {
    server: "",
    username: "",
    hosted_mode: false,
    offline_fallback: false,
    own_tts_engine: false,
    own_speech_engine: false,
    speech_not_offered: false,
  },
};

export const config = writable<AppConfig>(defaultConfig);
export const configDirty = writable(false);
export const configLoaded = writable(false);

let isLoaded = false;
let saveTimeout: any = null;

export async function loadConfig() {
  try {
    const loaded = await invoke<AppConfig>("get_config");
    config.set(loaded);
    configDirty.set(false);
    configLoaded.set(true);
    setTimeout(() => {
      isLoaded = true;
    }, 0);
  } catch (e) {
    console.error("loadConfig:", e);
    configLoaded.set(true);
    setTimeout(() => {
      isLoaded = true;
    }, 0);
  }
}

export async function saveConfig(cfg: AppConfig) {
  await invoke("save_config", { newConfig: cfg });
  configDirty.set(false);
}

/** Save the settings now, dropping a pending auto-save, so a command that
 * changes them in the backend straight after isn't overwritten by it. */
export async function saveConfigNow() {
  if (saveTimeout) clearTimeout(saveTimeout);
  saveTimeout = null;
  await saveConfig(get(config));
}

config.subscribe((cfg) => {
  if (!isLoaded) return;
  
  if (saveTimeout) clearTimeout(saveTimeout);
  saveTimeout = setTimeout(async () => {
    try {
      await saveConfig(cfg);
      console.log("Config auto-saved successfully!");
    } catch (e) {
      console.error("Auto-saving config failed:", e);
    }
  }, 400);
});

loadConfig();

// Listen for config-changed events from other windows or the backend
// to keep the in-memory store synchronized without circular auto-save feedback loops
listen<AppConfig>("config-changed", (event) => {
  isLoaded = false;
  config.set(event.payload);
  setTimeout(() => {
    isLoaded = true;
  }, 0);
}).catch((e) => {
  console.error("Failed to setup config-changed listener:", e);
});

