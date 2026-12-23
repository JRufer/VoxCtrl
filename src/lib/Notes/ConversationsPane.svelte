<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import VxIcon from "../ui/VxIcon.svelte";
  import { conversationTitle, when, type PastConversation, type PastMessages } from "./daily";

  /** Tray → Notes and to-dos → Conversations: what was said to the agent and
   * what it answered, as the service keeps it. `open` is one to show first. */
  let { open = null }: { open?: string | null } = $props();

  interface Retention {
    message_retention_days: number;
    max_message_retention_days: number;
  }

  let list = $state<PastConversation[] | null>(null);
  let selected = $state<string | null>(null);
  let page = $state<PastMessages | null>(null);
  let search = $state("");
  let loading = $state(false);
  let confirmingDelete = $state(false);
  let continuing = $state(false);
  let retention = $state<Retention | null>(null);
  /** A shorter time that was picked, waiting for a yes: it deletes. */
  let shorter = $state<number | null>(null);
  let error = $state("");

  const current = $derived(list?.find((c) => c.session_id === selected) ?? null);
  const found = $derived.by(() => {
    const words = search.trim().toLowerCase();
    return (list ?? []).filter((c) => !words || conversationTitle(c).toLowerCase().includes(words));
  });
  const choices = $derived(
    retention
      ? [...new Set([1, 7, 30, retention.message_retention_days, retention.max_message_retention_days])]
          .filter((d) => d <= retention!.max_message_retention_days)
          .sort((a, b) => a - b)
      : [],
  );
  const days = (n: number) => (n === 1 ? "1 day" : `${n} days`);

  async function attempt(action: () => Promise<unknown>) {
    error = "";
    loading = true;
    try {
      await action();
    } catch (e) {
      error = String(e);
    }
    loading = false;
  }

  const load = (pick: string | null) =>
    attempt(async () => {
      list = await invoke<PastConversation[]>("list_conversations");
      const next = pick ?? list[0]?.session_id ?? null;
      if (next) await show(next);
      else page = null;
    });

  async function show(id: string) {
    selected = id;
    page = null;
    confirmingDelete = false;
    continuing = false;
    const got = await invoke<PastMessages>("get_conversation", { id, before: null });
    if (selected === id) page = got;
  }

  const earlier = () =>
    attempt(async () => {
      const [id, shown] = [selected, page!];
      const got = await invoke<PastMessages>("get_conversation", { id, before: shown.before });
      if (selected === id) page = { messages: [...got.messages, ...shown.messages], before: got.before };
    });

  const goOn = () =>
    attempt(async () => {
      await invoke("continue_conversation", { id: selected });
      continuing = true;
    });

  const remove = () =>
    attempt(async () => {
      await invoke("delete_conversation", { id: selected });
      selected = null;
      await load(null);
    });

  async function keepFor(n: number) {
    shorter = null;
    await attempt(async () => {
      retention = await invoke<Retention>("set_message_retention", { days: n });
    });
  }

  function pickRetention(e: Event) {
    const n = Number((e.currentTarget as HTMLSelectElement).value);
    if (n < retention!.message_retention_days) shorter = n;
    else keepFor(n);
  }

  // The first look, and a notification clicked while the window is open.
  $effect(() => {
    load(open);
  });

  onMount(() => {
    invoke<Retention>("message_retention")
      .then((r) => (retention = r))
      .catch(() => {});
  });
</script>

