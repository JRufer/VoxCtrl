# API Reference

## Tauri IPC Commands

These are the commands the Svelte frontend (or any Tauri WebView) can call via `invoke()`.

**Source:** `src-tauri/src/commands.rs`

```typescript
import { invoke } from '@tauri-apps/api/core';
```

---

### Status & Recording

#### `get_status() → StatusPayload`
Returns the current application state.

```typescript
const status = await invoke<StatusPayload>('get_status');
```

```typescript
interface StatusPayload {
  recording: boolean;
  processing: boolean;
  speaking: boolean;
  mcp_recording: boolean;
  audio_ready: boolean;
  word_count: number;
  active_target_id: string;
  active_target_label: string;
}
```

---

#### `start_recording() → void`
Sets the recording flag to true. The audio pipeline will start capturing.

```typescript
await invoke('start_recording');
```

---

#### `stop_recording() → void`
Sets the recording flag to false, signaling the audio pipeline to stop.

```typescript
await invoke('stop_recording');
```

---

#### `toggle_recording() → boolean`
Toggles recording state. Returns the **new** recording state.

```typescript
const nowRecording = await invoke<boolean>('toggle_recording');
```

---

### Configuration

#### `get_config() → AppConfig`
Returns the full application configuration.

```typescript
const config = await invoke<AppConfig>('get_config');
```

---

#### `save_config(newConfig: AppConfig) → void`
Persists configuration to `~/.config/voxctrl/config.json` and emits a `config-changed` event to all windows.

```typescript
await invoke('save_config', { newConfig: myConfig });
```

Note the parameter name is `newConfig` (camelCase), not `config`.

---

### Routing

#### `get_targets() → OutputTarget[]`
Returns all output commands from `targets.toml`. Named `targets` throughout the API; "Output Commands" is the UI label for the same thing.

```typescript
const targets = await invoke<OutputTarget[]>('get_targets');
```

---

#### `save_targets(targets: OutputTarget[]) → void`
Writes updated targets to `targets.toml`, updates the in-memory cache, hot-reloads the router, and spawns any new FIFO response pipe listeners.

```typescript
await invoke('save_targets', { targets: myTargets });
```

---

#### `get_bindings() → HotkeyBinding[]`
Returns all hotkey bindings from `bindings.toml`.

```typescript
const bindings = await invoke<HotkeyBinding[]>('get_bindings');
```

---

#### `save_bindings(bindings: HotkeyBinding[]) → void`
Writes updated bindings to `bindings.toml` and sends a hot-reload signal to the hotkey listener thread.

```typescript
await invoke('save_bindings', { bindings: myBindings });
```

---

#### `reset_chat_conversation(targetId: string) → number`
Forgets a `chat` target's stored conversation so the next dictation starts a new thread.
Returns how many messages were discarded. Unknown target ids return `0`.

```typescript
const dropped = await invoke<number>('reset_chat_conversation', { targetId: 'hermes' });
```

---

#### `test_chat_target(target: OutputTarget) → string`
Probes a `chat` target's `GET /v1/models` endpoint. Resolves with a description of the
reachable endpoint, or rejects with the failure reason. Accepts an unsaved target so the
settings UI can test edits before they are persisted.

```typescript
try {
  const detail = await invoke<string>('test_chat_target', { target: editingTarget });
} catch (e) {
  console.error('Chat endpoint unreachable:', e);
}
```

#### `try_output_command(target: OutputTarget, text: string, parts?: OutputTarget[]) → void`
Delivers `text` to a target once, saved or not. A routine needs the commands it runs, in `parts`. Rejects with the reason when it fails.

#### `open_commands() → void`
Opens the "What can I say?" window, the list of everything that can be said.

#### `missing_programs(programs: string[]) → string[]`
Which of these programs are not installed on this computer.

---

### Setup & First Run

#### `open_setup_wizard() → void`
Opens the first-run wizard, building its window if it has been closed. A
re-opened wizard starts at step one.

```typescript
await invoke('open_setup_wizard');
```

---

#### `finish_setup_wizard(openSettings: boolean) → void`
Marks setup complete (`ui.setup_completed = true`), persists the config, and
closes the wizard window. Pass `true` to open Settings afterwards.

```typescript
await invoke('finish_setup_wizard', { openSettings: false });
```

---

