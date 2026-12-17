# Speech events (format version 1)

A small, open format for one question: **what is the voice saying right
now?** Displays can use it to show or animate speech, such as a talking face,
captions or a level meter, and they never need to touch the audio.

VoxCtrl produces these events through MCP's
[`wait_for_speech`](mcp_documentation.md#wait_for_speech). The format itself
doesn't depend on VoxCtrl, MCP or any particular TTS engine. Any program that
speaks can produce it, and any display can read it.

It follows the shape of the W3C Web Speech API's
[`SpeechSynthesisEvent`](https://developer.mozilla.org/docs/Web/API/SpeechSynthesisEvent),
so code written for a browser's `speechSynthesis` maps onto it directly.

## Events

Each event is a JSON object:

| Field | Type | In | Meaning |
|---|---|---|---|
| `seq` | number | all | Goes up by one for each event, starting at 1 |
| `kind` | string | all | `"start"` or `"end"` (see below) |
| `text` | string | all | What is being said. Empty for `end` |
| `source` | string | all | Who is saying it, for example the agent's name. Empty for `end` |
| `duration_seconds` | number | `start`, optional | How long the audio will play, in seconds, at the speed it is played. Missing when the speaker doesn't know ahead of time |

The kinds:

| `kind` | Sent when | Web Speech equivalent |
|---|---|---|
| `start` | The audio for `text` **starts playing**, not when it is queued | `start` |
| `end` | That audio finishes or is stopped | `end` |

A long reply is usually spoken one sentence at a time, so each sentence gets
its own `start`. A `start` that arrives while something else is playing
replaces it.

### Times are in seconds

Web Speech gives `elapsedTime` in seconds, so `duration_seconds` uses seconds
too. Web Speech doesn't tell you a length up front. That's why
`duration_seconds` exists, and it is the only field here with no Web Speech
counterpart. Producers round it to the millisecond.

### Reserved: `boundary`

Version 1 doesn't send word timing. A later version may add Web Speech's
`boundary` kind, with `char_index`, `char_length` and `elapsed_seconds`, for
speakers that know where each word falls.

## Rules for readers

- Ignore fields and kinds you don't recognise. New ones may be added without
  changing the version, as long as existing fields keep their meaning.
- Treat `duration_seconds` as a hint. When it's missing, estimate the length
  from the text. When it's present, it is still only a target: stop when
  `end` arrives, not when the time runs out.
- `text` has no control characters and is at most 2,000 characters long.

## Rules for producers

- Send `start` when the sound begins, not when it is queued or synthesized.
  A display paced from `start` drifts if the event arrives early.
  Audio that opens with silence counts as early too: skip the silence, or send
  `start` when it is over.
- Send `duration_seconds` only when you know the length, and give it at the
  speed you play at: for audio lasting *L* seconds played at speed *s*,
  send *L* / *s*. Engines that stream should leave it out rather than guess.
- Always send an `end`, including when speech is stopped part way through.

## In VoxCtrl

| Engine | `duration_seconds` |
|---|---|
| Qwen3-TTS, Reverb, Pocket-TTS, Kitten TTS 2, Breeze-TTS-2, VoxCPM2, Piper, Remote Speech Engine | Sent: the whole sentence is synthesized before it plays |
| Phonon, Inflect-Micro, eSpeak-NG | Left out: these stream, so the length isn't known until they finish |

Every engine in the first row but Piper also has the silence before the voice
skipped (all but the last 80 ms or so), so `start` and `duration_seconds` match
what is heard.

The feed is off by default, carries only the agent's replies, and is offered
on the observe-only socket. See [MCP → `wait_for_speech`](mcp_documentation.md#wait_for_speech)
for the transport and [Privacy](privacy.md) for what is shared.

## From a browser

A page that speaks with the browser's own voice can produce the same events
for a display running elsewhere:

```js
let seq = 0;
function speakAndShare(text, send) {
  const u = new SpeechSynthesisUtterance(text);
  u.onstart = () => send({ seq: ++seq, kind: "start", text, source: "browser" });
  u.onend = () => send({ seq: ++seq, kind: "end", text: "", source: "" });
  speechSynthesis.speak(u);
}
```

`duration_seconds` is left out there because the browser doesn't report the
length up front.
