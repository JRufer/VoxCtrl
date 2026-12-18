<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { emit } from "@tauri-apps/api/event";
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty } from "../../stores/config";
  import VxIcon from "../ui/VxIcon.svelte";
  import { agentUnlocked, wakeName } from "../../stores/agentAccess";
  import CustomSelect from "./CustomSelect.svelte";

  import voiceCardImg from "../../assets/overlays/voice_card.webp";
  import waveformImg from "../../assets/overlays/waveform.webp";
  import pulseImg from "../../assets/overlays/pulse.webp";
  import blueWaveImg from "../../assets/overlays/blue_wave.webp";
  import monoBarsImg from "../../assets/overlays/mono_bars.webp";
  import spectrumImg from "../../assets/overlays/spectrum.webp";
  import terminalImg from "../../assets/overlays/terminal.webp";
  import vinylImg from "../../assets/overlays/vinyl.webp";
  import darkPillImg from "../../assets/overlays/dark_pill.webp";
  import futureImg from "../../assets/overlays/future.webp";

  let { cfg = $bindable() } = $props<{ cfg: AppConfig }>();
  /** The wake phrase as the app listens for it now ("Hey Vox" unless the agent is on and unlocked). */
  const wake = $derived("Hey " + wakeName(cfg?.agent, $agentUnlocked));

  interface CustomOverlay {
    name: string;
    html: string;
    css: string;
  }

  interface MonitorInfo {
    name: string | null;
    width: number;
    height: number;
    is_primary: boolean;
  }

  let customOverlays = $state<CustomOverlay[]>([]);
  let monitors = $state<MonitorInfo[]>([]);
  let customOverlaysDir = $state("");

  const builtInOverlays = [
    { value: "voice_card", label: "Voice Card", img: voiceCardImg },
    { value: "waveform", label: "Waveform", img: waveformImg },
    { value: "pulse", label: "Pulse Ring", img: pulseImg },
    { value: "blue_wave", label: "Ocean Wave", img: blueWaveImg },
    { value: "mono_bars", label: "Mono Bars", img: monoBarsImg },
    { value: "spectrum", label: "Neon Spectrum", img: spectrumImg },
    { value: "terminal", label: "Retro Terminal", img: terminalImg },
    { value: "vinyl", label: "Analog VU", img: vinylImg },
    { value: "dark_pill", label: "Dark Pill", img: darkPillImg },
    { value: "future", label: "Future", img: futureImg },
  ];

  const overlayPositions = [
    { value: "top", label: "Top" },
    { value: "center", label: "Center" },
    { value: "bottom", label: "Bottom" },
  ];

  let overlayMonitorOptions = $derived([
    { value: "primary", label: "Primary Monitor" },
    ...monitors
      .filter((mon) => mon.name)
      .map((mon) => ({
        value: mon.name!,
        label: `${mon.name} (${mon.width}×${mon.height})${mon.is_primary ? " [Primary]" : ""}`,
      })),
  ]);

  let activeStyleLabel = $derived(
    builtInOverlays.find((o) => o.value === cfg.ui.overlay_style)?.label ?? cfg.ui.overlay_style
  );

  onMount(async () => {
    try {
      customOverlays = await invoke<CustomOverlay[]>("get_custom_overlays");
    } catch (e) {
      console.error("Failed to fetch custom overlays:", e);
    }
    try {
      monitors = await invoke<MonitorInfo[]>("get_available_monitors");
    } catch (e) {
      console.error("Failed to fetch available monitors:", e);
    }
    try {
      customOverlaysDir = await invoke<string>("get_custom_overlays_dir");
    } catch (e) {
      console.error("Failed to fetch custom overlays directory:", e);
    }
  });

  function markDirty() {
    config.set(cfg);
    configDirty.set(true);
  }

  function selectOverlayStyle(val: string) {
    cfg.ui.overlay_style = val;
    markDirty();
    emit("overlay-style-selected", val);
  }

  function selectPosition(pos: string) {
    cfg.ui.overlay_position = pos;
    markDirty();
  }
</script>

