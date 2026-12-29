# Text-to-Speech

**Crate:** `crates/voxctrl-tts/`

## Overview

VoxCtrl includes a neural TTS engine for voice output. This is useful for reading back transcriptions, confirming commands, or building conversational voice interactions via the MCP server.

Six of the neural engines — Pocket-TTS, Breeze-TTS-2, VoxCPM2, Kitten TTS 2,
Reverb-TTS and Qwen3-TTS — run through [audio.cpp](https://github.com/0xShug0/audio.cpp), a ggml-based,
Apache-2.0-licensed C++ inference engine with a Vulkan GPU backend. VoxCtrl
downloads audio.cpp's prebuilt binaries (release `v0.9.4`, pinned as
`AUDIOCPP_RELEASE_VERSION` in `audiocpp.rs`) — no C++ toolchain, no Python, and no proprietary
dependencies (this replaced an earlier pure-Rust/Candle implementation that
pulled in `intel-mkl-src`, a proprietary-licensed Intel MKL redistribution
incompatible with VoxCtrl's MIT license).

`tts.audiocpp_server` replaces that managed runtime with an `audiocpp_server`
binary of your own, for every audio.cpp engine, while it is set. A package can
also ship one in `usr/lib/voxctrl/audiocpp_server` (beside `usr/bin/`); VoxCtrl
then uses it instead of downloading the runtime, unless the setting is set. The
order is: the setting, the bundled server, VoxCtrl's own install, then `PATH`. Reverb-TTS
needs this today, because no audio.cpp release has its family yet. VoxCtrl
neither installs nor upgrades a binary you point it at, and restarts the
resident session when the path changes.

Synthesis runs through a long-lived `audiocpp_server` process per engine
(`crates/voxctrl-tts/src/audiocpp.rs`, `AudioCppSession`) rather than a fresh
`audiocpp_cli` spawn per utterance: loading a multi-gigabyte GGUF model
dominates a one-shot call's wall time (measured on Breeze-TTS-2: ~4s of a
~5s request was model load, ~1s was generation), so a resident session is the
difference between a multi-second and a sub-two-second reply. Requests go
over HTTP (`POST /v1/audio/speech`) to a `127.0.0.1` port VoxCtrl picks at
spawn time. This session is exactly what [Model Memory](#model-memory-on-demand-loading)
manages: dropping it (idle-unload, an engine switch, or a GPU-setting change)
kills the child process outright.

**Runtime version and upgrades.** VoxCtrl installs audio.cpp into
`~/.local/share/voxctrl/audiocpp/` and records what it installed (release and
build, e.g. `v0.9.4-portable`) in a `VOXCTRL_AUDIOCPP_VERSION` file there. An
install whose marker is missing or names anything else counts as outdated and
is replaced in place, at whichever of these comes first: app start (when the
selected TTS engine runs on audio.cpp), the first speech request, or the
**Download** of any audio.cpp-backed model. Files a still-running
`audiocpp_server` is using are unlinked first, so the swap doesn't fail on a
busy executable. If the download fails (offline, say) the installed runtime is
used as it is and the update is tried again next time. An `audiocpp_server` you
installed yourself on `PATH` (with no managed install) is never touched.

**Which build.** Of the two Linux Vulkan builds upstream publishes, VoxCtrl
installs the `-portable` one (`AUDIOCPP_LINUX_BUILD`). The plain build is
compiled for the machine that built it: v0.9.4's uses AVX-512 throughout, and
on a CPU without it `audiocpp_server` starts normally and then dies with
`SIGILL` ("Illegal instruction") on the first speech request, on the CPU and
Vulkan backends alike. The portable build carries a ggml CPU backend per
processor generation as shared libraries next to the binary and picks one at
run time. VoxCtrl 0.9.4 to 0.9.9 installed the plain build; 0.9.10 replaces it
automatically.

**System requirement.** The v0.9.4 runtime, either build, needs glibc 2.43 or
newer (Ubuntu 26.04, or a rolling distribution such as Arch). On an older system
`audiocpp_server` does not start and the error names `GLIBC_2.43`; Piper,
eSpeak and Inflect-Micro are unaffected.

**Model downloads** stream straight into the engine's model directory through a
`<file>.part` file that is renamed into place only once complete, so a
half-finished GGUF is never loaded or mistaken for a ready model. There is no
overall time limit (the files run to several GB); a connection that stalls for
two minutes is abandoned.

---

## Engines

### VoxCtrl server

Set **Engine** to **VoxCtrl server** (`tts.engine = "server"`) to have a
[VoxCtrl server](./server.md) do the speaking. The server synthesizes and sends
the audio back; this computer only plays it, so it downloads and loads no TTS
model.

- The server is the one under **Settings → Engine → My own server
  Settings** (`engine.remote_openai.endpoint` and `api_key`). It is used for
  speech even when a local speech engine is selected.
- **Engine** (`tts.server_engine`) lists the engines that server has set up.
  The server's owner decides which exist; a client cannot add one.
- **Voice** (`tts.server_voice`) lists the chosen engine's own voices and, for
  engines that clone, **your own voices**: the clips in this computer's cloned
  voices folder. Picking one uploads it; it is stored on the server for this
  computer only, and deleting the clip here removes it there. Details are in
  [Your own voices on the server](./server.md#your-own-voices-on-the-server).
- **Speed**, the stop key, pronunciation snippets and custom vocabulary are
  applied here as with any other engine. Pre-warming and the model memory mode
  have nothing to act on.
- The whole passage is synthesized before playback starts. If the server can't
  be reached nothing is spoken and the reason is shown; there is no local
  fallback.

Setting up the server side is covered in
[Text-to-speech on the server](./server.md#text-to-speech-on-the-server).

### Phonon (Neural, In-Process, English)

[Phonon](https://github.com/gradium-ai/xn-ptts) is Gradium's on-device
text-to-speech runtime, and **Phonon 31m** ([`gradium/phonon-31m-en`](https://huggingface.co/gradium/phonon-31m-en))
its 31M-parameter English model, built on Kyutai's Pocket TTS and the Mimi
codec. VoxCtrl runs it **inside the app**, through the `ptts` crate (pinned to
0.8.5), on the CPU: no helper program, no audio.cpp runtime, no GPU and no
glibc requirement beyond the app's own.

- **Speed.** Audio is streamed frame by frame (80 ms), and playback starts with
  the first frame. On a 4-core CI machine a 10.5 s reply took 1.25 s with two
  threads (8.5x faster than real time), with the first audio after about 95 ms
  and about 270 MB of memory.
- **Model download.** About 65 MB (`config.json`, `tokenizer.json`,
  `model.q8.gguf`, `default-voice.safetensors`) into
  `~/.local/share/voxctrl/models/phonon-31m-en/` (`tts.phonon.model_dir`),
  from the commit `ptts` 0.8.5 pins. Not gated: no Hugging Face token needed.
- **Voices.** "Model default", or one of the 24 English voices (12 US, 12 UK)
  of Gradium's catalog [`gradium/phonon-voices`](https://huggingface.co/gradium/phonon-voices),
  also pinned to one commit. A voice is a 250 KB file, fetched into the voice
  clip cache the first time it speaks. Phonon cannot clone a voice from a clip
  on this computer: the published model has no speaker encoder.
- **Your own voice (hosted mode).** `tts.phonon.voice = "custom:<id>"` speaks
  in a voice the account service made from your recording through Gradium's
  API; its file is downloaded from the account to `voices/custom/<id>.safetensors`
  in the model folder. Hosted mode uses Phonon for replies and picks the voice
  from the account (see [Account](account.md#hosted-mode)), unless you pick
  another engine there (`account.own_tts_engine`). While the model is
  not downloaded yet and a VoxCtrl server is set up, that server speaks instead.
- **Threads.** `tts.phonon.threads`, 0 for automatic (two). Two measured faster
  than four on a four-core machine, and leave the rest of the CPU to dictation.
- **Text.** Phonon spells out numbers, times, amounts and the like itself, in
  English.
- **CPU.** The `xn` tensor library under it picks its SIMD kernels when it is
  compiled. `.cargo/config.toml` builds Rust code for the same AVX2 + FMA + F16C
  baseline as whisper.cpp; without it the engine falls back to scalar code,
  about four times slower.
- **Licenses.** The runtime is MIT or Apache 2.0, the model and the voices
  Apache 2.0: free for commercial use. (The larger Phonon 40m models, for other
  languages, are CC BY-NC 4.0 and are not offered.)
- **Build feature.** `phonon` on `voxctrl-tts`, which the app and the server
  turn on. Without it the engine is listed, and Settings says the build lacks it.

### Breeze-TTS-2 (Neural, Voice Cloning)
[Breeze-TTS-2](https://huggingface.co/BreezeBlue/Breeze-TTS-2) is an open-weight, bilingual (English/Chinese) speech generation model by BreezeBlue, designed specifically for ultra-low latency real-time interaction. VoxCtrl runs it through audio.cpp's `breeze_tts` model family.

> **Known limitation (observed on audio.cpp v0.8.0; not yet re-checked on v0.9.4):** the model family also advertises **Voice Design**
> (natural-language prompts, no reference clip needed — passed as `request_options.instruction`,
> the family's own request-option name; the generic `--instruct`/`instruct` field does not work
> for `breeze_tts`). In practice it does not reliably apply the described voice and the output
> quality suffers, so the UI only offers Voice Cloning for this engine — `speaker_prompt` and
> `voice_mode: "prompt"` remain in the config for compatibility but are not reachable from
> Settings or the setup wizard.

Voice Cloning for Breeze-TTS-2 additionally requires a matching transcript: audio.cpp rejects a clone request with no `--reference-text`, so a `.txt` file alongside the `.wav` reference clip is mandatory here (optional for Pocket-TTS/VoxCPM2).

> **License & Responsible Use Warning:**
> Breeze-TTS-2 model weights are released under the **BreezeBlue Research and Non-Commercial License**. Commercial use requires separate written authorization from the model's publisher. Settings and the setup wizard both show this warning before you download the model.

**Features & Optimization:**
- **Model download:** The GGUF package is hosted on the (ungated) `audio-cpp/audio.cpp-gguf` mirror — no HuggingFace token required.
- **GPU Acceleration:** Vulkan offload can be enabled in Settings (`tts.breeze_tts_2.gpu`); synthesis falls back to the CPU whenever no usable Vulkan device is found. See [GPU Acceleration](#gpu-acceleration).

### Piper (Primary)
[Piper](https://github.com/rhasspy/piper) is a fast, local neural TTS system using ONNX models. It produces high-quality natural-sounding speech entirely offline.

VoxCtrl invokes the `piper` binary directly (looks first in `~/.local/share/voxctrl/piper/piper`, then on PATH). It pipes text to Piper's stdin, receives raw 16-bit PCM on stdout, and plays via rodio (cross-platform).

### Pocket-TTS (Neural, Voice Cloning)
[Pocket-TTS](https://huggingface.co/kyutai/pocket-tts) is Kyutai's lightweight FlowLM + Mimi-codec TTS model. VoxCtrl runs it through audio.cpp's `pocket_tts` model family, via a resident `audiocpp_server` session (see [Overview](#overview)).

audio.cpp's PocketTTS GGUF package ships precomputed voice embeddings for a curated set of named voices, so a built-in voice is selected with `voice: "<id>"` and needs no live cloning step. A custom `.wav` clip dropped into the shared voice folder is still cloned live via `voice_ref`.

**Prerequisites:** none — the GGUF model and voice embeddings download from the (ungated) `audio-cpp/audio.cpp-gguf` mirror with no HuggingFace token required.

### Inflect-Micro-v2 (Neural, ONNX)
[Inflect-Micro-v2](https://huggingface.co/owensong/Inflect-Micro-v2) is a ~9.4M-parameter VITS-family text-to-waveform model (37.5 MB FP32, Apache 2.0) producing 24 kHz mono audio from a single fixed English voice. It is the smallest neural option VoxCtrl offers and runs in-process through ONNX Runtime with no subprocess.

The verified FP32 export is published separately as [`Inflect-Micro-v2-ONNX`](https://huggingface.co/owensong/Inflect-Micro-v2-ONNX), with the graphs under `onnx/`. VoxCtrl lists the repository through the Hugging Face API and downloads the graphs plus their accompanying files into `~/.local/share/voxctrl/models/inflect-micro/`. Point `model_dir` at an existing copy to skip downloading.

**Pipeline**, following the export's own `inference_onnx.py`:

1. `duration.onnx` — `tokens` (int64 `[1, N]`), `lengths` (int64 `[1]`), `length_scale` (float32 scalar) → `m_p_exp`, `logs_p_exp`, `y_mask`
2. Latent noise `zp_noise` is drawn **host-side** with `m_p_exp`'s shape
3. `decode.onnx` — `m_p_exp`, `logs_p_exp`, `y_mask`, `zp_noise`, `noise_scale` (float32 scalar) → `waveform`

`length_scale` is `1.0 / speed`; `noise_scale` is the variation setting (0.0–1.0, default 0.667). Both scale inputs are rank-0 (scalar) tensors, matching `np.asarray(value, dtype=np.float32)` in the reference.

**Tokenization.** Phoneme ids are positions in the ordered 178-entry `symbols` list from the model's text frontend (`text/symbols.py`), which follows the tacotron layout: a pad, then punctuation, ASCII letters, and the IPA inventory. Ids are interleaved with blanks into `[0, s₀, 0, s₁, …, 0]` (length `2n+1`); there is no BOS/EOS wrapper. `'` appears twice in the list and, as in Python's dict comprehension, the later index wins.

That list is published in the PyTorch repository rather than with the graphs, so VoxCtrl fetches it separately after the download. The loader parses the tacotron form (`symbols = [_pad] + list(_punctuation) + ...`, resolving the named constants) as well as plain list literals, JSON arrays, and symbol→id maps — and identifies the table by parsing rather than by filename, so it does not depend on a fixed name. eSpeak-NG's `en-us --ipa` output is fully covered by this inventory; any symbol that ever falls outside it is skipped with a warning rather than failing the utterance.

**Assets.** The graphs are found by listing the hub API rather than assuming a path, and the phoneme table is identified by parsing candidate files rather than by filename — both had to be discovered, since the export publishes the graphs and the symbol list in different repositories and ships no standalone table.

**Chunking.** Text is normalised, split after `.!?;:` followed by whitespace, and any sentence over 280 characters is split again at the last `,`/`;`/`:` in range (or the last space). Each sentence is its own chunk — they are not packed together — so the per-chunk boundary pause (0.28 s after `?`, 0.22 s after `.`, down to 0.08 s with no terminator) lands correctly. Every chunk gets a 5 ms edge fade, and the seed advances per chunk. Playback of each chunk overlaps generation of the next.

**Seed reproducibility.** The reference draws `zp_noise` with NumPy's PCG64. VoxCtrl uses its own PCG64 with Box–Muller instead, so output is fully deterministic for a given seed *within VoxCtrl*, but a seed does not select the same sample as the same seed in the Python reference. Any correctly-distributed noise produces valid audio; the seed only chooses which sample you get.

**Prerequisites:**

- Nothing, in a standard build: `inflect-micro` is a default feature, so ONNX
  Runtime is fetched at build time and linked in (the `download-binaries` setup
  `voxctrl-inference` uses), and the resulting binary needs no system
  `libonnxruntime`. Building therefore needs network access to the ONNX Runtime
  binary host; `--no-default-features --features custom-protocol` builds offline
  without this engine or Moonshine.

  In a build without the feature the model still **downloads** — only synthesis is
  gated — so Settings shows the engine as ready while Test TTS stays disabled and
  explains why.

- `espeak-ng` installed on the system, used for grapheme-to-phoneme conversion. Settings and the setup wizard install it with one button; see [Espeak-ng](#espeak-ng-lightweight).

Graph signatures are verified at load, and a missing input is a hard error reporting what the graph actually declares. Settings → TTS → Inspect graphs (or the `inflect_micro_inspect` command) reports that signature for a downloaded model.

**Debugging.** When synthesis misbehaves, run the pipeline outside the app:

```bash
cargo run -p voxctrl-tts --features inflect-micro --example inflect_probe
cargo run -p voxctrl-tts --features inflect-micro --example inflect_probe -- "custom text"
```

It runs phonemization → tokenization → both graphs and writes `inflect_probe.wav`
to the temp directory, with no Tauri, no event plumbing and no audio device. Each
stage prints before and after it runs, so a stall or crash leaves the responsible
stage as the last line on screen. Because it writes a WAV instead of playing it,
it also separates a synthesis fault from a playback one — something the app's
Test button cannot distinguish.

### VoxCPM2 (Neural, Voice Design & Cloning)
[VoxCPM2](https://huggingface.co/openbmb/VoxCPM2) is an open-source speech generation model by OpenBMB released under the **Apache-2.0 License**. VoxCtrl runs it through audio.cpp's `voxcpm2` model family, generating rich 24 kHz mono audio.

**Key Features:**
- **Voice Design**: Generate speech using a natural-language description of the speaker voice (`speaker_prompt`), e.g. *"A calm young female voice speaking clearly with a gentle tone."* — passed through as `--instruct <prompt>`.
  > **Known limitation (observed on audio.cpp v0.8.0; not yet re-checked on v0.9.4):** `--instruct` is accepted for `voxcpm2`'s `tts` task but currently has no effect — synthesis always uses the model's default voice regardless of the prompt (confirmed: identical output for contradictory prompts, with or without `--instruct` at all). This is an upstream audio.cpp gap, not a VoxCtrl setting; use Voice Cloning for a specific voice until it's fixed. Breeze-TTS-2's Voice Design has a similar problem (see above) — Voice Cloning is the only mode either engine exposes in the UI.
- **Voice Cloning**: Clone a voice using reference `.wav` audio clips stored in the shared voices directory (`~/.local/share/voxctrl/cloned-tts-voices/`).
- **Ultimate Cloning**: When a paired reference audio and matching transcript file exist in the same directory, the transcript is forwarded as a `reference_text` load option for higher-fidelity cloned synthesis.
- **Model download**: The GGUF package is hosted on the (ungated) `audio-cpp/audio.cpp-gguf` mirror — no HuggingFace token required. Assets are stored in `~/.local/share/voxctrl/models/voxcpm2/` (configurable via `tts.vox_cpm_2.model_dir`).
- **GPU Acceleration**: Optional Vulkan acceleration (`tts.vox_cpm_2.gpu`) with seamless CPU fallback.

### Kitten TTS 2 (Neural, Multilingual, Voice Cloning)
[Kitten TTS 2](https://huggingface.co/KittenML/kitten-tts-2) by KittenML is a
1.7B-parameter speech language model. It is a different model from the original
15–80M-parameter Kitten TTS: much larger, multilingual, with voice cloning and
expression tags. VoxCtrl runs it through audio.cpp's `kitten_tts2` family
(`crates/voxctrl-tts/src/kitten.rs`), producing 24 kHz mono audio.

> **License:** the weights are under the **Stellon Labs Community License**, not
> VoxCtrl's MIT license. Personal, research and non-commercial use are free.
> Commercial use requires registering with Stellon Labs, and the free grant ends
> once you or your affiliates pass USD $1M in annual revenue or total funding.
> The model and audio it produces may not be used to train, distill or improve
> other models. Apps that ship with the model must show "Powered by Stellon
> Labs"; VoxCtrl shows it in the TTS settings, the setup wizard, and the About
> tab's credits. The license can be revoked.

- **Voices** (`tts.kitten_tts_2.voice_mode`):
  - `"preset"` (default) — a voice built into the model, by name
    (`tts.kitten_tts_2.voice`, default `"Bruno"`, case-sensitive). Settings
    lists the 38 named English voices and nine language voices of the default
    package (`KITTEN_TTS_2_VOICES`); any other name can be typed in, and
    audio.cpp answers an unknown one with `unknown Kitten TTS 2 voice: <name>`.
  - `"clone"` — a 1–30 second clip of one speaker from the shared voice folder
    (`tts.kitten_tts_2.cloned_voice`). Like Breeze-TTS-2, cloning **requires**
    the clip's exact transcript in `<id>.txt` next to `<id>.wav`; audio.cpp
    refuses a clone without one, and VoxCtrl says so before sending the
    request. Use a clean clip with no long pauses — upstream reports that
    pauses in the reference make the cloned voice stop and start.
- **Languages:** there is no language switch. Pick a language-named preset
  (Arabic, Chinese, French, German, Hindi, Italian, Portuguese, Russian,
  Spanish) and write the text in that language, or clone from a clip in the
  target language.
- **Numbers and symbols:** audio.cpp's port leaves out Kitten's upstream text
  normalizer, so VoxCtrl spells out digits, money, percentages, ordinals and
  clock times as English words first (`voxctrl_text::spell_out_numbers_en`:
  "$4.50" → "four dollars and fifty cents", "3rd" → "third", "14:30" →
  "fourteen thirty"). It is skipped for the language presets, whose text isn't
  English.
- **Delivery** (`tts.kitten_tts_2.preset`): `"stable"` (default) or
  `"expressive"`, audio.cpp's two sampling presets, sent as the `preset`
  request option. Text can begin with an emotion tag — `[angry]`,
  `[contemplative]`, `[excited]`, `[joyful]`, `[mundane]`, `[nervous]`,
  `[sad]`, `[stern]`, `[surprised]`, `[tender]` — and include vocal events such
  as `<sigh>`, `<laugh>`, `<pause>` or `<um>`, and `(((emphasis)))`. These pass
  through to the model unchanged; upstream calls them beta and treats them as
  hints, not guarantees.
- **Model download:** `KittenTTS2-GGUF/kitten-tts2-20261021-q8_0.gguf` (3.3 GB,
  Q8_0 body with a BF16 embedding — audio.cpp's default and recommended
  package) from the ungated `audio-cpp/audio.cpp-gguf` mirror, into
  `~/.local/share/voxctrl/models/kitten-tts-2/` (configurable via
  `tts.kitten_tts_2.model_dir`). Downloading also installs or upgrades the
  audio.cpp runtime, since releases before v0.9.4 don't have this family. The
  engine reports itself not ready — and the **Download** button stays active —
  while VoxCtrl's runtime is missing or older than v0.9.4, even if the model
  file is present; pressing it then upgrades the runtime without re-fetching the model.
- **Memory:** budget several GB. On an RTX 4060 Ti, audio.cpp measured about
  4.7 GiB above baseline for preset speech and 5.9 GiB for cloning (CUDA). The
  file size is not a RAM estimate.
- **GPU acceleration** (`tts.kitten_tts_2.gpu`, off by default): Vulkan, as for
  the other audio.cpp engines. audio.cpp has validated `kitten_tts2` on CPU and
  NVIDIA CUDA only; VoxCtrl's runtime is the Vulkan build, so treat the GPU
  path as experimental and turn it off if synthesis fails or sounds wrong.
- **Limitations:** no streaming — each request is generated in chunks of about
  380 characters, and audio starts only after the whole utterance is done. The
  global `tts.speed` slider has no effect on this engine (audio.cpp has no speed
  control for it).

### Reverb-TTS (Neural, 7 Languages, Voice Cloning)
[Reverb-TTS](https://huggingface.co/software-mansion/Reverb-TTS) by Software
Mansion is a 297M-parameter zero-shot voice-cloning model, a pruned and
retrained OmniVoice, for English, German, French, Spanish, Italian, Polish and
Portuguese. It is small and fast: about 0.1 s of compute per request on an RTX
4090, with English word error rate on par with models several times its size.
VoxCtrl runs it through audio.cpp's `reverb` family
(`crates/voxctrl-tts/src/reverb.rs`), producing 24 kHz mono audio.

> **License:** the weights are **CC BY-NC 4.0** (non-commercial use, with
> attribution), and the bundled Higgs Audio v2 codec is under the Boson Higgs
> Audio 2 Community License. Neither is VoxCtrl's MIT license. Settings shows
> the notice before the download.

> **Needs an audio.cpp build with `reverb`.** The family is in review upstream
> and in no audio.cpp release yet, so VoxCtrl's managed runtime (v0.9.4) cannot
> run it. Build `audiocpp_server` from the `reverb-tts` branch and set its path
> as **audio.cpp server** in TTS settings (`tts.audiocpp_server`):
>
> ```bash
> git clone -b reverb-tts https://github.com/JRufer/audio.cpp
> cd audio.cpp
> cmake -B build -DCMAKE_BUILD_TYPE=Release -DENGINE_ENABLE_VULKAN=ON   # or -DENGINE_ENABLE_CUDA=ON, or neither for CPU
> cmake --build build -j 4 --target audiocpp_server   # a bare -j has no limit and can run out of RAM
> ```
>
> A local AppImage can carry that build instead:
> `./build_appimage.sh --audiocpp-server=/path/to/audiocpp_server` puts it in
> `usr/lib/voxctrl/`, where VoxCtrl prefers it to the runtime it would
> download, so Reverb-TTS works with no setting. Such an AppImage runs only on
> systems at least as new as the machine that built the server.
>
> Until one of those is in place the engine reports itself not ready and Settings says why.
> The setup wizard does not offer Reverb-TTS yet for the same reason.

- **Voices** (`tts.reverb.voice_mode`):
  - `"preset"` (default) — one of the 16 voices built into the package
    (`tts.reverb.voice`, default `"en_female_narrator"`; `REVERB_VOICES`).
    The prefix is the voice's own language: `en_male_angry`,
    `de_female_standard`, `it_male_expressive` and so on.
  - `"clone"` — a short clip of one speaker from the shared voice folder
    (`tts.reverb.cloned_voice`). Cloning **requires** the clip's exact
    transcript in `<id>.txt` next to `<id>.wav`; VoxCtrl says so before sending
    the request. 3 to 10 seconds of clean speech works best.
- **Language** (`tts.reverb.language`): `"en"`, `"de"`, `"fr"`, `"es"`, `"it"`,
  `"pl"` or `"pt"`, sent as the `language` request option. Empty (default)
  means the preset's own language, or English for a clone. Any voice can speak
  any of the seven; write the text in the language you pick.
- **Numbers:** for English, VoxCtrl spells out digits, money, ordinals and
  times first (`voxctrl_text::spell_out_numbers_en`), as for Kitten TTS 2.
- **Model download:** `JRufer/Reverb-TTS-GGUF/reverb-tts-q8_0.gguf` (875 MB, the
  Q8_0 generator plus the Higgs codec in one file; ungated) into
  `~/.local/share/voxctrl/models/reverb-tts/` (`tts.reverb.model_dir`). VoxCtrl
  starts audio.cpp on that file, not the folder, so an F16 conversion kept
  beside it does not confuse the loader.
- **Memory:** about 2 to 2.3 GB, on the CPU or in VRAM.
- **GPU acceleration** (`tts.reverb.gpu`, off by default): Vulkan, as for the
  other audio.cpp engines. Validated on CPU, CUDA and Vulkan; the first Vulkan
  request compiles pipelines and is slower.
- **Limitations:** no streaming, and `tts.speed` has no effect (the model has
  its own pacing).

### Qwen3-TTS (Neural, 10 Languages, Voice Cloning)

[Qwen3-TTS 0.6B Base](https://huggingface.co/Qwen/Qwen3-TTS-12Hz-0.6B-Base) is
Alibaba Qwen's 0.6B-parameter speech model (January 2026), with its own 12 Hz
multi-codebook audio codec. VoxCtrl runs it through audio.cpp's `qwen3_tts`
family on the managed runtime (`crates/voxctrl-tts/src/qwen3.rs`).

- **Languages:** Chinese, English, Japanese, Korean, German, French, Russian,
  Portuguese, Spanish and Italian. `tts.qwen3_tts.language` sets one (`zh`,
  `en`, `ja`, `ko`, `de`, `fr`, `ru`, `pt`, `es`, `it`); empty lets the model
  work it out from the text. Any voice speaks any of them. Qwen reads numbers
  and the like itself, so VoxCtrl does not spell them out.
- **Voices.** The Base model has no voices of its own: every voice is cloned
  from a clip, picked in the shared picker (`tts.qwen3_tts.voice`): one of the
  five built-in clips (Alba, Anna, Vera, Charles, Michael, from Kyutai's
  `tts-voices`, fetched once) or a `.wav` in the shared voice folder
  (`tts.qwen3_tts.voice_dir`).
  - With a `<id>.txt` next to `<id>.wav` holding exactly what is said in it,
    the clip is cloned in full (audio.cpp's in-context mode, the closest copy).
  - Without one, VoxCtrl sends `x_vector_only_mode`, which takes only the
    speaker's embedding from the clip. The built-in clips work this way.
  - Qwen recommends a clip of about 3 to 10 seconds of one speaker.
- **Model download:** `qwen3-tts-12hz-0.6b-base-q8_0.gguf`, 1.99 GB (generator
  and codec in one file), from the ungated `audio-cpp/audio.cpp-gguf` mirror
  into `~/.local/share/voxctrl/models/qwen3-tts/` (`tts.qwen3_tts.model_dir`).
  No HuggingFace token needed. VoxCtrl starts audio.cpp on the file, not the
  folder.
- **Speed and memory, CPU:** slow. On a 4-core CI machine (AMD EPYC, audio.cpp's
  default four threads) a 5 s reply took about 13 s (0.37x real time) with a
  built-in voice, and 23 s (0.23x) with a clip cloned in full from its
  transcript; loading took about 4 s and the server peaked at about 3.5 GB.
  The whole reply is made before playback starts (VoxCtrl does not use
  audio.cpp's streaming mode), so on a CPU expect a wait several times the
  length of the reply. Use a GPU, or Phonon for quick replies.
- **GPU acceleration** (`tts.qwen3_tts.gpu`, off by default): Vulkan, as for
  the other audio.cpp engines. Not yet tried on a GPU with VoxCtrl.
- **License:** Apache 2.0 for the weights; free for commercial use. Clone only
  voices you have the right to use.
- **Limitations:** `tts.speed` has no effect. Qwen's other checkpoints (1.7B
  Base, CustomVoice with nine preset speakers and style instructions,
  VoiceDesign) are not offered yet.

### NeuTTS (Experimental, Neural, 7 Languages, Voice Cloning)

[NeuTTS Mini 1](https://github.com/neuphonic/neutts) is Neuphonic's small
speech model. It runs on the processor only, streams, and is the same engine
[VoxCtrl Keys](https://github.com/JRufer/voxctrl-keys) has. It is **experimental**
here. Linux only for now: the Windows build has no NeuTTS and does not offer it.

- **Languages:** English, French, German, Spanish, Italian, Portuguese and
  Korean (`tts.neutts.language`: `en`, `fr`, `de`, `es`, `it`, `pt`, `ko`).
  Empty speaks a built-in voice's own language. The model also knows Chinese
  and Japanese; their data (14 MB and 107 MB) is not included.
- **Built-in voices** (`tts.neutts.voice`): 17, two or three per language, from
  Amelia and Oscar (English) to Minji and Junho (Korean).
- **Your own voice** (`voice_mode: "clone"`): a clip from the shared voice
  folder (`tts.neutts.voice_dir`) with what is said in it in `<name>.txt`.
  5 to 8 seconds work best and 20 is the most.
  - **Add a voice** writes the words down by dictation as soon as a clip is
    picked, and uses up to 10 seconds of a longer one, cut at a pause.
  - A clip added for another engine is found too. Its words can be filled in by
    dictation, and one longer than 20 seconds gets a short copy, so the
    original stays whole for the other engines.
  - The voice is made once from the clip, in a few seconds, and kept in
    `.neutts/` inside the voice folder. A changed clip, transcript or language
    makes it again. Settings says when the words don't match the clip, or when
    the clip is noisy, echoes or sounds like a phone call.
  - `language` says which language the clip is in, and the voice speaks that
    one. Empty is English.
- **Model download:** 128 MB (backbone, decoder and the encoder for own voices)
  from `JRufer/neutts-mini-1` on Hugging Face, checked against pinned SHA-256
  sums, into `~/.local/share/voxctrl/models/neutts-mini-1/`
  (`tts.neutts.model_dir`). No HuggingFace token needed.
- **License:** the **NeuTTS Open License 1.1**. Free to use, except commercially
  by an organization with a yearly revenue of US$1 million or more, which needs
  a license from Neuphonic. Settings shows this and the whole license, which
  ships in the program too. Clone only voices you have the right to use.
- **Why a helper program.** NeuTTS has its own ggml, which cannot be linked
  beside whisper.cpp's, so it runs in **`voxctrl-neutts-sidecar`**
  (`crates/voxctrl-neutts-sidecar/`), next to the VoxCtrl binary. They talk
  newline-delimited JSON-RPC over stdin/stdout (`ping`, `load`, `speak`,
  `cancel`, `create_voice`). It is started when the engine loads and killed when
  it unloads. Word lists, voices and licenses are embedded in it and unpacked
  into `runtime/` in the model folder. NeuTTS's usage reports are compiled out.
- **Processor threads** (`tts.neutts.threads`): `0` uses 2.
- **Limitations:** text is spoken in pieces of about 20 seconds, ended at a
  sentence. No GPU.

### Espeak-ng (Lightweight)
If Piper is unavailable or no voice is downloaded, VoxCtrl can use `espeak-ng`. It is invoked as a subprocess with the text as an argument. Quality is lower, but it is small and answers at once.

It is a system package, not part of VoxCtrl. The `.deb` and the AUR packages depend on it. Elsewhere on Linux, choosing eSpeak-NG or Inflect Micro without it shows an **Install eSpeak-NG** button (Settings → TTS and the setup wizard), which runs the system's package manager (apt, dnf, pacman or zypper) through `pkexec`, so the desktop asks for the administrator password. Without `pkexec`, or on another package manager, the command or a note is shown instead. On Windows the same place has a **Download eSpeak-NG** button and the steps for its installer (`espeak-ng.msi`). VoxCtrl finds it on `PATH` or in `Program Files\eSpeak NG`, so no restart is needed. If Windows cannot start it, the [Visual C++ Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe) is missing.

---

## GPU Acceleration

Seven engines can run on the GPU, each through its own mechanism:

*   **Piper** (`tts.gpu`): appends the `--cuda` CLI flag to the spawned `piper`
    subprocess at runtime. Needs the app built with the `cuda` feature.
*   **Pocket-TTS** (`tts.pocket_tts.gpu`), **Breeze-TTS-2**
    (`tts.breeze_tts_2.gpu`), **VoxCPM2** (`tts.vox_cpm_2.gpu`), and **Kitten
    TTS 2** (`tts.kitten_tts_2.gpu`), **Reverb-TTS** (`tts.reverb.gpu`) and
    **Qwen3-TTS** (`tts.qwen3_tts.gpu`): each starts its `audiocpp_server` with
    `"backend": "vulkan"` instead of `"cpu"`. No special build feature is needed — audio.cpp's prebuilt Linux
    release already ships a Vulkan backend alongside CPU.

If a Vulkan device cannot be opened (no compatible GPU, missing driver, or a
build without a Vulkan-capable release), `audiocpp_server` reports the failure as
an ordinary request error rather than silently falling back — VoxCtrl surfaces
it as a TTS error rather than downgrading automatically. Turn the setting back
off to run on the CPU.

Inflect-Micro-v2 runs on ONNX Runtime's CPU provider. Inflect is small enough
(9.4M parameters) that CPU synthesis is fast; the upstream export also supports
CUDA and DirectML providers, which VoxCtrl does not currently select.

### Requirements & Setup:
1.  A Vulkan-capable GPU and drivers, for the audio.cpp-backed engines
    (or a CUDA-compatible NVIDIA GPU, for Piper's separate `cuda` feature).
2.  Build with the feature for the engine you want:
    ```bash
    cargo tauri dev --features cuda           # Piper
    ```
    Pocket-TTS, Breeze-TTS-2, VoxCPM2, and Kitten TTS 2 need no VoxCtrl build
    feature — Vulkan support lives entirely in the downloaded audio.cpp runtime.

---

## Voice Catalogue

### Piper Voices

Voices are downloaded as `.tar.gz` archives from the Piper GitHub release (`v0.0.2`). Extracted `.onnx` and `.onnx.json` files are stored in the configured voice directory (see [Configuration Options](#configuration-options) below). The default is `~/.local/share/voxctrl/piper-voices/`.

**Adding your own voices.** Any Piper voice placed in that directory is offered in the voice picker, marked *(Custom)*, alongside the catalogue below — there is no need to overwrite a catalogue voice to use one. Drop in both files the voice ships with, the model and its config (for example `pl_PL-gosia-medium.onnx` and `pl_PL-gosia-medium.onnx.json`); a model without its config is skipped, because Piper cannot load one without the other. The picker reads the folder when the TTS settings open and whenever the voice directory is changed. Playback uses the sample rate in each voice's own `.onnx.json`, so a voice at any rate plays at its proper pitch; the table below is only the fallback for a catalogue voice whose config is missing. Community voices can be found at [piperhub.org](https://piperhub.org/voices/).

| Voice name | Quality | Sample rate |
|---|---|---|
| `en-us-libritts-high` | high | 22050 Hz |
| `en-us-ryan-high` | high | 22050 Hz |
| `en-us-ryan-medium` | medium | 22050 Hz |
| `en-us-ryan-low` | low | 16000 Hz |
| `en-us-lessac-medium` | medium | 16000 Hz |
| `en-us-lessac-low` | low | 16000 Hz |
| `en-us-amy-low` | low | 16000 Hz |
| `en-us-kathleen-low` | low | 16000 Hz |
| `en-us-danny-low` | low | 16000 Hz |
| `en-gb-southern_english_female-low` | low | 16000 Hz |
| `en-gb-alan-low` | low | 16000 Hz |

The default voice is **`en-us-lessac-medium`**.

### Pocket-TTS Voices

VoxCtrl bundles a small catalogue of named voices, each backed by a precomputed embedding shipped in audio.cpp's PocketTTS GGUF package. Selecting a built-in voice sends its id as `voice` to the resident `audiocpp_server` — no live cloning step.

| ID | Name |
|---|---|
| `alba` | Alba (Female, default) |
| `anna` | Anna (Female) |
| `vera` | Vera (Female) |
| `charles` | Charles (Male) |
| `michael` | Michael (Male) |

### Inflect-Micro-v2 Voices

None — the model has a single fixed English voice, so Settings shows a seed and a variation control instead of a voice picker. Changing the seed resamples the delivery of the same voice; it does not select a different speaker.

### Adding a voice from Settings

Every engine that clones from a clip (Pocket-TTS, Qwen3-TTS, Kitten TTS 2,
Reverb-TTS and NeuTTS in clone mode, VoxCPM2, Breeze-TTS-2) has **Add a voice** under its
voice folder: choose a `.wav`, name it and, optionally (required for Kitten,
Reverb, NeuTTS and Breeze), type what is said in it or press **Fill in by
dictation**, which runs where your dictation runs. VoxCtrl copies the clip into that
engine's voice folder as `<name>.wav` (and `<name>.txt`), lists it and selects
it. Names take letters, digits, spaces, `-` and `_`, up to 64.

When a speech server is set (the Remote Speech Engine, or the account's server
in hosted mode), **Also send it to my speech server** (on by default) and
**Send my voices to the server** sync the folder to that server, the same way
as the VoxCtrl server engine does (see
[Your own voices on the server](./server.md#your-own-voices-on-the-server)), so
the voice can be picked there too. In hosted mode with Phonon, where a clip
can't be used on this computer, the Phonon section says to pick one of these
engines when the account can't make voices from recordings.

### Custom Pocket-TTS Voices

Drop a `.wav` reference clip into the configured `pocket_tts.voice_dir` (default `~/.local/share/voxctrl/cloned-tts-voices/`) to add it to the voice list — no re-encoding or extra metadata needed:

- The filename (without extension) becomes the voice's id, e.g. `narrator.wav` adds a voice listed as "Narrator (Custom)".
- Naming a clip after a built-in voice (e.g. `alba.wav`) overrides that voice's bundled embedding, cloning from the clip instead (`--voice-ref`).
- Custom clips are read directly from disk and passed to `audiocpp_server` as `voice_ref` as-is; they don't require `download_pocket_tts`.

---

## Voice Packs

### Piper — Checking and downloading

```typescript
// Check
const downloaded = await invoke<boolean>('check_voice_downloaded', {
  voiceName: 'en-us-lessac-medium',
  voiceDir: '',           // '' = use default directory
});

// Download
await invoke('download_voice', {
  voiceName: 'en-us-ryan-high',
  voiceDir: '',           // '' = default; or a custom path, e.g. '~/my-voices'
});
```

### Pocket-TTS — Checking and downloading

Pocket-TTS downloads the audio.cpp runtime binary (if not already installed), the GGUF model, and the selected voice's embedding — all from the ungated `audio-cpp/audio.cpp-gguf` mirror.

```typescript
// Check if the model and the selected voice's assets are on disk
const ready = await invoke<boolean>('check_pocket_tts_ready', {
  voice: 'alba',
  voiceDir: '',           // '' = default custom-voice directory
});

// Download the audio.cpp runtime (if missing), the model, and the voice embedding.
// No-op for custom voices resolved from voiceDir — they're already on disk.
await invoke('download_pocket_tts', {
  voice: 'alba',
  voiceDir: '',
});

// List the merged catalogue (built-ins + any .wav files found in voiceDir)
const voices = await invoke<{ id: string; label: string }[]>('list_pocket_tts_voices', {
  voiceDir: '',
});
```

---

## Audio Playback

After synthesis, audio is played using `rodio` (cross-platform):

- **Piper** produces raw 16-bit signed LE PCM; rodio plays it directly via `SamplesBuffer`.
- **Pocket-TTS, Breeze-TTS-2, VoxCPM2, and Kitten TTS 2** each synthesize the whole utterance in one `POST /v1/audio/speech` request to their resident `audiocpp_server` session; the WAV bytes come back in the response body and VoxCtrl decodes them in memory with `rodio::Decoder` (no temp file). Unlike the earlier in-process Candle implementation, playback cannot be interrupted mid-generation — only once the request completes — the same limitation Piper already has.

**Volume.** `tts.volume` (Settings → TTS → Volume, 0–150%) sets the level of
every engine's speech. For every engine but eSpeak it is the volume of the
rodio sink, so it is applied on this machine after synthesis, which means it
works with the VoxCtrl server engine too. eSpeak-NG plays through its own
audio output, so it gets the volume as its `-a` amplitude (100 = 100%). When
the settings are saved, the new volume also applies to speech that is already
playing (except eSpeak's, which picks it up from the next utterance). Above
100% the audio is amplified and the loudest engines can clip.

The TTS engine queues requests in a bounded channel (capacity 32). Utterances play sequentially — subsequent calls are queued and played in order without overlapping.

---

## Triggering TTS

### From the MCP Server
```json
{"method": "tools/call", "params": {"name": "speak_text", "arguments": {"text": "Recording complete."}}}
```

### From a Tauri IPC Command
```typescript
await invoke('speak_text', { text: 'Hello world', voice: 'en-us-ryan-high' });
// For Pocket-TTS the voice parameter overrides cfg.tts.pocket_tts.voice:
await invoke('speak_text', { text: 'Hello world', voice: 'charles' });
```

The `voice` parameter is optional; if omitted, the configured default voice is used.

### From a FIFO Response Pipe
If a target has a `response_pipe` path configured, VoxCtrl watches that FIFO for newline-terminated text and speaks each line:

```bash
echo "Recording started" > /tmp/voxctrl-tts.fifo
```

---

## Pre-warming

`pocket_tts.prewarm`, `breeze_tts_2.prewarm`, `vox_cpm_2.prewarm`,
`kitten_tts_2.prewarm`, and `inflect_micro.prewarm` all do the same thing for their respective engine:
load its model at startup instead of on first use.

```json
"tts": {
  "engine": "breeze_tts_2",
  "breeze_tts_2": { "prewarm": true }
}
```

When `prewarm` is `true`, `TtsEngineWorker::start()` enqueues a silent synthesis immediately after spawning the worker thread. The worker processes this short request (a single space) at startup — for Pocket-TTS, Breeze-TTS-2, VoxCPM2, and Kitten TTS 2 (which is sent a short "Hi." instead, since it rejects blank text) this spawns their `audiocpp_server` session and sends it that request, which is what actually forces the (lazily-loaded) GGUF model to load; for Inflect-Micro-v2 it loads the ONNX session directly. Subsequent user-triggered syntheses are faster because the model is already warm. This adds startup latency depending on model size and disk speed — several seconds for Breeze-TTS-2's ~5 GB GGUF.

Pre-warming is ignored when `memory_mode` is `"on_demand"` — the two settings want opposite things, and the memory mode wins.

---

## Model Memory (on-demand loading)

Piper and eSpeak-NG run a subprocess per utterance and hold nothing in
between, so `memory_mode` has nothing to do for them. Every other engine
keeps a resident model between utterances — Inflect-Micro-v2 in-process,
Pocket-TTS/Breeze-TTS-2/VoxCPM2/Kitten TTS 2 as a resident `audiocpp_server` session (see
[Overview](#overview)) — and `memory_mode` decides whether that residency
survives being idle:

```json
"tts": {
  "engine": "pocket_tts",
  "memory_mode": "on_demand",
  "idle_unload_secs": 900
}
```

| Mode | Behaviour |
|---|---|
| `"always_loaded"` (default) | The model is loaded on first use (or at startup with `prewarm`) and stays resident for the life of the TTS worker. Fastest, highest memory. Recording against a speech target, or a spoken command to one, starts that first load early, as in `"on_demand"` mode. Switching into this mode with `prewarm` on loads the model right away. |
| `"on_demand"` | The model is loaded when VoxCtrl knows it is needed, kept primed while it keeps being used, and dropped after `idle_unload_secs` (default 900 = 15 minutes) of inactivity. |

In `"on_demand"` mode TTS itself stays enabled the whole time — only the weights come and go:

* **Loading starts as early as possible.** `TtsCommand::Preload` is sent the moment a recording
  starts against a target that ends in speech (a `speak` target, or one with a `response_pipe`),
  so the model loads while the user is still talking rather than after they stop. Dictating into
  an ordinary injection target does not load it.
* **The idle countdown restarts on every use.** Speaking an utterance or pre-loading stamps the
  worker's `last_used`, so a back-and-forth conversation never reloads mid-flow. A long utterance
  does not count against the window either — the clock restarts when playback ends.
* **Unloading drops the model** — for Inflect-Micro-v2 that means the in-process ONNX session; for
  Pocket-TTS/Breeze-TTS-2/VoxCPM2/Kitten TTS 2 it means killing the resident `audiocpp_server` child process
  outright, not just asking it to free weights, so nothing about the model stays resident. The
  worker thread, its audio device, and the utterance queue stay up, so nothing else about TTS
  changes.
* **The floor is 30 seconds.** A shorter `idle_unload_secs` is clamped, since dropping the model
  between two sentences of the same reply would cost far more than it saves.

The mode is settable in **Settings → TTS → Model Memory** and from the **VoxCtrl tray icon**
("Unload TTS model when idle"), which toggles it live — the running worker is told about the new
policy (through `TtsCommand::UpdateConfig`) rather than restarted, so playback and the audio
device are untouched.

---

## Stopping Playback

The `stop_key` config field lists keys that interrupt current TTS playback when pressed:

```json
"tts": {
  "stop_key": ["KEY_ESCAPE"]
}
```

Sending `None` through the TTS engine channel (via `TtsEngineHandle::stop()`) clears the current utterance.

**The stop key stops an agent reply too.** An agent reply is spoken a sentence at a time as it streams in, so stopping the current utterance alone would let the next sentence start straight away. The stop key (and the `stop_tts` command behind the stop buttons) goes through `agent::interrupt`, which also silences the rest of the current reply; the reply stays on the overlay, and the next turn is spoken as usual. This works inside a hands-free conversation as well.

**Starting dictation also stops playback.** Every path that begins capture — the hotkey gesture, the settings window, the D-Bus service behind a native desktop shortcut, and MCP voice capture — goes through `AppState::begin_recording`, which interrupts the current response first. Talking over a spoken reply means interrupting it, and recording while the speakers are still going would feed VoxCtrl's own voice back into the microphone.

**Escape and the desktop portal.** The default stop key is Escape, and it works as it reads: press it and playback stops. How VoxCtrl registers it depends on the backend. Where VoxCtrl watches the key stream itself (X11, evdev, the Windows hook) nothing is grabbed, every app still receives Escape, and the binding is simply registered for the whole session. Where the desktop owns the grab (the XDG `GlobalShortcuts` portal), a standing registration would be *exclusive* — no other app would see Escape while VoxCtrl ran — so VoxCtrl holds it only while it is speaking and gives it back two seconds after playback ends. A stop key with a modifier (`Ctrl+Escape`) is an ordinary shortcut everywhere and is held throughout. See [hotkeys.md](hotkeys.md#bare-escape-and-the-exclusive-grab).

---

## Configuration Options

Under `tts` in `config.json`:

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Enable TTS functionality. Turning it off stops the TTS worker at once (no restart needed) |
| `engine` | string | `"espeak"` | `"piper"`, `"pocket_tts"`, `"inflect_micro"`, `"breeze_tts_2"`, `"vox_cpm_2"`, `"kitten_tts_2"`, `"reverb"`, or `"espeak"`. eSpeak-NG is the default because it's a system package with no model download; the others need a voice/model download first. |
| `voice` | string | `"en-us-lessac-medium"` | Default voice for Piper (hyphen-delimited) |
| `voice_dir` | string | `""` | Directory for Piper voice files; empty = `~/.local/share/voxctrl/piper-voices/` |
| `stop_key` | string[] | `["KEY_ESCAPE"]` | Keys that interrupt playback |
| `response_overlay` | bool | `true` | Show overlay indicator while TTS is speaking |
| `volume` | float | `1.0` | Playback volume, 0.0 – 1.5 (0–150%); see [Audio Playback](#audio-playback) |
| `gpu` | bool | `false` | Enable GPU acceleration (CUDA) for Piper. Pocket-TTS, Breeze-TTS-2, VoxCPM2, and Kitten TTS 2 have their own Vulkan GPU settings |
| `pocket_tts.voice` | string | `"alba"` | Default Pocket-TTS voice ID: `"alba"`, `"anna"`, `"vera"`, `"charles"`, `"michael"` |
| `pocket_tts.prewarm` | bool | `false` | Pre-warm the model on startup for faster first synthesis |
| `pocket_tts.voice_dir` | string | `""` | Directory scanned for custom `.wav` voice clips; empty = `~/.local/share/voxctrl/cloned-tts-voices/` |
| `pocket_tts.gpu` | bool | `false` | Enable Vulkan GPU acceleration |
| `breeze_tts_2.voice_mode` | string | `"prompt"` | `"prompt"` for Voice Design, `"clone"` to use a reference clip |
| `breeze_tts_2.speaker_prompt` | string | *(a calm, clear female voice)* | Natural-language description of the speaker, used in `"prompt"` mode |
| `breeze_tts_2.cloned_voice` | string | `"alba"` | Voice id from the shared clip folder, used in `"clone"` mode |
| `breeze_tts_2.voice_dir` | string | `""` | Shared with Pocket-TTS; empty = `~/.local/share/voxctrl/cloned-tts-voices/` |
| `breeze_tts_2.model_dir` | string | `""` | GGUF model directory; empty = `~/.local/share/voxctrl/models/breeze-tts-2/` |
| `breeze_tts_2.prewarm` | bool | `false` | Pre-warm the model on startup for faster first synthesis |
| `breeze_tts_2.gpu` | bool | `false` | Enable Vulkan GPU acceleration |
| `vox_cpm_2.voice_mode` | string | `"prompt"` | `"prompt"` for Voice Design, `"clone"` for reference voice clip |
| `vox_cpm_2.speaker_prompt` | string | *(calm young female voice)* | Natural-language voice description for Voice Design |
| `vox_cpm_2.cloned_voice` | string | `"alba"` | Voice ID from the shared voice clip folder for cloning |
| `vox_cpm_2.voice_dir` | string | `""` | Directory scanned for custom reference clips; empty = platform default |
| `vox_cpm_2.ultimate_cloning` | bool | `false` | Enable Ultimate Cloning when paired audio + transcript files are provided |
| `vox_cpm_2.model_dir` | string | `""` | Directory holding the GGUF model; empty = `~/.local/share/voxctrl/models/voxcpm2/` |
| `vox_cpm_2.prewarm` | bool | `false` | Pre-warm the model on startup for faster first synthesis |
| `vox_cpm_2.gpu` | bool | `false` | Enable Vulkan GPU acceleration |
| `kitten_tts_2.voice_mode` | string | `"preset"` | `"preset"` for a built-in voice, `"clone"` for a reference clip + transcript |
| `kitten_tts_2.voice` | string | `"Bruno"` | Built-in voice name (case-sensitive), used in `"preset"` mode |
| `kitten_tts_2.cloned_voice` | string | `""` | Voice id from the shared clip folder, used in `"clone"` mode; needs `<id>.txt` |
| `kitten_tts_2.voice_dir` | string | `""` | Shared clip folder; empty = `~/.local/share/voxctrl/cloned-tts-voices/` |
| `kitten_tts_2.preset` | string | `"stable"` | `"stable"` or `"expressive"` sampling |
| `kitten_tts_2.model_dir` | string | `""` | GGUF model directory; empty = `~/.local/share/voxctrl/models/kitten-tts-2/` |
| `kitten_tts_2.prewarm` | bool | `false` | Pre-warm the model on startup for faster first synthesis |
| `kitten_tts_2.gpu` | bool | `false` | Enable Vulkan GPU acceleration (experimental for this family) |
| `reverb.voice_mode` | string | `"preset"` | `"preset"` for a built-in voice, `"clone"` for a reference clip + transcript |
| `reverb.voice` | string | `"en_female_narrator"` | Built-in voice id, used in `"preset"` mode |
| `reverb.cloned_voice` | string | `""` | Voice id from the shared clip folder, used in `"clone"` mode; needs `<id>.txt` |
| `reverb.voice_dir` | string | `""` | Shared clip folder; empty = `~/.local/share/voxctrl/cloned-tts-voices/` |
| `reverb.language` | string | `""` | `"en"`, `"de"`, `"fr"`, `"es"`, `"it"`, `"pl"` or `"pt"`; empty = the preset's own language |
| `reverb.model_dir` | string | `""` | GGUF model directory; empty = `~/.local/share/voxctrl/models/reverb-tts/` |
| `reverb.prewarm` | bool | `false` | Pre-warm the model on startup for faster first synthesis |
| `reverb.gpu` | bool | `false` | Enable Vulkan GPU acceleration |
| `audiocpp_server` | string | `""` | An `audiocpp_server` binary to use for every audio.cpp engine instead of the managed one; Reverb-TTS needs one with the `reverb` family |
| `memory_mode` | string | `"always_loaded"` | `"always_loaded"` or `"on_demand"` — see [Model Memory](#model-memory-on-demand-loading) |
| `idle_unload_secs` | int | `900` | Idle seconds before the model is unloaded in `"on_demand"` mode (minimum 30) |
| `snippets` | object | *(VoxCtrl pronunciations)* | Word → spoken expansion map, applied to speech only |

**Example Pocket-TTS config:**

```json
"tts": {
  "enabled": true,
  "engine": "pocket_tts",
  "voice": "en-us-lessac-medium",
  "voice_dir": "",
  "stop_key": ["KEY_ESCAPE"],
  "response_overlay": true,
  "gpu": false,
  "pocket_tts": {
    "voice": "alba",
    "voice_dir": "",
    "gpu": true
  }
}
```

---

## TtsEngineHandle

The TTS handle is stored in `AppState` and shared with the MCP server, routing system, and IPC commands. It uses a robust, generation-based queue cancellation architecture so that calling `stop()` instantly interrupts active audio and safely discards all pending queued utterances without killing the worker thread:

```rust
pub struct Utterance {
    pub text: String,
    pub voice: Option<String>,        // None = use config default
    pub source_label: Option<String>, // "prewarm" = suppress audio output
}

pub enum TtsCommand {
    Play {
        utterance: Utterance,
        generation: u32,
    },
    UpdateConfig(TtsConfig), // live config swap, including the memory mode
    Preload,                 // load the model now, without speaking
    Shutdown,
}

pub struct TtsEngineHandle {
    tx: Sender<TtsCommand>,
    generation: Arc<AtomicU32>,
}

impl TtsEngineHandle {
    pub fn speak(&self, text: impl Into<String>);
    pub fn speak_utterance(&self, u: Utterance);
    pub fn stop(&self);               // Increments generation, interrupts active audio and discards queue
    pub fn shutdown(&self);           // Sends Shutdown command, terminating the worker thread
}
```

The handle is `Clone` — multiple callers can hold a copy and enqueue utterances concurrently.

### Playback callbacks

`TtsEngineWorker::start` takes three callbacks. `on_playback_start` is an
`UtteranceCallback` (`Fn(&Utterance, Option<Duration>)`): it is called when the
utterance actually starts playing, not when it is queued, with the utterance as
it was queued (before snippet expansion and vocabulary fixes, which only change
how it is pronounced) and how long it will play for at the current speed.
Engines that synthesize the whole utterance first pass the length (the
audio.cpp engines and the Remote Speech Engine through `play_wav_bytes`, and
Piper from its sample count). `play_wav_bytes` also skips silence at the start
of the clip, keeping 80 ms before the voice. The voice starts at the first 30 ms
that stay above about -40 dBFS, so a faint breath or a click doesn't count:
models such as Qwen3-TTS sometimes open a sentence with a long pause, which
delayed the voice and left a display paced from `start` running ahead of it.
The length it passes runs from there to the voice's last sound, so trailing
silence (which still plays) isn't counted. Phonon, Inflect-Micro
and eSpeak-NG stream, so they pass `None`. Inside the crate each engine gets a
`PlaybackStartCallback` (`Fn(Option<Duration>)`) with the utterance already
bound. `on_playback_end` (`Fn()`) is called when it finishes or is
stopped, and `on_error` with a message when it fails. The warm-up utterance
(`source_label: "prewarm"`) triggers none of them.

The app uses the start and end callbacks to drive the speaking indicator and,
when Settings → General → MCP → *Share what the agent says* is on, to feed
the agent's replies (utterances whose `source_label` is the agent's name) to
MCP's `wait_for_speech` tool, length included as `duration_seconds`. See
[MCP → `wait_for_speech`](mcp_documentation.md#wait_for_speech) and the
[Speech events](speech-events.md) format.

---

## Pocket-TTS / Breeze-TTS-2 / VoxCPM2 / Kitten TTS 2 Architecture

All four audio.cpp-backed engines share one session type (`AudioCppSession`
in `crates/voxctrl-tts/src/audiocpp.rs`), differing only in their model
family name, how their speaker is resolved (a `voice` preset, a `voice_ref`
clip with optional or required `reference_text`, or a Voice Design prompt in the
top-level `instruct` field), and any family-specific `options` — today only
Kitten TTS 2's `preset`. Before audio.cpp v0.9.4, VoxCtrl sent Breeze-TTS-2's
Voice Design prompt in a `request_options` object the server never read; it now
goes in `instruct`, the field audio.cpp documents for both families.

```
User speaks → transcription → speak_text IPC
                                    │
                         TtsEngineHandle::speak_utterance()
                                    │
                         (bounded channel, cap 32)
                                    │
      speak_pocket_tts() / speak_breeze_tts_2() / speak_vox_cpm_2() / speak_kitten_tts_2()
                                    │
              ┌─────────────────────┴──────────────────────┐
              │                                             │
     resolve speaker reference                    resolve_hf_reference_blocking()
     (built-in voice id, a local                   downloads a reference clip from
     voice_ref clip, or an                         the `audio-cpp/audio.cpp-gguf`
     instruct Voice Design prompt)                 mirror into VoxCtrl's own cache
              │                                             │
              └────────────────────┬────────────────────────┘
                                    │
              AudioCppSession::ensure(): spawns `audiocpp_server`
              once per (family, model_dir, gpu) — reused across
              utterances until the config changes or idle-unload
              drops it — writing a one-shot JSON config to a temp
              file (host/port/backend, one lazy-loaded model entry)
                                    │
                    poll GET /health until the server answers
                                    │
              session.speak(): POST /v1/audio/speech
              { "model": <family>, "input": <text>,
                "voice" | "voice_ref" | "instruct" | "request_options",
                "reference_text"? }
              — the model itself only loads on this first request
              (lazy_load), not at server spawn time
                                    │
                 response body is the synthesized WAV, in memory
                                    │
              audiocpp::play_wav_bytes(): rodio::Decoder(Cursor),
              leading silence skipped, voice length to on_start
                                    │
                           Sink::sleep_until_end()
```

Dropping the `Option<AudioCppSession>` slot (idle-unload, engine switch, or a
changed GPU/model-dir setting) kills the child `audiocpp_server` process via
its `Drop` impl — the model's memory, and the lightweight server process
itself, are both freed. See [Model Memory](#model-memory-on-demand-loading).
