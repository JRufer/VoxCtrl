# Speech Recognition

**Crate:** `crates/voxctrl-inference/`

## Overview

VoxCtrl supports five speech-to-text engine backends to match your hardware and workflow:

1. **`whisper.cpp`**: Reference-grade on-device Whisper transcription (via `whisper-rs`) supporting multi-threaded CPU, Vulkan, and CUDA GPU acceleration.
2. **`Moonshine`**: Streaming ONNX speech recognition tuned for real rooms with ambient background noise; runs efficiently on CPU.
3. **`Parakeet TDT`**: NVIDIA FastConformer TDT 0.6B delivering ultra-fast non-autoregressive transcription that rarely falls into repetition loops.
4. **`Cohere Transcribe`**: Cohere Transcribe 2 (2B) and Transcribe 2 Nano (450M): FastConformer encoder–decoder models for 14 languages with a "clean" dictation mode, run through transcribe.cpp in the `voxctrl-cohere-sidecar` process.
5. **`Remote Speech Engine (Bring Your Own Voice Engine)`**: Offload transcription to any local network or remote speech-to-text service implementing the OpenAI-compatible `/v1/audio/transcriptions` API (e.g. Faster-Whisper-Server, vLLM, LocalAI, Whisper standalone, or cloud providers).

By default, VoxCtrl runs 100% on-device and offline with no data leaving your machine. If you configure a Remote Speech Engine, audio is streamed directly to your designated endpoint.

---

## Model Sizes

| Size | Approx RAM | Speed | Accuracy |
|---|---|---|---|
| `tiny` / `tiny.en` | ~75 MB | Fastest | Lowest |
| `base` / `base.en` | ~142 MB | Fast | Low |
| `small` / `small.en` | ~466 MB | Medium | Medium |
| `medium` / `medium.en` | ~1.5 GB | Slow | High |
| `large-v2` | ~3.1 GB | Slowest | High |
| `large-v3` | ~3.1 GB | Slowest | Highest |
| `large-v3-turbo` | ~1.6 GB | Medium | Near large-v3 |

The `.en` variants are English-only but slightly faster. `large-v3-turbo` is a distilled model offering near large-v3 quality at medium speed.

The default model is **`tiny`**. It's small enough (~75MB) that VoxCtrl downloads it automatically in the background on first launch — no manual step required to start dictating. Models are downloaded from Hugging Face as GGUF files and cached at `~/.local/share/voxctrl/models/` by default; this path is configurable via `engine.whisper_cpp.model_dir`. Larger models (better accuracy, slower) must be downloaded explicitly from Settings → Engine.

Change the active model via `engine.whisper_cpp.model_size` in config. Changing it takes effect on next recording.

---

## Hardware Backends

`engine.whisper_cpp.device` selects the compute backend:

| Value | Description |
|---|---|
| `auto` | Let whisper.cpp use whatever GPU support the build has, falling back to CPU |
| `cuda` | NVIDIA GPU via CUDA *(requires CUDA build — see below)* |
| `vulkan` | Any GPU via Vulkan (AMD/Intel/NVIDIA) |
| `cpu` | Force CPU |

Anything other than `cpu` turns whisper.cpp's GPU path on (`use_gpu`), and whisper.cpp then uses whichever accelerator the binary was built with — CUDA in a `--features cuda` build, Vulkan in the standard one. `auto` and an explicit `cuda`/`vulkan` therefore behave the same; only `cpu` differs.

> **CUDA is opt-in at compile time.** The default build runs on any machine without a GPU. To enable NVIDIA GPU acceleration, build with the `cuda` cargo feature:
> ```bash
> npm run tauri build -- --features cuda
> ```
> The `cuda` option only appears in the Settings → Engine device selector when the binary was compiled with this flag. If a previously saved config specifies `"cuda"` but the running binary is a CPU-only build, the app automatically resets the device to `"auto"` on launch.

---

## Inference Pipeline

When a recording session ends, the accumulated audio buffer is sent to the inference worker thread:

```
InferenceRequest {
    audio: Vec<f32>,           // 16 kHz mono PCM
    target_id: String,         // Which output target (comma-separated for multi-target)
}
```

The worker runs:

```
1. Empty audio check
   └─ audio.is_empty() → return ""

2. Noise gate (VAD)
   └─ rms_threshold = (1.0 - vad_threshold) * 0.006
   └─ rms(audio) < rms_threshold → return ""

3. Build Whisper initial prompt
   └─ Custom vocabulary words from features.custom_vocabulary, appended to the
      standing VoxCtrl preamble

4. whisper-rs transcription
   └─ Reuses pre-allocated WhisperState (KV cache + attention buffers loaded once at startup)
   └─ Returns raw_text with inference_ms and language

5. Repetition loop guard
   └─ a word or short phrase repeated over and over is collapsed to one copy

6. Post-processing pipeline (in order):
   a. Filler word removal (if enabled)
   b. Spoken punctuation conversion (if enabled)
   c. Auto-format list detection (if enabled)
   d. Custom vocabulary correction (if there are words)
   e. Snippet expansion (if snippets configured; before d. with "Expand
      snippets without “insert”" on)
   f. Code mode conversion (if enabled)

7. Silence hallucination filter
   └─ rms < 0.003 AND text is a known Whisper hallucination → return ""

8. Optional LLM post-processing via the OpenAI API (if target.processing.openai_enabled)

9. Voice Command Resolution & S1-mini Dictation Cleanup:
   a. Check for leading voice command trigger ("VoxCtrl <target> <payload>")
   b. If command matches: target resolved, payload isolated
   c. If trigger word used without matching command: preserve entire string intact
   d. S1-mini cleanup: if enabled globally or on the triggering keybind, normalize
      text/payload via local S1-mini (Qwen3-0.6B) model
   e. Deliver final text directly to resolved target(s)

10. Return InferenceOutput {
       text: String,            // Final processed text
       raw_text: String,        // Pre-processing Whisper output
       inference_ms: u32,       // Whisper wall time
       language: String,        // Detected language code
       target_id: String,
       binding_id: Option<String>,
   }
```

