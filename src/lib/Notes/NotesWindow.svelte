<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { config, configDirty } from "../../stores/config";
  import { status } from "../../stores/status";
  import StopKeyRecorder from "../Settings/StopKeyRecorder.svelte";
  import VxTopbar from "../ui/VxTopbar.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import ConversationsPane from "./ConversationsPane.svelte";
  import TodosPane from "./TodosPane.svelte";
  import type { Offers } from "./daily";
  import { clock, fallbackTitle, fileName, type Note, type NoteLine, type NotesView } from "./notes";

  /** Tray → Notes and to-dos: record a meeting, and read, copy and save the
   * notes on it (docs/recording-notes.md); the to-do list; past conversations. */

  type Tab = "notes" | "todos" | "conversations";
  let offers = $state<Offers | null>(null);
  let tab = $state<Tab>("notes");
  /** The conversation a clicked notification was about. */
  let conversation = $state<string | null>(null);
  const tabs = $derived(
    [
      { id: "notes" as Tab, label: "Notes" },
      ...(offers?.task_create ? [{ id: "todos" as Tab, label: "To-dos" }] : []),
      ...(offers?.conversation_messages ? [{ id: "conversations" as Tab, label: "Conversations" }] : []),
    ],
  );
  const shown = $derived(tabs.some((t) => t.id === tab) ? tab : "notes");

  let view = $state<NotesView | null>(null);
  let selected = $state<string | null>(null);
  let note = $state<Note | null>(null);
  /** The suggested to-dos that are ticked, by position. */
  let picked = $state<number[]>([]);
  let adding = $state(false);
  let starting = $state(false);
  let confirmingDelete = $state(false);
  let showShortcut = $state(false);
  let error = $state("");
  let notice = $state("");

  const recordingFor = $derived($status?.notes_secs ?? null);
  const line = $derived(view?.notes.find((n) => n.id === selected) ?? null);
  const title = $derived(note ? note.notes?.title || fallbackTitle(note.started_at) : "");
  const shortcut = $derived($config.notes?.shortcut ?? []);

  function lineTitle(n: NoteLine): string {
    return n.title || fallbackTitle(n.started_at);
  }

  async function showOpened() {
    const id = await invoke<string | null>("opened_conversation");
    if (id) {
      conversation = id;
      tab = "conversations";
    }
  }

  async function refresh() {
    try {
      offers = await invoke<Offers>("daily_offers");
      view = await invoke<NotesView>("list_notes");
      if (selected && !view.notes.some((n) => n.id === selected)) close();
      if (!selected && view.notes.length > 0) await open(view.notes[0].id);
      else if (selected) note = await invoke<Note>("get_note", { id: selected });
    } catch (e) {
      error = String(e);
    }
  }

  function close() {
    selected = null;
    note = null;
    picked = [];
    confirmingDelete = false;
  }

  async function open(id: string) {
    selected = id;
    picked = [];
    confirmingDelete = false;
    error = "";
    try {
      const opened = await invoke<Note>("get_note", { id });
      if (selected === id) note = opened;
    } catch (e) {
      note = null;
      error = String(e);
    }
  }

  function flash(message: string) {
    notice = message;
    setTimeout(() => {
      if (notice === message) notice = "";
    }, 4000);
  }

  /** Run one of the note's actions, and show why when it fails. */
  async function attempt(action: () => Promise<unknown>) {
    error = "";
    try {
      await action();
    } catch (e) {
      error = String(e);
    }
  }

  async function record() {
    starting = true;
    await attempt(() => invoke("start_notes"));
    starting = false;
  }

  async function stopRecording() {
    // The recording that just ended is the one to look at.
    close();
    await attempt(() => invoke("stop_notes"));
  }

  const copy = () =>
    attempt(async () => {
      await navigator.clipboard.writeText(await invoke<string>("note_markdown", { id: selected, title }));
      flash("Copied to the clipboard.");
    });

  const save = () =>
    attempt(async () => {
      const id = selected;
      const { save } = await import("@tauri-apps/plugin-dialog");
      const path = await save({
        defaultPath: fileName(title),
        filters: [{ name: "Markdown", extensions: ["md"] }],
      });
      if (!path) return;
      await invoke("save_note", { id, title, path });
      flash(`Saved to ${path}.`);
    });

  async function addTodos() {
    const count = picked.length;
    adding = true;
    await attempt(async () => {
      note = await invoke<Note>("add_note_todos", { id: selected, picked: [...picked] });
      picked = [];
      flash(count === 1 ? "Added 1 to-do." : `Added ${count} to-dos.`);
    });
    adding = false;
  }

  const remove = () =>
    attempt(async () => {
      await invoke("delete_note", { id: selected });
      close();
      await refresh();
    });

  function toggle(i: number) {
    picked = picked.includes(i) ? picked.filter((p) => p !== i) : [...picked, i];
  }

  function shortcutChanged() {
    config.set($config);
    configDirty.set(true);
  }

  function setShortcut(keys: string[]) {
    $config.notes = { ...$config.notes, shortcut: keys };
    shortcutChanged();
  }

  onMount(() => {
    refresh();
    showOpened();
    const listening = [listen("notes-changed", refresh), listen("show-conversation", showOpened)];
    return () => {
      for (const l of listening) l.then((unlisten) => unlisten());
    };
  });
