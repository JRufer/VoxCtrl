<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { onMount, onDestroy } from "svelte";
  import VxIcon from "../ui/VxIcon.svelte";

  let { onApply } = $props<{
    onApply: (recommended: Record<string, "cpu" | "gpu">) => void;
  }>();

  interface Step {
    engine: string;
    device: "cpu" | "gpu";
    model: string;
    label: string;
    est_secs: number;
  }
  interface Result {
    engine: string;
    device: "cpu" | "gpu";
    model: string;
    load_ms: number | null;
    median_ms: number | null;
    error: string | null;
  }
  interface Progress {
    step: number;
    total_steps: number;
    label: string;
    phase: string;
    fraction: number;
  }

  const TITLES: Record<string, string> = {
    whisper: "Whisper.cpp",
    moonshine: "Moonshine",
    parakeet: "Parakeet",
    cohere: "Cohere Transcribe",
    s1_mini: "S1-mini cleanup",
  };

  interface Skipped {
    engine: string;
    reason: string;
  }

  let steps = $state<Step[]>([]);
  let skipped = $state<Skipped[]>([]);
  let estSecs = $state(0);
  let planned = $state(false);

  let running = $state(false);
  let cancelling = $state(false);
  let progress = $state<Progress | null>(null);
  let elapsed = $state(0);
  let error = $state<string | null>(null);

  let results = $state<Result[]>([]);
  let recommended = $state<Record<string, "cpu" | "gpu">>({});
  let applied = $state(false);

  let timer: ReturnType<typeof setInterval> | null = null;
  let startedAt = 0;
  let unlisten: (() => void) | null = null;

  function describe(secs: number): string {
    if (secs < 50) return `about ${Math.max(10, Math.ceil(secs / 5) * 5)} seconds`;
    const mins = Math.ceil(secs / 30) / 2;
    return mins <= 1 ? "about a minute" : `about ${mins} minutes`;
  }

  const remainingSecs = $derived.by(() => {
    const f = progress?.fraction ?? 0;
    if (f < 0.08) return Math.max(0, estSecs - elapsed);
    return Math.max(0, (elapsed * (1 - f)) / f);
  });

  const engines = $derived(
    [...new Set(results.map((r) => r.engine))].map((engine) => {
      const cpu = results.find((r) => r.engine === engine && r.device === "cpu");
      const gpu = results.find((r) => r.engine === engine && r.device === "gpu");
      return { engine, model: (cpu ?? gpu)?.model ?? "", cpu, gpu };
    })
  );

  const fmtMs = (r?: Result) =>
    r?.median_ms != null ? `${Math.round(r.median_ms)} ms` : r?.error ? "failed" : "—";

  function verdict(e: { cpu?: Result; gpu?: Result; engine: string }): string {
    const c = e.cpu?.median_ms;
    const g = e.gpu?.median_ms;
    if (c == null || g == null) return "Could not compare";
    const choice = recommended[e.engine];
    if (choice === "gpu") return `GPU is ${(c / g).toFixed(1)}× faster`;
    if (g > c) return `CPU is ${(g / c).toFixed(1)}× faster`;
    return "About the same — CPU";
  }

  async function loadPlan() {
    try {
      const plan = await invoke<{ steps: Step[]; skipped: Skipped[]; est_secs: number }>("benchmark_plan");
      steps = Array.isArray(plan?.steps) ? plan.steps : [];
      skipped = Array.isArray(plan?.skipped) ? plan.skipped : [];
      estSecs = plan?.est_secs ?? 0;
    } catch (e) {
      console.error("benchmark_plan failed", e);
      steps = [];
    }
    planned = true;
  }

  async function start() {
    error = null;
    applied = false;
    results = [];
    recommended = {};
    cancelling = false;
    progress = { step: 0, total_steps: steps.length, label: steps[0]?.label ?? "", phase: "Starting", fraction: 0 };
    elapsed = 0;
    startedAt = Date.now();
    running = true;
    timer = setInterval(() => (elapsed = (Date.now() - startedAt) / 1000), 250);
    try {
      const out = await invoke<{
        results: Result[];
        recommended: [string, "cpu" | "gpu"][];
        cancelled: boolean;
      }>("run_benchmark");
      results = out.results;
      recommended = Object.fromEntries(out.recommended);
    } catch (e) {
      error = String(e);
    } finally {
      running = false;
      cancelling = false;
      if (timer) clearInterval(timer);
      timer = null;
    }
  }

  async function cancel() {
    cancelling = true;
    await invoke("cancel_benchmark");
  }

  function apply() {
    onApply(recommended);
    applied = true;
  }

  onMount(async () => {
    unlisten = await listen<Progress>("benchmark-progress", (e) => {
      progress = e.payload;
    });
    await loadPlan();
  });
  onDestroy(() => {
    unlisten?.();
    if (timer) clearInterval(timer);
  });
</script>