---

## Post-Processing Details

### Filler Word Removal
Enabled via `features.remove_fillers`.

Strips common verbal fillers using a regex with repetition variants:
- `uh`, `um`, `hmm`, `er`, `ah`, `ugh`, `mhm` (e.g. `"uhhh"`, `"umm"` also matched)
- Cleans up resulting double spaces

### Spoken Punctuation Conversion
Enabled via `features.spoken_punctuation`.

Converts spoken words to their symbol equivalents (case-insensitive, word boundaries):

| Spoken | Output | | Spoken | Output |
|---|---|---|---|---|
| "period" / "full stop" | `. ` | | "open bracket" / "open paren" | `(` |
| "comma" | `, ` | | "close bracket" / "close paren" | `)` |
| "question mark" | `? ` | | "new line" | `\n` |
| "exclamation mark" / "exclamation point" | `! ` | | "new paragraph" | `\n\n` |
| "colon" | `: ` | | "tab" | `\t` |
| "semicolon" | `; ` | | "dash" | ` — ` |
| "hyphen" | `-` | | "ellipsis" | `...` |
| "slash" | `/` | | "backslash" | `\` |
| "at sign" | `@` | | "hash" | `#` |
| "percent" | `%` | | "ampersand" | `&` |
| "asterisk" | `*` | | "plus sign" | `+` |
| "equals sign" | `=` | | "less than" | `<` |
| "greater than" | `>` | | | |

### Auto-Format Lists
Enabled via `features.auto_format_lists`.

Detects ordinal pattern words (`first`, `second`, `third`, `fourth`, `fifth`, `finally`, including `firstly`, `secondly`, etc.) and reformats the text as a **numbered list**:

Input: `"First do this then second check that and finally submit"`
Output:
```
1. do this then
2. check that and
3. submit
```

### Snippet Expansion
Enabled whenever `features.snippets` is non-empty (Settings → Post-Processing → Snippets).

Say "insert" and a snippet's name, and its text is typed in full:

```json
"snippets": {
  "my address": "123 Main St, Springfield",
  "sign off": "Best regards,\nJane"
}
```

"Send it to insert my address" types the address. "Send it to my address" types just that, so a name can be ordinary words and still be dictated. VoxCtrl Keys has the same rule for its voice shortcuts.

- The saved text goes in exactly as it was saved: custom vocabulary does not touch it, and a snippet said on its own also skips S1-mini cleanup. In a longer dictation, cleanup sees the text and may tidy it.
- A comma heard between the words does not matter, nor does an apostrophe in the name. The end of a sentence does: "What do I insert? My address." is left as it is. So does a line break.
- Said on its own, the snippet is all that is typed: a full stop, question mark or exclamation mark after it is dropped, because speech recognition adds one to most short phrases. A "new line" said after it stays.
- With both `greeting` and `insert greeting` saved, "insert greeting" types the second.
- With `my address` and `my address at work`, the longer name wins.

**Without "insert".** Before 1.0.72 a snippet expanded wherever its name (its trigger) was said. **Expand snippets without “insert”** (`features.snippets_without_insert`) keeps that, and it is turned on once for anyone who already had snippets when they update. "Insert my address" works with it on as well, and the text it puts in is not searched for names again. The rest of this section is about this mode, and about the pronunciation snippets in Settings → TTS, which always work this way.

A trigger must appear as whole words, so `addr` expands in `send addr now` but not inside `address`.

**Multi-word triggers tolerate punctuation between their words.** A trigger of `my address` matches `my address`, `my, address` and even `my. Address`, because the speech backends disagree about punctuation: whisper.cpp, Moonshine and the remote engines punctuate and capitalise what they hear, while Parakeet largely does not. The same sentence therefore reaches this stage in different shapes depending on the selected backend, and a trigger fires on all of them. The words themselves must still be present and in order — `myaddress` and `my home address` do not match.

**Triggers are applied longest first**, so a specific phrase beats a shorter one nested inside it: with both `addr` and `my addr` configured, "send my addr" expands using `my addr`. Ties are broken alphabetically, so the result never depends on which run it is.

> **Note:** a trigger has to begin and end with a letter or digit. One written as `;addr` or `/sig` never matches, because the word boundary has nothing to anchor against.

### Custom Vocabulary Correction
Enabled whenever `features.custom_vocabulary` is non-empty.

After transcription, each word is compared with the list, allowing for a slip or two by the length of the word on the list:

| Word length | Letters that may differ |
|---|---|
| 1–3 letters | 0 |
| 4 letters | 1 |
| 5+ letters | 2 |

With `["Rufer"]` in the list, "Rufur" becomes "Rufer". The rules are the same as in VoxCtrl Keys (1.0.72):

- **Ordinary English words are left alone.** "Reason" is never taken for "Jason", nor "notes" for "Nodes". The check is a built-in list of about 21,000 common words (`crates/voxctrl-text/data`, with its licence).
- **Split words are joined**: "tail scale" becomes "Tailscale", but only when every letter matches and the words are on one line.
- **A name of several words** is matched word by word, and a rare word heard right vouches for the others.
- An exact match in another case is spelled as on the list, and a possessive keeps its ending ("Rufer's").
- A dictation that is mostly unknown words is probably in another language. It gets exact matches only.

### Code Mode
Enabled via target `processing.code_mode = true`.

Converts spoken phrases to code-style syntax:
- Maps spoken operators: `"equals"` → `=`, `"plus"` → `+`, `"minus"` → `-`, `"times"` → `*`, `"divided by"` → `/`, `"modulo"` → `%`
- Converts multi-word lowercase phrases to camelCase: `"my function name"` → `"myFunctionName"`

---

