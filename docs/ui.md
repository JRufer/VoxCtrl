# UI & Windows

**Frontend:** `src/` (Svelte 5, Tailwind CSS 4, Vite 5)

## Window Layout

VoxCtrl opens several `WebviewWindow`s managed by Tauri:

| Window | Route | Default Size | Properties |
|---|---|---|---|
| Settings | `/settings` | 880 × 1000 (min 720 × 480) | Resizable, standard chrome |
| Setup Wizard | `/wizard` | 1280 × 960 (min 640 × 480) | Resizable, first run only |
| Setup / Diagnostics | `/udev-warning` | 640 × 760 (min 480 × 420) | Always-on-top |
| Update | `/update` | 440 × 640 (min 420 × 420) | Resizable, built on demand; stays in front of Settings on Linux; only the change log scrolls. `Update/release-notes.ts` formats the small part of Markdown that release notes use |
| History | `/history` | 720 × 780 (min 480 × 420) | Resizable, built on demand from the tray menu |
| Notes | `/notes` | 860 × 720 (min 560 × 420) | Resizable, built on demand from the tray menu; see [Recording notes](./recording-notes.md) and [To-dos and conversations](./daily.md) |
| Overlay | `/overlay` | 592 × 222 | Transparent, always-on-top, no decorations, click-through |

Settings, the Wizard, and Setup/Diagnostics are declared in `src-tauri/tauri.conf.json`, start hidden (`visible: false`), and are shown programmatically. The Overlay, Update, History, Notes and Commands ("What can I say?") windows are built entirely in code (`window::open_overlay_window` / `window::open_update_window` / `window::open_history_window` / `window::open_notes_window` / `window::open_commands_window` in `src-tauri/src/window.rs`) rather than declared statically.

The default size is what a window opens at when the display has room. On a
smaller or scaled display `window::fit_to_display` cuts it down, on each axis
separately, to the display's usable area (less its panels and the title bar).
A 1080p display at 125% scaling has only 1536 × 864 logical pixels, so a fixed
size would open with its bottom buttons off-screen.

