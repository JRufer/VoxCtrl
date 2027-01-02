# Your VoxCtrl account and hosted mode

VoxCtrl works entirely on your computer without an account. An account is for
the **VoxCtrl service**: hosted dictation, voices and an AI agent run for you,
so there are no models to download and nothing to set up. During the beta the
service is **invite only**.

## Getting an account

1. Ask for access on the service's page, `https://<service address>/account`:
   your name and email. The operator approves requests by hand.
2. Once you're approved you get a link. It works once, for 7 days. Open it and
   pick a **username** and **password** (at least 10 characters).
3. In VoxCtrl, open **Settings → Account** and sign in (the **Sign in** button
   on Settings → Vox AI Agent goes there too). Then press **Turn on Vox AI** on
   that page, which switches on Agent commands as well, or tick **Use the
   VoxCtrl service** under Account.

The account server is the same address as the hosted agent. If Settings → AI
Agent already has the VoxCtrl hosted agent set up, the address is filled in
for you. Otherwise it starts as the VoxCtrl service's account server,
`https://cloud.voxctrl.com`
(`DEFAULT_ACCOUNT_SERVER`); press **Change** to sign in to another one.

The Account page is marked **Beta**: a note at the top says accounts, Vox
Services and the Vox AI Agent are a pre-release feature, and links to
`https://cloud.voxctrl.com/account`, where you ask to be
a beta tester.

## Signing in

