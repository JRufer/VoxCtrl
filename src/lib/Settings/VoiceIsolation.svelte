<script lang="ts">
  // Settings → Audio → Voice isolation: record the voice sample, then switch
  // isolation on. The switch stays disabled until a sample good enough to
  // learn from has been recorded. See docs/voice-isolation.md.
  import { onMount, onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty } from "../../stores/config";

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

<div class="voice-isolation">
  <label class="field">
    <span>Voice isolation (only transcribe my voice)</span>
    <input
      type="checkbox"
      checked={status?.enabled ?? cfg.audio.voice_isolation}
      disabled={!adequate || busy || recording}
      onchange={(e) => toggle(e.currentTarget.checked)}
    />
  </label>
  <p class="hint">
    Removes other people's voices, and most background noise, before your speech is transcribed. Someone can
    talk nearby, or a TV can play, and only what you say is typed. It learns your voice from a short
    recording, so the switch turns on once you have recorded a good sample below.
    {#if status?.uses_server}
      With the speech server, the server does the isolating: your sample is sent to it when you turn this on,
      and removed from it when you turn this off.
    {/if}
  </p>

  {#if status?.uses_server && status.server_available === false}
    <p class="note warn">
      Your speech server does not have voice isolation turned on. On the server, run
      <code>voxctrl-server --voice-isolation on</code> (or set <code>VOXCTRL_SERVER_VOICE_ISOLATION=true</code> in
      Docker) and restart it.
    </p>
  {:else if status?.server_error}
    <p class="note warn">Could not ask the speech server: {status.server_error}</p>
  {/if}

  <div class="sample-card">
    <div class="sample-head">
      <span class="sample-title">Your voice sample</span>
      {#if report && report.problems.length === 0}
        <span class="pill ok">Good: {report.speech_seconds.toFixed(0)} s of speech</span>
      {:else if report}
        <span class="pill bad">Not good enough</span>
      {:else}
        <span class="pill">Not recorded</span>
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
        <div class="rec-bar"><div class="rec-fill" style="width: {Math.min(100, (progress / total) * 100)}%"></div></div>
        <span class="rec-time">{Math.max(0, Math.ceil(total - progress))} s</span>
      </div>
      <div class="level"><div class="level-fill" style="width: {Math.round(level * 100)}%"></div></div>
      <div class="buttons">
        <button class="btn-action small" onclick={stop}>Stop early</button>
      </div>
    {:else}
      <div class="buttons">
        <button class="btn-action small primary" onclick={record} disabled={busy}>
          {status?.sample ? "Record again" : "Record voice sample"}
        </button>
        {#if status?.sample}
          <button class="btn-action small danger" onclick={removeSample} disabled={busy}>Delete sample</button>
        {/if}
      </div>
    {/if}

    {#if report && report.problems.length > 0}
      <ul class="problems">
        {#each report.problems as p}<li>{p}</li>{/each}
      </ul>
      {#if lastReport}
        <p class="hint">This recording was not kept{status?.sample ? "; your previous sample is still used" : ""}.</p>
      {/if}
    {/if}
  </div>

  {#if status?.gpu_backend}
    <label class="field">
      <span>Run voice isolation on the GPU ({status.gpu_backend})</span>
      <input type="checkbox" bind:checked={cfg.audio.voice_isolation_gpu} onchange={markDirty} />
    </label>
  {/if}
  {#if status?.enabled && !status.uses_server}
    <p class="hint">
      {#if status.device}Running on {status.device}.{:else if !status.model_ready}The model (74–94 MB) is downloaded when you turn this on.{:else}Runs on {cfg.audio.voice_isolation_gpu && status.gpu_backend ? status.gpu_backend : "the CPU"} from your next dictation.{/if}
    </p>
  {/if}

  {#if error}
    <p class="note warn">{error}</p>
  {/if}
</div>

<style lang="postcss">
  @reference "../../app.css";

  .voice-isolation {
    @apply flex flex-col gap-3;
  }
  .note {
    @apply text-[11px] leading-relaxed rounded px-3 py-2;
  }
  .note.warn {
    @apply bg-[#ff6d00]/10 text-[#ffb37a] border border-[#ff6d00]/30;
  }
  .note code {
    @apply font-mono text-[10.5px];
  }
  .sample-card {
    @apply flex flex-col gap-2.5 rounded border border-white/10 bg-black/20 p-3.5;
  }
  .sample-head {
    @apply flex items-center justify-between;
  }
  .sample-title {
    @apply text-[13px] font-semibold text-[var(--text)];
  }
  .pill {
    @apply text-[10.5px] font-mono uppercase tracking-wide px-2 py-0.5 rounded bg-white/10 text-[var(--text-muted)];
  }
  .pill.ok {
    @apply bg-[#39ff14]/15 text-[#7dff63];
  }
  .pill.bad {
    @apply bg-[#ff6d00]/15 text-[#ffb37a];
  }
  .steps {
    @apply list-decimal pl-5 text-[11.5px] leading-relaxed text-[var(--text-muted)];
  }
  .passage {
    @apply text-[12.5px] leading-relaxed text-[var(--text)] border-l-2 border-[var(--color-accent-blue)] pl-3 italic;
  }
  .buttons {
    @apply flex gap-2;
  }
  .rec {
    @apply flex items-center gap-2;
  }
  .rec-dot {
    @apply w-2 h-2 rounded-full bg-[#ff3b30] animate-pulse;
  }
  .rec-bar {
    @apply flex-1 h-1.5 bg-white/10 rounded overflow-hidden;
  }
  .rec-fill {
    @apply h-full bg-[var(--color-accent-blue)] transition-[width] duration-100;
  }
  .rec-time {
    @apply text-[11px] font-mono text-[var(--text-muted)] w-8 text-right;
  }
  .level {
    @apply h-1 bg-white/5 rounded overflow-hidden;
  }
  .level-fill {
    @apply h-full bg-[#39ff14] transition-[width] duration-75;
  }
  .problems {
    @apply list-disc pl-5 text-[11.5px] leading-relaxed text-[#ffb37a];
  }
</style>
