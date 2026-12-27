# VoxCtrl Documentation

VoxCtrl is a high-performance, privacy-first voice-to-text dictation application and programmable voice input broker. All processing happens 100% on-device with zero telemetry or cloud dependencies.

Global shortcuts are registered with your desktop through the XDG `GlobalShortcuts` portal, so **VoxCtrl does not read your keyboard** and needs no permission setup at all. See [Privacy & Security](./privacy.md) for exactly what it can see and how to verify it.

---

## Wiki Index

| Document | Description |
|---|---|
| [Overview](./overview.md) | What VoxCtrl does, key features, and design principles |
| [Privacy & Security](./privacy.md) | What VoxCtrl can see, what the installer touches, and how to verify both |
| [Release signing](./release-signing.md) | How releases are signed, how the updater verifies them, and the one-time key setup |
| [Architecture](./architecture.md) | System design, crate layout, data flow, concurrency model |
| [Audio Pipeline](./audio.md) | Audio capture, device management, VAD, resampling |
| [Speech Recognition](./speech-recognition.md) | Whisper engine, models, inference pipeline, post-processing |
| [Routing](./routing.md) | Output targets, hotkey bindings, delivery types |
| [Pasting Dictation](./paste.md) | How dictation is pasted, clipboard backup/restore, per-platform key sending, troubleshooting |
| [Hotkeys](./hotkeys.md) | Global shortcuts via the desktop portal, gestures, platform support |
| [Text-to-Speech](./tts.md) | TTS engines, voice packs, playback |
| [Realtime Speech Engine](./realtime-engine.md) | Design of the Remote Speech Engine's realtime protocol: streaming to llama.cpp's `/v1/realtime`, which models work, live text, failure handling |
| [Voice Isolation](./voice-isolation.md) | Transcribe only your own voice: recording the voice sample, turning it on in the app and on a server, GPU acceleration, the model and its licenses |
| [Integrations](./integrations.md) | MCP server, DBus service, OpenAI-compatible LLM API, webhooks |
| [To-dos, conversations and schedules](./daily.md) | The to-do list and past conversations a hosted agent keeps, and skills that run by themselves, such as a morning briefing |
| [Synced words](./synced-words.md) | One custom dictionary on all your devices, through your account |
| [Speech events](./speech-events.md) | The open, engine-neutral format `wait_for_speech` uses for what the voice is saying (modelled on the Web Speech API), for displays such as a talking face |
| [UI & Windows](./ui.md) | Svelte frontend, overlay, settings |
| [API Reference](./api.md) | Tauri IPC commands and frontend events |
| [Configuration](./configuration.md) | All config files, schemas, and options |
| [Installation & Setup](./installation.md) | Dependencies, building, running |
| [VoxCtrl Server](./server.md) | Run the speech models on another machine: Docker and systemd setup, connecting the app, configuration, security, troubleshooting |
| [Talking to an AI agent](./agents.md) | "Hey Carl, …": naming the agent, connecting the server to a Hermes agent, Docker and Tailscale layouts, approvals, privacy, and the `/v1/agent` API |
| [Recording notes](./recording-notes.md) | Record a meeting and have the agent write a summary, decisions and to-dos: how to use it, where the audio and the notes go |
| [Voice commands](./voice-commands.md) | The `voxctrl-commands` crate: wake phrases and every spoken command, one set of rules shared with VoxCtrl Keys |
| [Your account and hosted mode](./account.md) | Signing in to a VoxCtrl account (invite only during the beta), subscriber status, and hosted mode: what it changes, what Settings hides, and how turning it off restores your settings |
| [Clients Outside This Repository](./clients.md) | Clients of the server that live in other repositories (VoxCtrl Keys, the Android voice keyboard), what each relies on, and what to check before changing the server |
| [AUR packages](./aur.md) | How the Arch packages are built, checked and published, and the one-time AUR setup |
| [Development Guide](./development.md) | Dev environment, build system, crate structure |
| [Windows Build](./windows_build.md) | Building VoxCtrl on Windows |
| [Windows Port Plan](./windows_port_plan.md) | Audit and phased plan for full Windows 11 parity |
| [Windows Testing](./windows_testing.md) | Hand to a Windows tester: install, what to try, how to send a log |
| [Bug Reports](./bug_reports.md) | What Settings → Bug Report collects, what it never collects, and the four ways to send one |

---

## Quick Summary

```
Microphone → Audio Capture → Speech Inference (whisper.cpp / Moonshine / Parakeet / Cohere Transcribe / Remote)
                                          │
                                          ▼
                               Post-Processing & S1-mini Normalization
                                          │
                                          ▼
                                   Output Router
                                          │
                  ┌───────────────────────┴───────────────────────┐
                  │                                               │
             Inject text                                 Clipboard / File / HTTP /
             to window                                   Webhook / Socket / DBus /
                                                         MCP / Exec / Pipe / Speak / Chat
```

**Tech Stack:**
- **Frontend:** Svelte 5 + Tailwind CSS 4 + Vite 5
- **Desktop Shell:** Tauri 2 (Rust + WebView); the dictation overlay is a second `WebviewWindow`, not a separate process
- **Backend:** Rust (Tokio async), 16 specialized workspace crates
- **Speech Recognition:** whisper.cpp (GGUF, CPU/Vulkan/CUDA), Moonshine (ONNX, optional WebGPU), Parakeet TDT (ONNX, optional WebGPU), Cohere Transcribe (GGUF via transcribe.cpp sidecar, Vulkan), Remote Speech Engine (OpenAI-compatible)
- **Dictation Cleanup:** S1-mini (Qwen3-0.6B) via `voxctrl-llm-sidecar` (llama.cpp, Vulkan GPU offload with CPU fallback)
- **Text-to-Speech:** Phonon, NeuTTS, Qwen3-TTS, Reverb-TTS, Kitten TTS 2, Breeze-TTS-2, Piper, Pocket-TTS, Inflect-Micro-v2, VoxCPM2, eSpeak-NG (with on-demand idle unload)
- **Config:** TOML + JSON, hot-reloadable