**Settings → Account** shows who you are signed in as and whether you are a
**subscriber**. During the beta every approved tester is one. A tester whose
access is paused sees **Access paused** and keeps using VoxCtrl with their own
settings. **Vox AI**, the hosted agent, is for subscribers with **Use the VoxCtrl
service** on. Your own agent (Hermes, or your own VoxCtrl server's) needs no
account: with the service off, or signed out, Settings → Vox AI Agent is yours
to set up (see [Who can use the agent](./agents.md#who-can-use-the-agent)).

- Your password goes to the account server once, over HTTPS, and is never
  stored on this computer. VoxCtrl refuses to send it to a plain `http://`
  address, except one on this computer, for development.
- The server answers with a session token. VoxCtrl keeps it in
  `~/.local/share/voxctrl/account/session.json`, readable only by you. It is
  not in `config.json`.
- **Sign out** ends the session on the server and deletes that file.
- **Change password** signs out your other devices.
- If the service ends your session (for example, a new password set on
  another device), VoxCtrl notices at its next check. It then signs out here,
  leaves hosted mode and says why.

## Hosted mode

A subscriber can turn on **Use the VoxCtrl service** under Hosted mode. When it
is on, VoxCtrl:

- if your account includes dictation, sends it to the service's speech server,
  with your own key
  (`engine.backend = "remote-openai"`);
- speaks agent replies **on this computer** with Phonon (`tts.engine =
  "phonon"`), in the reply voice kept with your account, so no reply audio
  crosses the network. The model (about 65 MB) downloads by itself in the
  background; until it is here, the service's speech server speaks. You can
  pick another engine instead (see [Your own TTS engine](#your-own-tts-engine));
- talks to the hosted agent directly with a short-lived token from your
  account (`agent.kind = "voxagent"`). The token lasts a day and is renewed in
  the background about every 6 hours, going by the clock, so a computer that
  slept longer renews as it wakes and before its first agent turn. If the
  service still refuses the token (a password changed on another device), the
  app renews at once and tries the turn again; a session that has ended signs
  you out with a message;
- turns AI post-processing (Settings → OpenAI API) off, since the account
  offers no language model for it.

Settings then shows only what you decide on this computer:

| Shown | Hidden |
|---|---|
| Audio input, hotkeys, output commands, visual feedback, **Engine** (with Vox Services as a choice, if the account includes dictation) | |
| Post-processing: S1-mini cleanup (runs here), text cleanup, dictionary, snippets | **OpenAI API** |
| Text-to-speech: on or off, **engine**, speed, volume, the reply voice, **Make a voice from a recording**, playback, pronunciation; with an engine of your own, its GPU switch and model memory | Phonon's model folder |
| AI agent: on or off, **name you say**, replies, what to say, targets it may use, usage | Agent type, address, key, "Use the VoxCtrl server", test attestation |
| General: start-up, updates, MCP server (it runs on this computer either way) | Setup wizard |

**Your own speech server.** Settings → Engine stays in hosted mode, with
**Vox Services** as its first choice. Dictation uses the service until you pick
another engine there: **My own server** to connect to your VoxCtrl
server (for example one in Docker; paste its pairing code), or a model on this
computer. Picking one starts with an empty server address and key, since the
ones shown so far were the service's. VoxCtrl remembers the choice
(`account.own_speech_engine`): renewals leave your engine alone, **Dictate on
this computer when offline** doesn't change its fallback, and turning hosted
mode off or signing out keeps it. The agent and your account voice keep using
the service. Pick **Vox Services** again to dictate on the service (1.0.41).

**An account without dictation.** The service may run your agent only
(`speech: null`). Then Settings → Engine doesn't offer **Vox Services**:
dictation uses the engine picked there, with all its settings, as it would
signed out (`account.speech_not_offered`, set from what the account last said).
If the account later includes dictation, it moves to the service unless you had
picked an engine by hand while signed in; if it stops, your own engine comes
back (1.0.62).

**Your agent's name** is saved to your account, so VoxCtrl Keys on your phone
answers to the same name. Change it under Settings → Vox AI Agent.

**Your own TTS engine.** Hosted mode starts with Phonon, but the Engine
picker under Text-to-Speech stays. Pick any engine installed on this computer
(Kitten TTS 2, Piper, Qwen3-TTS, …) and it speaks replies, with its own voices
and settings, while dictation and the agent keep using the service. VoxCtrl
remembers the choice (`account.own_tts_engine`): renewals don't switch you back
to Phonon, and turning hosted mode off or signing out keeps the engine you
picked. Pick Phonon again to speak in your account's voice; **VoxCtrl server**
has the service speak.

**Your reply voice** is saved to your account too, so VoxCtrl Keys speaks in
the same voice. Pick it under Text-to-Speech → Voice: the model's own, one of
Phonon's English voices, or one of yours.

**Your own voices.** Phonon can't learn a voice from a recording by itself.
Under Text-to-Speech → Voice, **Make a voice from a recording** sends a clean
10-20 second recording (with your confirmation that it is your voice or that
the speaker agreed) to your account once. The service has Gradium make it
into a voice file, keeps that file for your account and does not keep the
recording. Each of your devices downloads the voice file (about 250 KB, to
`voices/custom/` beside the model) and speaks in it locally.

**Offline.** **Dictate on this computer when offline** (off by default)
transcribes with Parakeet while the service can't be reached. It downloads the
model the first time it is needed. Without it, a dictation made while the
service is unreachable shows an error.

**Turning it off.** Before hosted mode changes anything, VoxCtrl keeps a copy
of the settings it replaces in `session.json`. Turning hosted mode off, or
signing out, puts them back exactly as they were. Changes you made while in
hosted mode to things it doesn't manage stay: your microphone, hotkeys, agent
reply settings and allowed targets.

## Devices

In hosted mode, what you keep with Vox AI (history, memory, soul.md, skills)
is encrypted with a data key only your devices hold; the service stores it
only wrapped to each device's own key. **Settings → Account → Devices**
(1.0.55) shows how many devices hold it and:

- **Recovery code.** **Make a recovery code** shows a 26-character code once.
  Write it down: on a computer with no other device at hand, **Use recovery
  code** there gives it the key. Making a new one replaces the old one.
- **Approve a new device.** A new computer or phone that has no copy yet asks
  to be approved and shows a 12-character code (on a computer, in this same
  card). Enter it here on a device that has the key. Only the device showing
  that code receives the key; requests last 15 minutes and are made again
  when the new device tries again.

Lose every device and the recovery code, and your Vox AI data can't be opened
again, by you or by the service. Details in
[agents.md](agents.md#keys).

## For developers

The account API is served by the hosted service under `/account/v1` (in the
service repository, `voxops`' public listener):

| Request | Answer |
|---|---|
| `POST /account/v1/login` `{username, password, device}` | `{session_token, account, hosted}` |
| `GET /account/v1/me` with `Authorization: Bearer vxs_…` | `{account, hosted}`, with a fresh agent token |
| `PUT /account/v1/me/agent-name` `{name}` | `{agent_name}` |
| `GET /account/v1/me/voices` | `{reply_voice, cloning, max, voices: [{id, name, setting, created_at, sha256, bytes}]}` |
| `POST /account/v1/me/voices?name=…&consent=true`, body: the recording | `201 {id, name, setting, …}` (Gradium makes the voice; can take a minute) |
| `GET /account/v1/me/voices/{id}/file` | The Phonon voice file (`.safetensors`), with `X-Voice-Sha256` |
| `DELETE /account/v1/me/voices/{id}` | The `GET …/voices` answer; a reply voice set to it goes back to the default |
| `PUT /account/v1/me/reply-voice` `{voice}` | `{reply_voice}`: `""` (the model's own), a Phonon voice name, or `custom:<id>` |
| `POST /account/v1/me/password` `{current, new}` | `{changed: true}`; other sessions end |
| `POST /account/v1/logout` | `{}` |
| `PUT /account/v1/me/remote/pc` `{targets: [{name, description}]}` | Remote agent commands on: this computer takes commands for these targets |
| `DELETE /account/v1/me/remote/pc` | Remote agent commands off |
| `GET /account/v1/me/remote/pc/commands?wait=25` | `{commands: [{id, target, text, from}]}`; `409` = send the targets again |
| `POST /account/v1/me/remote/pc/commands/{id}/result` `{ok, output}` | `{}`; the outcome goes back to the phone |

- `account` is `{username, name, email, plan, status, subscriber,
  agent_name, reply_voice, voice_cloning}`, where `status` is `active` or
  `paused`, and `voice_cloning` says whether the account can make voices.
- `hosted` is `null` unless the account is a subscriber. Otherwise it is
  `{agent: {url, token, expires_at, trust_test_attestation}, speech: {url,
  key, fingerprint}}`. Either part may be `null`, and `speech_error` is set
  when speech is unavailable for now.
- Errors are `{"error": {"message"}}`, and VoxCtrl shows the message as is.
  `401` with a session token means signed out.

The code is `src-tauri/src/account.rs` (HTTP calls, session file, commands; remote agent commands in `src-tauri/src/remote_commands.rs`)
and `crates/voxctrl-config/src/account.rs`, which holds what hosted mode
changes and how it is undone, with tests.
