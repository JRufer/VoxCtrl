# Recording notes

Record a meeting or a voice memo and get a title, a summary, what was decided
and suggested to-dos (1.0.63). Open it from the tray menu: **📝 Notes and to-dos**, or
**🎙 Record notes** to start straight away. Both appear once your agent says it
writes notes (`features.recording_notes`, a hosted agent such as Vox AI that
the app talks to directly), and the first stays for as long as there are notes
on this computer.

![The Notes window](screenshots/notes.png)

## Making one

1. Tell the people around you that you are recording. Many places require it.
2. Start it in any of four ways: **Record notes** in the tray menu or in the
   Notes window, "Hey Vox, take notes", or a shortcut of your own (Notes
   window → **Shortcut**; there is none until you set one).
3. While it records, the overlay shows a small "Recording notes" pill with the
   time, if you have the overlay on. It can't be clicked: the overlay lets
   clicks through to the app under it. Stop from the tray menu, the Notes
   window or with your shortcut.
4. What is left is turned into text, the agent writes the notes, and a
   notification says when they are ready.

The microphone belongs to the recording until you stop, so dictation, the
agent and MCP's `transcribe_voice` are refused meanwhile.

"Take notes", "take meeting notes", "start taking notes", "record notes",
"start recording notes" and "record this/the meeting" start a recording only
when they are all you said. "Hey Vox, take notes that the door is green" goes
to the agent as before.

**Limits.** Four hours at most. It hears this computer's microphone only, so
not the other side of a call on headphones, and does not say who said what. An
hour of talking takes about 5 of your plan's turns.

## Reading one

Pick a note for its summary, decisions, suggested to-dos and the full
transcript. Turn on the to-dos you want and press **Add to my to-dos**; the
rest are left out. **Copy** puts the whole note on the clipboard as Markdown,
and **Save as Markdown** writes it to a file. **Delete** removes it for good:
notes are only on this computer.

If the notes could not be written (no connection, no turns left), the
transcript is kept and **Write the notes** tries again. Pieces already done are
not asked, or paid, for twice.

## What happens to the recording

- The audio is only ever in memory. It is cut into parts of 12 to 28 seconds,
  at a pause where there is one, and each part is dropped as soon as it is
  text. A computer slower than speech catches up after you stop; if more than
  30 minutes of audio is waiting, the recording stops by itself and says so.
- Speech becomes text where your dictation does (Settings → Engine): on this
  computer, or on the speech server, which then gets the audio of each part.
  A server out of reach is the fallback engine's job, or is tried again for 10
  minutes. A part that still can't be turned into text is left out, and the
  note says how many are missing.
- With a speech server, voice isolation is not used for notes: it would leave
  out everyone but you. The upload leaves out the `X-VoxCtrl-Client` header.
  On-device voice isolation is not applied either.
- The text is saved after every part, so a crash loses at most the last one.
  Notes are in `~/.local/share/voxctrl/notes` (`%LOCALAPPDATA%\voxctrl\notes`
  on Windows), one JSON file each. **The files are not encrypted.** On Linux
  only your user can read them (`0600`, in a `0700` folder). Unlike the
  dictation history they stay until you delete them.
- The transcript goes to the agent in pieces of up to 15,000 characters, about
  17 minutes of speech, and the notes on the pieces are then combined. The
  service stores neither, and gives the model no tools, so nothing said in a
  meeting can make the agent act.
- Nothing that was said is logged.

## The code

| | |
|---|---|
| `crates/voxctrl-notes` | Where to cut (`cutter.rs`), the pieces and their order (`writer.rs`), a note as JSON and Markdown and the files (`note.rs`). No microphone, window or network |
| `src-tauri/src/notes.rs` | The recording under way, the worker that turns parts into text, asking the agent |
| `src-tauri/src/commands/notes.rs` | What the window calls |
| `crates/voxctrl-agent/src/notes.rs` | `POST /v1/notes` and `POST /v1/tasks`, sealed like every other request to the agent |
| `src/lib/Notes/` | The Notes window |
