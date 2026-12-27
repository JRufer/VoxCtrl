# VoxCtrl

<p align="center">
  <img src="assets/voxctrl-say-hello-to-vox.webp" alt="Vox, the VoxCtrl mascot, adds a to-do and laughs at a joke from Hermes" width="800">
</p>

A high-performance, private, on-device voice-to-text dictation application and programmable **voice input broker** built natively with **Rust**, **Tauri 2**, and **Svelte 5**.

**Zero Telemetry • Zero Cloud • 100% On-Device** *(or Bring Your Own Homelab/Server STT)*

VoxCtrl acts as an intelligent desktop voice gateway, routing speech to any destination—typing directly into focused windows, invoking terminal agents, appending to journals, triggering shell commands, streaming to webhooks, or feeding local AI assistants.

---

## 📸 Screenshots

<p align="center">
  <img src="docs/screenshots/settings-engine.png" alt="VoxCtrl 1.0 Settings, Engine tab: the four speech backends as cards, with whisper.cpp selected, ready on Vulkan" width="800">
</p>

| Hotkeys | Voice Isolation |
|---|---|
| <img src="docs/screenshots/settings-hotkeys.png" alt="Settings, Hotkeys tab: three bindings shown as keycaps, each routed to an output target" width="400"> | <img src="docs/screenshots/settings-audio-voice-isolation.png" alt="Settings, Audio Input tab: the Voice Isolation card asking for a 20-second voice sample" width="400"> |
| **Dictation History** | **Updates** |
| <img src="docs/screenshots/history.png" alt="The Dictation History window: recent dictations grouped by day, with Copy, Type again and Send to" width="400"> | <img src="docs/screenshots/update-window.png" alt="The update window offering VoxCtrl 1.0.0, with the change log since the installed version" width="300"> |

---

## 🌟 Key Features

* **High-Performance Offline Speech Recognition**:
  * **whisper.cpp**: Native local inference via `whisper-rs` (GGUF models) with Vulkan/CUDA GPU compute and CPU fallback.
  * **Moonshine**: Streaming ONNX speech recognition. Runs on the CPU by default; optional WebGPU acceleration (Direct3D 12 on Windows, the Linux WebGPU AppImage on newer distros).
  * **Cohere Transcribe**: Cohere Transcribe 2 and Nano (Apache 2.0), 14 languages with a clean-dictation mode that drops fillers and repeats. Runs through transcribe.cpp in its own sidecar; Vulkan GPU by default.
  * **Parakeet TDT**: Ultra-fast non-autoregressive transcription via NVIDIA Parakeet ONNX models (including the 1.58-bit Redux variant). CPU by default; optional WebGPU acceleration.
  * **One GPU switch per engine, and a Speed test**: every engine has the same *GPU acceleration* checkbox and a chip showing the device in use. **Settings → Engine → Speed test** times each engine on the CPU and GPU on your machine and recommends the faster one — the GPU is several times faster for some engines and slower for others.
  * **Remote Speech Engine**: Offload transcription to any OpenAI-compatible `/v1/audio/transcriptions` network endpoint (Faster-Whisper, vLLM, Whisper standalone, or cloud APIs) with zero local RAM/VRAM overhead.
  * **VoxCtrl Server**: Run VoxCtrl's own engines (whisper.cpp, Moonshine, Parakeet) on another machine with `voxctrl-server`, in Docker or as a systemd service, and point the app's Remote Speech Engine at it. The AppImage is also the server: `./VoxCtrl-linux-x86_64-vulkan.AppImage --server`. The server can also do dictation cleanup, text-to-speech and AI processing for its clients, over an encrypted connection. See [docs/server.md](docs/server.md).
* **On-Device S1-mini Dictation Cleanup**:
  * Intelligent text normalization powered by Superwhisper's [s1-mini](https://huggingface.co/superwhisper/s1-mini-GGUF) (~480 MB download).
  * Runs in an isolated `voxctrl-llm-sidecar` process using `llama.cpp` with Vulkan GPU offload (switchable to CPU in Settings) and automatic CPU fallback.
  * Cleans spoken self-corrections, fixes punctuation and casing, and strips filler words while strictly preserving command keywords.
