<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import type { HotkeyStatus } from "./hotkeys";
  import VxIcon from "../ui/VxIcon.svelte";

  let { status }: { status: HotkeyStatus | null } = $props();

  let backendBannerExpanded = $state(false);
  let manualEnableExpanded = $state(false);
  let openingShortcutSettings = $state(false);
  let openShortcutSettingsError = $state<string | null>(null);

  async function openShortcutSettings() {
    openingShortcutSettings = true;
    openShortcutSettingsError = null;
    try {
      await invoke("open_shortcut_settings");
    } catch (e: any) {
      openShortcutSettingsError = e?.toString() ?? "Could not open shortcut settings.";
    } finally {
      openingShortcutSettings = false;
    }
  }
</script>

{#if status}
  <div
    class="backend-banner"
    class:private={status.is_private}
    class:warn={!status.is_private && status.is_active}
    class:broken={!status.is_active}
  >
    <button
      type="button"
      class="banner-toggle"
      onclick={() => (backendBannerExpanded = !backendBannerExpanded)}
      aria-expanded={backendBannerExpanded}
      aria-label="Toggle shortcut backend details"
    >
      <span class="backend-icon">
        <VxIcon name={status.is_private ? "lock" : status.is_active ? "alert" : "x-circle"} size={15} />
      </span>
      <strong class="banner-title">
        {#if status.backend === "portal"}
          Your desktop is handling these shortcuts
        {:else if status.backend === "windows_hook"}
          Reading keystrokes with a keyboard hook
        {:else if status.backend === "evdev"}
          Reading input devices directly
        {:else if status.backend === "starting"}
          Starting up…
        {:else}
          Global shortcuts are not available
        {/if}
      </strong>
      <span class="banner-chevron" class:expanded={backendBannerExpanded}>
        <VxIcon name="chevron-down" size={15} />
      </span>
    </button>
    {#if backendBannerExpanded}
      <div class="banner-content">
        <span class="backend-detail">{status.detail}</span>
        {#if status.backend === "portal"}
          <span class="backend-detail">
            Your desktop decides which keys VoxCtrl may claim, and may ask you to confirm them.
            If a shortcut below shows different keys than you chose, that is your desktop's
            choice and it wins.
          </span>
        {/if}
      </div>
    {/if}
  </div>
{/if}

{#if status?.needs_manual_enable}
  <div class="backend-banner warn">
    <button
      type="button"
      class="banner-toggle"
      onclick={() => (manualEnableExpanded = !manualEnableExpanded)}
      aria-expanded={manualEnableExpanded}
      aria-label="Toggle manual shortcut enable details"
    >
      <span class="backend-icon"><VxIcon name="sliders" size={15} /></span>
      <strong class="banner-title">One more step on KDE: enable these shortcuts yourself</strong>
      <span class="banner-chevron" class:expanded={manualEnableExpanded}>
        <VxIcon name="chevron-down" size={15} />
      </span>
    </button>
    {#if manualEnableExpanded}
      <div class="banner-content">
        <span class="backend-detail">{status.manual_enable_hint}</span>
        <div class="manual-enable-actions">
          <button
            type="button"
            class="vx-btn vx-primary vx-sm"
            onclick={openShortcutSettings}
            disabled={openingShortcutSettings}
          >
            {openingShortcutSettings ? "Opening…" : "Open Shortcut Settings"}
          </button>
        </div>
        {#if openShortcutSettingsError}
          <span class="backend-detail error">{openShortcutSettingsError}</span>
        {/if}
      </div>
    {/if}
  </div>
{/if}

<style>
  .backend-banner {
    display: flex;
    flex-direction: column;
    border-radius: 8px;
    padding: 10px 14px;
    border: 1px solid var(--vx-line);
    background: var(--vx-bg-1);
    transition: border-color 0.15s ease;
  }

  .backend-banner.private {
    background: var(--vx-good-bg);
    border-color: var(--vx-good-border);
  }

  .backend-banner.private .backend-icon,
  .backend-banner.private .banner-title {
    color: var(--vx-good);
  }

  .backend-banner.warn {
    background: var(--vx-warn-bg);
    border-color: var(--vx-warn-border);
  }

  .backend-banner.warn .backend-icon,
  .backend-banner.warn .banner-title {
    color: var(--vx-warn);
  }

  .backend-banner.broken {
    background: var(--vx-bad-bg);
    border-color: var(--vx-bad-border);
  }

  .backend-banner.broken .backend-icon,
  .backend-banner.broken .banner-title {
    color: var(--vx-bad);
  }

  .banner-toggle {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    background: transparent;
    border: none;
    padding: 0;
    text-align: left;
    cursor: pointer;
    user-select: none;
    color: var(--vx-txt-0);
  }

  .banner-title {
    flex: 1;
    font-size: 12.5px;
    font-weight: 600;
    line-height: 1.4;
  }

  .banner-chevron {
    display: inline-flex;
    color: var(--vx-txt-2);
    transition: transform 0.2s var(--vx-ease);
  }

  .banner-chevron.expanded {
    transform: rotate(180deg);
    color: var(--vx-txt-0);
  }

  .banner-content {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 100%;
    font-size: 12.5px;
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid var(--vx-line-subtle);
    padding-left: 25px;
  }

  .backend-icon {
    display: inline-flex;
    flex: none;
  }

  .backend-detail {
    color: var(--vx-txt-1);
    line-height: 1.5;
  }

  .backend-detail.error {
    color: var(--vx-bad);
  }

  .manual-enable-actions {
    margin-top: 4px;
  }
</style>
