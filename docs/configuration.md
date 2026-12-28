# Configuration Reference

VoxCtrl uses three configuration files, all stored under `~/.config/voxctrl/`.

| File | Format | Purpose |
|---|---|---|
| `config.json` | JSON | Application settings |
| `targets.toml` | TOML | Output target definitions |
| `bindings.toml` | TOML | Hotkey binding definitions |

All files are **hot-reloaded** — the app watches for external changes and applies them without restart.

`voxctrl-server`, the optional headless speech server, has its own file,
`server.toml`, in the same directory. It is documented in
[VoxCtrl Server](./server.md#configuration-reference).

---

## config.json

Full schema with defaults:

```json
{
  "engine": {
    "backend": "whisper-cpp",
    "whisper_cpp": {
      "model_dir": "",
      "model_size": "tiny",
      "device": "auto",
      "threads": 0
    },
    "moonshine": {
      "model_size": "base",
      "language": "en",
      "device": "cpu"
    },
    "parakeet": {
      "model_size": "tdt-0.6b-v3",
      "language": "auto",
      "device": "cpu"
    },
    "cohere": {
      "model_size": "nano",
      "language": "auto",
      "device": "auto",
      "style": "clean"
    },
    "remote_openai": {
      "endpoint": "http://localhost:8000/v1",
      "api_key": null,
      "model": "whisper-1",
      "language": "",
      "timeout_secs": 30,
      "fallback": "none",
      "cleanup_on_server": false,
      "tls_fingerprint": null
    },
    "s1_mini": {
      "enabled": false,
      "styling": "semi-formal",
      "gpu": true,
      "app_styles": [
        { "app": "slack", "styling": "casual" },
        { "app": "thunderbird", "styling": "formal" }
      ]
    }
  },
  "audio": {
    "vad_threshold": 0.5,
    "input_device_index": null,
    "evdev_device": null,
    "noise_suppression": false,
    "gain": 1.0,
    "dynamic_stream": true,
    "max_recording_secs": 600,
    "voice_isolation": false,
    "voice_isolation_gpu": true
  },
  "ui": {
    "show_overlay": true,
    "show_command_overlay": true,
    "command_overlay_duration_secs": 3,
    "overlay_style": "blue_wave",
    "overlay_position": "center",
    "overlay_monitor": "primary",
    "auto_show_settings": false,
    "show_notification": false,
    "setup_completed": true
  },
  "features": {
    "remove_fillers": true,
    "custom_vocabulary": [],
    "sync_vocabulary": false,
    "spoken_punctuation": true,
    "auto_format_lists": true,
    "snippets": {},
    "snippets_without_insert": false,
    "early_command_detection": true,
    "paste_instead_of_typing": true,
    "paste_shortcut": "auto",
    "hands_free": false,
    "hands_free_phrases": ["send"],
    "hands_free_idle_secs": 180,
    "hands_free_pause_end": false,
    "hands_free_pause_ms": 1500,
    "hands_free_echo_cancel": true
  },
  "openai": {
    "enabled": false,
    "endpoint": "http://localhost:11434",
    "api_key": null,
    "model": "llama3.2:1b",
    "mode": "clean",
    "system_prompt": "Fix grammar and punctuation only. Return only the corrected text, no commentary.",
    "user_prompt": "{text}",
    "timeout_secs": 8,
    "on_server": false
  },
  "tts": {
    "enabled": false,
    "engine": "piper",
    "voice": "en-us-lessac-medium",
    "voice_dir": "",
    "stop_key": ["KEY_ESCAPE"],
    "response_overlay": true,
    "speed": 1.0,
    "volume": 1.0,
    "gpu": false,
    "hf_token": null,
    "pocket_tts": {
      "voice": "alba",
      "prewarm": false,
      "voice_dir": "",
      "gpu": false
    },
    "inflect_micro": {
      "model_dir": "",
      "seed": 0,
      "noise_scale": 0.667,
      "prewarm": false
    },
    "breeze_tts_2": {
      "voice_mode": "prompt",
      "speaker_prompt": "A calm and clear female voice speaking at a natural pace",
      "cloned_voice": "alba",
      "voice_dir": "",
      "model_dir": "",
      "prewarm": false,
      "gpu": false
    },
    "vox_cpm_2": {
      "voice_mode": "prompt",
      "speaker_prompt": "A calm young female voice speaking clearly with a gentle tone.",
      "cloned_voice": "alba",
      "voice_dir": "",
      "ultimate_cloning": false,
      "model_dir": "",
      "prewarm": false,
      "gpu": false
    },
    "kitten_tts_2": {
      "voice_mode": "preset",
      "voice": "Bruno",
      "cloned_voice": "",
      "voice_dir": "",
      "preset": "stable",
      "model_dir": "",
      "prewarm": false,
      "gpu": false
    },
    "reverb": {
      "voice_mode": "preset",
      "voice": "en_female_narrator",
      "cloned_voice": "",
      "voice_dir": "",
      "language": "",
      "model_dir": "",
      "prewarm": false,
      "gpu": false
    },
    "qwen3_tts": {
      "voice": "alba",
      "voice_dir": "",
      "language": "",
      "model_dir": "",
      "prewarm": false,
      "gpu": false
    },
    "neutts": {
      "voice_mode": "preset",
      "voice": "Amelia",
      "cloned_voice": "",
      "voice_dir": "",
      "language": "",
      "model_dir": "",
      "threads": 0,
      "prewarm": false
    },
    "audiocpp_server": "",
    "memory_mode": "always_loaded",
    "idle_unload_secs": 900,
    "snippets": {
      "VoxCtrl": "Vox Control"
    }
  },
  "mcp": {
    "server_enabled": false,
    "record_timeout": 15.0,
    "visual_feedback": true,
    "speech_feed": false
  },
  "history": {
    "enabled": true,
    "persist": false,
    "max_entries": 50,
    "max_age_hours": 24,
    "mcp_access": false
  },
  "notes": {
    "shortcut": []
  }
}
```

### `engine` section


The engine config supports four distinct speech-recognition backends.

**Top-level fields:**

| Key | Type | Values | Description |
|---|---|---|---|
| `backend` | string | `"whisper-cpp"` (default), `"moonshine"`, `"parakeet"`, `"cohere"`, `"remote-openai"` | Which speech-recognition backend to use. |

**`whisper_cpp` sub-object:**

| Key | Type | Default | Description |
|---|---|---|---|
| `model_size` | string | `"tiny"` | Whisper model to load (see valid values below). `tiny`/`tiny.en` auto-download silently on first launch; other sizes require an explicit download in Settings → Engine. |
| `device` | string | `"auto"` | `"auto"` uses the build's GPU backend (Vulkan or CUDA) when it has one; `"cpu"` never offloads. Settings → Engine writes these two values from its *GPU acceleration* checkbox. `"cuda"`/`"vulkan"` are accepted and mean the same as `"auto"`. |
| `threads` | integer | `0` | CPU thread count; 0 = one per physical core |
| `model_dir` | string | `""` | Custom model directory; empty = `~/.local/share/voxctrl/models/`. Supports `~` expansion. The directory must already exist. |

Valid `model_size` values: `tiny`, `tiny.en`, `base`, `base.en`, `small`, `small.en`, `medium`, `medium.en`, `large-v2`, `large-v3`, `large-v3-turbo`

The `.en` variants are English-only but slightly faster. `large-v3-turbo` is a distilled model balancing quality and speed.

**`moonshine` sub-object** (only used when `backend = "moonshine"`):

| Key | Type | Default | Description |
|---|---|---|---|
| `model_size` | string | `"base"` | `"base"` or `"tiny"` |
| `language` | string | `"en"` | BCP-47 language code (output label only) |
| `device` | string | `"cpu"` | `"cpu"` or `"auto"` (GPU when the build has an ONNX Runtime GPU provider; otherwise CPU). The GPU is opt-in because Moonshine runs part of its graph on the CPU and measured 5–7× slower on WebGPU; the Speed test checks your machine. |

> **Build requirement:** the Moonshine backend is a **default** compile-time
> feature, so a standard build includes it. It links ONNX Runtime, which is
> fetched at build time — a build made with `--no-default-features` omits it,
> and selecting `"moonshine"` then transparently falls back to `whisper-cpp`,
> still using the Whisper model configured above. The Settings → Engine panel
> shows whether Moonshine is available in the running build.

**`parakeet` sub-object** (only used when `backend = "parakeet"`):

| Key | Type | Default | Description |
|---|---|---|---|
| `model_size` | string | `"tdt-0.6b-v3"` | Parakeet model: `"tdt-0.6b-v3"` (INT8 ONNX), `"tdt-0.6b-v3-redux"` (1.58-bit Redux) or `"phonon-2"` (English-only Phonon-2) |
| `language` | string | `"auto"` | Target language code (ignored by `"phonon-2"`, which is English-only) |
| `device` | string | `"cpu"` | `"cpu"` or `"auto"` (GPU when the build has an ONNX Runtime GPU provider). Opt-in for the same reason as Moonshine: Parakeet's INT8 operations have no GPU kernel, so the GPU measured slower. |

**`cohere` sub-object** (only used when `backend = "cohere"`; added in 1.0.7, older files get these defaults):

| Key | Type | Default | Description |
|---|---|---|---|
| `model_size` | string | `"nano"` | `"nano"` (Nano 450M, Q5_K_M, ~390 MB), `"nano-q8"` (~530 MB), `"2b"` (Transcribe 2 2B, Q5_K_M, ~1.7 GB) or `"2b-q8"` (~2.4 GB) |
| `language` | string | `"auto"` | One of `ar`, `de`, `el`, `en`, `es`, `fr`, `it`, `ja`, `ko`, `nl`, `pl`, `pt`, `vi`, `zh`, or `"auto"`. Setting it helps short dictations; any other code is treated as `"auto"`. |
| `device` | string | `"auto"` | `"auto"` (the GPU backend `voxctrl-cohere-sidecar` was built with) or `"cpu"`. On by default: the whole model runs on the GPU. |
| `style` | string | `"clean"` | `"clean"` leaves out fillers, repeated words and false starts; `"verbatim"` keeps them. |

> **Install requirement:** Cohere Transcribe runs in the `voxctrl-cohere-sidecar`
> helper, which the release builds ship next to `voxctrl`. Without it, selecting
> `"cohere"` falls back to `whisper-cpp`. See
> [Speech recognition → Cohere Transcribe](./speech-recognition.md#cohere-transcribe-backend).

**`remote_openai` sub-object** (used when `backend = "remote-openai"` — Bring Your Own Voice Engine):

| Key | Type | Default | Description |
|---|---|---|---|
| `endpoint` | string | `"http://localhost:8000/v1"` | URL of the OpenAI-compatible speech-to-text service (e.g. `http://192.168.1.50:8000/v1` or `https://api.openai.com/v1`). |
| `api_key` | string or null | `null` | Optional Bearer token authentication. |
| `model` | string | `"whisper-1"` | Remote model name (e.g. `whisper-1`, `large-v3`). |
| `language` | string | `""` | Language code for transcription, or blank/auto. |
| `timeout_secs` | integer | `30` | How long the server gets to answer, in seconds (min 5, max 300). For a dictation it is counted from the moment you stop speaking, so it does not limit how long you may talk. |
| `fallback` | string | `"none"` | The on-device engine that transcribes while the server is unreachable: `"none"`, `"whisper-cpp"`, `"moonshine"`, `"parakeet"` or `"cohere"`. It runs with that engine's own section of this file (model, language, device) and is loaded only while the server is unreachable. With `"none"`, a dictation fails with an error instead. See [Remote Speech Engine → Fallback](./speech-recognition.md#fallback-when-the-server-is-unreachable). |
| `cleanup_on_server` | bool | `false` | Send S1-mini dictation cleanup to this server instead of running it on this computer. Needs a `voxctrl-server` 0.9.5 or newer with cleanup enabled. `engine.s1_mini` still decides whether and in which style a dictation is cleaned; when the server can't clean one, the text is typed as it was said. Ignored unless `backend` is `"remote-openai"`. See [Dictation cleanup on the server](./server.md#dictation-cleanup-on-the-server). |
| `tls_fingerprint` | string \| null | `null` | SHA-256 fingerprint of the server's certificate, filled in by pasting a pairing code under **Settings → Engine**. When set, the connection is encrypted, only that certificate is accepted, and `endpoint` must be an `https://` address. See [Encryption](./server.md#encryption). |
| `protocol` | string | `"http"` | How dictations reach the server. `"http"` uploads each one to `/v1/audio/transcriptions` and works with any OpenAI-compatible service, `voxctrl-server` included. `"realtime"` streams the microphone over a WebSocket to `/v1/realtime` (llama.cpp's `llama-server` with a streaming speech model) and gets the text back while you speak. See [Realtime protocol](./speech-recognition.md#realtime-protocol-llamacpp). |

**`s1_mini` sub-object** (dictation cleanup processor):

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Enable on-device text normalization using Superwhisper's fine-tuned S1-mini (Qwen3-0.6B) model. |
| `styling` | string | `"semi-formal"` | Text styling passed to S1-mini: `"semi-formal"`, `"formal"`, `"semi-casual"` or `"casual"` (all lowercase, no final full stop). Anything else is cleaned as `"semi-formal"`. See [Speech recognition](./speech-recognition.md#configuration--controls). |
| `gpu` | bool | `true` | Run cleanup on the GPU via the Vulkan sidecar. `false` forces the CPU. Takes effect on the next cleanup. Ignored when the bundled sidecar is a CPU build. |
| `app_styles` | array | `[]` | Styling per app: `{ "app": "...", "styling": "..." }` rules. When dictation starts, VoxCtrl notes the focused app (its window class on Linux, its program name on Windows); the first rule whose `app` text appears in that name, ignoring case, picks the styling, and any other app uses `styling`. The focused app is only looked up when there is at least one rule. Detection works on X11, Hyprland, Sway and Windows, and on KDE with `kdotool` installed; GNOME can't report it, so `styling` always applies there. |

> **Model files:** Enabling S1-mini requires downloading `s1-mini-q4_k_m.gguf` (~462 MB) and `tokenizer.json` (~11.4 MB) from Hugging Face (~480 MB download total). When toggled on in Settings → Post-Processing, VoxCtrl automatically checks for these files in `~/.local/share/voxctrl/models/s1-mini/` and downloads them if missing.

### `audio` section

| Key | Type | Default | Description |
|---|---|---|---|
| `vad_threshold` | float | `0.5` | Voice Activity Detection sensitivity (0.0–1.0); **higher = more sensitive** (lower RMS gate) |
| `input_device_index` | integer or null | `null` | CPAL device index; null = auto-detect |
| `evdev_device` | string or null | `null` | Linux evdev keyboard device path for hotkeys, e.g. `"/dev/input/event4"` |
| `noise_suppression` | bool | `false` | Run captured audio through RNNoise before transcription. Needs a build with the `noisereduce` feature (the shipped app has it); see [audio.md](audio.md#noise-suppression) |
| `gain` | float | `1.0` | Microphone amplification multiplier |
| `dynamic_stream` | bool | `true` | Open mic on-demand (true) vs. always-on (false) |
| `max_recording_secs` | integer | `600` | The longest one recording may run, in seconds. At the limit it stops as if the shortcut had been released: what was said is transcribed and a notification says why. `0` = no limit. Settings → Audio Input → Longest recording sets it in minutes. A held shortcut whose release never arrives is given up on 30 seconds after this limit (after an hour when there is no limit) |
| `voice_isolation` | bool | `false` | Transcribe only your own voice, learned from the voice sample recorded in Settings → Audio Input → Voice Isolation (stored as `~/.local/share/voxctrl/voice-sample.wav`). The switch there saves it at once and is disabled until a good sample exists. With the speech server as engine, the server isolates and the sample is sent to it; see [voice-isolation.md](voice-isolation.md) |
| `voice_isolation_gpu` | bool | `true` | Run voice isolation on the GPU when the build has a GPU provider (CUDA, WebGPU or CoreML); falls back to the CPU if it cannot start |

**VAD threshold note:** The threshold maps as `rms_gate = (1.0 - vad_threshold) * 0.006`. At 0.5 (default), the gate threshold is 0.003 RMS. At 1.0 (maximum sensitivity), there is no gate (0.0 RMS). At 0.0 (minimum sensitivity), the gate is 0.006 RMS.

### `ui` section

| Key | Type | Allowed | Default | Description |
|---|---|---|---|---|
| `show_overlay` | bool | | `true` | Show visual HUD overlay during recording |
| `show_command_overlay` | bool | | `true` | Show temporary UI overlay pill when a voice command trigger is activated |
| `command_overlay_duration_secs` | integer | `1`–`10` | `3` | Duration in seconds to display the voice command overlay pill |
| `show_live_text` | bool | | `true` | Show the words being transcribed, live, in the overlay, then the finished transcript. Runs extra transcription passes while recording; has no effect with the remote engine or a CPU-only medium/large Whisper model. See [Live transcript text](overlays.md#live-transcript-text) |
| `overlay_style` | string | `"voice_card"`, `"waveform"`, `"pulse"`, `"blue_wave"`, `"mono_bars"`, `"spectrum"`, `"terminal"`, `"vinyl"`, `"dark_pill"`, `"future"`, `"none"` | `"blue_wave"` | HUD visualization style |
| `overlay_position` | string | `"top"`, `"center"`, `"bottom"` | `"center"` | Screen positioning of the overlay window |
| `overlay_monitor` | string | `"primary"` or monitor name | `"primary"` | Specific display screen for visual overlay |
| `auto_show_settings` | bool | | `false` | Auto-show Settings window on startup |
| `show_notification` | bool | | `false` | Desktop toast notification after text delivery |
| `setup_completed` | bool | | `false` on a new install | Whether the first-run wizard has been finished. Absent from a config file written by an earlier VoxCtrl, which is read as `true` — an existing install has plainly been set up already, and must not be handed a setup wizard on upgrade |

### `features` section

| Key | Type | Default | Description |
|---|---|---|---|
| `remove_fillers` | bool | `true` | Strip filler words (`uh`, `um`, `hmm`, `er`, `ah`, etc.) |
| `spoken_punctuation` | bool | `true` | Convert spoken punctuation words to symbols (e.g. "period" → ".") |
| `auto_format_lists` | bool | `true` | Detect "first/second/third" patterns and reformat as a numbered list |
| `custom_vocabulary` | string[] | `[]` | Names and jargon. Words close to one of them are corrected to its spelling after transcription; ordinary English words are left alone. See [Speech recognition](speech-recognition.md#custom-vocabulary-correction) |
| `sync_vocabulary` | bool | `false` | Keep `custom_vocabulary` the same on your devices through your account (1.0.67). Signing out turns it off. See [Synced words](synced-words.md) |
| `snippets` | object | `{}` | Name → text map. "Insert my address" types the text saved as `my address`. See [Speech recognition](speech-recognition.md#snippet-expansion) |
| `snippets_without_insert` | bool | `false` | Also expand a snippet whose name is said without "insert" (1.0.72). Set to `true` once, when a config from before 1.0.72 has snippets, so they keep working as they did |
| `early_command_detection` | bool | `true` | Transcribe the first 6 seconds of a recording while it is still going, so a voice command shows its overlay and starts loading the TTS model before the hotkey is released. Routing is still decided by the final transcript. Skipped for the remote backend and CPU-only medium/large Whisper models |
| `paste_instead_of_typing` | bool | `true` | Deliver dictation to the focused window as one paste (your whole clipboard is backed up and restored) instead of typing it key by key. Falls back to typing if a paste cannot be sent. Has no effect on Linux Mint, where text is always typed. See [Pasting Dictation](paste.md) |
| `hands_free` | bool | `false` | Keep listening after "send" (Settings → Commands): during a `toggle` or `double_tap` recording, a lone "send" after a finished sentence delivers what was said so far and the recording carries on. Needs an on-device engine (the selected one, or the speech server's fallback), because "send" is only listened for on this computer. See [Voice commands](voice-commands.md#hands-free-mode-send) |
| `hands_free_phrases` | string[] | `["send"]` | The end phrases: one or two words each, checked by `EndPhrases::check`; invalid ones are ignored. Settings offers only "send" for now |
| `hands_free_idle_secs` | int | `180` | A hands-free recording stops after this many seconds without speech (at least 10) |
| `hands_free_pause_end` | bool | `false` | In a hands-free conversation with the agent, and in a turn said to it ("Hey Carl, …"), a pause of `hands_free_pause_ms` ends the turn as "send" does; plain dictation still needs "send". See [Voice commands](voice-commands.md#talking-with-the-agent-hands-free) |
| `hands_free_pause_ms` | int | `1500` | That pause, in milliseconds (kept to 500 to 5000) |
| `hands_free_echo_cancel` | bool | `true` | In a hands-free conversation, take the agent's voice out of the microphone with PipeWire's echo canceller so talking over a reply stops it. Without it (off, or PipeWire can't), the microphone is muted while the agent speaks |
| `paste_shortcut` | string | `"auto"` | `auto` (Ctrl+V, or what the focused window needs), `ctrl+v`, `ctrl+shift+v` or `shift+insert`. Force one only for a window automatic detection cannot identify, such as a native Wayland terminal on GNOME |

Example with snippets:
```json
"features": {
  "remove_fillers": true,
  "spoken_punctuation": true,
  "snippets": {
    "my address": "742 Evergreen Terrace, Springfield",
    "sign off": "Best regards,\nAlice"
  }
}
```

### `openai` section

LLM post-processing through any OpenAI-compatible API server — a local server or
a hosted provider. Exposed in the GUI under **Settings → OpenAI API**.

> Configs written before this section was renamed used the key `ollama`; that key
> is still accepted (via a serde alias) and loads transparently into `openai`.

Each request sends two chat messages: the **system prompt** (how to transform the
text) and the **user prompt** (the message itself). The user prompt must contain
`{text}`, which is replaced with the dictated speech.

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Enable LLM post-processing |
| `endpoint` | string | `"http://localhost:11434"` | OpenAI-compatible API base URL. A `/v1` suffix is optional — it is added automatically when missing (e.g. requests go to `{endpoint}/v1/chat/completions`). |
| `api_key` | string or null | `null` | API key sent as a `Bearer` token. Required by most remote providers; usually unnecessary for a local server. |
| `model` | string | `"llama3.2:1b"` | Model name |
| `mode` | string | `"clean"` | Preset that fills the system prompt in the GUI: `clean`/`formal`/`casual`/`bullet`/`concise`/`custom`. Built-in presets are read-only in the GUI; choose `custom` to edit `system_prompt`/`user_prompt`. Generation itself is driven by `system_prompt`/`user_prompt`. |
| `system_prompt` | string | `"Fix grammar and punctuation only…"` | System message describing the transformation. Empty = no system message. |
| `user_prompt` | string | `"{text}"` | User message template. Must contain `{text}`, replaced with the dictated speech. |
| `timeout_secs` | integer | `8` | HTTP request timeout in seconds |
| `on_server` | bool | `false` | Send AI processing through the VoxCtrl server at `engine.remote_openai.endpoint` (with its key and pairing), which answers with its own language model. `endpoint`, `api_key` and `model` here, and a hotkey's `openai_model`, are not used while this is on; prompts still are. Works with any `engine.backend`. Needs `voxctrl-server` 0.9.16 or newer with `[llm]` enabled. See [AI processing through the server](./server.md#ai-processing-through-the-server). |

> The legacy `custom_prompt` field (used when `mode` was `custom`) is migrated
> into `user_prompt` automatically the first time an old config is loaded.

### `tts` section

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Enable TTS subsystem. Turning it off stops the TTS worker straight away, so nothing (agent replies, MCP `speak_text`, Speak targets, response pipes) is spoken until it is on again |
| `engine` | string | `"espeak"` | Synthesis engine: `"phonon"`, `"neutts"`, `"kitten_tts_2"`, `"reverb"`, `"qwen3_tts"`, `"breeze_tts_2"`, `"vox_cpm_2"`, `"piper"`, `"pocket_tts"`, `"inflect_micro"`, `"espeak"`, or `"server"`. `"server"` has the VoxCtrl server at `engine.remote_openai.endpoint` synthesize with its own engine and voice, and plays the result here; see [VoxCtrl server](./tts.md#voxctrl-server) |
| `voice` | string | `"en-us-lessac-medium"` | Active Piper voice name (hyphen-delimited, e.g. `"en-us-ryan-high"`) |
| `voice_dir` | string | `""` | Directory for Piper voice files; empty = `~/.local/share/voxctrl/piper-voices/`. Supports `~` expansion. |
| `stop_key` | string[] | `["KEY_ESCAPE"]` | Keys that cancel current TTS playback |
| `response_overlay` | bool | `true` | Show overlay indicator while TTS is speaking |
| `speed` | float | `1.0` | Speech synthesis speed multiplier (0.5 – 2.0); not used by Pocket-TTS, Kitten TTS 2, Reverb-TTS or Qwen3-TTS |
| `volume` | float | `1.0` | Playback volume of spoken output (0.0 – 1.5): `0.0` is silent, `1.0` the engine's own level, above `1.0` louder (the loudest engines may clip). Works with every engine, including `"server"`, since it is applied where the audio plays. Saving a change also applies it to speech already playing |
| `gpu` | bool | `false` | Enable GPU acceleration (CUDA) for Piper |
| `breeze_tts_2` | object | | Breeze-TTS-2 engine sub-configuration (see below) |
| `vox_cpm_2` | object | | VoxCPM2 engine sub-configuration (see below) |
| `kitten_tts_2` | object | | Kitten TTS 2 engine sub-configuration (see below) |
| `phonon` | object | | Phonon engine sub-configuration (see below) |
| `reverb` | object | | Reverb-TTS engine sub-configuration (see below) |
| `qwen3_tts` | object | | Qwen3-TTS engine sub-configuration (see below) |
| `neutts` | object | | NeuTTS engine sub-configuration (see below) |
| `audiocpp_server` | string | `""` | Path to an `audiocpp_server` binary used by every audio.cpp engine instead of the one VoxCtrl manages. Reverb-TTS needs one built with the `reverb` family; see [tts.md](tts.md#reverb-tts-neural-7-languages-voice-cloning). Empty = managed |
| `server_engine` | string | `""` | With `engine: "server"`: which of the server's engines to speak with, by id (e.g. `"kitten_tts_2"`). Empty means the server's default |
| `server_voice` | string | `""` | With `engine: "server"`: a voice of that engine, or `"custom:<name>"` for one of this computer's own voice clips, which is uploaded to the server. Empty means the engine's default on the server |
| `pocket_tts` | object | | Pocket-TTS engine sub-configuration (see below) |
| `inflect_micro` | object | | Inflect-Micro-v2 engine sub-configuration (see below) |
| `memory_mode` | string | `"always_loaded"` | `"always_loaded"` keeps the model resident for the session; `"on_demand"` loads it when it is needed and unloads it again after `idle_unload_secs` of no use. Affects the model-backed engines (Pocket-TTS, Breeze-TTS-2, VoxCPM2, Inflect-Micro-v2) — Piper and eSpeak hold no model between utterances. |
| `idle_unload_secs` | int | `900` (15 min) | Idle time before the model is unloaded in `"on_demand"` mode. The countdown restarts on every use. Values below 30s are clamped to 30s. |
| `snippets` | object | | Word/phrase pronunciation overrides expanded prior to synthesis (e.g. `{"VoxCtrl": "Vox Control"}`) |

**`breeze_tts_2` sub-object:**

[Breeze-TTS-2](https://huggingface.co/BreezeBlue/Breeze-TTS-2) is a bilingual speech generation model with reference voice cloning, released under the **BreezeBlue Research and Non-Commercial License**. VoxCtrl runs it through [audio.cpp](https://github.com/0xShug0/audio.cpp); the GGUF model mirror is ungated, so no HuggingFace token is needed to download it — Settings and the setup wizard still show the non-commercial license warning before you do. The model also advertises natural-language Voice Design prompts, but audio.cpp doesn't reliably apply them, so the UI only offers Voice Cloning (`speaker_prompt`/`voice_mode: "prompt"` remain in the config for compatibility).

| Key | Type | Default | Description |
|---|---|---|---|
| `voice_mode` | string | `"prompt"` | `"prompt"` for Voice Design, `"clone"` to use a reference audio clip from `voice_dir` |
| `speaker_prompt` | string | `"A calm and clear female voice speaking at a natural pace"` | Natural-language prompt describing the desired speaker voice for Voice Design |
| `cloned_voice` | string | `"alba"` | Voice ID from the shared voice folder, used in `"clone"` mode |
| `voice_dir` | string | `""` | Directory holding reference clips; empty = `~/.local/share/voxctrl/cloned-tts-voices/` |
| `model_dir` | string | `""` | Directory holding the GGUF model; empty = `~/.local/share/voxctrl/models/breeze-tts-2/` |
| `prewarm` | bool | `false` | Pre-warm the model on startup for faster first synthesis (see [tts.md](tts.md#pre-warming)) |
| `gpu` | bool | `false` | Run synthesis on the GPU via Vulkan; falls back to the CPU whenever no usable Vulkan device is found |

**`vox_cpm_2` sub-object:**

[VoxCPM2](https://huggingface.co/openbmb/VoxCPM2) is an Apache-2.0 open-weight model by OpenBMB offering high quality 24 kHz speech synthesis with Voice Design and Voice Cloning.

| Key | Type | Default | Description |
|---|---|---|---|
| `voice_mode` | string | `"prompt"` | `"prompt"` for Voice Design, `"clone"` for reference voice clip cloning |
| `speaker_prompt` | string | `"A calm young female voice speaking clearly with a gentle tone."` | Natural-language prompt for Voice Design |
| `cloned_voice` | string | `"alba"` | Reference voice clip ID from `voice_dir` |
| `voice_dir` | string | `""` | Directory holding custom `.wav` reference clips; empty = `~/.local/share/voxctrl/cloned-tts-voices/` |
| `ultimate_cloning` | bool | `false` | Enables Ultimate Cloning when paired audio + transcript files are available |
| `model_dir` | string | `""` | Directory holding the GGUF model; empty = `~/.local/share/voxctrl/models/voxcpm2/` |
| `prewarm` | bool | `false` | Pre-warm the model on startup for faster first synthesis (see [tts.md](tts.md#pre-warming)) |
| `gpu` | bool | `false` | Enable Vulkan GPU acceleration |

**`kitten_tts_2` sub-object:**

[Kitten TTS 2](https://huggingface.co/KittenML/kitten-tts-2) is a 1.7B-parameter multilingual speech model by KittenML, released under the **Stellon Labs Community License** (free for personal, research and non-commercial use; commercial use needs registration with Stellon Labs and ends above USD $1M revenue or funding). See [tts.md](tts.md#kitten-tts-2-neural-multilingual-voice-cloning).

| Key | Type | Default | Description |
|---|---|---|---|
| `voice_mode` | string | `"preset"` | `"preset"` for a voice built into the model, `"clone"` for a reference clip from `voice_dir` |
| `voice` | string | `"Bruno"` | Built-in voice name, case-sensitive (e.g. `"Luna"`, `"German"`) |
| `cloned_voice` | string | `""` | Reference clip ID from `voice_dir`; needs a matching `<id>.txt` transcript |
| `voice_dir` | string | `""` | Directory holding custom `.wav` reference clips; empty = `~/.local/share/voxctrl/cloned-tts-voices/` |
| `preset` | string | `"stable"` | Sampling preset: `"stable"` or `"expressive"` |
| `model_dir` | string | `""` | Directory holding the GGUF model; empty = `~/.local/share/voxctrl/models/kitten-tts-2/` |
| `prewarm` | bool | `false` | Pre-warm the model on startup for faster first synthesis (see [tts.md](tts.md#pre-warming)) |
| `gpu` | bool | `false` | Enable Vulkan GPU acceleration (experimental for this model) |

**`phonon` sub-object:**

[Phonon 31m](https://huggingface.co/gradium/phonon-31m-en) is Gradium's 31M-parameter English model, run inside the app on the CPU, under **Apache 2.0**. See [tts.md](tts.md#phonon-neural-in-process-english).

| Key | Type | Default | Description |
|---|---|---|---|
| `voice` | string | `"default"` | `"default"` for the model's own voice, or an English catalog voice by name (e.g. `"Easton"`, `"Maeve"`) |
| `model_dir` | string | `""` | Directory holding the checkpoint; empty = `~/.local/share/voxctrl/models/phonon-31m-en/` |
| `threads` | number | `0` | CPU threads for synthesis; 0 = automatic (two) |
| `prewarm` | bool | `false` | Pre-warm the model on startup for faster first synthesis (see [tts.md](tts.md#pre-warming)) |

**`reverb` sub-object:**

[Reverb-TTS](https://huggingface.co/software-mansion/Reverb-TTS) is a 297M-parameter voice-cloning model by Software Mansion for seven languages, released under **CC BY-NC 4.0** (non-commercial). It needs `audiocpp_server` set to a build with the `reverb` family. See [tts.md](tts.md#reverb-tts-neural-7-languages-voice-cloning).

| Key | Type | Default | Description |
|---|---|---|---|
| `voice_mode` | string | `"preset"` | `"preset"` for a voice built into the model, `"clone"` for a reference clip from `voice_dir` |
| `voice` | string | `"en_female_narrator"` | Built-in voice id, e.g. `"de_female_standard"` |
| `cloned_voice` | string | `""` | Reference clip ID from `voice_dir`; needs a matching `<id>.txt` transcript |
| `voice_dir` | string | `""` | Directory holding custom `.wav` reference clips; empty = `~/.local/share/voxctrl/cloned-tts-voices/` |
| `language` | string | `""` | `"en"`, `"de"`, `"fr"`, `"es"`, `"it"`, `"pl"` or `"pt"`; empty = the preset's own language (English for a clone) |
| `model_dir` | string | `""` | Directory holding the GGUF model; empty = `~/.local/share/voxctrl/models/reverb-tts/` |
| `prewarm` | bool | `false` | Pre-warm the model on startup for faster first synthesis (see [tts.md](tts.md#pre-warming)) |
| `gpu` | bool | `false` | Enable Vulkan GPU acceleration |

**`qwen3_tts` sub-object:**

[Qwen3-TTS 0.6B Base](https://huggingface.co/Qwen/Qwen3-TTS-12Hz-0.6B-Base) is Alibaba Qwen's voice-cloning model for ten languages, under **Apache 2.0**. Every voice is cloned from a clip. See [tts.md](tts.md#qwen3-tts-neural-10-languages-voice-cloning).

| Key | Type | Default | Description |
|---|---|---|---|
| `voice` | string | `"alba"` | A built-in clip (`"alba"`, `"anna"`, `"vera"`, `"charles"`, `"michael"`) or the filename stem of a clip in `voice_dir`. A matching `<id>.txt` transcript gives a full clone; without one only the speaker's timbre is used |
| `voice_dir` | string | `""` | Directory holding custom `.wav` reference clips; empty = `~/.local/share/voxctrl/cloned-tts-voices/` |
| `language` | string | `""` | `"zh"`, `"en"`, `"ja"`, `"ko"`, `"de"`, `"fr"`, `"ru"`, `"pt"`, `"es"` or `"it"`; empty = worked out from the text |
| `model_dir` | string | `""` | Directory holding the GGUF model; empty = `~/.local/share/voxctrl/models/qwen3-tts/` |
| `prewarm` | bool | `false` | Pre-warm the model on startup for faster first synthesis (see [tts.md](tts.md#pre-warming)) |
| `gpu` | bool | `false` | Enable Vulkan GPU acceleration |

**`neutts` sub-object:**

[NeuTTS Mini 1](https://github.com/neuphonic/neutts) is Neuphonic's small model for seven languages, under the **NeuTTS Open License 1.1**. Experimental, Linux only. See [tts.md](tts.md#neutts-experimental-neural-7-languages-voice-cloning).

| Key | Type | Default | Description |
|---|---|---|---|
| `voice_mode` | string | `"preset"` | `"preset"` for a built-in voice, `"clone"` for a clip of your own |
| `voice` | string | `"Amelia"` | The built-in voice, by name |
| `cloned_voice` | string | `""` | In clone mode: the filename stem of a clip in `voice_dir`, with what is said in it in `<id>.txt` |
| `voice_dir` | string | `""` | Directory holding custom `.wav` reference clips; empty = `~/.local/share/voxctrl/cloned-tts-voices/` |
| `language` | string | `""` | `"en"`, `"fr"`, `"de"`, `"es"`, `"it"`, `"pt"` or `"ko"`; empty = the built-in voice's own language, or English for a clip |
| `model_dir` | string | `""` | Directory holding the model; empty = `~/.local/share/voxctrl/models/neutts-mini-1/` |
| `threads` | int | `0` | Processor threads; 0 = automatic (2) |
| `prewarm` | bool | `false` | Load the model on startup for a faster first reply (see [tts.md](tts.md#pre-warming)) |

**`pocket_tts` sub-object:**

Pocket-TTS's built-in voices each resolve to a precomputed embedding shipped
alongside the model; a custom `.wav` clip dropped into `voice_dir` is instead
cloned live. VoxCtrl runs it through [audio.cpp](https://github.com/0xShug0/audio.cpp) — the GGUF model mirror is ungated, so no HuggingFace token is needed.

| Key | Type | Default | Description |
|---|---|---|---|
| `voice` | string | `"alba"` | Bundled voice ID (`"alba"`, `"anna"`, `"vera"`, `"charles"`, `"michael"`), or the filename stem of a custom clip in `voice_dir` |
| `prewarm` | bool | `false` | Pre-warm the model on startup for faster first synthesis (see [tts.md](tts.md#pre-warming)) |
| `voice_dir` | string | `""` | Directory scanned for custom `.wav` voice clips; empty = `~/.local/share/voxctrl/cloned-tts-voices/`. Drop a `<id>.wav` file in to add it to the voice list — naming it after a built-in voice (e.g. `alba.wav`) overrides that voice's embedding and clones from the clip instead. Supports `~` expansion. |
| `gpu` | bool | `false` | Enable Vulkan GPU acceleration |

**`inflect_micro` sub-object:**

[Inflect-Micro-v2](https://huggingface.co/owensong/Inflect-Micro-v2) is a ~9.4M-parameter VITS-family
ONNX model with a single fixed English voice at 24 kHz, so it has no voice setting. Requires the
`inflect-micro` cargo feature at build time and `espeak-ng` at runtime; speaking rate comes from the
shared `tts.speed`. See [tts.md](tts.md) for the full engine notes.

| Key | Type | Default | Description |
|---|---|---|---|
| `model_dir` | string | `""` | Directory holding the ONNX graphs and phoneme vocabulary; empty = `~/.local/share/voxctrl/models/inflect-micro/`. Point at an existing copy to skip downloading. Supports `~` expansion. |
| `seed` | int | `0` | Sampling seed. The model is deterministic for a fixed seed, so repeated synthesis of the same text is identical. |
| `noise_scale` | float | `0.667` | Latent sampling temperature (0.0 – 1.0) — higher is more varied, lower is flatter |
| `prewarm` | bool | `false` | Load the ONNX graphs on startup so the first synthesis has no load delay |


### `mcp` section

| Key | Type | Default | Description |
|---|---|---|---|
| `server_enabled` | bool | `false` | Run the MCP socket server. Applies without a restart: off, the socket answers nothing |
| `record_timeout` | float | `15.0` | How long `transcribe_voice` listens when the MCP client passes no `timeout_seconds`. Read per call, so a change applies without restarting the server; a non-positive value falls back to `15.0` |
| `visual_feedback` | bool | `true` | Show overlay indicator while MCP server is listening to microphone |
| `speech_feed` | bool | `false` | Let MCP clients follow what the agent says aloud through the read-only `wait_for_speech` tool. While off, the tool isn't listed. See [MCP → `wait_for_speech`](mcp_documentation.md#wait_for_speech). |

The server listens on `$XDG_RUNTIME_DIR/voxctrl-mcp.sock` on Linux (falling back to `/tmp/voxctrl-mcp.sock` without a runtime folder), with `/tmp/voxctrl-mcp.sock` kept as a link to it for older client configs, and on `\\.\pipe\voxctrl-mcp` on Windows. On Linux it also listens on the observe-only `$XDG_RUNTIME_DIR/voxctrl-mcp-observe.sock`, which offers only `get_status` and `wait_for_speech` (it has no `/tmp` fallback).

### `history` section

The History window (tray menu → History). Private by default: memory only, closed to MCP clients. See [Privacy → Dictation history](privacy.md#dictation-history).

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `true` | Keep recent dictations. Turning it off also clears them. |
| `persist` | bool | `false` | Keep history between restarts, encrypted (XChaCha20-Poly1305) in `~/.local/share/voxctrl/history/history.bin`, with the key in the system keyring (Linux) or protected by DPAPI (Windows). Refused, and turned back off, when no keyring is available. Turning it off deletes the file and the key. |
| `max_entries` | int | `50` | The most dictations kept, oldest dropped first. At most `1000`. |
| `max_age_hours` | int | `24` | Dictations older than this are dropped. `0` keeps them until `max_entries` pushes them out. |
| `mcp_access` | bool | `false` | Let MCP clients read recent dictations through `get_recent_transcripts`. While off, the tool isn't listed. |

### `notes` section

[Recording notes](recording-notes.md) (tray menu → Notes and to-dos).

| Key | Type | Default | Description |
|---|---|---|---|
| `shortcut` | list of strings | `[]` | Keys that start and stop recording notes, such as `["ctrl", "alt", "n"]`. Set in the Notes window → **Shortcut**. Empty means no shortcut |

### Updates

```json
"updates": {
  "check_automatically": false,
  "skipped_version": null
}
```

| Key | Type | Default | Description |
|---|---|---|---|
| `check_automatically` | bool | `false` | Ask GitHub about a minute after launch, then once a day, whether a newer release is out. A new one shows in the tray menu with one notification; nothing installs until you choose to. Never runs on a package-manager install (`/usr`, `/opt`, `/nix/store`, so AUR too) or a development build. Read on every tick, so changing it needs no restart. |
| `skipped_version` | string \| null | `null` | Set by **Skip this version** in the update window. Automatic checks stay quiet about this version; a newer one is still raised, and a manual check always shows what it finds. Cleared when an update installs. |

Configs written by 0.6.3 or earlier may still hold `"updates": {"auto_check": true}`.
That key is ignored: it defaulted to on, so it is not a choice the user made.

Every check — manual, automatic or over D-Bus — is the same unauthenticated
`GET` to `api.github.com/repos/JRufer/VoxCtrl/releases/latest`, with a
`User-Agent` of `VoxCtrl/<version>` and nothing else: no machine, user or
install identifier. See [privacy.md](privacy.md#network).

### `agent` section

Voice conversations with an AI agent. See [Talking to an AI agent](./agents.md).

```json
"agent": {
  "enabled": false,
  "on_server": true,
  "name": "",
  "also_heard_as": [],
  "url": "http://127.0.0.1:8642",
  "api_key": null,
  "instructions": "",
  "timeout_secs": 300,
  "idle_minutes": 30,
  "reply_window_secs": 15,
  "direct": false,
  "speak_replies": true,
  "keep_card_pinned": false,
  "kind": "hermes",
  "local_targets": [],
  "remote_commands": false,
  "run_schedules": false,
  "allow_test_attestation": false
}
```

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Nothing is sent to an agent until this is on. |
| `on_server` | bool | `true` | Run turns through the VoxCtrl server under `engine.remote_openai`, which holds the agent's address and key. `false` = this app talks to the agent itself, with `url` and `api_key`. |
| `name` | string | `""` | The agent's name: "Hey &lt;name&gt;" wakes it (instead of "Hey Vox"), and it is told it is called that every turn. Empty = "Vox". With `on_server`, the server's name for its agent replaces it; in hosted mode it is the account's. A saved `"Hermes"`, the old default, is cleared once on upgrade (1.0.21). |
| `also_heard_as` | string[] | `[]` | Other ways the speech engine writes the name ("Karl" for Carl); each counts as the name. |
| `legacy_name_checked` | bool | `false` | Internal: set once the old default name has been cleared. |
| `url` | string | `"http://127.0.0.1:8642"` | The agent's API address, without `/v1`. Direct connection only. |
| `api_key` | string \| null | `null` | The agent's key (Hermes's `API_SERVER_KEY`). Direct connection only. |
| `instructions` | string | `""` | Added to the agent's own prompt every turn. Empty = ask for short, speakable answers. Direct connection only. |
| `timeout_secs` | number | `300` | Longest one turn may run. Direct connection only. |
| `idle_minutes` | number | `30` | Minutes without a turn before the next one starts a new conversation. Direct connection only. |
| `reply_window_secs` | number | `15` | Seconds after a reply in which the next dictation goes back to the agent with no wake word. `0` = off. |
| `speak_replies` | bool | `true` | Read replies aloud with the text-to-speech engine (which must be enabled). |
| `keep_card_pinned` | bool | `false` | Keep the reply on the overlay until the next dictation. |
| `kind` | string | `"hermes"` | Which agent's API: `hermes`, or `voxagent` for the hosted VoxCtrl agent. Direct connection only; with `on_server` the server's `[agent] kind` decides. |
| `allow_test_attestation` | bool | `false` | Trust a hosted agent's development test attestation, which proves nothing about what it runs. Direct connection only; development servers only. See [agents.md](agents.md#attestation). |
| `local_targets` | string[] | `[]` | Ids of output targets a hosted agent may ask to send text to, each only after you say yes. The agent sees their ids and labels, never what they run. See [agents.md](agents.md#the-hosted-voxctrl-agent). |
| `remote_commands` | bool | `false` | While signed in to a VoxCtrl account, let the account's phone (VoxCtrl Keys) have its agent use the `local_targets` on this computer, each approved on the phone (1.0.34). See [agents.md](agents.md#remote-agent-commands). |
| `run_schedules` | bool | `false` | Run the hosted agent's skills that have a schedule from this computer, at their times (1.0.66). Each run is a turn of the plan, so turn it on for one device. See [Skills on a schedule](daily.md#skills-on-a-schedule). |

### `account` section

Signing in to a VoxCtrl account and hosted mode (1.0.15). Set from Settings →
Account; see [account.md](account.md). The session token is not here: it is in
`~/.local/share/voxctrl/account/session.json`, readable only by you.

| Key | Type | Default | Description |
|---|---|---|---|
| `server` | string | `""` | The account server's address (`https://…`). Empty: the hosted agent's address, when `agent.kind` is `voxagent`. |
| `username` | string | `""` | Who is signed in; empty when signed out. Shown only. |
| `hosted_mode` | bool | `false` | Dictation, speech and the agent run on the VoxCtrl service. Changed through Settings → Account, which also writes the `engine`, `tts`, `agent` and `openai` keys it manages and puts them back when it is turned off. Editing this key by hand changes nothing else. |
| `offline_fallback` | bool | `false` | In hosted mode, transcribe with Parakeet on this computer while the service can't be reached (sets `engine.remote_openai.fallback`). |
| `own_tts_engine` | bool | `false` | In hosted mode, speak with the `tts.engine` picked under Settings → Text-to-Speech instead of the account's Phonon voice; hosted mode then leaves `tts.engine` alone, also when it is turned off. Set by picking an engine other than Phonon there; picking Phonon clears it (1.0.33). |
| `own_speech_engine` | bool | `false` | In hosted mode, dictate with the engine picked under Settings → Engine (your own VoxCtrl server, or a model here) instead of the service; hosted mode then leaves `engine.backend` and `engine.remote_openai` alone, also when it is turned off. Set by picking an engine there; picking Vox Services clears it (1.0.41). |
| `speech_not_offered` | bool | `false` | In hosted mode, the account hands out no speech server, so dictation uses `engine.backend` as picked. Written by the app from what the account last said (1.0.62). |


---

## targets.toml

Each output destination is a `[[target]]` block.

### Minimal example
```toml
[[target]]
id = "default"
label = "Focused Window"
delivery = "inject"
```

### All common fields
```toml
[[target]]
id = "my_target"
label = "My Target"
delivery = "inject"

# Text formatting
strip_newlines = false        # Default: false. Replaces newlines with spaces and strips \r (inject and command targets)

# Privacy
skip_history = false          # Default: false. true keeps this target's dictations out of the History window (tray → History)

# Per-target post-processing overrides (all optional; null = inherit global)
[my_target.processing]
remove_fillers = true
spoken_punctuation = true
auto_format_lists = true
code_mode = false
```

### Delivery-specific fields

**`file`:**
```toml
delivery = "file"
file_path = "~/Documents/notes.md"
file_prefix = "- "
file_timestamp = true          # Default: true
file_timestamp_format = "%Y-%m-%dT%H:%M:%SZ"   # strftime pattern, rendered in UTC
file_mode = "append"           # "append" or "write"
```

**`http`:**
```toml
delivery = "http"
http_url = "http://localhost:8080/voice"
http_method = "POST"           # Default: "POST"
# Optional: custom headers and JSON template
```

**`webhook`:**
```toml
delivery = "webhook"
webhook_url = "https://example.com/hook"
webhook_secret = "my-hmac-secret"
```

Note: `webhook` uses `webhook_url`, while `http` uses `http_url`.

**`exec`:**
```toml
delivery = "exec"
command = "/usr/local/bin/handle-voice.sh"
```

**`socket`** (supports Unix and TCP):
```toml
delivery = "socket"
socket_unix = "/tmp/myapp.sock"    # Unix domain socket
# OR:
socket_host = "127.0.0.1"
socket_port = 9000
```

**`pipe`:**
```toml
delivery = "pipe"
pipe_path = "/tmp/voice.fifo"
```

**`speak`:**
```toml
delivery = "speak"
```

**`command`** — Voice Command Router (routes speech based on spoken target names):
```toml
delivery = "command"
```
See [Output Routing](routing.md#command--voice-command-router) for dynamic keyword parsing rules and conversational lead-in examples.

**`chat`** — Chat with LLM: Hermes or another OpenAI-compatible API, with history, or the Vox AI Agent (`chat_provider = "voxai"`, no other `chat_*` fields):
```toml
delivery = "chat"
chat_provider = "openai"               # openai (Hermes / OpenAI-compatible) | voxai
chat_url = "http://localhost:8080"     # /v1 suffix optional
chat_model = "hermes-4-14b"
chat_system_prompt = "You are a concise voice assistant."
chat_reply_mode = "speak"              # speak | inject | clipboard | none
chat_max_history = 20                  # messages sent per turn; 0 = whole conversation
chat_timeout_secs = 120
chat_reset_phrase = "new conversation" # optional spoken phrase that clears history
# chat_api_key = "sk-..."              # optional bearer token
```
See [Output Routing](routing.md#chat--chat-with-llm-hermes-openai-compatible-vox-ai) for details.

**TTS response pipe:**
```toml
response_pipe = "/tmp/tts-response.fifo"  # Optional FIFO for TTS output
```

---

## bindings.toml

Each hotkey is a `[[binding]]` block.

### Full example
```toml
[[binding]]
id = "dictate_hold"
label = "Dictate (Hold)"
keys = ["KEY_LEFTMETA", "KEY_SPACE"]
gesture = "hold"
target_ids = ["default"]
hold_threshold_ms = 200        # Default: 200ms min hold to register
disabled = false
openai_enabled = true          # Enable LLM rewrite specifically for this hotkey
openai_mode = "formal"         # Rewrite output in formal style for this hotkey

[[binding]]
id = "dictate_notes"
label = "Dictate to Notes + Clipboard"
keys = ["KEY_LEFTCTRL", "KEY_LEFTSHIFT", "KEY_N"]
gesture = "toggle"
target_ids = ["notes", "clipboard"]

[[binding]]
id = "quick_code"
label = "Code Dictation (Double-tap)"
keys = ["KEY_F12"]
gesture = "double_tap"
tap_ms = 250                   # Default: 250ms inter-tap window
target_ids = ["code_editor"]

[[binding]]
id = "double_tap_hold_dictate"
label = "Double-Tap & Hold to Dictate"
keys = ["KEY_LEFTMETA", "KEY_SPACE"]
gesture = "double_tap_hold"
tap_ms = 300
hold_threshold_ms = 200        # Hold threshold on the second tap
target_ids = ["default"]

[[binding]]
id = "toggle_dictation"
label = "Toggle Dictation"
keys = ["KEY_LEFTCTRL", "KEY_LEFTMETA", "KEY_SPACE"]
gesture = "toggle"
target_ids = ["default"]
```

### Field reference

| Field | Type | Required | Default | Description |
|---|---|---|---|---|
| `id` | string | Yes | | Unique identifier |
| `label` | string | Yes | `""` | The target's name; also the phrase that routes dictation here through a `command` target |
| `keys` | string[] | Yes | | Key names (evdev format, on every platform). Any number of modifiers plus exactly one regular key — see [Hotkeys](hotkeys.md#what-can-be-a-shortcut) |
| `gesture` | string | Yes | | `"hold"`, `"toggle"`, `"double_tap"`, or `"double_tap_hold"` |
| `target_ids` | string[] | Yes | | Ordered list of target IDs to route to |
| `target_id` | string | No | | Single target (legacy; use `target_ids`) |
| `hold_threshold_ms` | integer | No | `200` | Min hold duration in ms for hold / double-tap-hold gesture |
| `tap_ms` | integer | No | `300` | Longest gap between the first tap's release and the second tap's press, in ms |
| `disabled` | bool | No | `false` | Disable without deleting |
| `openai_enabled` | bool | No | `null` | Enable/disable LLM post-processing specifically for this hotkey (null = inherit global config) |
| `openai_model` | string | No | `null` | LLM model override specifically for this hotkey |
| `openai_mode` | string | No | `null` | LLM mode override specifically for this hotkey (`clean`/`formal`/`casual`/`bullet`/`concise`/`custom`) |
| `openai_prompt` | string | No | `null` | User prompt template override for this hotkey (must contain `{text}`) |
| `openai_system_prompt` | string | No | `null` | System prompt override for this hotkey (empty inherits the global default) |
| `s1_mini_enabled` | bool | No | `null` | Enable/disable S1-mini dictation cleanup specifically for this hotkey (null = inherit global engine config) |

> The per-hotkey field names were renamed from `ollama_*` to `openai_*`; the
> legacy `ollama_*` names are still accepted via serde aliases.

---

## Config Migration

VoxCtrl auto-migrates older config formats on load. Known migrations:

- `features.show_notification` → `ui.show_notification` (moved in an early release; the migrated config is immediately re-saved to disk to clean up the old key)

Unrecognized fields are silently ignored. Missing fields use their defaults. This ensures compatibility when upgrading or downgrading.
