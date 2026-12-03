<script lang="ts">
  import { untrack } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { config } from "../../stores/config";
  import { patchConfig } from "./wizard-state.svelte";
  import VxModal from "../ui/VxModal.svelte";
  import VxIcon from "../ui/VxIcon.svelte";

  interface RemoteSttTestResult {
    success: boolean;
    message: string;
    models?: string[];
  }

  let {
    isOpen = $bindable(false),
    onSuccess,
  }: {
    isOpen: boolean;
    onSuccess?: () => void;
  } = $props();

  let endpoint = $state("");
  let apiKey = $state("");
  let model = $state("whisper-1");
  let language = $state("");
  let timeoutSecs = $state(30);

  let remoteTesting = $state(false);
  let remoteTestStatus = $state<{ success: boolean; message: string } | null>(null);
  let remoteDiscoveredModels = $state<string[]>([]);
  let hasTestedSuccess = $state(false);

  let wasOpen = false;
  $effect(() => {
    if (isOpen && !wasOpen) {
      untrack(() => {
        const cur = $config.engine.remote_openai;
        endpoint = cur?.endpoint || "http://localhost:8000/v1";
        apiKey = cur?.api_key || "";
        model = cur?.model || "whisper-1";
        language = cur?.language || "";
        timeoutSecs = cur?.timeout_secs ?? 30;
        remoteTestStatus = null;
      });
    }
    wasOpen = isOpen;
  });

  function saveConfig() {
    patchConfig((cfg) => {
      if (!cfg.engine.remote_openai) {
        cfg.engine.remote_openai = {
          endpoint: endpoint.trim() || "http://localhost:8000/v1",
          api_key: apiKey.trim() ? apiKey.trim() : null,
          model: model.trim() || "whisper-1",
          language: language.trim(),
          timeout_secs: Number(timeoutSecs) || 30,
        };
      } else {
        cfg.engine.remote_openai.endpoint = endpoint.trim() || "http://localhost:8000/v1";
        cfg.engine.remote_openai.api_key = apiKey.trim() ? apiKey.trim() : null;
        cfg.engine.remote_openai.model = model.trim() || "whisper-1";
        cfg.engine.remote_openai.language = language.trim();
        cfg.engine.remote_openai.timeout_secs = Number(timeoutSecs) || 30;
      }
    });
  }

  async function testRemoteConnection() {
    if (remoteTesting) return;
    saveConfig();
    remoteTesting = true;
    remoteTestStatus = null;
    try {
      const res = await invoke<RemoteSttTestResult>("test_remote_stt", {
        endpoint: endpoint.trim() || "http://localhost:8000/v1",
        apiKey: apiKey.trim() ? apiKey.trim() : null,
        model: model.trim() || "whisper-1",
        timeoutSecs: Number(timeoutSecs) || 30,
      });

      remoteTestStatus = { success: res.success, message: res.message };
      if (res.models && res.models.length > 0) {
        remoteDiscoveredModels = res.models;
        if (!model) {
          model = res.models[0];
          saveConfig();
        }
      }

      if (res.success) {
        hasTestedSuccess = true;
        saveConfig();
        onSuccess?.();
      }
    } catch (e: any) {
      remoteTestStatus = { success: false, message: e.toString() };
    } finally {
      remoteTesting = false;
    }
  }

  function handleClose() {
    saveConfig();
    isOpen = false;
  }
</script>

