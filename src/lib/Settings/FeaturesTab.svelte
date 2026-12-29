<script lang="ts">
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty } from "../../stores/config";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { onDestroy, onMount } from "svelte";

  import VxIcon from "../ui/VxIcon.svelte";
  import CustomSelect from "./CustomSelect.svelte";
  import GpuToggle from "./GpuToggle.svelte";
  import DeviceChip from "./DeviceChip.svelte";
  import { gpuLabel } from "./gpu";
  import KeyValueListEditor from "./KeyValueListEditor.svelte";
  import AppStylesEditor from "./AppStylesEditor.svelte";
  import { autoResize } from "../actions";
  import type { Offers } from "../Notes/daily";

  let { cfg = $bindable() } = $props<{ cfg: AppConfig }>();
  if (cfg.engine && !cfg.engine.s1_mini) {
    cfg.engine.s1_mini = { enabled: false, styling: "semi-formal", gpu: true, app_styles: [] };
  }
  if (cfg.engine?.s1_mini && !cfg.engine.s1_mini.app_styles) {
    cfg.engine.s1_mini.app_styles = [];
  }

  // The four stylings S1-mini was trained on (s1_mini::STYLINGS); anything
  // else is cleaned as semi-formal.
  const STYLE_OPTIONS = [
    { value: "semi-formal", label: "Semi-formal (Default)" },
    { value: "formal", label: "Formal" },
    { value: "semi-casual", label: "Semi-casual" },
    { value: "casual", label: "Casual" },
  ];

  const STYLE_HINTS: Record<string, string> = {
    "semi-formal": "Capital letters, full stops and question marks, as in a written message.",
    formal: "Like semi-formal, with contractions written out (\"I am\", \"cannot\").",
    "semi-casual": "Your own phrasing: \"I\" is capitalised but sentences start in lowercase and the last full stop is usually left off.",
    casual: "Texting style: everything in lowercase, no apostrophes, and the last full stop usually left off.",
  };
  let styleHint = $derived(STYLE_HINTS[cfg.engine?.s1_mini?.styling] ?? STYLE_HINTS["semi-formal"]);

  function markDirty() {
    config.set(cfg);
    configDirty.set(true);
  }

  let s1MiniDownloaded = $state(false);
  let s1MiniChecking = $state(false);
  let s1MiniDownloading = $state(false);
  let s1MiniDownloadError = $state<string | null>(null);
  let s1MiniGpu = $state<string | null>(null);

  function ensureS1MiniConfig() {
    if (!cfg.engine.s1_mini) {
      cfg.engine.s1_mini = {
        enabled: false,
        styling: "semi-formal",
        gpu: true,
        app_styles: [],
      };
    }
  }

  async function checkS1MiniDownloaded() {
    s1MiniChecking = true;
    try {
      s1MiniDownloaded = await invoke<boolean>("check_s1_mini_downloaded");
    } catch (e) {
      console.error("Failed to check S1-mini download status", e);
      s1MiniDownloaded = false;
    } finally {
      s1MiniChecking = false;
    }
  }

  async function triggerS1MiniDownload() {
    if (s1MiniDownloading) return;
    s1MiniDownloading = true;
    s1MiniDownloadError = null;
    try {
      await invoke("download_s1_mini_model");
      s1MiniDownloaded = true;
    } catch (e) {
      s1MiniDownloadError = `Failed to download S1-mini model: ${e}`;
    } finally {
      s1MiniDownloading = false;
    }
  }

  let cleanupOnServer = $derived(
    cfg.engine.backend === "remote-openai" && !!cfg.engine.remote_openai?.cleanup_on_server
  );

  async function onS1MiniToggle() {
    ensureS1MiniConfig();
    markDirty();
    if (cfg.engine.s1_mini.enabled && !s1MiniDownloaded && !cleanupOnServer) {
      await triggerS1MiniDownload();
    }
  }

  let s1MiniEnabled = $derived(!!cfg.engine.s1_mini?.enabled);

  // One word list on all the user's devices (docs/synced-words.md). The
  // switch stays while it is on, so it can be turned off without the agent.
  let wordsOffered = $state(false);
  let syncProblem = $state<string | null>(null);
  let syncShown = $derived(wordsOffered || !!cfg.features.sync_vocabulary);

  async function loadWordSync() {
    try {
      wordsOffered = (await invoke<Offers>("daily_offers"))?.words === true;
      syncProblem = (await invoke<string | null>("words_sync_problem")) || null;
    } catch (e) {
      console.error("Failed to query word sync", e);
    }
  }

  const unlisten = listen<string | null>("words-sync-changed", (event) => {
    syncProblem = event.payload;
  });
  onDestroy(() => {
    unlisten.then((stop) => stop()).catch(() => {});
  });

  onMount(async () => {
    ensureS1MiniConfig();
    loadWordSync();
    checkS1MiniDownloaded();
    try {
      const support = await invoke<{ s1_mini_gpu: string | null }>("accelerator_support");
      s1MiniGpu = support.s1_mini_gpu ?? null;
    } catch (e) {
      console.error("Failed to query GPU support", e);
    }
  });

  let customVocabString = $derived(
    cfg.features.custom_vocabulary ? cfg.features.custom_vocabulary.join(", ") : ""
  );

  function onCustomVocabChange(e: Event) {
    const target = e.target as HTMLTextAreaElement;
    cfg.features.custom_vocabulary = target.value
      .split(",")
      .map((w) => w.trim())
      .filter((w) => w.length > 0);
    markDirty();
  }