{#snippet skippedList()}
  {#if skipped.length > 0}
    <ul class="bench-skipped">
      {#each skipped as s}
        <li><strong>{TITLES[s.engine] ?? s.engine}</strong> is not tested: {s.reason}.</li>
      {/each}
    </ul>
  {/if}
{/snippet}

<div class="vx-card">
  <div class="vx-card-head">
    <h3 class="vx-card-title"><VxIcon name="gauge" size={14} /> Speed test</h3>
    {#if planned && steps.length > 0 && !running}
      <span class="vx-pill">{steps.length} tests · ~{describe(estSecs).replace("about ", "")}</span>
    {/if}
  </div>

  <div class="vx-card-body padded">
    {#if !planned}
      <p class="hint" style="margin:0;">Checking what can be tested…</p>
    {:else if steps.length === 0}
      <p class="hint" style="margin:0;">
        Nothing to compare: the speed test needs an engine with a GPU path in this
        build and its model downloaded. Download a model above, then come back.
      </p>
      {@render skippedList()}
    {:else}
      <div class="bench-intro-row">
        <p class="hint" style="margin:0;flex:1;">
          Times each downloaded engine on CPU vs. GPU with a short speech clip and recommends the faster one —
          takes {describe(estSecs)} for {steps.length} {steps.length === 1 ? "test" : "tests"}. Avoid dictating while it runs.
        </p>
        {#if running}
          <button type="button" class="vx-btn vx-danger vx-sm" onclick={cancel} disabled={cancelling}>Cancel</button>
        {:else}
          <button type="button" class="vx-btn vx-cyan-outline" onclick={start}>
            <VxIcon name="gauge" size={14} /> Test this machine (~{describe(estSecs).replace("about ", "")})
          </button>
        {/if}
      </div>

      {#if running}
        <div
          class="bench-progress"
          role="progressbar"
          aria-valuemin="0"
          aria-valuemax="100"
          aria-valuenow={Math.round((progress?.fraction ?? 0) * 100)}
        >
          <div class="bench-bar">
            <div class="bench-fill" style="width: {(progress?.fraction ?? 0) * 100}%"></div>
          </div>
          <div class="bench-meta">
            <span>
              {#if cancelling}Stopping after this test…{:else}
                Test {Math.min((progress?.step ?? 0) + 1, steps.length)} of {steps.length}
                — {progress?.label}: {progress?.phase}
              {/if}
            </span>
            <span>{Math.round((progress?.fraction ?? 0) * 100)}% · about {Math.max(1, Math.ceil(remainingSecs))} s left</span>
          </div>
        </div>
      {/if}

      {#if error}
        <div class="vx-banner bad" role="alert">
          <VxIcon name="alert" size={15} />
          <span>{error}</span>
        </div>
      {/if}

      {#if !running}
        {@render skippedList()}
      {/if}

      {#if !running && engines.length > 0}
        <table class="bench-table">
          <thead>
            <tr><th>Engine</th><th>CPU</th><th>GPU</th><th>Result</th></tr>
          </thead>
          <tbody>
            {#each engines as e}
              <tr>
                <td>{TITLES[e.engine] ?? e.engine} <span class="bench-model">{e.model}</span></td>
                <td class:win={recommended[e.engine] === "cpu"}>{fmtMs(e.cpu)}</td>
                <td class:win={recommended[e.engine] === "gpu"}>{fmtMs(e.gpu)}</td>
                <td>{verdict(e)}</td>
              </tr>
              {#if e.cpu?.error || e.gpu?.error}
                <tr><td colspan="4" class="bench-error">{e.cpu?.error ?? e.gpu?.error}</td></tr>
              {/if}
            {/each}
          </tbody>
        </table>
        <p class="hint" style="margin:0;">Time to process a short clip (lower is better). Model loading is not counted.</p>
        {#if Object.keys(recommended).length > 0}
          <div class="bench-actions">
            <button type="button" class="vx-btn vx-primary vx-sm" onclick={apply} disabled={applied}>
              {applied ? "✔ Applied" : "Apply fastest settings"}
            </button>
          </div>
        {/if}
      {/if}
    {/if}
  </div>
</div>

<style>
  .bench-intro-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
  }

  .bench-actions {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .bench-progress {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .bench-bar {
    width: 100%;
    height: 7px;
    border-radius: 99px;
    background: var(--vx-bg-4);
    overflow: hidden;
  }

  .bench-fill {
    height: 100%;
    border-radius: 99px;
    background: linear-gradient(90deg, var(--vx-cyan-d), var(--vx-cyan-0));
    transition: width 0.3s var(--vx-ease);
  }

  .bench-meta {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    font-family: var(--vx-mono);
    font-size: 11px;
    color: var(--vx-txt-2);
  }

  .bench-table {
    width: 100%;
    font-size: 12.5px;
    border-collapse: collapse;
  }

  .bench-table th {
    text-align: left;
    font-family: var(--vx-mono);
    font-size: 10.5px;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--vx-txt-2);
    padding-bottom: 8px;
    border-bottom: 1px solid var(--vx-line);
  }

  .bench-table td {
    padding: 8px 10px 8px 0;
    border-bottom: 1px solid var(--vx-line-subtle);
    font-variant-numeric: tabular-nums;
  }

  .bench-table td.win {
    color: var(--vx-good);
    font-weight: 600;
  }

  .bench-model {
    font-family: var(--vx-mono);
    font-size: 11px;
    color: var(--vx-txt-2);
    margin-left: 4px;
  }

  .bench-skipped {
    list-style: none;
    margin: 0;
    padding: 0;
    font-size: 11.5px;
    color: var(--vx-txt-2);
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .bench-skipped strong {
    color: var(--vx-txt-1);
  }

  .bench-error {
    color: var(--vx-bad);
  }
</style>
