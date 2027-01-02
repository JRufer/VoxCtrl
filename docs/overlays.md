# Overlay UI Guide

VoxCtrl displays a visual overlay while the microphone is active, while TTS is speaking, or while the MCP server is actively recording (provided Visual Feedback is enabled). The built-in overlay styles are rendered by an ordinary Tauri **`WebviewWindow`** — the `/overlay` Svelte route (`src/lib/Overlay/Overlay.svelte`) drawn in a borderless, transparent, always-on-top, click-through window (592×222 logical px) over whatever application is in focus. It's the same component tree used for the style preview in Settings, so what you see there is exactly what appears during a real dictation.

---

## How the Overlay Works

`window::open_overlay_window` (`src-tauri/src/window.rs`) builds and configures the overlay window. It's built once during app startup (`lib.rs`) and kept for the rest of the session, rendering nothing at all while idle; `tray::spawn_status_ticker` (`src-tauri/src/tray.rs`) builds it on the first activation instead if that failed. Constructing it costs one brief flash of an empty window, since a webview is mapped before it has loaded `/overlay` and painted, and building it at startup puts that where the user is not yet watching for the overlay.

For a while it was instead created fresh on every activation and destroyed once idle. That was a workaround: on some systems WebKitGTK never repainted this window's buffer back to blank on its own, so a hidden-then-reshown window kept displaying whatever was last visibly composited, and a freshly created window has never had anything painted into it. The cause turned out to be the WebKitGTK bundled into the AppImage from the build host — the same one that rendered the overlay's closing animation without its alpha channel — and releases now prefer the host's WebKitGTK instead (see `scripts/appimage-hooks/host-first-fallback.sh`), which resolves both. Rebuilding the window per activation also had a cost of its own: a fresh webview is mapped well before it has loaded `/overlay` and painted, which showed as a black box flashing over the overlay's bounds on every keybind press, and the page load delayed the overlay itself.

