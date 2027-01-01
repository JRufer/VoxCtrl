# Talking to an AI agent

Say **"Hey"** and your agent's name, then what you want: **"Hey Carl, what's
on my calendar?"** goes to your agent (a
[Hermes](https://hermes-agent.nousresearch.com/) you run, or the hosted
VoxCtrl agent). Its reply is spoken back to you and shown on the overlay,
never typed into the app you were in. You can answer by voice and the agent
keeps the thread. An agent you have not named is called Vox: "Hey Vox, …".

Your own agent (a Hermes you run, or the agent behind your own VoxCtrl
server) needs no account. Only **Vox AI**, the hosted agent that comes with
Vox Services, needs a signed-in VoxCtrl account that is a subscriber. See
[Who can use the agent](#who-can-use-the-agent).

It works two ways. Through a **VoxCtrl server**, which holds the agent's
address and key and shares one conversation between your computer and your
phone. Or **directly** from the VoxCtrl app, when you don't run a server.

The server and the desktop app are covered here. VoxCtrl Keys (the Android
keyboard) documents its side in its own repository. The design, with the
decisions behind it, is in the
[VoxCtrl and Hermes design doc](https://claude.ai/artifact/MpVSJEj1tomFjfX8PjPKPf).

- [Who can use the agent](#who-can-use-the-agent)
- [What to say](#what-to-say)
- [The agent's name](#the-agents-name)
- [In the app](#in-the-app)
- [How it fits together](#how-it-fits-together)
- [Set up Hermes](#set-up-hermes)
- [Connect the VoxCtrl server](#connect-the-voxctrl-server)
- [Approvals](#approvals)
- [The hosted VoxCtrl agent](#the-hosted-voxctrl-agent)
- [Privacy](#privacy)
- [Server API](#server-api)
- [Troubleshooting](#troubleshooting)

## Who can use the agent

**Your own agent needs no account.** With **Use the VoxCtrl service** (hosted
mode) off under **Settings → Account**, which is how VoxCtrl starts and how it
is whenever you are signed out, Settings → Vox AI Agent is yours to set up: a
Hermes you run, the agent behind your own VoxCtrl server (**Use the VoxCtrl
server**), or any agent address and key you enter. Signing in is not needed
and makes no difference to it.

**Vox AI needs a subscription.** Turning on **Use the VoxCtrl service** makes
the agent Vox AI, the account's hosted agent, and that is for subscribers:
signed in to a VoxCtrl account whose access is active (every approved tester,
during the beta). Turning the service off, or signing out, gives you back the
agent settings you had before.

While the service is off, **Settings → Vox AI Agent** has a note at the top: a
**Sign in** button that opens Account when you are signed out, or **Turn on Vox
AI** when you are signed in as a subscriber. If you switched on **Agent
commands** but set up no agent, "Hey Vox, …" answers that Vox AI isn't on yet and
where to sign in.

If the service is on but the account is not a subscriber (for a moment, say,
before the app's next account check notices a paused account and switches the
service off):

- **Settings → Vox AI Agent** says at the top that Vox AI is part of Vox
  Services (or that the account is paused), with a button to **Account**, and
  everything on the page is off. To use your own agent, switch off **Use the
  VoxCtrl service**.
- Nothing is sent to the agent. "Hey <name>" is not listened for (the name
  falls back to Vox, as with Agent commands off, so target commands such as
  "Hey Vox, notes, …" still work), and every wake phrase shown in Settings
  says "Hey Vox". Reminders and the History sync of turns from other devices
  stop too.
- A turn that gets through anyway is answered on the overlay with "Vox AI is
  part of Vox Services".

Two things belong to Vox AI whatever agent is set up here:

- A **Chat with LLM** target whose **Who answers** is **Vox AI** needs a
  signed-in subscriber with the service on. For your own Hermes, pick
  **Hermes or another OpenAI-compatible server** there instead.
- **Remote agent commands** come from the Vox AI agent on your phone through
  your account, so they need this computer signed in to that account as a
  subscriber (the service may be off).

From 1.0.36 to 1.0.53 every agent, your own included, needed a signed-in
subscriber (and from 1.0.40, the service on); 1.0.54 put back the own-agent
use that earlier versions allowed.

The app learns whether you are a subscriber when you sign in and at each
account check (at start and every 6 hours), and keeps the answer with the
session in `~/.local/share/voxctrl/account/session.json`. This is the app's
own gate: the hosted agent also refuses anyone without a valid account
token.

## What to say

Nothing reaches the agent without a wake phrase, except inside the reply
window, which the overlay shows. The examples use an agent named Carl.

| Say | What happens |
|---|---|
| "Hey Carl, …" (also "Hi Carl", "Okay, hey Carl") | Sends the rest, continuing the conversation or starting one |
| Just speak, while the reply window is open | A reply in the same conversation |
| "Write …" said to the agent | The rest is typed at the cursor exactly as said, not sent: see [Writing exactly what you say](#writing-exactly-what-you-say) |
| "Hey Carl, new conversation …" | Starts fresh with the rest of the phrase |
| "Yes" / "no" | Answers when Carl asks to approve a command. Silence is a no |
| "Hey Carl, stop" | Stops the speech; said again, stops Carl's run |
| "Hey Carl, we're done" (also "goodbye", "end the conversation") | Closes the reply window and ends the conversation |
| "Vox Control, tell Carl …" (also "ask Carl", "reply to Carl …", "new Carl conversation …", "done with Carl") | The long form. "Vox Control" always works, whatever the agent is called |

**Hands-free.** With **Keep listening after "send"** on (Settings → Text Delivery),
one toggle or double-tap recording can hold a whole conversation: once a part
of it goes to Carl, everything else you say in it goes to Carl without "Hey
Carl", you hear each reply with the microphone still on, a pause can end your
turn instead of "send", you can talk over a reply to stop it (echo
cancellation), and "we're done" ends the conversation and the recording. See
[Voice commands](voice-commands.md#talking-with-the-agent-hands-free).

### Writing exactly what you say

When you are talking to Carl ("Hey Carl, …", in the reply window, or in a
hands-free conversation), start with **"Write"** to type instead:

| Say | What happens |
|---|---|
| "Hey Carl, write I'll be there at five." | "I'll be there at five." is typed at the cursor as a dictation (your dictation target, cleanup and history as usual), exactly as said. Carl never sees it |
| "Write …" in the reply window | The same |

"Write" must come first (after "okay", "can you" or the agent's name at
most): "how do I write a cover letter?" is a question for Carl. Its first
letter is capitalised, as a dictation's would be. For text Carl should
compose, say "draft" or "compose" ("draft Sam a reply saying I'm running
late"). "Write that" and "write that down" still type Carl's last reply. The
rule is `FieldCommand::Write` in `crates/voxctrl-commands`, shared with
VoxCtrl Keys.

1.0.50 also had a **Talk straight to the agent** switch (Settings and the
tray menu) that sent every dictation to Carl without "Hey Carl". 1.0.52
removed it; a saved `agent.direct` is ignored.

"Hey Carl" counts only at the start of what you say, after at most a word
like "okay" or "so": "I said hey Carl to him" is dictation. A bare "Carl, …"
without "hey" is dictation too. Anything after "Hey Carl" that is not one of
these commands goes to Carl, except a command for something else: "Hey Carl,
notes, buy milk" goes to your **notes** output command, as "Hey Vox, notes …"
always has.

Common mishearings of "Vox" and of "Hermes" ("her mess", "Hermies", "Hermès")
are recognised. The rules are the `voxctrl-commands` crate, which VoxCtrl Keys
builds for Android too, so a phrase that works on one works on the other (see
[Voice commands](./voice-commands.md)).

## The agent's name

Settings → Vox AI Agent → **Name and wake phrase**. The name is what you say after
"Hey" and what the agent is told it is called, on every turn: ask it its name
and it answers with this one. Leave it empty and it is **Vox**, and the wake
phrase is "Hey Vox". Whatever the name, "Vox Control" also wakes VoxCtrl.

- **Through a VoxCtrl server**, the server's name for its agent
  (`VOXCTRL_SERVER_AGENT_NAME`) wins once the server has been asked, so your
  phone and this computer use the same one.
- **In hosted mode** the name is on your account, shared with your other
  signed-in apps.
- **Also heard as.** Speech recognition may write a name its own way ("Karl"
  for Carl). Add those spellings, separated by commas, and each counts as the
  name. History shows how your engine wrote it. Names of five letters or more
  also allow one wrong letter; shorter names must match exactly, because one
  letter away from a short name is usually an ordinary word ("Carl" and
  "car").
- **Choosing a name.** A name that is also a common word, or that people
  around you are called, makes "Hey <name>" more likely to be said when you
  meant to dictate it ("Hey Carl, thanks for lunch" in an email to a real
  Carl). Those dictations would go to the agent. "Vox Control, …" always
  works if you'd rather keep the name and avoid that.

Engines that take a prompt (whisper.cpp) are told the wake phrase so they
spell it the way VoxCtrl looks for it; Parakeet and Moonshine take none, which
is what "Also heard as" is for.

VoxCtrl used to fill in "Hermes" when no name was set. That saved default is
cleared once on upgrade, so an agent you never named becomes Vox. A name you
set yourself, even "Hermes", is kept.

## Reminders and timers

The hosted VoxCtrl agent can set reminders ("remind me at 5 to call mum") and
timers ("set a 10 minute timer for the pasta"). It asks when if you don't say.
It keeps them as tasks with a due time. This app fetches them after every turn
and every five minutes, and shows a notification when one is due. On Linux
that notification stays until you close it and plays the desktop's alarm
sound (1.0.26).

- **Direct** to a hosted agent, the app reads its open tasks
  (`GET /v1/tasks`). **Through a VoxCtrl server** it asks the server
  (`GET /v1/agent/reminders`), which asks its hosted agent.
- A reminder is shown at most 15 minutes late. One that came due while this
  computer was off or asleep for longer is not shown. Each is shown once per
  app session; one moved to a new time shows again then.
- VoxCtrl Keys notifies on the phone the same way, so a reminder can show on
  both.
- A reminder can repeat every day, on weekdays, weekly or monthly. Ask for it
  ("remind me every Tuesday at 7 to take the bins out"), or set it in the
  [to-do list](daily.md#to-dos) (1.0.66).
- Hermes sets no reminders here.

The hosted agent also does exact arithmetic and unit conversions, tells the
time in other places, and gives the weather.

## The current time

The agent is told where you are in time on every turn, so it can answer "what
time is it?" and set "tomorrow at 9" correctly. The app sends this computer's
time zone (`Clock` in `voxctrl-agent`, 1.0.25):

- **A hosted VoxCtrl agent** gets `time_zone` (such as `America/Chicago`) and
  `utc_offset_minutes` with each run and puts the current time with your
  words. Its own instructions stay the same from turn to turn, so the
  provider can cache them.
- **Hermes** gets a sentence with the local date and time at the end of its
  instructions.
- **Through a VoxCtrl server** the app and VoxCtrl Keys send their own zone
  with the turn and the server passes it on, so a server running on UTC in a
  container still tells the agent your time. A client that sends none (older
  apps) leaves the agent without one: a hosted agent then gives it the time in
  UTC and says your zone is unknown.

### Typing the answer

Instead of saying the answer back yourself, have VoxCtrl type it where your
cursor is. The agent only writes text, so this works with any agent behind the
server.

| Say | What happens |
|---|---|
| "Hey Carl, type that" (also "paste that", "type Carl's answer"); "type that" in the reply window | The last reply is typed at the cursor, as it is. Nothing is sent to the agent |
| "Type a shorter version" in the reply window, or "Hey Carl, type a shorter version" | The agent is asked for text to type: no greeting or explanation. It shows on the overlay as **CARL IS WRITING**, is not spoken, and is typed at the cursor |

**In any other words, the agent decides.** Every spoken turn tells the agent
that this app can type at your cursor, so "draft Sam a reply saying I'm
running late" works too (since 1.0.50 a request that starts with "write" is
typed as you said it instead): the agent starts its reply with `[[type]]`, and
VoxCtrl types the rest instead of speaking it. Nothing is spoken until the
reply's first characters show which kind it is. VoxCtrl Keys also tells it
that it can rewrite the field; the agent then answers a request to change the
field's text with `[[rewrite]]` (everything) or `[[rewrite last]]` (what it
typed last), and the keyboard sends the text. A custom `agent.instructions`
replaces only the default speaking instructions; this part is always added,
and so is the sentence that tells the agent its name.

The agent is also told that "paste", "enter" and "write it out" mean the same
as "type": the text goes in at the cursor, which VoxCtrl does by pasting it as
it does a dictation.

**Copying to the clipboard (1.0.32).** Every spoken turn from this app also
tells the agent it can put text on your clipboard, so "copy that to my
clipboard" or "put the ssh command on my clipboard" works: the agent starts
its reply with `[[copy]]`, and VoxCtrl puts the rest on the clipboard instead
of speaking or typing it, and leaves it there for you to paste where you like.
The overlay shows **COPIED FROM HERMES** for the reply-window time. Through a
VoxCtrl server, the server needs to be 1.0.32 or newer for the agent to be told;
an older one leaves it out.

Afterwards the overlay shows **TYPED FROM HERMES** for the reply-window time,
and dictation types as usual. The rules live in
`crates/voxctrl-routing/src/field_command.rs`, with the same cases as
VoxCtrl Keys. On the phone you can also have the agent **rewrite everything in
the field** ("rewrite my text to sound formal"), read out for a yes first; this
app cannot read another app's text field, so here it changes only [what you
selected](#editing-the-text-you-selected). Typing a variant needs the server, when you use one, to be
1.0.3 or newer.

### Editing the text you selected

Since 1.0.73. Select text in any app and tell the agent what to do with it:

| Say | What happens |
|---|---|
| "Hey Carl, make this shorter", "fix the grammar", "translate this to Spanish", "turn this into bullet points" | The selected text goes to the agent, and its new version replaces it. It is shown as it arrives, not spoken |
| "Scratch that" | Your old text comes back, while nothing has changed since. The app's own undo works too |

- **Plain requests like these** are recognised by VoxCtrl
  (`is_selection_edit` in `crates/voxctrl-commands/src/field.rs`). In other
  words, the agent decides: it answers `[[rewrite]]`, and VoxCtrl then sends the
  selected text with the same request. That second step is one more turn. Through
  a VoxCtrl server, the server needs to be 1.0.73 or newer for it.
- **With nothing selected** the request goes to the agent as an ordinary
  message, so "make it shorter" still works on its last answer.
- **If the selection changed** while the agent worked, nothing is replaced. Say
  "Hey Carl, type that" to put the new version at the cursor.
- **Only the text is replaced:** bold, links and other formatting inside the
  selection are lost.
- **Not in terminals.** And one whole line copied with its line end counts as
  nothing selected, because code editors copy the current line when nothing is.
- Questions about the selection ("what does this mean?") don't get it on the
  desktop: it is read only to change it. VoxCtrl Keys sends it with every
  request to the agent.

VoxCtrl reads the selection by copying it and then puts your clipboard back;
see [paste.md](paste.md#reading-and-replacing-the-selection).

## In the app

**Settings → Vox AI Agent.** Locked unless you are signed in as a subscriber
(see [Who can use the agent](#who-can-use-the-agent)).

| Setting | Default | |
|---|---|---|
| Agent commands | Off | Nothing is sent to an agent until this is on |
| Remote agent commands | Off | Shown while signed in to a VoxCtrl account. Lets your phone's agent use this computer's targets: see [below](#remote-agent-commands) |
| Use the VoxCtrl server | On | Turns go through the server under **Engine**. Off = this computer talks to the agent itself, with the address and key entered here |
| Agent address, Agent key, Name you say, Longest turn | | Direct connection only. With a server, these are the server's |
| Speak replies | On | Reads the reply with your text-to-speech voice, a sentence at a time as it arrives. Needs Text-to-Speech on |
| Reply window | 15 s | How long after a reply your next dictation goes back to the agent. 0 = off |
| Keep the reply on screen | Off | Leaves the reply on the overlay until your next dictation |

**Test connection** says which part is wrong: the address, the key, or a
Hermes too old for voice conversations. It is off while **Use the VoxCtrl
server** is on and no server has been set under **Engine**.

**The overlay** shows an agent card under whichever overlay style you use,
built in or custom: sent, working (with the tool in use), the reply as it
streams, an approval with the exact command, and the reply window with a
countdown and "Your next words go to Hermes". See
[Overlays](./overlays.md#the-agent-card).

**Speech.** Markdown, code blocks, tables, links and attachment lines
(`MEDIA:…`) are left out of what is spoken ("There is code on screen"); the
overlay has the full text. Starting to dictate interrupts the speech, as with
any spoken response.

**Where and in which voice.** A reply is spoken by VoxCtrl on the device you
spoke into, never by the agent. On a VoxCtrl server, the voice is the one
picked under Settings → Text-to-speech for the VoxCtrl server (engine and
voice, an uploaded custom voice included). The app shares that choice with the
server within 20 seconds of starting or of a change, and VoxCtrl Keys from
0.5.4 speaks agent replies with it. Without a choice, the server's default
voice is used.

Hermes has text-to-speech of its own. VoxCtrl's default instructions ask it
not to use it; if you replace the instructions, keep that sentence, or turn the
`tts` toolset off for the API server in `hermes tools`. Otherwise "tell Hermes
to say hello" can make Hermes produce its own audio.

**History.** With History on, each message and reply is kept as an entry
labelled "You → Hermes" and "Hermes". Through a server, turns from your other
devices arrive too, labelled with where they were said: "Hermes · VoxCtrl
Keys", "Hermes · Phone assistant". The server keeps those in memory only and
hands each to this computer once, so a server restart before this computer
asks loses them.

**In the config file** (`config.json`):

```json
"agent": {
  "enabled": true,
  "on_server": true,
  "name": "Carl",
  "also_heard_as": ["Karl"],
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
  "remote_commands": false
}
```

`kind` (direct connection only) is `hermes` or `voxagent`; `local_targets`
lists the ids of the targets a hosted agent may ask to use (see
[below](#the-hosted-voxctrl-agent)).

## How it fits together

```
VoxCtrl (desktop) ─┐
                   ├─ Tailscale ─► VoxCtrl server ─ runs, events, stop, approvals ─► Hermes (port 8642)
VoxCtrl Keys ──────┘
```

With a server, the VoxCtrl server is the only thing that talks to the agent. It holds the
agent's address and key, so neither is ever on your phone, and it holds the one
conversation that all your devices share: start at your desk, reply from the
phone.

The agent is called through its **Runs API**, the one Hermes API with
server-side history, a live event stream, a stop control and approval prompts.
"Agent" is the general name in settings and code; Hermes is the first (and so
far only) kind supported. The client for it is the `voxctrl-agent` crate, used
by the server and, for a direct connection, by the app.

## Set up Hermes

Once, on the machine that runs Hermes. In `~/.hermes/.env`:

```bash
API_SERVER_ENABLED=true
# A long random key. Generate one with: openssl rand -hex 32
API_SERVER_KEY=<your key>
```

Then run `hermes gateway`. Its log shows
`[API Server] API server listening on http://127.0.0.1:8642`.

Where Hermes listens depends on where it and the VoxCtrl server run. Pick your
row; the last column is what goes in the VoxCtrl server's settings.

| Hermes runs | VoxCtrl server runs | Hermes listens on (`API_SERVER_HOST`) | Agent URL in VoxCtrl |
|---|---|---|---|
| In Docker, same machine | In Docker | `0.0.0.0` inside its container, port **not** published; both containers on one network (below) | `http://hermes:8642` (Hermes's container name) |
| Installed directly, same machine | In Docker | The Docker bridge address, `172.17.0.1` | `http://host.docker.internal:8642` |
| Installed directly, same machine | AppImage (`voxctrl --server`) or system service | `127.0.0.1` (the default) | `http://127.0.0.1:8642` |
| In Docker, same machine | AppImage or system service | `0.0.0.0` in the container, published to localhost only: `127.0.0.1:8642:8642` | `http://127.0.0.1:8642` |
| Another machine | Anywhere | That machine's Tailscale address | `http://<tailscale-name>:8642`, or `https://…` behind a reverse proxy |

**Both in Docker on one machine.** Put the two containers on a shared network
so they reach each other by name and Hermes's port is published nowhere:

```bash
docker network create voxctrl-hermes
docker network connect voxctrl-hermes <hermes-container>
```

In the VoxCtrl server's `docker-compose.yml`, uncomment the `networks:` lines
under the service and the `networks:` block at the end, then
`docker compose up -d`. The agent URL is `http://<hermes-container>:8642`.

Never publish Hermes's port on a public interface: its API runs terminal
commands.

## Connect the VoxCtrl server

In `.env` beside the Compose file (Docker):

```bash
VOXCTRL_SERVER_AGENT=true
VOXCTRL_SERVER_AGENT_URL=http://hermes:8642
VOXCTRL_SERVER_AGENT_API_KEY=<Hermes's API_SERVER_KEY>
```

or in `server.toml`:

```toml
[agent]
enabled = true
kind = "hermes"
name = "Carl"
url = "http://hermes:8642"
api_key = "<Hermes's API_SERVER_KEY>"
```

Restart the server. Its log shows `Agent: on (Hermes at http://hermes:8642)`
and then either `Hermes reachable at …` or what is wrong. A Hermes that is down
does not stop the server from starting; turns fail with a reason until it is up.

All settings:

| `server.toml` | Environment | Default | Meaning |
|---|---|---|---|
| `agent.enabled` | `VOXCTRL_SERVER_AGENT` | `false` | Offer agent conversations to clients |
| `agent.kind` | `VOXCTRL_SERVER_AGENT_KIND` | `hermes` | Which agent's API: `hermes`, or `voxagent` for the hosted VoxCtrl agent |
| `agent.name` | `VOXCTRL_SERVER_AGENT_NAME` | (none: "Vox") | The agent's name: clients wake it with "Hey <name>", and it is told it is called that every turn. Before 1.0.21 the default was `Hermes` |
| `agent.url` | `VOXCTRL_SERVER_AGENT_URL` | `http://127.0.0.1:8642` | The agent's API address, without `/v1` |
| `agent.api_key` | `VOXCTRL_SERVER_AGENT_API_KEY` | (none) | The agent's key. Required. Never sent to clients |
| `agent.instructions` | `VOXCTRL_SERVER_AGENT_INSTRUCTIONS` | (built in) | Added to the agent's own prompt every turn. The built-in text asks for short, plain, speakable answers |
| `agent.timeout_secs` | `VOXCTRL_SERVER_AGENT_TIMEOUT_SECS` | `300` | Longest one turn may run before it is stopped |
| `agent.idle_minutes` | `VOXCTRL_SERVER_AGENT_IDLE_MINUTES` | `30` | Minutes without a turn after which the next one starts a new conversation |
| `agent.allow_test_attestation` | `VOXCTRL_SERVER_AGENT_ALLOW_TEST_ATTESTATION` | `false` | `voxagent` only: trust a development server's test attestation. See [the hosted VoxCtrl agent](#the-hosted-voxctrl-agent) |

**Plain `http`.** The server warns at startup when the URL would carry the key
and your words unencrypted beyond this machine, a Docker network or a tailnet
(Tailscale already encrypts its traffic). Use `https` or Tailscale for anything
else.

## Approvals

Hermes runs real commands, and speech recognition mishears. Keep Hermes's
approval policy on for anything that deletes, sends or spends. When a run
pauses for approval, clients receive an `approval` event with the command, read
it out, and send your yes or no back. VoxCtrl only ever answers "once" or
"deny", never "always" or "for this session", and no answer means deny.

## The hosted VoxCtrl agent

Instead of running Hermes yourself you can use the hosted VoxCtrl agent, a
paid service run separately from this open-source app. It speaks the same
Runs API, so everything above works unchanged. Set **Agent type** to
**VoxCtrl hosted agent** with the address and key from your account (direct
connection), or set `kind = "voxagent"` under `[agent]` in your server's
`server.toml`. Your own VoxCtrl server stays yours: it holds your one key and
your one conversation, exactly as with Hermes. It never serves other people's
accounts.

What the hosted agent adds, and what VoxCtrl does with it:

- **Plan limits.** When your plan's allowance is used up, the agent refuses
  the turn with a reason ("You've used this month's 2,000 turns…"), and that
  reason is what you see and hear, not a generic "busy".
- **Usage.** Settings → Vox AI Agent → **Check usage** shows turns, searches and
  page reads left this month (`GET /v1/me/usage` on the agent; through a
  server, `GET /v1/agent/usage`).
- **soul.md.** Settings → Vox AI Agent → **soul.md** shows the soul.md the agent
  uses now (its default until you write one), in a box you can edit or fill
  from a file with **Open file…**. Once you change it, **Reload soul.md**
  sends it to the agent, and your next question uses it; **Discard** puts the
  one in use back, and **Use default** clears it so Reload returns to the
  default. It sets personality, tone and style, up to 4,000 characters. The
  agent keeps one per account (`GET`/`PUT /v1/me/soul`; through a server,
  `/v1/agent/soul`), so VoxCtrl Keys edits the same one, and the agent reads
  it on every turn. It cannot override the agent's name, tools or safety
  rules, or how a reply fits being spoken or typed. Hermes keeps its own
  persona on its own machine; this box is for the hosted agent only.
- **Skills.** Settings → Vox AI Agent → **Skills**, just under soul.md, is for
  the skills you have taught the hosted agent (the same layout as VoxCtrl
  Keys). The count beside the title is out of your plan's limit. Pick a skill
  from the dropdown (a skill turned off reads "(off)") and its `SKILL.md`
  fills the box below, with its description, "Turned off" or "From the
  gallery" above it. The frontmatter between the `---` lines names it and
  says when to use it; the rest is what the agent does. Once you change the
  text, **Save skill** and **Discard** appear and the dropdown is locked
  until you save or discard. **New skill** puts a template in the box ("New
  skill (not saved)" in the dropdown); Discard goes back to the skill shown
  before. **Browse skills** (1.0.63) lists ready-made ones, shown when the
  agent has some (`GET /v1/gallery`, asked of the agent directly): **Add**
  copies one into your account, where it is yours to edit and counts towards
  the limit. Save skill sends it to the agent, which checks it and says why
  when it refuses (a bad name, an unknown tool, over 16 KB); the next
  question can use it. A save names the version you opened, so a skill
  changed on another device in the meantime is refused rather than
  overwritten ("Reload and try again": press **Fetch again**). **Delete
  skill** (shown while nothing is changed) asks "Delete <name>?" first;
  **Delete** removes the skill and its earlier versions for good, on your
  phone too, and **Keep it** backs out (1.0.30). The agent
  keeps them per account (`/v1/skills`; through a server,
  `/v1/agent/skills`), so VoxCtrl Keys shows the same list. Hermes keeps its
  own skills on its own machine; this card is for the hosted agent only.
- **Memory.** The hosted agent keeps a memory file for you: facts you tell
  it to keep ("remember our home is Huntsville, Alabama", "my birthday is
  3 May"), saved as one line each under headings such as Places and
  Important dates. It reads the whole file with every question (from agent
  rules v10; before, it only saw the saved facts that looked relevant to the
  question), so a saved home is where you are even when your time zone names
  another city, and an important date in the next week is mentioned. Settings
  → Vox AI Agent → **Memory**, under Skills, shows the file; edit it and press
  **Save memory** (**Discard** puts the saved one back). Up to 6,000
  characters. One per account (`GET`/`PUT /v1/me/memory`; through a server,
  `/v1/agent/memory`), so VoxCtrl Keys shows the same one. Your open tasks
  are the agent's to-do list and are sent with every question as before.
  Hermes keeps its own memory on its own machine; this box is for the hosted
  agent only.
- **Back up your agent.** Under Skills, **Export all…** saves everything
  the hosted agent keeps for you to one JSON file you pick: soul.md, memory,
  skills (full `SKILL.md` and whether each is on), to-dos, settings and past
  conversations (`POST /v1/me/export`, format `voxagent-export-v2`; through a
  server, `POST /v1/agent/export`). **Import…** sends such a file back
  (`POST /v1/me/import`; through a server, `POST /v1/agent/import`), into
  this account or another, to rebuild the agent (1.0.37). Import only adds:
  memories and to-dos already there are not doubled, a skill with the same
  name gets the file's text as a new version (its old text stays in its
  history), and soul.md and settings are replaced when the file has them.
  Conversations are left out of what is sent (the agent does not restore
  them, and they would make it too large: the agent takes 1 MB). The card
  then says what came back and lists anything left out, with the agent's
  reason. A file that is not an export is refused before anything is sent.
  VoxCtrl Keys has the same card. Hermes keeps its own data on its own
  machine; this card is for the hosted agent only.
- **Local actions.** Tick the targets the agent may use under **Targets … may
  use on this computer** (none are ticked at first). On each turn the agent is
  told their ids and labels, never what they run. When it wants one ("add that
  to my journal"), you get the usual approval prompt; only on your yes does
  VoxCtrl send the text to that target, here, and tell the agent whether it
  worked (`POST /v1/runs/{id}/tool_result`, at most 4 KB). A target you have
  not ticked is refused whatever the agent asks. Hermes is never told of your
  targets. You can tick up to 512. An agent says how many it takes on a turn
  (`features.local_targets_max`); one that doesn't say takes 32, so it gets
  the first 32.
- **Developer mode.** A test deployment says so in its capabilities, and
  **Test connection** warns that what you say there is not end-to-end
  encrypted.
- **End-to-end encryption.** When the service offers sealed sessions (the
  production service offers nothing else), VoxCtrl uses them for every
  request and event, through the
  [voxagent-client](https://github.com/JRufer/voxagent-client) crate. The
  service first proves what it runs with an attestation quote; VoxCtrl then
  releases your account's data key to it over HPKE, and only that session can
  read your history and memories. **Test connection** shows **Connected,
  end-to-end encrypted**.

### Remote agent commands

Signed in to the same VoxCtrl account on this computer and on your phone
(VoxCtrl Keys), the agent you talk to on the phone can use this computer's
targets: "Hey Carl, add buy milk to my journal" said into the phone adds it to
the journal here, as if you had said it at this computer (1.0.34).

- **Turn it on** under Settings → Vox AI Agent → Connection → **Remote agent
  commands** (shown only while signed in; off at first), and on the phone with
  **Run commands on my PC**. Both have to be on.
- **What the phone can use** is exactly the targets ticked under **Targets …
  may use on this computer**, by id and label; what they run never leaves this
  computer. Only output commands go to the computer: plain dictation on the
  phone is typed on the phone, and the phone's agent answers everything else
  itself. An account server that refuses a long list gets the first 32, and
  the switch says how many it took.
- **You approve on the phone.** Its usual approval prompt shows the target and
  the exact text; only on your yes is it sent here. This computer then checks
  again that the switch is on and the target is still ticked, runs it the way
  a local action runs, and tells the phone how it went. The reply is spoken on
  the phone; here the overlay shows a **From your phone** card with the text
  and the outcome (unless this computer's own agent card is up), and History
  keeps it as "journal · from Pixel 9".
- **Several computers** signed in with the switch on: the one that was in touch
  with the service most recently gets the command. With none connected, the
  phone says "Your PC isn't connected".
- **How it travels.** This computer keeps one request open to the account
  server (`/account/v1/me/remote/pc/commands`, every 25 s) and tells it which
  targets it offers. The command passes through the account server in memory
  only, over HTTPS: unlike agent turns it is not end-to-end encrypted, and it
  is never stored or logged. Only with an account: a VoxCtrl server you run
  yourself doesn't do this.

The switch shows whether the phone can reach this computer, or what is wrong
(signed out, the account server can't be reached).

### Keys

- **This computer's key** is a random seed in `voxagent-device-key.json`,
  readable only by you: in VoxCtrl's data folder (`~/.local/share/voxctrl/agent`
  on Linux), or beside `server.toml` on a VoxCtrl server. It never leaves the
  device.
- **Your account's data key** is made by the first device that connects,
  stored on the service only wrapped to that device's key (`/v1/keys`), and
  unwrapped in memory at the start of each session. It is never written to
  disk here. Delete the device key file and that copy cannot be opened again.
- **A new device** (1.0.55) that finds no copy for itself posts only its
  public key to the service (`/v1/devices/pending`, kept 15 minutes) and shows
  a 12-character code. Under Settings → Account → **Devices** on a device that
  has the key, enter that code under **Approve a new device**: VoxCtrl wraps
  the data key to the waiting key whose code matches, and to no other. A key
  the service swapped in would show a different code.
- **Recovery code** (1.0.55): **Make a recovery code** under Account →
  Devices shows a 26-character code once, and stores the data key wrapped to a
  key derived from it (holder `recovery`). On a new computer with no other
  device at hand, **Use recovery code** there opens that copy and keeps the key
  wrapped to the new computer. Making a new code replaces the old one. Lose
  every device and the code, and the data cannot be opened again.
- **Account sign-in** (1.0.15): instead of pasting an address and key, sign
  in under Settings → Account and turn on hosted mode. The account then
  provides the address and a short-lived token, renewed in the background. See
  [account.md](account.md).

### Attestation

A production service sends an Intel TDX quote (1.0.55). VoxCtrl checks it
with `voxagent_client::QuotePolicy::Tdx` before anything is sent: the quote's
signatures up to Intel's root (the certificates and revocation lists come
from Intel's Provisioning Certification Service,
`api.trustedservices.intel.com`, and Intel's root CRL at
`certificates.trustedservices.intel.com`), an up-to-date platform, a report
that names this very session, and a server build VoxCtrl trusts. For any other
build it says the service could not prove what it runs, and nothing is sent.

Trusted builds are the ones built into this version (`measurements.json` in
voxagent-client), and from 1.0.68 those on a signed public list, so a server
update no longer needs an app update:

- The list is [one file on GitHub](https://github.com/JRufer/voxagent-client/tree/main/approvals)
  with every approval in its history. VoxCtrl never takes it from the server.
- VoxCtrl accepts it only when it is signed by a key built into the app.
  Somebody who controls the server or the GitHub file can't add a build.
- A list stops approving builds after at most 120 days, can withdraw a build,
  and never replaces a newer one.
- VoxCtrl asks for it at most twice a day while Vox AI is in use, and at once
  when the server runs a build it doesn't know. If GitHub can't be reached,
  the built-in builds and the last list (`voxagent-approvals.txt`, beside the
  device key) still work.

Development servers send test quotes that prove nothing; VoxCtrl takes them
only with **Trust test attestation** (`agent.allow_test_attestation`) on.

## Recording notes

"Hey Carl, take notes" records a meeting and has the agent write a summary,
decisions and suggested to-dos, when the agent offers it. See
[Recording notes](recording-notes.md).

## Privacy

- The VoxCtrl server never logs what you say to the agent or what it says
  back: only lengths, timings and outcomes.
- The conversation id is kept in the server's memory and forgotten on restart.
- The last 100 turns are kept in the server's memory, never on disk, so your
  other devices' History can show them; see `GET /v1/agent/history`.
- On this computer a turn is kept only if History is on, under History's own
  rules (in memory by default, encrypted if kept between restarts).
- From VoxCtrl Keys, the text already in the field you are in goes with what
  you say to the agent (so it can finish or rewrite it), never from a password
  field. It is part of that turn only and is not kept in the turn history:
  History shows what was said, not the field. This app cannot read another
  app's field. It reads the text you have selected only when you ask the agent
  to change it, and sends it for that turn. With History on, the new version is
  kept there like other text the agent types.
- Hermes keeps its own transcript of the conversation, as it does for any chat.
  Ending the conversation in VoxCtrl does not delete Hermes's copy.

## Server API

All routes need the VoxCtrl server's key (`Authorization: Bearer <key>`), like
every other `/v1` route. Errors use the usual envelope,
`{"error": {"message", "type"}}`; with no agent set up they answer `501` with
type `not_enabled`.

### `GET /v1/agent`

```json
{"available": true, "kind": "hermes", "name": "Hermes", "deliver": ["speak", "type", "rewrite"],
 "field_access": ["type", "rewrite", "copy", "selection"],
 "conversation": {"active": true, "idle_seconds": 42, "ends_after_idle_seconds": 1800}}
```

`deliver` (1.0.3) lists what a turn's reply may be for; a server without it
offers spoken replies only. `field_access` (1.0.4) lists what a turn may say
the device can do with the user's text field.

`{"available": false}` when no agent is set up. `GET /health` also has
`"agent": true` (or `false`) since 1.0.55; earlier servers gave the agent's
name there (or `null`). The name is no longer given without a key.

### `POST /v1/agent/check`

The settings screen's **Test connection**. Asks the agent whether it is
reachable, accepts the key, and offers what voice conversations need.

```json
{"name": "Hermes", "url": "http://hermes:8642",
 "check": {"reachable": true, "key_accepted": true, "runs": true, "stop": true,
           "approvals": true, "problem": null, "warning": null}}
```

`problem` names the first thing to fix, in words to show as is.

### `POST /v1/agent/turns`

```json
{"input": "Check whether the backup ran last night", "new_conversation": false, "source": "desktop"}
```

Continues the shared conversation unless `new_conversation` is true or it has
been idle longer than `agent.idle_minutes`. At most 20,000 characters.

From 1.0.25 a turn may carry the client's time zone, `"time_zone":
"America/Chicago", "utc_offset_minutes": -360` (minutes east of UTC now), and
the agent is told that time, not the server's ([The current
time](#the-current-time)). An offset beyond ±14 hours or an odd zone name is
dropped; a server before 1.0.25 ignores both.

From 1.0.3 a turn can ask for a reply to put into the user's text field
instead of one to speak:

```json
{"input": "type a shorter version", "deliver": "type"}
{"input": "make it more formal", "deliver": "rewrite",
 "field": {"text": "<everything in the field>", "target": "<the part to rewrite; the whole field if left out>"}}
```

`deliver` is `speak` (the default), `type` or `rewrite`; anything else, a
`rewrite` without `field`, or an empty field is a `400`. For `type` the agent's
instructions gain one asking for only the text to type (`TYPE_INSTRUCTIONS` in
`voxctrl-agent`). For `rewrite` the agent is sent the request, the text to
change marked `TEXT TO CHANGE`, and the rest of the field for context, with
instructions asking for only the replacement (`REWRITE_INSTRUCTIONS`); the
client reads it out and puts it in only after a yes, or, when `target` is text
the user selected, puts it in at once. The events are the same.
The turn stays in the shared conversation, so "that" still means the last
answer. History records only `input`, never the field.

From 1.0.4 a spoken turn can also say what the device can do with the field,
`"field_access": ["type", "rewrite"]`, and from 1.0.32 `copy`. The agent's
instructions for that turn then say so (`FieldAccess::instructions` in
`voxctrl-agent`): a request for text in the field is answered with a reply that
starts `[[type]]`, followed by only the text; a request to copy something to
the clipboard, with a reply that starts `[[copy]]`, followed by only the text; a request to change text already there, with exactly
`[[rewrite]]` or `[[rewrite last]]`, after which the client sends a `rewrite`
turn with the field. The markers come back in the events like any reply; the
client reads them (`marker_state`, `marked`) and does not speak them.

A spoken or `type` turn may also carry `"field": {"text", "cursor"}`, the text
already in the field and where the cursor is (in characters; left out means
the end). It is shown to the agent below the request, with `[CURSOR]` where
new text goes, so "finish this for me" continues the user's words. An empty
field adds nothing. From 1.0.73 `field` may also have `"selection"`, the part
of the text the user has selected; the agent is shown it, and a `[[rewrite]]`
then means only that part. A client that can't read the field but can copy and
replace a selection says `selection` in `field_access` instead of `rewrite`.

The answer is a stream of server-sent events, one JSON object each, with a
keep-alive comment every 10 seconds:

| `event:` | Data | When |
|---|---|---|
| `started` | `{"type":"started","run_id":"run_…","new_conversation":true}` | The agent accepted the turn |
| `tool` | `{"type":"tool","tool":"terminal","preview":"ls /backups"}` | The agent started using a tool. The preview is cut to 160 characters |
| `delta` | `{"type":"delta","text":"The backup "}` | More of the reply |
| `approval` | `{"type":"approval","request_id":"p1","generation":3,"command":"…","description":"…"}` | The agent waits for a yes or no. `request_id` and `generation` may be `null` |
| `done` | `{"type":"done","status":"completed","text":"The backup ran at 2 a.m."}` | Always last, exactly once. `status` is `completed`, `failed`, `cancelled` or `timeout`; `text` is the whole reply or as much as arrived; `error` explains a failure |

A client that disconnects stops receiving events; the turn itself goes on, so
the reply can be picked up from another device.

### `POST /v1/agent/turns/{run_id}/stop`

Asks the agent to stop the run. `{"stopping": true}`. The stream then ends with
`done` and `status: "cancelled"`.

### `POST /v1/agent/turns/{run_id}/approval`

```json
{"approve": true, "request_id": "p1", "generation": 3}
```

Pass `request_id` and `generation` back exactly as the `approval` event gave
them. `approve: true` runs the action once; `false` denies it.

`source` in the request (`desktop`, `keys` or `assistant`) says where the turn
was said; it is shown beside the turn in other clients' History.

### `GET /v1/agent/history`

Needs `X-VoxCtrl-Client`. Answers the completed turns that *other* clients ran
since this client last asked, each once:

```json
{"turns": [{"seq": 7, "at": 1796380000, "source": "keys",
            "said": "Did the backup run?", "reply": "Yes, at 2 a.m."}]}
```

A client asking for the first time gets nothing older than that request. The
server keeps the last 100 turns, in memory only.

### `GET`, `PUT`, `DELETE /v1/agent/voice`

The voice agent replies are spoken in, shared by the desktop app so every
device uses the one picked there. Needs text-to-speech on the server
(`501 not_enabled` otherwise). `PUT` takes `{"engine"?, "voice"?}`, as the
server's `GET /v1/audio/speech` names them; a `custom:<name>` voice needs the
`X-VoxCtrl-Client` it was uploaded under, and the other clients then use that
one voice of it. All three answer `{"shared": bool, "engine", "voice"}`.
`DELETE` goes back to the server's defaults. Kept in `agent-voice.json` in the
server's voices folder, so it survives a restart.

A client asks for it with `"agent_voice": true` on `POST /v1/audio/speech`;
`model`, `voice` and its own uploads are then ignored. A shared uploaded voice
that has since been removed falls back to the engine's default voice.

### `POST /v1/agent/turns/{run_id}/tool_result`

What a local action did, from the device that ran it, passed on to a hosted
agent (1.0.9). Body `{"request_id", "ok", "output"}`; `output` is cut to 4 KB.
Answers `{"sent": true}`; the server logs whether it worked, never the output.

### `GET /v1/agent/usage`

A hosted agent's usage meter (1.0.9), `{"name", "usage": {"plan",
"period_start", "period_end", "turns", "searches", "fetches", "skills_max"}}`,
each counter `{"used", "limit", "remaining"}`. A Hermes agent has none: `502`.

### `GET /v1/agent/reminders`

The reminders and timers the server's hosted agent set, still to come or at
most 15 minutes late, soonest first (1.0.26):
`{"name", "reminders": [{"id", "title", "due_at", "timer"}]}`, with `due_at`
in RFC 3339 UTC and `timer` true for a countdown timer. Clients show a
notification when one is due ([Reminders and timers](#reminders-and-timers)).
A Hermes agent has none: `502`.

### `GET /v1/agent/soul`, `PUT /v1/agent/soul`

A hosted agent's soul.md (1.0.23): `{"soul", "default", "updated_at",
"max_chars"}`, the agent's default text while `default` is true. `PUT` with
`{"soul": "..."}` replaces it (blank: back to the default) and answers the
same shape; the agent checks the length (4,000 characters) and its refusal is
passed on. The agent reads it on every turn, so the next turn uses it. Your
server's own key only: the agent is yours. A Hermes agent has none: `502`.

### `GET /v1/agent/skills`, `POST /v1/agent/skills`, `GET`/`PUT /v1/agent/skills/{id}`

The skills the user taught the server's hosted agent (1.0.28), passed on to
its `/v1/skills` API. `GET /v1/agent/skills` answers `{"skills": [{"id",
"name", "description", "enabled", "version", "gallery_slug"?,
"updated_at"?}], "limit"}` (`limit` is the plan's `skills_max`, or null).
`GET /v1/agent/skills/{id}` answers `{"skill": {…}, "skill_md"}`. `POST
/v1/agent/skills` with `{"skill_md"}` teaches a new one and `PUT
/v1/agent/skills/{id}` with `{"skill_md", "expected_version"?}` saves new
text; both answer the saved skill. The agent checks the `SKILL.md` (16 KB at
most) and its refusal is passed on as `502` with its words: an invalid skill,
a name already taken, the plan's limit, or a version changed since it was
loaded. Your server's own key only. A Hermes agent has none: `502`.

`DELETE /v1/agent/skills/{id}` (1.0.30) deletes one and its history: `204`,
also when it was already gone.

### `GET /v1/agent/memory`, `PUT /v1/agent/memory`

A hosted agent's memory file (1.0.38): `{"memory", "updated_at",
"max_chars"}`, `memory` being the Markdown text (empty when nothing is saved)
and `updated_at` null until it is first saved. `PUT` with `{"memory": "..."}`
replaces it (blank empties it) and answers the same shape; the agent checks the
length (6,000 characters) and its refusal is passed on. The agent reads it on
every turn. Your server's own key only. A Hermes agent has none: `502`.

### `POST /v1/agent/export`, `POST /v1/agent/import`

Everything the server's hosted agent keeps for the user, and restoring it
(1.0.37), passed on to its `POST /v1/me/export` and `POST /v1/me/import`.
Export answers the agent's export as is (`{"format": "voxagent-export-v2",
"soul", "memories", "tasks", "skills", "settings", "conversations", …}`).
Import takes such an export (conversations may be left out, and should be:
the agent takes at most 1 MB) and answers `{"imported": {"soul", "settings",
"memory", "memories", "tasks", "skills_added", "skills_updated"},
"skipped": ["…"]}`; a body that is not an export is `400` and never reaches
the agent. Your server's own key only. A Hermes agent has none: `502`.

### `DELETE /v1/agent/conversation`

Ends the shared conversation; the next turn starts a new one.
`{"ended": true}`, or `false` when there was none.

## Troubleshooting

The server log names the problem at startup and on each failed turn. Common
ones:

- **`Hermes is not reachable at …`.** The URL is wrong from where the server
  runs. In Docker, `127.0.0.1` is the VoxCtrl container itself: use the Hermes
  container's name on a shared network, or `host.docker.internal` for Hermes
  installed on the host. Check Hermes's own log shows its API server listening,
  and on which address.
- **`Hermes did not accept the key`.** `agent.api_key` must be Hermes's
  `API_SERVER_KEY` exactly. A key in a Hermes profile's `.env` belongs to that
  profile only.
- **`does not offer the Runs API`.** Hermes is too old. Run `hermes update`.
- **`is busy with other runs`.** Hermes's `max_concurrent_runs` is reached.
- **`took longer than 300 seconds`.** Raise `agent.timeout_secs`.