{#if error}
  <div class="vx-banner bad" role="alert"><VxIcon name="alert" size={15} /><span>{error}</span></div>
{/if}

<div class="panes">
  <div class="side">
    <input type="search" placeholder="Search" aria-label="Search conversations" bind:value={search} />
    <nav aria-label="Conversations">
      {#each found as c (c.session_id)}
        <button
          type="button"
          class="line"
          class:on={c.session_id === selected}
          aria-current={c.session_id === selected ? "true" : undefined}
          onclick={() => attempt(() => show(c.session_id))}
        >
          <span class="line-title">{conversationTitle(c)}</span>
          <span class="line-meta">{when(c.last_used_at)}</span>
        </button>
      {:else}
        <p class="hint">
          {#if !list}{loading ? "Asking your agent…" : ""}{:else}{search ? "None found." : "No conversations yet."}{/if}
        </p>
      {/each}
    </nav>
    {#if retention}
      <div class="keep">
        <label>
          <span>Keep for</span>
          <select value={shorter ?? retention.message_retention_days} onchange={pickRetention} disabled={loading}>
            {#each choices as n (n)}<option value={n}>{days(n)}</option>{/each}
          </select>
        </label>
        {#if shorter !== null}
          <p class="hint" role="alert">
            Messages older than {days(shorter)} are deleted for good, on all your devices.
          </p>
          <div class="actions">
            <button type="button" class="vx-btn vx-danger vx-sm" onclick={() => keepFor(shorter!)}>Shorten</button>
            <button type="button" class="vx-btn vx-sm" onclick={() => (shorter = null)}>Cancel</button>
          </div>
        {/if}
      </div>
    {/if}
  </div>

  <article aria-label={current ? conversationTitle(current) : "Conversation"}>
    {#if selected}
      <header>
        <h2>{current ? conversationTitle(current) : "Conversation"}</h2>
        <div class="actions">
          <button type="button" class="vx-btn vx-primary vx-sm" onclick={goOn} disabled={loading || !page}>Continue</button>
          {#if confirmingDelete}
            <button type="button" class="vx-btn vx-danger vx-sm" onclick={remove}>Delete for good</button>
            <button type="button" class="vx-btn vx-sm" onclick={() => (confirmingDelete = false)}>Keep it</button>
          {:else}
            <button type="button" class="vx-btn vx-sm" onclick={() => (confirmingDelete = true)}>
              <VxIcon name="trash" size={12} /> Delete
            </button>
          {/if}
        </div>
      </header>
      {#if continuing}
        <div class="vx-banner cyan" role="status">
          <VxIcon name="info" size={15} /><span>The next thing you say to your agent goes on from here.</span>
        </div>
      {/if}
      {#if page}
        {#if page.before !== null}
          <button type="button" class="vx-btn vx-sm" onclick={earlier} disabled={loading}>Show earlier messages</button>
        {/if}
        {#each page.messages as m (m.seq)}
          <div class="message" class:mine={m.role === "user"}>
            <span class="who">{m.role === "user" ? "You" : "Agent"}</span>
            <p>{m.content}</p>
          </div>
        {/each}
      {:else if loading}
        <p class="hint">Fetching the conversation…</p>
      {/if}
    {/if}
  </article>
</div>

<style>
  .panes {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(170px, 230px) minmax(0, 1fr);
    gap: 14px;
  }

  .side {
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  nav {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .line {
    flex: none;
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

  .line-meta,
  .who {
    font-size: 11.5px;
    color: var(--vx-txt-2);
  }

  .keep {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 9px;
    border-top: 1px solid var(--vx-line);
  }

  .keep label {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 12.5px;
    color: var(--vx-txt-1);
  }

  .hint {
    margin: 0;
    font-size: 12px;
    line-height: 1.48;
    color: var(--vx-txt-2);
  }

  article {
    min-width: 0;
    overflow-y: auto;
    padding: 4px 6px 12px 16px;
    border-left: 1px solid var(--vx-line);
    font-size: 13.5px;
    line-height: 1.55;
    color: var(--vx-txt-0);
  }

  header {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px 14px;
    margin-bottom: 12px;
  }

  h2 {
    margin: 0;
    font-size: 17px;
    font-weight: 600;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .message {
    margin-top: 14px;
  }

  .message p {
    margin: 0;
    max-width: 68ch;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }

  .message.mine p {
    color: var(--vx-txt-1);
  }
</style>
