<script lang="ts">
  // Settings → Audio → Voice isolation: record the voice sample, then switch
  // isolation on. The switch stays disabled until a sample good enough to
  // learn from has been recorded. See docs/voice-isolation.md.
  import { onMount, onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty } from "../../stores/config";
  import VxIcon from "../ui/VxIcon.svelte";

  let { cfg = $bindable() } = $props<{ cfg: AppConfig }>();

  interface SampleReport {
    seconds: number;
    speech_seconds: number;
    speech_dbfs: number;
    snr_db: number;
    clipped_share: number;
    problems: string[];
  }

  interface Status {
    sample: SampleReport | null;
    enabled: boolean;
    uses_server: boolean;
    server_available: boolean | null;
    server_enrolled: boolean | null;
    server_error: string | null;
    model_ready: boolean;
    gpu_backend: string | null;
    device: string | null;
    record_secs: number;
    min_speech_secs: number;
  }

  // Written for this purpose: varied sounds, ordinary sentences, about 20
  // seconds read at a normal dictation pace.
  const PASSAGE =
    "Good morning. I'm recording a sample of my voice so VoxCtrl can tell it apart from anyone " +
    "else in the room. On quiet days I like a cup of hot coffee, a short walk past the river, " +
    "and a crossword puzzle with tricky clues. Please remind me to email the team about Thursday's " +
    "budget, buy fresh bread and oranges, and call Jamie back before six o'clock tonight.";

  let status = $state<Status | null>(null);
  let recording = $state(false);
  let progress = $state(0);
  let total = $state(20);
  let level = $state(0);
  let lastReport = $state<SampleReport | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);
  let unlisten: (() => void) | null = null;

  let adequate = $derived(!!status?.sample && status.sample.problems.length === 0);
  let report = $derived(lastReport ?? status?.sample ?? null);

  async function refresh() {
    try {
      status = await invoke<Status>("get_voice_isolation_status");
      total = status.record_secs;
    } catch (e) {
      error = String(e);
    }
  }

  onMount(async () => {
    unlisten = await listen<{ seconds: number; total: number; level: number }>("voice-sample-progress", (ev) => {
      progress = ev.payload.seconds;
      total = ev.payload.total;
      level = ev.payload.level;
    });
    await refresh();
  });

  onDestroy(() => {
    unlisten?.();
    if (recording) invoke("cancel_voice_sample").catch(() => {});
  });

  async function record() {
    error = null;
    lastReport = null;
    progress = 0;
    level = 0;
    recording = true;
    try {
      lastReport = await invoke<SampleReport>("record_voice_sample");
    } catch (e) {
      error = String(e);
    } finally {
      recording = false;
      level = 0;
      await refresh();
    }
  }

  async function stop() {
    await invoke("cancel_voice_sample");
  }

  function applyEnabled(on: boolean) {
    cfg.audio.voice_isolation = on;
    // Already saved by the backend: keep the form in step without marking
    // it as an unsaved change.
    config.set(cfg);
  }

  async function toggle(on: boolean) {
    error = null;
    busy = true;
    try {
      status = await invoke<Status>("set_voice_isolation", { enabled: on });
      applyEnabled(status.enabled);
    } catch (e) {
      error = String(e);
      await refresh();
      if (status) applyEnabled(status.enabled);
    } finally {
      busy = false;
    }
  }

  async function removeSample() {
    error = null;
    busy = true;
    try {
      status = await invoke<Status>("delete_voice_sample");
      lastReport = null;
      applyEnabled(status.enabled);
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  function markDirty() {
    config.set(cfg);
    configDirty.set(true);
  }
</script>

<div class="vx-card" class:vx-on={status?.enabled}>
  <div class="vx-card-head">
    <h3 class="vx-card-title"><VxIcon name="shield" size={14} /> Voice Isolation</h3>
    {#if status?.enabled}
      <span class="vx-pill good"><VxIcon name="check" size={12} /> On</span>
    {:else if adequate}
      <span class="vx-pill">Off</span>
    {:else}
      <span class="vx-pill warn">Needs a voice sample</span>
    {/if}
  </div>

  <div class="vx-card-body">
    <label class="vx-row" class:disabled={!adequate || busy || recording}>
      <div class="vx-row-copy">
        <span class="vx-row-label">Only transcribe my voice</span>
        <span class="vx-row-hint">
          Removes other people's voices, and most background noise, before your speech is transcribed. Someone can
          talk nearby, or a TV can play, and only what you say is typed. It learns your voice from a short
          recording, so the switch turns on once you have recorded a good sample below.
          {#if status?.uses_server}
            With the speech server, the server does the isolating: your sample is sent to it when you turn this on,
            and removed from it when you turn this off.
          {/if}
        </span>
      </div>
      <input
        type="checkbox"
        checked={status?.enabled ?? cfg.audio.voice_isolation}
        disabled={!adequate || busy || recording}
        onchange={(e) => toggle(e.currentTarget.checked)}
      />
    </label>

    {#if status?.uses_server && status.server_available === false}
      <div class="vx-banner warn notice" role="status">
        <VxIcon name="alert" size={15} />
        <span>
          <strong>Your speech server does not have voice isolation turned on.</strong> On the server, run
          <code>voxctrl-server --voice-isolation on</code> (or set <code>VOXCTRL_SERVER_VOICE_ISOLATION=true</code> in
          Docker) and restart it.
        </span>
      </div>
    {:else if status?.server_error}
      <div class="vx-banner warn notice" role="status">
        <VxIcon name="alert" size={15} />
        <span><strong>Could not ask the speech server:</strong> {status.server_error}</span>
      </div>
    {/if}

    <div class="sample">
      <div class="sample-head">
        <span class="sample-title">Your voice sample</span>
        {#if report && report.problems.length === 0}
          <span class="vx-pill good">Good · {report.speech_seconds.toFixed(0)} s of speech</span>
        {:else if report}
          <span class="vx-pill bad">Not good enough</span>
        {:else}
          <span class="vx-pill">Not recorded</span>
        {/if}
      </div>

      <ol class="steps">
        <li>Sit where you usually dictate, with the microphone where it usually is.</li>
        <li>Press <b>Record</b> and read the passage below aloud, at your normal speaking volume and pace.</li>
        <li>Keep talking for the whole {Math.round(total)} seconds. If you finish the passage early, keep going in your own words; short pauses are fine.</li>
        <li>Make sure nobody else is talking and nothing is playing while you record.</li>
      </ol>
      <blockquote class="passage">{PASSAGE}</blockquote>

      {#if recording}
        <div class="rec">
          <span class="rec-dot"></span>
          <span class="rec-label">Recording</span>
          <div class="rec-bar"><div class="rec-fill" style="width: {Math.min(100, (progress / total) * 100)}%"></div></div>
          <span class="rec-time">{Math.max(0, Math.ceil(total - progress))} s</span>
        </div>
        <div class="level"><div class="level-fill" style="width: {Math.round(level * 100)}%"></div></div>
        <div class="buttons">
          <button class="vx-btn vx-sm" onclick={stop}><VxIcon name="stop" size={13} /> Stop early</button>
        </div>
      {:else}
        <div class="buttons">
          <button class="vx-btn vx-sm vx-primary" onclick={record} disabled={busy}>
            <VxIcon name="mic" size={13} />
            {status?.sample ? "Record again" : "Record voice sample"}
          </button>
          {#if status?.sample}
            <button class="vx-btn vx-sm vx-danger" onclick={removeSample} disabled={busy}>
              <VxIcon name="trash" size={13} /> Delete sample
            </button>
          {/if}
        </div>
      {/if}

      {#if report && report.problems.length > 0}
        <div class="vx-banner bad notice" role="status">
          <VxIcon name="x-circle" size={15} />
          <div>
            <ul class="problems">
              {#each report.problems as p}<li>{p}</li>{/each}
            </ul>
            {#if lastReport}
              <span class="problems-foot">This recording was not kept{status?.sample ? "; your previous sample is still used" : ""}.</span>
            {/if}
          </div>
        </div>
      {/if}
    </div>

    {#if status?.gpu_backend}
      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Run on the GPU ({status.gpu_backend})</span>
          <span class="vx-row-hint">Faster isolation, especially for long dictations.</span>
        </div>
        <input type="checkbox" bind:checked={cfg.audio.voice_isolation_gpu} onchange={markDirty} />
      </label>
    {/if}
    {#if status?.enabled && !status.uses_server}
      <p class="device">
        <VxIcon name="cpu" size={13} />
        {#if status.device}Running on {status.device}.{:else if !status.model_ready}The model (74–94 MB) is downloaded when you turn this on.{:else}Runs on {cfg.audio.voice_isolation_gpu && status.gpu_backend ? status.gpu_backend : "the CPU"} from your next dictation.{/if}
      </p>
    {/if}

    {#if error}
      <div class="vx-banner bad notice" role="alert">
        <VxIcon name="alert" size={15} />
        <span>{error}</span>
      </div>
    {/if}
  </div>
</div>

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
  .vx-row.disabled {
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

  .notice {
    margin: 10px 0 2px;
  }
  .notice :global(svg) {
    flex: none;
    margin-top: 1px;
  }
  .vx-banner.warn :global(svg) {
    color: var(--vx-warn);
  }
  .vx-banner.bad :global(svg) {
    color: var(--vx-bad);
  }
  code {
    background: var(--vx-bg-0);
    color: var(--vx-cyan-1);
    padding: 1px 5px;
    border-radius: 4px;
    font-family: var(--vx-mono);
    font-size: 11px;
    border: 1px solid var(--vx-line);
    white-space: nowrap;
  }

  /* Recessed sub-panel, same treatment as the Audio tab's level monitor. */
  .sample {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin: 12px 0;
    padding: 14px 16px;
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    border-radius: 8px;
  }
  .sample-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .sample-title {
    font-family: var(--vx-mono);
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--vx-txt-2);
  }
  .steps {
    margin: 0;
    padding-left: 20px;
    list-style: decimal;
    font-size: 12px;
    line-height: 1.6;
    color: var(--vx-txt-1);
  }
  .steps li::marker {
    font-family: var(--vx-mono);
    color: var(--vx-cyan-2);
  }
  .steps b {
    color: var(--vx-txt-0);
    font-weight: 600;
  }
  .passage {
    margin: 0;
    padding: 10px 14px;
    border-left: 2px solid var(--vx-cyan-0);
    border-radius: 0 6px 6px 0;
    background: var(--vx-cyan-bg);
    font-size: 13px;
    line-height: 1.6;
    font-style: italic;
    color: var(--vx-txt-0);
  }

  .rec {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .rec-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--vx-bad);
    box-shadow: 0 0 8px rgba(244, 99, 110, 0.6);
    animation: rec-pulse 1.2s ease-in-out infinite;
  }
  .rec-label {
    font-family: var(--vx-mono);
    font-size: 10.5px;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--vx-bad);
  }
  .rec-bar {
    flex: 1;
    height: 6px;
    border-radius: 3px;
    background: var(--vx-bg-3);
    overflow: hidden;
  }
  .rec-fill {
    height: 100%;
    background: var(--vx-cyan-0);
    box-shadow: 0 0 6px rgba(34, 212, 239, 0.35);
    transition: width 100ms linear;
  }
  .rec-time {
    min-width: 34px;
    text-align: right;
    font-family: var(--vx-mono);
    font-size: 12px;
    color: var(--vx-cyan-1);
    font-variant-numeric: tabular-nums;
  }
  .level {
    height: 4px;
    border-radius: 2px;
    background: var(--vx-bg-3);
    overflow: hidden;
  }
  .level-fill {
    height: 100%;
    background: var(--vx-good);
    transition: width 75ms linear;
  }
  @keyframes rec-pulse {
    0%,
    100% {
      opacity: 1;
    }
    50% {
      opacity: 0.35;
    }
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .buttons :global(svg) {
    flex: none;
  }

  .problems {
    margin: 0;
    padding-left: 18px;
    list-style: disc;
  }
  .problems-foot {
    display: block;
    margin-top: 4px;
    color: var(--vx-txt-2);
  }

  .device {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 4px 0 2px;
    font-family: var(--vx-mono);
    font-size: 11.5px;
    color: var(--vx-txt-2);
  }
</style>
