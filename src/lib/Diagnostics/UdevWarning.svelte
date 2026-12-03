<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import VxTopbar from "../ui/VxTopbar.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import VxKeycap from "../ui/VxKeycap.svelte";

  type BoundShortcut = {
    binding_ids: string[];
    requested: string | null;
    trigger_description: string;
    bound: boolean;
  };

  type HotkeyStatus = {
    is_active: boolean;
    backend: string;
    is_private: boolean;
    portal_error: string | null;
    portal_refused: boolean;
    x11_error?: string | null;
    supported_gestures?: string[];
    shortcuts: BoundShortcut[];
    session_type: string;
    devices_total: number;
    devices_readable: number;
    needs_attention: boolean;
    needs_manual_enable: boolean;
    manual_enable_hint: string | null;
    is_mint_desktop?: boolean;
    mint_shortcut_registered?: boolean;
    detail: string;
  };

  type SetupStatus = {
    hotkeys: HotkeyStatus;
    hotkeys_active: boolean;
    model_ready: boolean;
    model_size: string;
    model_auto_downloads: boolean;
    missing_injection_tool: string | null;
    pkexec_available: boolean;
    manual_package_commands: string;
    package_managed: boolean;
    is_complete: boolean;
  };

  type StepState = "ok" | "busy" | "todo";

  let setup = $state<SetupStatus | null>(null);
  let installing = $state(false);
  let downloading = $state(false);
  let errorMsg = $state<string | null>(null);
  let showManual = $state(false);
  let copied = $state(false);
  let openingShortcutSettings = $state(false);
  let openShortcutSettingsError = $state<string | null>(null);
  let retryingShortcuts = $state(false);
  let retryShortcutsError = $state<string | null>(null);

  let poll: ReturnType<typeof setInterval> | undefined;

  async function refresh() {
    try {
      setup = await invoke<SetupStatus>("get_setup_status");
    } catch (err) {
      console.error("Failed to read setup status:", err);
    }
  }

  onMount(() => {
    refresh();
    poll = setInterval(refresh, 2000);
  });

  onDestroy(() => {
    if (poll) clearInterval(poll);
  });

  async function handleClose() {
    try {
      await getCurrentWindow().close();
    } catch (err) {
      console.error("Failed to close window natively:", err);
    }
  }

  async function handleSetup() {
    installing = true;
    errorMsg = null;
    try {
      await invoke("install_system_integration");
      await refresh();
    } catch (err: any) {
      errorMsg = err?.toString() ?? "Install failed";
      showManual = true;
    } finally {
      installing = false;
    }
  }

  async function handleDownloadModel() {
    downloading = true;
    errorMsg = null;
    try {
      await invoke("download_configured_model");
      await refresh();
    } catch (err: any) {
      errorMsg = err?.toString() ?? "Download failed";
    } finally {
      downloading = false;
    }
  }

  async function handleChooseModel() {
    try {
      await invoke("open_settings_tab", { tab: "engine" });
    } catch (err) {
      console.error("Failed to open the Engine settings tab:", err);
    }
  }

  async function openShortcutSettings() {
    openingShortcutSettings = true;
    openShortcutSettingsError = null;
    try {
      await invoke("open_shortcut_settings");
    } catch (err: any) {
      openShortcutSettingsError = err?.toString() ?? "Could not open shortcut settings.";
    } finally {
      openingShortcutSettings = false;
    }
  }

  async function handleApproveShortcuts() {
    retryingShortcuts = true;
    retryShortcutsError = null;
    try {
      await invoke("approve_shortcuts");
      await refresh();
    } catch (err: any) {
      retryShortcutsError = err?.toString() ?? "Failed to configure shortcuts for your desktop.";
      await refresh();
    } finally {
      retryingShortcuts = false;
    }
  }

  async function copyManual() {
    if (!setup) return;
    try {
      await navigator.clipboard.writeText(setup.manual_package_commands);
      copied = true;
      setTimeout(() => (copied = false), 2000);
    } catch (err) {
      console.error("Clipboard write failed:", err);
    }
  }

  const hotkeyState = $derived<StepState>(
    !setup
      ? "busy"
      : setup.hotkeys.backend === "starting"
        ? "busy"
        : setup.hotkeys_active
          ? "ok"
          : "todo",
  );
  const injectionState = $derived<StepState>(
    !setup ? "busy" : setup.missing_injection_tool ? "todo" : "ok",
  );
  const modelState = $derived<StepState>(
    !setup ? "busy" : setup.model_ready ? "ok" : setup.model_auto_downloads ? "busy" : "todo",
  );