</script>

<section>
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// speech · post-processing</span>
      <h2 class="vx-page-title">Post-Processing</h2>
      <p class="vx-page-sub">
        Refine raw transcripts with local neural cleanup, per-app tone rules, custom vocabulary, and snippets.
      </p>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="sparkles" size={14} /> S1-mini Dictation Cleanup</h3>
      {#if cleanupOnServer}
        <span class="vx-pill cyan">Runs on server</span>
      {:else}
        <DeviceChip
          state={s1MiniDownloaded ? "ready" : s1MiniDownloading ? "downloading" : s1MiniEnabled ? "missing" : "checking"}
          backend={s1MiniGpu}
          on={cfg.engine.s1_mini.gpu}
        />
      {/if}
    </div>
    <div class="vx-card-body padded">
      <label class="vx-row" style="padding-top: 0;">
        <div class="vx-row-copy">
          <span class="vx-row-label">Enable S1-mini dictation cleanup</span>
          <span class="vx-row-hint">
            Uses Superwhisper's local Qwen-based text normalizer to clean speech-to-text transcripts into natural punctuation, casing, and spoken corrections while strictly preserving voice commands (~480 MB).
          </span>
        </div>
        <input
          type="checkbox"
          bind:checked={cfg.engine.s1_mini.enabled}
          onchange={onS1MiniToggle}
        />
      </label>

      {#if cleanupOnServer}
        <div class="vx-banner cyan" data-testid="cleanup-on-server-note">
          <VxIcon name="globe" size={15} />
          <span>
            Cleanup runs on your speech server, so no model is downloaded or loaded on this computer. If the
            server can't be reached, dictation is typed as it was said. Change this under <strong>Engine → Remote
            Speech Engine Settings</strong>.
          </span>
        </div>
      {/if}

      {#if s1MiniEnabled && !cleanupOnServer}
        <GpuToggle
          backend={s1MiniGpu}
          on={cfg.engine.s1_mini.gpu}
          onchange={(v) => {
            cfg.engine.s1_mini.gpu = v;
            markDirty();
          }}
          hint="Off runs S1-mini on the CPU. Takes effect on the next cleanup."
        />

        <div class="vx-model-bar">
          {#if s1MiniChecking}
            <span class="status-checking"><span class="vx-spinner"></span> Checking S1-mini model files…</span>
          {:else if s1MiniDownloading}
            <span class="status-downloading"><span class="vx-spinner"></span> Downloading S1-mini model (s1-mini-q4_k_m.gguf &amp; tokenizer.json)…</span>
          {:else if s1MiniDownloaded}
            <span class="status-downloaded">
              <VxIcon name="check-circle" size={15} />
              Model downloaded and ready {s1MiniGpu && cfg.engine.s1_mini.gpu ? `(${gpuLabel(s1MiniGpu)} GPU accelerated)` : "on CPU"}
            </span>
          {:else}
            <span class="status-missing"><VxIcon name="alert" size={15} /> Model files missing</span>
            <button class="vx-btn vx-primary vx-sm" type="button" onclick={triggerS1MiniDownload}>
              <VxIcon name="download" size={13} /> Download S1-mini
            </button>
          {/if}
        </div>

        {#if s1MiniDownloadError}
          <div class="vx-banner bad" role="alert">
            <VxIcon name="alert" size={15} />
            <span>{s1MiniDownloadError}</span>
          </div>
        {/if}
      {/if}

      {#if s1MiniEnabled}
        <label class="field">
          <span>Cleanup styling</span>
          <CustomSelect
            bind:value={cfg.engine.s1_mini.styling}
            options={STYLE_OPTIONS}
            onchange={markDirty}
          />
        </label>
        <p class="hint">{styleHint}</p>

        <AppStylesEditor
          bind:rules={cfg.engine.s1_mini.app_styles}
          styleOptions={STYLE_OPTIONS}
          onchange={markDirty}
        />
      {/if}
    </div>
  </div>

  <!-- S1-mini covers the same ground, and the two are never applied together,
       so these rule-based options are hidden while it is on. -->
  {#if !s1MiniEnabled}
    <div class="vx-card">
      <div class="vx-card-head">
        <h3 class="vx-card-title"><VxIcon name="sliders" size={14} /> Basic Text Cleanup</h3>
      </div>
      <div class="vx-card-body">
        <label class="vx-row">
          <span class="vx-row-label">Remove filler words (uh, um, hmm…)</span>
          <input type="checkbox" bind:checked={cfg.features.remove_fillers} onchange={markDirty} />
        </label>
        <label class="vx-row">
          <span class="vx-row-label">Spoken punctuation ("period" → ".")</span>
          <input type="checkbox" bind:checked={cfg.features.spoken_punctuation} onchange={markDirty} />
        </label>
        <label class="vx-row">
          <span class="vx-row-label">Auto-format lists ("first, second, third")</span>
          <input type="checkbox" bind:checked={cfg.features.auto_format_lists} onchange={markDirty} />
        </label>
      </div>
    </div>
  {/if}

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="key" size={14} /> Custom Dictionary</h3>
    </div>
    <div class="vx-card-body padded">
      <p class="hint" style="margin: 0;">
        Provide a comma-separated list of words (e.g. names or jargon like "Waylin, Rufer, Enola, Kenz") that are hard to spell. The transcription process will correct these in the final text.
      </p>
      <textarea
        class="custom-vocab-input"
        placeholder="e.g. Waylin, Rufer, Enola, Kenz"
        value={customVocabString}
        oninput={onCustomVocabChange}
        use:autoResize
      ></textarea>
      {#if syncShown}
        <label class="vx-row">
          <div class="vx-row-copy">
            <span class="vx-row-label">Sync with my account</span>
            <span class="vx-row-hint">
              Keeps this list the same on every device where this is on. The first time, the lists are combined; after
              that, a word you add or remove on one changes the others. Your account keeps the list encrypted.
            </span>
          </div>
          <input
            type="checkbox"
            data-testid="sync-words"
            bind:checked={cfg.features.sync_vocabulary}
            onchange={markDirty}
          />
        </label>
        {#if cfg.features.sync_vocabulary && syncProblem}
          <div class="vx-banner bad" role="alert">
            <VxIcon name="alert" size={15} />
            <span>The list isn't synced right now. {syncProblem}</span>
          </div>
        {/if}
      {/if}
    </div>
  </div>

  <KeyValueListEditor
    bind:value={cfg.features.snippets}
    onchange={markDirty}
    title="Snippets"
    hint={cfg.features.snippets_without_insert
      ? "Say a snippet's name and its text is typed in full. Saying “insert” first works too."
      : "Say “insert” and a snippet's name, such as “insert my address”, and its text is typed in full. The name alone stays as you said it."}
    addLabel="Add Snippet"
    keyPlaceholder="Name, such as my address"
    valuePlaceholder="Text to type"
    emptyText="No snippets defined."
  >
    <label class="vx-row">
      <div class="vx-row-copy">
        <span class="vx-row-label">Expand snippets without “insert”</span>
        <span class="vx-row-hint">
          Types a snippet's text wherever you say its name, so you can't dictate the name itself.
        </span>
      </div>
      <input
        type="checkbox"
        data-testid="snippets-without-insert"
        bind:checked={cfg.features.snippets_without_insert}
        onchange={markDirty}
      />
    </label>
  </KeyValueListEditor>
</section>

<style>
  .vx-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 18px;
    padding: 11px 0;
    border-bottom: 1px solid var(--vx-line-subtle);
    cursor: pointer;
  }

  .vx-row:last-child {
    border-bottom: none;
    padding-bottom: 2px;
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

  .custom-vocab-input {
    width: 100%;
    min-height: 76px;
    resize: vertical;
  }

  .status-downloaded,
  .status-downloading,
  .status-checking,
  .status-missing {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
    font-weight: 500;
  }

  .status-downloaded {
    color: var(--vx-good);
  }

  .status-downloading {
    color: var(--vx-cyan-1);
  }

  .status-checking {
    color: var(--vx-txt-2);
  }

  .status-missing {
    color: var(--vx-warn);
  }
</style>
