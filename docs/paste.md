# Pasting Dictation

By default VoxCtrl delivers dictated text to the focused window as **one paste**
rather than one key press per character. This is what the `inject` target does
(see [Routing](./routing.md#inject--keystroke-injection)); this page explains how
it works, what each platform needs, and how to diagnose it.

Why paste: typing sends hundreds of key events, so if focus is somewhere that is
not a text field — a game, a file manager, a terminal running a program that
reads single keys — every character is a stray key press. A paste is a single
shortcut. Typing remains the fallback.

---

## What happens on every dictation

1. **Choose the shortcut** for the focused window (below), and at the same
   time **back up the whole clipboard** — every format it offers, not just
   text. The two run together because each can mean waiting on another
   program; on Wayland every format is read at once, so the backup takes as
   long as the slowest format rather than all of them added up.
2. **Put the dictation on the clipboard**, asking clipboard managers and cloud
   history not to record it.
3. **Send the paste shortcut.**
4. **Wait** for the application to read it (at least 300 ms; on X11 VoxCtrl can
   see the read and waits for slow applications, up to 2 s).
5. **Restore the clipboard** — but only if it still holds the dictation. If you
   copied something else in the meantime, that is yours and is left alone.

If any step cannot be done, the text is **typed instead**, so a dictation is
never silently dropped. Every step has a time limit, so one stalled clipboard
owner cannot hang dictation. Dictations are delivered one at a time, so two in
quick succession cannot share the clipboard.

Text longer than 2,000 characters is pasted on Windows even when the setting is
off (typing it makes the target process one message per character).

### Waiting for the dictation key

Where the compositor delivers VoxCtrl's shortcuts (the XDG `GlobalShortcuts` portal — KDE, GNOME), no keystroke is sent while a `hold` or `double_tap_hold` key is down. A dictation that finishes transcribing while you are already holding the key for the next one is kept, and delivered about 150ms after you let go. Dictations are still delivered one at a time and in order.

This is because a synthetic keystroke ends a held portal shortcut. KDE reports a held shortcut released as soon as *any* key is released, the paste's own `V` included, and does not report it active again — so the recording you were in the middle of would stop, and the rest of the sentence would never be recorded. A paste sent under a held modifier is also a different shortcut (`Super+Ctrl+V`) and pastes nothing.

The key counts as down from the moment it is pressed, before the hold threshold has passed, until its release — or until the hold's safety timeout gives up on it, 30 seconds past the recording limit (see [hotkeys](hotkeys.md#stuck-hold-safety-timeout)). As a last resort text is sent anyway after two hours. The wait is logged: `text was kept until the dictation key was released`.

Toggle bindings never cause a wait: nothing is held while they record. Neither do the X11, evdev and Windows backends, which see individual keys and ignore VoxCtrl's own.

## Reading and replacing the selection

[Editing selected text](agents.md#editing-the-text-you-selected) copies the
selection the way "scratch that" does below: back up the clipboard, put a marker
on it, press Ctrl+Insert, read what was copied, and restore the clipboard. When
the agent's version arrives, the selection is copied once more. Only if it is
still the same text is the new version put in, by the usual paste (or typing).

Nothing is pressed in a window VoxCtrl knows to be a terminal. On KDE it can
tell only with `kdotool` installed, and GNOME has no way to ask.

An app that ignores Ctrl+Insert looks as if nothing was selected.

## Taking a dictation back ("scratch that")

"Scratch that" ([Voice commands](voice-commands.md#scratch-that)) removes the
last dictation from the focused window. VoxCtrl can't read another
application's text field, so it checks with the keyboard first:

1. Back up the clipboard. If that fails, stop: nothing is worth losing what you
   had copied.
2. Select the last 3 characters before the cursor (Shift+Left) and copy them
   (Ctrl+Insert, which unlike Ctrl+C can't stop a program in a terminal VoxCtrl
   didn't recognise). If they are the end of the dictation, select and copy the
   rest.
3. Only if the copy is the dictation, delete the selection. Otherwise let go of
   it, leave the text alone and show a notification.
4. Restore the clipboard.

The copy in step 2 is made by the application, so a clipboard manager may keep
it, unlike the text VoxCtrl pastes.

- **Terminals** can't select this way. There the text is backspaced without the
  check, and only into the same terminal app, within a minute of the dictation,
  and when it had no line breaks. Anything typed in that minute is what gets
  deleted first, so say it before typing.
- **On GNOME under Wayland** a terminal can't be recognised, so the check runs,
  finds nothing and nothing is deleted. The three Shift+Left presses may leave
  stray characters at the prompt.
- An application that changes text as it is pasted (smart quotes, for example)
  no longer holds the dictation, so nothing is deleted.
- Dictations over 2,000 characters are not taken back.

The keys are sent by the same routes as the paste shortcut, except that X11 is
never tried on Wayland, where it could reach a window that isn't focused.

## Settings

**Settings → Features → Text Delivery**, or `config.json` (see
[Configuration](./configuration.md#features-section)):

| Key | Default | |
|---|---|---|
| `features.paste_instead_of_typing` | `true` | Paste instead of typing. Off = always type. |
| `features.paste_shortcut` | `"auto"` | `auto`, `ctrl+v`, `ctrl+shift+v` or `shift+insert`. Force one only for a window VoxCtrl cannot identify. |

### Disabled where it does not work

**Linux Mint** is detected (`/etc/os-release`, `ID=linuxmint`, which also covers
LMDE) and pasting is switched off there: the setting is greyed out with the
reason, and text is always typed. Set `VOXCTRL_FORCE_PASTE=1` to override this
when testing.

## Choosing the paste shortcut

`auto` uses Ctrl+V, except where a window needs something else:

| Window | Shortcut | How it is recognised |
|---|---|---|
| Linux terminal emulators (GNOME Terminal, Konsole, Alacritty, kitty, foot, WezTerm, xterm, …) | Ctrl+Shift+V | X11: `WM_CLASS` of the active window. Wayland: Hyprland (`hyprctl`), sway (`swaymsg`) or KDE (`kdotool`) if installed |
| Windows console, mintty, PuTTY, ConEmu | Shift+Insert | Window class |
| Everything else | Ctrl+V | |

On a Wayland desktop that cannot say which window is focused (GNOME), terminals
cannot be recognised: set `paste_shortcut` to `ctrl+shift+v` if that is what you
paste into.

## The clipboard backup

Everything is held in memory for the length of one paste and is never written to
disk or logged.

| Platform | What is saved |
|---|---|
| **Windows** | Every format backed by a memory block: text, HTML, RTF, images (`CF_DIB`/`CF_DIBV5`), file lists (`CF_HDROP`), registered and private formats. Formats that are GDI handles (`CF_BITMAP`, metafiles, palettes) are skipped; Windows rebuilds them from the memory formats. |
| **X11** | Every target the owner offers, including large ones sent in chunks (`INCR`). X11 has no clipboard store, so after a restore VoxCtrl itself serves the saved formats until something else takes the clipboard — if VoxCtrl exits and no clipboard manager holds them, they are gone. |
| **Wayland** | Every MIME type, through the data-control protocol (wlroots compositors, KDE). GNOME has no such protocol, so it goes through XWayland like X11. |

An item larger than 256 MB, or a format an application never finishes sending,
is skipped (the others are kept). If *nothing* could be read, the clipboard is
treated as unreadable, **not** as empty — an empty-clipboard restore would clear it.

## Sending the shortcut

| Session | Tried in order |
|---|---|
| **Windows** | `SendInput` |
| **X11** | XTEST key events (no helper needed), then `xdotool` |
| **Wayland** | `wtype` (not on GNOME or KDE, which lack the protocol it needs), `ydotool`, the **RemoteDesktop portal**, then X11 (reaches XWayland windows only — VoxCtrl logs a warning) |

Held modifier keys (typically the dictation hotkey) are released first, so they
cannot turn Ctrl+V into a different shortcut.

### The RemoteDesktop portal (Wayland)

GNOME and KDE offer no virtual-keyboard protocol for `wtype`, and X11 key events
reach only XWayland windows. The sanctioned route is the
`org.freedesktop.portal.RemoteDesktop` portal:

- The **first dictation** shows your desktop's permission dialog ("allow VoxCtrl
  to control the keyboard"). It appears before the clipboard is touched.
- The grant is remembered in `~/.config/voxctrl/portal-keyboard-token`, so later
  launches do not ask again. Revoke it in your desktop's settings, or delete that file.
- If you decline, or the portal is missing, VoxCtrl remembers that until it is
  restarted and falls back; the log says so. Installing `ydotool` is the
  alternative.

See [Privacy](./privacy.md#sending-keys-the-paste-shortcut) for what this permits.

## Troubleshooting

VoxCtrl logs each stage. The default log filter includes the paste crates;
for more detail:

```bash
RUST_LOG=voxctrl_inject=debug,voxctrl_clipboard=debug,voxctrl_routing=info voxctrl
```

| Log line | Meaning |
|---|---|
| `clipboard backed up backend=… formats=N` | Backup worked. `formats=0` means the clipboard was genuinely empty |
| `clipboard format … could not be backed up` | One format never finished sending and was skipped; it will not be restored |
| `could not back up the clipboard … it will not be restored` | The backup failed entirely; the dictation is still pasted, but your previous clipboard is lost |
| `dictation timing after key release transcript_ready_ms=… transcription_ms=… cleanup_ms=…` | Where the wait after releasing the key went: when the transcript was ready (a live-text pass running at release is now stopped, so this should be close to the transcription time), how long transcription itself took, and the cleanup model's time (absent when cleanup is off). No text is logged |
| `paste shortcut sent shortcut=… ok=… elapsed=…` | Which shortcut was sent, whether the sender reported success, and how long after the paste step began. The text appears about now |
| `dictation delivered after key release delivered_ms=…` | Everything done, including putting your clipboard back (which happens after the paste, so the text appeared earlier) |
| `nothing could send the paste shortcut to native Wayland windows` | No `wtype`/`ydotool`/portal; only XWayland windows will receive it |
| `RemoteDesktop portal unavailable` | Permission declined, or no portal on this desktop |
| `clipboard restored formats=N` | Restored |
| `the clipboard changed during the paste … left alone` | You copied something meanwhile; nothing was overwritten |
| `paste failed (…); typing instead` | The paste could not be done; the text was typed |

Common problems:

- **Nothing pastes into a terminal** — set `paste_shortcut` to `ctrl+shift+v`.
- **Nothing pastes into a native Wayland window** — install `ydotool`, or accept
  the portal permission dialog.
- **Your clipboard comes back after a delay, not immediately** — expected: the
  restore waits for the application to read the dictation.

## Manual test matrix

Automated tests cover the X11 path end to end (a stand-in application receives
the shortcut and reads the clipboard; multi-format backup/restore; a stalled
owner; a clipboard manager taking over; concurrent dictations), the Wayland
backend on a headless sway, and the RemoteDesktop portal flow against a
stand-in portal. Windows and the real desktop portals are checked by hand:

| Check | Expect |
|---|---|
| Copy text, dictate into a text editor, press Ctrl+V | The **copied** text, not the dictation |
| Copy an image (screenshot), dictate, paste the image into an image editor | The image is intact |
| Copy files in a file manager, dictate, paste into the file manager | The files |
| Dictate into a terminal | Pasted, no `^V` |
| Dictate with a game or file manager focused | Nothing is typed |
| Dictate twice quickly | Both appear, in order |
| Dictate with a clipboard manager running | The dictation is not in its history; your copy is restored |
| (Wayland) First dictation | The permission dialog appears once, before anything is pasted |
| (Linux Mint) Settings → Features | The paste toggle is greyed out with the reason |
