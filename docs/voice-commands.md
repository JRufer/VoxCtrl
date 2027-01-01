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
| "Hey" and the agent's name ("Hey Carl"; also "Hi Carl", "Okay Carl") | When the agent is on and named; "Hey Vox" then only runs output commands |

"Vox Control" and "Hey Vox" are found anywhere in a dictation; their
mishearings only in the opening few words. "Hey Carl" counts only at the very
start, after at most a lead-in such as "okay" or "so", so "I said hey Carl to
him" is dictation. A bare "Carl, …" never wakes anything.

The name matches as written, with a possessive ("Carl's"), the spellings in
**Also heard as**, and for names of five letters or more one wrong letter.
"Hermes" has its common mishearings built in.

## What follows "Hey Carl"

In order:

1. An output command's name, or another phrase set for it: "Hey Carl, notes, buy
   milk" goes to **notes**. A command set to need no words runs on its name
   alone ("Hey Carl, lock my screen"); see
   [Commands without words](routing.md#commands-without-words).
2. "stop", "be quiet" and the like: stop the reply (and, said again, the run).
3. "type that" and the like: the last reply is typed at the cursor.
4. An ending ("we're done", "goodbye", "end the conversation"): the
   conversation ends.
5. "new conversation, …": the rest starts a fresh conversation.
6. Anything else goes to the agent as it was said.

After "Vox Control" the long forms work for any name: "tell Carl …", "reply
to Carl …", "new Carl conversation …", "done with Carl". There the name must
follow the command words, so "Vox Control, notes I emailed Carl" is a note.

### When no command matches

A dictation that opens with the wake phrase, names no output command and isn't
for the agent is delivered as text, as it always was. A notification says what
was heard and suggests the command whose name is closest ("find pictures of" for
"find images of cats", `closest_target`), or points to "What you can say" when
none is close. "Hey Capri, find pictures of cats" on a machine whose agent isn't
called Capri gets a notification with the name it does answer to. "Hey Vox"
runs output commands whatever the agent is called.

### Your commands come before the agent

However many output commands there are, one of them always wins over the agent:

- After the wake phrase, filler may come before the name ("go ahead and lock my
  screen, please"). Spacing, hyphens, apostrophes and punctuation don't matter:
  "you tube" is "YouTube" and "to do list" is "to-do list".
  "Claude" in a command's name is also recognised in its usual mishearings ("ask
  cloud …"), unless another command has that very name.
- In the reply window, while an approval waits and in a hands-free conversation,
  plain speech is for the agent, but a sentence that opens with a command's name
  runs that command without the wake phrase. So a reply that happens to start
  with the name of a command that takes words ("Notes look good") goes to that
  command. "Hey Vox" also works there when the agent has another name.
- More said after the name of a command that takes no words makes it a different
  sentence: "take a screenshot and explain it" is for the agent.
- A yes or no still answers a waiting approval first, and "write …" is typed
  unless a command's name opens the sentence.

## "Scratch that"

Said as the whole dictation, "scratch that" takes the last dictation back out
of the text field. Said again, it takes out the one before, up to 20. In a
longer sentence the words are just words. In hands-free mode say "scratch
that, send". There is no button for it. New in 1.0.72; VoxCtrl Keys 0.51.0 has
it too.

It works on dictation typed into the focused window. A dictation bound for
anything else (a file, a chat, the clipboard) is delivered as the words that
were said, and while the agent is waiting for an answer the words go to the
agent. What the agent typed is not a dictation and is not taken back, except
an [edit of selected text](agents.md#editing-the-text-you-selected) (1.0.73):
"scratch that" puts your old text back in its place.

If you have typed something since, moved the cursor or changed window, nothing
is deleted and a notification says so. How that is checked, and what is
different in a terminal, is in
[Pasting Dictation](paste.md#taking-a-dictation-back-scratch-that). The text
stays in History, and what was typed is remembered in memory only.

`is_scratch_that` in the crate holds the wording.

## Hands-free mode: "send"

With **Keep listening after "send"** on (Settings → Text Delivery, beta; off by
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

Live text keeps the whole recording on screen (desktop 1.0.57, Keys 0.39.2).
Each cut ("send", or a pause when **End my turn after a pause** is on) starts
a new part whose own live text begins empty; the overlay (on Keys, the field's
underlined text) shows in front of it the text carried from earlier parts and
any part still being transcribed (`hands_free::Shared::on_screen`, Keys
`PartsOnScreen`). Before, each pause seemed to wipe what had been said,
although what was finally typed was whole.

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

## Talking with the agent hands-free

A hands-free recording can be a conversation with the agent: press the
shortcut once, say "Hey Carl, what's on tomorrow? Send.", hear the answer, and
answer back, all without touching a key. Both apps, since VoxCtrl 1.0.42 and
VoxCtrl Keys 0.32.0 (the Keys version is in its own release notes).

**When it starts.** As soon as one part of a hands-free recording goes to the
agent (by its wake phrase, or as a reply inside the reply window), the rest of
that recording is a conversation with it. Every later part goes to the agent
without "Hey Carl", whether the agent is still thinking, speaking, or done.
A command said to something else by name ("Hey Carl, notes, buy milk") still
goes there, and a yes or no still answers a waiting approval first.

**How a turn ends.** "Send", as in any hands-free recording. With **End my
turn after a pause** on (off by default), a pause of the chosen length (1.5 s
by default, 0.5 to 5 s) after something has been said also ends the turn; a
"send" said before the pause is taken off. That includes the turn that starts
the conversation, when it was said to the agent ("Hey Carl, what's on
tomorrow?" and a pause), said in the reply window, or into a tap binding whose target is a Vox AI chat ("Chat
with Carl", which is a conversation from its first turn). Plain hands-free dictation still needs "send": a
pause in it is carried, as a part that doesn't end a thought is. The segmenter does this
(`Segmenter::set_pause_end`, `Event::Paused`), so both apps measure the pause
the same way.

**How it ends.** "We're done", "goodbye", "that's all, thanks", "I'm
finished" and the like, said as the whole turn, end the conversation and stop
the recording (`parse_conversation_turn`); "Hey Carl, we're done" works too.
"I'm done with the report, what's next?" is a message. "Stop" or "be quiet" on
its own stops the reply being spoken. Stopping the recording also ends it; its
last part still goes to the agent.

**The agent's voice.** While a reply plays, the microphone hears it. Without
help it would be heard as your next turn, so the microphone is silent while
the agent speaks (the reply's audio is replaced by silence and the segmenter
is muted). With echo cancellation the agent's voice is taken out of the
microphone instead, so you can still be heard: talk over the reply for about
0.4 s (`Config::barge_in_ms`, louder than the canceller's leftovers) and the
reply stops (`Segmenter::hear_over_reply`, `Event::Interrupt`). The rest of
that reply is not spoken; what you are saying is your next turn. The first
second of each reply stays muted even so, while the canceller learns it, so
the reply's own opening words can't pass for you talking over it.

- **Desktop:** **Let me talk over Carl** (Settings → Text Delivery, on by
  default) runs PipeWire's echo canceller for the length of the conversation:
  VoxCtrl starts its own PipeWire client (`pipewire -c` with a config that
  loads `libpipewire-module-echo-cancel` in monitor mode, so whatever the
  default output plays is cancelled, with no change to your audio setup) and
  records the cancelled microphone with `parec`. Both stop with the
  recording. It listens through the system's default microphone, and keeps
  it and the default output running for the conversation (the canceller only
  works in moments when both run). If it gives no audio for half a second it
  is stopped, the microphone is used as it is (nothing said meanwhile is
  lost) and the reply mutes it instead. Needs
  PipeWire 0.3.60 or newer with pipewire-pulse, and `parec`
  (pulseaudio-utils); the setting says what is missing, and without it the
  microphone is muted while the agent speaks. `src-tauri/src/echo_cancel.rs`.
- **Keys:** the phone's own echo canceller, the one it uses for calls (see
  that repository's docs/voice-commands.md).

Nothing about the conversation is sent anywhere new: parts go where dictation
already goes, and the echo canceller runs on the device.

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
