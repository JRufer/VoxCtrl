<script lang="ts">
  /**
   * The Remote Speech Engine's Model field: a dropdown grouped by engine with
   * each engine's detail levels (see `remote-models.ts`), plus "Other model…"
   * for an id the list doesn't have, which reveals a text field.
   */
  import CustomSelect from "./CustomSelect.svelte";
  import { CUSTOM_MODEL, isListedModel, remoteModelOptions } from "./remote-models";

  let {
    value = $bindable(),
    discovered = [],
    onchange,
  }: {
    value: string;
    /** Model ids the connected server listed at `/v1/models`. */
    discovered?: string[];
    onchange?: () => void;
  } = $props();

  let options = $derived(remoteModelOptions(discovered));

  /** Typing an id by hand: chosen from the list, or the saved id isn't in it. */
  let typing = $state(false);
  let custom = $derived(typing || (!!value && !isListedModel(value, discovered)));

  function pick(choice: string) {
    if (choice === CUSTOM_MODEL) {
      typing = true;
      return;
    }
    typing = false;
    value = choice;
    onchange?.();
  }
</script>

<div class="remote-model-picker">
  <CustomSelect
    bind:value={() => (custom ? CUSTOM_MODEL : value || "whisper-1"), pick}
    {options}
  />
  {#if custom}
    <input
      type="text"
      bind:value
      placeholder="Model id, e.g. whisper-1"
      onchange={() => onchange?.()}
      data-testid="remote-model-custom"
    />
  {/if}
</div>

<style>
  .remote-model-picker {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 100%;
  }
</style>