## On-Device S1-mini Dictation Cleanup Processor

VoxCtrl includes integrated support for Superwhisper's fine-tuned [s1-mini-GGUF](https://huggingface.co/superwhisper/s1-mini-GGUF) as an on-device dictation cleanup processor.

### What S1-mini Does
While standard speech-to-text models (Whisper, Moonshine, Parakeet) generate literal phonetic transcripts that often contain speech hesitations, unpunctuated clauses, or spoken self-corrections (e.g., *"wait no, make that next Tuesday"*), S1-mini is fine-tuned specifically as a speech transcript normalizer. It transforms raw transcripts into clean, readable, natural prose while faithfully preserving your meaning.

### Architecture & Runtime
- **Model:** Qwen3-0.6B fine-tuned specifically for transcript normalization and quantized to `s1-mini-q4_k_m.gguf` (~462 MB) alongside `tokenizer.json` (~11.4 MB), totaling **~480 MB** for the model files.
- **Dedicated LLM Sidecar (`voxctrl-llm-sidecar`):** Executed in an isolated helper sidecar process powered by `llama.cpp` (`llama_cpp_2`), communicating with the main Tauri process via JSON-RPC over stdin/stdout. This isolates large model weights, prevents runtime symbol collisions with `whisper.cpp`, and keeps the main application responsive.
- **Vulkan GPU Acceleration:** The sidecar automatically leverages the host GPU (NVIDIA, AMD, Intel) via Vulkan compute (`with_n_gpu_layers(99)`), offloading inference for rapid sub-second cleanup operations. If no suitable Vulkan device is found, it falls back seamlessly to multi-threaded CPU execution (`with_n_gpu_layers(0)`).
- **Memory & Latency:** Once loaded on first use, the model weights remain cached in the sidecar process for instant cleanup operations across successive utterances.
- **Structured ChatML Formatting:** Uses Superwhisper's prompt structure with pre-closed `<think>` tags to skip extraneous reasoning tokens and produce direct normalizations immediately.

### Pipeline Ordering & Command Preservation
S1-mini runs **after voice command resolution** to ensure that trigger keywords and target names are never altered:
1. **Command Matches:** If speech begins with a registered voice command (e.g., *"VoxCtrl notes, remind me to check the furnace tomorrow morning"*), the routing engine resolves the destination to `notes`, and **only** the command payload (*"remind me to check the furnace tomorrow morning"*) is processed by S1-mini before delivery.
2. **Non-Command Sentences Starting with Trigger Word:** If the user dictates a sentence starting with the trigger keyword that is not followed by any valid command (e.g., *"VoxCtrl is an exceptional piece of software."*), the entire string is preserved intact—the trigger word is **not** stripped—and the complete sentence is cleaned by S1-mini.

### Configuration & Controls
- **Global Toggle:** In **Settings → Post-Processing**, check **Enable S1-mini dictation cleanup**. If model files are not yet present, VoxCtrl will automatically download `s1-mini-q4_k_m.gguf` and `tokenizer.json` into `~/.local/share/voxctrl/models/s1-mini/` (~480 MB total download) and display reactive progress. Enabling it hides the Basic Text Cleanup section in the same tab, since S1-mini's normalization covers the same ground.
- **Per-Keybind Override:** In **Settings → Hotkeys**, open any keybind to enable or disable S1-mini dictation cleanup specifically for that shortcut. If unset, keybinds inherit the global engine setting. Active keybinds show a distinctive cyan `S1-mini` badge in the UI.
- **Run it on a server instead:** With a Remote Speech Engine that is a `voxctrl-server` (0.9.5 or newer, with cleanup enabled), tick **Settings → Engine → My own server → Run dictation cleanup on the server** (`engine.remote_openai.cleanup_on_server`). Each transcript is then sent to the server for cleanup and S1-mini is neither downloaded nor loaded on this computer. The toggles and styles here still decide whether and how a dictation is cleaned. If the server can't clean a dictation (unreachable, cleanup turned off there, or too slow), the text is typed as it was said. See [Dictation cleanup on the server](./server.md#dictation-cleanup-on-the-server).
- **Styling:** **Settings → Post-Processing → Cleanup styling** (`engine.s1_mini.styling`, default `"semi-formal"`). S1-mini was trained on four stylings, and the setting shows a line saying what the chosen one does:

  | Styling | What the text looks like |
  |---|---|
  | `semi-formal` (default) | Standard written English: capital letters, full stops and question marks, contractions kept |
  | `formal` | As semi-formal, with contractions written out ("I am", "cannot") |
  | `semi-casual` | Your own phrasing: "I" capitalised, sentences start in lowercase, the last full stop usually left off |
  | `casual` | Texting style: everything lowercase, apostrophes stripped, the last full stop usually left off |

  **Casual is why dictation can come out all lowercase with no full stops.** Pick Semi-formal for ordinary sentences. Any other value (`verbatim` and `concise`, offered before 1.0.31, were never trained) is cleaned as semi-formal, because the model card warns that an untrained value can garble the text.
- **Styling per app:** In **Settings → Post-Processing → Styling per app**, add rules such as *Slack → Casual* or *Thunderbird → Formal* (`engine.s1_mini.app_styles`). VoxCtrl notes which app has focus when dictation starts and uses the first matching rule's styling; other apps get the global styling. **Detect app** gives you three seconds to click into the app you want, then adds a rule with the name VoxCtrl sees for it. Detection uses the same focused-window lookup as pasting into terminals: X11, Hyprland (`hyprctl`), Sway (`swaymsg`), KDE (needs `kdotool`) and Windows (program name); GNOME can't report the focused app, so its dictations use the global styling.

---

## Silence Hallucination Filter

Whisper generates text like "Thank you." or "Thanks for watching." when given near-silent input. VoxCtrl applies a filter after post-processing:

```
IF rms_energy < 0.003 (absolute room silence)
AND processed_text ∈ ["thank you", "thanks for watching", "thank you for watching"]
THEN discard result → return ""
```

