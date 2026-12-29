<script lang="ts">
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty } from "../../stores/config";
  import { invoke } from "@tauri-apps/api/core";
  import { onMount } from "svelte";
  import { system } from "../system.svelte";
  import VxIcon from "../ui/VxIcon.svelte";

  let { cfg = $bindable() } = $props<{ cfg: AppConfig }>();

  function markDirty() {
    config.set(cfg);
    configDirty.set(true);
  }

  let wizardError = $state<string | null>(null);

  type UpdateInfo = {
    version: string;
    current_version: string;
    can_self_update: boolean;
  };
  type UpdateCheckPayload = {
    current_version: string;
    update: UpdateInfo | null;
  };

  let autoSupported = $state<boolean | null>(null);

  function setCheckAutomatically(on: boolean) {
    cfg.updates = { check_automatically: on, skipped_version: cfg.updates?.skipped_version ?? null };
    markDirty();
  }

  let checking = $state(false);
  let checkResult = $state<UpdateCheckPayload | null>(null);
  let checkError = $state<string | null>(null);

  async function checkForUpdate() {
    checking = true;
    checkError = null;
    checkResult = null;
    try {
      checkResult = await invoke<UpdateCheckPayload>("check_for_update");
      if (checkResult.update) await invoke("open_update_window");
    } catch (e) {
      checkError = `${e}`;
    } finally {
      checking = false;
    }
  }

  async function runSetupWizard() {
    wizardError = null;
    try {
      await invoke("open_setup_wizard");
    } catch (e) {
      wizardError = `${e}`;
    }
  }

  onMount(() => {
    void system.load();
    invoke<boolean>("automatic_update_checks_supported")
      .then((v) => (autoSupported = v === true))
      .catch(() => (autoSupported = false));
  });
</script>

