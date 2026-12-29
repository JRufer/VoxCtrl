# Clients Outside This Repository

The VoxCtrl server is used by the VoxCtrl app in this repository, and also by
clients that live elsewhere and are released on their own schedule. This page
is for whoever changes the server: it says which clients exist, exactly what
each one relies on, and what to check before changing it.

The app in this repository is covered by `client_contract_tests.rs`, which
runs its real client code against the server on every build. A client in
another repository gets no such protection: nothing here fails to compile when
its contract is broken. **This page is that protection.**

**Contents**

1. [Known clients](#known-clients)
2. [What clients rely on](#what-clients-rely-on)
3. [Before you change the server](#before-you-change-the-server)
4. [Safe changes and breaking changes](#safe-changes-and-breaking-changes)
5. [Client contract revisions](#client-contract-revisions)
6. [When a client changes](#when-a-client-changes)
7. [Adding a client to this page](#adding-a-client-to-this-page)

---

## Known clients

| Client | Repository | What it is | Uses |
|---|---|---|---|
| **VoxCtrl Keys** | [JRufer/voxctrl-keys](https://github.com/JRufer/voxctrl-keys) | A voice keyboard for Android: a thin client that records on the phone and has the server transcribe. Usually reaches the server over Tailscale | Speech recognition; pairing codes; certificate pinning; voice isolation; from Keys 0.5.0, agent conversations and speech for their replies; from Keys 0.11.0, uploaded voices and picking the reply voice |

Its side of the contract is written down in its own repository:
[`docs/protocol.md`](https://github.com/JRufer/voxctrl-keys/blob/main/docs/protocol.md)
(every request it makes) and
[`docs/sync-with-voxctrl.md`](https://github.com/JRufer/voxctrl-keys/blob/main/docs/sync-with-voxctrl.md)
(the same checklist as this page, from the other side).

## What clients rely on

Each row is something a released client depends on. The "Defined in" column
is where to look in this repository; a change to one of those files is the
trigger for the checklist below.

| # | What | Defined in | Relied on by |
|---|---|---|---|
| 1 | `GET /health` needs no key and answers a JSON object. `version` and `model` are strings; `cleanup` and `tts` are booleans. From 0.9.19 also `contract` (this page's revision, a number) and `min_client` (the oldest VoxCtrl app the server works with, a string); a server without them speaks revision 1 | `crates/voxctrl-server/src/http.rs` (`health`, `CONTRACT_REVISION`, `MIN_CLIENT_VERSION`) | VoxCtrl Keys (status, version check); the VoxCtrl app (`remote_openai::compatibility`) |
| 2 | `GET /v1/models` with `Authorization: Bearer <key>` answers 200 when the key is accepted and 401 when it is not; `data[0].id` names the model | `http.rs` (`models`, `require_key`) | VoxCtrl Keys (proving the key) |
| 3 | `POST /v1/audio/transcriptions` accepts `multipart/form-data` with a `Content-Length`, a `file` part holding a WAV file, and optional `response_format=json`, `prompt` and `language`; answers 200 with a JSON object whose `text` is a string. It also accepts the same request with chunked transfer while the recording is made, the WAV's RIFF and data sizes saying `0xFFFFFFFF`; from 1.0.43 a dictation streamed so is isolated as it arrives ([Voice isolation](./voice-isolation.md)) | `http.rs` (`transcriptions`, `IsolatingUpload`) | VoxCtrl Keys (every dictation, and live text; from Keys 0.33.0 a dictation for the server is streamed, sent whole if the server answers 400, 411, 415, 501 or 505 or the stream breaks); the VoxCtrl app (`remote_openai`, streamed upload) |
| 4 | WAV input as 16 kHz, mono, 16-bit PCM is accepted | `crates/voxctrl-server/src/audio.rs` | VoxCtrl Keys |
| 5 | Errors use the envelope `{"error": {"message", "type"}}`, and `message` is written to be shown to a person as is. A refused key is 401 | `http.rs` (`ApiError`) | VoxCtrl Keys (shows `message` unchanged) |
| 6 | A pairing code is `vxpair_` followed by unpadded URL-safe base64 of JSON with `h` (optional host), `p` (port), `k` (optional API key) and `f` (optional fingerprint, 64 hex digits, present exactly when the server encrypts). Unknown keys are ignored by clients | `crates/voxctrl-pairing/src/lib.rs` (`PairingCode`) | VoxCtrl Keys |
| 7 | The fingerprint is the SHA-256 of the server certificate's DER bytes. A paired client accepts that one certificate, does not check the name in it, and never falls back to `http://` | `voxctrl-pairing` (`fingerprint`, `PinnedCertificate`, `pin_for`); `crates/voxctrl-server/src/tls.rs` | VoxCtrl Keys |
| 8 | A bare host typed by a user means `http://<host>:8787/v1`; the default port is 8787 | `src/lib/Settings/server-setup.ts` (`normalizeServerAddress`); `crates/voxctrl-inference/src/remote_openai.rs` (`normalize_*_url`) | VoxCtrl Keys (completes addresses the same way) |
| 9 | Live text is done by sending the recording so far to `/v1/audio/transcriptions` repeatedly, one request at a time. There is no separate live endpoint. From 1.0.20 the server may transcribe a live clip (`X-VoxCtrl-Purpose: live`) only from its last pause on and answer with the text it kept for the earlier part in front: same answer, whole text, which holds only while each clip begins with the exact samples of the one before | [Live text and server load](./server.md#live-text-and-server-load) | VoxCtrl Keys |
| 10 | Each copy of the model (`[capacity] transcription_workers`, default 1) handles one transcription at a time. A request without `X-VoxCtrl-Purpose: live` is a dictation and is queued; from 0.9.20 at most 8 per copy wait, and past that the answer is `503` with `Retry-After` in the usual error envelope. A request with the header (a live-text clip) runs only when a copy is idle and nothing is waiting, else gets `503` at once. From 1.0.12 `Retry-After` is an estimate in whole seconds (it was always 1), one key or client may have at most `max_waiting_per_key` (default 4) waiting, past which the answer is `429` with `"type": "rate_limited"` and `Retry-After` (treat it like `503`), and a dictation that waited `max_wait_secs` (default 30) gets `503`. `POST /v1/audio/speech` queues the same way | `crates/voxctrl-server/src/queue.rs` (`Pool`); `engine.rs` (`MAX_WAITING_DICTATIONS`); `http.rs` (`purpose`, `queue_key`) | VoxCtrl Keys (marks its live clips from 0.1.2, treats `503` on one as skipped and on a dictation as "Server busy" with Retry); the VoxCtrl app (marks its live passes) |
| 11 | `GET /v1/agent` answers `{"available": bool, "name": string}`; a server with no agent answers `{"available": false}`, and a 404 (a server before agent conversations) is read as the same. `name` is the agent's name, which clients make the wake phrase ("Hey <name>"); from 1.0.21 a server with none set answers `"Vox"` (it was `"Hermes"`) | `http.rs` (`agent_status`) | VoxCtrl Keys 0.5.0 (asked after each successful check of the server) |
| 12 | `POST /v1/agent/turns` takes `{"input", "new_conversation", "source"}` and answers `text/event-stream`. Each event's `data:` line is one JSON object with a `type` of `started` (`run_id`, `new_conversation`), `tool` (`tool`, `preview`), `delta` (`text`), `approval` (`request_id`, `generation`, `command`, `description`) or `done` (`status`, `text`, optional `error`). `done` is last, exactly once. A comment line arrives at least every 10 seconds. Clients skip a `type` they do not know, so adding one is safe; removing or renaming one, or a field above, is breaking | `http.rs` (`agent_turn`); `crates/voxctrl-agent/src/lib.rs` (`TurnEvent`) | VoxCtrl Keys 0.5.0 (35 s read timeout: three missed keep-alives); the VoxCtrl app (`RemoteAgent`) |
| 13 | `POST /v1/agent/turns/{run}/stop` (body `{}`), `POST /v1/agent/turns/{run}/approval` (`{"approve", "request_id"?, "generation"?}`) and `DELETE /v1/agent/conversation` answer 200 | `http.rs` (`agent_stop`, `agent_approval`, `agent_end_conversation`) | VoxCtrl Keys 0.5.0; the VoxCtrl app |
| 14 | `POST /v1/audio/speech` with `{"input", "response_format": "wav"}` and no engine or voice answers 200 with a WAV in 16-bit PCM, mono or stereo | `http.rs` (`speech`); `crates/voxctrl-server/src/speech.rs` | VoxCtrl Keys 0.5.0 (it plays nothing else: a float or 24-bit WAV would be silence on the phone) |
| 15 | `source` on a turn is one of `desktop`, `keys`, `assistant`; `GET /v1/agent/history` hands a client the turns other clients ran | `crates/voxctrl-server/src/agent_log.rs` | VoxCtrl Keys 0.5.0 sends `keys` and `assistant`; the VoxCtrl app reads the history |
| 17 | `POST /v1/agent/turns` also takes `"deliver"` (`speak`, `type` or `rewrite`) and, for `rewrite`, `"field": {"text", "target"?}`; an unknown `deliver` or a `rewrite` without text is `400`. `GET /v1/agent` lists the values in `deliver`. A server before 1.0.3 ignores both and has no `deliver` in `/v1/agent` | `http.rs` (`agent_turn`, `deliver_of`, `agent_status`); `crates/voxctrl-agent/src/lib.rs` (`Deliver`) | VoxCtrl Keys 0.7.0 (sends `type` and `rewrite` only when listed); the VoxCtrl app (`RemoteAgent::start_turn_for`, `type`) |
| 18 | `POST /v1/agent/turns` also takes `"field_access"` (a list of `type`, `rewrite`, from 1.0.32 `copy` and from 1.0.73 `selection`): on a spoken turn the agent is told what the device can do with its text field and clipboard, and may start its reply with `[[type]]` or `[[copy]]`, or answer `[[rewrite]]` / `[[rewrite last]]`. `GET /v1/agent` lists the values in `field_access`. A spoken or `type` turn may carry `"field": {"text", "cursor"?, "selection"?}` (`selection` from 1.0.73: the selected part, which `[[rewrite]]` then means), shown to the agent as context. A server before 1.0.4 ignores both, and one before 1.0.32 ignores `copy` (the agent is then not told about the clipboard) | `http.rs` (`TurnBody.field_access`); `crates/voxctrl-agent/src/lib.rs` (`FieldAccess`, `marker_state`, `marked`) | VoxCtrl Keys 0.7.1 (`type`, and `rewrite` where the field can be read); the VoxCtrl app (`type`, `copy` from 1.0.32, `selection` from 1.0.73). VoxCtrl Keys 0.52.0 sends `field.selection` |
| 19 | `POST /v1/agent/turns` also takes `"local_targets"` (`[{"name", "description"}]`), passed on only to a `voxagent` agent. Turns may then carry `local_action` (`request_id`, `target`, `text`, after an `approval` with the same `request_id`) and `usage` (`remaining`) events; `POST /v1/agent/turns/{run}/tool_result` (`{"request_id", "ok", "output"}`) and `GET /v1/agent/usage` are new. `GET /v1/agent` has `local_actions` and `usage` booleans. A server before 1.0.9 ignores the field, sends neither event and answers 404 to both routes | `http.rs` (`agent_turn`, `agent_tool_result`, `agent_usage`); `crates/voxctrl-agent/src/hosted.rs` | The VoxCtrl app (`RemoteAgent::start_turn_offering`, `send_tool_result`, `usage`) |
| 21 | `GET /v1/agent/soul` answers the soul.md of the server's hosted agent, `{"soul", "default", "updated_at", "max_chars"}` (`soul` is the agent's default text when `default` is true); `PUT /v1/agent/soul` with `{"soul"}` replaces it and answers the same shape, blank text going back to the default. The agent reads it on every turn. A Hermes agent has none (`502`); a per-user key is refused (`403`, as on the other agent routes); a server before 1.0.23 answers 404 | `http.rs` (`agent_soul`, `save_agent_soul`); `crates/voxctrl-agent/src/hosted.rs` (`Soul`) | VoxCtrl Keys 0.19.0 (Settings → AI agent → soul.md, with the server's agent); the VoxCtrl app (`RemoteAgent::soul`, `save_soul`) |
| 22 | `POST /v1/agent/turns` also takes `"time_zone"` (IANA name) and `"utc_offset_minutes"` (minutes east of UTC now), the client's time zone; the agent is told the time there (a `voxagent` agent as the same two fields, Hermes in its instructions). Out of range or odd values are dropped. A server before 1.0.25 ignores them and the agent is given no time zone | `http.rs` (`TurnBody`, `agent_turn`); `crates/voxctrl-agent/src/clock.rs` | The VoxCtrl app (`RemoteAgent::run_turn`, 1.0.25); VoxCtrl Keys 0.20.0 |
| 23 | `GET /v1/agent/reminders` answers `{"name", "reminders": [{"id", "title", "due_at", "timer"}]}`: the hosted agent's open tasks with a due time, still to come or at most 15 minutes late, soonest first. A Hermes agent gives `502`, and a server before 1.0.26 gives `404` | `http.rs` (`agent_reminders`); `crates/voxctrl-agent/src/reminders.rs` | The VoxCtrl app (`RemoteAgent::reminders`, 1.0.26); VoxCtrl Keys 0.21.0 |
| 16 | `POST /v1/audio/speech` with `"agent_voice": true` speaks in the voice shared with `PUT /v1/agent/voice`, or the server's default when none is; a server before 1.0.2 ignores the field and uses its default. With a per-user key, the key's own voice (1.0.16; before, always the default) | `http.rs` (`speech`, `shared_agent_voice`, `agent_voice_of`, `share_agent_voice`); `keys.rs` (`agent_voice`) | VoxCtrl Keys 0.5.4 (every agent reply); the VoxCtrl app shares its server engine and voice |
| 20 | The reply voice from a client: `GET /v1/audio/speech` lists `engines` (`id`, `name`, `voices`, `custom_voices`) and `custom_voices`; `GET /v1/voices` answers `{"voices": [{name, fingerprint}]}`; `PUT /v1/voices/{name}` takes multipart `audio` (a WAV), `transcript`, `fingerprint` (the name may hold spaces, sent as `%20`); `DELETE /v1/voices/{name}`; `GET`/`PUT`/`DELETE /v1/agent/voice` answer `{"shared", "engine", "voice"}`, and from 1.0.16 work with a per-user key (before: `403` on `PUT`/`DELETE`) | `http.rs` (`speech_status`, `list_voices`, `put_voice`, `delete_voice`, `agent_voice_status`, `share_agent_voice`, `unshare_agent_voice`, `user_route`); `speech.rs` (`EngineOffer`) | VoxCtrl Keys 0.11.0 (Settings → Reply voice); the VoxCtrl app |
| 24 | `GET /v1/agent/skills` answers `{"skills": [{"id", "name", "description", "enabled", "version", "gallery_slug"?, "updated_at"?}], "limit"}`, the skills taught to the server's hosted agent (`limit` null when the plan has none); `GET /v1/agent/skills/{id}` answers `{"skill", "skill_md"}`; `POST /v1/agent/skills` with `{"skill_md"}` and `PUT /v1/agent/skills/{id}` with `{"skill_md", "expected_version"?}` save one and answer it; from 1.0.30 `DELETE /v1/agent/skills/{id}` deletes one (`204`, also when already gone; 404 or 405 from an older server). The agent's refusals (invalid, name taken, plan limit, changed since loaded) are `502` with its words. A Hermes agent has none (`502`); a per-user key is refused (`403`); a server before 1.0.28 answers 404 | `http.rs` (`agent_skills`, `agent_skill`, `create_agent_skill`, `save_agent_skill`, `delete_agent_skill`); `crates/voxctrl-agent/src/hosted.rs` (`SkillList`, `SkillText`, `skill_body`) | VoxCtrl Keys (Settings → AI agent → Skills, with the server's agent); the VoxCtrl app (`RemoteAgent::skills`, `skill`, `save_skill`, `delete_skill`) |
| 25 | `POST /v1/agent/export` answers the server's hosted agent's export (`voxagent-export-v2`: `soul`, `memories`, `tasks`, `skills` with `skill_md`, `settings`, `conversations`); `POST /v1/agent/import` takes an export (without `conversations`; at most 1 MB reaches the agent) and answers `{"imported": {"soul", "settings", "memory", "memories", "tasks", "skills_added", "skills_updated"}, "skipped": [...]}`; not an export is `400`. A Hermes agent has none (`502`); a per-user key is refused (`403`); a server before 1.0.37 answers 404 | `http.rs` (`agent_export`, `agent_import`); `crates/voxctrl-agent/src/hosted.rs` (`ImportReport`, `import_body`) | VoxCtrl Keys (Settings → AI agent → Back up your agent, with the server's agent); the VoxCtrl app (`RemoteAgent::export_all`, `import_all`) |
| 26 | `GET /v1/agent/memory` answers the memory file of the server's hosted agent, `{"memory", "updated_at", "max_chars"}` (`memory` is Markdown, empty when nothing is saved; `updated_at` null until first saved); `PUT /v1/agent/memory` with `{"memory"}` replaces it and answers the same shape, blank text emptying it. The agent reads all of it on every turn. A Hermes agent has none (`502`); a per-user key is refused (`403`); a server before 1.0.38 answers 404 | `http.rs` (`agent_memory`, `save_agent_memory`); `crates/voxctrl-agent/src/hosted.rs` (`MemoryFile`, `memory_body`) | VoxCtrl Keys (Settings → AI agent → Memory, with the server's agent); the VoxCtrl app (`RemoteAgent::memory`, `save_memory`) |

The words that make a dictation an agent command (the wake phrase, "Hey
Carl"), which requests put the agent's words in the text field ("type that"),
the recognition prompt's opening, the sentence that tells the agent its
name and when a lone "send" ends a hands-free part are one crate,
`crates/voxctrl-commands`, with the hands-free audio rules in
`crates/voxctrl-segments`, both of which VoxCtrl Keys builds
for Android from a pinned commit of this repository
([Voice commands](./voice-commands.md)). What is spoken of a reply still
exists twice: `crates/voxctrl-agent/src/speech.rs` here and `Speakable.kt` in
VoxCtrl Keys, with the same test cases; so do the reply markers
(`marker_state` and `marked` in `voxctrl-agent`, `FieldMarker.kt` in Keys).
`[[copy]]` is only in `voxctrl-agent`: Keys does not send `copy`, so its agent
is never told to use it.
Rewrites of the field are recognised only where the field can be read
(VoxCtrl Keys).

VoxCtrl Keys does **not** use `/v1/cleanup`, `/v1/chat/completions` or
`/v1/agent/history`. It sends `X-VoxCtrl-Client` on transcriptions only while
its voice isolation is on, on every agent request, and on the voice calls of
row 20.
The VoxCtrl app sends `X-VoxCtrl-Client` on every transcription from 0.9.25,
except the parts of a [recording for notes](recording-notes.md) (1.0.63).
It reads `contract` from `/health` (from Keys 0.1.2) but not `min_client`,
which is about the desktop app.
Those can change without affecting it.

**Per-user keys (1.0.11)** add no new client behaviour. A per-user key
(`vxu_…`) is sent as `Authorization: Bearer`, like the server's own key, and
goes into the pairing code's `k` unchanged. A client using one should expect:
`401` for a revoked key and `403` for a suspended one (row 5); `429` with
`"type": "usage_limit"` on a transcription or speech request past the key's
monthly limit, whose `message` says when it resets; `{"available": false}`
from `GET /v1/agent` and `GET /v1/chat/completions`, as from a server without
them; and `403` on the other agent routes. `GET /v1/usage` is new and
optional. From 1.0.16 a per-user key may also set its own reply voice (row 20),
and `POST /admin/v1/keys/{id}/rotate` gives a key a new secret while keeping
everything filed under it, so a client handed the new secret finds its voices
where they were. The admin API that makes the keys (`/admin/v1/keys`, see
[Per-user keys](./server.md#per-user-keys)) is for dashboards, not clients.

## Before you change the server

If a pull request touches a file in the "Defined in" column:

1. **Find the rows it touches** in the table above.
2. **Decide whether a released client would notice.** The lists in the next
   section cover the common cases. When in doubt, read the client's
   `docs/protocol.md`: it states what the client sends and what it reads, field
   by field.
3. **If no client would notice**, carry on. If the change adds something
   clients could use (a new field, a new endpoint), nothing more is needed
   here.
4. **If a client would notice:**
   - Prefer a compatible form of the change: accept the old request as well as
     the new one, keep the old field alongside the new one.
   - If it cannot be made compatible, open the matching change in the client's
     repository first, and release the client **before or together with** the
     server. A user must never be left with a server their keyboard cannot use.
   - Raise the [client contract revision](#client-contract-revisions) here and
     in the client, and add a row to the revision table.
   - Say so in the release notes: which clients need updating, and to which
     version.
5. **Update this page** if the change alters any row of the table, including
   its "Defined in" column when code moves.

## Safe changes and breaking changes

**Safe.** No released client notices these:

- A new endpoint.
- A new field in `/health`, in a transcription answer, or in the error object.
- A new key in the pairing code's JSON.
- A new optional request field on `/v1/audio/transcriptions`.
- Accepting more audio formats, larger uploads, or chunked uploads as well.
- New engines, models and server settings.
- Anything about cleanup, AI processing, text-to-speech or voices.

**Breaking.** Each of these stops a released VoxCtrl Keys from working:

- Renaming or removing `text` in the transcription answer, or answering in a
  form other than JSON when `response_format=json` is sent.
- Requiring a request field it does not send. It sends `file`,
  `response_format`, and optionally `prompt` and `language`.
- Refusing 16 kHz mono 16-bit PCM WAV, or an upload with a `Content-Length`.
- Changing the `Authorization: Bearer` scheme, or requiring another header
  (such as `X-VoxCtrl-Client`) on `/health`, `/v1/models` or
  `/v1/audio/transcriptions`.
- Moving any of those three paths.
- Answering a refused key with a status other than 401 or 403.
- Changing the pairing code's prefix or encoding, or the meaning of `h`, `p`,
  `k` or `f`.
- Changing what the fingerprint is computed over, or presenting a certificate
  other than the one whose fingerprint the pairing code carries.
- Turning `/health` into an endpoint that needs a key is **not** breaking for
  VoxCtrl Keys, which treats a failed `/health` as "no details" and goes on to
  `/v1/models`, but it would lose its version check.

## Client contract revisions

A revision names one version of rows 1 to 7 above. A client records the
revision it was written against (VoxCtrl Keys shows it on its settings screen)
so that a bug report says which contract a build speaks.

The server reports its revision as `contract` in `/health`
(`CONTRACT_REVISION` in `http.rs`). A client that finds a higher revision than
it was written for should tell its user to update it, rather than fail in some
stranger way; the VoxCtrl app does (`CLIENT_CONTRACT` in
`crates/voxctrl-inference/src/remote_openai.rs`). Raising the revision means
raising `CONTRACT_REVISION`, and `MIN_CLIENT_VERSION` beside it if older
VoxCtrl apps are cut off too.

| Revision | Server release | What changed |
|---|---|---|
| 1 | 0.9.0 (endpoints), 0.9.15 (pairing codes and encryption) | The contract as described on this page |

Raise the revision only for a breaking change. Additions do not count: the
`contract` and `min_client` fields added in 0.9.19 left it at 1.

**Encryption became the default for new servers in 0.9.19.** That is not a
contract change (pairing codes and fingerprints work as row 6 and 7 say), but
a client that was set up with a bare address now meets a server that answers
plain HTTP with `426 Upgrade Required` and the usual error envelope, whose
`message` tells the user to pair. A client that shows `message` unchanged
(row 5) needs nothing more.

## When a client changes

**VoxCtrl Keys 0.1.2** sends `X-VoxCtrl-Purpose: live` on its live-text
requests, ignores a `503` on one (the next clip goes when due), keeps the
recording for Retry on a `503` to a dictation, and reads `contract` from
`/health` ([JRufer/voxctrl-keys#4](https://github.com/JRufer/voxctrl-keys/pull/4)).
Keys 0.1.1 and earlier send no header: their live clips are treated as
dictations, as before.

A client that starts using more of the server (say, VoxCtrl Keys adding
dictation cleanup through `/v1/cleanup`) should open a pull request here that
adds the rows it now relies on, so the next person to change that endpoint
knows it has a second user. If the client needs something the server does not
offer, the server change is made here first; app and server changes stay in
this repository, client changes in the client's.

## Adding a client to this page

For a new client in another repository:

1. Add it to [Known clients](#known-clients) with a link to where its side of
   the contract is documented.
2. Add its name to the "Relied on by" column of every row it uses, and add
   rows for anything it relies on that is not listed.
3. Add what would break it to [Safe changes and breaking changes](#safe-changes-and-breaking-changes).
