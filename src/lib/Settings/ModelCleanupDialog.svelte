<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import type { AppConfig } from "../../stores/config";
  import { config, saveConfig } from "../../stores/config";
  import VxModal from "../ui/VxModal.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import CustomSelect from "./CustomSelect.svelte";
  import type { RemoteFallback } from "./remote-fallback";
  import {
    formatBytes,
    keptItems,
    removableItems,
    resultSummary,
    selectedBytes,
    type CleanupPlan,
    type CleanupResult,
  } from "./model-cleanup";

  let {
    cfg = $bindable(),
    fallbackChoices,
    onClose,
  }: {
    cfg: AppConfig;
    fallbackChoices: { value: RemoteFallback; label: string }[];
    onClose: () => void;
  } = $props();

  let usesServer = $derived(cfg.engine.backend === "remote-openai");
  let fallback = $state<RemoteFallback>(cfg.engine.remote_openai?.fallback ?? "none");

  let plan = $state<CleanupPlan | null>(null);
  let selected = $state<Set<string>>(new Set());
  let loading = $state(true);
  let running = $state(false);
  let error = $state<string | null>(null);
  let result = $state<CleanupResult | null>(null);

  let removable = $derived(removableItems(plan));
  let kept = $derived(keptItems(plan));
  let freeing = $derived(selectedBytes(plan, selected));
  let summary = $derived(result ? resultSummary(result) : null);

  async function loadPlan() {
    loading = true;
    error = null;
    try {
      const next = await invoke<CleanupPlan>("plan_model_cleanup", { fallback: usesServer ? fallback : "none" });
      plan = next;
      selected = new Set(removableItems(next).map((item) => item.id));
    } catch (e) {
      error = String(e);
      plan = null;
    } finally {
      loading = false;
    }
  }

  onMount(async () => {
    try {
      await saveConfig(cfg);
    } catch (e) {
      error = String(e);
      loading = false;
      return;
    }
    await loadPlan();
  });

  function toggle(id: string) {
    const next = new Set(selected);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    selected = next;
  }

  async function run() {
    running = true;
    error = null;
    try {
      if (usesServer && (cfg.engine.remote_openai.fallback ?? "none") !== fallback) {
        cfg.engine.remote_openai.fallback = fallback;
        config.set(cfg);
        await saveConfig(cfg);
      }
      result = await invoke<CleanupResult>("run_model_cleanup", { ids: [...selected] });
      await loadPlan();
    } catch (e) {
      error = String(e);
    } finally {
      running = false;
    }
  }
</script>

<VxModal title="Clean up models" eyebrow="// storage · cleanup" titleId="cleanup-title" maxWidth="540px" {onClose}>
  <p class="hint" style="margin: 0;">
    Removes downloaded models this computer no longer uses. Custom voices are never removed, and
    neither is anything in use.
  </p>

  {#if usesServer}
    <label class="field">
      <span>Fallback engine</span>
      <CustomSelect bind:value={fallback} options={fallbackChoices} onchange={loadPlan} disabled={running} />
    </label>
    {#if fallback === "none"}
      <div class="vx-banner bad" data-testid="cleanup-no-fallback">
        <VxIcon name="alert" size={15} />
        <span>With no fallback, dictation fails with an error whenever the server can't be reached.</span>
      </div>
    {:else}
      <p class="hint" style="margin: 0;">
        This engine's model is kept so dictation still works when the server can't be reached.
      </p>
    {/if}
  {/if}

  {#if summary}
    <div class="vx-banner" class:good={summary.ok} class:bad={!summary.ok} data-testid="cleanup-result">
      <VxIcon name={summary.ok ? "check-circle" : "alert"} size={15} />
      <span>{summary.text}</span>
    </div>
  {/if}
  {#if error}
    <div class="vx-banner bad" data-testid="cleanup-error">
      <VxIcon name="alert" size={15} />
      <span>{error}</span>
    </div>
  {/if}

  {#if loading}
    <p class="hint" style="margin: 0;">Looking for downloaded models…</p>
  {:else if plan}
    {#if removable.length > 0}
      <h5 class="vx-label">Not in use</h5>
      <ul class="items" data-testid="cleanup-removable">
        {#each removable as item (item.id)}
          <li>
            <label>
              <input
                type="checkbox"
                checked={selected.has(item.id)}
                onchange={() => toggle(item.id)}
                disabled={running}
              />
              <span class="name">{item.label}</span>
              <span class="size">{formatBytes(item.bytes)}</span>
            </label>
          </li>
        {/each}
      </ul>
    {:else if !result}
      <p class="hint" data-testid="cleanup-nothing">Nothing to remove: every downloaded model is in use.</p>
    {/if}

    {#if kept.length > 0}
      <h5 class="vx-label">Kept</h5>
      <ul class="items kept" data-testid="cleanup-kept">
        {#each kept as item (item.id)}
          <li>
            <span class="name">{item.label}</span>
            <span class="vx-pill">{item.kept_because}</span>
            <span class="size">{formatBytes(item.bytes)}</span>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}

  {#snippet footer()}
    <button type="button" class="vx-btn vx-ghost" onclick={onClose}>{result ? "Done" : "Cancel"}</button>
    {#if removable.length > 0}
      <button
        type="button"
        class="vx-btn vx-danger"
        onclick={run}
        disabled={running || loading || selected.size === 0}
        data-testid="cleanup-run"
      >
        <VxIcon name="trash" size={14} />
        {running ? "Removing…" : `Remove ${selected.size} and free ${formatBytes(freeing)}`}
      </button>
    {/if}
  {/snippet}
</VxModal>

<style>
  h5 {
    margin: 4px 0 0;
  }

  .items {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .items li,
  .items label {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 12.5px;
  }

  .items label {
    width: 100%;
    cursor: pointer;
  }

  .items li {
    padding: 8px 12px;
    border-radius: 8px;
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
  }

  .kept li {
    background: rgba(255, 255, 255, 0.02);
    border-color: var(--vx-line-subtle);
  }

  .name {
    flex: 1;
    color: var(--vx-txt-0);
    font-weight: 500;
  }

  .kept .name {
    color: var(--vx-txt-1);
    font-weight: 400;
  }

  .size {
    font-family: var(--vx-mono);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--vx-txt-2);
    min-width: 64px;
    text-align: right;
  }
</style>