#### `echo_cancel_support() → { supported: boolean, reason: string | null }`
Whether hands-free echo cancellation (PipeWire 0.3.60+, pipewire-pulse,
`parec`) can run here; `reason` is the sentence Settings → Text Delivery shows under
**Let me talk over …**. See [Voice commands](./voice-commands.md#talking-with-the-agent-hands-free).

#### `get_setup_status() → SetupStatusPayload`
Everything first-run setup depends on, in one call: how global shortcuts are
being delivered, whether text can be typed into other windows, and whether a
speech model is on disk. The wizard's final screen uses it to report problems
it did not itself cause.

```typescript
interface SetupStatusPayload {
  hotkeys: HotkeyStatusPayload;
  hotkeys_active: boolean;
  model_ready: boolean;
  model_size: string;
  model_auto_downloads: boolean;    // small models fetch themselves in the background
  missing_injection_tool: string | null;
  pkexec_available: boolean;
  manual_package_commands: string;
  is_complete: boolean;
}
```

---

### Updates

The commands below run because the user triggered them from Settings → General,
the tray or the update window. Separately, if `updates.check_automatically` is
on, `updater::spawn_automatic_checks` runs the same check about a minute after
launch and then once a day, on installations where
`InstallKind::checks_automatically()` is true; it updates the tray item and
sends one notification, and never opens the update window by itself.

#### `check_for_update() → UpdateCheckPayload`
Asks GitHub for the latest published release and compares it with the running
version, and gathers the release notes of every release in between into `notes`. Also resolves which release file matches this installation, so
`install_update` does not have to fetch anything twice.

```typescript
interface UpdateInfo {
  version: string;              // "0.4.0"
  tag: string;                  // "v0.4.0"
  current_version: string;      // the version running now
  notes: string;                // notes for each release newer than yours, up to the latest, newest first
  release_url: string;
  asset_name: string | null;    // the file that would be installed
  download_size: number;        // bytes
  can_self_update: boolean;     // false for .deb / source / unwritable installs
  unsupported_reason: string | null;
}

interface UpdateCheckPayload {
  current_version: string;
  update: UpdateInfo | null;    // null when this is the latest release
}

const result = await invoke<UpdateCheckPayload>('check_for_update');
```

---

#### `get_pending_update() → UpdateCheckPayload`
What the last check found, without contacting GitHub. Returns `update: null`
if no check has run yet.

---

#### `install_update() → void`
Downloads the pending update, verifies it against the SHA-256 digest GitHub
published, replaces the running application file and restarts into it. Emits
`update-progress` while downloading and `update-installed` just before the app
exits; on any failure it emits `update-failed` and leaves the running version
untouched. Rejects if no update is pending, if this installation cannot update
itself, or if an install is already running.

```typescript
await invoke('install_update');
```

---

#### `open_update_window() → void` / `dismiss_update() → void`
Opens the update window (building it if needed), and closes it.

---

#### `skip_update_version(version: string) → void`
Stores `version` as `updates.skipped_version`, so automatic checks stay quiet
about it, and puts the tray item back to "Check for updates". A newer release is
still raised. Emits `config-changed`.

---

#### `automatic_update_checks_supported() → boolean`
Whether automatic checks can run on this installation: true for the AppImage
and the Windows installer, false for a package-manager or development install.
Settings and the setup wizard hide the switch when it is false.

---

### Text-to-Speech

#### `speak_text(text: string, voice?: string) → void`
Queues text for TTS playback.

```typescript
await invoke('speak_text', { text: 'Hello world', voice: 'en-us-lessac-medium' });
```

`voice` is optional — omit to use the configured default.

---

#### `check_voice_downloaded(voiceName: string) → boolean`
Returns whether a Piper voice pack is available locally.

```typescript
const downloaded = await invoke<boolean>('check_voice_downloaded', {
  voiceName: 'en-us-lessac-medium'
});
```

---

#### `download_voice(voiceName: string) → void`
Downloads a Piper voice pack from GitHub.

```typescript
await invoke('download_voice', { voiceName: 'en-us-ryan-high' });
```

---

#### `list_pocket_tts_voices(voiceDir: string) → { id: string; label: string }[]`
Returns the built-in Pocket-TTS voice catalogue merged with any custom `.wav` clips found in `voiceDir` (`""` = default directory). A custom clip named after a built-in voice id overrides that entry's label/source instead of adding a duplicate.

```typescript
const voices = await invoke<{ id: string; label: string }[]>('list_pocket_tts_voices', {
  voiceDir: '',
});
```

---

#### `check_pocket_tts_ready(voice: string, voiceDir: string) → boolean`
Returns whether the model weights, tokenizer, and the selected voice's reference clip are all present locally (no network access).

```typescript
const ready = await invoke<boolean>('check_pocket_tts_ready', {
  voice: 'alba',
  voiceDir: '',
});
```

---

#### `download_pocket_tts(voice: string, voiceDir: string) → void`
Downloads the model and the selected voice. For a custom voice resolved from `voiceDir`, the clip is already on disk so only the model is fetched.

```typescript
await invoke('download_pocket_tts', {
  voice: 'alba',
  voiceDir: '',
});
```

---

#### `system_paths() → { windows, config_dir, data_dir }`
Whether the app runs on Windows, and its settings and data folders as text to show (`~/.config/voxctrl`, or `C:\Users\…\AppData\Roaming\voxctrl` on Windows).

#### `espeak_status() → { installed, can_install, manual_command, download_url }`
Whether the `espeak-ng` program is on `PATH`, whether VoxCtrl can install it here (a known package manager and `pkexec`), and the terminal command that does the same (empty when none is known). `download_url` is the Windows installer, empty on Linux; on Windows `can_install` is false and `manual_command` empty.

#### `install_espeak() → void`
Installs the `espeak-ng` package through `pkexec`. Rejects with a readable reason when the prompt is canceled, access is refused, or the program is still missing afterwards.

#### `inflect_micro_available() → boolean`
Whether this build was compiled with the `inflect-micro` cargo feature. When `false` the engine can be selected and its model downloaded, but synthesis is unavailable — the Settings panel uses this to explain why Test TTS is disabled.

```typescript
const available = await invoke<boolean>('inflect_micro_available');
```

---

#### `check_inflect_micro_downloaded(modelDir: string) → boolean`
Whether both ONNX graphs and a usable phoneme table are present in `modelDir` (`""` = default directory). The table is detected by parsing rather than by filename, so this agrees with what synthesis will actually accept.

```typescript
const ready = await invoke<boolean>('check_inflect_micro_downloaded', { modelDir: '' });
```

---

#### `download_inflect_micro(modelDir: string) → void`
Downloads `duration.onnx`, `decode.onnx`, their accompanying files, and the ordered symbol list. The export's layout is discovered by listing the Hugging Face API, and the symbol list is fetched separately because it is published in a different repository from the graphs. Independent of the `inflect-micro` feature — the model downloads in any build.

```typescript
await invoke('download_inflect_micro', { modelDir: '' });
```

---

#### `inflect_micro_inspect(modelDir: string) → object`
Reports what the downloaded graphs actually declare: every input and output with its element type and shape, plus the phoneme table's filename and size. Skips the contract check, so it still answers for a model whose signature does *not* match. Requires the `inflect-micro` feature.

```typescript
const signature = await invoke<unknown>('inflect_micro_inspect', { modelDir: '' });
```

---

#### `check_kitten_tts_2_ready(modelDir: string) → boolean`
Returns whether the Kitten TTS 2 GGUF exists locally and an audio.cpp runtime that can run it is installed (VoxCtrl's own at the pinned release, or one on `PATH`).

#### `download_kitten_tts_2(modelDir: string) → void`
Downloads the Kitten TTS 2 GGUF (3.3 GB) from the ungated `audio-cpp/audio.cpp-gguf` mirror, installing or upgrading the audio.cpp runtime first.

#### `list_kitten_tts_2_voices() → string[]`
The built-in preset voice names Settings offers for Kitten TTS 2.

#### `check_reverb_ready(modelDir: string, audiocppServer: string | null) → boolean`
Returns whether the Reverb-TTS GGUF exists locally and an audio.cpp runtime that can run it is installed. `audiocppServer` is the **audio.cpp server** path as typed (it need not be saved yet); it replaces the managed runtime for this check and later synthesis.

#### `download_reverb(modelDir: string) → void`
Downloads `reverb-tts-q8_0.gguf` (875 MB) from the ungated `JRufer/Reverb-TTS-GGUF` repository.

#### `list_reverb_voices() → string[]`
The 16 built-in preset voice ids, e.g. `"en_female_narrator"`.

#### `list_reverb_languages() → string[]`
The language codes Reverb-TTS speaks: `en`, `de`, `fr`, `es`, `it`, `pl`, `pt`.

#### `check_qwen3_tts_ready(modelDir: string) → boolean`
Returns whether the Qwen3-TTS GGUF exists locally and the audio.cpp runtime can run it (the managed one at the pinned release, or one the user supplied).

#### `download_qwen3_tts(modelDir: string) → void`
Downloads `qwen3-tts-12hz-0.6b-base-q8_0.gguf` (1.99 GB) from the ungated `audio-cpp/audio.cpp-gguf` mirror, installing or upgrading the audio.cpp runtime first.

#### `neutts_info() → { available, voices, languages, license_note, license }`
Whether this install can run NeuTTS (Linux, with `voxctrl-neutts-sidecar` beside the app), its built-in voices (`{ name, gender, language, transcript }`), its languages (`{ code, name }`), and its license in short and whole.

#### `check_neutts_ready(modelDir: string) → boolean`
Returns whether every NeuTTS model file exists locally, whole.

#### `download_neutts(modelDir: string) → void`
Downloads the NeuTTS model (128 MB) and checks it against pinned SHA-256 sums.

#### `make_neutts_voice(neutts: NeuTtsConfig) → string[]`
Makes the voice for the clip `neutts.cloned_voice` names, unless it is made already. Returns what is worth knowing about the clip, in words (noise, echo, words that don't match).

#### `check_breeze_tts_2_ready(modelDir: string) → boolean`
Returns whether Breeze-TTS-2 model weights and tokenizer exist locally.

#### `download_breeze_tts_2(modelDir: string) → void`
Downloads the Breeze-TTS-2 model from HuggingFace.

---

#### `check_vox_cpm_2_ready(modelDir: string) → boolean`
Returns whether VoxCPM2 model assets (`config.json`, `generation_config.json`, weights) exist locally.

#### `download_vox_cpm_2(modelDir: string) → void`
Downloads VoxCPM2 model assets from HuggingFace.

---

### Speech Recognition Models

#### `check_model_downloaded(modelSize: string) → boolean`
Returns whether a Whisper model GGUF file is present locally.

```typescript
const downloaded = await invoke<boolean>('check_model_downloaded', { modelSize: 'base' });
```

---

#### `download_model(modelSize: string) → void`
Downloads a Whisper GGUF model.

```typescript
await invoke('download_model', { modelSize: 'small' });
```

Valid sizes: `"tiny"`, `"tiny.en"`, `"base"`, `"base.en"`, `"small"`, `"small.en"`, `"medium"`, `"medium.en"`, `"large-v2"`, `"large-v3"`, `"large-v3-turbo"`

---

#### `download_parakeet_model(modelSize: string) → void`
Downloads the Parakeet TDT ONNX model files.

---

#### `cohere_available() → boolean`
Whether `voxctrl-cohere-sidecar` is installed next to VoxCtrl. Without it a
`"cohere"` backend selection falls back to whisper.cpp.

---

#### `check_cohere_downloaded(modelSize: string) → boolean`
Whether the Cohere Transcribe GGUF for `modelSize` (`nano`, `nano-q8`, `2b`,
`2b-q8`) is on disk.

---

#### `download_cohere_model(modelSize: string) → void`
Downloads the Cohere Transcribe GGUF for `modelSize`.

---

#### `check_s1_mini_downloaded(modelDir?: string) → boolean`
Checks whether the S1-mini GGUF model and tokenizer are downloaded locally.

#### `download_s1_mini_model(modelDir?: string) → void`
Downloads the S1-mini GGUF model (~480 MB) and tokenizer assets for on-device dictation cleanup.

---

#### `test_remote_stt(endpoint: string, apiKey: string | null, model: string, timeoutSecs: number, tlsFingerprint?: string | null, protocol?: "http" | "realtime") → RemoteSttTestResult`
Tests connection to a Remote Speech Engine with sample audio, and queries available models (`/v1/models`). With `protocol` `"http"` (or absent) it sends the audio to `/v1/audio/transcriptions`. With `"realtime"` it opens a `/v1/realtime` session, streams a second of quiet audio, ends it, and passes if the server finishes the session without an error; a model that can't stream fails with a hint to use HTTP.

```typescript
interface RemoteSttTestResult {
  success: boolean;
  message: string;
  latency_ms: number;
  models: string[];
}
```

#### `get_remote_status() → RemoteStatus`
Whether the saved Remote Speech Engine's server is reachable right now, and
which fallback engine is set. Changes afterwards arrive as
[`remote-status`](#remote-status) events, which carry the same type.

#### `check_server_tts(endpoint, apiKey) → ServerTtsStatus`
Asks the speech server at `endpoint` whether it offers text-to-speech and with
which engines and voices (`GET /v1/audio/speech`), for the TTS tab's "VoxCtrl
server" engine. Takes the endpoint and key as typed. Never rejects: every
outcome is a status to show.

```ts
interface ServerTtsStatus {
  available: boolean;
  engine: string | null;  // the server's default engine, e.g. "piper"
  voice: string | null;   // that engine's default voice
  message: string;        // what to tell the user, including how to fix "not available"
  engines: {              // every engine on offer, default first; [] from a server before 0.9.11
    id: string;
    name: string;
    voices: string[];     // the engine's own voices that can be picked
    default_voice: string | null;
    custom_voices: boolean;  // can speak with a clip the client uploads
  }[];
  custom_voices: boolean; // the server stores uploaded voices
}
```

#### `list_own_voices() → string[]`
The names of this computer's own voice clips that a server can take (the
`.wav` files in the cloned voices folder with uploadable names).

#### `sync_server_voices(endpoint, apiKey, tlsFingerprint, voiceDir?) → { local, uploaded, removed }`
Makes the server's copy of this computer's voice clips match the folder
(`voiceDir`, an engine's voice folder setting; absent or blank is the default
cloned voices folder):
uploads new and changed clips, removes ones deleted here. `local` is every
uploadable clip; `uploaded` and `removed` are what this call changed. Rejects
with a message for the user when the server can't be reached or refuses.

#### `check_server_llm(endpoint, apiKey, tlsFingerprint) → ServerLlmStatus`
Asks the VoxCtrl server at `endpoint` whether it does AI processing and with
which language model (`GET /v1/chat/completions`). Never rejects: every outcome
is a status to show.

```ts
interface ServerLlmStatus {
  available: boolean;
  model: string | null;   // the model the server answers with
  message: string;        // what to tell the user, including how to fix "not available"
}
```

#### `check_server_cleanup(endpoint, apiKey) → ServerCleanupStatus`
Asks the speech server at `endpoint` whether it offers dictation cleanup
(`GET /v1/cleanup`). Takes the endpoint and key as typed, which need not be
saved. Never rejects: every outcome is a status to show.

```ts
interface ServerCleanupStatus {
  available: boolean;
  model: string | null;   // the server's cleanup model, e.g. "s1-mini"
  message: string;        // what to tell the user, including how to fix "not available"
}
```

#### `plan_model_cleanup(fallback) → CleanupPlan`
Lists every downloaded model with its size and whether it is in use.
`fallback` (`"none" | "whisper-cpp" | "moonshine" | "parakeet" | "cohere"`) is the
fallback engine to plan for, which need not be saved yet; it only matters when
the saved backend is a Remote Speech Engine. Deletes nothing.

```ts
interface CleanupPlan {
  items: {
    id: string;                          // e.g. "whisper:base", "piper:en-us-amy-low", "s1-mini"
    kind: 'speech' | 'cleanup' | 'voice';
    label: string;                       // e.g. "Whisper.cpp base"
    bytes: number;
    kept_because: string | null;         // why it is in use; null when it can be removed
  }[];
  removable_bytes: number;               // total of the items not in use
}
```

#### `run_model_cleanup(ids) → CleanupResult`
Deletes the listed models. Takes ids from `plan_model_cleanup`, never paths.
The plan is rebuilt from the **saved** settings before anything is removed, so
save a changed fallback first. An id that is unknown, or whose model the saved
settings still use, is refused and reported in `errors`; the rest go ahead.
See [Cleaning up downloaded models](./speech-recognition.md#cleaning-up-downloaded-models)
for what counts as in use.

```ts
interface CleanupResult {
  removed: string[];     // labels of the models removed
  freed_bytes: number;
  errors: string[];      // one line per model refused or not fully removed
}
```

---

### Audio Monitoring

#### `start_monitoring_audio() → void`
Enables the monitoring flag so `audio-level` events are emitted for the VU meter.

```typescript
await invoke('start_monitoring_audio');
```

---

#### `stop_monitoring_audio() → void`
Disables monitoring and stops `audio-level` event streaming.

```typescript
await invoke('stop_monitoring_audio');
```

---

#### `list_audio_devices() → AudioDeviceInfo[]`
Returns all available input devices.

```typescript
const devices = await invoke<AudioDeviceInfo[]>('list_audio_devices');
```

```typescript
interface AudioDeviceInfo {
  index: number;
  name: string;
}
```

---

#### Voice isolation

Settings → Audio Input → Voice Isolation. See [Voice Isolation](./voice-isolation.md).

| Command | Does |
|---|---|
| `get_voice_isolation_status() → VoiceIsolationStatus` | The sample's report, whether isolation is on, the speech server's answer, the model and GPU state |
| `record_voice_sample() → SampleReport` | Records 20 s from the configured microphone, emitting `voice-sample-progress`. Keeps the sample only when `problems` is empty; replaces the server's copy when isolation is on |
| `cancel_voice_sample() → void` | Stops a recording early |
| `delete_voice_sample() → VoiceIsolationStatus` | Forgets the sample and turns isolation off (here and on the server) |
| `set_voice_isolation(enabled) → VoiceIsolationStatus` | Turns isolation on or off and saves the setting at once. On refuses without a good sample, downloads the model for local engines, and gives a speech server the sample; if any of that fails, the setting stays off and the error says why |

```typescript
interface SampleReport {
  seconds: number;
  speech_seconds: number;   // needs at least 8
  speech_dbfs: number;      // needs at least -42
  snr_db: number;
  clipped_share: number;    // at most 0.002
  problems: string[];       // empty = adequate; otherwise what to change, for the user
}

interface VoiceIsolationStatus {
  sample: SampleReport | null;
  enabled: boolean;
  uses_server: boolean;
  server_available: boolean | null;  // the server has isolation on
  server_enrolled: boolean | null;   // it holds this client's sample
  server_error: string | null;
  model_ready: boolean;              // the local model is downloaded
  gpu_backend: string | null;        // "CUDA" | "WebGPU" | "CoreML"
  device: string | null;             // where the local model runs, once loaded
  record_secs: number;
  min_speech_secs: number;
}
```

---

### AI agent

See [Talking to an AI agent](./agents.md).

#### `check_agent(config: AppConfig) → AgentCheck`
Settings → Vox AI Agent → Test connection, for the settings as they are on screen
(saved or not). `AgentCheck` is `{ ok, name, message, warning }`: `message` is
shown as is, and `warning` is set when the agent's address would carry its key
unencrypted beyond a private network.

#### `agent_card() → AgentCard | null`
The agent card now on the overlay, for an overlay window that has just mounted.

#### `agent_stop()` / `agent_end()`
Stop the reply being spoken (asked twice, stop the agent's run); end the
conversation and close the reply window.

---

#### `agent_gallery(config: AppConfig) → { slug, name, description }[]`
The agent's ready-made skills; empty when it has none.

#### `add_gallery_skill(config: AppConfig, slug: string) → SkillInfo`
Copies one into the user's account.

### Recording notes

The [Notes window](recording-notes.md). `notes-changed` (no payload) is emitted
whenever a note, or what is being done to one, changes. While recording,
`StatusPayload.notes_secs` holds the seconds so far.

#### `list_notes() → { offered, can_add, notes }`
Newest first; each has `id`, `started_at` (ms), `seconds`, `title`, `problem`
and `work` (`"transcribing"`, `"writing"` or null).

#### `get_note(id) → Note`, `delete_note(id)`

#### `start_notes()` / `stop_notes()`
Starting is refused, with a reason to show, while dictating or when the agent
doesn't write notes.

#### `write_notes(id)`
Asks the agent again after a failure.

#### `add_note_todos(id, picked: number[]) → Note`
Puts those suggestions on the to-do list. One already there is left alone.

#### `note_markdown(id, title) → string`, `save_note(id, title, path)`
`title` is used for a note without its own.

#### `open_notes()`

### Synced words

[Synced words](synced-words.md) follow the `features.sync_vocabulary` setting.
A list that came from another device arrives with `config-changed`.

#### `words_sync_problem() → string | null`
Why the last sync did not work. `words-sync-changed` is emitted with the same
when it changes.

### Account

See [Your account and hosted mode](./account.md). Each command that changes
something answers the new `AccountStatus`: `{ server, signed_in, account,
hosted_mode, offline_fallback, problem, speech_problem }`, where `account` is
`{ username, name, email, plan, status, subscriber, agent_name }` or `null`.

#### `account_status(refresh?: boolean) → AccountStatus`
With `refresh`, asks the account server first (and applies fresh credentials).

#### `account_sign_in(server: string, username: string, password: string) → AccountStatus`
Refuses a server that is not `https://` (or plain `http://` to this computer).

#### `account_sign_out() → AccountStatus`
Ends the session on the server, deletes it here, and leaves hosted mode.

#### `account_set_hosted(on: boolean) → AccountStatus`
On: needs a subscriber; keeps a copy of the settings it replaces. Off: puts them back.

#### `account_set_offline_fallback(on: boolean) → AccountStatus`

#### `account_set_agent_name(name: string) → AccountStatus`
Saves the name to the account (shared with the user's other apps) and to `agent.name`.

#### `account_change_password(current: string, new: string)`

#### `add_custom_voice(path: string, name: string, transcript: string | null, voiceDir?: string | null, maxSeconds?: number) → string`
Copies a `.wav` clip into the cloned voices folder (`voiceDir`, or the default
one when absent or blank) as `<name>.wav` (and `<name>.txt`), for **Add a
voice** in the VoxCtrl server panel and under every cloning engine. Returns
the name, which is the voice's id in the pickers. A clip longer than
`maxSeconds` is cut at a pause; without it the file is copied as it is.

#### `list_voice_clips(voiceDir: string) → { name, path, seconds, transcript }[]`
The user's own clips in a voice folder. `seconds` is null when the file can't
be read as audio.

#### `set_voice_transcript(voiceDir: string, name: string, transcript: string) → void`
Writes down what is said in one of those clips; an empty text removes it.

#### `shorten_voice_clip(voiceDir: string, name: string, maxSeconds: number) → string`
Copies the start of a clip, cut at a pause, to a clip of its own, and returns
its name.

#### `transcribe_voice_clip(path: string, maxSeconds?: number) → string`
What is said in a clip, written down where dictation runs: on this computer or
on the speech server.

Events: `account-changed` after a background check, and
`account-hosted-ended` (payload: the account's status) when hosted mode was
turned off because the account is no longer a subscriber.

---

### OpenAI API (LLM post-processing)

#### `test_openai(endpoint: string, apiKey: string | null, timeoutSecs: number) → OpenAiTestResult`
Pings an OpenAI-compatible API server (`GET {endpoint}/v1/models`) and lists
available models. `apiKey` is sent as a `Bearer` token when present; pass `null`
for servers that don't require authentication (e.g. a local server).

> This command was previously named `test_ollama`; the client speaks the OpenAI
> API and works with any compatible server.

```typescript
const result = await invoke<OpenAiTestResult>('test_openai', {
  endpoint: 'http://localhost:11434',
  apiKey: null,
  timeoutSecs: 5
});
```

```typescript
interface OpenAiTestResult {
  success: boolean;
  message: string;
  models: string[];
}
```

---

### Bug Reports

The commands behind Settings → Bug Report. What a report may contain, and why,
is in [Bug Reports](./bug_reports.md); the enforcement is in the
`voxctrl-bugreport` crate. None of these run on their own — every one is a
button press.

```typescript
interface UserStatement {
  summary: string;      // one line; becomes the issue title
  description: string;  // what happened, what was expected
  area: string;         // from a fixed list in the UI
  frequency: "always" | "sometimes" | "once";
}
```

#### `bug_report_context() → BugReportContext`
What the page needs to describe itself: whether this build can submit a report
itself, where the log it quotes lives, the limits, and how many reports have
gone out.

```typescript
interface BugReportContext {
  relay_configured: boolean;   // false → the page hides Send and offers the rest
  issues_new_url: string;
  log_path: string;
  install_id: string;
  limits: {
    cooldown_seconds: number;
    per_day: number;
    per_month: number;
    min_description_chars: number;
    max_description_chars: number;
  };
  submissions_last_day: number;
  submissions_last_month: number;
}
```

#### `preview_bug_report(statement: UserStatement) → BugReportPreview`
Builds the report and returns it. `markdown` is the literal issue body, not a
summary of it — the page shows exactly this and nothing fuller is ever sent.
Sends nothing.

```typescript
interface BugReportPreview {
  markdown: string;
  title: string;
  fingerprint: string;
  blocked_reason: string | null;  // why the limits will not allow a send
  can_submit: boolean;
  github_url: string;             // GitHub's new-issue form, prefilled
}
```

The machine facts are gathered once per run and cached: collecting them shells
out to a system probe (PowerShell on Windows), and the page previews on every
pause in typing.

#### `submit_bug_report(statement: UserStatement) → BugReportOutcome`
Posts the report to the relay compiled into this build. Re-checks the limits
first — the page may have been open since before the last submission — and
records a submission only when one actually goes out, so a failed send does not
spend the reporter's allowance.

```typescript
interface BugReportOutcome {
  ok: boolean;
  issue_url: string | null;
  message: string;   // shown verbatim; the relay may write it
}
```

#### `save_bug_report(statement: UserStatement, path: string) → string`
Writes the report as Markdown to `path`. Never rate-limited, never needs a
network. Returns the path written.

#### `suggested_bug_report_filename() → string`
A timestamped filename for the save dialog.

#### `reset_bug_report_identity() → string`
Throws away the installation identifier and the local submission history, and
returns the new identifier.

---

### Overlay

The overlay window has no explicit show/hide command — it is created and
destroyed entirely from the Rust backend (`tray::spawn_status_ticker`, which
polls the same recording/speaking/MCP-recording state and `ui.show_overlay` /
`tts.response_overlay` / `mcp.visual_feedback` config that decides everything
else that reacts to them), not requested by the frontend. Once the window
exists, its *content* is driven by the `status-tick` / `audio-level` events
the same way every other consumer of those already reacts to them. See the
[Overlay UI Guide](./overlays.md).

#### `get_custom_overlays() → CustomOverlayInfo[]`
Lists every user-authored custom overlay folder under the local overlays
directory (see `get_custom_overlays_dir`), alongside the built-in styles in
the `ui.overlay_style` picker.

```typescript
interface CustomOverlayInfo {
  name: string;
  html: string;
  css: string;
}

const overlays = await invoke<CustomOverlayInfo[]>('get_custom_overlays');
```

#### `get_custom_overlay(name: string) → CustomOverlayInfo | null`
Re-reads a single custom overlay folder by its display name — used to reload
just the active style rather than the whole list.

```typescript
const overlay = await invoke<CustomOverlayInfo | null>('get_custom_overlay', { name: 'Custom' });
```

#### `get_custom_overlays_dir() → string`
The resolved, absolute path to the custom-overlays folder, for display in
Settings.

```typescript
const dir = await invoke<string>('get_custom_overlays_dir');
```

---

### Window & Setup Management

#### `paste_support() → { supported: boolean, reason: string | null }`
Whether pasting dictation is available on this system. `supported: false` (Linux
Mint) means text is always typed; `reason` is the sentence Settings shows next to
the disabled toggle. See [Pasting Dictation](./paste.md).

#### `get_setup_status() → SetupStatusPayload`
Returns comprehensive first-run readiness: shortcut health, active speech model status, missing injection tools (`wtype`/`xdotool`), and polkit privileges.

#### `download_configured_model() → void`
Downloads the speech model selected by the active configuration.

#### `open_setup_wizard() → void`
Spawns the first-run Setup Wizard window on demand.

#### `finish_setup_wizard(openSettings: boolean) → void`
Marks setup complete (`ui.setup_completed = true`), emits `config-changed`, closes the wizard, and optionally opens Settings.

#### `open_settings_tab(tab: string) → void`
Opens the Settings window and switches directly to the specified tab (`"general"`, `"engine"`, `"hotkeys"`, `"audio"`, `"tts"`, `"features"`, `"visual"`, `"openai"`, `"targets"`, `"bugreport"`).

#### `get_available_monitors() → MonitorInfo[]`
Queries connected display monitors (names, dimensions, primary flag) on the main thread.

```typescript
interface MonitorInfo {
  name: string | null;
  width: number;
  height: number;
  is_primary: boolean;
}
```

---

## Tauri Events (Backend → Frontend)

Subscribe with `listen()` from `@tauri-apps/api/event`.

```typescript
import { listen } from '@tauri-apps/api/event';
```

### `status-tick`
Emitted whenever the application state changes, and otherwise as a heartbeat
under a second apart. The backend compares each payload against the last and
skips sending an identical one, so an idle app is quiet without the frontend's
staleness fallback ever tripping.

```typescript
await listen<AppStatus>('status-tick', (event) => {
  console.log(event.payload.recording);
});
```

### `remote-status`

Emitted when the reachability of the remote speech server changes (and when the
reason it is unreachable does). The same payload is returned by the
`get_remote_status` command, for a window that has just opened.

```ts
interface RemoteStatus {
  // "not_in_use": the saved backend is a local engine
  // "unknown":    a remote backend was just selected and has not answered yet
  state: 'not_in_use' | 'unknown' | 'online' | 'offline';
  reason: string | null;    // why it is offline, worded for the user
  fallback: string | null;  // the saved fallback engine and model, e.g. "Parakeet tdt-0.6b-v3"
}

await listen<RemoteStatus>('remote-status', (event) => {
  console.log(event.payload.state);
});
```

### `config-changed`
Emitted when the config is saved (from any window or external change).

```typescript
await listen<AppConfig>('config-changed', (event) => {
  config.set(event.payload);
});
```

### `audio-level`
Emitted with the current RMS energy level (0.0–1.0+) while recording or
monitoring — the overlay visualisers and the Audio Input tab's VU meter respectively.
Nothing is emitted when neither is watching.

The microphone produces a level for every buffer it delivers, which is far more
often than anything can draw; they are coalesced to at most one event per frame
(16 ms), newest value winning.

```typescript
await listen<number>('audio-level', (event) => {
  updateVuMeter(event.payload);
});
```

### `voice-sample-progress`
Emitted about ten times a second while `record_voice_sample` runs:
`{ seconds, total, level }` (seconds recorded, seconds to record, level 0–1).

### `live-transcript`
Emitted a few times a second while recording, **only when the overlay shows
live text** (see [Live transcript text](./overlays.md#live-transcript-text)),
and once more with the finished transcript. `session_id` increases with each
recording; a payload from an earlier recording than the one already shown is
ignored.

```typescript
await listen<{
  session_id: number;
  committed: string; // settled words; never change
  tentative: string; // newest words; may still be corrected
  text: string;      // committed + tentative, for overlays that show it whole
  final: boolean;    // true for the finished transcript
}>('live-transcript', (event) => {
  liveTranscript.set(event.payload);
});
```

The live text is the interim transcript after VoxCtrl's normal clean-up
(fillers, spoken punctuation, snippets, lists). It is **not** processed by
S1-mini or the hotkey's OpenAI rewrite, and a spoken voice-command trigger is
still in it, so it can differ from what is finally delivered. Versions before
0.8.4 sent only `session_id` and `text`.

### `agent-card`

The AI agent's overlay card, or `null` to take it away.

```ts
interface AgentCard {
  phase: "sent" | "working" | "replying" | "approval" | "reply" | "done" | "error";
  agent: string;             // the agent's name
  text: string;              // the reply so far, the command to approve, or the error
  detail: string;            // the tool in use, or what an approval is for
  reply_window_secs: number; // while phase is "reply"
}
```

### `update-progress`
Emitted while an update downloads, at most once per megabyte.

```typescript
await listen<{ downloaded: number; total: number }>('update-progress', (event) => {
  // total is 0 when the server sent no content length
});
```

### `update-installed`
Emitted with the new version once it is in place. The app exits shortly after
and the new build starts itself.

### `update-failed`
Emitted with a message when an update could not be installed. The running
version is unchanged.

---

## TypeScript Types

These types are defined in `src/stores/config.ts`:

```typescript
interface AppConfig {
  engine: EngineConfig;
  audio: AudioConfig;
  ui: UiConfig;
  features: FeaturesConfig;
  openai: OpenAiConfig;
  tts: TtsConfig;
  mcp: McpConfig;
}

interface EngineConfig {
  backend: "whisper-cpp" | "moonshine" | "parakeet" | "cohere" | "remote-openai";
  whisper_cpp: WhisperCppConfig;
  moonshine: MoonshineConfig;
  parakeet: ParakeetConfig;
  cohere: CohereConfig;
  remote_openai: RemoteOpenAiConfig;
  s1_mini: S1MiniConfig;
}

interface WhisperCppConfig {
  model_dir: string;
  model_size: string;
  device: string;
  threads: number;
}

interface MoonshineConfig {
  model_size: string;
  language: string;
}

interface ParakeetConfig {
  model_size: string;
  language: string;
}

interface CohereConfig {
  model_size: string; // "nano" | "nano-q8" | "2b" | "2b-q8"
  language: string;   // one of the 14 supported codes, or "auto"
  device: string;     // "auto" | "cpu"
  style: string;      // "clean" | "verbatim"
}

interface RemoteOpenAiConfig {
  endpoint: string;
  api_key: string | null;
  model: string;
  language: string;
  timeout_secs: number;
}

interface S1MiniConfig {
  enabled: boolean;
  styling: string;
}

interface AudioConfig {
  vad_threshold: number;
  input_device_index: number | null;
  evdev_device: string | null;
  noise_suppression: boolean;
  gain: number;
  dynamic_stream: boolean;
}

interface UiConfig {
  show_overlay: boolean;
  overlay_style: "voice_card" | "waveform" | "pulse" | "blue_wave" | "mono_bars" | "spectrum" | "terminal" | "vinyl" | "dark_pill" | "future" | "none" | string; // any other value names a custom overlay folder
  overlay_position: string;
  overlay_monitor: string;
  auto_show_settings: boolean;
  setup_completed: boolean;
  show_notification: boolean;
}

interface FeaturesConfig {
  remove_fillers: boolean;
  custom_vocabulary: string[];
  spoken_punctuation: boolean;
  auto_format_lists: boolean;
  snippets: Record<string, string>;
  snippets_without_insert: boolean | null;
  early_command_detection: boolean;
  hands_free: boolean;
  hands_free_phrases: string[];
  hands_free_idle_secs: number;
  hands_free_pause_end: boolean;
  hands_free_pause_ms: number;
  hands_free_echo_cancel: boolean;
}

interface OpenAiConfig {
  enabled: boolean;
  model: string;
  mode: "clean" | "formal" | "casual" | "bullet" | "concise" | "custom"; // GUI preset that fills system_prompt
  custom_prompt: string | null; // legacy; migrated into user_prompt on load
  system_prompt: string;   // system message (empty = none)
  user_prompt: string;     // user message template; must contain "{text}"
  endpoint: string;        // OpenAI-compatible API base URL (a `/v1` suffix is optional)
  api_key: string | null;  // sent as a Bearer token when set
  timeout_secs: number;
}

interface PocketTtsConfig {
  voice: string;
  prewarm: boolean;
  voice_dir: string;       // custom .wav voice clips; empty = default directory
  gpu: boolean;            // Vulkan, via the audio.cpp subprocess
}

interface InflectMicroConfig {
  model_dir: string;        // empty = default directory
  seed: number;             // deterministic for a fixed seed
  noise_scale: number;      // 0.0-1.0 variation, default 0.667
  prewarm: boolean;
}

interface BreezeTts2Config {
  voice_mode: "prompt" | "clone";
  cloned_voice: string;     // voice id from the shared clip folder
  voice_dir: string;        // shared with pocket_tts; empty = default directory
  speaker_prompt: string;   // Voice Design description
  model_dir: string;        // empty = default directory
  prewarm: boolean;
  gpu: boolean;             // Vulkan, via the audio.cpp subprocess
}

interface KittenTts2Config {
  voice_mode: "preset" | "clone";
  voice: string;            // built-in voice name, e.g. "Bruno"
  cloned_voice: string;     // clip id in voice_dir; needs <id>.txt
  voice_dir: string;
  preset: "stable" | "expressive";
  model_dir: string;
  prewarm: boolean;
  gpu: boolean;
}

interface ReverbConfig {
  voice_mode: "preset" | "clone";
  voice: string;            // built-in voice id, e.g. "en_female_narrator"
  cloned_voice: string;     // clip id in voice_dir; needs <id>.txt
  voice_dir: string;
  language: string;         // en|de|fr|es|it|pl|pt, "" = the preset's own
  model_dir: string;
  prewarm: boolean;
  gpu: boolean;
}

interface Qwen3TtsConfig {
  voice: string;            // built-in clip (alba|anna|vera|charles|michael) or clip id in voice_dir
  voice_dir: string;
  language: string;         // zh|en|ja|ko|de|fr|ru|pt|es|it, "" = from the text
  model_dir: string;
  prewarm: boolean;
  gpu: boolean;
}

interface NeuTtsConfig {
  voice_mode: "preset" | "clone";
  voice: string;            // built-in voice, e.g. "Amelia"
  cloned_voice: string;     // clip id in voice_dir, with <id>.txt
  voice_dir: string;
  language: string;         // en|fr|de|es|it|pt|ko, "" = the voice's own (a clip: en)
  model_dir: string;
  threads: number;          // 0 = automatic
  prewarm: boolean;
}

interface VoxCpm2Config {
  voice_mode: "prompt" | "clone";
  speaker_prompt: string;
  cloned_voice: string;
  voice_dir: string;
  ultimate_cloning: boolean;
  model_dir: string;
  prewarm: boolean;
  gpu: boolean;
}

interface TtsConfig {
  enabled: boolean;
  engine: "piper" | "espeak" | "pocket_tts" | "inflect_micro" | "breeze_tts_2" | "vox_cpm_2" | "kitten_tts_2" | "reverb" | "qwen3_tts" | "phonon" | "neutts" | "server";
  voice: string;
  voice_dir: string;
  stop_key: string[];       // singular field name, plural value
  response_overlay: boolean;
  speed: number;            // not used by pocket_tts
  volume: number;           // playback volume, 0.0 – 1.5; 1.0 = normal
  gpu: boolean;             // applies to piper; Breeze, VoxCPM2 and Kitten TTS 2 have their own flag
  pocket_tts: PocketTtsConfig;
  inflect_micro: InflectMicroConfig;
  breeze_tts_2: BreezeTts2Config;
  vox_cpm_2: VoxCpm2Config;
  kitten_tts_2: KittenTts2Config;
  reverb: ReverbConfig;
  qwen3_tts: Qwen3TtsConfig;
  neutts: NeuTtsConfig;
  audiocpp_server: string;  // "" = the managed audio.cpp runtime
  memory_mode: "always_loaded" | "on_demand"; // "on_demand" unloads model after 15 min idle
  idle_unload_secs: number;  // idle seconds before unloading (default 900)
  snippets: Record<string, string>;   // pronunciation guide, speech only
}

interface McpConfig {
  server_enabled: boolean;  // not "enabled"
  record_timeout: number;   // default for transcribe_voice, read per call
  visual_feedback: boolean;
}

interface OutputTarget {
  id: string;
  label: string;
  delivery: "inject" | "clipboard" | "exec" | "pipe" | "socket" | "file" | "dbus" | "http" | "webhook" | "mcp" | "speak" | "chat" | "command";

  // exec
  command?: string;

  // pipe
  pipe_path?: string;

  // socket (unix or TCP)
  socket_unix?: string;
  socket_host?: string;
  socket_port?: number;

  // file
  file_path?: string;
  file_prefix: string;
  file_timestamp: boolean;
  file_timestamp_format: string;  // strftime, UTC; default "%Y-%m-%dT%H:%M:%SZ"
  file_mode: string;        // "append" or "write"

  // dbus
  dbus_signal?: string;

  // http / webhook
  http_url?: string;
  http_method?: string;
  webhook_url?: string;
  webhook_secret?: string;

  // mcp
  mcp_path?: string;
  mcp_tool?: string;

  // chat (conversational LLM)
  chat_url?: string;
  chat_model?: string;
  chat_system_prompt?: string;
  chat_reply_mode?: "speak" | "inject" | "clipboard" | "none";
  chat_max_history?: number;
  chat_timeout_secs?: number;
  chat_reset_phrase?: string;
  chat_api_key?: string;

  strip_newlines?: boolean;    // default: false; inject and command targets
  processing?: TargetProcessingConfig;
  response_pipe?: string;
}

interface TargetProcessingConfig {
  remove_fillers?: boolean;
  spoken_punctuation?: boolean;
  auto_format_lists?: boolean;
  code_mode?: boolean;
}

interface HotkeyBinding {
  id: string;
  label: string;
  keys: string[];
  gesture: "hold" | "toggle" | "double_tap" | "double_tap_hold";
  target_id: string;
  target_ids: string[];
  tap_ms: number;           // default: 250
  hold_threshold_ms: number;// default: 200
  disabled: boolean;
  openai_enabled?: boolean;       // legacy alias: ollama_enabled
  openai_model?: string;          // legacy alias: ollama_model
  openai_mode?: string;           // legacy alias: ollama_mode
  openai_prompt?: string;         // user prompt template override (must contain "{text}"); legacy alias: ollama_prompt
  openai_system_prompt?: string;  // system prompt override (empty = inherit global default); legacy alias: ollama_system_prompt
}

interface AppStatus {
  recording: boolean;
  processing: boolean;
  speaking: boolean;
  mcp_recording: boolean;
  audio_ready?: boolean;
  word_count: number;
  active_target_id?: string;
  active_target_label?: string;
}
```
