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

Change the crate and its tests here. Then, in voxctrl-keys, move the pinned
commit in `core/build.gradle.kts` (`voxctrlCommit`) and run its core tests.
See that repository's `docs/sync-with-voxctrl.md`.