The window is created fully transparent and revealed once the frontend reports it has painted (the `overlay_content_ready` command, with a timeout in case a custom overlay's script never gets that far), so neither its unpainted first frames nor anything the window manager draws around it is ever visible. State reaches it the same way it reaches every other window: the `status-tick` and `audio-level` Tauri events the backend already emits app-wide (see `src/stores/status.ts`), so no separate IPC protocol exists for the overlay.

To avoid focus-stealing and window manager focus grabs during dictation, the window is configured with the following properties:

- **Mapped on Startup** — The window is created and shown immediately on launch, before any dictation happens, so the compositor has already registered, anchored, and placed it by the time it's needed. The exception is a desktop with no compositing manager (`gdk::Screen::is_composited()` false, e.g. Xfce with compositing off): there a transparent window is drawn opaque, so an idle mapped overlay would be a permanent black rectangle ([#181](https://github.com/JRufer/VoxCtrl/issues/181)). In that case the window is built on first use and mapped only while it has something to show (`window::overlay_mapping_change`); GDK's `composited-changed` signal switches between the two modes at runtime.
- **Non-Focusable & Taskbar Bypassing** — On Linux, the underlying GTK window is given the `WindowTypeHint::Notification` hint. On Windows and macOS the Tauri window builder's own `skip_taskbar` + `focused(false)` options apply. Consequently, the window is excluded from taskbar/app bar listings and does not take keyboard focus or steal focus from the user's cursor.
- **Transparent** — The window background is fully transparent (`transparent(true)`, `shadow(false)`); only the active visualizer elements, rendered as ordinary HTML/CSS/SVG, are visible.
- **Always-on-Top** — Floats persistently above all other active desktop windows. Because a window manager can restack the overlay behind another window mid-session and it never recovers on its own, `window::reassert_overlay_topmost` re-sends the always-on-top state on a ~1s heartbeat while a dictation is active (see `pipeline::spawn_audio_level_forwarder`), not just once at creation.
- **Click-Through** — `set_ignore_cursor_events(true)` disables the window's cursor hit-test at the windowing-system level, so mouse events pass cleanly through to the window beneath it.
- **Borderless / Frameless** — No title bar or decorations.
- **Wayland** — Wayland gives clients no way to position themselves or force always-on-top (that's compositor policy, not a client request), so on a Wayland session with a reachable X server, VoxCtrl forces the whole app onto XWayland at startup (`GDK_BACKEND=x11`, set in `lib.rs` before GTK initializes) to get real positioning and stacking back.

The overlay reveals itself automatically when recording starts and fades out when transcription completes (provided `ui.show_overlay` is enabled). The active style is determined by `config.ui.overlay_style` and is hot-switched without recreating the window. Position updates (`config.ui.overlay_position` / `overlay_monitor`) also apply live — see `window::reposition_overlay` and its caller in `lib.rs`.

### Load & Unload Animations

Every built-in style plays a dedicated load animation when it appears and an unload animation when it disappears, using CSS transitions/keyframes tuned to read as a slightly-underdamped spring (so overlays land with a subtle bounce). The animation is driven client-side in the Svelte component, and the window stays mapped throughout (see [How the Overlay Works](#how-the-overlay-works)), so an unload animation is never cut off mid-play. Each style interprets its own load/unload transition — see the per-style descriptions below.

---

## Screen Positioning

The visual presentation overlay window can be positioned dynamically on the active monitor where your mouse cursor or focused application is located. 

Users can configure the screen alignment under **Settings** -> **Visual Feedback** -> **Overlay position** or manually in `config.json` via `ui.overlay_position`.

Available screen positions:
- **`"center"` (Default)** — Positions the overlay at the exact horizontal and vertical center of the active monitor.
- **`"top"`** — Positions the overlay at the horizontal center, aligned `60` logical pixels from the top of the monitor.
- **`"bottom"`** — Positions the overlay at the horizontal center, aligned `60` logical pixels from the bottom of the monitor.

Tauri dynamically calculates physical pixel values taking into account your display's current high-DPI scaling factor (`scale_factor`), ensuring perfect resolution-independent positioning on 1080p, 1440p, or 4K monitors. Changes to the position setting are instantly applied in real-time if the overlay window is currently visible.

---

## Target Display / Multi-Monitor Support

In multi-monitor setups, VoxCtrl allows you to specify exactly which display screen the visual overlay should appear on.

You can configure the target display under **Settings** -> **Visual Feedback** -> **Overlay display** or manually in `config.json` via `ui.overlay_monitor`.

Options:
- **`"primary"` (Default)** — Constrains the overlay to the OS-defined primary display screen.
- **Specific Monitor Name (e.g. `"HDMI-1"`, `"DP-2"`)** — Connected displays are dynamically queried once at application startup. Selecting one of these binds the visualizer to that specific panel.

### Graceful Disconnection Failover

If the configured target monitor is unplugged or disconnected at runtime, the Tauri backend will automatically fail over to the **Primary Monitor** to keep the visualizer fully accessible. When this happens, a golden warning badge will be displayed inside the settings UI to alert you that the target display is disconnected and fallback mode is active.

---

## Built-in Styles

Ten built-in styles are available — each with its own visual identity, its own kind of audio visualizer, its own load/unload animation, and a clear indicator of the active routing target. The default is **Ocean Wave**.

All styles share three state palettes: **Recording** (the style's signature color), **Initializing** (amber, while the microphone stream is connecting), and **Processing** (sky blue, while the AI is transcribing).

### Ocean Wave *(default — `"blue_wave"`)*
A glass tide pool at night, complete with a glowing moon and rising bubbles.
- **Visualizer**: three layered sine waves (deep blue → cyan → ice teal) whose tide level *and* amplitude rise with your voice. The bottom of the water is always locked to the bottom of the pool — only the waterline moves.
- **Target indicator**: a buoy tag that floats and bobs on the front wave's surface, showing the active target label.
- **Load/unload**: the water fills the pool from the bottom on load and drains back out on unload.
- **States**: "high tide — listening", "low tide — preparing" (initializing), "deep current — processing" (waves shift indigo and surge).

### Voice Card (`"voice_card"`)
A literal membership card: gold contact chip, embossed VOXCTRL branding, and a holographic sheen that drifts across the face.
- **Visualizer**: a 20×6 VU-meter LED dot matrix (green → amber → red, lit bottom-up) with real VU ballistics — instant attack, slow decay — and a centre-weighted envelope.
- **Target indicator**: an embossed `TARGET` field in the card's bottom-left corner, plus a blinking `REC` / `INIT` / `PROC` status stamp top-right.
- **Load/unload**: the card deals in with a flip (horizontal unfold from its centre) and flips back out on unload.

### Waveform (`"waveform"`)
A green-phosphor oscilloscope ("WAVEFORM // OSC-01") with a graticule grid.
- **Visualizer**: a live scrolling line trace of the microphone signal, rendered in two passes (a wide phosphor glow underneath a crisp trace line). Positive samples deflect upward, like a real scope.
- **Target indicator**: a `TGT ▸` readout chip in the scope's top-right corner.
- **Load/unload**: a CRT power-on — the panel expands vertically from a single scanline — and collapses back into the line on unload.
- **States**: "LIVE TRACE" (green), "CALIBRATING" (amber), "TRANSCRIBING" (blue sine sweep on the scope).

### Pulse Ring (`"pulse"`)
A sonar/radar dial paired with a target-lock plate.
- **Visualizer**: a rotating sweep arm with a faded trailing wedge, expanding pulse rings whose brightness tracks your voice, contact blips that flash as the sweep passes their bearing, and an audio-reactive core that swells with the microphone level.
- **Target indicator**: a "PULSE // TARGET LOCK" plate beside the dial with a pulsing reticle (⌖) and lock frame showing the active target label.
- **Load/unload**: the dial drops in and the lock plate slides out from behind it; both reverse on unload.
- **States**: "TARGET LOCK" (tangerine), "ACQUIRING" (amber), "ANALYZING" (blue).

### Mono Bars (`"mono_bars"`)
A hyper-minimal, pure black & white panel — no color, no gradients, no glow.
- **Visualizer**: a 5-bar level meter, centre-weighted so the middle bar reacts most strongly, with a gentle ripple traveling across the row while recording and all bars pulsing in lock-step while processing.
- **Target indicator**: a small caption beneath the bars showing the active target label.
- **Load/unload**: the whole panel simply fades in and out — no motion, scaling, or color, in keeping with its minimal aesthetic.
- **States**: "LISTENING" (dot lit, blinking), "STANDBY" (dim, dot hollow — initializing), "PROCESSING" (bars pulse together, dot blinks faster).

### Neon Spectrum (`"spectrum"`)
A 16-band equalizer in a deep-violet panel with a magenta-to-cyan gradient and a soft glow.
- **Visualizer**: 16 bars across a magenta → purple → cyan gradient. Bass (left) bands swing wider and slower; treble (right) bands flicker faster with a smaller share of the level.
- **Target indicator**: an "OUT ▸" chip in the header showing the active target label.
- **Load/unload**: the panel rises up out of the floor — its height grows while the bars stay anchored to the bottom edge — and sinks back down on unload.
- **States**: "· LIVE" (magenta LED), "· WARMING UP" (amber, initializing), "· ANALYZING" (blue, bars pulse in a traveling wave while processing).

### Retro Terminal (`"terminal"`)
A DOS-blue console window with a three-dot title bar and monospace readouts.
- **Visualizer**: a block-character ASCII meter (`█`/`·`) that fills left-to-right with the audio level.
- **Target indicator**: a `$ voxctrl listen --target "..."` command line showing the active target label.
- **Load/unload**: the console drops down from the top edge on load and retracts back up on unload.
- **States**: "[REC ]" (white meter, "streaming to output"), "[INIT]" (amber, "connecting input device"), "[PROC]" (sky blue, "transcribing audio stream"), with a blinking text cursor.

### Analog VU (`"vinyl"`)
A warm, vintage VU meter in cream and amber tones with a real dial face.
- **Visualizer**: a spring-loaded needle that kicks toward the audio level and settles with realistic ballistics (the same critically-damped spring used for load/unload animations), sweeping across a `-20` to `+3` scale.
- **Target indicator**: a caption beneath the meter face showing the active target label.
- **Load/unload**: the panel fades in and settles upward slightly into place on load, and reverses on unload.
- **States**: red LED + needle resting at `-20` (idle/standby), amber LED (initializing), blue LED with the needle sweeping on its own (processing), red LED with the needle tracking your voice (recording).

### Dark Pill (`"dark_pill"`)
A translucent black glass card with a soft blue glow breathing behind it. Originally a custom overlay in [VoxCtrl-Scripts-and-Overlays](https://github.com/JRufer/VoxCtrl-Scripts-and-Overlays), now built in.
- **Visualizer**: a status bubble that swells with your voice, beside a 9-bar waveform whose resting shape already reads as a silhouette (short at the edges, tall in the middle).
- **Target indicator**: a `Target:` label and the active target's name along the top row.
- **Live text**: about two lines under a hairline rule, newest at the bottom; the card collapses to its top row when live text is off.
- **Load/unload**: a centre-out iris wipe that crops rather than squashes the content.
- **States**: the bubble's colour is the state — red (listening), slate (connecting), amber (transcribing), teal (speaking), violet (MCP).

### Future (`"future"`)
A wide cyberpunk HUD card in neon yellow over a faded circuit board whose traces carry slow travelling light pulses, with HUD corner brackets, a drifting scanline and a rare glitch flicker. Originally the "Future" custom overlay in VoxCtrl-Scripts-and-Overlays, now built in.
- **Visualizer**: a 64-bar mirrored waveform silhouette that blends from white to neon yellow as the level rises.
- **Target indicator**: a `TARGET <name> >> ACTION` command line, where the action word follows the state (`DICTATE`, `INITIALIZING`, `PROCESSING`, `SPEAKING`, `MCP TASK`), plus a `REC`/`INIT`/`PROC`/`TTS`/`MCP` stamp in the header.
- **Live text**: a two-line `›` stream between the waveform and the command line.
- **Load/unload**: a horizontal iris wipe from the centre.
- **States**: one hue throughout; states differ by how brightly the glow and accents burn.

A custom overlay folder named `Future` (or `dark_pill`) still loads: it is listed as `Future_custom` so it doesn't clash with the built-in.

### Preview images

The thumbnails in Settings → Visual & Feedback and the setup wizard's overlay step are `src/assets/overlays/{style id}.webm` and `.webp`, captured from the real components by `scripts/overlay-capture/capture.py` on one shared backdrop. See [`src/assets/overlays/README.md`](../src/assets/overlays/README.md).

### Speaking Pill

While TTS is responding, a green "SYSTEM RESPONDING" pill slides up from the bottom of the overlay with a live mini-equalizer and the active target label, and slides back down when speech ends.

### Command Trigger Overlay Pill

When a voice command trigger is activated (e.g. saying *"VoxCtrl notes Help me!"*), a purple/indigo glassmorphism command pill slides up from the bottom of the overlay window:
- **Visuals**: Dark purple/indigo background (`rgba(30, 16, 60, 0.94)`) with a glowing purple border (`#a855f7`) and a flashing lightning bolt icon (`⚡`).
- **Content**: Displays the executed command target name (e.g. `NOTES` or `MEETING JOURNAL`) and a summary of the text payload (`▸ Help me!`).
- **Duration**: Auto-dismisses after a configurable duration (default: 3 seconds, configurable via `config.ui.command_overlay_duration_secs`).
- **Toggle**: Controlled via **Settings → Visual Feedback → Show overlay on voice command trigger** (`config.ui.show_command_overlay`).
- **Catch-up**: The pill is announced to the overlay as a one-shot `command-executed` event the moment the command fires. Where the overlay window is built on demand and unmapped while idle — a desktop with no compositing manager, see *Mapped on Startup* above — that event can predate the window listening for it, which left the pill missing ([#187](https://github.com/JRufer/VoxCtrl/issues/187)). A window that has just become able to receive it catches up: the status ticker re-sends the pill when it builds or maps one, and a freshly mounted overlay asks for whatever it missed via the `active_command_overlay` command. Either way the pill is shown with only the time it has left, and an expired one is not put back.

### The agent card

While you talk to an AI agent ([Talking to an AI agent](./agents.md)) a card
slides up under the overlay, in every style, built in or custom
(`AgentCard.svelte`, drawn by `Overlay.svelte` like the pills above):

| Phase | What it shows | Colour |
|---|---|---|
| `sent` | "SENT TO HERMES" | Blue |
| `working` | "HERMES IS WORKING" and the tool in use | Blue |
| `replying` | The reply as it streams in, newest words kept in view | Blue |
| `approval` | "HERMES ASKS TO RUN", what it is for, the exact command, and "Say yes to approve or no to deny" | Amber |
| `reply` | The reply, "Your next words go to Hermes", and a line that drains over the reply window | Green |
| `done` | A reply kept on screen (**Keep the reply on screen**) until the next dictation | Blue |
| `remote` | "FROM YOUR PHONE", the text your phone's agent sent to one of this computer's targets, and the outcome ([Remote agent commands](./agents.md#remote-agent-commands)) | Blue |
| `answer` | What an [`answer` command](./routing.md#answer--answer-a-question) found out, under the command's name | Blue |
| `error` | What went wrong and what to fix | Red |

The card replaces the SYSTEM RESPONDING pill while it is up, since it already
says who is speaking. It is driven by the `agent-card` event; an overlay window
built on demand asks for the current card with the `agent_card` command, the
same catch-up the command pill uses.

A custom overlay needs no changes to get the card. To react to it, style on
the root's `data-agent` attribute, which holds the phase while a card is up:

```css
/* Dim my visualizer while the agent has the floor. */
.overlay-root[data-agent] .my-visualizer { opacity: 0.35; }
.overlay-root[data-agent="approval"] .my-frame { border-color: #fbbf24; }
```

---

## Custom Overlay Styles

Beyond the eight built-in styles, VoxCtrl loads user-authored styles from
an overlays folder — `dirs::data_local_dir()/voxctrl/overlays` (Rust's
`dirs` crate; e.g. `~/.local/share/voxctrl/overlays` on Linux) — via
`custom_overlays::overlays_dir()` in `src-tauri/src/custom_overlays.rs`.
Every subfolder containing an `index.html` + `style.css` becomes a
selectable style in **Settings → Visual & Feedback → Overlay style**,
named after the folder. Two different commands read this folder for two
different purposes, both in `src-tauri/src/commands.rs`:
- `get_custom_overlays` lists every folder's name (not its content) to
  populate `VisualTab.svelte`'s `overlayStyleOptions` — the dropdown.
- `get_custom_overlay(name)` reads one folder's `index.html` + `style.css`
  fresh off disk, by the display name it's selected under.
  `Overlay.svelte`'s shared `loadActiveCustomOverlay(style)` calls this —
  not the list command — and is itself called three different ways,
  deliberately, not just one:
  1. `VisualTab.svelte` emits an `overlay-style-selected` event, with the
     new value, on every selection in the Overlay style dropdown —
     including re-selecting the style that's already active — and
     `Overlay.svelte` listens for it directly. This bypasses the config
     store entirely, so it's the reliable trigger for "I edited the file,
     does picking this style in Settings show it right now," for *both*
     `index.html` and `style.css` together (`read_custom_overlay_folder`
     always reads both in one call — there's no independent per-file
     caching to go stale).
  2. The `isRecordingOrSpeaking` effect, every time it transitions to
     active — so every dictation start re-reads the currently selected
     style's files too, independent of anything Settings did.
  3. A style-change `$effect` that reacts to `config.ui.overlay_style`
     itself changing, kept as a fallback for config changes that don't
     originate from that dropdown (e.g. `config.json` edited by hand).
     This one alone isn't reliable: this window's own copy of that value
     only updates when it *receives* a `config-changed` event carrying a
     different value than it already had, and Settings auto-saves on a
     debounce, so switching the dropdown away and back quickly can
     collapse into a single save this window never observes as a change —
     an effect keyed on the style value alone can silently never re-fire
     in that case. Triggers 1 and 2 don't have this gap: neither cares
     whether the *value* changed, only that a selection or an activation
     happened. Because the overlay window is created once and stays alive
     for the app's whole session (`window::open_overlay_window`), without
     at least one of these three, whatever was on disk at startup is all
     it would ever show.

`custom_overlays::refresh_bundled_example` (called once, before `run()`
builds the Tauri app) makes sure a documented `Custom/` example exists —
a copy of the built-in Voice Card style with one line changed (`VOXCTRL`
→ `CUSTOM OVERLAY`), from the template files under
`src-tauri/assets/custom-overlay-template/` — without ever overwriting it
once it's there. It writes `README.md` unconditionally on every launch
(it's reference documentation, not user content), but only creates
`Custom/index.html` + `style.css` when the `Custom/` folder doesn't exist
at all; the instant it exists, seeded or hand-edited, this is a no-op on
every future launch, and stays that way until the user deletes the whole
folder themselves — that deletion is the only way to ask for the default
example back. This is deliberately a plain existence check, not an
attempt to detect edits by content or hash: an earlier version tried
diffing against a marker of its own last-written content to tell "still
untouched, safe to upgrade" apart from "the user has edited this," which
worked but added real complexity for a distinction that turned out not to
matter — once `Custom/` exists, leave it alone, full stop. Nothing
outside `README.md` and `Custom/` is ever touched, so any *other* style
the user has created is always left alone.

A custom overlay's `index.html` gets `{{target}}` / `{{trigger}}`
placeholder substitution on its first render (the active routing target's
label). Everything that changes afterward — recording/processing/speaking
state, the live audio level — has to be read from CSS: VoxCtrl continuously
writes it onto custom properties on the page root (`--voxctrl-recording`,
`--voxctrl-processing`, `--voxctrl-speaking`, `--voxctrl-mcp-recording`,
`--voxctrl-audio-ready`, `--voxctrl-mic-silent`, `--voxctrl-offline`, all 0/1, plus `--voxctrl-audio-level` 0..1), for
`var()`/`calc()` to consume directly — see the shipped `Custom/index.html`
and `style.css` for a fully commented, working example (the on/off flip,
the status-stamp text swap, and the audio-reactive LED matrix are all
driven this way, with no script).

`--voxctrl-audio-ready` is 0 from the start of a recording until the
microphone delivers its first sound. `--voxctrl-mic-silent` turns 1 once a
recording has gone 1.5 seconds with `--voxctrl-audio-ready` still 0: the input
device is muted, switched off or the wrong one, and waiting longer will not
help. Every built-in style then replaces its "connecting" or "warming up" text
with a message saying the mic is silent and pointing at Settings → Audio, and a
custom overlay should do the same. The `voxctrl-status` event carries it as
`mic_silent`.

### Live transcript text

Every overlay can show the words being transcribed **while the user is still
speaking**, and replace them with the finished transcript when the recording
ends. It is controlled by **Settings → Visual & Feedback → Show live transcript
in overlay** (`ui.show_live_text`, on by default).

**Built-in styles** each draw it in their own look (`LiveText.svelte`, styled by
each component through `--lt-*` custom properties): a TRANSCRIPT field on the
Voice Card, a `TXT ▸` readout under the Waveform trace, a transmission log in the
Pulse plate, words in the Ocean Wave sky, a caption under Mono Bars, a lyric line
under the Spectrum floor, stdout lines in the Terminal and a typed paper label
under the Vinyl meter. With the setting off, or with an engine that cannot
produce live text (`status.live_text_capable` is false), the area is not
rendered and each style looks exactly as it did before.

`live_text_capable` is a live answer, not a fixed property of the settings.
With a remote speech engine it is true while the server is reachable. If the
server is lost it becomes the fallback engine's answer, and false when no
fallback is set — so an overlay drops back to its plain layout for the length
of an outage instead of showing a text area nothing will fill, and gets the
text area back when the server returns.

### Offline state

`--voxctrl-offline` is `1` while a remote speech engine is selected and its
server cannot be reached, `0` otherwise (including whenever a local engine is
selected). It is written onto the page root with the other live values, so a
custom overlay can show that a dictation is running on the fallback engine, or
is about to fail:

```css
/* A small amber dot that appears only while the server is unreachable. */
.my-offline-dot {
  opacity: var(--voxctrl-offline, 0);
  background: #f59e0b;
}
```

The `, 0` default keeps the overlay correct on VoxCtrl versions before 0.9.2,
which never set the property.

**Built-in styles** each show a small OFFLINE mark in their own status line
while the server is unreachable (`OfflineMark.svelte`), in the same amber as
the tray icon's badge: a second stamp beside REC on the Voice Card; a lamp and
the word after the status on the Waveform, Spectrum and Mono Bars; `// OFFLINE`
on the Pulse caption; `offline` after the Ocean Wave subtitle; `[offline]` in
the Terminal's title bar; and beside the lamp on the Vinyl meter, in a darker
amber for its cream face. The mark inherits the type of wherever it is placed
and is adjusted per style through `--om-*` custom properties. With a local
engine or a reachable server it renders nothing, and each style looks exactly
as it did before.

**Committed and tentative words.** The transcript arrives in two parts.
*Committed* words will not change; *tentative* words are the engine's current
guess at the newest speech and may still be corrected, so overlays draw them
dimmer or tinted. When the recording ends, the final transcript replaces the
live guess, entirely committed, with `final: true`.

**Custom overlays** opt in by marking elements with any of these attributes:

```html
<div data-voxctrl-live-text></div>                    <!-- the whole transcript -->
<span data-voxctrl-live-committed></span>             <!-- settled words -->
<span data-voxctrl-live-tentative></span>             <!-- words that may change -->
```

Because overlays cannot run script, `Overlay.svelte` writes into them: it
listens for the `live-transcript` event ([API](./api.md#live-transcript)) and sets
each marked element's `textContent`, re-applying it after every render of the
overlay HTML, with a `data-empty` attribute while it has no text. It also sets
these on the page root:

| Property | Values | Meaning |
|---|---|---|
| `--voxctrl-has-live-text` | `0`/`1` | Words have arrived (swap a "Listening…" line for them) |
| `--voxctrl-live-final` | `0`/`1` | The finished transcript has replaced the live guess |
| `--voxctrl-live-enabled` | `0`/`1` | Live text is switched on and the engine can produce it; an overlay can hide its text area and shrink back when `0` |
| `--voxctrl-live-split` | `1` | This version fills the committed/tentative elements. Older versions never set it, so an overlay that carries both a split copy and a whole-text copy can show the right one with `var(--voxctrl-live-split, 0)` |

The attributes are also the **opt-in that turns the work on**. At the start of
each recording the backend (`pipeline::spawn_audio_coordinator`) decides
`live_text_wanted`: the overlay is shown, live text is switched on, the engine
can produce it right now (`pipeline::live_text_capable`: not a CPU-only
medium/large Whisper model; with a remote backend, the server is reachable or a
fallback engine that qualifies is set), and the style is a built-in one or a
custom one whose `index.html` contains a live-text attribute
(`commands::overlay_has_live_text`; HTML comments are ignored, so documenting
the attributes in a comment does not enable them). Overlays without them pay
nothing.

**How the passes work** (`src-tauri/src/live_text.rs`). The recording is split
into a committed head and an uncommitted tail. A pass runs whenever at least
0.3 s of new audio and 0.4 s have passed since the last one and none is running
(`live_text::pass_due`, measured on the whole recording, so passes keep coming
however long the dictation). Because each pass runs the speech model on every
core, the next pass also waits at least twice as long as the last one took
(`live_text::pass_interval_ms`): a CPU-only engine is busy at most about half
the time, leaving the rest of the machine (the overlay's own rendering
included) room to run, while a fast GPU engine still updates every 0.4 s.
Passes sent to a speech server skip that spacing (`live_text::pass_interval_ms_for`):
they cost this machine nothing while they are out. Each *live* pass transcribes only the tail; words
that two passes in a row agree on (ignoring case and punctuation) are shown as
committed, the rest as tentative. Once the tail is 6 s long it is cut at its
quietest 100 ms (a pause between words), or at 12 s regardless, and the piece
before the cut is transcribed once more as a *commit* pass whose text is
appended to the committed text for good. Passes therefore stay short however
long the user talks. The final transcription still runs over the whole
recording, as before.

**When the key is released**, live passes for that recording stop
(`voxctrl_inference::cancel_interim_passes`, called from the audio coordinator
before it queues the final pass). There is only one inference thread, so a pass
still running would otherwise make the final transcription wait for it. (Live
passes for a speech server are the exception: the inference worker's front
thread sends each from a thread of its own, so they neither wait behind the
device engine nor hold it up; see "Live text with a remote engine" in
speech-recognition.md.) A
queued pass is skipped; a whisper.cpp pass that is already running stops
part-way through its abort callback; with other engines a running pass
finishes, but its result is discarded. The overlay keeps the words it is
showing until the final transcript replaces them, exactly as before. Early
command detection uses the same passes and stops at the same moment; routing
was always decided by the final transcript.

What is shown live is the interim transcript after the normal text clean-up.
It is not processed by S1-mini or the hotkey's OpenAI rewrite, and a spoken
voice command's trigger words are still in it, so it can differ from the
delivered text. It is also visible in screen shares.

All six overlays in the
[overlays repository](https://github.com/JRufer/VoxCtrl-Scripts-and-Overlays)
use it, and the bundled `Custom/` template shows it as a TRANSCRIPT field.

This is CSS-only because it has to be: the window's `script-src 'self'`
content-security-policy (`src-tauri/tauri.conf.json`) blocks inline
`<script>` execution everywhere in the app, custom overlays included, with
no visible error in the (console-less) overlay window — a `<script>`-based
overlay just silently never appears. `Overlay.svelte` does still dispatch
`voxctrl-status` / `voxctrl-audio-level` / `voxctrl-cleanup` `CustomEvent`s
on `window` for an overlay's own script to listen for, but nothing in this
app can currently execute that script, so treat those events as unusable
under the shipped CSP rather than as the documented way to build one.

