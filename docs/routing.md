# Output Routing

**Crate:** `crates/voxctrl-routing/`

## Overview

VoxCtrl's routing system decouples *what you say* from *where it goes*. You define:

- **Output Commands** (`targets.toml`) — named delivery destinations
- **Hotkey Bindings** (`bindings.toml`) — which keys trigger which commands

> [!NOTE]
> Output Commands are called *targets* everywhere below the UI: the file is
> `targets.toml`, each block is `[[target]]`, bindings reference `target_id`,
> and the Tauri commands are `get_targets` / `save_targets`. Only the name the
> app shows you changed; nothing on disk did.

Both files are hot-reloaded when changed on disk.

---

## Output Commands

Defined in `~/.config/voxctrl/targets.toml`. Each `[[target]]` block describes one destination.

**Saying one by name.** Start dictation and say *"Hey Vox"* (or *"Vox Control"*; with the AI agent on and named, *"Hey"* and its name, such as *"Hey Carl"*), then the command's
name, then the text: *"Hey Vox, notes, remember to call the plumber"* (or *"Vox Control notes, remember to call the plumber"*) delivers
*remember to call the plumber* to the command named **notes**, whatever the
active hotkey was pointed at. Everything after the name is the payload. The full
matching rules — conversational lead-ins, fuzzy name matching, the overlay —
are under [`command` — Voice Command Router](#command--voice-command-router).

### Common Fields

| Field | Type | Default | Description |
|---|---|---|---|
| `id` | string | required | Unique identifier, referenced by bindings |
| `label` | string | required | The target's name — shown in the UI, and spoken to route dictation here through a `command` target (see [Voice Command Router](#command--voice-command-router)) |
| `also_say` | string[] | `[]` | Other phrases that name this target, such as `["goodnight", "good night"]` ("Also Say" in the target editor) |
| `words` | string | `"required"` | Whether something must be said after the name: `"required"`, `"optional"` or `"none"` (see [Commands without words](#commands-without-words)) |
| `delivery` | string | required | Delivery type (see below) |
| `strip_newlines` | bool | `false` | Replace newlines (`\n`) with spaces and strip carriage returns (`\r`). Honored by the `inject` and `command` targets |
| `skip_history` | bool | `false` | Never add what's dictated to this target to the History window ("Don't keep in history" in the target editor). A dictation sent to several targets is kept if any of them allows it |
| `processing` | object | (inherit) | Per-target post-processing overrides |
| `response_pipe` | string | null | FIFO path for TTS response output |

> [!NOTE]
> Two targets carry a conversation with an LLM. Use `chat` when the model is reachable
> over an OpenAI-compatible HTTP API; use `pipe` + `response_pipe` when you are driving a
> local agent process over FIFOs.

### Commands without words

*"Hey Vox, lock my screen"* has nothing after the command's name. `words` says
what that means ("Words After the Name" in the target editor, shown for the
`exec`, `http`, `webhook`, `mcp`, `socket`, `pipe` and `dbus` deliveries):

| `words` | "Hey Vox, *name*" | "Hey Vox, *name*, more words" |
|---|---|---|
| `"required"` (default) | Nothing is sent, and a notification says so | The words are delivered |
| `"optional"` | Runs with no words | The words are delivered |
| `"none"` | Runs | Not this command, so "lock the door" doesn't run a target named "Lock" |

With `"optional"` and `"none"`, a trailing "please", "now", "thanks" or "for me"
is not counted as words. A `"none"` target needs no `{text}`, and one bound to
its own hotkey ignores what is said. A command run by its name alone adds
nothing to History.

When a delivery other than typing fails, a notification names the command and
the reason.

### Delivery Types

#### `inject` — Keystroke Injection
Simulates typing into the currently focused window.

```toml
[[target]]
id = "default"
label = "Focused Window"
delivery = "inject"
```

Delivered text always ends with a single space, so consecutive dictations do
not run their last and first words together; text that already ends in
whitespace is left alone. The clipboard target does the same. Nothing appends a
newline.

By default the text is delivered as **one paste** (see [Pasting Dictation](./paste.md)):
VoxCtrl backs up your whole clipboard, puts the text on it, sends the paste
shortcut, and restores the clipboard. If the paste cannot be done — or
`features.paste_instead_of_typing` is off — the text is typed instead:

1. `wtype` (Wayland)
2. `xdotool type --clearmodifiers` (X11 / XWayland)
3. `SendInput` with `KEYEVENTF_UNICODE` (Windows, implemented in `voxctrl-winput`)

The paste shortcut is chosen for the focused window (Ctrl+V; Ctrl+Shift+V in
Linux terminals; Shift+Insert in Windows consoles) and can be forced with
`features.paste_shortcut`. Pasting is switched off on Linux Mint.

---

#### `clipboard` — System Clipboard
Copies text to the system clipboard. Does not paste.

```toml
[[target]]
id = "clipboard"
label = "Copy to Clipboard"
delivery = "clipboard"
```

---

#### `file` — File Append/Write
Writes text to a file on disk.

```toml
[[target]]
id = "notes"
label = "Meeting Notes"
delivery = "file"
file_path = "~/Documents/notes.md"
file_prefix = "- "        # Prepend to each entry
file_timestamp = true     # Prepend a timestamp (default: true)
file_timestamp_format = "%Y-%m-%dT%H:%M:%SZ"   # strftime pattern, UTC
file_mode = "append"      # "append" or "write" (default: "append")
```

With `file_timestamp` on, each line is prefixed with `[<timestamp>] `.
`file_timestamp_format` is a chrono
[strftime](https://docs.rs/chrono/latest/chrono/format/strftime/index.html)
pattern rendered in UTC — `%Y` year, `%m` month, `%d` day, `%H` hour, `%M`
minute, `%S` second, `%b` month name, `%a` weekday, `%p` AM/PM, `%Z` zone,
`%%` a literal percent; anything else is written as typed. The target editor
previews the pattern as you type and flags one it cannot render. A pattern that
is unusable at delivery time falls back to the default,
`%Y-%m-%dT%H:%M:%SZ`, with a warning — a bad format never costs you the
dictation.

---

#### `exec` — Shell Command
Runs a shell command. The transcribed text is passed as an argument.

```toml
[[target]]
id = "cmd"
label = "Custom Script"
delivery = "exec"
command = "/home/user/scripts/handle-voice.sh"
```

`{text}` in the command is replaced with the words; without it they become the
last argument. The rules:

- **No shell is started.** The line is split into a program and arguments
  first and the words are put in afterwards, so they stay inside one argument
  whatever they contain.
- **Quotes** (single or double) keep a path or value with spaces together:
  `"C:\Program Files\App\app.exe" {text}`. A backslash is an ordinary
  character. `~/` at the start of the program or an argument is your home folder.
- **In a web address** (`xdg-open https://example.com/?q={text}`) the words are
  percent-encoded.
- **No words, no argument.** With `words = "optional"` an argument that is only
  `{text}` is left out when nothing was said.
- **A shell script in quotes can't contain `{text}`.** `sh -c "echo {text}"`
  is refused, because the words would run as code. Pass them after the script:
  `sh -c 'echo "$0"' {text}`. The editor warns about any command that starts a
  shell.
- **Failures.** A command that can't be started, or that exits with an error
  within a second, counts as failed. One still running after that is left
  alone. Windows Explorer's exit code is ignored, since it reports an error
  even when it worked.

---

#### `open` — Open a Website, Folder or File
Opens something with the desktop's own program for it (`xdg-open` on Linux).

```toml
[[target]]
id = "search"
label = "Look Up"
delivery = "open"
open = "https://duckduckgo.com/?q={text}"

[[target]]
id = "downloads"
label = "Open My Downloads"
delivery = "open"
open = "~/Downloads"
words = "none"
```

`{text}` is only allowed in a web address, after the site's name, and is
percent-encoded, so spoken words can't choose a file, a program or a site.

---

#### `keys` — Press Keys
Presses a shortcut in the focused window. What is said is never typed.

```toml
[[target]]
id = "reopen_tab"
label = "Bring That Tab Back"
delivery = "keys"
keys = "ctrl+shift+t"
words = "none"
```

Modifiers (`ctrl`, `shift`, `alt`, `super`) come first, then one key: a letter,
digit, `f1`-`f12`, `enter`, `escape`, `tab`, `space`, `backspace`, `delete`,
`insert`, `home`, `end`, `pageup`, `pagedown`, an arrow (`left`, `up`, …),
`printscreen`, punctuation as written (`ctrl+-`), or a media key (`mute`,
`volumeup`, `volumedown`, `playpause`, `nexttrack`, `previoustrack`). Spaces
separate shortcuts pressed one after another: `ctrl+k ctrl+s`.

The keys are sent the way a paste is ([Pasting Dictation](./paste.md)), so on
GNOME and KDE under Wayland the desktop asks once for permission. There, and
with `ydotool`, keys go by their position on a US keyboard, so on another layout
a letter can come out as a different one.

---

#### `system` — System Control
Sound, media, the screen lock and screenshots, without a script.

```toml
[[target]]
id = "hush"
label = "Hush"
delivery = "system"
system_action = "mute"
words = "none"
```

| `system_action` | Linux | Windows |
|---|---|---|
| `mute`, `volume_up`, `volume_down` | `wpctl`, else `pactl`, else the media key | Media key |
| `set_volume` (say 0 to 100, in digits or words) | `wpctl`, else `pactl` | Volume keys, to the nearest 2 |
| `play_pause`, `next_track`, `previous_track` | `playerctl`, else the media key | Media key |
| `lock_screen` | `loginctl`, else `xdg-screensaver` | Windows' own lock |
| `screenshot` | `spectacle`, `gnome-screenshot` or `flameshot` | Win+Shift+S |

In the editor these types, and the two below, set `words` themselves. In a hand-written file,
add `words = "none"` for a command that is only its name.

#### `answer` — Answer a Question
VoxCtrl answers the question itself, out loud, on the overlay's card, or both.
Nothing leaves the computer.

```toml
[[target]]
id = "disk"
label = "How much disk space is left"
delivery = "answer"
question = "disk_space"
answer_mode = "both"      # Default: "both"; or "speak" or "show"
words = "none"
```

| `question` | The answer |
|---|---|
| `time`, `date`, `week_number` | From the computer's clock; the time is written the way your system does (3:05 PM or 15:05) |
| `battery` | Percent, and whether it is plugged in |
| `disk_space` | Free and total space on the disk your home folder is on |
| `memory`, `uptime` | Memory in use; time since the last start |
| `ip_address` | The address other devices on your network reach this computer at |
| `selection` | Reads back the text selected in the focused window (not in terminals) |
| `commands` | "What can I say?": opens the list of everything you can say, also in the tray menu |

Speaking needs Text-to-Speech turned on; without it the answer is shown, also
with `answer_mode = "speak"`. While your AI agent has the card, the answer comes
as a notification.

---

#### `routine` — Run Several Commands
Runs other output commands in order, about half a second apart.

```toml
[[target]]
id = "movie"
label = "Movie mode"
delivery = "routine"
words = "none"

[[target.steps]]
target = "set-volume"     # The id of the command
text = "60"               # What to say to it, for a command that takes words

[[target.steps]]
target = "full-screen"
```

A step that fails doesn't stop the ones after it; a notification says which it
was. A routine can't contain another routine or a Voice Command Router. Settings
won't delete a command while a routine uses it.

---

---

#### `http` — HTTP POST
POSTs the text as a JSON body to an HTTP endpoint.

```toml
[[target]]
id = "api"
label = "My API"
delivery = "http"
http_url = "http://localhost:8080/voice"
http_method = "POST"      # Default: "POST"
```

Request body:
```json
{"text": "transcribed text here"}
```

Optional: `http_headers` (table) and `http_json_template` (JSON value).

---

#### `webhook` — Signed HTTP POST
Like `http` but uses `webhook_url` and adds an HMAC-SHA256 signature header.

```toml
[[target]]
id = "secure_hook"
label = "Signed Webhook"
delivery = "webhook"
webhook_url = "https://example.com/hook"
webhook_secret = "your-shared-secret"
```

Adds header: `X-VoxCtrl-Signature: sha256=<hex>`

Optional: `webhook_json_template` (JSON value) to customize the payload shape.

Verify on your server:
```python
import hmac, hashlib

def verify(payload: bytes, secret: str, signature: str) -> bool:
    expected = 'sha256=' + hmac.new(
        secret.encode(), payload, hashlib.sha256
    ).hexdigest()
    return hmac.compare_digest(expected, signature)
```

---

#### `socket` — Unix Domain Socket or TCP
Sends text (newline-terminated) to a socket.

```toml
[[target]]
id = "sock"
label = "Unix Socket"
delivery = "socket"
socket_unix = "/tmp/myapp.sock"   # Unix domain socket path

# OR for TCP:
socket_host = "127.0.0.1"
socket_port = 9000
```

---

#### `pipe` — Named FIFO
Writes to a named FIFO pipe.

```toml
[[target]]
id = "fifo"
label = "FIFO Output"
delivery = "pipe"
pipe_path = "/tmp/voice.fifo"
```

---

#### `dbus` — DBus Signal
Emits the text as a `text_injected` signal on the `ai.voxctrl.Dictation` interface.

```toml
[[target]]
id = "dbus"
label = "DBus Output"
delivery = "dbus"
dbus_signal = "text_injected"   # Optional: override signal name
```

---

#### `mcp` — MCP Response Queue
Enqueues the text as a response to a pending `transcribe_voice` tool call from an MCP client.

```toml
[[target]]
id = "mcp_out"
delivery = "mcp"
mcp_path = "/run/user/1000/voxctrl-mcp.sock"   # Optional; defaults to VoxCtrl's own server
mcp_tool = "transcribe_voice"        # Optional tool name hint
```

---

#### `speak` — Speak Text Aloud (TTS)
Plays the transcribed text aloud via the globally configured Text-to-Speech (TTS) engine. This works offline and does not require an active MCP client or server to be enabled.

```toml
[[target]]
id = "tts_out"
label = "Read Transcription Aloud"
delivery = "speak"
```

---

#### `command` — Voice Command Router
Dynamically routes dictated text to other targets based on spoken trigger phrases.

```toml
[[target]]
id = "cmd_router"
label = "Voice Command Router"
delivery = "command"
```

On a new install the first-run wizard creates this target, named "Command", and
binds the first hotkey to it. Until a second target exists it behaves exactly
like `inject` — a transcription with no trigger keyword in it falls through to
typing into the focused window — so voice command routing works the day another
target is added, with no re-binding.

**How Voice Command Routing Works:**
- **Trigger Keyword**: Listens for `"Vox Control"` (case-insensitive, also `VoxCtrl`, `vox ctrl`, `vox-ctrl`) and for "Hey" and the AI agent's name: `"Hey Vox"` (also `Hey, Vox`, `Hey-Vox`, trailing punctuation like `Hey Vox:`) while the agent is off or has no name, `"Hey Carl"` once it is on and named Carl. "Hey Vox" then stops being a trigger and "Vox Control" stays one. "Hey Carl" counts only at the start of the dictation, after at most a lead-in like "okay". See [Talking to an AI agent → The agent's name](./agents.md#the-agents-name).
- **Mis-hearing Tolerance**: A wake word the recogniser got slightly wrong is still recognised — `"box control"`, `"walks control"`, `"hey fox"` and similar near-misses. Unlike the exact keywords above, which are found anywhere in the transcript, these are only looked for in the opening few words, where a wake word actually is; and past the very first word the match has to be closer, so ordinary speech like *"I lost control"* is not mistaken for one. A mis-heard wake word therefore still works behind a lead-in the recogniser wrote in (*"Okay, hey Fox, notes buy milk"*), which engines differ in emitting.
- **Target Resolution**: Matches spoken target names against all configured target IDs and Labels (case-insensitively). Longest candidate target names take precedence (e.g. `"Personal Notes"` is matched before `"Notes"`).
- **Conversational Lead-in Support**: Supports natural lead-in command phrases between the trigger keyword and the target name, such as *"Hey Vox, send this to my notes. I love you."*, *"Hey Vox, add this to my personal notes, help"*, *"Vox Control put this into my Notes: hello"*, or *"Hey, Vox, send us to my notes. I love you."*.
- **Payload Extraction**: Strips transition punctuation (`.`, `:`, `,`, `;`) and connector words (`saying`, `that`, `with text`) and routes the remaining text payload to the matched target.
- **Command UI Overlay**: When a voice command trigger is matched and executed, VoxCtrl automatically displays a temporary purple/indigo HUD overlay pill displaying the command name and text payload summary for a configurable duration (default: 3 seconds).
- **Auto-Trigger Detection**: Dictating with the `"Hey Vox"` or `"Vox Control"` keyword (e.g. *"Hey Vox, notes Help me!"* or *"VoxCtrl notes Help me!"*) automatically activates voice command routing and surfaces the overlay pill regardless of whether the active hotkey target is set to `command` or `inject`.
- **Fallback**: If no trigger keyword is spoken or if no target matches, it falls back to direct text injection into the active application (identical to the `inject` target). With the AI agent on, "Hey Carl" (or "Hey Vox") followed by something that names no target goes to the agent instead.
- **One set of rules**: the matching is the `voxctrl-commands` crate, shared with VoxCtrl Keys ([Voice commands](./voice-commands.md)).

---

#### `chat` — Chat with LLM (Hermes, OpenAI-compatible, Vox AI)

Sends each dictation as a turn in an ongoing conversation to an OpenAI-compatible
`/v1/chat/completions` endpoint — Hermes, Ollama, llama.cpp, LM Studio, vLLM, or a
remote provider — and surfaces the model's reply. Before 1.0.50 the editor called
it "Chat with a Local LLM"; the model need not be local.

**Vox AI.** With `chat_provider = "voxai"` ("Who answers: Vox AI" in the editor)
the dictation goes to your [Vox AI Agent](agents.md) instead, in the same
conversation as "Hey Carl", and the agent's own settings decide how the reply is
spoken or shown; every other `chat_*` field is ignored and the editor hides them.
Vox AI is the account's agent, so this needs a signed-in subscriber with **Use
the VoxCtrl service** on, and Agent commands on, even though your own agent
needs no account (pick "Hermes or another OpenAI-compatible server" for that);
otherwise the delivery fails and a notification says what to turn on. "Write …"
said to such a target types the rest at the cursor, as it does for the agent.
A tap (toggle or double-tap) binding to such a target, with **Keep listening
after "send"** on, is a hands-free conversation from its first word: "send" or
(with **End my turn after a pause**) a pause sends each turn while the mic
stays on, as "Hey Carl, …" does ([Voice commands](voice-commands.md#talking-with-the-agent-hands-free)).

```toml
[[target]]
id = "vox"
label = "Vox"
delivery = "chat"
chat_provider = "voxai"
```

Unlike `http`, this target **reads the response** and **remembers the exchange**, so the
model keeps its context across turns. This makes VoxCtrl a voice front end for the same
API that Open WebUI talks to.

```toml
[[target]]
id = "hermes"
label = "Hermes"
delivery = "chat"
chat_url = "http://localhost:8080"          # /v1 suffix optional
chat_model = "hermes-4-14b"
chat_system_prompt = "You are a concise voice assistant. Answer in one or two spoken sentences."
chat_reply_mode = "speak"                    # speak | inject | clipboard | none
chat_max_history = 20                        # messages sent per turn; 0 = whole conversation
chat_timeout_secs = 120
chat_reset_phrase = "new conversation"       # optional; clears history instead of asking
# chat_api_key = "sk-..."                    # optional; usually unnecessary locally
```

| Field | Type | Default | Description |
|---|---|---|---|
| `chat_provider` | string | `"openai"` | `openai` (Hermes or any OpenAI-compatible server) or `voxai` (the Vox AI Agent; the fields below are not used) |
| `chat_url` | string | required | Server base URL. A missing `/v1` suffix is added automatically |
| `chat_model` | string | required | Model id as reported by `GET /v1/models` |
| `chat_api_key` | string | null | Sent as `Authorization: Bearer …` when set |
| `chat_system_prompt` | string | null | Prepended to every request; never trimmed from the window |
| `chat_max_history` | int | `20` | Most recent messages sent per turn. `0` sends everything |
| `chat_timeout_secs` | int | `120` | Per-request timeout — local models can be slow to first token |
| `chat_reply_mode` | string | `"speak"` | `speak`, `inject`, `clipboard`, or `none` |
| `chat_reset_phrase` | string | null | Saying this clears the conversation instead of sending it |

**Conversation lifetime.** History is held in memory, keyed by target id, and survives
saving settings (which rebuilds every target). It is cleared by the spoken reset phrase,
by the *Reset conversation* button in the target editor, or by restarting VoxCtrl. It is
never written to disk.

**Reply handling.** `speak` requires TTS to be enabled under Settings → TTS. `inject`
types the reply into the focused window and honours the target's `strip_newlines`
setting. `none` runs the conversation without surfacing replies.

**Failure behaviour.** If the request fails, times out, or returns an empty completion,
the unanswered turn is rolled back so it is not resent on the next dictation.

> [!TIP]
> Point `chat_url` at whatever base URL you gave Open WebUI. If Open WebUI can reach the
> server, so can this target — use its model list to find the exact `chat_model` id, or
> press **Fetch models** in the target editor.

---

### The command library

**Settings → Output Commands → Browse the Library** lists ready-made output
commands. Adding one asks for the phrase to say and any setting it needs (a
folder, a language), can run it once with **Try it now**, and then saves an
ordinary `[[target]]` that can be edited like any other. Only commands for the
system VoxCtrl runs on are shown, and a phrase another command already uses is
refused.

Each command is one file, `library/commands/<category>/<id>.json`, built into
the app:

| Field | Meaning |
|---|---|
| `title`, `about` | What the list shows |
| `say` | Phrases, best first; the first becomes the command's name |
| `sample` | Example words after the name; left out when it takes none |
| `tags` | Extra words the search finds it by |
| `platforms` | `linux`, `windows`; both when left out |
| `needs` | Per system, groups of programs; one of each group must be installed |
| `settings` | What to ask for: `key`, `label`, `value` or `example`, `hint`, `options`, `kind` (`number` or `name`), `from` (`ai_server`, `ai_model`: start as what is set under OpenAI API) |
| `target` | The output command, with `{{key}}` where a setting goes. A routine's `steps` name other library commands, which are added with it |

`crates/voxctrl-routing/src/library_check.rs` fails the build's tests when a
command breaks a rule: spoken words only as text in a file, message, search or
single argument; no shell; only reviewed programs; no setting that could add
arguments to a command line; AI helpers only through the person's own server,
with the reply used as text; and every phrase, with the whole library added at
once, has to reach its own command. A new category also needs a line in
`src/lib/Settings/command-library.ts`.

### Per-Target Processing

Each target can override global post-processing settings. All fields are optional (`null` = inherit global config). Snippet expansion is not among them — snippets always apply, and are switched off only by defining none.

```toml
[[target]]
id = "code_editor"
label = "Code Editor"
delivery = "inject"

[code_editor.processing]
code_mode = true
remove_fillers = false
spoken_punctuation = true
auto_format_lists = false
```

> [!NOTE]
> LLM post-processing parameters (`openai_enabled`, `openai_model`, `openai_mode`, `openai_prompt`, `openai_system_prompt`) are defined per-hotkey binding in `bindings.toml` (or via the Hotkeys UI tab) instead of per-target. This allows you to apply different LLM rewriting styles (e.g. formal, bullet-points) using different hotkeys targeting the same destination. The model is served over the OpenAI API (configured under Settings → OpenAI API). The field names use the `openai_` prefix; the legacy `ollama_` names are still accepted for backwards compatibility.

---

## Hotkey Bindings

Defined in `~/.config/voxctrl/bindings.toml`. Each `[[binding]]` block maps a key combo + gesture to one or more targets.

### Fields

| Field | Type | Default | Description |
|---|---|---|---|
| `id` | string | required | Unique identifier |
| `label` | string | `""` | Display name in UI |
| `keys` | string[] | required | Key names (evdev format, on every platform). Any number of modifiers plus exactly one regular key — see [Hotkeys](hotkeys.md#what-can-be-a-shortcut) |
| `gesture` | string | required | `"hold"`, `"toggle"`, `"double_tap"`, or `"double_tap_hold"` |
| `target_ids` | string[] | required | Ordered list of targets to route to |
| `target_id` | string | | Single target (legacy; resolved if `target_ids` is empty) |
| `hold_threshold_ms` | integer | `200` | Minimum hold / double-tap-hold duration in ms |
| `tap_ms` | integer | `300` | Longest gap between the first tap's release and the second tap's press, in ms |
| `disabled` | bool | `false` | Disable without removing |

### Gesture Types

| Gesture | Behavior |
|---|---|
| `hold` | Recording starts on press, stops on release |
| `toggle` | First press starts, second press stops |
| `double_tap` | Two taps within `tap_ms` toggle a session. Starts on the second press, unless a `double_tap_hold` shares the same keys — then it resolves on the release, to tell the two apart |
| `double_tap_hold` | Double-tap and keep held on the second press (`hold_threshold_ms` before recording starts). Releasing always stops it; a 2-minute timeout is a backstop for a release that never arrives |

`chord` was removed — see [Hotkeys → Migrating from `chord`](hotkeys.md#migrating-from-chord). Existing bindings load as `hold` automatically.

### Key Names (evdev format)

Common keys:
- `KEY_LEFTMETA` — Left Super/Windows key
- `KEY_LEFTCTRL` — Left Ctrl
- `KEY_LEFTSHIFT` — Left Shift
- `KEY_LEFTALT` — Left Alt
- `KEY_SPACE` — Space bar
- `KEY_F1`–`KEY_F12` — Function keys
- `KEY_A`–`KEY_Z` — Letter keys
- `KEY_ESCAPE` — Escape key

### Example bindings.toml

```toml
[[binding]]
id = "dictate_hold"
label = "Dictate to Cursor (Hold)"
keys = ["KEY_LEFTMETA", "KEY_SPACE"]
gesture = "hold"
target_ids = ["default"]

[[binding]]
id = "dictate_notes"
label = "Dictate to Notes File"
keys = ["KEY_LEFTCTRL", "KEY_LEFTSHIFT", "KEY_N"]
gesture = "toggle"
target_ids = ["notes", "clipboard"]   # Routes to both sequentially

[[binding]]
id = "quick_copy"
label = "Copy to Clipboard"
keys = ["KEY_LEFTMETA", "KEY_V"]
gesture = "double_tap"
target_ids = ["clipboard"]
tap_ms = 300

[[binding]]
id = "double_tap_hold_dictate"
label = "Double-Tap & Hold to Dictate"
keys = ["KEY_LEFTMETA", "KEY_SPACE"]
gesture = "double_tap_hold"
tap_ms = 300
hold_threshold_ms = 200
target_ids = ["default"]

[[binding]]
id = "toggle_dictate"
label = "Toggle Dictation"
keys = ["KEY_LEFTCTRL", "KEY_LEFTMETA", "KEY_SPACE"]
gesture = "toggle"
target_ids = ["default"]
```

### Multi-Target Routing

When `target_ids` contains multiple entries, VoxCtrl delivers to each target **sequentially** in the listed order after a single recording session. This lets you, for example, inject text into a window AND log it to a file simultaneously.

### Superset Shadowing

If binding A's keys are a proper subset of binding B's keys (e.g. `META+SPACE` vs `CTRL+META+SPACE`), and both are pressed, only binding B fires. This prevents shorter combos from accidentally triggering when a longer combo is intended.

Shadowing is resolved when a key goes *down*. Releasing `CTRL` part-way through a `CTRL+META+SPACE` gesture therefore does not start a `META+SPACE` recording.

---

## Router Logic

`OutputTargetRouter::route(text, target_id, targets)`:

1. Look up target by `target_id` from the in-memory cache
2. Apply per-target `processing` overrides (inheriting globals for null fields)
3. Build delivery payload (single-line flattening, trailing space, prefix, timestamp)
4. Dispatch to the appropriate delivery handler
5. On error (socket unavailable, file unwritable, etc.), log the failure and continue — never crashes or drops the UI

The router is hot-reloadable: `save_targets()` via IPC updates both the TOML file and the in-memory cache, and spawns any new FIFO response pipe listeners.
