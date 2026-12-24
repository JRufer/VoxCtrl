<script lang="ts">
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty } from "../../stores/config";
  import { invoke } from "@tauri-apps/api/core";
  import { onMount } from "svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import CustomSelect from "./CustomSelect.svelte";

  let { cfg = $bindable() } = $props<{ cfg: AppConfig }>();
  function markDirty() {
    config.set(cfg);
    configDirty.set(true);
  }

  interface TestResult {
    success: boolean;
    message: string;
    models: string[];
  }

  let testing = $state(false);
  let testStatus = $state<{ success: boolean; message: string } | null>(null);
  let availableModels = $state<string[]>([]);

  let openaiModelOptions = $derived([
    ...availableModels.map((model) => ({ value: model, label: model })),
    ...(cfg.openai.model && !availableModels.includes(cfg.openai.model)
      ? [{ value: cfg.openai.model, label: `${cfg.openai.model} (not found)` }]
      : []),
  ]);

  const openaiModeOptions = [
    { value: "clean", label: "Clean (grammar fix)" },
    { value: "formal", label: "Formal" },
    { value: "casual", label: "Casual" },
    { value: "bullet", label: "Bullet points" },
    { value: "concise", label: "Concise (summarize)" },
    { value: "custom", label: "Custom (editable)" },
  ];

  const presetSystemPrompts: Record<string, string> = {
    clean: "Fix grammar and punctuation only. Return only the corrected text, no commentary.",
    formal: "Rewrite the user's text in formal professional language. Return only the result.",
    casual: "Rewrite the user's text in casual conversational language. Return only the result.",
    bullet: "Convert the user's text to a bullet-point list. Return only the list.",
    concise: "Summarize the user's text concisely in 1-2 sentences. Return only the summary.",
  };

  let isCustom = $derived(cfg.openai.mode === "custom");

  function applyPreset() {
    const preset = presetSystemPrompts[cfg.openai.mode];
    if (preset !== undefined) {
      cfg.openai.system_prompt = preset;
      cfg.openai.user_prompt = "{text}";
    }
    markDirty();
  }

  let userPromptValid = $derived(cfg.openai.user_prompt.includes("{text}"));

  let modelMissing = $derived(
    availableModels.length > 0 && !!cfg.openai.model && !availableModels.includes(cfg.openai.model)
  );

  let onServer = $state(!!cfg.openai.on_server);

  function onServerToggle(e: Event) {
    cfg.openai.on_server = (e.currentTarget as HTMLInputElement).checked;
    onServer = cfg.openai.on_server;
    markDirty();
    performTest();
  }

  async function checkServer() {
    const remote = cfg.engine?.remote_openai;
    const status = await invoke<{ available: boolean; model: string | null; message: string }>("check_server_llm", {
      endpoint: remote?.endpoint ?? "",
      apiKey: remote?.api_key || null,
      tlsFingerprint: remote?.tls_fingerprint || null,
    });
    testStatus = { success: status.available, message: status.message };
  }

  async function performTest() {
    testing = true;
    testStatus = null;
    try {
      if (onServer) {
        await checkServer();
        return;
      }
      const res = await invoke<TestResult>("test_openai", {
        endpoint: cfg.openai.endpoint,
        apiKey: cfg.openai.api_key,
        timeoutSecs: cfg.openai.timeout_secs,
      });
      testStatus = { success: res.success, message: res.message };
      if (res.success) {
        availableModels = res.models;
        if (!cfg.openai.model && res.models.length > 0) {
          cfg.openai.model = res.models[0];
          markDirty();
        }
      }
    } catch (e: any) {
      testStatus = { success: false, message: e.toString() };
    } finally {
      testing = false;
    }
  }

  onMount(() => {
    performTest();
  });
</script>

