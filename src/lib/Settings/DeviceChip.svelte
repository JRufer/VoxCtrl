<script lang="ts">
  import { gpuLabel } from "./gpu";
  import VxIcon from "../ui/VxIcon.svelte";

  /** The corner chip every engine shows: model state, and — whenever the GPU is
   *  actually in use — which GPU path. */
  let {
    state,
    backend,
    on,
  } = $props<{
    state: "ready" | "downloading" | "missing" | "checking" | "device";
    /** The GPU backend this build has for the engine, or null. */
    backend: string | null;
    /** Whether the engine is set to use it. */
    on: boolean;
  }>();

  const device = $derived(backend && on ? gpuLabel(backend) : "CPU");
</script>

{#if state === "device"}
  <span class="vx-pill" class:good={backend && on}>
    {#if backend && on}
      <VxIcon name="zap" size={11} /> {device}
    {:else}
      CPU
    {/if}
  </span>
{:else if state === "ready"}
  <span class="vx-pill good" class:gpu={backend && on}>✔ Ready ({device})</span>
{:else if state === "downloading"}
  <span class="vx-pill cyan"><span class="vx-spinner" aria-hidden="true"></span> Downloading</span>
{:else if state === "missing"}
  <span class="vx-pill bad">Missing</span>
{/if}