* **Private Dictation History**: The **History** window (tray menu → **History**) lists recent dictations to copy, type again, read aloud or send to another target. It's kept in memory only and forgotten after 24 hours or 50 entries by default. Keeping it between restarts is opt-in: the file is encrypted and its key lives in your desktop keyring. Any target can opt out with *Don't keep in history*. See [Privacy](docs/privacy.md#dictation-history).
* **Programmable Output Command Router (12 Delivery Types)**:
  * Route dictation to focused windows (`inject`), system clipboard (`clipboard`), shell commands (`exec`), FIFO pipes (`pipe`), TCP/Unix sockets (`socket`), markdown files (`file`), desktop bus (`dbus`), HTTP APIs (`http`), HMAC-signed webhooks (`webhook`), other MCP servers' tools (`mcp`), audio playback (`speak`), or conversational LLMs (`chat`).
  * **Spoken Voice Commands**: Say *"VoxCtrl notes, meeting recap"* to dynamically dispatch text to the command named **notes**.
  * **Multi-Target Broadcasting**: Bind a single hotkey gesture to broadcast a single dictation sequentially to multiple output targets.
* **Neural Text-to-Speech (TTS) Suite**:
  * 11 offline voice engines: **Phonon** (small and fast, English), **NeuTTS** (experimental, 7 languages and voice cloning, Linux), **Qwen3-TTS** (Alibaba Qwen, voice cloning in 10 languages), **Reverb-TTS** (fast voice cloning in 7 languages; needs an audio.cpp build with Reverb for now), **Kitten TTS 2** (multilingual built-in voices and voice cloning), **Breeze-TTS-2** (voice cloning), **VoxCPM2** (OpenBMB voice cloning), **Pocket-TTS** (voice cloning from reference clip), **Piper** (high-quality ONNX), **Inflect-Micro-v2** (ultra-lightweight 38 MB ONNX), and **eSpeak-NG** (instant fallback).
  * **On-Demand Memory Mode**: Automatically unloads heavy TTS neural models from RAM/VRAM after a configurable idle period (`tts.idle_unload_secs`).
* **Heads-Up HUD Overlay & Visuals**:
  * Transparent, click-through, voice-reactive animated HUD overlays with 8 distinct styles: **Ocean Wave** (tide pool with bobbing buoy), **Voice Card** (holographic card with 20×6 VU meter), **Waveform** (oscilloscope CRT trace), **Pulse Ring** (sonar radar dial), **Mono Bars**, **Neon Spectrum**, **Retro Terminal** and **Analog VU**.
  * Drop-in custom overlays: an `index.html` + `style.css` pair in the overlays folder, re-read from disk on every activation, so an edit shows up on the next dictation with no restart.
  * Floating command trigger HUD pills (`⚡ TARGET ▸ Text`) showing dispatched actions.
* **Privacy-Preserving Global Hotkeys**:
  * Registered via the XDG `GlobalShortcuts` portal on Linux (Wayland & X11) and native hooks on Windows.
  * VoxCtrl never monitors your keyboard keystrokes—the desktop simply notifies VoxCtrl when its registered shortcut is triggered.
  * Supports `hold`, `toggle`, `double_tap`, and `double_tap_hold` gestures.
* **Built-in Model Context Protocol (MCP) Server**:
  * Local JSON-RPC server (a Unix socket in `$XDG_RUNTIME_DIR` on Linux, also at `/tmp/voxctrl-mcp.sock`, or a named pipe on Windows) exposing `transcribe_voice`, `speak_text`, `get_status` and `set_target` tools to AI clients like Claude Desktop and Cursor, plus `get_recent_transcripts` and `wait_for_speech` (the agent's spoken replies, for a display that animates them) if you allow them. On Linux a second, observe-only socket offers just `get_status` and `wait_for_speech`.
* **First-Run Setup Wizard & In-App Updates**:
  * 7-step interactive wizard (`voxctrl --setup`) for instant microphone, engine, hotkey, and overlay configuration.
  * Self-contained updater that downloads each release, checks its SHA-256 digest and its [minisign signature](docs/release-signing.md), and atomically replaces the application binaries.
  * Redacted, allowlist-filtered one-click bug reporting.

---

## 🎯 Output Routing Targets

VoxCtrl turns your voice into a programmable router via `targets.toml`:

| Delivery Type | Mechanism | Primary Use Case |
| :--- | :--- | :--- |
| **`inject`** | Pastes the text (one Ctrl+V; your whole clipboard is backed up and restored), falling back to typing it via `wtype`/`ydotool` (Wayland), `xdotool` (X11) or `SendInput` (Windows). See [Pasting Dictation](docs/paste.md). | Standard dictation directly into any active editor, browser, or terminal. |
| **`clipboard`** | System clipboard population via `arboard`. | Quiet copying of notes, code snippets, or templates without modifying cursor focus. |
| **`exec`** | Spawns shell command with `{TEXT}` substitution (`shell=False` safety). | CLI automation (`git commit -m "{TEXT}"`, piping into local tools, web searches). |
| **`pipe`** | Writes transcription bytes to a local named FIFO pipe. | Interfacing with shell scripts, terminal agents, and background listeners. |
| **`socket`** | Streams text over TCP or Unix Domain Sockets. | Daemons, remote servers, containers, or background dev environments. |
| **`file`** | Appends transcriptions to files with prefixes and UTC timestamps. | Hands-free journaling, meeting logs, daily standup notes, or task lists. |
| **`dbus`** | Emits custom `ai.voxctrl.Dictation` DBus signals on the session bus. | Desktop notification triggers, system scripts, and desktop widget updates. |
| **`http`** | Dispatches HTTP POST/GET requests formatted with JSON payloads. | Webhooks, database ingestion pipelines, and REST service integration. |
| **`webhook`** | Dispatches HMAC-SHA256 signed HTTP POST requests. | Secure smart home automation triggers (e.g., Home Assistant) and secure APIs. |
| **`speak`** | Synthesizes speech aloud via the configured neural TTS engine. | Hearing spoken confirmation or audio feedback loopback. |
| **`chat`** | Chat with LLM: multi-turn conversation with Hermes or any OpenAI-compatible `/v1/chat/completions` API, or with your Vox AI Agent. | Conversational voice assistant talking to local or hosted LLMs (Ollama, llama.cpp, Hermes, Vox AI). |

---

## 🛠️ Architecture

VoxCtrl is designed with strict modularity, memory isolation, and high concurrency across 21 Rust workspace crates:

![VoxCtrl Audio Pipeline Architecture](assets/audio-pipeline-diagram.svg)

### Workspace Crates

| Crate | Responsibility |
| :--- | :--- |
| **`voxctrl-app`** | Tauri 2 application shell, Svelte IPC commands, system tray, and window management. |
| **`voxctrl-audio`** | `cpal` audio input stream, ring buffers, device enumeration, VAD, and RNNoise. |
| **`voxctrl-inference`** | Multi-engine STT runner (`whisper.cpp`, `Moonshine`, `Parakeet TDT`, `Cohere Transcribe`, and remote HTTP) and the CPU-vs-GPU Speed test (`bench.rs`). |
| **`voxctrl-llm-sidecar`** | Independent companion process running `llama.cpp` (`llama_cpp_2`) with Vulkan GPU offload and CPU fallback for S1-mini text cleanup. |
| **`voxctrl-cohere-sidecar`** | Companion process running Cohere Transcribe 2 / Nano through `transcribe.cpp` (Vulkan GPU or CPU). Separate because transcribe.cpp's ggml differs from whisper.cpp's. |
| **`voxctrl-llm`** | IPC client communicating with `voxctrl-llm-sidecar` and external OpenAI-compatible LLM endpoints. |
| **`voxctrl-routing`** | 11-way delivery router, voice command prefix matcher, and multi-target dispatch. |
| **`voxctrl-hotkeys`** | XDG Desktop Portal `GlobalShortcuts` integration and gesture state machine. |
| **`voxctrl-tts`** | Neural TTS orchestration (Phonon, NeuTTS, Qwen3-TTS, Reverb-TTS, Kitten TTS 2, Breeze-TTS-2, VoxCPM2, Pocket-TTS, Piper, Inflect, eSpeak) and idle memory unloading. |
| **`voxctrl-inject`** | Text delivery: paste (with clipboard restore) or typing; shortcut choice per focused window; key sending via XTEST, `wtype`, `ydotool`, the RemoteDesktop portal, `xdotool`. |
| **`voxctrl-clipboard`** | Full-format clipboard backup/restore on Windows, X11 and Wayland. |
| **`voxctrl-winput`** | Windows `SendInput`: Unicode typing, paste shortcuts, focused-window class. |
| **`voxctrl-mcp`** | Native Model Context Protocol (MCP) JSON-RPC server and client. |
| **`voxctrl-config`** | Hot-reloadable TOML and JSON configuration management and validation. |
| **`voxctrl-text`** | Snippet expansion, custom-vocabulary correction, spoken numbers, and the repetition-loop guard every transcript passes through. |
| **`voxctrl-history`** | Dictation history: in memory by default, encrypted on disk when the user opts in. |
| **`voxctrl-notes`** | Recording notes: cutting a long recording into parts, the note files, and having the agent write them in pieces. |
| **`voxctrl-dbus`** | The `ai.voxctrl` session-bus interface: status, control, and dictation signals. |
| **`voxctrl-ort`** | The one ONNX Runtime environment shared by every ONNX engine in the process. |
| **`voxctrl-update`** | GitHub release checking, SHA-256 and minisign signature verification, and atomic self-updating. |
| **`voxctrl-bugreport`**| Allowlist-redacted diagnostic bundle generation and GitHub issue submission. |
| **`voxctrl-pairing`** | Pairing codes and certificate pinning between the app and an encrypted VoxCtrl server. |
| **`voxctrl-server`** | Headless speech server: runs one STT model and serves it to VoxCtrl clients over an OpenAI-compatible HTTP API ([docs/server.md](docs/server.md)). |

---

## 📥 Installation

Pre-built binaries are available on the [Latest Releases](https://github.com/JRufer/VoxCtrl/releases/latest) page.

### Linux

**Arch, Manjaro, EndeavourOS, CachyOS** — install from the AUR. That's all on Wayland; on X11, also add `xdotool` so VoxCtrl can type into other windows:

> **The AUR packages are being repaired** and may not build or install at the moment. Until they are back, use the AppImage below: it runs on Arch as it is.

```
paru -S voxctrl-bin        # or: yay -S voxctrl-bin
sudo pacman -S --needed xdotool   # X11 sessions only
```

`voxctrl` (built from source) and `voxctrl-git` (latest `master`) are also available. See [Installation → Arch Linux](docs/installation.md#arch-linux-aur).

**Any other distribution:**

1. Download **`VoxCtrl-linux-x86_64-vulkan.AppImage`** or the **`.deb`** package from [Releases](https://github.com/JRufer/VoxCtrl/releases/latest).
2. Make it executable and run:
   ```bash
   chmod +x VoxCtrl-linux-x86_64-vulkan.AppImage
   ./VoxCtrl-linux-x86_64-vulkan.AppImage
   ```
   *The AppImage automatically utilizes Vulkan GPU acceleration if available, falling back gracefully to CPU compute.*

   On a newer distro (glibc 2.38+: Ubuntu 24.04, Fedora 39, Debian 13, Arch and similar) you can instead download **`VoxCtrl-linux-x86_64-vulkan-webgpu.AppImage`**, which also lets Moonshine and Parakeet use the GPU. Use the plain Vulkan AppImage on Ubuntu 22.04 and Debian 12.
3. On first launch, the **First-Run Setup Wizard** guides you through microphone selection, engine configuration, and hotkey binding. You can also re-launch it anytime with:
   ```bash
   voxctrl --setup
   ```

### Windows

1. Download **`VoxCtrl-windows-x86_64-webgpu.exe`** from [Releases](https://github.com/JRufer/VoxCtrl/releases/latest). *It can use Direct3D 12 WebGPU acceleration for Moonshine and Parakeet if a usable GPU is available (switch it on per engine in Settings → Engine, or run the Speed test), and otherwise runs on the CPU.*
2. Run the installer and launch VoxCtrl from the Start Menu or System Tray.

---

## 🔨 Building from Source

### Prerequisites

* **Rust**: `rustup default stable` (1.80+)
* **Node.js & npm**: Node.js 18+ and npm
* **CMake**: Required for building `whisper-rs` and `llama.cpp`

#### Linux Dependencies
Install required system packages:
* **Ubuntu / Debian**:
  ```bash
  sudo apt install -y build-essential cmake pkg-config libasound2-dev libvulkan-dev shaderc \
                      libssl-dev libglib2.0-dev libwebkit2gtk-4.1-dev libgtk-3-dev squashfs-tools
  # Runtime injection helpers (typing fallback; install at least one).
  # Pasting itself needs none of them on X11; on Wayland it uses wtype, ydotool
  # or the desktop's RemoteDesktop portal (permission dialog on first use).
  sudo apt install -y wtype    # For Wayland (wlroots compositors)
  sudo apt install -y xdotool  # For X11
  ```
* **Arch / CachyOS**:
  ```bash
  sudo pacman -S --needed base-devel cmake pkg-config alsa-lib vulkan-headers shaderc \
                          openssl glib2 webkit2gtk-4.1 gtk3 squashfs-tools wtype xdotool
  ```
* **Fedora**:
  ```bash
  sudo dnf install -y gcc-c++ cmake pkgconfig alsa-lib-devel vulkan-headers shaderc \
                      openssl-devel glib2-devel webkit2gtk4.1-devel gtk3-devel squashfs-tools wtype xdotool
  ```

#### Windows Dependencies
* [Visual Studio 2022 C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) (MSVC `cl.exe`)
* [CMake](https://cmake.org/download/) added to system `PATH`
* [Vulkan SDK](https://vulkan.lunarg.com/) (recommended for S1-mini GPU acceleration)

---

### Building on Linux

#### 1. Development Mode (with Live Reload)
```bash
git clone https://github.com/JRufer/VoxCtrl.git
cd VoxCtrl
npm install
cargo tauri dev
```

#### 2. Standalone Portable AppImage (Recommended)
Compile the standalone, hardware-accelerated, self-contained AppImage:
```bash
./build_appimage.sh
```
*This compiles `voxctrl-llm-sidecar` and `voxctrl`, packages frontend assets, bundles required GTK/WebKit helpers, applies host-fallback library stripping, and outputs `VoxCtrl-linux-x86_64-vulkan.AppImage` in the root folder.*

#### 3. Standard Production Build (deb & AppImage)
```bash
npm run build
# The sidecar is rebuilt by tauri's beforeBuildCommand; this keeps it on Vulkan.
VOXCTRL_SIDECAR_FEATURES=vulkan npx tauri build --features vulkan
```

---

### Building on Windows

Open an **x64 Native Tools Command Prompt for VS 2022**:

#### 1. Standard CPU Build
```bash
git clone https://github.com/JRufer/VoxCtrl.git
cd VoxCtrl
npm install
npm run build
cargo build --bin voxctrl-llm-sidecar --release
npx tauri build --bundles nsis
```

#### 2. GPU-Accelerated Build (WebGPU Direct3D 12)
Enables Direct3D 12 GPU acceleration for Moonshine and Parakeet via WebGPU and Vulkan for S1-mini:
```bash
npm run build
# The sidecar is rebuilt by tauri's beforeBuildCommand; this keeps it on Vulkan.
set VOXCTRL_SIDECAR_FEATURES=vulkan
npx tauri build --bundles nsis --features moonshine-webgpu,parakeet-webgpu
```
The resulting installer is saved to `src-tauri/target/release/bundle/nsis/`.

---

## ⚙️ Configuration

Configuration files are located in `~/.config/voxctrl/` (Linux) or `%APPDATA%\voxctrl\` (Windows). Changes hot-reload immediately.

### `config.json` (Core Application Settings)
```json
{
  "engine": {
    "backend": "moonshine",
    "moonshine": { "model_size": "base", "language": "en" },
    "whisper_cpp": { "model_size": "base", "device": "auto" },
    "parakeet": { "model_size": "tdt-0.6b-v3", "language": "auto" },
    "remote_openai": {
      "endpoint": "http://192.168.1.50:8000/v1",
      "model": "whisper-1",
      "timeout_secs": 30
    },
    "s1_mini": { "enabled": true, "styling": "semi-formal" }
  },
  "tts": {
    "engine": "pocket_tts",
    "memory_mode": "on_demand",
    "idle_unload_secs": 60
  },
  "ui": {
    "overlay_style": "ocean_wave",
    "command_overlay_duration_secs": 3.0
  }
}
```

### `targets.toml` (Output Routing Commands)
```toml
format_version = "1.1"

[[target]]
id = "default"
label = "Active Window"
delivery = "inject"

[[target]]
id = "notes"
label = "Meeting Notes"
delivery = "file"
file_path = "~/Documents/meeting_notes.md"
file_prefix = "- "
file_timestamp = true

[[target]]
id = "cmd_router"
label = "Voice Command Router"
delivery = "command"    # Listens for "VoxCtrl <target> <text>"
```

### `bindings.toml` (Global Shortcut Gestures)
```toml
format_version = "1.1"

[[binding]]
id = "dictate_hold"
label = "Dictate (Hold Space)"
keys = ["KEY_LEFTMETA", "KEY_SPACE"]
gesture = "hold"
target_id = "default"

[[binding]]
id = "type_and_log"
label = "Type & Append to Journal"
keys = ["KEY_LEFTCTRL", "KEY_LEFTMETA", "KEY_SPACE"]
gesture = "hold"
target_ids = ["default", "notes"]    # Broadcasts to both targets sequentially!
```

---

## 📚 Documentation Index

For in-depth guides, architectural references, and developer documentation:

| Guide | Description |
| :--- | :--- |
| **[Architecture](docs/architecture.md)** | Workspace crate design, concurrency model, and data flow. |
| **[Speech Recognition](docs/speech-recognition.md)** | Whisper.cpp, Moonshine, Parakeet, Cohere Transcribe, Remote STT, and S1-mini sidecar. |
| **[Output Routing](docs/routing.md)** | Comprehensive reference for all 11 delivery mechanisms. |
| **[Text-to-Speech](docs/tts.md)** | Engine setup, voice cloning, prompt design, and on-demand memory. |
| **[Global Hotkeys](docs/hotkeys.md)** | XDG portal shortcuts, gesture recognizer, and platform details. |
| **[Integrations](docs/integrations.md)** | Model Context Protocol (MCP), DBus, and OpenAI LLM API integration. |
| **[User Interface](docs/ui.md)** | HUD overlays, Cyber Obsidian settings dashboard, and system tray. |
| **[Overlays](docs/overlays.md)** | Every built-in overlay style, the window's lifecycle, and writing your own. |
| **[Configuration Reference](docs/configuration.md)** | Full schema definitions for all JSON and TOML configuration files. |
| **[Installation](docs/installation.md)** | Packages, per-distribution dependencies, and what lands where on disk. |
| **[Development](docs/development.md)** | Dev workflow, crate guide, identifying a build, and debugging packaged builds. |
| **[AppImage Build Process](docs/appimage_build_process.md)** | How the Linux bundle is assembled, and the runtime library policy behind it. |
| **[Privacy & Security](docs/privacy.md)** | Data sovereignty guarantees, verification steps, and zero-telemetry architecture. |
| **[Windows Testing Guide](docs/windows_testing.md)** | Comprehensive testing matrix and validation steps on Windows 11. |
| **[Windows Build Guide](docs/windows_build.md)** | Native Windows compilation steps and toolchain setup. |
| **[Bug Reporting](docs/bug_reports.md)** | Privacy-first diagnostic generation and submission. |

---

## 📄 License

VoxCtrl is open-source software licensed under the [MIT License](LICENSE).

---

## Buy me a coffee

If you find VoxCtrl useful, please consider supporting its development with a small contribution:

<a href="https://www.buymeacoffee.com/jrufer" target="_blank">
  <img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy Me A Coffee" height="60" width="217">
</a>

Thank you for your support! ❤️
  