Sizes here are CSS pixels. KDE at 150% (and GNOME's larger text) enlarges X11
apps through the font DPI, which WebKitGTK applies to the whole page, so
`window::text_scale` enlarges the window by the same amount.

### Window Lifecycle

Windows close like any other window: the close button destroys them rather than
hiding them. VoxCtrl is a tray application, so the last window closing must not
end the process — the app refuses the resulting exit request (an explicit quit
from the tray carries an exit code, and is honoured) and carries on listening
for its hotkey with nothing on screen.

On Windows a window must never be built on the main thread, or the app hangs
with a white window: commands that open one are `async`, and tray, menu and
other main-thread code goes through `window::open_from_main_thread`. The
tray icon is drawn by `tray_icon.rs`: on Windows for the taskbar's colour and at
the exact size it is shown, elsewhere in white at 64 pixels, which the desktop
scales. The setup wizard's last page shows a copy of it, `src/assets/tray.png`.

Because a closed window no longer exists, every entry point rebuilds one on
demand: the tray menu and its left click, a second launch of the binary, the
startup auto-open, and the wizard's hand-off to Settings. Raising an existing
window does not move it, and never pins it above other windows. Linux desktops
ignore a focus request that carries no time, so `window::raise_window` sends
one with the X server's current time. Only the overlay and the VoxCtrl Setup
window stay on top.

---

## Settings Window

The main configuration interface. Organized into a sidebar with eleven tabs:

![Settings, Engine tab](screenshots/settings-engine.png)

### Account Tab
Sign in to a VoxCtrl account, see whether it is a subscriber, and turn hosted
mode on or off. Full detail in [Your account and hosted mode](./account.md).
- Sign-in form (username, password, account server; the server is filled in
  from a hosted agent's address when there is one), marked **Invite only**
- Signed in: name, username, email, server, a **Subscriber** / **Access
  paused** / **Not a subscriber** badge, Sign out, Change password, Refresh
- Hosted mode (subscribers): **Use the VoxCtrl service** and **Dictate on
  this computer when offline**
- In hosted mode the OpenAI API tab is not listed, and the TTS, Vox AI Agent
  and General tabs show only what is decided on this computer. The Engine tab
  stays, with **Vox Services** among the servers when the account includes
  dictation; picking another engine (such as My own server) dictates with it
  instead

### General Tab

![Settings, General tab: the Updates card after a check, showing Up to date](screenshots/settings-general-up-to-date.png)

- "Open setup wizard" button — re-runs the first-run wizard
- A "Check for updates automatically" checkbox, off by default; when on, VoxCtrl checks about a minute after launch and then daily, and a new release shows as "⬆️ Update to …" in the tray menu with one notification. Hidden, with a line saying why, on a package-manager or development install.
- A single "Check for updates" button. Up to date: a green "✔ Up to date" pill appears beside the Updates heading and no window opens. A newer release: the Update window opens with the change log from the running version to the latest and a download link
- MCP server toggle, visual feedback toggle, and record timeout control
- Recording status indicator and word count
- Manual record/stop button

### Audio Input Tab

![Settings, Audio Input tab: Signal Processing and Voice Isolation](screenshots/settings-audio-voice-isolation.png)

- Input device selector (lists all CPAL devices)
- Gain slider
- VAD threshold slider
- Noise suppression toggle (RNNoise; applies to the next recording)
- Dynamic stream toggle
- Live audio level meter (VU meter, updates from `audio-level` events during monitoring)
- Evdev device path input

### Engine Tab
- Backend selector (`whisper-cpp`, `moonshine`, `parakeet`, `remote-openai`)
- Whisper model size selector with download status
- **Speed test**: times each downloaded engine that has a GPU path on the CPU and on the GPU, shows the expected duration up front, then a progress bar with the test in progress and time remaining (with Cancel), then a CPU/GPU table with the faster device highlighted and an **Apply fastest settings** button. Engines it cannot test are listed with the reason (for example, the selected model is not downloaded).
- A **GPU acceleration** checkbox in each engine's section (disabled when the build has no GPU path for that engine), and a corner chip showing the model state and device in use, e.g. `✔ Ready (Vulkan (AMD/Intel/NVIDIA))` or `✔ Ready (CPU)`
- Thread count control
- Moonshine model and language settings (CPU by default)
- Parakeet TDT model selector and download controls (CPU by default)
- The choices in two groups: **On this computer (recommended)** and **On a server**
- **My own server** (`backend = "remote-openai"`; called Remote Speech Engine before 1.0.62): one box for a pairing code or an address, with a **Connect** button that saves and tests it; the fallback engine and what else to use the server for; and under **Advanced** the API key, protocol, language, timeout and a Model dropdown grouped by engine and detail level (with an "Other model…" text field; the models the server lists come first). Advanced opens by itself when a connection fails
- **Missing Model Warning & Auto-Redirection**: Startup check programmatically determines if the configured voice model file is downloaded. If missing, it immediately switches the active Settings tab to "Engine" and presents a yellow warning alert prompting the user to select and download a model.

### Post-Processing Tab
- **S1-mini dictation cleanup**: global toggle, styling selection (`semi-formal`, etc.), a **GPU acceleration** checkbox with the same device chip as the engines, and reactive download progress for Qwen3-0.6B model files (~480 MB)
- **Styling per app** (under S1-mini): a list of *app → styling* rules, with **Detect app** (a three-second countdown, then adds the focused app) and **Add app**. The first rule matching the app focused when dictation starts wins (`engine.s1_mini.app_styles`)
- **Basic Text Cleanup**: filler removal, spoken punctuation, and auto-format-lists toggles. Hidden whenever S1-mini is enabled, since S1-mini covers the same normalization and the two are never applied together.
- Custom vocabulary list editor
- Snippet key-value editor

### Hotkeys Tab

![Settings, Hotkeys tab](screenshots/settings-hotkeys.png)

- Hotkey binding management (add/edit/delete bindings, key combo recorder, gesture selector). Shows which mechanism is delivering shortcuts and, on the portal path, the keys your desktop actually bound for each binding — which may differ from what was requested, since your desktop gets the final say. The key recorder captures inside VoxCtrl's own focused window using ordinary browser key events; it is not a global listener. It refuses combinations no desktop can bind — modifiers with no regular key, or two regular keys — explains why while you are still recording, and leaves the existing shortcut in place.
- Per-keybind S1-mini dictation cleanup override, shown as a cyan `S1-mini` badge on active bindings

### Output Commands Tab
- Visual editor for `targets.toml` — add/edit/delete output commands (the tab is
  labelled "Output Commands"; the file and its `[[target]]` blocks are unchanged)
- A note at the top explaining the spoken form: "VoxCtrl", then the command's
  name, then the text
- Per-target fields: command name (the target's name, and the phrase that routes
  dictation here through a Voice Command Router target), delivery type, and
  type-specific options — including, for file targets, a timestamp format with a
  live preview that flags an invalid pattern
- Per-target processing override controls (filler removal, spoken punctuation, list formatting, code mode)
- Single-line mode for `inject` and `command` targets
- **Don't keep in history** (Privacy), for targets whose dictation shouldn't appear in the History tab

### Text Delivery Tab
Titled "Text Delivery & Voice Routing" (`DeliveryTab.svelte`), next to Output Commands.
- **Typing and pasting**: paste instead of typing (greyed out with the reason where pasting can't work) and the paste shortcut
- **Listening for commands**: recognise commands while you're still speaking, keep listening after "send" (beta) and, with that on and the agent unlocked, ending a turn after a pause and talking over the agent

### Visual Feedback Tab
- Preview and selection of overlay animation styles
- **Show live transcript in overlay**: Checkbox (shown while the overlay is on) that displays the words being transcribed as you speak, then the finished transcript (`show_live_text`, default on). See [Live transcript text](./overlays.md#live-transcript-text).
- **Show overlay on voice command trigger**: Checkbox toggle to enable or disable displaying the temporary UI overlay pill when a voice command trigger is activated (`show_command_overlay`).
- **Command overlay duration (seconds)**: Number input control to set the display duration (1–10s, default 3s) for the voice command overlay pill (`command_overlay_duration_secs`).
- **Overlay Position Control**: Dropdown choice for setting the Heads-Up display screen alignment (**Top**, **Center**, or **Bottom** of the screen).
- **Overlay Display Control**: Dropdown choice to select which target monitor display screen (**Primary Monitor** or specific connected panels like `"HDMI-1"`) the visual overlay appears on. Features a graceful disconnection primary display failover and a golden warning badge alert.
- Overlay appearance controls

### TTS Tab

![Settings, Text-to-Speech tab](screenshots/settings-tts.png)

- Enable/disable toggle
- Engine selector (eSpeak-NG / Piper / Pocket-TTS / Inflect-Micro-v2 / Breeze-TTS-2 / VoxCPM2 / Kitten TTS 2 / Reverb-TTS / Qwen3-TTS / NeuTTS, the last only where the install can run it)
- NeuTTS (`NeuTtsVoice.svelte`): an Experimental label, the license in short with **View license**, the model download, and a voice source: one of 17 built-in voices with a language picker, or a clip of your own with a **What is said in the clip** box, **Fill in by dictation** and **Save words**. A clip over 20 seconds offers **Make a short copy**
- eSpeak-NG and Inflect Micro (`EspeakInstall.svelte`): whether the system's eSpeak-NG is installed, with an **Install eSpeak-NG** button; Test TTS stays off until it is
- Reverb-TTS: voice source (one of 16 built-in voices, labelled by language, or a cloned clip with its transcript), a language picker (automatic or one of seven), the CC BY-NC 4.0 notice, and the **audio.cpp server** path field.
- Qwen3-TTS: a voice from the shared picker (a built-in clip or one of your own, with a note that a matching `.txt` transcript gives a closer copy), a language picker (automatic or one of ten), the Apache 2.0 note, and the model download
- Kitten TTS 2: voice source (built-in voice or a cloned clip), a built-in voice picker that also accepts a typed name, the Stable/Expressive delivery preset, and the Stellon Labs license notice with its "Powered by Stellon Labs" attribution
- Voice design speaker prompt inputs for Breeze-TTS-2 and VoxCPM2
- Reference voice selector with download status per voice and support for custom `.wav` voice clips
- Model Memory mode selector (**Always Loaded** vs **On Demand** with idle unload minutes slider)
- Pronunciation snippet dictionary editor
- Stop key configuration
- Response overlay toggle

### OpenAI API Tab
Configures post-processing through any OpenAI-compatible API server (a local
Ollama or LM Studio instance, or a hosted provider).
- Enable/disable toggle
- API URL (defaults to a local server, e.g. `http://localhost:11434`; may include a `/v1` suffix)
- API Key (sent as a `Bearer` token; required by most remote servers, optional for localhost)
- Model name
- Mode selector
- Custom prompt text area
- "Test Connection" button → shows available models

### Bug Report Tab
Gathers a diagnostic report and offers four ways to send it. Full detail in
[Bug Reports](./bug_reports.md).
- A ledger of what is collected and what never is, shown **above** the form —
  the disclosure must be readable without typing anything
- Summary, area, frequency and description fields, with a minimum length so a
  one-word report cannot be filed
- "Show me exactly what will be sent" — the literal issue body, not a summary of it
- **Send report** (only in builds with a relay endpoint compiled in; no GitHub
  account needed), **Open on GitHub** (prefills GitHub's form; nothing is sent
  until the user submits it there), **Save report to a file**, **Copy report**.
  Every route ends at a GitHub issue; there is no email route
- The rate limits, how many reports have been sent, and a **Reset ID** button

Backed by `src-tauri/src/bug_report.rs` and the `voxctrl-bugreport` crate.

### About Tab
- Version information
- Links to documentation and source
- Open Source Attributions: every bundled project and model with its licence, including the GPU runtime libraries (Dawn, and the DirectX Shader Compiler on Windows)

---

## History Window

![The Dictation History window](screenshots/history.png)


Opened from the tray menu (**🕘 History**), in its own window rather than in
Settings. Recent dictations, newest first, with the time and the target each
went to (`src/lib/History/HistoryWindow.svelte`).
- Search box: every word must match, in any order, in the text or the target's
  name; a phrase in double quotes matches as written. Matches are highlighted.
  **Ctrl+F** or **/** jumps to it and **Esc** clears it. The same rules apply
  to MCP's `get_recent_transcripts` query (`voxctrl_history::matches`).
- Filters beside it: **target** (shown once history spans more than one) and
  **time** (Any time, Last hour, Today, Last 7 days), with a count of what's
  shown and **Clear search**
- Entries grouped under day headings (Today, Yesterday, then the date)
- **Clear all** (asks once before clearing; always clears everything, not just
  what a search shows)
- Per entry: **Copy**, **Type again** (hides the window so focus returns to
  the one you were in, then types the text there), **Read aloud** (when TTS is
  on), **Send to…** (any output target) and **Delete**
- **Read aloud** shows its progress: a spinner and *Preparing voice…* while the
  engine loads (the first read can take several seconds), then *Speaking ·
  Stop* while it plays, then the button again. Other entries' Read aloud
  buttons are disabled meanwhile, so presses can't pile up. It fails straight
  away, with a message, when TTS isn't running, and gives up after 90 seconds
  if playback never starts.
- **Privacy settings** (folded away behind a button): **Keep a history of
  dictations**, **Keep history between restarts** (encrypted, key in the
  system keyring; shows why if the keyring refused), **Most dictations to
  keep**, **Forget dictations after**, and **Let MCP clients read recent
  dictations** (off by default). See
  [Privacy → Dictation history](privacy.md#dictation-history).

## Overlay Window

A transparent, always-on-top, click-through floating HUD that visualizes audio activity, rendered by a dedicated `WebviewWindow` loading the `/overlay` Svelte route (`src/lib/Overlay/Overlay.svelte`) — the same component tree used for the style preview in Settings. It has no title bar or decorations, ignores mouse input (the cursor hit-test is disabled at the windowing-system level), and auto-shows/hides based on recording state (controlled by `ui.show_overlay`). Every style plays a spring-driven load animation on appear and an unload animation on dismiss — the window stays mapped throughout, and just renders nothing visible while idle, rather than being recreated each time. See `docs/overlays.md` for the full mechanism.

The window coordinates are calculated dynamically relative to the active display monitor's size and scale factor, placing the visualizer cleanly in the **Center**, **Top** (60 logical pixels from the top), or **Bottom** (60 logical pixels from the bottom) of the screen depending on the `ui.overlay_position` setting. The HUD target display can be locked to a specific monitor screen (`ui.overlay_monitor`), failing over gracefully to the primary monitor with a golden warning badge if the target screen is unplugged. Position changes are hot-reloaded and applied instantly in real-time.

### Visualization Styles

Set via `ui.overlay_style` in config. Each style has a unique identity, audio visualizer, and target indicator — see the [Overlay UI Guide](./overlays.md) for full details. Svelte components with the same designs live in `src/lib/Overlay/` for the web overlay layer.

#### `blue_wave` (default) — Ocean Wave
A glass tide pool: three layered waves whose tide rises with the microphone level, rising bubbles, and a buoy tag bobbing on the surface that shows the active target. Water fills on load and drains on unload. Component: `BlueWave.svelte`.

#### `voice_card` — Voice Card
A membership-card design with a gold chip, holographic sheen, and a 20×6 VU-meter LED dot matrix (green→amber→red) with fast-attack/slow-decay ballistics. The active target is embossed in the card's `TARGET` field. Deals in/out with a card flip. Component: `VoiceCard.svelte`.

#### `waveform` — Oscilloscope
A green-phosphor oscilloscope with a live scrolling line trace of the microphone signal, graticule grid, and a `TGT ▸` target readout chip. Powers on/off like a CRT (expands from / collapses to a scanline). Component: `Waveform.svelte`.

#### `pulse` — Pulse Ring
A sonar/radar dial: rotating sweep arm with trailing wedge, expanding audio pulse rings, contact blips, and an audio-reactive core — paired with a pulsing "TARGET LOCK" plate showing the active target. Component: `Pulse.svelte`.

#### `dark_pill` — Dark Pill
A translucent black glass card with a breathing blue glow: a state-coloured audio bubble, a 9-bar waveform and the target along the top, and the live transcript underneath. Opens with a centre-out iris wipe. Component: `DarkPill.svelte`.

#### `future` — Future
A wide neon-yellow cyberpunk HUD over a shimmering circuit board: a 64-bar waveform, a live-text stream, and a `TARGET … >> DICTATE` command line whose action word follows the state. Opens with a horizontal iris wipe. Component: `Future.svelte`.

Mono Bars, Neon Spectrum, Retro Terminal and Analog VU are described in the [Overlay UI Guide](./overlays.md).

#### `none`
Overlay is disabled entirely.

### Speaking Pill

While TTS is speaking, a green "SYSTEM RESPONDING" pill with a live mini-equalizer and the active target label slides up from the bottom of the overlay window (and a red pill is shown for MCP recording in the web overlay layer).

---

## Setup Wizard

Opens once, on a machine whose config file does not exist yet, and is the only
window shown on that first launch. Seven steps, each writing its choice to the
config as it is made:

| Step | Writes | Notes |
|---|---|---|
| Welcome | — | A read-only contents page; the cards preview the steps rather than linking to them |
| Engine | `engine.backend`, model size, the selected engine's GPU toggle (`whisper_cpp.device` / `moonshine.device` / `parakeet.device`), `remote_openai.*` | Choose from 5 engines: `whisper.cpp`, `Moonshine`, `Parakeet TDT`, `Cohere Transcribe`, or **My own server**. For local models, Continue downloads the chosen model and waits for it. For your own server, an interactive connection test validates the endpoint and fetches available models before proceeding |
| Hotkey | `bindings.toml` | Only gestures the running shortcut backend can deliver are offered, and the combination is validated by the same Rust rules the portal registration uses. Blocked until the desktop has accepted the shortcut, because the next step is a live test. Where the desktop owns the key grab, a combination VoxCtrl already holds reaches the recorder as a `hotkey-recorded` event instead of key presses |
| Overlay | `ui.show_overlay`, `ui.overlay_style`, `ui.overlay_position` | Each style previews a recording of the real overlay, bundled at `src/assets/overlays/<style id>.webm`, falling back to a CSS animation |
| Test | — | A real dictation: the transcript is injected into the focused window, and the readout follows the pipeline's own recording and processing state |
| Voice | `tts.enabled`, `tts.engine` | Each engine downloads from its own card (Kitten TTS 2, Breeze-TTS-2, Qwen3-TTS, Pocket-TTS, Inflect-Micro-v2, VoxCPM2, Piper, eSpeak-NG), which also selects it; the play button unlocks once its assets are on disk. eSpeak-NG and Inflect Micro also show **Install eSpeak-NG** when the system lacks it. No engine needs an account or an access token |
| Done | `ui.setup_completed` | Lists anything that failed, with the raw backend error and a copyable diagnostics report |

The first hotkey is bound to a `command` delivery target named "Command",
created by the wizard if it does not exist. Command delivery falls through to
typing into the focused window when no "VoxCtrl &lt;target&gt;" phrase is present,
so it behaves exactly like `inject` until a second target exists.

The window opens at 1280 × 960, the size at which every step fits without
scrolling, or smaller if the display is (see [Window Layout](#window-layout)).
The minimum size is a request that tiling window managers and fractional
scaling do not always honour, so the steps have to work at any size:

- Only the area between the title bar and the footer scrolls. Steps grow to
  fill it and never shrink below their content, so cards cannot overlap and
  Back and Continue are always on screen.
- Grids name a number of columns per width and leave the rows to the content.
- Each step starts at the top. While part of it is below the edge, the footer
  shows a **More below** button.

Re-runnable afterwards with `voxctrl --setup` (also `--wizard`,
`--setup-wizard`, `--first-run`), which works whether or not the app is already
running, or from Settings → General. A re-run builds a fresh window and starts
at step one.

`voxctrl --simulate-wizard-error` (also `--test-wizard-error`) opens the
wizard straight to the last screen with a fake failure already recorded, for
exercising the apology / log-capture / report-on-GitHub flow (see below) without
having to actually break a hotkey or a microphone to trigger it.

### When setup doesn't work

Anything that fails during the wizard's steps — a model download, a shortcut
registration, an unexpected exception — is recorded (`wizard-state.svelte.ts`'s
`recordIssue`/`wizard.issues`) and shown on the last screen instead of the
normal "you're all set" copy. That screen also offers "Report it on GitHub": it
pulls the same tail-of-log excerpt a Settings → Bug Report submission would
carry (`wizard_failure_log`, scrubbed of paths and account names the same way
[`docs/bug_reports.md`](bug_reports.md) describes), puts it on the clipboard,
and opens a new GitHub issue titled "Setup problem" with the body laid out
for them to paste the log in — deliberately
lighter than the full Bug Report page, which also assembles a redacted copy of
the config/targets/bindings and, on Windows, waits on a PowerShell system
probe to do it.

---

## Frontend State Management

### Config Store (`src/stores/config.ts`)

```typescript
// Reactive store — all Settings components bind to this
export const config = writable<AppConfig>(defaultConfig);
export const configDirty = writable(false);

// Auto-save: debounced 400ms after any change
config.subscribe((cfg) => {
  // 400ms debounce → invoke('save_config', { newConfig: cfg })
});
```

Initialized by `loadConfig()` which calls `get_config()` IPC on startup. The `config-changed` Tauri event refreshes the store when another window or external process modifies config, with a guard to avoid circular auto-save loops.

### Status Store (`src/stores/status.ts`)

```typescript
export const status = writable<AppStatus>({
  recording: false,
  processing: false,
  speaking: false,
  audio_ready: true,
  word_count: 0,
  active_target_id: "default",
  active_target_label: "Focused Window",
});

// Derived convenience stores:
export const recording = derived(status, ($s) => $s.recording);
export const speaking = derived(status, ($s) => $s.speaking);
export const wordCount = derived(status, ($s) => $s.word_count);
export const activeTargetLabel = derived(status, ($s) => $s.active_target_label ?? "Focused Window");
```

Updated by `status-tick` Tauri events (emitted by the backend when the state changes, plus a heartbeat under a second apart) and an initial `get_status()` call on load.

---

## Tauri Events (Backend → Frontend)

| Event | Payload | Description |
|---|---|---|
| `status-tick` | `AppStatus` | State update, on change plus a sub-second heartbeat |
| `config-changed` | `AppConfig` | Config was modified (by any window or externally) |
| `audio-level` | `f32` | RMS audio level for the VU meter and overlay visualisers (while recording or monitoring), at most one per frame |
| `update-progress` | `{ downloaded, total }` | Bytes fetched so far while an update downloads |
| `update-installed` | `String` (version) | The new version is in place; the app is about to restart |
| `update-failed` | `String` | The update could not be installed; the running version is untouched |

---

## Build & Dev

```bash
# Development (hot-reload frontend, Rust recompiles on save)
npm run tauri dev

# Production build (AppImage on Linux, .exe/.msi on Windows)
npm run tauri build
```

The Vite dev server runs on `http://localhost:5173`. In dev mode, Tauri loads the frontend from Vite. In production, frontend assets are bundled into the binary.