This threshold (0.003 RMS) is intentionally below any genuine speech energy, so saying "thank you" aloud will still be transcribed correctly.

---

## Repetition Loop Guard

Every engine here decodes one token at a time, and each can reach a state where the likeliest next token is the one it just produced. The model does not notice. The result is one word, or one short phrase, repeated until a length limit ends the pass: `send it to the the the the the the …`.

VoxCtrl stops this in three places.

**In the decoders.**

- *Parakeet* may emit several tokens on one 80 ms audio frame. Five identical tokens in a row on one frame, without the model once asking to move on, is treated as a stuck decoder: the first copy is kept, the decoder is put back to where it stood after it, and decoding continues from the next frame. The log says how many frames were affected.
- *Moonshine* is limited to about 6.5 tokens per second of audio (plus a small allowance), as its reference runtimes are. Without that, a half-second live-text clip could produce 192 tokens of one word.
- *whisper.cpp* has its own check, but only for outputs longer than 32 tokens, so short clips rely on the next step.

**On every transcript.** Whatever produced it, on this machine or on a server, a transcript passes through `voxctrl_text::collapse_repetition_loops` before anything else is done with it:

```
one word      repeated 5 or more times in a row  → one copy
a 2–6 word phrase repeated 4 or more times in a row → one copy
```

Shorter runs are left alone because people say them: "no no no no", "very very very very good", "ha ha ha ha". Case and punctuation are ignored when comparing ("Okay, okay okay." is a run of three). `voxctrl-server` applies the same guard to what it serves, so clients other than the VoxCtrl app are covered too.

**On cleanup output.** The S1-mini cleanup model also decodes greedily. Its output is discarded, and the transcript delivered as it was said, when the output is more than twice as long as the transcript (plus 40 characters) or contains a repetition loop the transcript did not.

When any of these fires the log has a line saying so, with word or character counts and never the words.

---

## Context Prompting

The Whisper initial prompt is a fixed VoxCtrl preamble plus the
`features.custom_vocabulary` list, formatted as
`"Vocabulary: word1, word2, ..."`. There is no per-target prompt override.

---

## Configuration Options

Under `engine.whisper_cpp` in `config.json`:

| Key | Type | Default | Description |
|---|---|---|---|
| `model_size` | string | `"tiny"` | Whisper model — `tiny`/`tiny.en` auto-download silently on first launch; larger sizes require an explicit download in Settings → Engine |
| `device` | string | `"auto"` | Compute device |
| `threads` | integer | `0` | CPU threads (0 = auto) |
| `model_dir` | string | `""` | Custom model storage path; empty = `~/.local/share/voxctrl/models/`. Supports `~` expansion (e.g. `~/.whisper-models`). The directory must already exist. |

Language detection is automatic when using whisper-cpp; use the `engine.moonshine.language` field for the Moonshine backend.

## Moonshine backend

[Moonshine](https://github.com/moonshine-ai/moonshine) is an alternative,
CPU-friendly speech-to-text model. Unlike Whisper it consumes the raw 16 kHz
waveform directly (no fixed 30-second window), which keeps latency low on the
short utterances typical of push-to-talk dictation.

It runs through ONNX Runtime as two graphs — an `encoder_model` that turns the
raw waveform into hidden states, and a KV-cached `decoder_model_merged` that
greedily generates tokens: starting from the start-of-transcript token, each
step's highest-scoring token is fed back in (reusing the decoder's attention
cache) until the end-of-transcript token appears or a length cap is reached. The
resulting token ids are turned back into text with the model's tokenizer, which
is bundled into the app.

**Enabling it.** Moonshine is a default build feature, so a standard build
includes it — unlike `cuda`, which stays opt-in. It links ONNX Runtime, fetched
at build time, and shares that runtime with the Inflect-Micro-v2 TTS engine. A
build made with `--no-default-features` omits both and transparently falls back
to whisper-cpp if `"moonshine"` is selected; the Settings → Engine panel
indicates whether the running build actually includes it.

**Models.** Selecting a size (`base` or `tiny`) and clicking Download in
Settings → Engine fetches the two ONNX graphs (`encoder_model.onnx` and
`decoder_model_merged.onnx`) into
`~/.local/share/voxctrl/models/moonshine/<size>/`. You can also drop those two
files there manually to run fully offline; the tokenizer ships inside the app.

---

## GPU / CPU per engine

