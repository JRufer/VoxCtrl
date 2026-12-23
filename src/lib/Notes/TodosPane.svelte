<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import VxIcon from "../ui/VxIcon.svelte";
  import { REPEATS, grouped, toLocalInput, when, type Repeat, type Todo } from "./daily";

  /** Tray → Notes and to-dos → To-dos: the list the agent keeps, to tick,
   * change and add to without asking it. */
  let { canRepeat }: { canRepeat: boolean } = $props();

  let todos = $state<Todo[] | null>(null);
  let loading = $state(false);
  let error = $state("");
  /** The to-do being ticked or deleted. */
  let busy = $state<string | null>(null);
  let form = $state<{ id: string | null; title: string; notes: string; due: string; repeat: Repeat | ""; hadDue: boolean } | null>(
    null,
  );
  let saving = $state(false);
  let confirmingDelete = $state(false);

  const groups = $derived(todos ? grouped(todos) : []);

  async function load() {
    loading = true;
    try {
      todos = await invoke<Todo[]>("list_todos");
      error = "";
    } catch (e) {
      error = String(e);
    }
    loading = false;
  }

  function edit(todo: Todo | null) {
    confirmingDelete = false;
    form = {
      id: todo?.id ?? null,
      title: todo?.title ?? "",
      notes: todo?.notes ?? "",
      due: toLocalInput(todo?.due_at ?? null),
      repeat: todo?.repeat ?? "",
      hadDue: !!todo?.due_at,
    };
  }

  async function change(id: string, command: string) {
    busy = id;
    try {
      await invoke(command, { id });
      if (form?.id === id) form = null;
      await load();
    } catch (e) {
      error = String(e);
    }
    busy = null;
  }

  async function save(e: SubmitEvent) {
    e.preventDefault();
    if (!form) return;
    saving = true;
    try {
      await invoke("save_todo", {
        id: form.id,
        todo: {
          title: form.title,
          notes: form.notes,
          due_at: form.due ? new Date(form.due).toISOString() : null,
          repeat: form.due && form.repeat ? form.repeat : null,
        },
      });
      form = null;
      await load();
    } catch (e) {
      error = String(e);
    }
    saving = false;
  }

  onMount(() => {
    load();
    // Something may have been added by voice or on the phone.
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  });
</script>

