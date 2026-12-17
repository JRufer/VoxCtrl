<script lang="ts">
  import type { AppConfig } from "../../stores/config";
  import { invoke } from "@tauri-apps/api/core";
  import { untrack } from "svelte";
  import VxIcon from "../ui/VxIcon.svelte";

  /** Settings → AI Agent → Memory: the facts the hosted agent keeps about the
   * user (their memory file), kept with their account so the phone shares it.
   * The agent adds to it when told something worth keeping; here the user can
   * read it, correct it and save it back. */
  let { cfg, name, canLoad } = $props<{ cfg: AppConfig; name: string; canLoad: boolean }>();

  interface MemoryFile {
    text: string;
    updated_at: string | null;
    max_chars: number;
  }

  let memory = $state<MemoryFile | null>(null);
  let draft = $state("");
  let error = $state<string | null>(null);
  let note = $state<string | null>(null);
  let loading = $state(false);
  let saving = $state(false);
  const changed = $derived(memory !== null && draft !== memory.text);
  const length = $derived([...(draft ?? "").trim()].length);
  const tooLong = $derived(memory !== null && length > memory.max_chars);
  /** The connection the file comes from: load it again when this changes. */
  const source = $derived(
    [cfg.agent.on_server, cfg.agent.kind, cfg.agent.url, cfg.agent.api_key, cfg.engine?.remote_openai?.endpoint].join("|"),
  );

  async function load(keepEdits: boolean) {
    if (keepEdits && changed) return;
    loading = true;
    error = null;
    note = null;
    try {
      const answer = await invoke<MemoryFile>("agent_memory", { config: cfg });
      if (typeof answer?.text !== "string") throw new Error("The agent gave no memory file.");
      memory = answer;
      draft = answer.text;
    } catch (e: any) {
      memory = null;
      error = e.toString();
    } finally {
      loading = false;
    }
  }

  /** Save: the agent reads all of it on every turn, so the next question uses it. */
  async function save() {
    if (!memory) return;
    saving = true;
    error = null;
    note = null;
    try {
      memory = await invoke<MemoryFile>("save_agent_memory", { config: cfg, text: draft, maxChars: memory.max_chars });
      draft = memory.text;
      note = `Saved. Your next question to ${name} uses it.`;
    } catch (e: any) {
      error = e.toString();
    } finally {
      saving = false;
    }
  }

  $effect(() => {
    source;
    if (canLoad) untrack(() => load(true));
  });
</script>

<div class="vx-card" data-testid="agent-memory-card">
  <div class="vx-card-head">
    <h3 class="vx-card-title"><VxIcon name="bot" size={14} /> Memory</h3>
  </div>
  <div class="vx-card-body padded">
    <div class="vx-row-copy" style="padding-bottom: 8px;">
      <span class="vx-row-label">What {name} remembers about you</span>
      <span class="vx-row-hint">
        Tell {name} something to keep ("remember our home is Huntsville, Alabama", "my birthday is 3 May") and it
        is saved here. {name} reads all of it with every question, so it is never forgotten. It is kept with your
        agent account, so your phone uses the same memory. Edit it freely: one fact per line, under any heading.
      </span>
    </div>
    <textarea
      class="full mono memory-text"
      rows="10"
      bind:value={draft}
      oninput={() => (note = null)}
      disabled={!memory || saving}
      placeholder={loading ? "Loading…" : `Nothing saved yet. Tell ${name} something to remember, or write it here.`}
      spellcheck="true"
      data-testid="agent-memory"
    ></textarea>
    <div class="memory-actions">
      <span class="vx-row-hint" class:bad-text={tooLong}>
        {#if memory}{length.toLocaleString()} of {memory.max_chars.toLocaleString()} characters{/if}
      </span>
      <span class="memory-buttons">
        {#if changed}
          <button type="button" class="vx-btn" onclick={() => memory && (draft = memory.text)} disabled={saving}>
            Discard
          </button>
          <button
            type="button"
            class="vx-btn vx-primary"
            onclick={save}
            disabled={saving || tooLong}
            data-testid="agent-memory-save"
          >
            {#if saving}<span class="vx-spinner"></span>{:else}<VxIcon name="check" size={14} />{/if} Save memory
          </button>
        {:else}
          <button type="button" class="vx-btn" onclick={() => load(false)} disabled={loading || !canLoad}>
            {#if loading}<span class="vx-spinner"></span>{:else}<VxIcon name="download" size={14} />{/if} Fetch again
          </button>
        {/if}
      </span>
    </div>
    {#if error}
      <span class="hint bad-text" role="alert">{error}</span>
    {:else if note}
      <span class="hint" role="status">{note}</span>
    {:else if changed}
      <span class="hint">Not in use yet. Press <strong>Save memory</strong> to send it to {name}.</span>
    {/if}
  </div>
</div>

<style>
  .memory-text {
    resize: vertical;
    min-height: 160px;
    line-height: 1.5;
  }
  .memory-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    padding-top: 8px;
  }
  .memory-buttons {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
</style>
