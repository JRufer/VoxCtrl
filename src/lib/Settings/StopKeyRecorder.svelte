<!--
  Records a key combination of the app's own: the one that stops TTS playback
  (Settings → TTS), or starts recording notes (tray → Notes).
  Click or focus it, press the combination, release: the keys held at release
  become the new binding.
-->
<script lang="ts">
  import { mapBrowserKeyToEvdev } from "../keys";
  import VxKeycap from "../ui/VxKeycap.svelte";
  import VxIcon from "../ui/VxIcon.svelte";

  let {
    keys = $bindable(),
    onchange,
    what = "stop key",
  }: {
    keys: string[];
    onchange?: () => void;
    /** What the combination is, in words. */
    what?: string;
  } = $props();

  let isRecordingStopKey = $state(false);
  let currentlyPressedStopKeys = $state<string[]>([]);

  function handleStopKeyDown(e: KeyboardEvent) {
    if (!isRecordingStopKey) return;
    e.preventDefault();
    e.stopPropagation();
    const evdevKey = mapBrowserKeyToEvdev(e.key, e.code);
    if (!currentlyPressedStopKeys.includes(evdevKey)) {
      currentlyPressedStopKeys = [...currentlyPressedStopKeys, evdevKey];
    }
    if (e.key === "Escape") {
      keys = [...currentlyPressedStopKeys];
      onchange?.();
      currentlyPressedStopKeys = [];
      isRecordingStopKey = false;
    }
  }

  function handleStopKeyUp(e: KeyboardEvent) {
    if (!isRecordingStopKey) return;
    e.preventDefault();
    e.stopPropagation();
    if (currentlyPressedStopKeys.length > 0) {
      keys = [...currentlyPressedStopKeys];
      onchange?.();
    }
    currentlyPressedStopKeys = [];
    isRecordingStopKey = false;
  }

  function handleStopKeyBlur() {
    if (currentlyPressedStopKeys.length > 0) {
      keys = [...currentlyPressedStopKeys];
      onchange?.();
      currentlyPressedStopKeys = [];
    }
    isRecordingStopKey = false;
  }
</script>

<div
  class="vx-recorder"
  class:recording={isRecordingStopKey}
  tabindex="0"
  role="button"
  aria-label="{what[0].toUpperCase()}{what.slice(1)} recorder"
  onclick={() => (isRecordingStopKey = true)}
  onfocus={() => (isRecordingStopKey = true)}
  onblur={handleStopKeyBlur}
  onkeydown={handleStopKeyDown}
  onkeyup={handleStopKeyUp}
>
  {#if isRecordingStopKey}
    <div class="rec-live">
      <span class="rec-dot"></span>
      {#if currentlyPressedStopKeys.length > 0}
        <VxKeycap keys={currentlyPressedStopKeys} formatEvdev hot />
      {:else}
        <span class="rec-prompt">Press your physical shortcut combination now…</span>
      {/if}
    </div>
  {:else if keys.length > 0}
    <VxKeycap {keys} formatEvdev />
    <span class="rec-hint">Click or Tab here to record a new {what}</span>
  {:else}
    <span class="rec-empty">
      <VxIcon name="keyboard" size={15} /> Click or focus here to press a {what}
    </span>
  {/if}
</div>

<style>
  .vx-recorder {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 16px;
    min-height: 76px;
    border-radius: var(--vx-r-md);
    border: 1.5px dashed var(--vx-line-2);
    background: var(--vx-bg-0);
    text-align: center;
    cursor: pointer;
    transition: border-color 0.16s ease, background-color 0.16s ease;
  }

  .vx-recorder:hover,
  .vx-recorder:focus {
    border-color: var(--vx-cyan-0);
    background: rgba(34, 212, 239, 0.04);
  }

  .vx-recorder.recording {
    border-style: solid;
    border-color: var(--vx-bad);
    background: var(--vx-bad-bg);
    animation: border-pulse 1.5s infinite;
  }

  .rec-live {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .rec-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--vx-cyan-0);
    animation: flash 1s infinite;
  }

  .rec-prompt {
    font-size: 13px;
    font-weight: 600;
    color: var(--vx-cyan-1);
  }

  .rec-hint {
    font-family: var(--vx-mono);
    font-size: 11px;
    color: var(--vx-txt-2);
  }

  .rec-empty {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    font-size: 12.5px;
    color: var(--vx-warn);
  }
</style>