{#snippet editor()}
  {#if form}
    <form class="editor" onsubmit={save}>
      <!-- svelte-ignore a11y_autofocus -->
      <input type="text" class="full" aria-label="To-do" placeholder="What is there to do?" maxlength="300" bind:value={form.title} autofocus />
      <textarea class="full" rows="2" aria-label="Notes" placeholder="Notes" maxlength="2000" bind:value={form.notes}></textarea>
      <div class="row">
        <label>
          <span>Remind me</span>
          <input type="datetime-local" bind:value={form.due} required={form.hadDue} />
        </label>
        {#if canRepeat}
          <label>
            <span>Repeat</span>
            <select bind:value={form.repeat} disabled={!form.due}>
              <option value="">Never</option>
              {#each REPEATS as r (r.value)}<option value={r.value}>{r.label}</option>{/each}
            </select>
          </label>
        {/if}
      </div>
      <div class="row buttons">
        <button type="submit" class="vx-btn vx-primary vx-sm" disabled={saving || !form.title.trim()}>
          {#if saving}<span class="vx-spinner"></span>{/if}
          {form.id ? "Save" : "Add to-do"}
        </button>
        <button type="button" class="vx-btn vx-sm" onclick={() => (form = null)}>Cancel</button>
        {#if form.id}
          {@const id = form.id}
          <span class="grow"></span>
          {#if confirmingDelete}
            <button type="button" class="vx-btn vx-danger vx-sm" onclick={() => change(id, "delete_todo")}>Delete for good</button>
          {:else}
            <button type="button" class="vx-btn vx-sm" onclick={() => (confirmingDelete = true)}>
              <VxIcon name="trash" size={12} /> Delete
            </button>
          {/if}
        {/if}
      </div>
    </form>
  {/if}
{/snippet}

<div class="pane">
  <div class="head">
    <span class="hint">
      {#if loading && !todos}Asking your agent for your to-dos…{:else}The same list on all your devices. Your agent adds
        to it when you ask.{/if}
    </span>
    <button type="button" class="vx-btn vx-primary vx-sm" onclick={() => edit(null)} disabled={!todos}>
      <VxIcon name="plus" size={12} /> New to-do
    </button>
  </div>

  {#if error}
    <div class="vx-banner bad" role="alert">
      <VxIcon name="alert" size={15} /><span>{error}</span>
      <button type="button" class="vx-btn vx-sm" onclick={load}>Try again</button>
    </div>
  {/if}

  {#if form && !form.id}{@render editor()}{/if}

  {#if todos?.length === 0 && !form}
    <p class="none">Nothing to do.</p>
  {/if}

  {#each groups as group (group.label)}
    <div role="group" aria-label={group.label}>
      <h3 class:late={group.label === "Overdue"}>{group.label}</h3>
      <ul>
        {#each group.todos as todo (todo.id)}
          <li>
            {#if form?.id === todo.id}
              {@render editor()}
            {:else}
              <input
                type="checkbox"
                aria-label={todo.repeat ? `Done this time: ${todo.title}` : `Done: ${todo.title}`}
                checked={busy === todo.id}
                disabled={busy !== null}
                onchange={() => change(todo.id, "finish_todo")}
              />
              <button type="button" class="todo" onclick={() => edit(todo)}>
                <span class="title">{todo.title}</span>
                {#if todo.due_at || todo.notes}
                  <span class="meta">
                    {[
                      todo.due_at && when(todo.due_at),
                      REPEATS.find((r) => r.value === todo.repeat)?.label,
                      todo.notes,
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </span>
                {/if}
              </button>
            {/if}
          </li>
        {/each}
      </ul>
    </div>
  {/each}
</div>

<style>
  .pane {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
  }

  .hint,
  .none {
    margin: 0;
    font-size: 12px;
    line-height: 1.48;
    color: var(--vx-txt-2);
  }

  .none {
    padding: 36px 20px;
    text-align: center;
    font-size: 13px;
  }

  h3 {
    margin: 0 0 4px;
    font-size: 12px;
    font-weight: 600;
    color: var(--vx-txt-1);
  }

  h3.late {
    color: var(--vx-bad);
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    border-bottom: 1px solid var(--vx-line);
  }

  /* A box to tick, not the switch checkboxes are elsewhere. */
  li > input[type="checkbox"] {
    appearance: auto;
    flex: none;
    width: 16px;
    height: 16px;
    margin: 11px 2px 0;
    accent-color: var(--vx-cyan-0);
    color-scheme: dark;
    background: none;
    border: 0;
  }

  li > input[type="checkbox"]::after,
  li > input[type="checkbox"]::before {
    content: none;
  }

  .todo {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 9px 6px;
    font: inherit;
    text-align: left;
    color: var(--vx-txt-0);
    background: none;
    border: 0;
    cursor: pointer;
  }

  .todo:hover .title {
    color: var(--vx-cyan-0);
  }

  .title {
    font-size: 13.5px;
    overflow-wrap: anywhere;
  }

  .meta {
    font-size: 11.5px;
    color: var(--vx-txt-2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .editor {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 9px;
    margin: 6px 0 10px;
    padding: 12px;
    background: var(--vx-bg-1);
    border: 1px solid var(--vx-line-2);
    border-radius: var(--vx-r-md);
  }

  .full {
    width: 100%;
    min-width: 0;
    resize: vertical;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
  }

  .row label {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
    color: var(--vx-txt-1);
  }

  input[type="datetime-local"] {
    padding: 7px 10px;
    font: inherit;
    font-size: 13px;
    color: var(--vx-txt-0);
    color-scheme: dark;
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line-2);
    border-radius: var(--vx-r-md);
  }

  .buttons {
    gap: 8px;
  }

  .grow,
  .vx-banner span {
    flex: 1;
  }
</style>
