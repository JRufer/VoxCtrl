# Architecture

## High-Level Design

VoxCtrl is a **Tauri 2** application: a compiled Rust backend that spawns a WebView window running a Svelte SPA. The two halves communicate via Tauri's IPC bridge (invoke commands + event emitters).

```
┌─────────────────────────────────────────────────────────┐
│                    Tauri Desktop App                     │
│                                                          │
│  ┌───────────────────┐      ┌──────────────────────────┐ │
│  │   Svelte Frontend │◄────►│    Rust Backend (lib.rs) │ │
│  │   (WebView)       │ IPC  │    + crates workspace     │ │
│  └───────────────────┘      └──────────────────────────┘ │
└─────────────────────────────────────────────────────────┘
         │                              │
   Settings                      Audio devices,
   windows                       Filesystem, DBus,
                                 Network (OpenAI API/HTTP)
```

In addition, the backend opens a second **`WebviewWindow`** (`window::open_overlay_window` in `src-tauri/src/window.rs`) that renders the always-on-top, click-through recording HUD by loading the `/overlay` Svelte route — the same `Overlay.svelte` component tree used for the style preview in Settings. It gets its state through the same app-wide `status-tick` / `audio-level` Tauri events every other window uses, rather than a separate protocol; see `docs/overlays.md` for the window-management details (click-through, always-on-top reassertion, Wayland/XWayland).

---

## Crate Workspace

The backend is organized as a Cargo workspace of focused, single-responsibility crates:

```
VoxCtrl/
├── src-tauri/         # Tauri app entry + IPC command handlers
│   └── src/
│       ├── main.rs    # App bootstrap
│       ├── lib.rs     # Pipeline coordinator
│       ├── commands.rs# Tauri #[command] handlers
│       ├── live_text.rs # Live transcript: pass scheduling, commit cuts, committed/tentative words
│       ├── model_cleanup.rs # "Clean up models": lists downloaded models, which are in use, and deletes the confirmed ones
│       ├── remote_monitor.rs # Probes the remote speech server; offline tooltip, notification, `remote-status` event
│       └── state.rs   # Shared AppState
│
└── crates/
    ├── voxctrl-config/     # AppConfig struct, TOML/JSON persistence
    ├── voxctrl-audio/      # Microphone capture, resampling, VU meter
    ├── voxctrl-hotkeys/    # Global shortcuts (XDG portal / evdev / Windows hook / D-Bus)
    ├── voxctrl-inference/  # whisper.cpp/Moonshine/Parakeet/Cohere/Remote STT + post-processing
    ├── voxctrl-ort/        # The one ONNX Runtime environment the ONNX engines (Moonshine, Parakeet, Inflect-Micro) share
    ├── voxctrl-isolate/    # Voice isolation: VoxLock target-speaker extraction on ONNX Runtime (enroll a voice, keep only it); pinned model download; `cuda`/`webgpu`/`coreml` features
    ├── voxctrl-routing/    # OutputTarget + HotkeyBinding data models, 11-target router
    ├── voxctrl-commands/   # Wake phrases and voice commands; shared with VoxCtrl Keys (docs/voice-commands.md)
    ├── voxctrl-inject/     # Text delivery: paste (with clipboard restore) or type; key sending per platform
    ├── voxctrl-clipboard/  # Full-format clipboard backup/restore (Windows / X11 / Wayland)
    ├── voxctrl-winput/     # Windows SendInput: Unicode typing, paste shortcuts, window class
    ├── voxctrl-tts/        # Neural & local TTS (Phonon/NeuTTS/Qwen3/Reverb/Kitten/Breeze/Piper/Pocket/Inflect/VoxCPM2/eSpeak). `playback` feature = the app's worker; without it, synthesis only (`synth`) for the server; `remote` = the client of a server's speech
    ├── voxctrl-mcp/        # MCP JSON-RPC server (Unix socket / named pipe)
    ├── voxctrl-dbus/       # DBus service (Linux session bus)
    ├── voxctrl-llm/        # OpenAI-compatible LLM HTTP client
    ├── voxctrl-text/       # Shared snippet expansion + fuzzy vocab correction
    ├── voxctrl-agent/      # AI agent conversations: Hermes's Runs API, the server's /v1/agent client, speakable text
    ├── voxctrl-update/     # GitHub release check, download, verify, self-replace; its version comparison also backs voxctrl-inference's server compatibility check
    ├── voxctrl-bugreport/  # Diagnostic collection, allowlist redaction, telemetry-free reporting
    ├── voxctrl-pairing/    # Pairing codes and certificate pinning between the app and an encrypted server
    ├── voxctrl-llm-sidecar/# Vulkan-accelerated llama.cpp sidecar for S1-mini dictation cleanup
    ├── voxctrl-cohere-sidecar/# transcribe.cpp sidecar for Cohere Transcribe 2 / Nano (own process: its ggml differs from whisper.cpp's)
    ├── voxctrl-neutts-sidecar/# NeuTTS speech, built from Neuphonic's sources (own process for the same reason; Linux only)
    └── voxctrl-server/     # Headless speech server: OpenAI-compatible HTTP API over voxctrl-inference, plus S1-mini cleanup (`/v1/cleanup`) text-to-speech (`/v1/audio/speech`) and clients' uploaded voices (`/v1/voices`), voice isolation per client (`/v1/voice-sample`), and AI processing passed on to a language model service (`/v1/chat/completions`)
```