<section>
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// voice &amp; ai · openai api</span>
      <h2 class="vx-page-title">OpenAI API LLM Post-Processing</h2>
      <p class="vx-page-sub">
        Connect to a local Ollama/vLLM server or hosted OpenAI-compatible provider for per-hotkey LLM rewriting.
      </p>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="bot" size={14} /> Connection</h3>
      {#if testStatus}
        <span class="vx-pill" class:good={testStatus.success} class:bad={!testStatus.success}>
          {#if testStatus.success}
            <VxIcon name="check" size={12} /> Connected
          {:else}
            <VxIcon name="alert" size={12} /> Error
          {/if}
        </span>
      {/if}
    </div>
    <div class="vx-card-body padded">
      <label class="vx-row" style="padding-top: 0;">
        <div class="vx-row-copy">
          <span class="vx-row-label">Use the VoxCtrl server</span>
          <span class="vx-row-hint">
            {#if onServer}
              AI processing is sent to the VoxCtrl server set under <strong>Engine</strong> and answered by its language model. Your prompts below are still used.
            {:else}
              Route AI processing through the VoxCtrl server set under <strong>Engine</strong> instead of connecting directly.
            {/if}
          </span>
        </div>
        <input type="checkbox" checked={onServer} onchange={onServerToggle} data-testid="openai-on-server" />
      </label>

      {#if !onServer}
        <div class="vx-grid-2">
          <label class="col-field">
            <span class="vx-row-label">API URL</span>
            <input type="text" class="full mono" bind:value={cfg.openai.endpoint} onchange={markDirty} placeholder="http://localhost:11434" />
          </label>
          <label class="col-field">
            <span class="vx-row-label">API Key</span>
            <input type="password" class="full" bind:value={cfg.openai.api_key} onchange={markDirty} placeholder="Optional for localhost" autocomplete="off" />
          </label>
        </div>

        <div class="vx-grid-2">
          <label class="col-field">
            <span class="vx-row-label">Model (Default)</span>
            {#if availableModels.length > 0}
              <CustomSelect bind:value={cfg.openai.model} options={openaiModelOptions} onchange={markDirty} />
            {:else}
              <input type="text" class="full mono" bind:value={cfg.openai.model} onchange={markDirty} placeholder="e.g. llama3.2:1b" />
            {/if}
          </label>
          <label class="col-field">
            <span class="vx-row-label">Timeout (seconds)</span>
            <input type="number" class="full" min="1" max="60" bind:value={cfg.openai.timeout_secs} onchange={markDirty} />
          </label>
        </div>

        {#if modelMissing}
          <div class="vx-banner warn" role="alert">
            <VxIcon name="alert" size={15} />
            <span>
              The model <code class="vx-code">{cfg.openai.model}</code> isn't available on this server. Pick a model from the list above or pull it on the server.
            </span>
          </div>
        {/if}
      {:else}
        <label class="vx-row">
          <span class="vx-row-label">Timeout (seconds)</span>
          <input type="number" class="num-sm" min="1" max="60" bind:value={cfg.openai.timeout_secs} onchange={markDirty} />
        </label>
      {/if}

      <div class="action-row">
        <button type="button" class="vx-btn vx-primary" onclick={performTest} disabled={testing}>
          {#if testing}
            <span class="vx-spinner"></span> Testing…
          {:else}
            <VxIcon name="zap" size={14} /> {onServer ? "Check the server" : "Test Connection"}
          {/if}
        </button>
        {#if testStatus}
          <span
            class="vx-pill"
            class:good={testStatus.success}
            class:bad={!testStatus.success}
            data-testid="openai-test-status"
          >
            {testStatus.message}
          </span>
        {/if}
      </div>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="sparkles" size={14} /> Default Prompts</h3>
      <span class="vx-pill cyan">Preset: {cfg.openai.mode}</span>
    </div>
    <div class="vx-card-body padded">
      <p class="hint" style="margin: 0;">
        The system prompt tells the model how to transform your speech. The user prompt must contain
        <code>{"{text}"}</code>. Built-in presets are read-only; choose <strong>Custom</strong> to edit freely.
      </p>

      <label class="field">
        <span>Load Preset</span>
        <CustomSelect bind:value={cfg.openai.mode} options={openaiModeOptions} onchange={applyPreset} />
      </label>

      <div class="col-field">
        <span class="vx-row-label">System Prompt</span>
        <textarea
          rows="3"
          class="mono full"
          class:locked={!isCustom}
          bind:value={cfg.openai.system_prompt}
          onchange={markDirty}
          readonly={!isCustom}
          placeholder="Leave empty to send no system message"
        ></textarea>
      </div>

      <div class="col-field">
        <div class="field-label-row">
          <span class="vx-row-label">User Prompt</span>
          {#if userPromptValid}
            <span class="vx-pill good"><VxIcon name="check" size={12} /> Contains {"{text}"}</span>
          {:else}
            <span class="vx-pill bad"><VxIcon name="alert" size={12} /> Missing {"{text}"}</span>
          {/if}
        </div>
        <textarea
          rows="2"
          class="mono full"
          class:locked={!isCustom}
          class:invalid={isCustom && !userPromptValid}
          bind:value={cfg.openai.user_prompt}
          onchange={markDirty}
          readonly={!isCustom}
          placeholder={"{text}"}
        ></textarea>
        {#if !isCustom}
          <span class="hint">Select the <strong>Custom</strong> preset to edit the system and user prompts.</span>
        {:else if !userPromptValid}
          <div class="vx-banner bad" role="alert">
            <VxIcon name="alert" size={15} />
            <span>The user prompt must contain the <code class="vx-code">{"{text}"}</code> placeholder.</span>
          </div>
        {:else}
          <span class="hint">Use <code>{"{text}"}</code> where your dictated speech should be inserted.</span>
        {/if}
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
    padding: 10px 0;
    border-bottom: 1px solid var(--vx-line-subtle);
    cursor: pointer;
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

  .col-field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .full {
    width: 100%;
    min-width: 0;
  }

  .mono {
    font-family: var(--vx-mono);
    font-size: 12.5px;
  }

  .num-sm {
    min-width: 96px;
    width: 96px;
    text-align: right;
  }

  textarea.locked {
    opacity: 0.65;
    cursor: not-allowed;
    background: rgba(14, 17, 22, 0.55);
  }

  textarea.invalid {
    border-color: var(--vx-bad);
    box-shadow: 0 0 0 2px rgba(244, 99, 110, 0.2);
  }

  .action-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    padding-top: 8px;
    border-top: 1px solid var(--vx-line-subtle);
  }
</style>
