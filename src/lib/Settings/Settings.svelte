<script lang="ts">
  import appIcon from "../../assets/app_icon.png";
  import { config, configDirty, configLoaded } from "../../stores/config";
  import { status } from "../../stores/status";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { onMount } from "svelte";
  import VxIcon, { type IconName } from "../ui/VxIcon.svelte";

  import GeneralTab from "./GeneralTab.svelte";
  import VisualTab from "./VisualTab.svelte";
  import EngineTab from "./EngineTab.svelte";
  import AudioTab from "./AudioTab.svelte";
  import HotkeysTab from "./HotkeysTab.svelte";
  import CommandsTab from "./CommandsTab.svelte";
  import DeliveryTab from "./DeliveryTab.svelte";
  import TtsTab from "./TtsTab.svelte";
  import OpenAiTab from "./OpenAiTab.svelte";
  import AgentTab from "./AgentTab.svelte";
  import FeaturesTab from "./FeaturesTab.svelte";
  import BugReportTab from "./BugReportTab.svelte";
  import AboutTab from "./AboutTab.svelte";
  import AccountTab from "./AccountTab.svelte";

  type Tab =
    | "general"
    | "audio"
    | "engine"
    | "features"
    | "hotkeys"
    | "commands"
    | "delivery"
    | "visual"
    | "tts"
    | "openai"
    | "agent"
    | "bugreport"
    | "about"
    | "account";

  let activeTab = $state<Tab>("general");

  type TabDef = { id: Tab; label: string; icon: IconName };
  const allNavGroups: { label: string; items: TabDef[] }[] = [
    {
      label: "Speech",
      items: [
        { id: "audio", label: "Audio Input", icon: "mic" },
        { id: "engine", label: "Engine", icon: "cpu" },
        { id: "features", label: "Post-Processing", icon: "sparkles" },
      ],
    },
    {
      label: "Control & UI",
      items: [
        { id: "hotkeys", label: "Hotkeys", icon: "keyboard" },
        { id: "commands", label: "Output Commands", icon: "route" },
        { id: "delivery", label: "Text Delivery", icon: "copy" },
        { id: "visual", label: "Visual Feedback", icon: "monitor" },
      ],
    },
    {
      label: "Voice & AI",
      items: [
        { id: "agent", label: "Vox AI Agent", icon: "send" },
        { id: "openai", label: "OpenAI API", icon: "bot" },
        { id: "tts", label: "Text-to-Speech", icon: "volume" },
      ],
    },
    {
      label: "System",
      items: [
        { id: "account", label: "Account", icon: "lock" },
        { id: "general", label: "General", icon: "sliders" },
        { id: "bugreport", label: "Bug Report", icon: "bug" },
        { id: "about", label: "About", icon: "info" },
      ],
    },
  ];

  /** Hosted mode: what the VoxCtrl service handles isn't shown. Engine stays:
   * dictation may use your own VoxCtrl server or a local model instead. */
  const hostedHidden = new Set<Tab>(["openai"]);
  const hostedMode = $derived(!!$config.account?.hosted_mode);
  const navGroups = $derived(
    allNavGroups.map((g) => ({
      ...g,
      items: g.items.filter((t) => !(hostedMode && hostedHidden.has(t.id))),
    })),
  );
  $effect(() => {
    if (hostedMode && hostedHidden.has(activeTab)) activeTab = "account";
  });

  const allTabIds = new Set<Tab>(allNavGroups.flatMap((g) => g.items.map((t) => t.id)));

  async function toggleRecording() {
    await invoke("toggle_recording");
  }

  let lastTab: Tab = "general";
  let tabContentEl = $state<HTMLDivElement | null>(null);

  $effect(() => {
    const currentTab = activeTab;
    if (currentTab !== lastTab) {
      lastTab = currentTab;
      if (tabContentEl) {
        tabContentEl.scrollTop = 0;
      }
      if ($config?.audio?.dynamic_stream && $status.recording) {
        invoke("stop_recording").catch((e) => {
          console.error("Failed to stop recording on activeTab change:", e);
        });
      }
    }
  });

  onMount(() => {
    // The setup window sends the user here for the model step; land them on
    // the tab that actually has the download button.
    const tabListener = listen<string>("focus-settings-tab", (event) => {
      const requested = event.payload as Tab;
      if (allTabIds.has(requested)) {
        activeTab = requested;
      }
    });

    let unsubscribeLoaded: () => void;
    unsubscribeLoaded = configLoaded.subscribe((loaded) => {
      if (loaded) {
        const cfg = $config;
        if (cfg && cfg.engine && cfg.engine.whisper_cpp) {
          const modelSize = cfg.engine.whisper_cpp.model_size;
          if (cfg.engine.backend === "whisper-cpp") {
            invoke<boolean>("check_model_downloaded", {
              modelSize,
              modelDir: cfg.engine.whisper_cpp.model_dir || "",
            })
              .then(async (isDownloaded) => {
                if (!isDownloaded) {
                  activeTab = "engine";
                  if (cfg?.ui?.auto_show_settings) {
                    try {
                      const { getCurrentWindow } = await import("@tauri-apps/api/window");
                      const currentWin = getCurrentWindow();
                      await currentWin.show();
                      await currentWin.setFocus();
                    } catch (winErr) {
                      console.error("Failed to programmatically show settings window on startup:", winErr);
                    }
                  }
                }
              })
              .catch((e) => {
                console.error("Failed to check model download status on startup:", e);
              });
          }
        }
        if (unsubscribeLoaded) {
          unsubscribeLoaded();
        } else {
          setTimeout(() => unsubscribeLoaded(), 0);
        }
      }
    });

    return () => {
      tabListener.then((unlisten) => unlisten()).catch(() => {});
    };
  });
