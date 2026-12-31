<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { config } from "../../../stores/config";
  import { agentUnlocked, wakeName } from "../../../stores/agentAccess";
  import { LIBRARY, runsOn, starterCommands, type LibraryCommand } from "../../Settings/command-library";
  import { system } from "../../system.svelte";
  import { wizard } from "../wizard-state.svelte";

  let { registerGate }: { registerGate: (step: number, gate: (() => Promise<boolean>) | null) => void } = $props();

  const STEP = 6;
  const wake = $derived(`Hey ${wakeName($config?.agent, $agentUnlocked)}`);
  const platform = $derived(system.windows ? "windows" : "linux");
  const offered = $derived(starterCommands(platform));
  const total = $derived(LIBRARY.filter((c) => runsOn(c, platform)).length);

  function toggle(id: string) {
    const on = wizard.starters.includes(id);
    wizard.starters = on ? wizard.starters.filter((s) => s !== id) : [...wizard.starters, id];
  }

  const example = (c: LibraryCommand) => `${wake}, ${c.say[0]}${c.sample ? ` ${c.sample}` : ""}`;

  onMount(() => {
    void system.load();
    registerGate(STEP, async () => {
      const offeredIds = offered.map((c) => c.id);
      await wizard.saveStarters(offeredIds);
      return true;
    });
    return () => registerGate(STEP, null);
  });
</script>

<div class="commands-step">
  <span class="vx-eyebrow">// 07 · voice commands · optional</span>
  <h2 class="vx-title">What else should your voice do?</h2>
  <p class="vx-lede">
    Dictation types what you say. A command does something instead: say <b>“{wake},”</b> and its name. Pick a few to
    start with. Settings → Output Commands has {total} of them, and you can change what you say for each.
  </p>

  <div class="grid">
    {#each offered as c (c.id)}
      {@const on = wizard.starters.includes(c.id)}
      <button type="button" class="vx-card pick" class:vx-on={on} aria-pressed={on} onclick={() => toggle(c.id)}>
        <span class="tick" aria-hidden="true">{on ? "✓" : ""}</span>
        <span class="copy">
          <span class="title">{c.title}</span>
          <span class="say">“{example(c)}”</span>
          <span class="about">{c.about}</span>
        </span>
      </button>
    {/each}
  </div>
</div>

<style>
  .commands-step {
    flex: 1 0 auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(270px, 1fr));
    gap: 10px;
    margin-top: 12px;
  }
  .pick {
    display: flex;
    gap: 11px;
    padding: 13px 14px;
  }
  .tick {
    flex: none;
    width: 18px;
    height: 18px;
    display: grid;
    place-items: center;
    border: 1px solid var(--vx-line-2);
    border-radius: 5px;
    font-size: 11px;
    color: #00222a;
  }
  .vx-on .tick {
    background: var(--vx-cyan-0);
    border-color: var(--vx-cyan-0);
  }
  .copy {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .title {
    font-size: 14px;
    font-weight: 600;
  }
  .say {
    font-family: var(--vx-mono);
    font-size: 11.5px;
    line-height: 1.45;
    color: var(--vx-cyan-1);
  }
  .about {
    font-size: 12.5px;
    line-height: 1.45;
    color: var(--vx-txt-2);
  }
</style>