</script>

<main class="vx-win">
  <VxTopbar scope="diagnostics">
    {#snippet right()}
      {#if setup}
        {#if setup.is_complete}
          <span class="vx-pill good"><VxIcon name="check" size={11} /> Ready</span>
        {:else}
          <span class="vx-pill warn"><VxIcon name="alert" size={11} /> Action needed</span>
        {/if}
      {/if}
    {/snippet}
  </VxTopbar>

  <div class="vx-win-body diag-body">
    {#if installing}
      <div class="loading-container">
        <span class="vx-spinner lg" aria-hidden="true"></span>
        <span class="loading-label">Installing the helper packages…</span>
        <p class="hint">You may be prompted for your administrator password.</p>
      </div>
    {:else if !setup}
      <div class="loading-container">
        <span class="vx-spinner lg" aria-hidden="true"></span>
        <span class="loading-label">Checking VoxCtrl setup…</span>
      </div>
    {:else}
      <div class="diag-container">
        <header class="head">
          <span class="vx-eyebrow">// system readiness</span>
          <h2 class="title">{setup.is_complete ? "VoxCtrl is ready" : "Finish setting up VoxCtrl"}</h2>
          <p class="subtitle">
            {setup.is_complete
              ? "Press your shortcut anywhere to dictate."
              : "Dictation is not ready yet — the steps below say why."}
          </p>
        </header>

        <ol class="steps">
          <!-- 1 · How global shortcuts are delivered -->
          <li class="step" class:done={hotkeyState === "ok"}>
            <span class="step-badge {hotkeyState}" aria-hidden="true">
              {#if hotkeyState === "ok"}
                <VxIcon name="check" size={14} />
              {:else if hotkeyState === "busy"}
                <span class="vx-spinner" aria-hidden="true"></span>
              {:else}
                <VxIcon name="alert" size={14} />
              {/if}
            </span>
            <div class="step-body">
              <span class="step-title">Global shortcuts</span>
              <span class="step-detail">{setup.hotkeys.detail}</span>

              {#if setup.hotkeys.needs_manual_enable}
                <div class="vx-banner warn">
                  <VxIcon name="sliders" size={15} />
                  <span>One more step on KDE: {setup.hotkeys.manual_enable_hint}</span>
                </div>
                <div class="step-actions">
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
                  <div class="vx-banner bad">
                    <VxIcon name="alert" size={15} />
                    <span>{openShortcutSettingsError}</span>
                  </div>
                {/if}
              {/if}

              {#if setup.hotkeys.backend === "portal" || setup.hotkeys.backend === "mint_dbus"}
                <div class="vx-banner good">
                  <VxIcon name="lock" size={15} />
                  <span>
                    VoxCtrl asked your desktop to register its shortcuts and is told nothing
                    else. It does not read your keyboard, cannot see what you type in other
                    applications, and needed no special permissions to set up.
                  </span>
                </div>
              {/if}

              {#if setup.hotkeys_active && setup.hotkeys.shortcuts.length > 0}
                <ul class="shortcut-list">
                  {#each setup.hotkeys.shortcuts as sc}
                    <li class:unbound={!sc.bound}>
                      {#if sc.bound}
                        <VxKeycap
                          keys={[sc.trigger_description || sc.requested || "chosen in your desktop settings"]}
                          size="sm"
                          hot
                        />
                      {:else}
                        <span class="vx-pill warn">not accepted by your desktop</span>
                      {/if}
                    </li>
                  {/each}
                </ul>
              {/if}

              {#if setup.hotkeys.backend === "x11"}
                <div class="vx-banner warn">
                  <VxIcon name="alert" size={15} />
                  <span>
                    Your desktop does not offer the global-shortcuts portal, so VoxCtrl is
                    reading key events from the X server instead. This needed no permissions
                    and no setup, and every gesture style works — but in this mode every
                    keystroke passes through VoxCtrl. Nothing is stored or sent anywhere; a
                    desktop with portal support (KDE Plasma, GNOME 48+, Hyprland) avoids it
                    entirely.
                  </span>
                </div>
              {:else if setup.hotkeys.backend === "mint_dbus"}
                <div class="vx-banner warn">
                  <VxIcon name="info" size={15} />
                  <span>
                    Your desktop is holding VoxCtrl's shortcuts itself, which is why VoxCtrl
                    cannot read your keyboard here. It also means the desktop only reports the
                    key going down, never coming back up: hold and double-tap styles cannot
                    work on this route, and the Hotkeys tab offers only tap-to-start,
                    tap-to-stop.
                  </span>
                </div>
              {:else if setup.hotkeys.backend === "evdev"}
                <div class="vx-banner warn">
                  <VxIcon name="alert" size={15} />
                  <span>
                    Your desktop does not offer the global-shortcuts portal, so VoxCtrl is
                    falling back to reading input devices — access this machine already had,
                    which VoxCtrl neither requested nor configured. Shortcuts work, but in this
                    mode every keystroke passes through VoxCtrl. Nothing is stored or sent
                    anywhere; if you would rather it did not happen at all, a desktop with
                    portal support (KDE Plasma, GNOME 48+, Hyprland) avoids it entirely.
                  </span>
                </div>
              {:else if setup.hotkeys.portal_refused}
                <div class="vx-banner warn">
                  <VxIcon name="alert" size={15} />
                  <span>
                    Global shortcuts require approval from your system. If you closed or cancelled
                    the desktop keybind prompt without approving, click below to show the prompt again.
                  </span>
                </div>
                <div class="step-actions">
                  <button
                    type="button"
                    class="vx-btn vx-primary vx-sm"
                    onclick={handleApproveShortcuts}
                    disabled={retryingShortcuts}
                  >
                    {retryingShortcuts ? "Configuring…" : "Approve Keybinds"}
                  </button>
                </div>
                {#if retryShortcutsError}
                  <div class="vx-banner bad">
                    <VxIcon name="alert" size={15} />
                    <span>{retryShortcutsError}</span>
                  </div>
                {/if}
              {:else if setup.hotkeys.backend !== "starting"}
                <div class="vx-banner warn">
                  <VxIcon name="alert" size={15} />
                  <span>
                    Global shortcuts require approval or registration from your system. VoxCtrl will not grant itself keyboard access to work around this.
                  </span>
                </div>
                <div class="step-actions">
                  <button
                    type="button"
                    class="vx-btn vx-primary vx-sm"
                    onclick={handleApproveShortcuts}
                    disabled={retryingShortcuts}
                  >
                    {retryingShortcuts ? "Configuring…" : "Approve Shortcuts"}
                  </button>
                </div>
                {#if retryShortcutsError}
                  <div class="vx-banner bad">
                    <VxIcon name="alert" size={15} />
                    <span>{retryShortcutsError}</span>
                  </div>
                {/if}
              {/if}

              {#if setup.hotkeys.portal_error && setup.hotkeys.backend !== "portal" && setup.hotkeys.backend !== "evdev"}
                <span class="step-detail muted">Portal reported: {setup.hotkeys.portal_error}</span>
              {/if}
              {#if setup.hotkeys.x11_error && setup.hotkeys.backend !== "x11" && setup.hotkeys.backend !== "portal"}
                <span class="step-detail muted">X11 shortcuts: {setup.hotkeys.x11_error}</span>
              {/if}
            </div>
          </li>

          <!-- 2 · Typing transcriptions into other windows -->
          <li class="step" class:done={injectionState === "ok"}>
            <span class="step-badge {injectionState}" aria-hidden="true">
              {#if injectionState === "ok"}
                <VxIcon name="check" size={14} />
              {:else if injectionState === "busy"}
                <span class="vx-spinner" aria-hidden="true"></span>
              {:else}
                <VxIcon name="alert" size={14} />
              {/if}
            </span>
            <div class="step-body">
              <span class="step-title">Typing text into other windows</span>
              <span class="step-detail">
                {#if setup.missing_injection_tool}
                  <code class="vx-code">{setup.missing_injection_tool}</code> is missing, so transcriptions cannot be
                  typed into the focused window.
                {:else}
                  Ready — transcriptions can be typed straight into the focused window.
                {/if}
              </span>

              {#if setup.missing_injection_tool && setup.package_managed}
                <span class="step-detail">
                  VoxCtrl was installed by your package manager.
                  {#if setup.manual_package_commands}
                    Add the helper the same way:
                  {:else}
                    Install <code class="vx-code">{setup.missing_injection_tool}</code> with it, then reopen this window.
                  {/if}
                </span>
                {#if setup.manual_package_commands}
                  <div class="manual">
                    <div class="manual-head">
                      <span class="vx-label"><VxIcon name="terminal" size={12} /> Command</span>
                      <button type="button" class="vx-btn vx-ghost vx-sm" onclick={copyManual}>
                        <VxIcon name={copied ? "check" : "copy"} size={12} />
                        {copied ? "Copied" : "Copy command"}
                      </button>
                    </div>
                    <pre>{setup.manual_package_commands}</pre>
                  </div>
                {/if}
              {:else if setup.missing_injection_tool}
                <div class="step-actions">
                  {#if setup.pkexec_available && setup.manual_package_commands}
                    <button type="button" class="vx-btn vx-primary vx-sm" onclick={handleSetup}>Install it</button>
                  {/if}
                  {#if setup.manual_package_commands}
                    <button type="button" class="vx-btn vx-ghost vx-sm" onclick={() => (showManual = !showManual)}>
                      {showManual ? "Hide manual commands" : "Install it manually"}
                    </button>
                  {/if}
                </div>

                {#if showManual}
                  <div class="manual">
                    <div class="manual-head">
                      <span class="vx-label"><VxIcon name="terminal" size={12} /> Manual commands</span>
                      <button type="button" class="vx-btn vx-ghost vx-sm" onclick={copyManual}>
                        <VxIcon name={copied ? "check" : "copy"} size={12} />
                        {copied ? "Copied" : "Copy commands"}
                      </button>
                    </div>
                    <pre>{setup.manual_package_commands}</pre>
                  </div>
                {/if}
              {/if}
            </div>
          </li>

          <!-- 3 · Speech model -->
          <li class="step" class:done={modelState === "ok"}>
            <span class="step-badge {modelState}" aria-hidden="true">
              {#if modelState === "ok"}
                <VxIcon name="check" size={14} />
              {:else if modelState === "busy"}
                <span class="vx-spinner" aria-hidden="true"></span>
              {:else}
                <VxIcon name="alert" size={14} />
              {/if}
            </span>
            <div class="step-body">
              <span class="step-title">Speech model</span>
              <span class="step-detail">
                {#if setup.model_ready}
                  <code class="vx-code">{setup.model_size}</code> is downloaded and ready.
                {:else if setup.model_auto_downloads}
                  Downloading <code class="vx-code">{setup.model_size}</code> in the background — no action needed.
                {:else}
                  <code class="vx-code">{setup.model_size}</code> is not downloaded yet, so dictation produces no text.
                {/if}
              </span>

              {#if !setup.model_ready && !setup.model_auto_downloads}
                <div class="step-actions">
                  <button
                    type="button"
                    class="vx-btn vx-primary vx-sm"
                    onclick={handleDownloadModel}
                    disabled={downloading}
                  >
                    <VxIcon name="download" size={13} />
                    {downloading ? "Downloading…" : `Download ${setup.model_size}`}
                  </button>
                  <button type="button" class="vx-btn vx-ghost vx-sm" onclick={handleChooseModel}>
                    Choose a different model
                  </button>
                </div>
              {/if}
            </div>
          </li>
        </ol>

        {#if errorMsg}
          <div class="vx-banner bad" role="alert">
            <VxIcon name="alert" size={15} />
            <span class="error-msg">{errorMsg}</span>
          </div>
        {/if}
      </div>
    {/if}
  </div>

  {#if setup && !installing}
    <footer class="vx-win-footer">
      <button type="button" class={setup.is_complete ? "vx-btn vx-primary" : "vx-btn"} onclick={handleClose}>
        {setup.is_complete ? "Close" : "Continue anyway"}
      </button>
    </footer>
  {/if}
</main>

<style>
  .diag-body {
    padding: 20px 22px;
  }

  .diag-container {
    width: 100%;
    max-width: 560px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .head .title {
    margin: 4px 0 0;
    font-size: 20px;
    font-weight: 600;
    letter-spacing: -0.02em;
    color: var(--vx-txt-0);
  }

  .head .subtitle {
    margin: 4px 0 0;
    font-size: 12.5px;
    color: var(--vx-txt-2);
  }

  .steps {
    display: flex;
    flex-direction: column;
    gap: 10px;
    list-style: none;
    padding: 0;
    margin: 0;
  }

  .step {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 14px 16px;
    border-radius: var(--vx-r-md);
    background: var(--vx-bg-1);
    border: 1px solid var(--vx-line);
  }

  .step.done {
    border-color: var(--vx-line-subtle);
  }

  .step-badge {
    width: 26px;
    height: 26px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    flex: none;
    margin-top: 1px;
  }

  .step-badge.ok {
    background: var(--vx-good-bg);
    border: 1px solid var(--vx-good-border);
    color: var(--vx-good);
  }

  .step-badge.busy {
    background: var(--vx-cyan-bg);
    border: 1px solid var(--vx-cyan-border);
    color: var(--vx-cyan-0);
  }

  .step-badge.todo {
    background: var(--vx-warn-bg);
    border: 1px solid var(--vx-warn-border);
    color: var(--vx-warn);
  }

  .step-body {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
    flex: 1;
  }

  .step-title {
    font-size: 13.5px;
    font-weight: 600;
    color: var(--vx-txt-0);
  }

  .step-detail {
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--vx-txt-1);
  }

  .muted {
    font-family: var(--vx-mono);
    font-size: 11px;
    color: var(--vx-txt-2);
  }

  .shortcut-list {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    list-style: none;
    padding: 0;
    margin: 4px 0 0;
  }

  .step-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-top: 4px;
  }

  .manual {
    margin-top: 4px;
    border-radius: 8px;
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    overflow: hidden;
  }

  .manual-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 6px 10px;
    border-bottom: 1px solid var(--vx-line);
    background: var(--vx-bg-2);
  }

  .manual pre {
    padding: 10px 12px;
    font-size: 11.5px;
    line-height: 1.55;
    font-family: var(--vx-mono);
    color: var(--vx-cyan-1);
    white-space: pre-wrap;
    word-break: break-all;
    margin: 0;
    max-height: 180px;
    overflow-y: auto;
  }

  .error-msg {
    line-height: 1.45;
    word-break: break-word;
  }

  .loading-container {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    height: 100%;
    width: 100%;
    padding: 40px 20px;
  }

  .loading-label {
    font-size: 13.5px;
    color: var(--vx-txt-0);
    font-weight: 600;
    text-align: center;
  }

  .hint {
    margin: 0;
    font-size: 12px;
    color: var(--vx-txt-2);
    max-width: 300px;
    text-align: center;
  }

  .vx-spinner.lg {
    width: 24px;
    height: 24px;
    border-width: 2.5px;
  }
</style>