</script>

<div class="settings-root">
  <!-- Unified `vx` Categorized Sidebar -->
  <aside class="sidebar">
    <div class="brand">
      <img src={appIcon} class="brand-logo" alt="VoxCtrl Icon" />
      <div class="brand-text">
        <span class="brand-name">vox<span>ctrl</span></span>
        <span class="brand-tag">// settings</span>
      </div>
    </div>

    <nav class="sidebar-nav" aria-label="Settings sections">
      {#each navGroups as group}
        <div class="nav-group">
          <div class="nav-group-label">{group.label}</div>
          {#each group.items as tab}
            <button
              type="button"
              class="nav-btn"
              class:active={activeTab === tab.id}
              aria-current={activeTab === tab.id ? "page" : undefined}
              onclick={() => (activeTab = tab.id)}
            >
              <span class="nav-icon"><VxIcon name={tab.icon} size={15} /></span>
              <span class="nav-label">{tab.label}</span>
            </button>
          {/each}
        </div>
      {/each}
    </nav>

    <!-- Recording Control & Calm Auto-Save Indicator -->
    <div class="sidebar-footer">
      <div class="status-panel" class:recording={$status.recording} class:speaking={$status.speaking}>
        <div class="status-header">
          <div class="status-indicator">
            <span class="status-dot"></span>
            <span class="status-label">
              {$status.recording ? "Recording" : $status.speaking ? "Speaking" : "Idle"}
            </span>
          </div>
          <span class="word-count">{$status.word_count} words</span>
        </div>

        <button
          type="button"
          class="vx-btn vx-sm full-btn"
          class:vx-primary={$status.recording}
          class:vx-cyan-outline={!$status.recording}
          onclick={toggleRecording}
        >
          {#if $status.recording}
            <VxIcon name="stop" size={14} />
            <span>Stop</span>
          {:else}
            <VxIcon name="mic" size={14} />
            <span>Record</span>
          {/if}
        </button>
      </div>

      <div class="autosave-status" class:saving={$configDirty} role="status" aria-live="polite">
        {#if $configDirty}
          <span class="vx-spinner" aria-hidden="true"></span>
          <span>Saving changes…</span>
        {:else}
          <VxIcon name="check" size={12} />
          <span>All changes saved</span>
        {/if}
      </div>
    </div>
  </aside>

  <!-- Main Content Stage -->
  <main class="content-container">
    <div class="tab-content" bind:this={tabContentEl}>
      {#if activeTab === "general"}
        <GeneralTab bind:cfg={$config} />
      {:else if activeTab === "audio"}
        <AudioTab bind:cfg={$config} />
      {:else if activeTab === "engine"}
        <EngineTab bind:cfg={$config} />
      {:else if activeTab === "features"}
        <FeaturesTab bind:cfg={$config} />
      {:else if activeTab === "hotkeys"}
        <HotkeysTab />
      {:else if activeTab === "commands"}
        <CommandsTab bind:cfg={$config} />
      {:else if activeTab === "delivery"}
        <DeliveryTab bind:cfg={$config} />
      {:else if activeTab === "visual"}
        <VisualTab bind:cfg={$config} />
      {:else if activeTab === "tts"}
        <TtsTab bind:cfg={$config} />
      {:else if activeTab === "openai"}
        <OpenAiTab bind:cfg={$config} />
      {:else if activeTab === "agent"}
        <AgentTab bind:cfg={$config} onOpenAccount={() => (activeTab = "account")} />
      {:else if activeTab === "bugreport"}
        <BugReportTab />
      {:else if activeTab === "about"}
        <AboutTab />
      {:else if activeTab === "account"}
        <AccountTab cfg={$config} />
      {/if}
    </div>
  </main>
</div>

<style>
  .settings-root {
    display: flex;
    height: 100vh;
    width: 100vw;
    background: var(--vx-bg-0);
    color: var(--vx-txt-0);
    overflow: hidden;
  }

  .sidebar {
    width: 214px;
    min-width: 196px;
    flex: none;
    display: flex;
    flex-direction: column;
    background: var(--vx-bg-1);
    border-right: 1px solid var(--vx-line);
    padding: 16px 10px 12px;
    z-index: 10;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 2px 8px 14px;
    border-bottom: 1px solid var(--vx-line-subtle);
    margin-bottom: 10px;
    white-space: nowrap;
  }

  .brand-logo {
    width: 26px;
    height: 26px;
    border-radius: 7px;
    object-fit: contain;
    box-shadow: 0 0 12px rgba(34, 212, 239, 0.25);
    flex: none;
  }

  .brand-text {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .brand-name {
    font-size: 15px;
    font-weight: 700;
    letter-spacing: -0.02em;
    line-height: 1.1;
    color: var(--vx-txt-0);
  }

  .brand-name span {
    color: var(--vx-cyan-0);
  }

  .brand-tag {
    font-family: var(--vx-mono);
    font-size: 10px;
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: var(--vx-cyan-2);
  }

  .sidebar-nav {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding-right: 2px;
  }

  .nav-group {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .nav-group-label {
    font-family: var(--vx-mono);
    font-size: 10px;
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: var(--vx-txt-3);
    padding: 2px 10px 4px;
  }

  .nav-btn {
    position: relative;
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 7px 10px;
    border-radius: 8px;
    font-size: 12.5px;
    font-weight: 500;
    color: var(--vx-txt-1);
    border: 1px solid transparent;
    background: transparent;
    text-align: left;
    width: 100%;
    white-space: nowrap;
    transition: background 0.14s ease, border-color 0.14s ease, color 0.14s ease;
  }

  .nav-icon {
    display: inline-flex;
    color: var(--vx-txt-2);
    transition: color 0.14s ease;
  }

  .nav-btn:hover {
    color: var(--vx-txt-0);
    background: rgba(255, 255, 255, 0.04);
  }

  .nav-btn:hover .nav-icon {
    color: var(--vx-txt-0);
  }

  .nav-btn.active {
    color: var(--vx-txt-0);
    font-weight: 600;
    background: var(--vx-cyan-bg);
    border-color: var(--vx-cyan-border);
  }

  .nav-btn.active .nav-icon {
    color: var(--vx-cyan-0);
  }

  .nav-btn.active::before {
    content: "";
    position: absolute;
    left: -1px;
    top: 7px;
    bottom: 7px;
    width: 3px;
    border-radius: 0 3px 3px 0;
    background: var(--vx-cyan-0);
  }

  .sidebar-footer {
    padding-top: 10px;
    margin-top: 8px;
    border-top: 1px solid var(--vx-line-subtle);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .status-panel {
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    border-radius: var(--vx-r-md);
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    transition: border-color 0.2s ease, box-shadow 0.2s ease;
  }

  .status-panel.recording {
    border-color: var(--vx-cyan-border);
    box-shadow: 0 0 18px -6px rgba(34, 212, 239, 0.3);
  }

  .status-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11px;
    white-space: nowrap;
  }

  .status-indicator {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .status-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--vx-good);
    box-shadow: 0 0 8px rgba(106, 212, 138, 0.45);
  }

  .status-panel.recording .status-dot {
    background: var(--vx-cyan-0);
    box-shadow: 0 0 8px rgba(34, 212, 239, 0.65);
    animation: heartBeat 1.2s infinite;
  }

  .status-panel.speaking .status-dot {
    background: var(--vx-gold-1);
    box-shadow: 0 0 8px rgba(245, 200, 66, 0.55);
  }

  @keyframes heartBeat {
    0%, 100% { transform: scale(1); }
    50% { transform: scale(1.35); }
  }

  .status-label {
    font-weight: 600;
    color: var(--vx-txt-1);
  }

  .status-panel.recording .status-label {
    color: var(--vx-cyan-1);
  }

  .word-count {
    font-family: var(--vx-mono);
    font-size: 10.5px;
    color: var(--vx-txt-2);
  }

  .full-btn {
    width: 100%;
  }

  .autosave-status {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    font-family: var(--vx-mono);
    font-size: 10.5px;
    color: var(--vx-good);
    letter-spacing: 0.03em;
    min-height: 18px;
  }

  .autosave-status.saving {
    color: var(--vx-cyan-1);
  }

  .content-container {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--vx-bg-0);
    overflow: hidden;
    position: relative;
    z-index: 1;
  }

  .content-container:has(:global(.modal-backdrop)) {
    z-index: 100;
  }

  .tab-content {
    flex: 1;
    overflow-y: auto;
    padding: 26px 32px 36px;
  }
</style>
