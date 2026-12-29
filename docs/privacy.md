# Privacy & Security

This page answers one question: **what can VoxCtrl actually see, and what does installing it change about your machine?**

Everything below describes what the code does, with pointers to where it does it, so you can check rather than take our word for it.

---

## The short version

| Question | Answer |
|---|---|
| Can VoxCtrl read what I type in other applications? | **No.** Your desktop delivers shortcuts; VoxCtrl is never given keystrokes. |
| Does installing it grant any process new access to my keyboard? | **No.** No udev rule, no `input` group, nothing. |
| Does my audio leave the machine? | **No by default.** Audio only leaves your machine if you explicitly configure the Remote Speech Engine pointing to an external or LAN server. |
| Does it keep what I dictate? | **In memory only, by default**, shown in the History window (tray menu → History), and gone when VoxCtrl quits. Keeping it across restarts is opt-in and encrypted. [Details](#dictation-history). |
| Does it send telemetry or analytics? | **No.** Nothing about you or your machine is transmitted unless you file a bug report and press Send — see [Bug reports](#bug-reports). |
| Does it phone home at all? | **Only to check for updates, and on its own only if you turn that on.** By default VoxCtrl asks GitHub only when you press "Check for updates." Automatic checks are off until you enable them, and never run on a package-manager install. The request carries no identifiers, nothing about you. [Details](#network). |
| Can I send you diagnostics when something breaks? | **Yes, if you choose to.** Settings → Bug Report shows you the whole report before it goes anywhere. [Details](#bug-reports). |
| Does it need root? | **No.** Administrator rights are requested once, optionally, to install packages. |
| Can I verify all this? | Yes — see [Verifying it yourself](#verifying-it-yourself). |

---

## Keystrokes

VoxCtrl needs to know when you press your dictation shortcut. There are two ways an app can learn that on Linux, and they are not equivalent.

### What VoxCtrl does: ask the desktop

VoxCtrl identifies itself to the portal as `ai.voxctrl.app` and registers its shortcuts with `org.freedesktop.portal.GlobalShortcuts`. Your desktop compositor grabs the keys and sends VoxCtrl a D-Bus signal — `Activated` or `Deactivated`, carrying a shortcut ID — when one fires.

That signal is the entire input. VoxCtrl does not receive, and cannot request, anything about keys it did not register. There is no filtering step to trust and no policy to get wrong: the data never arrives.

The internal event type says the same thing (`crates/voxctrl-hotkeys/src/gestures.rs`):

```rust
pub struct GestureEvent {
    pub binding_id: String,
    pub binding_label: String,
    pub target_id: String,
    pub kind: GestureKind,   // Start | Stop
}
```

No key names. No timing of individual presses. Nothing about what you typed. This is the only hotkey data that reaches the rest of the app, and the only thing the UI layer ever sees.

On KDE Plasma, the portal accepts these shortcuts but leaves them disabled in System Settings until you tick a box and press Apply — an upstream KDE bug, not a VoxCtrl privacy question. See [KDE registers shortcuts disabled by default](hotkeys.md#kde-registers-shortcuts-disabled-by-default).

### What VoxCtrl deliberately stopped doing: reading `/dev/input`

Earlier versions read `/dev/input/event*` directly, which requires a udev rule tagging input devices with `uaccess`:

```
SUBSYSTEM=="input", KERNEL=="event*", TAG+="uaccess"
```

VoxCtrl's installer wrote that rule. It is not narrow. It grants **every process running as you** the ability to read **every keystroke on the system** — your sudo password, your browser, your password manager — for as long as the rule exists. Not just VoxCtrl: a compromised npm postinstall script, any Electron app, any shell one-liner.

systemd's own defaults (`/usr/lib/udev/rules.d/70-uaccess.rules`) grant `uaccess` on input devices to joysticks and nothing else, precisely to prevent this. VoxCtrl was overriding a deliberate security decision, on the user's behalf, during a first-run wizard.

**It no longer does.** VoxCtrl never writes that rule, never runs `usermod -aG input`, and offers no button that does either. If your desktop has no shortcuts portal, VoxCtrl says so at launch and explains the trade-off rather than quietly widening access. Two tests fail if this regresses:

- `the_privileged_script_never_touches_input_permissions` (`src-tauri/src/installer.rs`)
- `never offers to grant keyboard access` (`tests/svelte/SetupWindow.test.ts`)

### The fallbacks, and being honest about them

If your desktop provides no portal, VoxCtrl reads keys itself: X11 raw key
events (XInput2) where there is an X server, and `/dev/input/event*` only where
your system already lets this process do so. In either mode every keystroke does
pass through the process.

The X11 backend needs no permission at all — any X client may ask the server for
raw key events — so it is what a stock Cinnamon, MATE or Xfce desktop uses. That
makes it *easier* to reach than the evdev fallback, not more private: it sees
exactly as much. It is chosen over evdev because it asks the user for nothing,
and it is ranked below the portal for precisely this reason.

VoxCtrl does not hide this. The Hotkeys tab and the setup window both say so in plain language, and `is_private` is false throughout the status API. What it does *not* do in that mode:

- log key names (the reader has no logging on the key path)
- store them (key names are transient `String`s and a small set of held keys)
- send them anywhere (they never cross into the UI layer, and no network path can reach them)
- read mice, touchpads or tablets (only devices that look like keyboards are opened; on X11 only key events are selected)
- read its own injected keystrokes (synthetic devices — `uinput`, `XTEST`, anything named "virtual" — are always skipped, by name on evdev and by `sourceid` on X11)

If you would rather it never happened at all, a desktop that implements the portal avoids it entirely — as does the native Cinnamon/MATE shortcut route, where the desktop holds the grab and VoxCtrl reads nothing. See [Hotkeys](hotkeys.md#linux--x11-raw-key-events-xinput2).

### Sending keys: the paste shortcut

Receiving keys and *sending* them are different things, and this section is
about sending. To paste a dictation VoxCtrl presses a shortcut (Ctrl+V) in the
focused window, and while doing so it handles your clipboard:

- **The clipboard backup** holds everything you had copied — passwords from a
  password manager included — in memory, for about a second, so it can be put back.
  It is never written to disk, logged, or sent anywhere. The dictation itself is
  marked so clipboard managers and cloud clipboard history skip it
  (`x-kde-passwordManagerHint`, `ExcludeClipboardContentFromMonitorProcessing`,
  `CanIncludeInClipboardHistory`).
- **"Scratch that"** checks what it is about to delete by selecting as many
  characters as your last dictation had and having the application copy them. The
  copy is compared in memory and dropped, and your clipboard is put back. A
  clipboard manager may keep that copy, because the application makes it. The last
  20 dictations typed are remembered in memory for this, never on disk.
- **Editing selected text** ("Hey Vox, make this shorter") reads the selection
  the same way, only when you ask for a change, and sends it to your agent for
  that turn. A clipboard manager may keep that copy too. The old text is
  remembered in memory with the last 20, so "scratch that" can put it back.
- **Wayland (GNOME, KDE)** has no way for a program to press keys on its own. VoxCtrl
  uses the desktop's `RemoteDesktop` portal, which shows **your desktop's own
  permission dialog** on first use. The grant lets VoxCtrl *send* key events; it
  does **not** let it read your keyboard (the portal has no such call — VoxCtrl
  never receives key events from it). The grant is remembered in
  `~/.config/voxctrl/portal-keyboard-token` and can be revoked in your desktop's
  settings. Declining it costs only the ability to paste into native Wayland windows.
- **Live transcript text** (an optional feature of some custom overlays) puts
  the words you are saying on screen while you speak, which is visible in screen
  shares and recordings. It runs only when the active overlay opts in; see
  [Overlay UI](./overlays.md#live-transcript-text).

See [Pasting Dictation](./paste.md).

### Windows

Windows offers no portal equivalent; a low-level keyboard hook (`WH_KEYBOARD_LL`) is the only mechanism for application-defined global shortcuts. That hook sees all keystrokes. The same handling applies: nothing logged, nothing stored, nothing transmitted.

`is_private` is false on Windows, and the Hotkeys tab says which keys pass through VoxCtrl rather than showing the padlock it shows for the portal. That was not always true: until v0.5.0 the status API grouped the Windows hook with the portal, so the UI would have claimed VoxCtrl did not read the keyboard while the hook read all of it. No release shipped a Windows build in that state — the Windows job was disabled in the release matrix — but the claim was in the code, and it is worth being explicit that it is gone.

Two further properties follow from how the hook works rather than from anything VoxCtrl chose:

- It never sees the **secure desktop** — the UAC prompt, the lock screen, Ctrl+Alt+Del. Nothing typed there reaches VoxCtrl, and shortcuts do not fire there either.
- It does not receive keys destined for a **more-privileged process**. If you run something elevated, VoxCtrl sees nothing you type into it (and cannot dictate into it either).

VoxCtrl also ignores its own synthesised keystrokes: every event it generates carries a marker in `dwExtraInfo`, and the hook skips those, so dictated text is never re-read as input.

---

## Audio

- The microphone is opened when a gesture starts recording and closed when it stops. It is not held open in between.
- For all local backends (`whisper.cpp`, `Moonshine`, `Parakeet TDT`), audio is transcribed 100% on your machine. No audio is ever uploaded anywhere.
- **Remote Speech Engine ("Bring Your Own Voice Engine")**: If you explicitly configure `backend = "remote-openai"`, captured audio is encoded as a 16 kHz 16-bit mono WAV payload and transmitted via HTTP POST multipart request solely to the destination endpoint URL you configure (such as a server on your local network or a cloud API).

The other destination for network traffic is one you configure: `http`, `webhook`, `chat` and `mcp` targets send **transcribed text** to wherever you point them, and LLM post-processing sends text to the endpoint you configure. Those are opt-in, per-target, and visible in `targets.toml`. Audio itself is never sent by any target.

---

## Network

VoxCtrl has no telemetry, no analytics, and no automatic crash reporting.
Nothing is ever sent about what you dictate, what you type, what you have
installed, or who you are.

Every request it makes happens because you asked for it — including the
update check, which runs on its own only once you have turned automatic checks
on:

| Trigger | Destination | Sends |
|---|---|---|
| Pressing "Check for updates" (Settings → General, the tray, or the `CheckForUpdate` D-Bus method) | `api.github.com/repos/JRufer/VoxCtrl/releases/latest`, plus `.../releases?per_page=30` when a newer version exists (for the change log) | A `User-Agent` of `VoxCtrl/<version>`. Nothing else. |
| Automatic update checks — **off by default**; once you turn them on, about a minute after launch and then once a day | The same two URLs | The same, and nothing else |
| Installing an offered update | `github.com` release download (the file and its `.minisig` signature) | Nothing beyond the request for the files |
| Downloading a speech model | HuggingFace / the model host, on demand | Nothing beyond the request for the file |
| Downloading a TTS voice | HuggingFace / the Piper voice host, on demand | Nothing beyond the request for the file |
| Remote Speech Engine transcription (`backend = "remote-openai"`) | The speech-to-text endpoint you configured (LAN server or API) | 16 kHz mono WAV audio recorded during the gesture |
| LLM post-processing | The OpenAI-compatible endpoint you configured | The transcribed text |
| Talking to an AI agent — **off by default**; only what follows "Hey Vox" and the agent's name, a reply inside the on-screen reply window, or a yes/no to an approval ([Talking to an AI agent](./agents.md)) | Your VoxCtrl server, or the agent address you configured | The transcribed message. With a server, also a request every 20 seconds for turns said from your other devices (it carries this app's client id and nothing else) |
| Opening an encrypted session with a hosted agent such as Vox AI, to check what the server runs ([Attestation](./agents.md#attestation)) | `api.trustedservices.intel.com` and `certificates.trustedservices.intel.com` (Intel's certificates and revocation lists); from 1.0.68 also `raw.githubusercontent.com` (the signed list of approved server builds, at most twice a day unless the server runs an unknown build) | Nothing beyond the requests for these public files. Intel's name the server's processor family. Nothing about you, your account or what you say |
| Signing in to a VoxCtrl account (Settings → Account), and while signed in a check about every 6 hours ([account.md](./account.md)) | The account server you entered (`https://`) | Your username and password once at sign-in, with a device name (`VoxCtrl on <hostname>`); afterwards only the session token. In hosted mode, dictation, speech and agent turns go to the service the account names, as in the rows above |
| `http` / `webhook` / `chat` / `mcp` targets | The destination you configured | The transcribed text |
| Pressing **Send report** in Settings → Bug Report | The bug-report relay, or GitHub if you choose that route | The report you were shown first — see [Bug reports](#bug-reports) |

### The update check, in full

VoxCtrl does not check for updates on its own unless you ask it to.
**Check for updates automatically** in Settings → General (also offered, unticked,
on the setup wizard's last page) is off by default, and configs from before it
existed are not opted in — not even ones that still carry the old `auto_check`
key from 0.6.3 and earlier. When it is on, VoxCtrl checks about a minute after
it starts and then once a day, and tells you about a new release once, with a
notification and a tray menu item, never while you are dictating. It installs
nothing by itself.

Pressing "Check for updates" (or the automatic check, once enabled)
sends a plain unauthenticated `GET` for the public release listing — the same
URL anyone can open in a browser. When a newer version exists, one more `GET`
for the recent release list fetches the change log for every version between
yours and the latest. There is no request body, no cookie, no
account, no install ID, and no way for it to carry one: GitHub is told which
version of VoxCtrl is asking (because the API requires a `User-Agent`) and
nothing more. What comes back is the release's tag, notes and file list, which
is what the update window shows you. Nothing is downloaded or installed unless
you press **Update and restart**. A downloaded update is then checked against the
SHA-256 checksum GitHub publishes for it and — in a release build — against the
release signature made by VoxCtrl's release workflow, before it replaces
anything. A file that is not signed with VoxCtrl's key is never installed. See
[release signing](release-signing.md).

On a distro-packaged install (anything under `/usr`, `/opt` or `/nix/store`,
which covers the AUR package), "Update and restart" is unavailable — VoxCtrl
detects that its files belong to a package manager and points you at it instead
of overwriting them — and the automatic check never runs at all, whatever the
setting says: your package manager decides when you update. The same goes for a
development build. See `InstallKind::checks_automatically` in
`crates/voxctrl-update/src/install.rs`.

Once the app and its models are on disk, VoxCtrl runs fully air-gapped.

**The code:** `crates/voxctrl-update/` is the whole of it — about 400 lines,
with no dependency on the rest of the app. `release.rs` builds the (at most two) requests,
`apply.rs` downloads and checks the digest, `signature.rs` checks the release
signature, `src-tauri/src/updater.rs` is the check commands, the
automatic schedule, and what they show.

---

## Recording notes

[Recording notes](recording-notes.md) starts only when you ask for it, and the
tray menu and the overlay show it while it runs. The audio is only ever in
memory and is dropped as it becomes text, where your dictation does. The text
goes to your agent to have the notes written. The transcripts and notes are
kept in `~/.local/share/voxctrl/notes`, readable by your user only but **not
encrypted**, until you delete them. Nothing that was said is logged.

---

## To-dos, conversations and skills on a schedule

Your hosted agent's service keeps your to-dos and what was said to it, not this
computer: the [To-dos and Conversations tabs](daily.md) fetch them each time
and store nothing. Searching conversations happens on this computer. You can
delete a conversation, or have the service keep all of them for less time.

A skill runs by itself only after you turned on **Run on this computer**, and
sends the agent no more than its name. A notification then shows the start of
the answer, which others may see on your screen. Only which skill last ran when
is written down here.

---

## Synced words

Your custom dictionary stays on this computer unless you turn on **Sync with my
account** ([Synced words](synced-words.md)). Then the whole list goes to your
hosted agent's service, which keeps it encrypted with your account's key, for
your other devices. It is not shown to the model. A copy of the list as last
synced is kept beside your settings (`words.json`) while it is on. The log says
only how many words there are.

---

## Dictation history

The History window (tray menu → History) lists your recent dictations so you can copy one, type it
again or send it to another target. People dictate things they wouldn't want
written down, so the history is built to leave as little behind as possible:

- **Memory only, by default.** History is kept inside the running VoxCtrl
  process: at most 50 dictations, none older than 24 hours (both adjustable),
  and none of it is written anywhere. Quit VoxCtrl and it is gone.
- **Keeping it between restarts is opt-in, and encrypted.** Turn on *Keep
  history between restarts* and the history is saved to
  `~/.local/share/voxctrl/history/history.bin`, encrypted with
  XChaCha20-Poly1305. The file is created owner-only (`0600`, in a `0700`
  folder) and replaced atomically, so no half-written copy is left around.
  Its 256-bit key is never stored beside it: on Linux it lives in your
  desktop keyring (KWallet or GNOME Keyring, through the Secret Service API,
  as "VoxCtrl dictation history key"); on Windows it is protected with
  Windows data protection (DPAPI), which only your Windows account can undo.
  Another program that copies the file gets ciphertext.
- **No keyring, no file.** If the keyring isn't available or you dismiss its
  prompt, VoxCtrl refuses to save the history rather than saving it
  unencrypted, turns the setting back off and says why. History stays in
  memory.
- **Turning it off cleans up.** Switching *Keep history between restarts* off
  deletes the file and removes the key from the keyring. Switching history
  off entirely also clears what's in memory. *Clear all* and each entry's
  *Delete* apply to the file too.
- **Per target.** Tick *Don't keep in history* on any output target (say, one
  that fills in a password manager or posts to a private chat), and what you
  dictate to it is never added.
- **Not in the logs.** VoxCtrl logs how many words a transcription had, never
  the words. (Releases before 0.8.5 logged the text, and until 0.9.19 voice
  commands and Exec targets still did. `scripts/check_log_privacy.sh` now
  fails the build if a log field carries it.)
- **Not over MCP, unless you allow it.** MCP clients can only read history
  if you turn on *Let MCP clients read recent dictations*. Until then the
  `get_recent_transcripts` tool isn't even offered.
- **The agent's spoken replies, too.** MCP clients can only follow what the
  agent says aloud (`wait_for_speech`) if you turn on *Share what the agent
  says* under Settings → General → MCP. It's off by default, shares only the
  agent's replies, and never writes them to the log.

**What this can't protect against.** A program already running under your
account, with your permissions, can read VoxCtrl's memory, and can ask your
keyring for the key while the keyring is unlocked. Nothing a desktop app does
can stop that. That threat is the reason the default is memory-only and
short-lived. The protections above keep history away from other accounts,
from backups and disk images, from anything that just reads files, and from
MCP clients you haven't trusted with it.

**The code:** `crates/voxctrl-history/` (`store.rs` for the file format and
permissions, `keys.rs` for the keyring and DPAPI), and
`src-tauri/src/history.rs` for when anything is saved or deleted.

---

## Bug reports

This is the one place VoxCtrl sends anything about your machine, and it is
worth being exact about the conditions: **you open the page, you type the
report, you read the whole thing, and you press a button.** There is no
background reporting, no crash uploader, and nothing that fires on its own.

What travels is a fixed, written-down list — version and build, OS, CPU, memory,
display adapter, desktop and session, your settings with every secret and every
path and every piece of free text stripped out, the shape of your output targets,
and the tail of the log with names, addresses and your own folders replaced.
What never travels is anything you dictated, any API key, any file path outside
your home folder, your name or account name, your hostname, an IP or email
address, a server's address, your custom vocabulary, your prompts, or the names
you gave the agent, your targets or your voices.

Two properties are worth singling out, because they are what make the promise
checkable rather than aspirational:

- **The preview is the report.** The text in "Show me exactly what will be sent"
  is the exact body that gets filed. There is no fuller version.
- **Redaction is an allowlist.** Every text-bearing setting is classified by
  hand, and an unclassified one is omitted rather than guessed at. A test walks
  the real config struct and fails the build naming anything nobody has
  classified — so a setting added next year cannot leak by being forgotten.

Full detail, including the exact list, the four ways to send a report, and how
to check all of it yourself: **[docs/bug_reports.md](bug_reports.md)**.

**The code:** `crates/voxctrl-bugreport/` — `redact.rs` for the settings rules,
`scrub.rs` for names, addresses and paths (in settings and in log lines), `sysinfo.rs` for the machine facts,
`logs.rs` for the log excerpt, `throttle.rs` for the limits. The test that
enforces the allowlist is `tests/config_coverage.rs`.

---

## What the installer touches

The optional setup step (`--install`, or the button in the setup window) does exactly three things:

1. Installs host packages via your package manager — WebKitGTK, OpenSSL, PortAudio, `wtype`, `xdotool`, clipboard helpers. These are what type transcriptions into your focused window.
2. Writes `~/.local/share/applications/ai.voxctrl.app.desktop` and an icon (the app does this itself on every launch too, without privileges — the installer is not needed for it).
3. **Removes** the udev rule older VoxCtrl versions installed, if it finds one.

It does not create system users, services, or permissions. `scripts/uninstall.sh` reverses everything, including leftovers from older versions.

---

## Verifying it yourself

**Confirm no input devices are open.** With VoxCtrl running on a desktop with portal support:

```bash
ls -l /proc/$(pgrep -f voxctrl | head -1)/fd | grep /dev/input
```

No output means VoxCtrl has no input device open — it is not reading your keyboard.

**Confirm which backend is live.** Settings → Hotkeys states it at the top of the page, and the setup window's first step says the same. A 🔒 means the portal path.

**Confirm no udev rule was installed:**

```bash
ls /etc/udev/rules.d/ | grep -i voxctrl    # expect no output
groups | grep input                        # expect no match, unless you added it yourself
```

**Watch the D-Bus traffic.** Everything VoxCtrl learns about your keyboard travels over this, so you can see the whole of it:

```bash
dbus-monitor "interface='org.freedesktop.portal.GlobalShortcuts'"
```

Press your shortcut. You will see `Activated` and `Deactivated` with a shortcut ID. Type anything else, anywhere else: nothing appears.

**Confirm no network traffic.** Run VoxCtrl with the network namespace cut off, and dictation still works once models are downloaded:

```bash
sudo unshare -n sudo -u "$USER" ./VoxCtrl-x86_64.AppImage
```

**See the update check for yourself.** Start a capture, then press "Check for
updates" in Settings → General:

```bash
sudo tcpdump -n -i any 'host api.github.com'   # one TLS connection, then nothing
```

Leave VoxCtrl running without pressing it and, unless you turned on automatic
checks, the same command stays silent — nothing else triggers this request.

**Read the code.** The hotkey crate is about 1,500 lines and self-contained:

- `crates/voxctrl-hotkeys/src/portal.rs` — the portal backend, the whole data path
- `crates/voxctrl-hotkeys/src/trigger.rs` — what VoxCtrl is allowed to ask a desktop to bind
- `crates/voxctrl-hotkeys/src/gestures.rs` — gesture recognition, which never sees a key name
- `crates/voxctrl-hotkeys/src/linux.rs` — the backend order and why each is where it is
- `crates/voxctrl-hotkeys/src/x11.rs` — the X11 backend, what it sees and what it filters
- `src-tauri/src/installer.rs` — everything the installer does, in one file

---

## Reporting a problem

If you find something here that is not true, that is a bug and we want to know. Open an issue at <https://github.com/JRufer/VoxCtrl/issues>, or use Settings → Bug Report, which needs no GitHub account. For anything you would rather not disclose publicly, say so in the issue and we will arrange a private channel.