Every engine uses the same **GPU acceleration** checkbox — whisper.cpp, Moonshine and Parakeet in **Settings → Engine**, and the TTS engines in **Settings → Text to Speech**. A chip in the corner of each section (`✔ Ready (Vulkan (AMD/Intel/NVIDIA))`, or `✔ Ready (CPU)`) says which device the engine is using. Each engine has its own switch in **Settings → Engine** (S1-mini's is in **Settings → Features**), and the first-run wizard's GPU toggle applies to whichever engine is selected. The switch is disabled when the build has no GPU path for that engine:

| Engine | GPU path | Config key |
|---|---|---|
| whisper.cpp | Vulkan (or CUDA) | `engine.whisper_cpp.device` (`auto` / `cpu`) |
| Moonshine | ONNX Runtime WebGPU / CUDA / CoreML | `engine.moonshine.device` (`auto` / `cpu`) |
| Parakeet TDT | ONNX Runtime WebGPU / CUDA / CoreML | `engine.parakeet.device` (`auto` / `cpu`) |
| Cohere Transcribe | ggml Vulkan (or CUDA / Metal) in the sidecar | `engine.cohere.device` (`auto` / `cpu`) |
| S1-mini | Vulkan sidecar | `engine.s1_mini.gpu` |

**Speed test.** Settings → Engine → Speed test times each downloaded engine that has a GPU path (whisper.cpp, Moonshine, Parakeet, Cohere Transcribe and S1-mini cleanup) on the CPU and on the GPU (one untimed warm-up, then the median of three runs on a short bundled clip) and recommends the GPU only where it is more than 10% faster. It shows an estimated duration before it starts and a progress bar with time remaining while it runs, and "Apply fastest settings" sets each engine's checkbox. The measuring lives in `crates/voxctrl-inference/src/bench.rs`.

Moonshine and Parakeet default to the CPU: they run part of their work on the CPU even with the GPU provider (Parakeet's INT8 operations have no GPU kernel) and pass data across on every decoding step, so on an RTX 4090 they measured 5–7× slower on WebGPU. Turn the GPU on if the Speed test says your machine behaves differently.

## Parakeet TDT Backend

[Parakeet TDT](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) is an NVIDIA FastConformer transducer model offering state-of-the-art accuracy, real-time transcription speeds, and far less prone than Whisper to repetition loops on background noise. It is not immune: its decoder can stick on one token, which VoxCtrl detects and stops (see [Repetition Loop Guard](#repetition-loop-guard)).

- **Model size**: ~665 MB (INT8 quantized ONNX).
- **Execution**: Runs through ONNX Runtime with optional GPU offloading.
- **Language**: English-focused with automatic language token routing.
- **Storage**: Downloaded into `~/.local/share/voxctrl/models/parakeet/`.
- **Redux variant**: Settings → Engine also offers `TDT 0.6B v3 Redux`, [Moondream's 1.58-bit ternary version](https://huggingface.co/moondream/parakeet-redux) of the same model (~420 MB instead of ~665 MB, same 25 languages). It uses the community ONNX export [`eschmidbauer/parakeet-redux-onnx`](https://huggingface.co/eschmidbauer/parakeet-redux-onnx) (ternary weights stored as ONNX Runtime `MatMulNBits` blocks) and runs through the same pipeline. Per Moondream it is slightly worse on English (6.55 vs 6.26 WER) and in noise, and better on multilingual and long-form audio. Licence: CC-BY-4.0.
- **Phonon-2 variant** (`phonon-2`): [Fermion Research's Phonon-2](https://huggingface.co/FermionResearch/Phonon-2), a retrain of the same model whose encoder weights each take one of five learned values (~2.1 bits). It is **English only**: the Language field is hidden for it and results report `en`. It averages 5.21% WER across the Open ASR Leaderboard's seven English sets, ahead of Redux (5.69%) and close to the full-precision Parakeet v3 (4.96%), and beats the original on meetings and parliamentary speech.
  - Fermion distributes the weights in its own 164 MB container, which only its Python/MLX runtime reads. VoxCtrl instead downloads the community ONNX export [`tiyuvta/Phonon-2-ONNX`](https://huggingface.co/tiyuvta/Phonon-2-ONNX) (~735 MB), which uses the same graph layout as the other Parakeet models.
  - It fetches the `exact4x2` encoder, which matches Fermion's fp32 runtime token for token. It stores each five-value row as two ternary planes in ONNX Runtime `MatMulNBits` blocks, like Redux, and uses about 1.1 GB of RAM once loaded (1.6 GB at peak). It also uses Phonon-2's own preprocessor, whose front end differs slightly from NeMo's.
  - Licence: CC-BY-4.0 (Parakeet TDT 0.6B v3 by NVIDIA; Phonon-2 by Fermion Research; ONNX conversion by Tiyuvta).
- **Long recordings**: every Parakeet model splits audio longer than 35 s into windows of 25–35 s, each cut at the quietest 200 ms in that range so that it falls in a pause, and joins the transcripts with a space. This is how Phonon-2's own runtime works. It also keeps the encoder's memory use flat, because attention cost grows with the square of the input length.
- **Downloads** stream straight to disk through a `.part` file, which is renamed into place only once complete and is discarded if the transfer ends short.

## Cohere Transcribe Backend

[Cohere Transcribe 2](https://huggingface.co/CohereLabs/cohere-transcribe-2.0) (2B parameters) and [Cohere Transcribe 2 Nano](https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano) (450M) are Cohere's open ASR models (`backend = "cohere"`). At release (December 2026) the 2B model was the most accurate open model on the Open ASR Leaderboard (4.97% average English WER), and Nano (5.77%) beat Parakeet TDT 0.6B v3 in English and by a wide margin in the other languages they share. Licence: Apache 2.0.

- **Languages**: Arabic, Chinese (Mandarin), Dutch, English, French, German, Greek, Italian, Japanese, Korean, Polish, Portuguese, Spanish, Vietnamese. `engine.cohere.language` is one of their codes or `auto`. **Set it if you know it:** the models detect the language reliably on clips of 4 s or more, and less reliably on shorter ones, which is most of a dictation's commands. A code outside the 14 is treated as `auto`.
- **Transcript style** (`engine.cohere.style`): `clean` (the default) leaves out fillers such as "uh", repeated words and false starts, which suits dictation; `verbatim` keeps everything that was said.
- **Models** (`engine.cohere.model_size`), from [`handy-computer/cohere-transcribe-2.0-nano-gguf`](https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf) and [`handy-computer/cohere-transcribe-2.0-gguf`](https://huggingface.co/handy-computer/cohere-transcribe-2.0-gguf), GGUF conversions validated against the Transformers reference by their publisher:

  | `model_size` | Model | Quantisation | Download |
  |---|---|---|---|
  | `nano` (default) | Nano, 450M | Q5_K_M | ~390 MB |
  | `nano-q8` | Nano, 450M | Q8_0 | ~530 MB |
  | `2b` | Transcribe 2, 2B | Q5_K_M | ~1.7 GB |
  | `2b-q8` | Transcribe 2, 2B | Q8_0 | ~2.4 GB |

  The publisher measured every quantisation within 0.03 points of BF16 on LibriSpeech, so the Q5_K_M files are the defaults.
- **Storage**: `~/.local/share/voxctrl/models/cohere/<model_size>/model.gguf`.
- **GPU**: on by default (`engine.cohere.device = "auto"`). Unlike the ONNX engines, the whole model runs on the GPU through ggml, so the GPU is faster. The sidecar uses the GPU backend it was built with (Vulkan in the Linux release builds); `cpu` keeps it on the CPU. Nano runs comfortably faster than real time on a laptop CPU.
- **Silence**: the models rarely produce text for non-speech audio (Cohere reports no output on any HushBench clip for the 2B model).
- **Limits**: no streaming (live text in overlays comes from repeated passes over the recording so far, as with Whisper), no custom vocabulary or prompt (VoxCtrl's own custom-vocabulary correction still runs on the transcript), no speaker labels.
- **Long recordings**: transcribe.cpp splits audio longer than the model's 35 s window at quiet points and joins the pieces.

### Why a sidecar

The engine runs in **`voxctrl-cohere-sidecar`**, a helper program next to the VoxCtrl binary (`crates/voxctrl-cohere-sidecar/`), not inside the app. transcribe.cpp vendors ggml 1.x and whisper-rs vendors ggml 0.9; linked into one binary they leave a single copy of each `ggml_*` symbol, so one of the two engines would run against the other's ggml. `voxctrl-llm-sidecar` keeps llama.cpp apart for the same reason.

`voxctrl_inference::cohere` starts the sidecar when the engine loads and stops it when the engine unloads, so the memory comes back. They talk newline-delimited JSON-RPC over the sidecar's stdin and stdout (`ping`, `load`, `transcribe`, `unload`; audio goes as base64 16 kHz `f32` samples). A sidecar that dies is started again on the next dictation and reloads the model itself. If the sidecar is not installed next to VoxCtrl, the Engine tab says so and a Cohere selection falls back to whisper.cpp, as a Parakeet selection does in a build without Parakeet. `voxctrl-server` refuses to start instead.

---

## Remote Speech Engine (Bring Your Own Voice Engine)

The **Remote Speech Engine** (`backend = "remote-openai"`; **My own server** in Settings → Engine) allows you to decouple VoxCtrl's desktop UI and hotkey management from local model inference. Instead of running weights locally, VoxCtrl streams captured audio directly to an external, network-accessible speech-to-text service that implements the OpenAI-compatible `/v1/audio/transcriptions` API.

To run VoxCtrl's own engines on another machine of yours, use
[`voxctrl-server`](./server.md): it serves whisper.cpp, Moonshine or Parakeet
over this same API, and its guide covers installing it and connecting the app.

### Why "Bring Your Own Voice Engine"?

- **Zero Local Footprint**: Requires **0 MB RAM** and **0 MB VRAM** locally. Perfect for battery-constrained laptops, mini-PCs, or development environments where system memory and GPU resources are reserved for compilers, IDEs, or LLMs.
- **Centralized Homelab GPU**: Run high-end speech models (`whisper-large-v3`, `distil-whisper`, or fine-tuned variants) on a dedicated GPU server on your local network (e.g. via [Faster-Whisper-Server](https://github.com/fedirz/faster-whisper-server), [vLLM](https://docs.vllm.ai/), or [LocalAI](https://localai.io/)).
- **Multi-Device Dictation**: Point multiple workstations or laptops running VoxCtrl at a single shared transcription server.
- **Cloud Provider Compatibility**: Connect to hosted speech-to-text APIs (OpenAI Whisper, Groq, Fireworks, Together, or any provider implementing standard `/v1/audio/transcriptions`).

### Configuration Options

Under `engine.remote_openai` in `config.json`:

| Key | Type | Default | Description |
|---|---|---|---|
| `endpoint` | string | `"http://localhost:8000/v1"` | Base URL or full endpoint path (e.g. `http://192.168.1.50:8000/v1` or `https://api.openai.com/v1`). |
| `api_key` | string or null | `null` | Optional Bearer authentication token. Leave blank for unauthenticated LAN servers. |
| `model` | string | `"whisper-1"` | Model identifier expected by the server (e.g. `whisper-1`, `Systran/faster-whisper-large-v3`, `large-v3`). Settings offers it as a dropdown grouped by engine (see below); any other id can still be typed in. A VoxCtrl server ignores it and runs the model set up on the server. |
| `language` | string | `""` | Optional ISO language code (e.g. `en`, `es`, `fr`, or blank for automatic detection). |
| `timeout_secs` | integer | `30` | How long the server gets to answer, in seconds (5–300). For a dictation it is counted from the moment you stop speaking, so it does not limit how long you may talk. |
| `fallback` | string | `"none"` | On-device engine used while the server is unreachable: `none`, `whisper-cpp`, `moonshine`, `parakeet` or `cohere`. |
| `protocol` | string | `"http"` | `http` uploads to `/v1/audio/transcriptions`; `realtime` streams to `/v1/realtime` over a WebSocket. See [Realtime protocol](#realtime-protocol-llamacpp). |

### Fallback when the server is unreachable

A remote engine depends on a network and a second machine, so VoxCtrl can keep
an on-device engine in reserve. Choose it under **Settings → Engine → My own
server → Fallback engine**.

- **Which model it runs.** The fallback uses the model, language and device set
  in that engine's own settings. To change them, switch **Backend** to that
  engine, make the change (and download the model), then switch back. Settings
  warns, and offers the download, if the fallback's model is not on disk.
- **What it costs.** Nothing while the server is reachable: the fallback model
  is not loaded at startup. It is loaded by the first dictation the server
  could not take, and unloaded again within a few seconds of the server
  answering, or after ten minutes without use during a long outage. It does
  take disk space.
- **What happens to a dictation when the server fails.** The whole recording is
  kept in memory until a transcript exists, so nothing you said is lost: it is
  transcribed by the fallback engine and delivered as usual, a little later
  than normal the first time, while the model loads.
- **During an outage.** VoxCtrl asks the server every 15 seconds whether it is
  there. While it is known to be down, dictations go straight to the fallback
  without trying the server first; when it answers again, the next dictation
  goes back to it. A switch never happens in the middle of a dictation.
- **With no fallback.** A dictation fails with a notification that says the
  server could not be used and that no fallback engine is set. The recording is
  not kept.
- **What "unreachable" covers.** No connection, no answer within the timeout, a
  server error, or a rejected API key. The reason is shown with the offline
  indicator.

Post-processing is unaffected: snippets, vocabulary, cleanup and routing run in
the app on whichever engine's transcript arrives. A fallback's transcript can
differ in punctuation and accuracy from the server's, because it is a different
model.

### Live text with a remote engine

Overlays show words as you speak with a remote engine as they do with a local
one. The scheduling is the same; only where each pass runs differs:

- While the server answers, each live pass (the uncommitted tail of what you
  have said) is sent to it as an ordinary transcription request, with a short
  timeout of its own. The dictation's final transcript still comes from the
  separate upload that streams while you speak, so a slow or failed live pass
  costs the overlay one update and never the dictation. A live pass for the
  server is sent from a thread of its own, not queued for the inference
  thread, so it never waits behind work for the device engine (a hands-free
  check of a short pause, or the fallback model loading for one, which takes
  seconds). The next pass may start 0.4 s after the last one, as soon as it
  has come back: a pass out to the server costs this machine nothing, so the
  "twice as long as the last pass" spacing that protects a local engine's CPU
  does not apply. The connection to the server is kept between passes.
- With the server unreachable, live passes run on the fallback engine, if one
  is set and is fast enough for live text (not a CPU-only medium or large
  Whisper model).
- With the server unreachable and no such fallback, there is no live text, and
  overlays show their layout without the text area until the server is back.

Early command detection ("Hey Vox…" recognised while you are still talking)
rides on the same passes and now works with a remote engine as well.

A live pass the server refuses to connect for also marks the server offline at
once, without waiting for the next 15-second check.

### Realtime protocol (llama.cpp)

With **Settings → Engine → Protocol → Realtime (WebSocket)** (`protocol =
"realtime"`), VoxCtrl streams the microphone to an OpenAI Realtime-style
`/v1/realtime` endpoint instead of uploading each dictation. The server sends
the words back while you are still speaking, so the transcript is ready almost
as soon as you stop. The server it is made for is llama.cpp's `llama-server`
with a speech model that has a streaming audio encoder: Voxtral Realtime or
LFM3-Audio, for example. The design, and how `llama-server` handles each kind
of model, are in [Realtime Speech Engine](./realtime-engine.md).

```bash
llama-server -hf <a streaming speech model> --port 8080
```

Then set **Endpoint URL** to `http://<machine>:8080/v1`, **Protocol** to
**Realtime (WebSocket)**, and press **Test Connection**.

- **Live text** comes from the server's own events: no extra passes are run, so
  it costs the server nothing. Models that only answer after the audio
  (`llama-server`'s turn-based sessions) show no words until you release the
  key.
- **Early command detection** is off with this protocol. Commands spoken in a
  dictation still run when it ends.
- **A model that can't stream** (Qwen3-Omni, Whisper and most others) is refused
  by `/v1/realtime`. The dictation is then uploaded to the same server's
  `/v1/audio/transcriptions` instead, and the log says so: switch the protocol
  back to **Upload (HTTP)** to skip the attempt.
- **Fallback and the offline indicator** work as with uploads: a dictation the
  server can't take goes to the fallback engine.
- A VoxCtrl server does not offer `/v1/realtime`. After pairing, the protocol is
  set to **Upload (HTTP)**.

### Offline indicator

While a remote engine is selected and its server is unreachable:

- the tray icon carries an amber badge with a slash, and its tooltip gives the
  reason;
- one notification says the server is unreachable and whether dictation is
  using the fallback or will fail;
- **Settings → Engine** shows the same status under the fallback setting, and
  shows "Connected to the server." when all is well;
- every built-in overlay shows a small OFFLINE mark in its status line, and
  custom overlays can read the state as `--voxctrl-offline` (see
  [Overlays → Offline state](./overlays.md#offline-state)).

The badge clears by itself when the server answers again. Saving the settings
re-checks the server immediately, so a corrected address or key shows its
effect at once.

### Connection Testing & Model Discovery

Both the **Onboarding Wizard** and **Settings → Engine** include an interactive **Test Connection** button:
- **Ping & Auth Verification**: Submits a sample audio test payload to the configured endpoint.
- **Model Discovery**: Queries `/v1/models` on the server and lists what it finds at the top of the **Model** dropdown, under **On this server**. A VoxCtrl server's model is shown by name (e.g. *Parakeet TDT · tdt-0.6b-v3*).

The **Model** dropdown (`src/lib/Settings/RemoteModelPicker.svelte`, list in
`src/lib/Settings/remote-models.ts`) groups the ids that well-known
OpenAI-compatible services expect by engine, each from its lightest detail
level to its most accurate:

| Engine | Detail levels (id) |
|---|---|
| OpenAI | `gpt-4o-mini-transcribe`, `gpt-4o-transcribe`, `gpt-transcribe`, `whisper-1` (legacy) |
| Groq | `whisper-large-v3-turbo`, `whisper-large-v3` |
| Speaches / faster-whisper | `Systran/faster-whisper-tiny`, `-base`, `-small`, `-medium`, `Systran/faster-distil-whisper-large-v3`, `deepdml/faster-whisper-large-v3-turbo-ct2`, `Systran/faster-whisper-large-v3` |
| vLLM / Hugging Face | `openai/whisper-large-v3-turbo`, `openai/whisper-large-v3` |

**Other model…** at the bottom shows a text field for any other id; a saved
id that isn't in the list opens in that field.
- **Visual Feedback**: Displays connection latency, model readiness, and clear diagnostics on failure (connection refused, 401 unauthorized, timeouts).
- **Onboarding Gate**: When selected during first-run setup, the wizard requires a successful test before proceeding to guarantee working dictation.

### How It Works Under the Hood

When you press your dictation hotkey:
1. Audio is recorded and VAD-filtered using VoxCtrl's low-latency capture pipeline.
2. The audio buffer is packaged as a standard 16 kHz 16-bit mono WAV payload.
3. An asynchronous HTTP `POST` multipart request is dispatched to `{endpoint}/audio/transcriptions` (or `{endpoint}` if the path already ends with `/audio/transcriptions`). With the [realtime protocol](#realtime-protocol-llamacpp), the audio goes instead as `input_audio_buffer.append` events over a WebSocket to `/v1/realtime`, and the transcript is assembled from the server's transcription events.
4. The server's JSON transcription response (`{ "text": "..." }`) is parsed and passed straight into VoxCtrl's post-processing pipeline (filler removal, punctuation conversion, snippet expansion, custom vocabulary, and output routing).

---

## STT Engine Comparison

| Feature | `whisper.cpp` | `Moonshine` | `Parakeet TDT` | `Cohere Transcribe` | `Remote Speech Engine` |
|---|---|---|---|---|---|
| **Location** | 100% On-device | 100% On-device | 100% On-device | 100% On-device | Network / Server |
| **Local RAM** | 75 MB – 3.1 GB | ~240 – 530 MB | ~665 MB | ~0.4 – 2.4 GB | **~0 MB** |
| **Local VRAM** | 0 – 3.5 GB (CUDA/Vulkan) | 0 MB (CPU native) | 0 – 1 GB (optional) | 0 – 2.5 GB (Vulkan) | **0 MB** |
| **Speed** | Fast (GPU) / Medium (CPU) | Fast (CPU) | Ultra-fast (non-autoregressive) | Fast (GPU) / Fast (CPU, Nano) | Network + Server speed |
| **Quiet Room Accuracy** | Reference-grade (0.97) | High (0.77) | SOTA (0.94) | SOTA (2B) / High (Nano) | Server-model dependent |
| **Noisy Room Accuracy** | Moderate | Very high (0.93 retention) | High (0.88 retention) | Very high (leads far-field benchmarks) | Server-model dependent |
| **Repetition Loops** | Possible on silent/noisy audio | Rare | Rare | Rare (silent on non-speech) | Server-model dependent |
| **Offline Operation** | Yes | Yes | Yes | Yes | LAN / Internet |

---

## S1-mini Dictation Cleanup Processor

The **S1-mini Dictation Cleanup Processor** provides optional on-device intelligent text normalization powered by Superwhisper's [s1-mini-q4_k_m.gguf](https://huggingface.co/superwhisper/s1-mini-GGUF) (~480 MB download).

### Key Highlights
- **Vulkan GPU Acceleration**: Offloads all 29 model layers directly to your host GPU (NVIDIA, AMD, Intel) via an isolated `voxctrl-llm-sidecar` process, keeping transcription and cleanup lightning fast with zero CUDA runtime bloat.
- **Safe Fallback**: If no Vulkan GPU or driver is detected, S1-mini automatically falls back to CPU inference.
- **Isolated Architecture**: Running in a dedicated sidecar process guarantees zero C-symbol conflicts with `whisper.cpp` and prevents memory fragmentation in the main desktop UI process.
- **Trigger & Command Preservation**: S1-mini runs *after* voice command extraction, ensuring trigger words and command routing are never distorted by grammar normalization.
- **Per-Keybind Granularity**: Enable globally in **Settings → Engine**, and toggle on or off per individual shortcut in **Settings → Hotkeys**.



## Cleaning up downloaded models

Every model VoxCtrl downloads stays on disk until something removes it, and
trying out engines and voices adds up to gigabytes. **Settings → Engine →
Downloaded Models → Clean up models…** lists every downloaded model with its
size and removes the ones you confirm. It is most useful after moving
transcription to a [server](./server.md), when the local models stop being
used at all.

**What is kept** (shown under *Kept*, with the reason, and never removable):

| Model | Kept when |
|-------|-----------|
| The selected speech engine's model | A local engine (Whisper.cpp, Moonshine, Parakeet, Cohere Transcribe) is the backend |
| The fallback engine's model | The backend is a Remote Speech Engine and a fallback is set |
| S1-mini | Dictation cleanup is on, overall or for any one hotkey, and runs on this computer rather than [on the server](./server.md#dictation-cleanup-on-the-server) |
| The selected text-to-speech model or Piper voice | Text-to-speech is on and that engine is selected |

Everything else that VoxCtrl downloaded is listed under *Not in use*, ticked
for removal. Untick anything you want to keep for later.

With a Remote Speech Engine the dialog asks which fallback engine you want
before it lists anything, and saves your answer as the
[fallback](#fallback-when-the-server-is-unreachable). The fallback runs the
model set in that engine's own settings, so that is the model kept. With **None**
no speech model is kept, and dictation fails with an error while the server is
unreachable.

**What is never touched:**

- **Custom voices**: the `cloned-tts-voices` folder, and any folder you set as
  a voice-cloning engine's voice folder. A model whose folder contains your
  custom voices folder is kept whole.
- **Engine programs**: the Piper binary and the audio.cpp runtime. They are
  small, and are not models.
- **Files VoxCtrl did not download.** In a Whisper model folder or Piper voice
  folder you chose yourself, only files with the exact names VoxCtrl downloads
  are listed; your own converted models and voices are left alone. A
  Breeze-TTS-2, VoxCPM2, Kitten TTS 2 or Inflect-Micro model you moved to a folder of your
  own is not listed at all.
- **Symbolic links.** A link is never followed: what it points to is neither
  counted nor deleted.

A removed model can be downloaded again at any time by selecting it in
Settings.