`voxctrl-server` is a separate binary, not part of the desktop app. It depends
only on `voxctrl-config` and `voxctrl-inference`, loads one transcription
backend, and serves it to VoxCtrl clients through the app's existing Remote
Speech Engine. It returns raw transcripts; post-processing stays in the client.
See [VoxCtrl Server](./server.md).

---

## Data Flow

```
Hotkey press
     │
     ▼
voxctrl-hotkeys ──gesture_tx──► lib.rs coordinator
                                      │
                         ┌────────────┤
                         │            │
                  Start AudioRecorder  Determine target from binding
                  (voxctrl-audio)
                         │
                    audio_tx chunks
                         │
                         ▼
                  Audio Accumulator
                  (lib.rs buffer)
                         │
                  Hotkey release / VAD stop
                         │
                    inference_tx
                         │
                         ▼
                  InferenceEngine.process()
                  (voxctrl-inference)
                    │  Noise gate (VAD)
                    │  Speech transcription (whisper.cpp / Moonshine / Parakeet / Cohere / Remote)
                    │  Filler removal
                    │  Spoken punctuation
                    │  Auto-format lists
                    │  Snippet expansion
                    │  Custom vocab fuzzy correction
                    │  Code mode
                    │  Silence hallucination filter
                    │  LLM rewrite via OpenAI API (optional, per-target)
                    │  S1-mini text normalization via voxctrl-llm-sidecar
                    │    (sidecar started and model loaded when the hotkey is
                    │     pressed, so the load overlaps the speech)
                         │
                    text_tx (InferenceOutput)
                         │
                         ▼
                  OutputTargetRouter.route()
                  (voxctrl-routing)
                    ├── inject → voxctrl-inject (paste: voxctrl-clipboard; Windows keys: voxctrl-winput)
                    ├── clipboard → arboard
                    ├── file → tokio::fs
                    ├── http/webhook → reqwest
                    ├── exec → std::process
                    ├── socket → UnixStream / TcpStream
                    ├── dbus → voxctrl-dbus
                    ├── mcp → voxctrl-mcp response queue
                    ├── pipe → named FIFO
                    ├── speak → voxctrl-tts
                    └── chat → voxctrl-llm conversational loop
                         │
                    Tauri event → frontend
                    (status-tick)
```

---

## Concurrency Model

VoxCtrl uses Tokio for async I/O plus dedicated OS threads for latency-sensitive work:

| Thread / Task | Type | Purpose |
|---|---|---|
| Main Tauri thread | OS thread | Window management, IPC dispatch |
| Audio capture | OS thread (cpal) | Microphone streaming at hardware rate |
| Audio level emitter | OS thread | Forwards RMS levels to the UI and the overlay, coalesced to one per frame (16 ms); silent unless recording or monitoring |
| Hotkey listener | async task + OS threads | XDG GlobalShortcuts portal, with an evdev/Win32 fallback |
| Inference worker | OS thread | Blocking Whisper computation; `WhisperState` (KV cache + attention buffers) is allocated once at load and reused across all calls |
| Status ticker | Tokio task | Ticks at 150 ms to animate the tray icon; emits `status-tick` only when the state changed, plus a 900 ms heartbeat |
| Config watcher | Tokio task | `inotify`/`kqueue` on config files |
| MCP server | Tokio task | Unix socket accept loops: the main socket and the observe-only one |
| DBus service | Tokio task | Session bus method handler |
| TTS FIFO watcher | Tokio task | Named pipe reader for TTS input |