<section>
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// control &amp; ui · visual feedback</span>
      <h2 class="vx-page-title">Visual Feedback</h2>
      <p class="vx-page-sub">Customize your on-screen dictation HUD, live transcript preview, monitor placement, and OS notifications.</p>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="monitor" size={14} /> Dictation Overlay</h3>
      <span class="vx-pill cyan">{activeStyleLabel} · {cfg.ui.overlay_position}</span>
    </div>
    <div class="vx-card-body">
      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Show overlay while speaking</span>
          <span class="vx-row-hint">Floating click-through HUD showing mic level and active target.</span>
        </div>
        <input type="checkbox" bind:checked={cfg.ui.show_overlay} onchange={markDirty} />
      </label>

      {#if cfg.ui.show_overlay}
        <label class="vx-row">
          <div class="vx-row-copy">
            <span class="vx-row-label">Show live transcript in overlay</span>
            <span class="vx-row-hint">
              Words appear as you speak, then settle into the final text. Uses extra processing while recording, and shows in screen shares.
            </span>
          </div>
          <input type="checkbox" bind:checked={cfg.ui.show_live_text} onchange={markDirty} />
        </label>
      {/if}

      <div class="vx-row col">
        <div class="style-header">
          <span class="vx-row-label">Overlay style</span>
          {#if customOverlays.length > 0}
            <span class="vx-pill">{customOverlays.length} custom {customOverlays.length === 1 ? "skin" : "skins"}</span>
          {/if}
        </div>

        <div class="overlay-grid" role="radiogroup" aria-label="Overlay style">
          {#each builtInOverlays as o}
            {@const selected = cfg.ui.overlay_style === o.value}
            <button
              type="button"
              role="radio"
              aria-checked={selected}
              class="overlay-thumb"
              class:on={selected}
              onclick={() => selectOverlayStyle(o.value)}
            >
              <div class="overlay-img">
                <img src={o.img} alt="" />
              </div>
              <div class="overlay-meta">
                <span>{o.label}</span>
                {#if selected}
                  <VxIcon name="check" size={13} />
                {/if}
              </div>
            </button>
          {/each}
        </div>

        {#if customOverlays.length > 0}
          <div class="custom-overlay-chips">
            <span class="vx-label">Custom skins</span>
            <div class="chip-list">
              {#each customOverlays as c}
                <button
                  type="button"
                  class="vx-btn vx-sm"
                  class:vx-cyan-outline={cfg.ui.overlay_style === c.name}
                  onclick={() => selectOverlayStyle(c.name)}
                >
                  {c.name}
                </button>
              {/each}
            </div>
          </div>
        {/if}

        {#if customOverlaysDir}
          <p class="hint">
            Design your own overlay style by adding a folder with an <code>index.html</code> and
            <code>style.css</code> to <code>{customOverlaysDir}</code>.
          </p>
        {/if}
      </div>

      <div class="vx-row col">
        <div class="vx-grid-2">
          <div class="sub-field">
            <span class="vx-row-label">Overlay position</span>
            <div class="seg-3" role="radiogroup" aria-label="Overlay position">
              {#each overlayPositions as pos}
                <button
                  type="button"
                  role="radio"
                  aria-checked={cfg.ui.overlay_position === pos.value}
                  class="seg-btn"
                  class:on={cfg.ui.overlay_position === pos.value}
                  onclick={() => selectPosition(pos.value)}
                >
                  {pos.label}
                </button>
              {/each}
            </div>
          </div>

          <div class="sub-field">
            <span class="vx-row-label">Overlay display</span>
            <CustomSelect
              bind:value={cfg.ui.overlay_monitor}
              options={overlayMonitorOptions}
              onchange={markDirty}
            />
          </div>
        </div>

        {#if cfg.ui.overlay_monitor !== "primary" && monitors.length > 0 && !monitors.some((m) => m.name === cfg.ui.overlay_monitor)}
          <div class="vx-banner warn" role="alert">
            <VxIcon name="alert" size={15} />
            <span>Configured monitor "{cfg.ui.overlay_monitor}" is disconnected. Using Primary Monitor.</span>
          </div>
        {/if}
      </div>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="sparkles" size={14} /> Command Overlay &amp; Notifications</h3>
    </div>
    <div class="vx-card-body">
      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Show overlay on voice command trigger</span>
          <span class="vx-row-hint">Confirms which target matched a spoken command ("{wake}" or "Vox Control").</span>
        </div>
        <input type="checkbox" bind:checked={cfg.ui.show_command_overlay} onchange={markDirty} />
      </label>

      {#if cfg.ui.show_command_overlay}
        <label class="vx-row">
          <div class="vx-row-copy">
            <span class="vx-row-label">Command overlay duration (seconds)</span>
            <span class="vx-row-hint">How long the confirmation pill stays on screen.</span>
          </div>
          <input
            type="number"
            class="num-sm"
            min="1"
            max="10"
            step="1"
            bind:value={cfg.ui.command_overlay_duration_secs}
            onchange={markDirty}
          />
        </label>
      {/if}

      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Show system notifications on transcription</span>
          <span class="vx-row-hint">Post an OS notification toast when dictation completes.</span>
        </div>
        <input type="checkbox" bind:checked={cfg.ui.show_notification} onchange={markDirty} />
      </label>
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
    gap: 10px;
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

  .style-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .overlay-grid {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 8px;
  }

  .overlay-thumb {
    border-radius: 8px;
    border: 1px solid var(--vx-line);
    background: var(--vx-bg-0);
    overflow: hidden;
    display: flex;
    flex-direction: column;
    text-align: left;
    padding: 0;
    transition: border-color 0.18s var(--vx-ease), box-shadow 0.18s var(--vx-ease);
  }

  .overlay-thumb:hover:not(.on) {
    border-color: var(--vx-line-2);
  }

  .overlay-thumb.on {
    border-color: var(--vx-cyan-0);
    box-shadow: 0 0 0 1px rgba(34, 212, 239, 0.35), 0 6px 18px -8px rgba(34, 212, 239, 0.45);
  }

  .overlay-img {
    aspect-ratio: 16 / 9;
    background: #05070a;
    overflow: hidden;
    width: 100%;
  }

  .overlay-img img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }

  .overlay-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    width: 100%;
    padding: 6px 8px;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--vx-txt-1);
  }

  .overlay-thumb.on .overlay-meta {
    color: var(--vx-cyan-1);
  }

  .custom-overlay-chips {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .chip-list {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }

  .sub-field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .seg-3 {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 6px;
  }

  .seg-btn {
    height: 36px;
    border-radius: var(--vx-r-sm);
    border: 1px solid var(--vx-line-2);
    background: var(--vx-bg-0);
    color: var(--vx-txt-1);
    font-size: 12.5px;
    font-weight: 600;
    transition: all 0.15s ease;
  }

  .seg-btn:hover:not(.on) {
    border-color: var(--vx-txt-3);
    color: var(--vx-txt-0);
  }

  .seg-btn.on {
    border-color: var(--vx-cyan-border);
    background: var(--vx-cyan-bg);
    color: var(--vx-cyan-1);
  }

  .num-sm {
    min-width: 96px;
    width: 96px;
    text-align: right;
  }
</style>
