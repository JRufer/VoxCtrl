<script lang="ts">
  import type { Component } from "svelte";
  let { overlay, recording, active }: { overlay: Component<any>; recording: boolean; active: boolean } = $props();
  const Overlay = $derived(overlay);
</script>

<!-- The same centering the real overlay window uses (.visualizer-container). -->
<div class="center"><Overlay {recording} speaking={false} {active} /></div>

<style>
  .center {
    position: fixed;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
  }
</style>
