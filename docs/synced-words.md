# One word list on all your devices

New in 1.0.67, for a hosted agent such as Vox AI that the app talks to
directly. The **Custom Dictionary** (Settings → Post-Processing), the names and
jargon VoxCtrl listens for, can be the same on your computers and in VoxCtrl
Keys on your phone.

Turn on **Sync with my account** under the list, on each device that should
share it. It is off until you do, and is shown once the agent's
`GET /v1/capabilities` says it keeps a list (`words_api`).

- **The first time**, this device's list and your account's are combined.
  Nothing is removed.
- **After that**, a word you add, remove or respell on one device changes the
  others.
- A change goes out about five seconds after you stop typing. Changes from
  other devices are fetched when VoxCtrl starts and every five minutes.
- Turned off, this device keeps its list and stops following. Turned on again,
  the lists are combined as the first time. Signing out turns it off.
- At most 500 words are synced. With more, nothing is changed and Settings says
  so. A word or phrase longer than 60 characters stays on this device.
- Snippets are not synced.

A comma always separates words, and capitals do not make a different word.

## Where the list is kept

On the account's service, encrypted with your account's key. The model never
sees it. See [Privacy](privacy.md#synced-words).

## How it works

`GET /v1/me/words` returns `{words, version, max_words}`; `PUT /v1/me/words`
sends `{words, expected_version}` and is refused with `409` when another device
saved first, and then VoxCtrl reads the list again and retries.

Each device remembers the list it last agreed on with the service
(`words.json`, [Architecture](architecture.md)). What was added or removed on
each side is told by comparing with it, so two devices that both changed the
list lose nothing. If the account's list is new or was reset, nothing counts
as removed.

| Where | What |
|---|---|
| `crates/voxctrl-agent/src/words.rs` | The combining (`merge`) and the two calls |
| `crates/voxctrl-agent/testdata/word-merge.json` | The cases both apps are tested with; VoxCtrl Keys has the same file |
| `src-tauri/src/words.rs` | When to sync, the settings, `words.json` |
