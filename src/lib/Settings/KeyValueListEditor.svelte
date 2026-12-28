<!--
  An editable list of word → replacement pairs, bound to a string map in the
  config. Used for Features → Snippets and TTS → Pronunciation snippets.

  Rows are edited as a list (so a half-typed row, or two rows mid-edit with the
  same key, are allowed while typing) and written back to `value` as a map:
  blank keys are skipped and keys/values trimmed. `onchange` fires only for
  edits made here, not for the initial normalization.
-->
<script lang="ts">
  import type { Snippet } from "svelte";
  import VxIcon from "../ui/VxIcon.svelte";

  let {
    value = $bindable(),
    title,
    hint,
    addLabel,
    keyPlaceholder,
    valuePlaceholder,
    emptyText,
    class: className = "",
    onchange,
    children,
  }: {
    value: Record<string, string> | undefined;
    title: string;
    hint: string;
    addLabel: string;
    keyPlaceholder: string;
    valuePlaceholder: string;
    emptyText: string;
    class?: string;
    onchange?: () => void;
    /** Settings that belong with the list, shown under it. */
    children?: Snippet;
  } = $props();

  let rows = $state<{ key: string; val: string }[]>(
    Object.entries(value || {}).map(([k, v]) => ({ key: k, val: v as string })),
  );

  let initialized = false;
  $effect(() => {
    const next: Record<string, string> = {};
    for (const { key, val } of rows) {
      if (key.trim()) {
        next[key.trim()] = val.trim();
      }
    }

    const existing = value || {};
    const existingKeys = Object.keys(existing);
    const nextKeys = Object.keys(next);
    const changed =
      existingKeys.length !== nextKeys.length || nextKeys.some((k) => existing[k] !== next[k]);

    if (changed) {
      value = next;
      if (initialized) {
        onchange?.();
      }
    }
    initialized = true;
  });

  function addRow() {
    rows = [...rows, { key: "", val: "" }];
  }

  function removeRow(index: number) {
    rows = rows.filter((_, i) => i !== index);
  }
</script>

<div class={["field-group", className].filter(Boolean).join(" ")}>
  <div class="field-label-row">
    <div class="header-copy">
      <h3>{title}</h3>
      <p class="hint">{hint}</p>
    </div>
    <button class="btn-add-inline" type="button" onclick={addRow}>
      <VxIcon name="plus" size={13} /> {addLabel}
    </button>
  </div>

  <div class="dynamic-list">
    {#each rows as row, idx}
      <div class="dynamic-list-row">
        <input
          type="text"
          class="kv-key"
          placeholder={keyPlaceholder}
          bind:value={rows[idx].key}
        />
        <span class="arrow-sep" aria-hidden="true">→</span>
        <input
          type="text"
          class="kv-val"
          placeholder={valuePlaceholder}
          bind:value={rows[idx].val}
        />
        <button class="btn-remove-inline" type="button" aria-label="Remove item" onclick={() => removeRow(idx)}>
          <VxIcon name="x" size={13} />
        </button>
      </div>
    {/each}
    {#if rows.length === 0}
      <div class="empty-state full-span">
        <p>{emptyText}</p>
      </div>
    {/if}
  </div>
  {@render children?.()}
</div>

<style>
  .header-copy {
    display: flex;
    flex-direction: column;
    gap: 4px;
    flex: 1;
    min-width: 0;
  }

  .header-copy h3,
  .header-copy .hint {
    margin: 0;
  }

  .kv-key {
    flex: 0.42;
    min-width: 0;
  }

  .kv-val {
    flex: 1;
    min-width: 0;
  }

  .arrow-sep {
    color: var(--vx-txt-3);
    font-family: var(--vx-mono);
    font-size: 12px;
  }

  .full-span {
    grid-column: 1 / -1;
    padding: 18px;
  }
</style>