</script>

<main class="vx-win">
  <VxTopbar scope="notes">
    {#snippet right()}
      {#if view?.offered && shown === "notes"}
        <button
          type="button"
          class={showShortcut ? "vx-btn vx-primary vx-sm" : "vx-btn vx-sm"}
          aria-expanded={showShortcut}
          onclick={() => (showShortcut = !showShortcut)}
        >
          <VxIcon name="keyboard" size={13} />
          {showShortcut ? "Done" : "Shortcut"}
        </button>
      {/if}
    {/snippet}
  </VxTopbar>

  <div class="shell">
    {#if tabs.length > 1}
      <div class="tabs" role="tablist" aria-label="Notes and to-dos">
        {#each tabs as t (t.id)}
          <button type="button" role="tab" aria-selected={shown === t.id} onclick={() => (tab = t.id)}>{t.label}</button>
        {/each}
      </div>
    {/if}

    {#if showShortcut && shown === "notes"}
      <div class="vx-card shortcut">
        <div class="vx-card-body padded">
          <p class="hint">Press it anywhere to start recording notes, and again to stop.</p>
          <StopKeyRecorder what="shortcut" bind:keys={() => shortcut, setShortcut} onchange={shortcutChanged} />
          {#if shortcut.length > 0}
            <button type="button" class="vx-btn vx-sm" onclick={() => setShortcut([])}>Remove shortcut</button>
          {/if}
        </div>
      </div>
    {/if}

    {#if recordingFor !== null}
      <div class="record live" data-testid="notes-recording">
        <span class="dot" aria-hidden="true"></span>
        <div class="copy">
          <strong>Recording notes · <span class="time">{clock(recordingFor)}</span></strong>
          <span class="hint">Dictation is paused. You can close this window; the recording goes on.</span>
        </div>
        <button type="button" class="vx-btn vx-danger" onclick={stopRecording}>
          <VxIcon name="stop" size={14} /> Stop
        </button>
      </div>
    {:else if view?.offered && shown === "notes"}
      <div class="record">
        <div class="copy">
          <strong>Record a meeting or a voice memo</strong>
          <span class="hint">
            You get a summary, what was decided and suggested to-dos. It hears this computer's microphone only, so not
            the other side of a call on headphones. Tell the people around you that you are recording.
          </span>
        </div>
        <button type="button" class="vx-btn vx-primary" onclick={record} disabled={starting}>
          <VxIcon name="mic" size={14} /> Record notes
        </button>
      </div>
    {/if}

    {#if error}
      <div class="vx-banner bad" role="alert"><VxIcon name="alert" size={15} /><span>{error}</span></div>
    {:else if notice}
      <div class="vx-banner cyan" role="status"><VxIcon name="info" size={15} /><span>{notice}</span></div>
    {/if}

    {#if shown === "todos"}
      <TodosPane canRepeat={!!offers?.task_repeat} />
    {:else if shown === "conversations"}
      <ConversationsPane open={conversation} />
    {:else if view && view.notes.length === 0}
      <div class="empty">
        <VxIcon name="mic" size={20} />
        <p>
          {view.offered
            ? "No notes yet. They will be kept here, on this computer only."
            : "Recording notes needs an agent that writes them, such as Vox AI."}
        </p>
      </div>
    {:else if view}
      <div class="panes">
        <nav class="list" aria-label="Notes">
          {#each view.notes as n (n.id)}
            <button
              type="button"
              class="line"
              class:on={n.id === selected}
              aria-current={n.id === selected ? "true" : undefined}
              onclick={() => open(n.id)}
            >
              <span class="line-title">{lineTitle(n)}</span>
              <span class="line-meta">
                {#if n.work}
                  <span class="vx-spinner" aria-hidden="true"></span>
                  {n.work === "transcribing" ? "Turning speech into text" : "Writing the notes"}
                {:else}
                  {new Date(n.started_at).toLocaleDateString([], { month: "short", day: "numeric" })}{n.seconds
                    ? ` · ${clock(n.seconds)}`
                    : ""}{n.problem ? " · not written" : ""}
                {/if}
              </span>
            </button>
          {/each}
        </nav>

        <article class="note" aria-label={title}>
          {#if note}
            <header>
              <h2>{title}</h2>
              <div class="actions">
                <button type="button" class="vx-btn vx-sm" onclick={copy}>
                  <VxIcon name="copy" size={12} /> Copy
                </button>
                <button type="button" class="vx-btn vx-sm" onclick={save}>
                  <VxIcon name="download" size={12} /> Save as Markdown
                </button>
                {#if confirmingDelete}
                  <button type="button" class="vx-btn vx-danger vx-sm" onclick={remove}>Delete for good</button>
                  <button type="button" class="vx-btn vx-sm" onclick={() => (confirmingDelete = false)}>Keep it</button>
                {:else}
                  <button
                    type="button"
                    class="vx-btn vx-sm"
                    disabled={!!line?.work}
                    onclick={() => (confirmingDelete = true)}
                  >
                    <VxIcon name="trash" size={12} /> Delete
                  </button>
                {/if}
              </div>
            </header>

            {#if line?.work}
              <p class="hint working" role="status">
                <span class="vx-spinner" aria-hidden="true"></span>
                {line.work === "transcribing"
                  ? "Turning the rest of the recording into text…"
                  : "The agent is writing the notes…"}
              </p>
            {:else if note.problem}
              <div class="vx-banner warn">
                <VxIcon name="alert" size={15} />
                <span>{note.problem}</span>
                {#if note.transcript && view.offered}
                  <button
                    type="button"
                    class="vx-btn vx-sm"
                    onclick={() => attempt(() => invoke("write_notes", { id: selected }))}
                  >
                    Write the notes
                  </button>
                {/if}
              </div>
            {/if}

            {#if note.notes}
              <p class="summary">{note.notes.summary}</p>
              {#if note.notes.decisions.length > 0}
                <h3>Decisions</h3>
                <ul>
                  {#each note.notes.decisions as decision, i (i)}<li>{decision}</li>{/each}
                </ul>
              {/if}
              {#if note.notes.todos.length > 0}
                <h3>Suggested to-dos</h3>
                <div class="todos">
                  {#each note.notes.todos as todo, i (i)}
                    {@const added = note.added.includes(i)}
                    <label class:added>
                      {#if view.can_add}
                        <input
                          type="checkbox"
                          checked={added || picked.includes(i)}
                          disabled={added || adding}
                          onchange={() => toggle(i)}
                        />
                      {/if}
                      <span>{todo}{#if added}{" "}<small>· on your list</small>{/if}</span>
                    </label>
                  {/each}
                </div>
                {#if view.can_add && note.added.length < note.notes.todos.length}
                  <button
                    type="button"
                    class="vx-btn vx-primary vx-sm add"
                    disabled={picked.length === 0 || adding}
                    onclick={addTodos}
                  >
                    {#if adding}<span class="vx-spinner"></span>{:else}<VxIcon name="plus" size={12} />{/if} Add to my to-dos
                  </button>
                {/if}
              {/if}
            {/if}

            {#if note.transcript}
              <h3>Transcript</h3>
              {#if note.missed > 0}
                <p class="hint">
                  {note.missed === 1 ? "One part" : `${note.missed} parts`} of the recording could not be turned into text.
                </p>
              {/if}
              <p class="transcript">{note.transcript}</p>
            {/if}
          {/if}
        </article>
      </div>
    {/if}
  </div>
</main>

<style>
  .shell {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 14px 18px 16px;
    overflow: hidden;
  }

  .shell > :global(*) {
    flex: none;
  }

  .shell > :global(.pane),
  .shell > :global(.panes) {
    flex: 1;
  }

  .tabs {
    display: flex;
    gap: 4px;
    border-bottom: 1px solid var(--vx-line);
  }

  .tabs button {
    padding: 7px 12px;
    font: inherit;
    font-size: 13px;
    color: var(--vx-txt-2);
    background: none;
    border: 0;
    border-bottom: 2px solid transparent;
    cursor: pointer;
  }

  .tabs button:hover {
    color: var(--vx-txt-0);
  }

  .tabs button[aria-selected="true"] {
    color: var(--vx-txt-0);
    border-bottom-color: var(--vx-cyan-0);
  }

  .shortcut .vx-card-body {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 10px;
  }

  .shortcut .vx-btn {
    align-self: flex-start;
  }

  .hint {
    margin: 0;
    font-size: 12px;
    line-height: 1.48;
    color: var(--vx-txt-2);
  }

  .record {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 12px 14px;
    background: var(--vx-bg-1);
    border: 1px solid var(--vx-line);
    border-radius: var(--vx-r-md);
  }

  .record.live {
    border-color: var(--vx-bad);
    background: var(--vx-bad-bg);
  }

  .record .copy {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: 13px;
    color: var(--vx-txt-0);
  }

  .time {
    font-family: var(--vx-mono);
    font-variant-numeric: tabular-nums;
  }

  .dot {
    flex: none;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--vx-bad);
    animation: pulse 1.4s ease-in-out infinite;
  }

  @keyframes pulse {
    0%, 100% { opacity: 1; }
    50% { opacity: 0.35; }
  }

  @media (prefers-reduced-motion: reduce) {
    .dot {
      animation: none;
    }
  }

  .shell > .panes {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(170px, 230px) minmax(0, 1fr);
    gap: 14px;
  }

  .list {
    display: flex;
    flex-direction: column;
    gap: 4px;
    overflow-y: auto;
  }

  .line {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 9px 11px;
    text-align: left;
    font: inherit;
    color: var(--vx-txt-0);
    background: none;
    border: 1px solid transparent;
    border-radius: var(--vx-r-md);
    cursor: pointer;
  }

  .line:hover {
    background: var(--vx-bg-1);
  }

  .line.on {
    background: var(--vx-bg-1);
    border-color: var(--vx-line-2);
  }

  .line-title {
    font-size: 13px;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .line-meta {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11.5px;
    color: var(--vx-txt-2);
  }

  .note {
    min-width: 0;
    overflow-y: auto;
    padding: 4px 6px 12px 16px;
    border-left: 1px solid var(--vx-line);
    font-size: 13.5px;
    line-height: 1.55;
    color: var(--vx-txt-0);
  }

  .note header {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px 14px;
    margin-bottom: 12px;
  }

  .note h2 {
    margin: 0;
    font-size: 17px;
    font-weight: 600;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }

  .note h3 {
    margin: 20px 0 6px;
    font-size: 13px;
    font-weight: 600;
    color: var(--vx-txt-0);
  }

  .note ul {
    margin: 0;
    padding-left: 18px;
    list-style: disc;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .working {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .note .vx-banner {
    margin-bottom: 12px;
  }

  .note .vx-banner span {
    flex: 1;
  }

  .summary,
  .transcript {
    margin: 0;
    max-width: 68ch;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }

  .transcript {
    color: var(--vx-txt-1);
  }

  .todos {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .todos label {
    display: flex;
    align-items: flex-start;
    gap: 9px;
  }

  .todos .added {
    color: var(--vx-txt-2);
  }

  .todos input {
    margin-top: 3px;
    flex: none;
  }

  .add {
    margin-top: 10px;
  }

  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 36px 20px;
    font-size: 13px;
    color: var(--vx-txt-2);
    text-align: center;
    background: var(--vx-bg-1);
    border: 1px dashed var(--vx-line);
    border-radius: var(--vx-r-md);
  }

  .empty p {
    margin: 0;
  }
</style>
