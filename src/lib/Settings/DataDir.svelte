<script lang="ts">
  // A folder under VoxCtrl's data folder, as this system writes it.
  import { onMount } from "svelte";
  import { system } from "../system.svelte";

  let { sub }: { sub: string } = $props();

  onMount(() => void system.load());
</script>

<code>{system.folder(system.dataDir, sub)}</code>