<section>
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// system · general</span>
      <h2 class="vx-page-title">General</h2>
      <p class="vx-page-sub">Startup behavior, first-run onboarding, software updates, and local MCP server integration.</p>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="sliders" size={14} /> Application &amp; Setup</h3>
    </div>
    <div class="vx-card-body">
      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Automatically open settings at launch</span>
          <span class="vx-row-hint">When off, VoxCtrl starts quietly in the system tray.</span>
        </div>
        <input type="checkbox" bind:checked={cfg.ui.auto_show_settings} onchange={markDirty} />
      </label>

      {#if !cfg.account?.hosted_mode}
      <div class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Run the first-launch setup wizard again</span>
          <span class="vx-row-hint">
            Walks through the engine, model, hotkey, overlay and voice choices in one flow, and downloads
            whatever it needs. Your current settings stay in place until you change them in the wizard.
          </span>
        </div>
        <button type="button" class="vx-btn" onclick={runSetupWizard}>
          <VxIcon name="wand" size={14} /> Open setup wizard
        </button>
      </div>

      {#if wizardError}
        <div class="vx-banner bad" role="alert">
          <VxIcon name="alert" size={15} />
          <span>Could not open the wizard: {wizardError}</span>
        </div>
      {/if}
      {/if}
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="refresh" size={14} /> Updates</h3>
      {#if checkResult && !checkResult.update}
        <span class="vx-pill good" title="VoxCtrl {checkResult.current_version} is the latest release">
          <VxIcon name="check" size={12} /> Up to date
        </span>
      {/if}
    </div>
    <div class="vx-card-body">
      {#if autoSupported === false}
        <p class="hint" style="padding: 8px 0;">
          Automatic checks are not available here: this copy of VoxCtrl was installed by a package
          manager, or is a development build, so updates come the way it was installed.
        </p>
      {:else}
        <div class="vx-row">
          <div class="vx-row-copy">
            <label for="updates-auto-check" class="vx-row-label">Check for updates automatically</label>
            <span id="updates-auto-hint" class="vx-row-hint">
              Off unless you turn it on. When on, VoxCtrl asks GitHub about a minute after it starts and
              then once a day. Never interrupts dictation, and nothing is installed until you choose to.
            </span>
          </div>
          <input
            id="updates-auto-check"
            type="checkbox"
            aria-describedby="updates-auto-hint"
            checked={cfg.updates?.check_automatically ?? false}
            disabled={autoSupported === null}
            onchange={(e) => setCheckAutomatically((e.currentTarget as HTMLInputElement).checked)}
          />
        </div>
      {/if}

      <div class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Look for a newer VoxCtrl release</span>
          <span class="vx-row-hint">
            Asks GitHub whether a newer release has been published — that request carries nothing about you or your machine.
          </span>
        </div>
        <button type="button" class="vx-btn" onclick={checkForUpdate} disabled={checking}>
          <VxIcon name="refresh" size={14} />
          {checking ? "Checking…" : "Check for updates"}
        </button>
      </div>

      {#if checkError}
        <div class="vx-banner bad" role="alert">
          <VxIcon name="alert" size={15} />
          <span>Could not check for updates: {checkError}</span>
        </div>
      {/if}
    </div>
  </div>

  <!-- Shown in hosted mode too: the MCP server runs on this computer and
       nothing about it is managed by the account. -->
  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="route" size={14} /> MCP Server</h3>
      {#if cfg.mcp.server_enabled}
        <span class="vx-pill cyan">Enabled</span>
      {:else}
        <span class="vx-pill">Disabled</span>
      {/if}
    </div>
    <div class="vx-card-body">
      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Enable MCP JSON-RPC server</span>
          <span class="vx-row-hint">
            Exposes <code>transcribe_voice</code> and <code>speak_text</code> over a local socket for AI agents.
          </span>
        </div>
        <input type="checkbox" bind:checked={cfg.mcp.server_enabled} onchange={markDirty} />
      </label>

      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Visual Feedback</span>
          <span class="vx-row-hint">Show the dictation or speaking overlay when an MCP client invokes VoxCtrl.</span>
        </div>
        <input type="checkbox" bind:checked={cfg.mcp.visual_feedback} onchange={markDirty} />
      </label>

      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Share what the agent says</span>
          <span class="vx-row-hint">
            Lets MCP clients follow the agent's spoken replies with the read-only <code>wait_for_speech</code> tool,
            for a display that shows or animates them. Any program you run can then read those replies.
            {#if !system.windows}
              Also offered on the observe-only socket <code>$XDG_RUNTIME_DIR/voxctrl-mcp-observe.sock</code>, which
              can't record, speak or change anything.
            {/if}
          </span>
        </div>
        <input type="checkbox" bind:checked={cfg.mcp.speech_feed} onchange={markDirty} />
      </label>

      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Record timeout (seconds)</span>
          <span class="vx-row-hint">
            How long <code>transcribe_voice</code> listens when the calling agent does not ask for a
            specific timeout. An explicit <code>timeout_seconds</code> in the tool call still wins.
          </span>
        </div>
        <input
          type="number"
          min="1"
          max="120"
          class="num-sm"
          bind:value={cfg.mcp.record_timeout}
          onchange={markDirty}
        />
      </label>

      <div class="vx-row col">
        <p class="hint">
          {#if system.windows}
            Named pipe: <code>\\.\pipe\voxctrl-mcp</code>
          {:else}
            Socket: <code>$XDG_RUNTIME_DIR/voxctrl-mcp.sock</code>, also reachable as
            <code>/tmp/voxctrl-mcp.sock</code>
          {/if}
        </p>
      </div>
    </div>
  </div>
</section>

<style>
  .vx-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 18px;
    padding: 12px 0;
    border-bottom: 1px solid var(--vx-line-subtle);
    cursor: pointer;
  }

  .vx-row:last-child {
    border-bottom: none;
    padding-bottom: 2px;
  }

  .vx-row.col {
    flex-direction: column;
    align-items: stretch;
    gap: 6px;
    cursor: default;
  }

  .vx-row-copy {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .vx-row-label {
    font-size: 13px;
    font-weight: 500;
    color: var(--vx-txt-0);
  }

  .vx-row-hint {
    font-size: 12px;
    line-height: 1.48;
    color: var(--vx-txt-2);
  }

  .vx-row-hint code {
    background: var(--vx-bg-0);
    color: var(--vx-cyan-1);
    padding: 1px 5px;
    border-radius: 4px;
    font-family: var(--vx-mono);
    font-size: 11px;
    border: 1px solid var(--vx-line);
  }

  .num-sm {
    min-width: 96px;
    width: 96px;
    text-align: right;
  }
</style>
