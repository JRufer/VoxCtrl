<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { config, configDirty } from "../../stores/config";
  import type { OutputTarget } from "../Settings/routing-types";
  import CustomSelect from "../Settings/CustomSelect.svelte";
  import VxTopbar from "../ui/VxTopbar.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import VxKeycap from "../ui/VxKeycap.svelte";
  import {
    applyFilters,
    groupByDay,
    highlight,
    PERIOD_OPTIONS,
    targetIds,
    terms,
    type Entry,
    type Period,
  } from "./search";

  type Status = {
    enabled: boolean;
    persisting: boolean;
    persist_error: string | null;
    key_store: string;
    count: number;
  };
  type Speech = { id: number; phase: "preparing" | "speaking" };

  const PREPARE_TIMEOUT_MS = 90_000;

  let entries = $state<Entry[]>([]);
  let status = $state<Status | null>(null);
  let query = $state("");
  let appliedQuery = $state("");
  let targetFilter = $state("");
  let period = $state<Period>("any");
  let now = $state(new Date());
  let searchEl = $state<HTMLInputElement | null>(null);
  let targets = $state<OutputTarget[]>([]);
  let confirmClear = $state(false);
  let notice = $state("");
  let sendTo = $state<Record<number, string>>({});
  let speech = $state<Speech | null>(null);
  let showPrivacy = $state(false);
  let prepareTimer: ReturnType<typeof setTimeout> | null = null;

  const AGE_OPTIONS = [
    { value: 1, label: "1 hour" },
    { value: 24, label: "24 hours" },
    { value: 168, label: "7 days" },
    { value: 720, label: "30 days" },
    { value: 0, label: "Until the limit pushes them out" },
  ];

  function markDirty() {
    config.set($config);
    configDirty.set(true);
  }

  async function refresh() {
    const asked = query;
    try {
      const view = await invoke<{ entries: Entry[]; status: Status }>("get_history", { query: asked });
      entries = view.entries;
      status = view.status;
      appliedQuery = asked;
      now = new Date();
    } catch (e) {
      console.error("get_history failed:", e);
    }
  }

  let searchTimer: ReturnType<typeof setTimeout> | null = null;
  function onSearch() {
    if (searchTimer) clearTimeout(searchTimer);
    searchTimer = setTimeout(refresh, 150);
  }

  function clearSearch() {
    if (searchTimer) clearTimeout(searchTimer);
    query = "";
    targetFilter = "";
    period = "any";
    refresh();
  }

  function onSearchKey(e: KeyboardEvent) {
    if (e.key === "Escape" && query) {
      e.preventDefault();
      e.stopPropagation();
      if (searchTimer) clearTimeout(searchTimer);
      query = "";
      refresh();
    }
  }

  function onWindowKey(e: KeyboardEvent) {
    const inField =
      e.target instanceof HTMLElement &&
      (e.target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(e.target.tagName));
    const find = (e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === "f";
    if (find || (e.key === "/" && !inField && !e.ctrlKey && !e.metaKey && !e.altKey)) {
      if (!searchEl) return;
      e.preventDefault();
      searchEl.focus();
      searchEl.select();
    }
  }

  function flash(message: string) {
    notice = message;
    setTimeout(() => {
      if (notice === message) notice = "";
    }, 4000);
  }

  async function copy(entry: Entry) {
    try {
      await navigator.clipboard.writeText(entry.text);
      flash("Copied to the clipboard.");
    } catch (e) {
      flash(`Couldn't copy: ${e}`);
    }
  }

  async function paste(entry: Entry) {
    try {
      await invoke("paste_history_entry", { id: entry.id });
    } catch (e) {
      flash(`Couldn't type it: ${e}`);
    }
  }

  async function send(entry: Entry, targetId: string) {
    if (!targetId) return;
    try {
      await invoke("send_history_entry", { id: entry.id, targetId });
      const label = targets.find((t) => t.id === targetId)?.label ?? targetId;
      flash(`Sent to ${label}.`);
    } catch (e) {
      flash(`Couldn't send it: ${e}`);
    }
    sendTo[entry.id] = "";
  }

  function speechDone() {
    if (prepareTimer) clearTimeout(prepareTimer);
    prepareTimer = null;
    speech = null;
  }

  async function speak(entry: Entry) {
    if (speech) return;
    speech = { id: entry.id, phase: "preparing" };
    prepareTimer = setTimeout(() => {
      if (speech?.phase === "preparing") {
        speechDone();
        flash("The voice didn't start. Check Settings → TTS.");
      }
    }, PREPARE_TIMEOUT_MS);
    try {
      await invoke("speak_history_entry", { id: entry.id });
    } catch (e) {
      speechDone();
      flash(`Couldn't read it aloud: ${e}`);
    }
  }

  async function stopSpeaking() {
    try {
      await invoke("stop_tts");
    } finally {
      speechDone();
    }
  }

  async function remove(entry: Entry) {
    await invoke("delete_history_entry", { id: entry.id });
    entries = entries.filter((e) => e.id !== entry.id);
  }

  async function clearAll() {
    await invoke("clear_history");
    confirmClear = false;
    await refresh();
  }

  function when(at: number): string {
    const d = new Date(at * 1000);
    const today = new Date();
    const sameDay = d.toDateString() === today.toDateString();
    const time = d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
    return sameDay ? time : `${d.toLocaleDateString([], { month: "short", day: "numeric" })}, ${time}`;
  }

  let searchTerms = $derived(terms(appliedQuery));
  let shown = $derived(applyFilters(entries, targetFilter, period, now));
  let groups = $derived(groupByDay(shown, now));
  let filtering = $derived(appliedQuery.trim() !== "" || targetFilter !== "" || period !== "any");

  let targetOptions = $derived.by(() => {
    const labels = new Map<string, string>();
    for (const e of entries) {
      const ids = targetIds(e);
      if (ids.length === 1 && !labels.has(ids[0])) labels.set(ids[0], e.target_label || ids[0]);
      else for (const id of ids) if (!labels.has(id)) labels.set(id, id);
    }
    for (const t of targets) if (labels.has(t.id)) labels.set(t.id, t.label || t.id);
    if (targetFilter && !labels.has(targetFilter)) {
      labels.set(targetFilter, targets.find((t) => t.id === targetFilter)?.label || targetFilter);
    }
    return [
      { value: "", label: "All targets" },
      ...[...labels].map(([value, label]) => ({ value, label })).sort((a, b) => a.label.localeCompare(b.label)),
    ];
  });

  let sendOptions = $derived([
    { value: "", label: "Send to…" },
    ...targets.map((t) => ({ value: t.id, label: t.label || t.id })),
  ]);

  onMount(() => {
    refresh();
    invoke<OutputTarget[]>("get_targets")
      .then((t) => (targets = t))
      .catch(() => {});
    const unlisteners = [
      listen("history-changed", () => refresh()),
      listen("tts-playback-start", () => {
        if (speech) {
          if (prepareTimer) clearTimeout(prepareTimer);
          prepareTimer = null;
          speech = { ...speech, phase: "speaking" };
        }
      }),
      listen("tts-playback-end", () => speechDone()),
      listen<string>("tts-error", (e) => {
        if (speech) flash(`Couldn't read it aloud: ${e.payload}`);
        speechDone();
      }),
    ];
    return () => {
      if (prepareTimer) clearTimeout(prepareTimer);
      unlisteners.forEach((u) => u.then((f) => f()));
    };
  });
</script>

<svelte:window onkeydown={onWindowKey} />

<main class="vx-win history-root">
  <VxTopbar scope="history">
    {#snippet right()}
      {#if !$config.history?.enabled}
        <span class="vx-pill">Off</span>
      {:else if status?.persisting}
        <span class="vx-pill good"><VxIcon name="lock" size={11} /> Encrypted</span>
      {:else}
        <span class="vx-pill">In memory</span>
      {/if}
      <button
        type="button"
        class={showPrivacy ? "vx-btn vx-primary vx-sm" : "vx-btn vx-sm"}
        aria-expanded={showPrivacy}
        onclick={() => (showPrivacy = !showPrivacy)}
      >
        <VxIcon name="shield" size={13} />
        {showPrivacy ? "Done" : "Privacy settings"}
      </button>
    {/snippet}
  </VxTopbar>

  <div class="history-shell">
    <div class="status-subline">
      {#if !$config.history?.enabled}
        History is off.
      {:else if status?.persisting}
        Kept between restarts, encrypted in {status.key_store}.
      {:else}
        Kept in memory only. Gone when VoxCtrl quits.
      {/if}
    </div>

    {#if showPrivacy && $config.history}
      <section class="vx-card privacy">
        <div class="vx-card-head">
          <span class="vx-card-title"><VxIcon name="shield" size={13} /> Privacy &amp; Retention</span>
          <span class="vx-pill good"><VxIcon name="check" size={11} /> Auto-saved</span>
        </div>
        <div class="vx-card-body padded">
          <label class="field">
            <span>Keep a history of dictations</span>
            <input type="checkbox" bind:checked={$config.history.enabled} onchange={markDirty} />
          </label>

          {#if $config.history.enabled}
            <label class="field">
              <span>
                Keep history between restarts
                <small class="hint">
                  Saved encrypted, with the key in {status?.key_store ?? "the system keyring"}, so other
                  apps can't read the file. Turning this off deletes the file and the key.
                </small>
              </span>
              <input type="checkbox" bind:checked={$config.history.persist} onchange={markDirty} />
            </label>
            {#if status?.persist_error}
              <div class="vx-banner warn" role="alert">
                <VxIcon name="alert" size={15} />
                <span>History isn't being saved: {status.persist_error}. It stays in memory only.</span>
              </div>
            {/if}

            <div class="vx-grid-2">
              <label class="field">
                <span>Most dictations to keep</span>
                <input
                  type="number"
                  min="1"
                  max="1000"
                  bind:value={$config.history.max_entries}
                  onchange={markDirty}
                />
              </label>

              <div class="field">
                <span>Forget dictations after</span>
                <CustomSelect
                  bind:value={$config.history.max_age_hours}
                  options={AGE_OPTIONS}
                  onchange={markDirty}
                />
              </div>
            </div>

            <label class="field">
              <span>
                Let MCP clients read recent dictations
                <small class="hint">
                  Off by default. When on, any program that can connect to VoxCtrl's MCP server can read
                  what you dictated.
                </small>
              </span>
              <input type="checkbox" bind:checked={$config.history.mcp_access} onchange={markDirty} />
            </label>
          {/if}
          <p class="hint">
            To keep a target's dictation out of history, open it in Settings → Output Commands and tick
            "Don't keep in history".
          </p>
        </div>
      </section>
    {/if}

    {#if $config.history?.enabled !== false}
      <div class="toolbar">
        <div class="search-wrap">
          <span class="search-ico" aria-hidden="true"><VxIcon name="search" size={14} /></span>
          <input
            type="search"
            placeholder="Search history"
            aria-label="Search history"
            title="Words in any order. Put a phrase in quotes to match it exactly. Ctrl+F or / to jump here, Esc to clear."
            bind:this={searchEl}
            bind:value={query}
            oninput={onSearch}
            onkeydown={onSearchKey}
          />
          {#if !query}
            <span class="search-kbd" aria-hidden="true"><VxKeycap keys={["/"]} size="sm" /></span>
          {/if}
        </div>
        {#if confirmClear}
          <button type="button" class="vx-btn vx-danger vx-sm" onclick={clearAll}>Clear all {status?.count ?? ""}</button>
          <button type="button" class="vx-btn vx-sm" onclick={() => (confirmClear = false)}>Cancel</button>
        {:else}
          <button
            type="button"
            class="vx-btn vx-danger vx-sm"
            onclick={() => (confirmClear = true)}
            disabled={!status?.count}
          >
            <VxIcon name="trash" size={13} /> Clear all
          </button>
        {/if}
      </div>

      {#if (status?.count ?? 0) > 0 || filtering}
        <div class="filters">
          {#if targetOptions.length > 2 || targetFilter}
            <div class="filter" role="group" aria-label="Filter by target">
              <CustomSelect bind:value={targetFilter} options={targetOptions} />
            </div>
          {/if}
          <div class="filter" role="group" aria-label="Filter by time">
            <CustomSelect bind:value={period} options={PERIOD_OPTIONS} />
          </div>
          {#if filtering}
            <span class="count" role="status">
              {shown.length} of {status?.count ?? entries.length}
              {(status?.count ?? entries.length) === 1 ? "dictation" : "dictations"}
            </span>
            <button type="button" class="vx-btn vx-ghost vx-sm" onclick={clearSearch}>Clear search</button>
          {/if}
        </div>
      {/if}

      {#if notice}
        <div class="vx-banner cyan notice" role="status">
          <VxIcon name="info" size={14} />
          <span>{notice}</span>
        </div>
      {/if}

      <div class="list-area">
        {#if shown.length === 0}
          <div class="empty-card">
            <VxIcon name="clock" size={20} />
            <p class="empty">
              {filtering ? "Nothing in history matches that." : "Nothing dictated yet."}
            </p>
          </div>
        {:else}
          {#each groups as group (group.day)}
            <h2 class="day">{group.day}</h2>
            <ul class="entries">
              {#each group.entries as entry (entry.id)}
                <li class="entry">
                  <div class="meta">
                    <span class="time">{when(entry.at)}</span>
                    <span class="target">→ {#each highlight(entry.target_label, searchTerms) as seg, i (i)}{#if seg.match}<mark>{seg.text}</mark>{:else}{seg.text}{/if}{/each}</span>
                  </div>
                  <!-- One line: the text keeps its own spacing (pre-wrap). -->
                  <p class="text">{#each highlight(entry.text, searchTerms) as seg, i (i)}{#if seg.match}<mark>{seg.text}</mark>{:else}{seg.text}{/if}{/each}</p>
                  <div class="actions">
                    <button type="button" class="vx-btn vx-sm" onclick={() => copy(entry)}>
                      <VxIcon name="copy" size={12} /> Copy
                    </button>
                    <button
                      type="button"
                      class="vx-btn vx-sm"
                      title="Hide this window and type this into the window you were using"
                      onclick={() => paste(entry)}
                    >
                      <VxIcon name="keyboard" size={12} /> Type again
                    </button>
                    {#if $config.tts?.enabled}
                      {#if speech?.id === entry.id && speech.phase === "preparing"}
                        <button type="button" class="vx-btn vx-sm busy" disabled aria-busy="true">
                          <span class="vx-spinner" aria-hidden="true"></span> Preparing voice…
                        </button>
                      {:else if speech?.id === entry.id}
                        <button type="button" class="vx-btn vx-cyan-outline vx-sm speaking" onclick={stopSpeaking}>
                          <span class="pulse" aria-hidden="true"></span> Speaking · Stop
                        </button>
                      {:else}
                        <button
                          type="button"
                          class="vx-btn vx-sm"
                          disabled={speech !== null}
                          title={speech ? "Another dictation is being read aloud" : undefined}
                          onclick={() => speak(entry)}
                        >
                          <VxIcon name="volume" size={12} /> Read aloud
                        </button>
                      {/if}
                    {/if}
                    {#if targets.length > 0}
                      <div class="send">
                        <CustomSelect
                          bind:value={sendTo[entry.id]}
                          options={sendOptions}
                          defaultToFirst
                          onchange={(v) => send(entry, v)}
                        />
                      </div>
                    {/if}
                    <button
                      type="button"
                      class="vx-btn vx-danger vx-sm delete-btn"
                      aria-label="Delete this dictation"
                      onclick={() => remove(entry)}
                    >
                      <VxIcon name="trash" size={12} /> Delete
                    </button>
                  </div>
                </li>
              {/each}
            </ul>
          {/each}
        {/if}
      </div>
    {:else}
      <div class="empty-card">
        <VxIcon name="shield" size={20} />
        <p class="empty">
          History is off, so nothing you dictate is kept. Turn it on in Privacy settings above.
        </p>
      </div>
    {/if}
  </div>
</main>

<style>
  .history-shell {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 18px 16px;
    overflow: hidden;
  }

  .status-subline {
    font-size: 12px;
    color: var(--vx-txt-2);
    flex: none;
  }

  .privacy {
    flex: none;
    max-height: 52vh;
    overflow-y: auto;
  }

  .privacy small.hint {
    display: block;
    font-weight: 400;
    margin-top: 2px;
  }

  .toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
  }

  .search-wrap {
    position: relative;
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
  }

  .search-ico {
    position: absolute;
    left: 11px;
    color: var(--vx-txt-3);
    pointer-events: none;
    display: inline-flex;
  }

  .search-wrap input[type="search"] {
    width: 100%;
    padding-left: 32px;
    padding-right: 36px;
  }

  .search-kbd {
    position: absolute;
    right: 8px;
    pointer-events: none;
    opacity: 0.75;
  }

  .filters {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    flex: none;
  }

  .filter {
    min-width: 148px;
  }

  .filter :global(.custom-select-trigger) {
    height: 30px;
    padding: 0 10px;
    font-size: 12px;
  }

  .count {
    font-family: var(--vx-mono);
    font-size: 11.5px;
    color: var(--vx-txt-2);
  }

  .notice {
    flex: none;
    padding: 8px 12px;
  }

  .day {
    font-family: var(--vx-mono);
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.12em;
    color: var(--vx-cyan-2);
    margin: 14px 0 8px;
  }

  .day::before {
    content: "// ";
    opacity: 0.7;
  }

  .day:first-child {
    margin-top: 2px;
  }

  mark {
    border-radius: 3px;
    padding: 0 2px;
    color: var(--vx-cyan-1);
    background: rgba(34, 212, 239, 0.24);
  }

  .list-area {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding-right: 4px;
  }

  .entries {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .entry {
    display: flex;
    flex-direction: column;
    gap: 8px;
    background: var(--vx-bg-1);
    border: 1px solid var(--vx-line);
    border-radius: var(--vx-r-md);
    padding: 12px 14px;
    transition: border-color 0.14s ease;
  }

  .entry:hover {
    border-color: var(--vx-line-2);
  }

  .meta {
    display: flex;
    align-items: center;
    gap: 8px;
    font-family: var(--vx-mono);
    font-size: 11px;
    color: var(--vx-txt-2);
  }

  .meta .target {
    color: var(--vx-cyan-2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .text {
    margin: 0;
    font-size: 13px;
    line-height: 1.5;
    color: var(--vx-txt-0);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .delete-btn {
    margin-left: auto;
  }

  .send {
    min-width: 140px;
  }

  .send :global(.custom-select-trigger) {
    height: 30px;
    padding: 0 10px;
    font-size: 11.5px;
    font-weight: 600;
  }

  .empty-card {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 36px 20px;
    color: var(--vx-txt-2);
    border: 1px dashed var(--vx-line);
    border-radius: var(--vx-r-md);
    background: var(--vx-bg-1);
    text-align: center;
  }

  .empty {
    margin: 0;
    font-size: 13px;
    color: var(--vx-txt-2);
  }

  .busy {
    opacity: 0.9;
    cursor: progress;
  }

  .pulse {
    display: inline-block;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: currentColor;
    animation: pulse 1s ease-in-out infinite;
  }

  @keyframes pulse {
    0%, 100% { opacity: 1; }
    50% { opacity: 0.3; }
  }
</style>
