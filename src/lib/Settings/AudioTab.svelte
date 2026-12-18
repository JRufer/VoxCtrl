<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty } from "../../stores/config";
  import VxIcon from "../ui/VxIcon.svelte";
  import { agentUnlocked, wakeName } from "../../stores/agentAccess";
  import CustomSelect from "./CustomSelect.svelte";
  import VoiceIsolation from "./VoiceIsolation.svelte";

  let { cfg = $bindable() } = $props<{ cfg: AppConfig }>();
  /** The wake phrase as the app listens for it now ("Hey Vox" unless the agent is on and unlocked). */
  const wake = $derived("Hey " + wakeName(cfg?.agent, $agentUnlocked));
  function markDirty() {
    config.set(cfg);
    configDirty.set(true);
  }

  interface AudioDevice {
    index: number;
    name: string;
  }
  let devices = $state<AudioDevice[]>([]);

  let audioDeviceOptions = $derived([
    { value: -1, label: "Default system device" },
    ...devices.map((d) => ({ value: d.index, label: d.name })),
  ]);

  let rawLevel = $state(0);
  let smoothedLevel = $state(0);
  let peakLevel = $state(0);
  let peakHoldTime = 0;
  let unlistenFn = $state<(() => void) | null>(null);
  let rafId: number;

  function updateVisuals() {
    const target = rawLevel;
    if (target > smoothedLevel) {
      smoothedLevel += (target - smoothedLevel) * 0.45;
    } else {
      smoothedLevel += (target - smoothedLevel) * 0.12;
    }

    if (smoothedLevel > peakLevel) {
      peakLevel = smoothedLevel;
      peakHoldTime = 25;
    } else if (peakHoldTime > 0) {
      peakHoldTime--;
    } else {
      peakLevel = Math.max(0, peakLevel - 0.012);
    }

    rafId = requestAnimationFrame(updateVisuals);
  }

  onMount(async () => {
    devices = await invoke<AudioDevice[]>("list_audio_devices");

    try {
      await invoke("start_monitoring_audio");
      unlistenFn = await listen<number>("audio-level", (event) => {
        rawLevel = event.payload;
      });
    } catch (e) {
      console.error("Failed to start audio monitoring:", e);
    }

    rafId = requestAnimationFrame(updateVisuals);
  });

  onDestroy(async () => {
    if (rafId) cancelAnimationFrame(rafId);
    if (unlistenFn) unlistenFn();
    try {
      await invoke("stop_monitoring_audio");
    } catch (e) {
      console.error("Failed to stop audio monitoring:", e);
    }
  });
</script>

