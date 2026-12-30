<script lang="ts">
  // Whether eSpeak-NG is installed, with a button that installs it. Shown for
  // the two engines that need it: eSpeak-NG and Inflect Micro.
  import { onMount } from "svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import { espeak } from "../espeak.svelte";

  onMount(() => void espeak.refresh());
</script>

<div class="vx-model-bar" data-testid="espeak-install">
  {#if espeak.status === null}
    <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Looking for eSpeak-NG…</span>
  {:else if espeak.installing}
    <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Installing eSpeak-NG… your desktop may ask for your password.</span>
  {:else}
    <span class="model-state" class:good={espeak.installed} class:bad={!espeak.installed}>
      <VxIcon name={espeak.installed ? "check" : "alert"} size={15} />
      {espeak.installed ? "eSpeak-NG is installed" : "eSpeak-NG is not installed"}
    </span>
    {#if !espeak.installed}
      {#if espeak.status.can_install}
        <button type="button" class="vx-btn vx-primary vx-sm" onclick={() => espeak.install()}>
          <VxIcon name="download" size={14} /> Install eSpeak-NG
        </button>
      {:else}
        {#if espeak.status.download_url}
          <button type="button" class="vx-btn vx-primary vx-sm" onclick={() => espeak.download()}>
            <VxIcon name="download" size={14} /> Download eSpeak-NG
          </button>
        {/if}
        <button type="button" class="vx-btn vx-sm" onclick={() => espeak.refresh()}>Check again</button>
      {/if}
    {/if}
  {/if}
</div>
{#if espeak.status?.download_url && !espeak.installed}
  <ol class="hint steps">
    <li>Click <strong>Download eSpeak-NG</strong>. Your browser downloads <code>espeak-ng.msi</code>.</li>
    <li>Open that file and follow the installer. Windows asks for permission to make changes: choose <strong>Yes</strong>.</li>
    <li>Come back here and click <strong>Check again</strong>.</li>
  </ol>
{:else if espeak.status && !espeak.installed && !espeak.status.can_install}
  <p class="hint">
    {#if espeak.status.manual_command}
      Install it from a terminal: <code>{espeak.status.manual_command}</code>
    {:else}
      VoxCtrl can't install it on this system. Install eSpeak-NG so that <code>espeak-ng</code> is on your PATH.
    {/if}
  </p>
{/if}
{#if espeak.error}
  <div class="vx-banner bad" role="alert">
    <VxIcon name="alert" size={15} />
    <span>{espeak.error}</span>
  </div>
{/if}

<style>
  .steps {
    margin: 0;
    padding-left: 1.4em;
    list-style: decimal;
  }
</style>
