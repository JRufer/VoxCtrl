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
3. In VoxCtrl, open **Settings → Account** and sign in.

The account server is the same address as the hosted agent. If Settings → AI
Agent already has the VoxCtrl hosted agent set up, the address is filled in
for you. Otherwise type the address you were given.

## Signing in

**Settings → Account** shows who you are signed in as and whether you are a
**subscriber**. During the beta every approved tester is one. A tester whose
access is paused sees **Access paused** and keeps using VoxCtrl with their own
settings.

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

- sends dictation to the service's speech server, with your own key
  (`engine.backend = "remote-openai"`);
- speaks with the service's voices (`tts.engine = "server"`);
- talks to the hosted agent directly with a short-lived token from your
  account (`agent.kind = "voxagent"`). The token is renewed in the background
  about every 6 hours, and lasts 7 days;
- turns AI post-processing (Settings → OpenAI API) off, since the account
  offers no language model for it.

Settings then shows only what you decide on this computer:

| Shown | Hidden |
|---|---|
| Audio input, hotkeys, output commands, visual feedback | **Engine** (models, backends, the remote server) |
| Post-processing: S1-mini cleanup (runs here), text cleanup, dictionary, snippets | **OpenAI API** |
| Text-to-speech: on or off, speed, volume, the service's voices, **Add a voice**, playback, pronunciation | TTS engine choice, model downloads, model memory, Hugging Face token |
| AI agent: on or off, **name you say**, replies, what to say, targets it may use, usage | Agent type, address, key, "Use the VoxCtrl server", test attestation |
| General: start-up, updates | Setup wizard, MCP server |

**Your agent's name** is saved to your account, so VoxCtrl Keys on your phone
answers to the same name. Change it under Settings → AI Agent.

**Your own voices.** Under Text-to-Speech → Voice, **Add a voice** takes a
clean 5-20 second `.wav` clip. It is saved in your cloned voices folder and
sent to the service, where only you can use it.

**Offline.** **Dictate on this computer when offline** (off by default)
transcribes with Parakeet while the service can't be reached. It downloads the
model the first time it is needed. Without it, a dictation made while the
service is unreachable shows an error.

**Turning it off.** Before hosted mode changes anything, VoxCtrl keeps a copy
of the settings it replaces in `session.json`. Turning hosted mode off, or
signing out, puts them back exactly as they were. Changes you made while in
hosted mode to things it doesn't manage stay: your microphone, hotkeys, agent
reply settings and allowed targets.

## For developers

The account API is served by the hosted service under `/account/v1` (in the
service repository, `voxops`' public listener):

| Request | Answer |
|---|---|
| `POST /account/v1/login` `{username, password, device}` | `{session_token, account, hosted}` |
| `GET /account/v1/me` with `Authorization: Bearer vxs_…` | `{account, hosted}`, with a fresh agent token |
| `PUT /account/v1/me/agent-name` `{name}` | `{agent_name}` |
| `POST /account/v1/me/password` `{current, new}` | `{changed: true}`; other sessions end |
| `POST /account/v1/logout` | `{}` |

- `account` is `{username, name, email, plan, status, subscriber,
  agent_name}`, where `status` is `active` or `paused`.
- `hosted` is `null` unless the account is a subscriber. Otherwise it is
  `{agent: {url, token, expires_at, trust_test_attestation}, speech: {url,
  key, fingerprint}}`. Either part may be `null`, and `speech_error` is set
  when speech is unavailable for now.
- Errors are `{"error": {"message"}}`, and VoxCtrl shows the message as is.
  `401` with a session token means signed out.

The code is `src-tauri/src/account.rs` (HTTP calls, session file, commands)
and `crates/voxctrl-config/src/account.rs`, which holds what hosted mode
changes and how it is undone, with tests.