{#if isOpen}
  <VxModal
    eyebrow="// remote engine"
    title="Remote Speech Engine Settings"
    titleId="remote-engine-modal-title"
    maxWidth="580px"
    onClose={handleClose}
  >
    <p class="modal-hint">
      Connect to a network speech-to-text service supporting the OpenAI
      <code class="vx-code">/v1/audio/transcriptions</code> API (e.g., Faster-Whisper-Server, vLLM, LocalAI,
      Whisper-standalone, or OpenAI Whisper). Audio streams to the endpoint as soon as your keybind triggers.
    </p>

    <div class="remote-form">
      <label class="rfield">
        <span class="rlabel">Endpoint URL</span>
        <input
          type="text"
          bind:value={endpoint}
          placeholder="http://192.168.1.50:8000/v1"
          onchange={saveConfig}
        />
        <span class="rhint">
          Base URL or full transcriptions path (e.g. <code class="vx-code">http://192.168.1.50:8000/v1</code> or
          <code class="vx-code">https://api.openai.com/v1</code>).
        </span>
      </label>

      <label class="rfield">
        <span class="rlabel">API Key (optional)</span>
        <input
          type="password"
          bind:value={apiKey}
          placeholder="Bearer token or leave blank"
          onchange={saveConfig}
        />
        <span class="rhint">Leave blank if your local network server does not require authentication.</span>
      </label>

      <label class="rfield">
        <span class="rlabel">Model</span>
        <input
          type="text"
          bind:value={model}
          placeholder="whisper-1"
          onchange={saveConfig}
        />
      </label>

      {#if remoteDiscoveredModels.length > 0}
        <div class="discovered-models">
          <span class="rhint">Discovered models from server:</span>
          <div class="model-tags">
            {#each remoteDiscoveredModels as m}
              <button
                type="button"
                class="tag-btn"
                class:active={model === m}
                onclick={() => {
                  model = m;
                  saveConfig();
                }}
              >
                {m}
              </button>
            {/each}
          </div>
        </div>
      {/if}

      <div class="vx-grid-2">
        <label class="rfield">
          <span class="rlabel">Language (optional)</span>
          <input
            type="text"
            bind:value={language}
            placeholder="auto"
            onchange={saveConfig}
          />
        </label>
        <label class="rfield">
          <span class="rlabel">Timeout (seconds)</span>
          <input
            type="number"
            min="5"
            max="300"
            bind:value={timeoutSecs}
            onchange={saveConfig}
          />
        </label>
      </div>
      <span class="rhint">
        Language code (e.g. <code class="vx-code">en</code>, <code class="vx-code">es</code>, <code class="vx-code">fr</code>)
        or leave blank/auto for automatic detection.
      </span>

      <div class="test-row">
        <button
          type="button"
          class="vx-btn vx-cyan-outline vx-sm"
          onclick={testRemoteConnection}
          disabled={remoteTesting}
        >
          {#if remoteTesting}
            <span class="vx-spinner" aria-hidden="true"></span> Testing Connection…
          {:else}
            <VxIcon name="flask" size={14} /> Test Connection
          {/if}
        </button>

        {#if remoteTestStatus}
          <span
            class="vx-pill"
            class:good={remoteTestStatus.success}
            class:bad={!remoteTestStatus.success}
          >
            <VxIcon name={remoteTestStatus.success ? "check" : "alert"} size={12} />
            {remoteTestStatus.message}
          </span>
        {/if}
      </div>
    </div>

    {#snippet footer()}
      <div class="footer-status">
        {#if hasTestedSuccess}
          <span class="vx-pill good"><VxIcon name="check" size={12} /> Verified</span>
        {:else}
          <span class="vx-pill warn"><VxIcon name="alert" size={12} /> Test connection to verify</span>
        {/if}
      </div>
      <button type="button" class="vx-btn vx-ghost" onclick={handleClose}>Cancel</button>
      <button type="button" class="vx-btn vx-primary" onclick={handleClose}>
        {hasTestedSuccess ? "Done" : "Save & Close"}
      </button>
    {/snippet}
  </VxModal>
{/if}

<style>
  .modal-hint {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--vx-txt-2);
  }

  .remote-form {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .rfield {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .rlabel {
    font-size: 12.5px;
    font-weight: 500;
    color: var(--vx-txt-0);
  }

  .rhint {
    font-size: 11.5px;
    line-height: 1.45;
    color: var(--vx-txt-2);
  }

  .discovered-models {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .model-tags {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .tag-btn {
    font-family: var(--vx-mono);
    font-size: 11px;
    padding: 3px 8px;
    border-radius: var(--vx-r-sm);
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    color: var(--vx-txt-1);
    cursor: pointer;
    transition: border-color 0.14s ease, color 0.14s ease, background 0.14s ease;
  }

  .tag-btn:hover {
    border-color: var(--vx-line-2);
    color: var(--vx-txt-0);
  }

  .tag-btn.active {
    border-color: var(--vx-cyan-border);
    color: var(--vx-cyan-1);
    background: var(--vx-cyan-bg);
  }

  .test-row {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    padding-top: 4px;
  }

  .footer-status {
    margin-right: auto;
  }
</style>
