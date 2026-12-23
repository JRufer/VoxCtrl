# To-dos, conversations and skills on a schedule

New in 1.0.66, for a hosted agent such as Vox AI that the app talks to
directly. Each part appears once the agent's `GET /v1/capabilities` says it
offers it (`task_create`, `conversation_messages`, `skill_schedules`); through
a VoxCtrl server none of them do.

The window is the one for [recording notes](recording-notes.md): tray menu →
**📝 Notes and to-dos**, with a tab for each.

## To-dos

![The to-do list](screenshots/todos.png)

The list your agent keeps, the same on all your devices, under *Overdue*,
*Today*, *Later* and *No date*. Tick one to finish it, click it to change or
delete it, or press **New to-do**. The list is fetched when the tab opens and
each time you come back to the window.

A to-do with a time is a [reminder](agents.md#reminders-and-timers). It can
repeat every day, on weekdays, every week or every month; ticking it then
finishes this time only and it moves to the next date. To end it, delete it or
set Repeat to *Never*. A time can be changed but not taken away again, because
the service keeps the one it has. Timers are not listed.

## Conversations

![Past conversations](screenshots/conversations.png)

What you said to the agent and what it answered, on any device, newest first.
**Search** looks at how each conversation starts, on this computer: it is not
sent anywhere, and does not search what was said later on. **Continue** makes
the next thing you say to the agent go on with that conversation, for as long
as a conversation stays open (`agent.idle_minutes`). **Delete** removes it from
the service for good.

**Keep for** is how long the service keeps messages: 90 days unless you
shorten it. Shortening asks first, because older messages are deleted on all
your devices.

This is not the dictation [History](ui.md), which is on this computer only.

## Skills on a schedule

![A skill's schedule](screenshots/skill-schedule.png)

A skill can run by itself, such as a briefing on weekdays at 8:00:

1. Settings → Vox AI Agent → **Skills**: pick the skill and press **Set a
   time**. Pick the days and the time, then **Save time**.
2. Turn on **Run on this computer** on *one* of your devices. It is off until
   you do. If two devices have it on, both run the skill.

The answer arrives as a notification. On Linux, clicking it opens the
conversation and reads the answer aloud (if replies are spoken); on Windows and
macOS open it from the Conversations tab.

- Each run is one turn of your plan. A skill runs at most once an hour,
  whatever its schedule says, and never twice for the same time.
- The computer has to be on, with VoxCtrl running. If it was asleep or offline,
  the skill runs up to an hour late; after that it is skipped until next time.
  A run the service could not take is tried again every five minutes for that
  hour, and then a notification says why it did not run.
- Nobody is there to say yes, so anything that needs an approval is refused,
  and none of this computer's output targets are offered.
- A run has a conversation of its own and leaves yours alone.
- A time that had already passed when you set it waits for the next one.
- Your plan limits how many skills may have a schedule; the service says so
  when there is no room.

The schedule is the `schedule` line in the skill's `SKILL.md`, a five-field
cron line in local time (`schedule: "0 8 * * 1-5"`). Anything cron can say with
numbers, `*`, `-`, `/` and `,` works when written there by hand; the days and
time boxes only show simple ones. The service stores the line and runs nothing.
Which time each skill last ran for is kept in
`~/.local/share/voxctrl/schedules.json` (skill ids and times only).

## For developers

| Part | Where |
| :-- | :-- |
| To-dos, conversations, how long messages are kept | `crates/voxctrl-agent/src/daily.rs` |
| Cron lines, what runs when, the run itself | `crates/voxctrl-agent/src/schedule.rs` |
| The clock, notifications | `src-tauri/src/schedules.rs` |
| Commands | `src-tauri/src/commands/daily.rs` |
| Screens | `src/lib/Notes/{TodosPane,ConversationsPane}.svelte`, `src/lib/Settings/AgentSkills.svelte` |

**Checked:** automated tests against a stand-in agent, and the screens drawn in
a browser with made-up data. **Not checked yet:** a scheduled run on a real
desktop against the live service, and clicking its notification.