<section>
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// speech · audio input</span>
      <h2 class="vx-page-title">Audio Input</h2>
      <p class="vx-page-sub">Select your microphone, monitor live signal levels, and tune pre-transcription noise processing.</p>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="mic" size={14} /> Microphone &amp; Live Monitor</h3>
      <span class="vx-pill" class:good={rawLevel > 0.005}>
        <span class="sig-dot" class:active={rawLevel > 0.005}></span>
        {rawLevel > 0.005 ? "Signal Detected" : "Listening…"}
      </span>
    </div>
    <div class="vx-card-body padded">
      <label class="field col">
        <span class="field-title">Microphone</span>
        <CustomSelect
          value={cfg.audio.input_device_index ?? -1}
          options={audioDeviceOptions}
          onchange={(v) => {
            cfg.audio.input_device_index = v < 0 ? null : v;
            markDirty();
          }}
        />
      </label>

      <!-- Brand-harmonized real-time VU meter (cyan -> gold -> coral) -->
      <div class="vu-meter-container">
        <div class="vu-meter-info">
          <span class="vu-label">Input Level Monitor</span>
          <span class="vu-status-text">{rawLevel > 0.005 ? "Peak Hold Active" : "Waiting for speech"}</span>
        </div>
        <div class="vu-meter-bar-wrapper">
          <div class="vu-meter-bar">
            {#each Array(24) as _, i}
              {@const threshold = i / 24}
              {@const isActive = smoothedLevel >= threshold}
              {@const isWarn = i >= 15 && i < 20}
              {@const isHot = i >= 20}
              <div
                class="vu-segment"
                class:active={isActive}
                class:warn={isActive && isWarn}
                class:hot={isActive && isHot}
              ></div>
            {/each}

            {#if peakLevel > 0.01}
              <div
                class="vu-peak-marker"
                style="left: {Math.min(0.99, peakLevel) * 100}%;"
              ></div>
            {/if}
          </div>
        </div>
      </div>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="sliders" size={14} /> Capture Behavior</h3>
    </div>
    <div class="vx-card-body">
      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Dynamic Stream (Open on trigger)</span>
          <span class="vx-row-hint">
            Only opens the microphone stream when recording is triggered, which saves power but cannot capture anything spoken while opening. Turn this off to keep a 300ms pre-roll buffer so a wake phrase like "{wake}" is never clipped.
          </span>
        </div>
        <input type="checkbox" bind:checked={cfg.audio.dynamic_stream} onchange={markDirty} />
      </label>

      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Longest recording (minutes)</span>
          <span class="vx-row-hint">
            A recording that reaches this length stops by itself and transcribes as usual — prevents forgotten toggle recordings. Set <code>0</code> for no limit.
          </span>
        </div>
        <input
          type="number"
          class="num-sm"
          min="0"
          max="240"
          step="1"
          value={Math.round((cfg.audio.max_recording_secs ?? 600) / 60)}
          onchange={(e) => {
            const minutes = Math.max(0, Math.min(240, Math.round(Number(e.currentTarget.value) || 0)));
            cfg.audio.max_recording_secs = minutes * 60;
            e.currentTarget.value = String(minutes);
            markDirty();
          }}
        />
      </label>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="sparkles" size={14} /> Signal Processing</h3>
    </div>
    <div class="vx-card-body">
      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Noise suppression (RNNoise)</span>
          <span class="vx-row-hint">
            Removes steady background noise (fans, hiss, hum) from the microphone before transcription, keeping speech intact. Takes effect on the next recording.
          </span>
        </div>
        <input type="checkbox" bind:checked={cfg.audio.noise_suppression} onchange={markDirty} />
      </label>

      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">VAD threshold (0.0 – 1.0)</span>
          <span class="vx-row-hint">Higher values require louder speech before audio frames are kept.</span>
        </div>
        <div class="range-control">
          <input
            type="range"
            min="0"
            max="1"
            step="0.05"
            bind:value={cfg.audio.vad_threshold}
            onchange={markDirty}
          />
          <span class="val">{cfg.audio.vad_threshold.toFixed(2)}</span>
        </div>
      </label>

      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Input gain</span>
          <span class="vx-row-hint">Software pre-amplification applied before VAD and transcription.</span>
        </div>
        <div class="range-control">
          <input
            type="range"
            min="0.5"
            max="4.0"
            step="0.1"
            bind:value={cfg.audio.gain}
            onchange={markDirty}
          />
          <span class="val">{cfg.audio.gain.toFixed(1)}×</span>
        </div>
      </label>
    </div>
  </div>

  <VoiceIsolation bind:cfg />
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

  .range-control {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 210px;
  }

  .range-control input[type="range"] {
    flex: 1;
  }

  .val {
    font-family: var(--vx-mono);
    font-size: 12px;
    color: var(--vx-cyan-1);
    min-width: 42px;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .sig-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--vx-txt-3);
    transition: background 0.15s ease, box-shadow 0.15s ease;
  }

  .sig-dot.active {
    background: var(--vx-good);
    box-shadow: 0 0 8px rgba(106, 212, 138, 0.6);
  }

  .vu-meter-container {
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    border-radius: 8px;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .vu-meter-info {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-family: var(--vx-mono);
    font-size: 10.5px;
    letter-spacing: 0.08em;
    text-transform: uppercase;
  }

  .vu-label {
    color: var(--vx-txt-2);
    font-weight: 600;
  }

  .vu-status-text {
    color: var(--vx-cyan-1);
  }

  .vu-meter-bar-wrapper {
    position: relative;
    width: 100%;
    height: 12px;
  }

  .vu-meter-bar {
    position: relative;
    display: flex;
    gap: 3px;
    width: 100%;
    height: 100%;
  }

  .vu-segment {
    flex: 1;
    height: 100%;
    border-radius: 2px;
    background: var(--vx-bg-3);
    transition: background-color 50ms ease-out;
  }

  .vu-segment.active {
    background: var(--vx-cyan-0);
    box-shadow: 0 0 6px rgba(34, 212, 239, 0.35);
  }

  .vu-segment.warn {
    background: var(--vx-gold-1);
    box-shadow: 0 0 6px rgba(245, 200, 66, 0.38);
  }

  .vu-segment.hot {
    background: var(--vx-bad);
    box-shadow: 0 0 6px rgba(244, 99, 110, 0.45);
  }

  .vu-peak-marker {
    position: absolute;
    top: -2px;
    bottom: -2px;
    width: 2px;
    border-radius: 2px;
    background: var(--vx-gold-1);
    box-shadow: 0 0 6px rgba(245, 200, 66, 0.65);
    pointer-events: none;
    transition: left 50ms linear;
  }
</style>
