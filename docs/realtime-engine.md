# Realtime Speech Engine (design)

**Status:** implemented on branch `feat/realtime-engine` (1.1.0), not yet
released or tried against a real `llama-server`. The user-facing guide is
[Speech Recognition → Realtime protocol](./speech-recognition.md#realtime-protocol-llamacpp).

This adds a second way for the [Remote Speech Engine](./speech-recognition.md#remote-speech-engine-bring-your-own-voice-engine)
to talk to a server: instead of uploading each dictation over HTTP to
`/v1/audio/transcriptions`, VoxCtrl streams the microphone over a WebSocket to
an OpenAI Realtime-style `/v1/realtime` endpoint and receives the transcript
while the user is still speaking.

The first server it targets is llama.cpp's `llama-server`, which added
`/v1/realtime` in December 2026 (`tools/server/server-realtime.cpp`, and the
`ws_realtime` handler in `tools/server/server-context.cpp`). Anything else that
speaks the same subset of the OpenAI Realtime transcription API should work too.

- [Why](#why)
- [What llama-server offers](#what-llama-server-offers)
- [Which models](#which-models)
- [The protocol as VoxCtrl uses it](#the-protocol-as-voxctrl-uses-it)
- [Design](#design)
- [Testing](#testing)
- [Out of scope for the first version](#out-of-scope-for-the-first-version)
- [Open questions](#open-questions)

---

## Why

- **One model, many apps.** People who already run `llama-server` for a local
  LLM can point VoxCtrl at the same server and load a speech model there.
- **True streaming.** Models with a streaming audio encoder (Voxtral Realtime,
  the LFM3-Audio live ASR checkpoints) write the text *while they listen*. The
  final transcript is ready almost as soon as the user stops, and live text
  comes straight from the model instead of from repeated re-transcription
  passes, so it costs the server nothing extra.
- **A user asked for it** (Discord, after the 1.0 announcement), in order to run
  an omni model through llama.cpp.

## What llama-server offers

`llama-server` routes `GET /v1/realtime` (WebSocket) to one of two handlers,
depending on the loaded model (`ws_realtime` in `server-context.cpp`):

| Loaded model | Handler | What a client gets |
|---|---|---|
| Streaming audio encoder **without** chat (Voxtral Realtime), or an `asr`-template model with the session opened as `?intent=transcription` | **Live transcription** | `conversation.item.input_audio_transcription.delta` events while audio arrives; `.completed` per item |
| Streaming audio encoder **with** chat (LFM3-Audio, LFM3-Omni, Gemma 4 audio…), session not opened with `intent=transcription` | **Realtime conversation**. With `session.type = "transcription"` it transcribes each *committed* buffer on its own | `.completed` (and `.delta`) only after each `input_audio_buffer.commit` |
| Full-duplex model (Hibiki / Moshi) | Conversation handler, duplex mode | Not useful for dictation: commits and transcription sessions are rejected |
| No streaming audio encoder | — | An `error` event "The current model does not support realtime transcription.", then the socket closes |

Facts that shape the client:

- Audio is **PCM16 mono, base64**, in `input_audio_buffer.append`. The default
  rate is the model's, but `session.update` with `audio.input.format.rate`
  (8000–192000) makes the server resample. VoxCtrl sends 16 kHz.
- The live handler sends `session.created` only once its slot is ready, and
  then ignores everything in `session.update` except the input rate.
- `input_audio_buffer.commit` with `"final": true` **ends the input** in the
  live handler: the last item is completed when the stream drains, then the
  server closes the socket. The conversation handler ignores `final`: a commit
  there transcribes the buffer and the socket stays open.
- In the live handler, words still held back by the model's delay at a commit
  are attributed to the *next* item, so the transcript is the items joined in
  order.
- Authentication: the same `--api-key` check as the HTTP routes,
  `Authorization: Bearer <key>` (or `X-Api-Key`) on the upgrade request.
- Behind `llama-server`'s model router, the `model` query parameter picks the
  model (`/v1/realtime?model=…`).
- `llama-server` also serves `POST /v1/audio/transcriptions` for **any** model
  with audio input. That is the existing HTTP mode's endpoint, so models without
  a streaming encoder still work with VoxCtrl over plain HTTP.

## Which models

Streaming encoders recognised by llama.cpp (`mtmd_support_audio_stream` in
`tools/mtmd/mtmd.cpp`): Voxtral Realtime, LFM3-Audio / LFM3-Omni, Gemma 4 audio,
Higgs Audio, VibeVoice ASR, Moshi (Hibiki). Only these work on `/v1/realtime`.

**Qwen3-Omni** (the model the request was about; there is no "Qwen4-Omni") has
audio input in llama.cpp but no streaming encoder, so `/v1/realtime` refuses
it. It should work today with VoxCtrl's existing HTTP mode against
`llama-server`'s `/v1/audio/transcriptions`. Not yet tried on real hardware.

## The protocol as VoxCtrl uses it

One WebSocket per dictation, opened when recording starts.

```
connect  ws(s)://HOST/v1/realtime?intent=transcription[&model=MODEL]
         Authorization: Bearer KEY            (if a key is set)

→ session.update  {"session": {"type": "transcription",
                     "audio": {"input": {"format": {"type": "audio/pcm", "rate": 16000},
                               "transcription": {"language": LANG, "prompt": PROMPT}}}}}
→ input_audio_buffer.append {"audio": BASE64_PCM16}      (each recorded chunk)
   ...
← conversation.item.input_audio_transcription.delta      {"item_id", "delta"}
← conversation.item.input_audio_transcription.completed  {"item_id", "transcript"}
   ...
→ input_audio_buffer.commit {"final": true}              (key released)
← input_audio_buffer.committed {"item_id"}               (conversation handler only)
← ...completed for the remaining item(s)
← socket closed by the server                           (live handler)
```

- `session.update` is sent first, before any audio. The live handler accepts
  it whenever it arrives. The conversation handler must have it before the
  first audio, or the session stays a `realtime` conversation.
- Audio chunks may be sent before `session.created` arrives: the server reads
  them in order.
- **When the dictation is done:** after the final commit, the transcript is
  complete when either the server closes the socket (live handler), or a
  `.completed` arrives for the `item_id` of the `input_audio_buffer.committed`
  that answered the final commit (conversation handler). The client then
  closes the socket itself.
- An `error` with code `input_audio_buffer_commit_empty` after the final commit
  means there was nothing left to transcribe: done.
- Any other `error` event, a refused upgrade (401, 404) or a dropped socket
  before the transcript is complete is a **failure** of the dictation (see
  below).

## Design

### Configuration

A new key in `engine.remote_openai`, so endpoint, key, model, language,
timeout, fallback and TLS pinning are all shared with the HTTP mode:

| Key | Type | Default | Meaning |
|---|---|---|---|
| `protocol` | string | `"http"` | `"http"`: upload to `/v1/audio/transcriptions` (today's behaviour). `"realtime"`: stream to `/v1/realtime` over a WebSocket |

`model` is sent as the `model` query parameter only when it is not empty and not
a placeholder, so a single-model `llama-server` ignores it and a router uses
it. The WebSocket URL is derived from `endpoint`: `http` → `ws`, `https` →
`wss`, path normalised to `…/v1/realtime` the same way the HTTP URLs are.

A paired VoxCtrl server does not speak `/v1/realtime`, so Settings offers the
realtime protocol only when the endpoint is not a paired VoxCtrl server.

### Where the code goes

- `crates/voxctrl-inference/src/remote_realtime.rs`: `RealtimeSession`, with
  the same shape as `RemoteStreamingSession` (`start`, `send_chunk`, `finish`),
  plus a callback for live text. It owns the socket, the event parsing and the
  end-of-dictation rule above. Pure helpers (URL building, event encoding and
  parsing, the transcript assembler) are unit-tested on their own.
- `crates/voxctrl-config`: the `protocol` field (`RemoteProtocol` enum).
- `src-tauri/src/pipeline.rs`: when the backend is remote and `protocol` is
  `realtime`, the audio coordinator starts a `RealtimeSession` instead of a
  `RemoteStreamingSession`. Both sit behind one small enum so the rest of the
  coordinator is unchanged. `process_remote_transcription` handles the result
  exactly as it does today (noise gate, post-processing, routing, fallback).
- WebSocket client: `tokio-tungstenite`. For a paired server's pinned
  certificate it uses `voxctrl_pairing::client_tls`, the same verifier the HTTP
  client uses.

### Live text

With the realtime protocol, live text comes from the server's events instead
of from interim passes:

- `committed` = the `.completed` transcripts so far, joined in order.
- `tentative` = the `.delta` text of the item still open.
- Each event emits a `live-transcript` update to the overlay, through the same
  `emit_live_transcript` the passes use, so overlays need no change.
- Interim passes for live text are **not** scheduled while a realtime session
  is running: they would send the same audio to the server a second time.
- With the conversation handler, no text arrives until the key is released, so
  the overlay shows no words during the dictation and then the final text, like
  a model too slow for live text. A later version can commit at pauses to get
  live text there too (see [Out of scope](#out-of-scope-for-the-first-version)).

Early command detection ("Hey Vox…" while still talking) also runs on interim
passes. The first version turns it off for the realtime protocol. Commands
spoken in the dictation still run when it ends, as they do with any engine
when early detection is off.

### Failure and fallback

The whole recording is kept in memory, as in the HTTP mode, so nothing said is
lost when the stream fails:

1. **The model can't do realtime** (the "does not support realtime
   transcription" error, or an upgrade answered 404 by an older server): the
   recording is uploaded once to the same server's `/v1/audio/transcriptions`.
   The log says why, so the user can switch the protocol back to HTTP.
2. **Anything else** (no connection, rejected key, socket dropped, no answer
   within `timeout_secs` of the key being released): `finish` returns an
   error and `process_remote_transcription` does what it does today: the
   fallback engine transcribes the recording, or the dictation fails with the
   usual notification. The server is marked offline with the reason.

A connect failure is noticed when recording starts. It does not end the
recording: audio keeps being buffered, and the error is reported when the key
is released.

### Connection test

**Test Connection** with the realtime protocol opens a socket, sends
`session.update`, one second of the bundled test audio and the final commit,
and passes if the session completes without an `error` event. It reports the
handler's own error message on failure ("The current model does not support
realtime transcription." is shown as it is, with the hint to use HTTP).
Model discovery still uses `/v1/models`.

### Voice isolation

The app does not isolate audio it streams over `/v1/realtime`. That is the same
as an HTTP upload to a server that is not a VoxCtrl server.

### Settings

**Settings → Engine → Remote Speech Engine** gets a **Protocol** choice:

- **Upload (HTTP)**: works with any OpenAI-compatible server, including VoxCtrl's.
- **Realtime (WebSocket)**: streams to `/v1/realtime`. For `llama-server` with a
  streaming speech model.

Changing it re-runs the reachability check, like any other change to the remote
settings.

## Testing

- **Unit:** URL derivation (http/https/`/v1`/full path, `model` query), event
  encoding, event parsing, the transcript assembler (deltas, completed items,
  held-back words landing in the next item), and the end-of-dictation rule for
  both handlers.
- **Against a fake server:** a small WebSocket server in the test module that
  plays the live handler (deltas, completed on final commit, then close), the
  conversation handler (committed + completed, socket stays open), the "does not
  support" error with the HTTP fallback, a dropped socket, and a rejected key.
- **By hand:** `llama-server` with Voxtral Realtime (live handler) and with
  LFM3-Audio without `intent` support (conversation handler), on CPU and GPU.

## Out of scope for the first version

- **Live text for the conversation handler:** commit at pauses (the live-text
  code already finds them) so each piece is transcribed as it finishes.
- **Early command detection** from the realtime deltas.
- **`/v1/realtime` on `voxctrl-server`**, so VoxCtrl clients (and VoxCtrl Keys)
  get server-side streaming too. The server's engines would need a streaming
  decoder first.
- Server VAD (`turn_detection`), audio responses, and any conversation use of
  the endpoint.

## Open questions

- Is `?intent=transcription` harmless on servers that are not `llama-server`?
  OpenAI's own realtime API takes it on the connection URL, so it should be.
- Should a single WebSocket stay open between dictations to save the connect
  time? Not in the first version: `llama-server` holds a slot for each open
  session, and an idle socket would keep that slot from other clients.
