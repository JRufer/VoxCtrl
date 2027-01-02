<script lang="ts">
  import type { OutputTarget, RoutineStep } from "./routing-types";
  import { canBeStep } from "./routing-types";
  import CustomSelect from "./CustomSelect.svelte";
  import VxIcon from "../ui/VxIcon.svelte";

  /** The commands a routine runs, in order. */
  let { steps = $bindable(), commands }: { steps: RoutineStep[]; commands: OutputTarget[] } = $props();

  const choices = $derived(commands.filter(canBeStep));
  const options = $derived(choices.map((c) => ({ value: c.id, label: c.label })));
  const find = (id: string) => choices.find((c) => c.id === id);

  function move(from: number, to: number) {
    const next = [...steps];
    next.splice(to, 0, ...next.splice(from, 1));
    steps = next;
  }
</script>

<ol class="steps">
  {#each steps as step, i}
    {@const command = find(step.target)}
    <li>
      <span class="num">{i + 1}</span>
      <div class="what">
        <CustomSelect
          bind:value={step.target}
          options={command ? options : [{ value: step.target, label: "This command was deleted" }, ...options]}
        />
        {#if command && command.words !== "none"}
          <input type="text" bind:value={step.text} placeholder="What to say to it" aria-label="Words for {command.label}" />
        {/if}
      </div>
      <button type="button" class="vx-btn vx-sm" aria-label="Move up" disabled={i === 0} onclick={() => move(i, i - 1)}>↑</button>
      <button
        type="button"
        class="vx-btn vx-sm"
        aria-label="Move down"
        disabled={i === steps.length - 1}
        onclick={() => move(i, i + 1)}>↓</button
      >
      <button
        type="button"
        class="vx-btn vx-sm vx-danger"
        aria-label="Remove step {i + 1}"
        onclick={() => (steps = steps.filter((_, n) => n !== i))}>✕</button
      >
    </li>
  {/each}
</ol>
{#if choices.length > 0}
  <button type="button" class="vx-btn vx-sm add" onclick={() => (steps = [...steps, { target: choices[0].id, text: "" }])}>
    <VxIcon name="plus" size={13} /> Add a step
  </button>
{:else}
  <p class="none">Add a few output commands first. A routine runs commands you already have.</p>
{/if}

<style>
  .steps {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .num {
    width: 18px;
    font-family: var(--vx-mono);
    font-size: 12px;
    color: var(--vx-txt-2);
  }
  .what {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .what input {
    width: 100%;
  }
  .add {
    align-self: flex-start;
    margin-top: 8px;
  }
  .none {
    margin: 0;
    font-size: 12px;
    color: var(--vx-txt-2);
  }
</style>
