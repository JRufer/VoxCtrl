# Overlay previews

A short silent clip and a still of each built-in overlay style. Settings →
Visual & Feedback shows the stills as the style picker's thumbnails; the setup
wizard's overlay step (step 04) shows the stills and plays the clip of the
selected style.

## Capturing them

They are rendered from the real overlay components, not recorded by hand:

    npm ci
    pip install playwright pillow
    python3 -m playwright install chromium
    python3 scripts/overlay-capture/capture.py                     # every style
    python3 scripts/overlay-capture/capture.py --sheet /tmp/s.png  # plus a contact sheet

(`--chrome /usr/bin/google-chrome` uses an installed Chrome instead of
Playwright's Chromium. ffmpeg with libvpx-vp9 must be on PATH.)

The script mounts each component in a small harness
(`scripts/overlay-capture/`) with the Tauri APIs faked out, mid-dictation: a
speech-like microphone level, live text on, a tentative tail that changes, the
target "Focused Window", on the one backdrop in
`scripts/overlay-capture/backdrop.css`. Every style is shot at the same size and
position, so the grid matches.

**Recapture every style together** whenever any one changes, the backdrop
changes, or a style is added — never one alone with different settings. Fonts
come from the machine running the capture, so run it where the overlay fonts
(Outfit, Inter, JetBrains Mono) are installed, or at least run all of them on
the same machine.

## Files

Named by the overlay's **config id** (the value written to
`ui.overlay_style`), not its display name:

| Display name    | Files                              |
| --------------- | ---------------------------------- |
| Ocean Wave      | `blue_wave.webm` / `.webp`         |
| Voice Card      | `voice_card.webm` / `.webp`        |
| Waveform        | `waveform.webm` / `.webp`          |
| Pulse Ring      | `pulse.webm` / `.webp`             |
| Mono Bars       | `mono_bars.webm` / `.webp`         |
| Neon Spectrum   | `spectrum.webm` / `.webp`          |
| Retro Terminal  | `terminal.webm` / `.webp`          |
| Analog VU       | `vinyl.webm` / `.webp`             |
| Dark Pill       | `dark_pill.webm` / `.webp`         |
| Future          | `future.webm` / `.webp`            |

- **Clip:** WebM/VP9, 640×360 (16:9), exactly one loop of the harness's
  4-second animation, so it repeats without a jump. Bundled into the app and
  served from its own origin: the CSP is `default-src 'self'` and VoxCtrl must
  work with no network. VP9 because WebKitGTK decodes it with hardware help far
  more often than AV1.
- **Still:** WebP, the middle frame of the same capture, framed identically to
  the clip, so a thumbnail that starts playing does not jump. Settings imports
  the stills by name, so a new style needs its `.webp` before the app builds.

`OverlayPreview.svelte` picks the files up with `import.meta.glob`; a style
with no clip falls back to a CSS animation in the same shape and colour.

`scripts/overlay_stills.py` is only for a clip made some other way: it pulls
the middle frame out of an existing `.webm`.

## Only two of these play at a time

WebKitGTK builds a whole GStreamer pipeline per `<video>`. Mounting one for
every style at once pinned the CPU hard enough to take the web process down:
the step hung and then went white. So `OverlayPreview` takes a `showClip` prop
and the step only plays the real clip on the selected thumbnail and the large
position preview. Every other thumbnail shows its still. Keep it that way when
adding styles: the cost is per element playing on screen, not per file here.