**Shared state** is an `Arc<AppState>` with `AtomicBool`/`AtomicU32` for hot-path flags and `Mutex` for heavier data (targets, TTS handle).

**Channels** (crossbeam/tokio):
- `audio_tx` / `audio_rx` — `Vec<f32>` chunks
- `inference_tx` / `inference_rx` — `InferenceRequest`
- `text_tx` / `text_rx` — `InferenceOutput`
- `audio_level_tx` / `level_rx` — `f32` RMS
- `gesture_tx` / `gesture_rx` — `GestureEvent`
- `hotkey_reloader` — updated bindings list sent to listener thread (hot-reload)

---

## Frontend Architecture

The Svelte frontend is a single-page app with three logical "pages" rendered as separate Tauri windows:

```
App.svelte  (route switcher)
  ├── /settings  → Settings component (sidebar with 9 tabs)
  │     ├── GeneralTab
  │     ├── EngineTab
  │     ├── RoutingTab     (targets + bindings editor)
  │     ├── VisualTab
  │     ├── AudioTab
  │     ├── TtsTab
  │     ├── FeaturesTab
  │     ├── OpenAiTab  (labeled "OpenAI API")
  │     └── AboutTab
  │
  ├── /wizard    → SetupWizard component (first-run setup, 8 steps)
  │     ├── WelcomeStep
  │     ├── EngineStep     (engine + model, downloads before continuing)
  │     ├── HotkeyStep     (gesture + key capture, desktop registration)
  │     ├── OverlayStep    (style + position, bundled webm previews)
  │     ├── TestStep       (live end-to-end dictation)
  │     ├── VoiceStep      (optional TTS engine, per-card download)
  │     ├── CommandsStep   (optional starter commands from the library)
  │     └── DoneStep       (summary + anything that failed)
  │
  ├── /overlay   → Overlay component (the on-screen recording HUD, loaded into
  │     │          its own WebviewWindow — see "High-Level Design" above)
  │     ├── BlueWave       (default — "Ocean Wave" tide pool)
  │     ├── VoiceCard      ("Voice Card" VU LED matrix card)
  │     ├── Waveform       (green-phosphor oscilloscope)
  │     └── Pulse          ("Pulse Ring" sonar dial)
  │
```

**State management:**
- `src/stores/config.ts` — reactive `AppConfig` with 400ms debounced auto-save via `save_config` IPC; also listens for `config-changed` events
- `src/stores/status.ts` — live state from `status-tick` events + derived stores (`recording`, `speaking`, `wordCount`, `activeTargetLabel`). Falls back to polling `get_status` once a second when ticks have been absent for two, so a window the events do not reach still shows live state; while ticks are arriving it does no IPC at all

---

## File Locations

| Path | Contents |
|---|---|
| `~/.config/voxctrl/config.json` | Main application config |
| `~/.config/voxctrl/targets.toml` | Output target definitions |
| `~/.config/voxctrl/bindings.toml` | Hotkey binding definitions |
| `~/.local/share/voxctrl/models/` | Downloaded Whisper GGUF models |
| `~/.local/share/voxctrl/piper-voices/` | Downloaded Piper voice packs |
| `~/.local/share/voxctrl/models/inflect-micro/` | Inflect-Micro-v2 ONNX graphs and symbol list |
| `$XDG_RUNTIME_DIR/voxctrl-mcp.sock` | MCP Unix domain socket (Linux); `/tmp/voxctrl-mcp.sock` links to it |
| `$XDG_RUNTIME_DIR/voxctrl-mcp-observe.sock` | Observe-only MCP socket (Linux): `get_status` and `wait_for_speech` only |
| `~/.local/share/voxctrl/history/history.bin` | Dictation history, only with "Keep history between restarts" on; encrypted, key in the system keyring |
| `~/.local/share/voxctrl/notes/` | Recorded notes, one JSON file each, owner-only, not encrypted ([Recording notes](./recording-notes.md)) |
| `~/.local/share/voxctrl/schedules.json` | When each scheduled skill last ran: skill ids and times ([Schedules](./daily.md#skills-on-a-schedule)) |
| `~/.local/share/voxctrl/words.json` | The custom dictionary as last agreed with the account, only with Sync with my account on ([Synced words](./synced-words.md)) |
| `\\.\pipe\voxctrl-mcp` | MCP named pipe (Windows) |
