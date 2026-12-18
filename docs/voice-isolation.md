# Voice Isolation

Voice isolation makes VoxCtrl transcribe **only your voice**. Someone can talk
in the background, a TV can play, a colleague can take a call next to you, and
only what you say is typed. If only someone else spoke during a recording, the
transcript is empty.

It learns your voice from a 20-second recording you make once, then removes
every other voice (and most background noise) from each recording before the
speech model hears it. It is off until you turn it on, and it can't be turned
on until you have recorded a good sample.

- [Turn it on in the app](#turn-it-on-in-the-app)
- [Turn it on on a VoxCtrl server](#turn-it-on-on-a-voxctrl-server)
- [Where it runs](#where-it-runs)
- [GPU acceleration](#gpu-acceleration)
- [Server settings](#server-settings)
- [Server API](#server-api)
- [Limitations](#limitations)
- [The model and its licenses](#the-model-and-its-licenses)

## Turn it on in the app

Open **Settings → Audio Input → Voice Isolation**.

![The Voice Isolation card in Settings → Audio Input](screenshots/settings-audio-voice-isolation.png)

1. Press **Record voice sample**. Sit where you usually dictate, with the
   microphone where it usually is.
2. Read the passage shown aloud at your normal volume and pace, and keep
   talking for the full 20 seconds. If you finish the passage early, keep
   going in your own words. Short pauses are fine. Nobody else should be
   talking while you record.
3. VoxCtrl checks the sample. It needs at least 8 seconds of speech, loud
   enough to learn from (louder than −42 dBFS) and not distorted. If the
   sample falls short, it says what to change and the sample isn't kept: record
   again.
4. With a good sample, the **Only transcribe my voice** switch is enabled.
   Turn it on.

**Record again** replaces the sample; **Delete sample** removes it and turns
voice isolation off. The sample is stored at
`~/.local/share/voxctrl/voice-sample.wav` (16 kHz mono WAV) and never leaves
your computer, except to your own speech server when you use one (below).

## Turn it on on a VoxCtrl server

When the app uses a [VoxCtrl server](./server.md), the server does the
isolating. Turn it on once on the server, then each person turns it on in
their own app as above. The app sends its sample to the server when you turn
the switch on, and removes it from the server when you turn the switch off.

**Installed server or AppImage:**

```bash
voxctrl-server --voice-isolation on     # or: VoxCtrl.AppImage --server --voice-isolation on
# then restart it, e.g.:
sudo systemctl restart voxctrl-server
```

`--voice-isolation on|off` writes the setting into `server.toml` and exits.

**Docker:** add one line to the `.env` file beside `docker-compose.yml`, then
recreate the container:

```bash
echo "VOXCTRL_SERVER_VOICE_ISOLATION=true" >> .env
docker compose up -d
```

On the next start the server downloads the model once (74 MB, or 94 MB for
the GPU build) and logs:

```
Voice isolation: on (VoxLock int8 on CPU, live text isolated too); clients enroll at /v1/voice-sample
```

`GET /health` then answers `"voice_isolation": true`, which is how the app
knows it can offer the switch.

Each client's sample is kept on the server in
`~/.local/share/voxctrl/client-voice-samples/<client id>.wav` (in Docker,
under the data volume). A client can only read, use or remove its own sample.
Turning isolation off on the server keeps the stored samples, so turning it
back on needs no new recordings.

## Where it runs

| The app's speech engine | Who isolates | What is isolated |
| --- | --- | --- |
| VoxCtrl server | The server | Dictations and, by default, live-text passes |
| A local engine (Whisper, Moonshine, Parakeet) | The app | Dictations; live text shows what was heard before isolation |
| VoxCtrl server, unreachable, with a fallback engine | The app | Dictations transcribed by the fallback engine |

Isolation never loses a dictation. If it fails, the recording is transcribed
as it is and the log says why. On the server, every transcription response
says what happened in an `X-VoxCtrl-Isolation` header: `applied`, `no-voice`
(only other people spoke, so the transcript is empty), `no-sample`, `skipped`,
`stopped`, `failed` or `off`.

## GPU acceleration

Voice isolation runs on the GPU wherever the speech engine does, through the
same ONNX Runtime providers as Parakeet and Moonshine:

| Build | GPU provider for isolation |
| --- | --- |
| AppImage / Windows GPU build (`parakeet-webgpu`) | WebGPU (any vendor) |
| CUDA builds (`parakeet-cuda`, `moonshine-cuda`) | CUDA |
| macOS (`parakeet-coreml`) | CoreML |
| Server: `--features voice-isolation-cuda` or `voice-isolation-webgpu` | CUDA or WebGPU, without a GPU speech engine |

On a GPU the full-precision model is used (`precision = "auto"`); on the CPU,
the 8-bit one. If the GPU provider can't start, isolation falls back to the
CPU and the startup log says so. In the app, the **Run on the GPU** switch (shown when the build has a GPU
provider) turns it off.

On one CPU core, isolation takes about a third of the recording's length
with the 8-bit model; the server and the app use up to 4 cores, which roughly
halves that on 2 cores and more on 4. On a GPU, VoxLock's own measurements put
it at about 40 times faster than real time.

Since 1.0.43 almost none of that is waited for. The model only looks
backwards (it carries a short memory from one slice of audio to the next), so
a dictation is isolated **while you talk**, a slice of about 0.8 seconds at a
time, and when you release the key only the last slice is left: well under a
tenth of a second, however long you talked. The result is the same as
isolating the finished recording. This happens:

- **On the server**, for a dictation the app streams up while you talk (the
  desktop app's normal upload, and VoxCtrl Keys' from Keys 0.33.0). An upload that arrives in one piece, or in
  another format than 16 kHz mono 16-bit PCM, is isolated once it has
  arrived, as before. The server log says which: `took N ms after it ended`
  for one isolated while it arrived.
- **In the app**, for a dictation going to a local engine. A dictation the
  fallback engine takes over from an unreachable server was not isolated while
  recorded (the server was going to do it), so it is isolated whole, as
  before.

Measured with the full-precision model on one CPU thread (a 4-core cloud
container): a 19-second recording took 12 s to isolate whole, and 69 ms after
its end when isolated while it arrived, with an identical result.

## Server settings

```toml
[voice_isolation]
enabled = false      # the switch
gpu = true           # use this build's GPU provider when it has one
precision = "auto"   # auto | int8 | int8-full | fp16 | fp32
threads = 0          # CPU threads per isolation; 0 = this machine's cores, up to 4
live = "auto"        # isolate live-text passes: "auto" (only on a GPU), true or false
```

| Key | Environment variable |
| --- | --- |
| `enabled` | `VOXCTRL_SERVER_VOICE_ISOLATION` |
| `gpu` | `VOXCTRL_SERVER_VOICE_ISOLATION_GPU` |
| `precision` | `VOXCTRL_SERVER_VOICE_ISOLATION_PRECISION` |
| `threads` | `VOXCTRL_SERVER_VOICE_ISOLATION_THREADS` |
| `live` | `VOXCTRL_SERVER_VOICE_ISOLATION_LIVE` |

Each live-text pass isolates the whole recording so far, which on a CPU keeps
the server busy for as long as someone talks and slows their dictation down.
So by default (`live = "auto"`) live text is isolated only when the model runs
on a GPU. On a CPU, live text shows everything heard, and the final transcript
is isolated. A dictation that arrives while a live pass is isolating stops
that pass, so a dictation never waits behind live text.

Only the keys you change are written to `server.toml`, so `--voice-isolation
on` leaves a one-line section. A file written by 0.9.25's `--voice-isolation
on` also has `threads = 1` and `live = true`. Delete those two lines to get
the faster defaults.

**Speed on a CPU.** Isolation uses up to 4 cores and runs before the speech
model, not beside it. Each request's isolation time is logged:

```
Voice isolation of 37.4s of audio (dictation) took 7898 ms
```

That is on a 2-core machine; with 4 cores it takes about half as long. A GPU
build is much faster still.

A server built without the `voice-isolation` feature (it is on by default)
refuses to start with `enabled = true` and says why.

## Server API

All three routes need the API key and an `X-VoxCtrl-Client` header (16 to 64
hex digits): the same client id as [uploaded voices](./server.md#your-own-voices-on-the-server).

| Route | Does | Answers |
| --- | --- | --- |
| `GET /v1/voice-sample` | Status for this client | `{"available": bool, "enrolled": bool, "seconds": number}` |
| `PUT /v1/voice-sample` | Store or replace the sample: multipart, part `audio`, a WAV of 3 to 30 seconds | `{"enrolled": true, "seconds": 9.8}`; 400 with the reason for a clip that is not WAV, too short, too long or silent |
| `DELETE /v1/voice-sample` | Forget the sample | `{"deleted": bool}` |

With isolation off, `PUT` and `DELETE` answer 501 with how to enable it, and
`GET` answers `{"available": false, …}`. A transcription request is isolated
when it carries the `X-VoxCtrl-Client` header of a client that has a sample.

Enrolling a client from the command line, for testing:

```bash
curl -X PUT -H "Authorization: Bearer $KEY" -H "X-VoxCtrl-Client: 0123456789abcdef0123456789abcdef" \
     -F audio=@me.wav https://server:8787/v1/voice-sample
```

## Limitations

- **English.** The model was trained on English speech. Other languages are
  likely to work less well; this has not been measured.
- **One voice per client.** A client isolates the one voice it enrolled.
  Two people dictating from the same computer need separate user accounts
  (the client id is per computer and user).
- **A little cost on clean audio.** On recordings with no other voices,
  isolation can slightly raise the word error rate. If you always dictate
  alone, leave it off.
- **Very similar voices** are harder to separate than different ones.
- The tiny `voxctrl-isolate` example (`cargo run --release -p voxctrl-isolate
  --example isolate -- <model dir> <sample.wav> <recording.wav> <out.wav>`)
  runs isolation on files, which is the quickest way to hear what it does.

## The model and its licenses

VoxCtrl's MIT license is unaffected: the model is downloaded at runtime from a
pinned revision and checked against pinned SHA-256 hashes, never committed or
bundled.

| Part | License |
| --- | --- |
| [VoxLock](https://github.com/arbazsiddiqui/voxlock) by Arbaz Siddiqui: model weights ([Hugging Face](https://huggingface.co/arbazsiddiqui/voxlock), revision `2413b292`) and the reference code VoxCtrl's framing is ported from | Apache-2.0 |
| REAL-TSE `tfmap_context_causal_100` baseline (Ke Zhang, [REAL-TSE / WeSep](https://github.com/REAL-TSE/wesep-real-tse)), which VoxLock is fine-tuned from | Apache-2.0 |
| [WeSpeaker](https://github.com/wenet-e2e/wespeaker) ECAPA-TDNN512 speaker encoder, inside the enrollment graph | Apache-2.0; trained on VoxCeleb (CC BY 4.0) |
| Training data: LibriSpeech, AMI Meeting Corpus | CC BY 4.0 |

VoxLock's NOTICE: *VoxLock, Copyright 2026 Arbaz Siddiqui. The VoxLock model
weights are fine-tuned from the REAL-TSE tfmap_context_causal_100 baseline
checkpoint, trained by Ke Zhang and released through the REAL-TSE WeSep
project. Ke Zhang has confirmed that the inference code he wrote and the
parameters he trained are available under Apache-2.0.*

Paper: Siddiqui, *VoxLock: Target-Speaker Extraction for Voice Agents Without
an Enrollment Step*, 2026, [arXiv:2610.40727](https://arxiv.org/abs/2610.40727).
