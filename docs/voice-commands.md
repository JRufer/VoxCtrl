# Voice commands

What a dictation asks for, as opposed to text to type: the wake phrase, a
command for the AI agent, a request to type the agent's answer, an output
command, or a yes or no to an approval. All of it is decided from the
transcript. There is no wake-word model listening for a sound: the whole
dictation is transcribed and the text is checked for a wake phrase, including
the ways speech engines commonly mishear it.

**One set of rules, two apps.** The rules are the `voxctrl-commands` crate
(`crates/voxctrl-commands`). The desktop app uses it through
`voxctrl-routing`. VoxCtrl Keys builds the same crate for Android behind a
small JNI wrapper (`native/voxcommands` in the voxctrl-keys repository), pinned
to a commit of this repository. A phrase that works on the desktop works on
the phone once Keys moves its pin. The crate has no dependencies, so it builds
for any target.

## Wake phrases

| Phrase | When |
|---|---|
| "Vox Control" (also "VoxCtrl", "vox ctrl", and mishearings such as "box control") | Always |
| "Hey Vox" (also "hey box", "hey fox") | When the agent has no name, or is off |
| "Hey" and the agent's name ("Hey Carl"; also "Hi Carl", "Okay Carl") | When the agent is on and named; it replaces "Hey Vox" |

"Vox Control" and "Hey Vox" are found anywhere in a dictation; their
mishearings only in the opening few words. "Hey Carl" counts only at the very
start, after at most a lead-in such as "okay" or "so", so "I said hey Carl to
him" is dictation. A bare "Carl, …" never wakes anything.

The name matches as written, with a possessive ("Carl's"), the spellings in
**Also heard as**, and for names of five letters or more one wrong letter.
"Hermes" has its common mishearings built in.

## What follows "Hey Carl"

In order:

1. "stop", "be quiet" and the like: stop the reply (and, said again, the run).
2. An output command's name: "Hey Carl, notes, buy milk" goes to **notes**.
3. "type that" and the like: the last reply is typed at the cursor.
4. An ending ("we're done", "goodbye", "end the conversation"): the
   conversation ends.
5. "new conversation, …": the rest starts a fresh conversation.
6. Anything else goes to the agent as it was said.

After "Vox Control" the long forms work for any name: "tell Carl …", "reply
to Carl …", "new Carl conversation …", "done with Carl". There the name must
follow the command words, so "Vox Control, notes I emailed Carl" is a note.

## Hands-free mode: "send"

With **Keep listening after "send"** on (Settings → Commands, beta; off by
default), a tap or toggle recording doesn't end when you've finished a
message: say "send" on its own after a finished thought, then pause, and what
you said so far is delivered while the microphone stays on. Hold gestures are
not hands-free (on the desktop, KDE ends a held recording on any keystroke; on
Keys, holding the pill means "for the agent until I lift"). Issue #191.

On the desktop that means `toggle` and `double_tap` shortcuts, and recordings
started from the settings window or over D-Bus without a binding; not MCP's
`transcribe_voice`, which waits for one result. While a part waits out the
quiet after "send", the overlay's command pill says **Send**; speaking again
then cancels it. A part that is sent goes on exactly as a whole dictation
would: the agent's wake phrase, output commands, cleanup, delivery and
History all see it. The recording stops with the shortcut as usual, or after
`hands_free_idle_secs` (default 3 minutes) without speech, and what was said
since the last "send" is then delivered without needing one.

**No extra audio leaves the device.** Listening for "send" happens on the
device: the loudness of the recording finds the pauses, and the on-device
speech model transcribes only the short island of speech between two of them
(about a second). Each part of the recording is then transcribed where
dictation already goes, once. On the desktop the island goes to the selected
engine if it is local, or to the speech server's offline fallback; with a
server and no fallback the setting is unavailable. The island request
(`InferenceRequest::island`) is refused a route to the server.

**When "send" counts.** All six gates, in order. A false send types half a
sentence; a missed one costs nothing (the words go with the next "send" or
when the recording stops), so every rule leans towards missing.

| # | Gate | Where |
|---|---|---|
| 1 | A stretch of speech 0.2 to 1 s long, with at least 0.35 s of quiet before it and 0.7 s after it, and speech before it in the same part. Speech sooner than 0.7 s after it means it was mid-sentence | `voxctrl-segments` (`Segmenter`) |
| 2 | The island's on-device transcript is exactly an end phrase (default only "send"). No fuzzy match: "sent", "sand", "spend" and "cent" are real words | `voxctrl-commands` (`EndPhrases::is_island`) |
| 3 | At least one word before it since the last send. A "send" said again on its own, with nothing waiting, is dropped rather than typed | `end_part` |
| 4 | The words before it are a finished thought: not ending on a preposition, article, auxiliary or modal, subject pronoun, conjunction, negation, "please" and the like ("I'll", "to", "did you", "let me", "did it", "will Sarah", "can the server", "now"); and not a condition ("when you're ready, send", "If it looks good. Send"), a hesitation ("I'll… send") or a phrase joined by a comma or colon ("okay, send") | `end_part` |
| 5 | Not talking about the word: no quoting or naming word in the four words before it, within its own sentence ("says", "type", "word", "button", "hit", "press", "click", "tap", "called", …), and no quotation marks around it | `end_part` |
| 6 | The part's own full transcript (after any text carried from earlier parts) ends with the phrase, and gates 3 to 5 hold on it. Otherwise the text is carried to the next part and nothing is delivered | `end_part` |

`tests/hands_free_corpus.txt` in `voxctrl-commands` holds the cases: over 500
ordinary sentences ending in "send" that must never send, and over 50 that
must. The release bar is zero false sends there. A new rule or end phrase
needs its cases in the corpus first; VoxCtrl Keys runs the same file through
its JNI layer.

`voxctrl-segments` also holds `InOrder`, which hands the parts' transcripts
back in the order they were said when a server finishes them out of order.
Both crates have no dependencies and no threads, and VoxCtrl Keys builds them
behind the same JNI wrapper.

## What else the crate holds

- `recognition_opening`: the first sentence of the prompt given to speech
  engines that take one, naming the wake phrases so they come back spelled
  the way they are looked for.
- `identity_instructions`: the sentence that tells the agent its name, sent
  ahead of its instructions on every turn ("Your name is Carl. …").
- `parse_field_command`: "type a shorter version", "make it more formal".
- `parse_yes_no`: the answer to an approval.

What is spoken of a reply (`voxctrl-agent/src/speech.rs`, `Speakable.kt` in
Keys) and the reply markers are not in the crate yet and still exist twice.

## Changing a rule

Change the crate and its tests here (for hands-free mode, also
`voxctrl-segments`, which Keys checks out at the same commit). Then, in voxctrl-keys, move the pinned
commit in `core/build.gradle.kts` (`voxctrlCommit`) and run its core tests.
See that repository's `docs/sync-with-voxctrl.md`.
